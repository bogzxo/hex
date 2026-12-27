//! Hex Link: the listener a Hex puts up for the devices it is linked with (C#
//! `HexLinkTransport` / `HexHost.Listens`, port 47833 unless `link_port` or `--link-port` says
//! another).
//!
//! Solely owns `src/hex_link.rs`, `src/hex_link/**` and `src/app/hex_link.rs`. Brand-new module,
//! not registered in `lib.rs` yet (`pub mod hex_link;`).
//!
//! Standard library only: a non-blocking accept loop on one background thread, a short-lived thread
//! for each peer (at most [`MAX_PEERS`] at once) and a channel of [`LinkEvent`]s the host drains
//! once a frame.
//!
//! # What it does, and does not
//! * Nothing here starts on its own. [`HexLink::start`] is called by the host only when the `link`
//!   setting, `--link` or the Link command asks for it, and [`HexLink::stop`] (or dropping it) closes
//!   the port and joins the threads.
//! * Without [`LinkConfig::allow_public`] only loopback and private-network peers (RFC 1918, link
//!   local, unique local) are spoken to at all; every other address is closed on accept.
//! * [`LinkConfig::loopback_only`] binds `127.0.0.1` and nothing on the LAN can reach it.
//! * The wire is one line each way, `HEXLINK/1 hello <name>` answered by
//!   `HEXLINK/1 hello <this device> <fingerprint>`, then `HEXLINK/1 refused not-paired ...` and
//!   the connection closes: C# pairs with an encrypted handshake and a person's say-so, which this
//!   listener does not have yet, so it identifies itself and shares nothing. `HEXLINK/1 ping` is
//!   answered `HEXLINK/1 pong`.

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub mod window;

/// The port Link listens on unless somebody changes it (C# `HexSettings.DefaultLinkPort`).
pub const DEFAULT_PORT: u16 = 47833;
/// The protocol word every line starts with.
pub const PROTOCOL: &str = "HEXLINK/1";
/// The most peers spoken to at once; further connections are closed on accept.
pub const MAX_PEERS: usize = 16;
/// The longest line read from a peer.
const MAX_LINE: usize = 512;
/// How long a peer has to say its piece.
const PEER_PATIENCE: Duration = Duration::from_secs(5);
/// How long the accept loop rests between looks.
const ACCEPT_REST: Duration = Duration::from_millis(25);

/// A paired peer persisted to `<data_dir>/link/devices.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub sync_status: String,
    #[serde(skip)]
    pub connected: bool,
}

/// Generates a short pairing code (`XXXX-XXXX`) and invite URL.
pub fn generate_invite(port: u16) -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    let mut h = DefaultHasher::new();
    nanos.hash(&mut h);
    machine_name().hash(&mut h);
    let v = h.finish();
    let code = format!("{:04X}-{:04X}", (v >> 16) & 0xffff, v & 0xffff);
    let url = format!("hexlink://127.0.0.1:{port}/{code}");
    (code, url)
}

/// Loads paired devices from `<data_dir>/link/devices.json`.
pub fn load_paired_devices(data_dir: Option<&std::path::Path>) -> Vec<PairedDevice> {
    let Some(path) = data_dir.map(|d| d.join("link").join("devices.json")) else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str(&bytes).unwrap_or_default()
}

/// Saves paired devices to `<data_dir>/link/devices.json`.
pub fn save_paired_devices(
    data_dir: Option<&std::path::Path>,
    devices: &[PairedDevice],
) -> io::Result<()> {
    let Some(dir) = data_dir.map(|d| d.join("link")) else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("devices.json");
    let json = serde_json::to_string_pretty(devices)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    std::fs::write(path, json)
}

/// Sends a lightweight `HEXLINK/1 hello` probe to a peer address and returns the peer's reported
/// `(name, fingerprint)` when it answers as a Hex Link listener.
pub fn connect_peer(address: &str, our_name: &str) -> Result<(String, String), String> {
    let stream =
        TcpStream::connect(address).map_err(|e| format!("Could not reach {address}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut writer = stream.try_clone().map_err(|e| e.to_string())?;
    let msg = format!("{PROTOCOL} hello {}\n", one_word(our_name));
    writer
        .write_all(msg.as_bytes())
        .map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    let mut parts = line.trim().split_whitespace();
    if parts.next() != Some(PROTOCOL) || parts.next() != Some("hello") {
        return Err(format!("{address} did not answer as HexRS Link"));
    }
    let peer_name = parts.next().unwrap_or("Device").replace('_', " ");
    let fp = parts.next().unwrap_or("").to_owned();
    Ok((peer_name, fp))
}

/// How the listener is set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkConfig {
    /// The port to listen on, `0` for any free one.
    pub port: u16,
    /// Bind to IPv4 loopback only: nothing on the LAN can connect.
    pub loopback_only: bool,
    /// Speak to peers on public addresses too (the `link_allow_public` setting).
    pub allow_public: bool,
    /// What this device is called to the others (the machine's own name when empty).
    pub device_name: String,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            loopback_only: false,
            allow_public: false,
            device_name: String::new(),
        }
    }
}

/// What the listener tells the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkEvent {
    /// A peer was spoken to.
    Contact { peer: SocketAddr, outcome: Contact },
    /// The accept loop stopped on an error of its own.
    Failed(String),
}

/// How a connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Contact {
    /// It said hello and was told who this device is, then turned away as not paired.
    Greeted { name: String },
    /// It only asked if this device was there.
    Pinged,
    /// It was closed unheard: a public address, too many peers, or no valid first line.
    Refused(String),
}

/// Why [`HexLink::start`] did not.
#[derive(Debug)]
pub enum LinkError {
    /// The port is already in use.
    PortTaken(u16),
    /// Any other trouble binding the socket.
    Io(io::Error),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PortTaken(port) => write!(
                f,
                "port {port} is already in use, pick another in the link_port setting"
            ),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LinkError {}

/// A running listener. Dropping it stops it.
pub struct HexLink {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    events: Receiver<LinkEvent>,
    port: u16,
    loopback_only: bool,
    name: String,
    fingerprint: String,
    peers: Arc<AtomicUsize>,
}

impl fmt::Debug for HexLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HexLink")
            .field("port", &self.port)
            .field("loopback_only", &self.loopback_only)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl HexLink {
    /// Puts the listener up. `Ok` means the port is bound and being accepted on.
    pub fn start(config: &LinkConfig) -> Result<Self, LinkError> {
        let ip = if config.loopback_only {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        } else {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        };
        let listener = TcpListener::bind(SocketAddr::new(ip, config.port)).map_err(|e| {
            if e.kind() == io::ErrorKind::AddrInUse {
                LinkError::PortTaken(config.port)
            } else {
                LinkError::Io(e)
            }
        })?;
        listener.set_nonblocking(true).map_err(LinkError::Io)?;
        let port = listener.local_addr().map_err(LinkError::Io)?.port();
        let name = if config.device_name.trim().is_empty() {
            machine_name()
        } else {
            config.device_name.trim().to_owned()
        };
        let fingerprint = fingerprint_of(&name);
        let stop = Arc::new(AtomicBool::new(false));
        let peers = Arc::new(AtomicUsize::new(0));
        let (tx, events) = mpsc::channel();
        let thread = {
            let stop = Arc::clone(&stop);
            let peers = Arc::clone(&peers);
            let (name, fingerprint) = (name.clone(), fingerprint.clone());
            let allow_public = config.allow_public;
            thread::Builder::new()
                .name("hex-link-listener".to_owned())
                .spawn(move || {
                    accept_loop(
                        &listener,
                        &stop,
                        &peers,
                        &tx,
                        &name,
                        &fingerprint,
                        allow_public,
                    )
                })
                .map_err(LinkError::Io)?
        };
        Ok(Self {
            stop,
            thread: Some(thread),
            events,
            port,
            loopback_only: config.loopback_only,
            name,
            fingerprint,
            peers,
        })
    }

    /// The port in use (the free one chosen when `0` was asked for).
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn loopback_only(&self) -> bool {
        self.loopback_only
    }

    /// What this device is called to the others.
    pub fn device_name(&self) -> &str {
        &self.name
    }

    /// A short stable id for this device, shown beside its name (not a key).
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// How many peers are being spoken to right now.
    pub fn peers_now(&self) -> usize {
        self.peers.load(Ordering::Relaxed)
    }

    /// What happened since the last call.
    pub fn poll(&self) -> Vec<LinkEvent> {
        self.events.try_iter().collect()
    }

    /// Closes the port and waits for the listener to be gone. Safe to call twice.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // peers still mid-sentence have PEER_PATIENCE at most; give them a moment to leave
        let until = Instant::now() + Duration::from_millis(200);
        while self.peers.load(Ordering::Relaxed) > 0 && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn is_running(&self) -> bool {
        self.thread.is_some() && !self.stop.load(Ordering::SeqCst)
    }
}

impl Drop for HexLink {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(
    listener: &TcpListener,
    stop: &AtomicBool,
    peers: &Arc<AtomicUsize>,
    events: &Sender<LinkEvent>,
    name: &str,
    fingerprint: &str,
    allow_public: bool,
) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if !allow_public && !is_private(peer.ip()) {
                    let _ = events.send(LinkEvent::Contact {
                        peer,
                        outcome: Contact::Refused("a public address".to_owned()),
                    });
                    continue;
                }
                if peers.fetch_add(1, Ordering::SeqCst) >= MAX_PEERS {
                    peers.fetch_sub(1, Ordering::SeqCst);
                    let _ = events.send(LinkEvent::Contact {
                        peer,
                        outcome: Contact::Refused("too many peers".to_owned()),
                    });
                    continue;
                }
                let (events, peers, name, fingerprint) = (
                    events.clone(),
                    Arc::clone(peers),
                    name.to_owned(),
                    fingerprint.to_owned(),
                );
                let spawned = thread::Builder::new()
                    .name("hex-link-peer".to_owned())
                    .spawn({
                        let peers = Arc::clone(&peers);
                        move || {
                            let outcome = speak_to(stream, &name, &fingerprint);
                            let _ = events.send(LinkEvent::Contact { peer, outcome });
                            peers.fetch_sub(1, Ordering::SeqCst);
                        }
                    });
                if spawned.is_err() {
                    peers.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(ACCEPT_REST),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                let _ = events.send(LinkEvent::Failed(e.to_string()));
                thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

/// One peer: reads its first line and answers it.
fn speak_to(stream: TcpStream, name: &str, fingerprint: &str) -> Contact {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(PEER_PATIENCE));
    let _ = stream.set_write_timeout(Some(PEER_PATIENCE));
    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(e) => return Contact::Refused(e.to_string()),
    };
    let mut line = String::new();
    // `take` keeps a peer that never sends a newline from filling memory
    let mut reader = BufReader::new(io::Read::take(&stream, MAX_LINE as u64));
    if reader.read_line(&mut line).is_err() {
        return Contact::Refused("no first line".to_owned());
    }
    match parse_line(&line) {
        Some(Said::Hello(peer_name)) => {
            let hello = format!("{PROTOCOL} hello {} {fingerprint}\n", one_word(name));
            let refused =
                format!("{PROTOCOL} refused not-paired, pair this device from the Link window\n");
            let _ = writer.write_all(hello.as_bytes());
            let _ = writer.write_all(refused.as_bytes());
            let _ = writer.flush();
            Contact::Greeted { name: peer_name }
        }
        Some(Said::Ping) => {
            let _ = writer.write_all(format!("{PROTOCOL} pong\n").as_bytes());
            let _ = writer.flush();
            Contact::Pinged
        }
        None => {
            let _ = writer.write_all(format!("{PROTOCOL} refused not-link\n").as_bytes());
            Contact::Refused("not a HexRS Link greeting".to_owned())
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Said {
    Hello(String),
    Ping,
}

fn parse_line(line: &str) -> Option<Said> {
    let mut words = line.trim().split_whitespace();
    if words.next()? != PROTOCOL {
        return None;
    }
    match words.next()? {
        "hello" => {
            let name: String = words.collect::<Vec<_>>().join(" ");
            let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
            Some(Said::Hello(if name.is_empty() {
                "unnamed".to_owned()
            } else {
                name
            }))
        }
        "ping" => Some(Said::Ping),
        _ => None,
    }
}

/// Peers on a private network: loopback, RFC 1918, link-local, unique-local.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private(IpAddr::V4(v4));
            }
            v6 == Ipv6Addr::LOCALHOST
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// The machine's own name, `Hex` when it will not say.
pub fn machine_name() -> String {
    ["COMPUTERNAME", "HOSTNAME", "HOST"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.trim().is_empty()))
        .map_or_else(|| "HexRS".to_owned(), |v| v.trim().to_owned())
}

fn one_word(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .collect()
}

fn fingerprint_of(name: &str) -> String {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default()
        .hash(&mut hasher);
    let h = hasher.finish();
    format!(
        "{:04x}-{:04x}-{:04x}",
        (h >> 32) & 0xffff,
        (h >> 16) & 0xffff,
        h & 0xffff
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loopback(port: u16) -> LinkConfig {
        LinkConfig {
            port,
            loopback_only: true,
            device_name: "Test Box".to_owned(),
            ..LinkConfig::default()
        }
    }

    #[test]
    fn greets_and_refuses_the_unpaired() {
        let mut link = HexLink::start(&loopback(0)).expect("bind");
        let mut peer = TcpStream::connect((Ipv4Addr::LOCALHOST, link.port())).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        peer.write_all(b"HEXLINK/1 hello Laptop\n").unwrap();
        let mut reply = String::new();
        let mut reader = BufReader::new(peer);
        reader.read_line(&mut reply).unwrap();
        assert!(reply.starts_with("HEXLINK/1 hello Test_Box "), "{reply}");
        let mut next = String::new();
        reader.read_line(&mut next).unwrap();
        assert!(next.contains("refused not-paired"));
        let until = Instant::now() + Duration::from_secs(2);
        let mut seen = false;
        while Instant::now() < until && !seen {
            seen = link.poll().iter().any(|e| matches!(e, LinkEvent::Contact { outcome: Contact::Greeted { name }, .. } if name == "Laptop"));
            thread::sleep(Duration::from_millis(10));
        }
        assert!(seen);
        link.stop();
        assert!(!link.is_running());
    }

    #[test]
    fn pings_and_ignores_strangers() {
        let link = HexLink::start(&loopback(0)).unwrap();
        for (said, expect) in [
            ("HEXLINK/1 ping\n", "pong"),
            ("GET / HTTP/1.1\n", "refused not-link"),
        ] {
            let mut peer = TcpStream::connect((Ipv4Addr::LOCALHOST, link.port())).unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            peer.write_all(said.as_bytes()).unwrap();
            let mut reply = String::new();
            BufReader::new(peer).read_line(&mut reply).unwrap();
            assert!(reply.contains(expect), "{reply}");
        }
    }

    #[test]
    fn a_second_listener_on_the_port_says_so() {
        let first = HexLink::start(&loopback(0)).unwrap();
        match HexLink::start(&loopback(first.port())) {
            Err(LinkError::PortTaken(p)) => assert_eq!(p, first.port()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn private_ranges() {
        assert!(is_private("127.0.0.1".parse().unwrap()));
        assert!(is_private("192.168.1.9".parse().unwrap()));
        assert!(is_private("fd00::1".parse().unwrap()));
        assert!(!is_private("8.8.8.8".parse().unwrap()));
        assert!(!is_private("2001:4860::1".parse().unwrap()));
    }
}
