//! Where the list and the downloads come from, an address, a folder or an offline bundle.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::disk::{self, Writing};
use crate::fault::{Fault, Result};
use crate::list::{List, Pack, Signed, Trust};
use crate::names::Name;

/// A list is some ten thousand bytes. More than this is no list.
const LIST_MOST: u64 = 4 << 20;
/// The last bytes of a file for installing without a network, behind the length of its table.
const MARK: &[u8; 8] = b"HEXRS\x01\r\n";
/// Seconds between two tries. Whoever got something begins with the first again.
const WAITS: [u64; 5] = [1, 2, 5, 10, 20];

/// After so long without a single byte a connection is given up and opened again.
const SILENCE: Duration = Duration::from_secs(if cfg!(feature = "testing") { 10 } else { 20 });

/// The address of the list, in the newest release. A release may come without one, and then there is no update. The downloads themselves have
/// the address of their own release in the list, so a version that isn't the newest any more can still add modules and be repaired.
/// On macOS and Linux `hexrs-<system>.json` is taken by the small file in which a Hex without an installer looks for its update.
pub const LIST_ADDRESS: &str = if cfg!(windows) {
    "https://github.com/bogzxo/hex/releases/latest/download/hexrs-windows-x64.json"
} else if cfg!(target_os = "macos") {
    "https://github.com/bogzxo/hex/releases/latest/download/hexrs-files-macos-arm64.json"
} else {
    "https://github.com/bogzxo/hex/releases/latest/download/hexrs-files-linux-x64.json"
};

/// What somebody who waits sees and can say.
pub trait Talk {
    /// Something happened.
    fn say(&mut self, event: Event<'_>) {
        let _ = event;
    }

    /// Whether Cancel was pressed.
    fn stopped(&self) -> bool {
        false
    }
}

/// What happens.
#[derive(Clone, Debug, PartialEq)]
pub enum Event<'a> {
    /// So many bytes of all are here.
    Loaded {
        /// The bytes that are here.
        done: u64,
        /// The bytes there are to load.
        all: u64,
    },
    /// There is no connection. It goes on by itself.
    Waits {
        /// After so many seconds.
        seconds: u64,
        /// What the system said.
        why: &'a str,
    },
    /// The current download is for these modules and comes from outside the offline bundle.
    BundleDownload(&'a [&'a str]),
    /// A module is checked and in its place.
    InPlace(&'a str),
    /// A module is gone.
    Gone(&'a str),
    /// Something that isn't a fault, but should be known.
    Note(&'a str),
}

/// Says nothing and never stops.
pub struct Silent;

impl Talk for Silent {}

/// Where a list is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The address of the list. The signature is beside it with `.minisig` at its end.
    Web(String),
    /// The file of the list, with the downloads in the same folder.
    Folder(PathBuf),
    /// One file with a list and its offline downloads, see [`bundle`].
    Bundle(PathBuf),
}

/// The part of an address behind its last slash.
pub(crate) fn last(address: &str) -> &str {
    address.rsplit('/').next().unwrap_or_default()
}

/// Whether nobody but this computer can see what goes there.
pub(crate) fn on_this_computer(address: &str) -> bool {
    address.strip_prefix("http://127.0.0.1:").is_some_and(|rest| rest.bytes().take_while(|sign| *sign != b'/').all(|sign| sign.is_ascii_digit()))
}

/// Why a download ended early.
enum Broke {
    /// Worth another try.
    Again(String),
    /// Not worth one.
    For(Fault),
}

impl From<Fault> for Broke {
    fn from(fault: Fault) -> Self {
        Self::For(fault)
    }
}

impl Source {
    /// Reads what somebody typed or what was remembered.
    pub fn read(text: &str) -> Result<Self> {
        if text.starts_with("https://") || on_this_computer(text) {
            return Ok(Self::Web(text.into()));
        }
        let path = std::path::absolute(text).map_err(|error| Fault::File(text.into(), error))?;
        if text.contains("://") || !path.is_file() {
            return Err(Fault::Missing(text.into()));
        }
        Ok(if table(&path).is_ok() { Self::Bundle(path) } else { Self::Folder(path) })
    }

    /// Where updates come from if nobody says otherwise.
    pub fn usual() -> Result<Self> {
        #[cfg(feature = "testing")]
        return Self::read(&crate::process::variable(crate::testing::LIST).unwrap_or_default().to_string_lossy());
        #[cfg(not(feature = "testing"))]
        Self::read(LIST_ADDRESS)
    }

    /// The downloads that are attached to a program, if it is one for installing without a network.
    pub fn attached_to(program: &Path) -> Option<Self> {
        table(program).is_ok().then(|| Self::Bundle(program.into()))
    }

    /// The text that [`Source::read`] takes.
    pub fn text(&self) -> String {
        match self {
            Self::Web(address) => address.clone(),
            Self::Folder(path) | Self::Bundle(path) => path.to_string_lossy().into_owned(),
        }
    }

    /// Loads the list and its signature and checks them.
    pub fn list(&self, trust: &Trust) -> Result<Signed> {
        let (list, signature) = match self {
            Self::Web(address) => (address.clone(), format!("{address}.minisig")),
            Self::Folder(path) => (path.to_string_lossy().into_owned(), format!("{}.minisig", path.to_string_lossy())),
            Self::Bundle(_) => ("list".into(), "list.minisig".into()),
        };
        let signature = self.small(&signature)?;
        trust.open(self.small(&list)?, signature)
    }

    /// Modules whose files need at least one download missing from this offline bundle.
    pub fn missing_modules(&self, list: &List) -> Result<Vec<String>> {
        let Some(rows) = self.bundle_packs()? else { return Ok(Vec::new()) };
        let files: HashSet<_> = list.packs.iter().filter(|pack| {
            pack.from.is_none() && rows.get(last(&pack.address)) == Some(&pack.size)
        }).flat_map(|pack| pack.files.iter().copied()).collect();
        Ok(list.modules.iter().filter(|module| module.files.iter().any(|entry| !files.contains(&entry.sha256)))
            .map(|module| module.id.clone()).collect())
    }

    pub(crate) fn bundle_packs(&self) -> Result<Option<HashMap<String, u64>>> {
        let Self::Bundle(path) = self else { return Ok(None) };
        let rows = table(path).map_err(|error| disk::fault(path, error))?;
        Ok(Some(rows.into_iter().map(|row| (row.name, row.size)).collect()))
    }

    fn small(&self, address: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let (body, _) = self.open(address, 0).map_err(|broke| match broke {
            Broke::Again(why) => Fault::NoConnection(why),
            Broke::For(fault) => fault,
        })?;
        body.take(LIST_MOST + 1).read_to_end(&mut bytes).map_err(|error| Fault::NoConnection(error.to_string()))?;
        if bytes.len() as u64 > LIST_MOST { Err(Fault::BadList("it is too large".into())) } else { Ok(bytes) }
    }

    /// Opens a download at this byte, or at the beginning if the other side can't do that. It says which of the two it is.
    fn open(&self, address: &str, from: u64) -> std::result::Result<(Box<dyn Read>, u64), Broke> {
        let near = |path: &Path, error: io::Error| match error.kind() {
            io::ErrorKind::NotFound => Fault::Missing(path.display().to_string()),
            _ => disk::fault(path, error),
        };
        match self {
            Self::Web(list) => {
                let address = if address.contains("://") { address.to_owned() } else { format!("{}{address}", &list[..list.len() - last(list).len()]) };
                web(&address, from)
            }
            Self::Folder(list) => {
                let path = if Path::new(address).is_absolute() { address.into() } else { list.with_file_name(last(address)) };
                let mut file = File::open(&path).map_err(|error| near(&path, error))?;
                file.seek(SeekFrom::Start(from)).map_err(|error| near(&path, error))?;
                Ok((Box::new(file), from))
            }
            Self::Bundle(path) => {
                let name = last(address);
                let row = table(path).map_err(|error| near(path, error))?.into_iter().find(|row| row.name == name);
                let Some(row) = row else {
                    if address.starts_with("https://") || on_this_computer(address) {
                        return web(address, from);
                    }
                    return Err(Fault::Missing(format!("{name} in {}", path.display())).into());
                };
                let mut file = File::open(path).map_err(|error| near(path, error))?;
                let from = from.min(row.size);
                file.seek(SeekFrom::Start(row.at + from)).map_err(|error| near(path, error))?;
                Ok((Box::new(file.take(row.size - from)), from))
            }
        }
    }

    /// Loads a pack into this file and checks it. What a broken try left there is used. The file is there afterwards only if it is exactly
    /// what the list names. `seen` hears how many bytes are here.
    pub(crate) fn load(&self, pack: &Pack, to: &Path, talk: &mut dyn Talk, seen: &mut dyn FnMut(&mut dyn Talk, u64)) -> Result<()> {
        let (mut empty_tries, mut from_the_start) = (0, false);
        loop {
            let have = fs::metadata(to).map_or(0, |about| about.len());
            if have == 0 {
                from_the_start = true;
            }
            if have < pack.size {
                match self.go_on(pack, to, have, talk, seen) {
                    Ok(started) => from_the_start |= started == 0,
                    Err(Broke::For(fault)) => return Err(fault),
                    Err(Broke::Again(why)) => {
                        if fs::metadata(to).map_or(0, |about| about.len()) > have {
                            empty_tries = 0;
                        }
                        let Some(seconds) = WAITS.get(empty_tries) else { return Err(Fault::NoConnection(why)) };
                        empty_tries += 1;
                        talk.say(Event::Waits { seconds: *seconds, why: &why });
                        wait(Duration::from_secs(*seconds), talk)?;
                        continue;
                    }
                }
            }
            if disk::compare(to, pack.size, pack.sha256)? == disk::There::Same {
                return Ok(());
            }
            // Half of it may be from a try that ended with a power cut, or from a file that has changed since. Once more from the start.
            disk::remove(to)?;
            if from_the_start {
                return Err(Fault::NotOurs(pack.address.clone()));
            }
        }
    }

    /// Adds to the file what is missing, and says at which byte it began.
    fn go_on(&self, pack: &Pack, to: &Path, have: u64, talk: &mut dyn Talk, seen: &mut dyn FnMut(&mut dyn Talk, u64)) -> std::result::Result<u64, Broke> {
        let (mut body, from) = self.open(&pack.address, have)?;
        let mut file = if from > 0 { Writing::go_on(to)? } else { Writing::new(to)? };
        let (mut here, mut piece) = (from, vec![0; 64 * 1024]);
        seen(talk, here);
        while here < pack.size {
            if talk.stopped() {
                return Err(Fault::Stopped.into());
            }
            // One byte more than there may be shows a file that is too long.
            let most = piece.len().min((pack.size - here + 1).try_into().unwrap_or(usize::MAX));
            match body.read(&mut piece[..most]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Broke::Again(error.to_string())),
                Ok(0) => return Err(Broke::Again("the connection ended early".into())),
                Ok(read) => {
                    file.write(&piece[..read])?;
                    here += read as u64;
                    seen(talk, here.min(pack.size));
                }
            }
        }
        file.finish()?;
        Ok(from)
    }
}

/// Waits in small steps, so that Cancel works.
fn wait(time: Duration, talk: &dyn Talk) -> Result<()> {
    #[cfg(feature = "testing")]
    let time = time / crate::testing::hurry();
    let until = std::time::Instant::now() + time;
    while std::time::Instant::now() < until {
        if talk.stopped() {
            return Err(Fault::Stopped);
        }
        std::thread::sleep(Duration::from_millis(50).min(time));
    }
    Ok(())
}

fn web(address: &str, from: u64) -> std::result::Result<(Box<dyn Read>, u64), Broke> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(!on_this_computer(address))
        .http_status_as_error(false)
        .user_agent("HexRS-Setup")
        .max_redirects(5)
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        // A slow connection may take as long as it wants, one that says nothing any more may not.
        .timeout_per_read(Some(SILENCE))
        .build()
        .into();
    let mut request = agent.get(address);
    if from > 0 {
        request = request.header("Range", format!("bytes={from}-"));
    }
    let answer = request.call().map_err(|error| match error {
        ureq::Error::BadUri(_) | ureq::Error::RequireHttpsOnly(_) => Broke::For(Fault::Missing(address.into())),
        error => Broke::Again(why(&error)),
    })?;
    let status = answer.status().as_u16();
    let begins = || answer.headers().get("content-range")?.to_str().ok()?.strip_prefix("bytes ")?.split('-').next()?.parse::<u64>().ok();
    match status {
        200 => Ok((Box::new(answer.into_body().into_reader()), 0)),
        206 if begins() == Some(from) => Ok((Box::new(answer.into_body().into_reader()), from)),
        // It can't go on where we stopped. Then from the beginning.
        206 | 416 if from > 0 => web(address, 0),
        408 | 425 | 429 | 500..=599 => Err(Broke::Again(format!("the server answers {status}"))),
        _ => Err(Broke::For(Fault::Missing(format!("{address} ({status})")))),
    }
}

/// Why nothing answers, in words that don't come from the system. What is rare is said as the library says it.
fn why(error: &ureq::Error) -> String {
    let known = match error {
        ureq::Error::HostNotFound => "the server name wasn't found",
        ureq::Error::Timeout(_) => "the server doesn't answer",
        ureq::Error::Io(error) => match error.kind() {
            io::ErrorKind::ConnectionRefused => "the server refuses the connection",
            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted | io::ErrorKind::UnexpectedEof => "the connection was interrupted",
            io::ErrorKind::TimedOut => "the server doesn't answer",
            io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkDown => "the network isn't available",
            _ => return error.to_string(),
        },
        _ => return error.to_string(),
    };
    known.into()
}

/// A file inside a bundle.
#[derive(Serialize, Deserialize)]
struct Row {
    name: String,
    at: u64,
    size: u64,
}

/// Puts the list, its signature and these downloads into one file for installing without a network. It may be put behind a program too,
/// the table is found from the end. Nothing in it is trusted because of where it is, everything is checked as if it came from the network.
pub fn bundle(signed: &Signed, packs: &Path, to: &Path) -> io::Result<()> {
    let all: Vec<_> = signed.list().modules.iter().map(|module| module.id.clone()).collect();
    bundle_modules(signed, packs, to, &all)
}

/// Attaches the signed list and the whole downloads that have files of these modules.
pub fn bundle_modules(signed: &Signed, packs: &Path, to: &Path, modules: &[String]) -> io::Result<()> {
    let wanted: HashSet<_> = signed.list().entries(modules).map(|entry| entry.sha256).collect();
    let mut out = File::options().append(true).create(true).open(to)?;
    let (mut rows, mut at) = (Vec::new(), out.metadata()?.len());
    let mut add = |name: &str, body: &mut dyn Read| {
        let size = io::copy(body, &mut out)?;
        rows.push(Row { name: name.into(), at, size });
        at += size;
        io::Result::Ok(())
    };
    add("list", &mut signed.bytes())?;
    add("list.minisig", &mut signed.signature())?;
    for pack in signed.list().packs.iter().filter(|pack| pack.from.is_none() && pack.files.iter().any(|file| wanted.contains(file))) {
        add(last(&pack.address), &mut File::open(packs.join(last(&pack.address)))?)?;
    }
    let table = serde_json::to_vec(&rows)?;
    io::Write::write_all(&mut out, &[&table[..], &(table.len() as u64).to_le_bytes(), MARK].concat())?;
    out.sync_all()
}

fn table(path: &Path) -> io::Result<Vec<Row>> {
    table_in(path, 0, fs::metadata(path)?.len())
}

/// Whether a program that lies in another file, from this byte on, has downloads attached to it.
#[cfg(feature = "make")]
pub(crate) fn has_downloads(path: &Path, start: u64, size: u64) -> bool {
    table_in(path, start, size).is_ok()
}

/// Attaches a table without downloads to a program.
#[cfg(all(test, feature = "make"))]
pub(crate) fn attach_nothing(program: &Path) -> io::Result<()> {
    let mut out = File::options().append(true).open(program)?;
    io::Write::write_all(&mut out, &[&b"[]"[..], &2_u64.to_le_bytes(), MARK].concat())
}

fn table_in(path: &Path, start: u64, whole: u64) -> io::Result<Vec<Row>> {
    let none = || io::Error::new(io::ErrorKind::InvalidData, "it has no downloads in it");
    let mut file = File::open(path)?;
    let mut end = [0; 16];
    file.seek(SeekFrom::Start(start + whole.checked_sub(16).ok_or_else(none)?))?;
    file.read_exact(&mut end)?;
    let length = u64::from_le_bytes(end[..8].try_into().expect("eight bytes"));
    if &end[8..] != MARK || length > LIST_MOST || length + 16 > whole {
        return Err(none());
    }
    file.seek(SeekFrom::Start(start + whole - 16 - length))?;
    let rows: Vec<Row> = serde_json::from_reader(file.take(length))?;
    let fits = |row: &Row| Name::new(&*row.name).is_ok() && row.at.checked_add(row.size).is_some_and(|end| end <= whole);
    if rows.iter().all(fits) { Ok(rows) } else { Err(none()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_address_is_safe_and_for_this_system() {
        assert!(LIST_ADDRESS.starts_with("https://github.com/"));
        assert_eq!(last(LIST_ADDRESS), format!("hexrs-{}{}.json", if cfg!(windows) { "" } else { "files-" }, crate::list::PLATFORM));
        // An earlier Hex takes what begins like this for its own update.
        assert!(!last(LIST_ADDRESS).starts_with("hex-"));
    }

    #[test]
    fn only_this_computer_may_do_without_tls() {
        for good in ["http://127.0.0.1:80/stable.json", "https://example.com/stable.json"] {
            assert_eq!(Source::read(good).unwrap(), Source::Web(good.into()));
        }
        for bad in ["http://example.com/a", "http://127.0.0.1.example.com:80/a", "http://127.0.0.1:80@example.com/a", "http://127.0.0.1:x/a", "ftp://127.0.0.1:1/a", "file:///c:/a"] {
            assert!(Source::read(bad).is_err(), "{bad} went through");
        }
    }
}
