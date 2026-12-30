//! A release that was made and signed a moment ago, a server on this computer that can misbehave, and an installation in a folder of its own.
//! The key lives as long as the test and is never written anywhere.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::{fs, io};

use hexrs_setup::earlier::{ARCHIVE, ARCHIVE_PROGRAM, INSTALLER, RECORD};
use hexrs_setup::list::{List, Module, Notes, Trust};
use hexrs_setup::make::{Item, Recipe, make};
use hexrs_setup::names::{Digest, Name};
use hexrs_setup::source::{Source, bundle_modules};
use hexrs_setup::testing;
use minisign::KeyPair;

pub const SETUP: &str = env!("CARGO_BIN_EXE_hexrs-setup");
pub const START: &str = env!("CARGO_BIN_EXE_hexrs-start");
pub const STAND_IN: &str = env!("CARGO_BIN_EXE_stand-in");
pub const EXE: &str = std::env::consts::EXE_SUFFIX;
/// The folder of the earlier Hex and the name of its program.
pub const EARLIER: &str = "Hex";
pub use hexrs_setup::earlier::PROGRAM;
/// The folder of the settings, as Hex calls it on this system.
pub const SETTINGS: &str = if cfg!(target_os = "linux") { "hexrs" } else { "HexRS" };

pub fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

/// A key pair, and the public half as the program under test takes it.
pub struct Key(KeyPair);

impl Key {
    pub fn new() -> Self {
        Self(KeyPair::generate_unencrypted_keypair(Default::default()).unwrap())
    }

    pub fn public(&self) -> String {
        self.0.pk.to_base64()
    }

    pub fn sign(&self, bytes: &[u8]) -> String {
        minisign::sign(Some(&self.0.pk), &self.0.sk, bytes, Some("HexRS"), None).unwrap().into_string()
    }
}

/// What a version consists of. The large file stands for the player and is long enough to be cut in the middle.
pub struct Version {
    pub list: List,
    /// Its files, by their names in the folder of a version.
    pub files: PathBuf,
}

/// Several releases in one folder, as they would be published.
pub struct World {
    pub key: Key,
    /// What stands behind the signature of every list since the keys changed.
    pub changes: String,
    pub folder: tempfile::TempDir,
    pub versions: Vec<Version>,
    /// The releases have the installer in them and not something in its place.
    pub real_setup: bool,
    /// Each release has other starters than the one before.
    pub new_starters: bool,
    /// The release offers one module that is a separate download.
    pub bistro: bool,
    /// Its programs can't run and its files are short, for a test that installs some hundred times and starts nothing. Windows looks into
    /// every real program that is written, and that takes longer than all of the work.
    pub small: bool,
}

/// Bytes that don't get smaller when they are packed, and are the same in each run.
pub fn noise(seed: u64, length: usize) -> Vec<u8> {
    let mut state = seed | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u8
    };
    (0..length).map(|_| next()).collect()
}

/// A program that says its name and version. Two versions differ in a few bytes, as after a small repair.
fn stand_in(what: &str, version: &str) -> Vec<u8> {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    let mut bytes = BYTES.get_or_init(|| fs::read(STAND_IN).unwrap()).clone();
    bytes.extend(format!("|stand-in||{what} {version}|").bytes());
    bytes
}

impl World {
    pub fn new() -> Self {
        Self { key: Key::new(), changes: String::new(), folder: tempfile::tempdir().unwrap(), versions: Vec::new(), real_setup: false, new_starters: false, bistro: false, small: false }
    }

    pub fn small(versions: &[&str]) -> Self {
        let mut world = Self { small: true, ..Self::new() };
        versions.iter().for_each(|version| world.release(version));
        world
    }

    /// One release, or several that follow each other.
    pub fn with(versions: &[&str]) -> Self {
        let mut world = Self::new();
        versions.iter().for_each(|version| world.release(version));
        world
    }

    /// The published files, the list of the newest version among them.
    pub fn published(&self) -> PathBuf {
        self.folder.path().join("published")
    }

    pub fn list_file(&self) -> PathBuf {
        self.published().join("stable.json")
    }

    pub fn release(&mut self, version: &str) {
        self.release_with(version, |_| {});
    }

    /// Makes the next release and lets a test change its list before it is signed.
    pub fn release_with(&mut self, version: &str, change: impl FnOnce(&mut List)) {
        let serial = self.versions.len() as u64 + 1;
        let files = self.folder.path().join("files").join(version);
        let write = |path: &str, bytes: &[u8]| {
            let place = name(path).under(&files);
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::write(&place, bytes).unwrap();
            #[cfg(unix)]
            fs::set_permissions(&place, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        };
        let part = if self.small { 10 } else { 1 };
        let stand_in = |what: &str, version: &str| if self.small { format!("{what} {version}").into_bytes() } else { stand_in(what, version) };
        let mut player = noise(7, 700_000 / part);
        player.splice(300_000 / part..300_000 / part + 10, version.bytes().cycle().take(10));
        write(&format!("hex-ide{EXE}"), &stand_in("hex", version));
        // The real one has six million bytes, which every test would copy, and only one starts it from here.
        write(&format!("HexRS-Setup{EXE}"), &if self.real_setup { fs::read(SETUP).unwrap() } else { stand_in("setup", "1") });
        write("Assets/hex/extensions/plain.json", b"{}");
        write("Assets/hex/extensions/changes.json", version.as_bytes());
        let mut starter = if self.small { b"starter".to_vec() } else { fs::read(START).unwrap() };
        if self.new_starters {
            starter.extend(version.bytes());
        }
        write(&format!("top/bin/hex{EXE}"), &starter);
        write(&format!("top/HexRS-Setup{EXE}"), &starter);
        write(&format!("top/HexRS{EXE}"), &starter);
        write(&format!("hidl{EXE}"), &stand_in("hidl", version));
        write(&format!("top/bin/hidl{EXE}"), &starter);
        write("horizon-player.dat", &player);
        write("grounds/grass.jpg", &noise(9, 300_000 / part));
        write("targets/web/player.js", format!("// {version}").as_bytes());
        write("targets/web/player.wasm", &noise(11, 400_000 / part));
        let item = |path: &str| {
            let run = path.ends_with(EXE) && !path.contains(".json") && !path.contains(".js") && !path.contains(".dat");
            Item { name: name(path.strip_prefix("top/").unwrap_or(path)), from: name(path).under(&files), top: path.starts_with("top/"), run }
        };
        let module = |id: &str, needs: &[&str], restart: bool, paths: &[&str]| {
            let module = Module { id: id.into(), name: id.into(), about: format!("About {id}"), needs: needs.iter().map(|need| (*need).into()).collect(), always: id == "hexrs", restart, files: vec![] };
            (module, paths.iter().map(|path| item(&path.replace(".exe", EXE))).collect())
        };
        let mut recipe = Recipe {
            platform: hexrs_setup::list::PLATFORM.into(),
            serial,
            version: name(version),
            date: "2027-01-03".into(),
            notes: vec![Notes { title: "Better".into(), lines: vec![format!("This is {version}.")] }],
            starts: BTreeMap::from([("hex", "hex-ide.exe"), ("HexRS", "hex-ide.exe"), ("hidl", "hidl.exe"), ("HexRS-Setup", "HexRS-Setup.exe")].map(|(starter, program)| (starter.into(), name(&program.replace(".exe", EXE))))),
            modules: vec![
                module("hexrs", &[], false, &["hex-ide.exe", "HexRS-Setup.exe", "Assets/hex/extensions/plain.json", "Assets/hex/extensions/changes.json", "top/bin/hex.exe", "top/HexRS.exe", "top/HexRS-Setup.exe"]),
                module("hidl", &[], false, &["hidl.exe", "top/bin/hidl.exe"]),
                module("engine", &["hidl"], true, &["horizon-player.dat"]),
                module("grounds", &[], false, &["grounds/grass.jpg"]),
                module("browser", &["engine"], false, &["targets/web/player.js", "targets/web/player.wasm"]),
            ],
            level: 1,
        };
        if self.bistro {
            write("samples/bistro/project.hor", format!("Bistro {version}").as_bytes());
            write("samples/bistro/shared.json", b"{}");
            recipe.modules.push(module("bistro", &["engine"], false, &["samples/bistro/project.hor", "samples/bistro/shared.json"]));
        }
        let older: Vec<_> = self.versions.iter().rev().take(1).map(|old| (old.list.clone(), old.files.clone())).collect();
        let mut list = make(recipe, &older, &self.published()).unwrap();
        for pack in &list.packs {
            assert!(self.published().join(&pack.address).is_file(), "{pack:?} isn't there, of {:?}", list.packs);
        }
        change(&mut list);
        self.versions.push(Version { list: list.clone(), files });
        self.publish(&list);
    }

    /// The installer with the defaults in it, as it is in the package for an earlier Hex.
    pub fn offline(&self) -> PathBuf {
        let to = self.folder.path().join(format!("offline-{}{EXE}", fs::read_dir(self.folder.path()).unwrap().count()));
        if self.small { fs::write(&to, "installer").unwrap() } else { fs::copy(SETUP, &to).map(drop).unwrap() }
        let signed = Source::Folder(self.list_file()).list(&Trust::of_the_test(&self.key.public())).unwrap();
        let included: Vec<_> = signed.list().modules.iter().filter(|module| module.id != "bistro").map(|module| module.id.clone()).collect();
        bundle_modules(&signed, &self.published(), &to, &included).unwrap();
        to
    }

    /// From the next release on another key counts, as `hexrs-pack change` does it.
    pub fn changes_its_key(&mut self) {
        let next = Key::new();
        let number = self.changes.matches("hexrs-keys ").count() + 1;
        let line = format!("hexrs-keys {number} {} {}", self.versions.len() + 1, next.public());
        self.changes += &format!("{line}\n{}\n", self.key.sign(line.as_bytes()).trim_end());
        self.key = next;
    }

    /// Signs a list and puts it where the newest one is.
    pub fn publish(&self, list: &List) {
        self.publish_bytes(&serde_json::to_vec_pretty(list).unwrap());
    }

    pub fn publish_bytes(&self, bytes: &[u8]) {
        fs::write(self.list_file(), bytes).unwrap();
        fs::write(format!("{}.minisig", self.list_file().display()), self.key.sign(bytes) + &self.changes).unwrap();
    }

    pub fn version(&self, version: &str) -> &Version {
        self.versions.iter().find(|known| known.list.version.as_str() == version).unwrap()
    }
}

/// What a server does to a request, by the name of the file that is asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trick {
    /// Ends the connection after so many bytes, this many times.
    Cut { after: usize, times: u64 },
    /// Knows nothing of ranges and always sends everything.
    NoRanges,
    /// Says 206, but begins somewhere else.
    WrongRange,
    /// Answers with this number.
    Status(u16, u64),
    /// Sends other bytes than the file has.
    Changed,
    /// Sends one byte too many without saying so.
    TooLong,
    /// Sends so many bytes and then nothing more, but keeps the connection, this many times.
    Silent { after: usize, times: u64 },
    /// Sends everybody to another place, as GitHub does.
    Moved,
    /// Answers after so many milliseconds.
    Late(u64),
}

/// The files that were asked for, each with the byte it should begin at.
type Requests = Vec<(String, Option<u64>)>;

/// A server on this computer.
pub struct Server {
    pub address: String,
    pub requests: Arc<Mutex<Requests>>,
    pub sent: Arc<AtomicU64>,
    tricks: Arc<Mutex<Vec<(String, Trick, u64)>>>,
    ends: Arc<AtomicBool>,
}

impl Server {
    pub fn new(folder: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/stable.json", listener.local_addr().unwrap());
        let server = Self { address, requests: Arc::default(), sent: Arc::default(), tricks: Arc::default(), ends: Arc::default() };
        let (requests, sent, tricks, ends) = (server.requests.clone(), server.sent.clone(), server.tricks.clone(), server.ends.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if ends.load(Ordering::Relaxed) {
                    return;
                }
                let (folder, requests, sent, tricks) = (folder.clone(), requests.clone(), sent.clone(), tricks.clone());
                std::thread::spawn(move || drop(answer(stream, &folder, &requests, &sent, &tricks)));
            }
        });
        server
    }

    /// Does this to every file whose name ends like this. An empty name is every download, but not the list.
    pub fn plays(&self, file: &str, trick: Trick) -> &Self {
        self.tricks.lock().unwrap().push((file.into(), trick, 0));
        self
    }

    pub fn behaves(&self) {
        self.tricks.lock().unwrap().clear();
    }

    pub fn downloads(&self) -> Requests {
        self.requests.lock().unwrap().iter().filter(|(file, _)| file.ends_with(".zst")).cloned().collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address.trim_start_matches("http://").trim_end_matches("/stable.json"));
    }
}

fn answer(mut stream: TcpStream, folder: &Path, requests: &Mutex<Requests>, sent: &AtomicU64, tricks: &Mutex<Vec<(String, Trick, u64)>>) -> io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_lowercase();
    let file = head.split(' ').nth(1).unwrap_or_default().trim_start_matches('/').to_owned();
    let from = head.lines().find_map(|line| line.strip_prefix("range: bytes=")?.trim_end_matches('-').parse::<u64>().ok());
    requests.lock().unwrap().push((file.clone(), from));
    // The first one that fits and isn't used up.
    let plain = file.split('?').next().unwrap_or_default();
    let fits = |name: &str| if name.is_empty() { plain.ends_with(".zst") } else { plain.ends_with(name) };
    let trick = tricks.lock().unwrap().iter_mut().filter(|(name, ..)| fits(name)).find_map(|(_, trick, used)| {
        *used += 1;
        match trick {
            Trick::Cut { times, .. } | Trick::Silent { times, .. } | Trick::Status(_, times) if *used > *times => None,
            trick => Some(*trick),
        }
    });
    if trick == Some(Trick::Moved) && !file.starts_with("elsewhere/") {
        return stream.write_all(format!("HTTP/1.1 302 Found\r\nLocation: /elsewhere/{file}?key=a%20b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
    }
    let place = file.trim_start_matches("elsewhere/").split('?').next().unwrap_or_default();
    let Ok(mut bytes) = fs::read(folder.join(place)) else {
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    if let Some(Trick::Late(wait)) = trick {
        std::thread::sleep(std::time::Duration::from_millis(wait));
    }
    if let Some(Trick::Status(status, _)) = trick {
        return stream.write_all(format!("HTTP/1.1 {status} No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
    }
    if trick == Some(Trick::Changed) {
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
    }
    if trick == Some(Trick::TooLong) {
        bytes.push(0);
        stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")?;
        return stream.write_all(&bytes);
    }
    let whole = bytes.len();
    let from = from.filter(|_| trick != Some(Trick::NoRanges)).map(|from| from as usize);
    let head = match from {
        Some(from) if from >= whole => return stream.write_all(b"HTTP/1.1 416 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        Some(from) => {
            let says = if trick == Some(Trick::WrongRange) { 0 } else { from };
            bytes.drain(..from);
            format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {says}-{}/{whole}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", whole - 1, bytes.len())
        }
        None => format!("HTTP/1.1 200 OK\r\nContent-Length: {whole}\r\nConnection: close\r\n\r\n"),
    };
    stream.write_all(head.as_bytes())?;
    if let Some(Trick::Cut { after, .. } | Trick::Silent { after, .. }) = trick {
        bytes.truncate(after);
    }
    sent.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    stream.write_all(&bytes)?;
    if matches!(trick, Some(Trick::Silent { .. })) {
        // Until the other side gives up. A test that failed doesn't wait for longer.
        stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
        let _ = stream.read(&mut byte);
    }
    Ok(())
}

/// What a program said and how it ended.
#[derive(Debug)]
pub struct Said {
    pub code: i32,
    pub out: String,
    pub faults: String,
}

impl From<Output> for Said {
    fn from(output: Output) -> Self {
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        Self { code: output.status.code().unwrap_or(-1), out: text(output.stdout), faults: text(output.stderr) }
    }
}

impl Said {
    #[track_caller]
    pub fn well(self) -> Self {
        assert_eq!(self.code, 0, "{self:?}");
        self
    }

    /// A program of Hex ends like this, and needn't say anything.
    #[track_caller]
    pub fn badly_or_quietly(self, code: i32) -> Self {
        assert_eq!(self.code, code, "{self:?}");
        self
    }

    #[track_caller]
    pub fn badly(self, code: i32) -> Self {
        assert_eq!(self.code, code, "{self:?}");
        assert!(!self.faults.is_empty() || code == testing::STOPPED, "it didn't say why");
        self
    }
}

/// A person with a profile and a chosen folder, both in a folder of the test.
pub struct Person {
    pub place: tempfile::TempDir,
    pub root: PathBuf,
    pub from: String,
    key: String,
    /// See [`World::small`]. The program of an earlier Hex can't run either then.
    small: bool,
}

impl Person {
    /// Loads from the folder of the releases.
    pub fn new(world: &World) -> Self {
        Self::with(world, "HexRS", world.list_file().display().to_string())
    }

    pub fn with(world: &World, folder: &str, from: String) -> Self {
        let place = tempfile::tempdir().unwrap();
        let root = place.path().join(folder);
        fs::create_dir_all(place.path().join("profile/Local").join(SETTINGS).join("local_history")).unwrap();
        let person = Self { place, root, from, key: world.key.public(), small: world.small };
        fs::write(person.settings().join("settings.hor"), "of the user").unwrap();
        fs::write(person.settings().join("local_history/old.txt"), "an older text").unwrap();
        person
    }

    pub fn home(&self) -> PathBuf {
        self.place.path().join("profile")
    }

    pub fn settings(&self) -> PathBuf {
        self.home().join("Local").join(SETTINGS)
    }

    /// A program that knows only this profile.
    pub fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut command = Command::new(program.as_ref());
        for gone in ["HEX_RUST_DATA_DIR", "HEX_HOME", testing::LIST, testing::STOP, testing::POWER, testing::ROOM, testing::FREE, testing::SLOW] {
            command.env_remove(gone);
        }
        let temp = self.place.path().join("temp");
        fs::create_dir_all(&temp).unwrap();
        command.env(testing::HOME, self.home()).env(testing::KEY, &self.key).env(testing::HURRY, "500");
        command.env("TEMP", &temp).env("TMP", &temp).env("TMPDIR", &temp).current_dir(self.place.path());
        command
    }

    pub fn setup_command(&self, line: &str) -> Command {
        let mut command = self.command(SETUP);
        command.arg("--quiet").arg("--into").arg(&self.root).args(line.split_whitespace());
        if !["--uninstall", "--list", "--go-back"].iter().any(|what| line.contains(what)) {
            command.arg("--from").arg(&self.from);
        }
        command
    }

    /// Runs the quiet installer in the chosen folder, inside of the test. Windows looks at every program before it starts it, and that takes
    /// longer than all of the work. [`setup_command`](Self::setup_command) is the real one.
    pub fn setup(&self, line: &str) -> Said {
        self.setup_with(line, &[])
    }

    /// The same with more variables, such as one that ends it in the middle.
    pub fn setup_with(&self, line: &str, more: &[(&str, String)]) -> Said {
        self.here(&self.setup_command(line), more)
    }

    /// Runs the installer inside of the test as this command would start it.
    pub fn here(&self, command: &Command, more: &[(&str, String)]) -> Said {
        let arguments: Vec<_> = command.get_args().map(|argument| argument.to_str().unwrap().to_owned()).collect();
        self.inside(command.get_program().as_ref(), more, |out, faults| hexrs_setup::cli::main(&arguments, out, faults))
    }

    fn inside(&self, own: &Path, more: &[(&str, String)], act: impl FnOnce(&mut Vec<u8>, &mut Vec<u8>) -> i32) -> Said {
        let known = self.command(own);
        let mut variables: BTreeMap<_, _> = known.get_envs().filter_map(|(name, value)| Some((name.to_str()?.to_owned(), value?.to_owned()))).collect();
        variables.extend(more.iter().map(|(name, value)| ((*name).to_owned(), value.into())));
        let (mut out, mut faults) = (Vec::new(), Vec::new());
        let code = testing::inside(own, variables, || act(&mut out, &mut faults)).unwrap_or(testing::STOPPED);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        Said { code, out: text(out), faults: text(faults) }
    }

    /// Does what a starter does until it has found the program, and says which version that is.
    pub fn start_here(&self, more: &[(&str, String)]) -> Said {
        self.inside(&self.starter("bin/hex"), more, |out, faults| match hexrs_setup::start::choose(&self.installed(), "hex", true, &self.trust()) {
            Ok(start) => {
                assert!(start.program.is_file(), "{start:?}");
                writeln!(out, "hex {} ", start.version).unwrap();
                0
            }
            Err(fault) => {
                writeln!(faults, "{fault}").unwrap();
                fault.code()
            }
        })
    }

    /// The version that a starter would start now.
    #[track_caller]
    pub fn starts_here(&self, version: &str) {
        let said = self.start_here(&[]).well();
        assert_eq!(said.out, format!("hex {version} \n"), "{said:?}");
    }

    /// HexRS tells that it runs. What it starts then is only written down.
    #[track_caller]
    pub fn runs_well_here(&self) {
        self.inside(&self.starter("bin/hex"), &[], |_, _| hexrs_setup::start::runs_well(&self.installed(), &self.trust()).map_or_else(|fault| fault.code(), |_| 0)).well();
    }

    pub fn starter(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}{EXE}"))
    }

    /// Starts something as a shortcut or a terminal would, and says what came out of it.
    pub fn start(&self, starter: &str) -> Said {
        self.command(self.starter(starter)).arg("--version").output().unwrap().into()
    }

    /// The version of HexRS that starts now.
    #[track_caller]
    pub fn starts(&self, version: &str) {
        let said = self.start("bin/hex").well();
        assert!(said.out.starts_with(&format!("hex {version} ")), "not {version}: {said:?}");
    }

    /// Starts something that runs until [`Runs::ends`].
    pub fn stays(&self, program: PathBuf) -> Runs {
        let until = self.place.path().join(format!("stays-{}", self.place.path().read_dir().unwrap().count()));
        fs::write(&until, "").unwrap();
        let mut child = self.command(program).arg(format!("--stay={}", until.display())).stdout(std::process::Stdio::piped()).spawn().unwrap();
        // It has said its name, so it is there.
        let mut said = [0];
        child.stdout.as_mut().unwrap().read_exact(&mut said).unwrap();
        Runs { child, until }
    }

    /// HexRS tells that it runs, as it does after ten seconds.
    pub fn runs_well(&self) {
        hexrs_setup::start::runs_well(&self.installed(), &self.trust()).unwrap();
    }

    pub fn installed(&self) -> hexrs_setup::state::Home {
        hexrs_setup::state::Home::new(&self.root).unwrap()
    }

    pub fn trust(&self) -> hexrs_setup::list::Trust {
        hexrs_setup::list::Trust::of_the_test(&self.key)
    }

    pub fn state(&self) -> hexrs_setup::state::State {
        self.installed().state(&self.trust()).unwrap()
    }

    /// Hex has looked for an update so many hours ago, or in the future.
    pub fn has_looked(&self, hours: i64) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let state = hexrs_setup::state::State { looked: Some(now.saturating_add_signed(-hours * 3600)), ..self.state() };
        let body = serde_json::to_vec_pretty(&state).unwrap();
        fs::write(self.root.join("setup/state"), [Digest::of(&body).to_string().as_bytes(), b"\n", &body].concat()).unwrap();
    }

    pub fn current(&self) -> PathBuf {
        self.root.join("versions").join(self.state().current.unwrap().as_str())
    }

    pub fn state_is_there(&self) -> bool {
        self.installed().state(&self.trust()).is_ok_and(|state| state.current.is_some())
    }

    /// What was asked of the system, or nothing.
    pub fn entries(&self) -> Option<hexrs_setup::system::Entries> {
        serde_json::from_slice(&fs::read(self.home().join("entries.json")).ok()?).unwrap()
    }

    pub fn recycled(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.home().join("recycled")).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    /// Compares every file of a version with what was released, byte for byte, and that there is nothing else.
    #[track_caller]
    pub fn is_exactly(&self, world: &World, folder: &str, version: &str, modules: &[&str]) {
        let version = world.version(version);
        let folder = self.root.join("versions").join(folder);
        let mut expected: Vec<PathBuf> = ["hexrs-files.json", "hexrs-files.json.minisig"].map(PathBuf::from).to_vec();
        for module in version.list.modules.iter().filter(|module| modules.contains(&module.id.as_str())) {
            for entry in &module.files {
                let place = if entry.top { name(&format!("top/{}", entry.name)) } else { entry.name.clone() };
                let bytes = fs::read(place.under(&folder)).unwrap_or_else(|error| panic!("{place}: {error}"));
                assert_eq!(Digest::of(&bytes), entry.sha256, "{place} is damaged");
                expected.push(place.under(Path::new("")));
            }
        }
        let mut there = files(&folder);
        there.sort();
        expected.sort();
        assert_eq!(there, expected);
    }
}

/// The files of the program of an earlier Hex.
fn program_files(small: bool) -> Vec<(String, Vec<u8>)> {
    let files = [
        (PROGRAM.to_owned(), if small { b"earlier 4.0.9".to_vec() } else { stand_in("earlier", "4.0.9") }),
        (format!("installer/{INSTALLER}"), b"the earlier installer".to_vec()),
        ("x64/OpenConsole.exe".to_owned(), b"a console".to_vec()),
        ("Assets/themes/dark.hor".to_owned(), b"let dark = 1;".to_vec()),
        ("Assets/icon.png".to_owned(), noise(5, 3000)),
        ("readme.txt".to_owned(), Vec::new()),
    ];
    files.to_vec()
}

/// What a person keeps in the folder of an earlier Hex. The last one lies among the files of the program.
const KEPT: [(&str, &str); 7] = [
    ("settings/settings.hor", "let settings = { editor: { tab_size: 3 } };"),
    ("settings/keys.hor", "let keys = {};"),
    ("data/agents/chat.json", "a chat"),
    ("data/modules/mine/notes.txt", "not a module"),
    ("extensions/mine/extension.json", "{}"),
    ("layouts/wide.hor", "let layout = {};"),
    ("Assets/themes/mine.hor", "let mine = 1;"),
];

/// A module that the earlier Hex has loaded.
const LOADED: [(&str, &str); 3] = [("data/modules/photos/active.txt", "1.0.0"), ("data/modules/photos/1.0.0/module.json", "{}"), ("data/modules/photos/1.0.0/photos.dll", "code")];

const NUMBER: &str = "0123456789abcdef0123456789abcdef";

fn write_all<'f>(folder: &Path, files: impl IntoIterator<Item = (&'f str, &'f [u8])>) {
    for (name, bytes) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        runnable(&path);
    }
}

/// Linux and macOS start only what is marked as a program.
pub fn runnable(path: &Path) {
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let _ = path;
}

/// What an archive for Linux up to 5.1 has in it, without the file that names the others.
const ARCHIVED: [(&str, &str); 5] = [("Assets/hex/extensions/changes.json", "of 5.1"), ("share/hex-ide.svg", "a sun"), ("LICENSE", "MIT"), ("hidl", "a compiler"), ("licences/Crates.txt", "crates")];

/// A Hex from an archive for Linux, in any folder.
impl Person {
    pub fn has_archive(&self, root: &Path) {
        write_all(root, ARCHIVED.map(|(name, text)| (name, text.as_bytes())));
        fs::copy(STAND_IN, root.join(ARCHIVE_PROGRAM)).unwrap();
        fs::write(root.join("my notes.txt"), "mine").unwrap();
        let names: Vec<_> = ARCHIVED.iter().map(|(name, _)| *name).chain([ARCHIVE_PROGRAM]).collect();
        fs::write(root.join(ARCHIVE), names.join("\n") + "\n").unwrap();
    }

    #[track_caller]
    pub fn archive_is_whole(&self, root: &Path) {
        for (name, text) in ARCHIVED {
            assert!(fs::read_to_string(root.join(name)).is_ok_and(|there| there == text), "{name} is gone or changed");
        }
        assert!(root.join(ARCHIVE).is_file() && fs::read(root.join(ARCHIVE_PROGRAM)).unwrap() == fs::read(STAND_IN).unwrap());
    }

    #[track_caller]
    pub fn archive_is_gone(&self, root: &Path) {
        for name in ARCHIVED.iter().map(|(name, _)| *name).chain([ARCHIVE_PROGRAM, ARCHIVE, "Assets", "share", "licences"]) {
            assert!(fs::symlink_metadata(root.join(name)).is_err(), "{name} is left");
        }
        assert_eq!(fs::read_to_string(root.join("my notes.txt")).unwrap(), "mine");
        assert!(self.settings().join("settings.hor").is_file() && self.recycled().is_empty(), "{:?}", self.recycled());
    }
}

/// An earlier Hex and what becomes of it.
impl Person {
    /// The folder of an earlier Hex, beside the one of this one.
    pub fn earlier(&self, folder: &str) -> PathBuf {
        self.place.path().join(folder)
    }

    /// Writes what the installer of 4.0.9 writes, and what its owner keeps there.
    pub fn has_earlier(&self, folder: &str) {
        let (root, program) = (self.earlier(folder), program_files(self.small));
        write_all(&root, program.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())));
        self.keeps_things(folder);
        let names: Vec<_> = program.iter().map(|(name, _)| name.as_str()).collect();
        let choices = serde_json::json!({ "desktop_hex": true, "desktop_dusk": false, "application_menu": false, "menu_dusk": true, "windows_app_paths": true, "windows_explorer_menu": true, "windows_file_types": true, "modules": { "photos": true } });
        let record = serde_json::json!({ "product": "bogzxo.Hex", "schema": 1, "version": "v4.0.9", "channel": "stable", "integration": choices, "files": names });
        fs::write(root.join(RECORD), record.to_string()).unwrap();
        self.earlier_is_listed(&[folder]);
    }

    /// What its owner and its modules have put into its folder.
    pub fn keeps_things(&self, folder: &str) {
        write_all(&self.earlier(folder), KEPT.iter().chain(&LOADED).map(|(name, text)| (*name, text.as_bytes())));
    }

    /// These are in the list of apps.
    pub fn earlier_is_listed(&self, folders: &[&str]) {
        let endings = vec![".cs".to_owned(), ".rs".to_owned()];
        testing::StandIn::new(self.home()).enter_earlier(&folders.iter().map(|folder| (self.earlier(folder), endings.clone())).collect());
    }

    pub fn listed_earlier(&self) -> Vec<PathBuf> {
        testing::StandIn::new(self.home()).earlier_entries().into_keys().collect()
    }

    /// What the updater of 4.0.9 starts, with a folder that was open.
    pub fn update_of_earlier(&self, installer: &Path) -> Command {
        let mut command = self.command(installer);
        command.arg("--target").arg(self.earlier(EARLIER)).args("--update --version v5.0.0 --channel stable --wait-pid 1 --wait-start 638000000000000000 --restart-folder".split(' '));
        command.arg(self.project()).args(["--restart-user", "S-1-5-21-1", "--package"]).arg(self.place.path().join("hex-update-package.zip"));
        command
    }

    /// A project that is somewhere else.
    pub fn project(&self) -> PathBuf {
        let project = self.place.path().join("my project");
        fs::create_dir_all(&project).unwrap();
        project
    }

    /// Every file of the earlier program is there, its notes and its modules too.
    #[track_caller]
    pub fn earlier_is_whole(&self, folder: &str) {
        let root = self.earlier(folder);
        for (name, bytes) in program_files(self.small) {
            assert!(fs::read(root.join(&name)).is_ok_and(|there| there == bytes), "{name} is gone or changed");
        }
        for (name, text) in LOADED {
            assert_eq!(fs::read_to_string(root.join(name)).unwrap(), text);
        }
        assert!(root.join(RECORD).is_file());
        assert!(self.listed_earlier().contains(&root), "its entries are gone");
    }

    /// Nothing of the program is there any more, and it isn't in the list of apps.
    #[track_caller]
    pub fn earlier_is_gone(&self, folder: &str) {
        let root = self.earlier(folder);
        let mut expected: Vec<_> = KEPT.iter().map(|(name, _)| name.split('/').collect::<PathBuf>()).collect();
        expected.sort();
        assert_eq!(files(&root), expected);
        assert!(!root.join("installer").exists() && !root.join("x64").exists(), "an empty folder is left");
        assert!(!self.listed_earlier().contains(&root), "its entries are still there");
        assert!(self.recycled().iter().any(|name| name.ends_with("-photos")), "{:?}", self.recycled());
    }

    #[track_caller]
    pub fn kept_all(&self, folder: &str) {
        for (name, text) in KEPT {
            assert_eq!(fs::read_to_string(self.earlier(folder).join(name)).unwrap(), text, "{name}");
        }
    }

    /// What broken updates of the earlier Hex have left.
    pub fn has_leftovers(&self) {
        let copy = self.place.path().join(format!("{EARLIER}.previous-{NUMBER}"));
        write_all(&copy, [("Hex.exe", &b"3.9.0"[..]), ("Assets/old.txt", b"old"), (RECORD, br#"{"product":"bogzxo.Hex","schema":1,"files":["Hex.exe","Assets/old.txt"]}"#)]);
        let theirs = self.place.path().join(format!("{EARLIER}.stage-{NUMBER}"));
        write_all(&theirs, [("settings/settings.hor", &b"older settings"[..])]);
        fs::write(self.place.path().join(format!("{EARLIER}.install-lock")), "").unwrap();
        let name = format!("hex-setup-{NUMBER}");
        let temp = self.place.path().join("temp");
        write_all(&temp.join(&name), [(INSTALLER, &b"ours"[..]), ("hex-update-package.zip", b"package"), (".hex-setup-copy", name.as_bytes())]);
        // The same name, but not marked by the earlier Hex.
        write_all(&temp.join(format!("hex-setup-{}", NUMBER.replace('0', "1"))), [("theirs.txt", &b"theirs"[..])]);
    }

    #[track_caller]
    pub fn leftovers_are_gone(&self) {
        let place = self.place.path();
        assert!(!place.join(format!("{EARLIER}.previous-{NUMBER}")).exists());
        assert!(!place.join(format!("{EARLIER}.install-lock")).exists());
        assert_eq!(fs::read_to_string(place.join(format!("{EARLIER}.stage-{NUMBER}/settings/settings.hor"))).unwrap(), "older settings");
        assert_eq!(files(&place.join("temp")), [PathBuf::from(format!("hex-setup-{}", NUMBER.replace('0', "1"))).join("theirs.txt")]);
    }

    /// HexRS is started and runs for long enough. What it starts then goes on by itself.
    #[track_caller]
    pub fn runs_well_by_itself(&self) {
        let said: Said = self.command(self.starter("bin/hex")).arg("--runs-well").output().unwrap().into();
        said.well();
    }

    /// Hex tells for the first time since its start that it runs, and asks for an update in the same breath. Everything happens in programs of
    /// their own, as on the computer of a person.
    #[track_caller]
    pub fn tells_that_it_runs(&self, address: &str, more: &[(&str, String)]) -> serde_json::Value {
        let mut command = self.command(self.starter("HexRS-Setup"));
        command.args(["--quiet", "--status", "--ran", "--daily"]).env(testing::LIST, address).envs(more.iter().map(|(name, value)| (*name, value)));
        let said = Said::from(command.output().unwrap()).well();
        serde_json::from_str(said.out.lines().last().unwrap()).unwrap()
    }

    /// All programs of the test that were started for this person, with what they were given.
    pub fn started(&self) -> Vec<String> {
        fs::read_to_string(self.home().join("started.txt")).unwrap_or_default().lines().map(|line| line.trim_end().to_owned()).collect()
    }
}

/// Waits for something that another program does by itself.
#[track_caller]
pub fn until(what: &str, is: impl Fn() -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !is() {
        assert!(std::time::Instant::now() < end, "it didn't happen that {what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A program that was started and hasn't ended.
pub struct Runs {
    child: std::process::Child,
    until: PathBuf,
}

impl Runs {
    pub fn ends(mut self) {
        fs::remove_file(&self.until).unwrap();
        self.child.wait().unwrap();
    }

    /// The file that keeps it running.
    pub fn until(&self) -> &Path {
        &self.until
    }
}

impl Drop for Runs {
    /// A test that failed leaves no program behind.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.until);
        let _ = self.child.wait();
    }
}

/// All files below a folder.
pub fn files(folder: &Path) -> Vec<PathBuf> {
    fn walk(folder: &Path, above: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = above.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() { walk(&entry.path(), &path, files) } else { files.push(path) }
        }
    }
    let mut all = Vec::new();
    walk(folder, Path::new(""), &mut all);
    all.sort();
    all
}

pub const ALL: [&str; 5] = ["hexrs", "hidl", "engine", "grounds", "browser"];
