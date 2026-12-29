//! What only tests have. This module isn't in a release, the crate doesn't compile with it there.
//!
//! The program under test runs on its own and reads from its environment what shall happen to it. Or it runs [`inside`] of the test, which
//! starts no program and so can try each of a thousand cases.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};

use crate::list::Trust;
use crate::state::Home;
use crate::system::{Entries, System};

/// The program ended because the test wanted it to.
pub const STOPPED: i32 = 77;

/// Before which change the program ends, counted from 0.
pub const STOP: &str = "HEXRS_TEST_STOP";
/// If it is there too, everything is lost that wasn't on the disk yet.
pub const POWER: &str = "HEXRS_TEST_POWER";
/// How many bytes can be written before the disk is full. It is below zero if even the room of files that were deleted isn't enough.
pub const ROOM: &str = "HEXRS_TEST_ROOM";
/// What the disk says is free, before anything is written.
pub const FREE: &str = "HEXRS_TEST_FREE";
/// How many milliseconds the disk needs for each change.
pub const SLOW: &str = "HEXRS_TEST_SLOW";
/// The public key that counts in this test.
pub const KEY: &str = "HEXRS_TEST_KEY";
/// The address of the list if nobody names one.
pub const LIST: &str = "HEXRS_TEST_LIST";
/// The folder that stands for the user's profile.
pub const HOME: &str = "HEXRS_TEST_HOME";
/// Waits between two tries are this many times shorter.
pub const HURRY: &str = "HEXRS_TEST_HURRY";

/// One run of a program under test.
struct Run {
    stop: Option<u64>,
    power: bool,
    room: Option<AtomicI64>,
    steps: AtomicU64,
    in_cache: Mutex<BTreeSet<PathBuf>>,
    /// Paths that are the same file. Deleting one of them gives no room back as long as there is another.
    links: Mutex<Vec<BTreeSet<PathBuf>>>,
    /// The file that it takes for its own and its environment, if it runs inside of a test.
    inside: Option<(PathBuf, BTreeMap<String, OsString>)>,
}

impl Run {
    fn new(inside: Option<(PathBuf, BTreeMap<String, OsString>)>) -> Self {
        let text = |name: &str| match &inside {
            Some((_, variables)) => variables.get(name).cloned(),
            None => std::env::var_os(name),
        };
        let number = |name: &str| text(name)?.to_str()?.parse::<u64>().ok();
        let (stop, power, room) = (number(STOP), text(POWER).is_some(), text(ROOM).and_then(|room| Some(AtomicI64::new(room.to_str()?.parse().ok()?))));
        Self { stop, power, room, steps: AtomicU64::new(0), in_cache: Mutex::default(), links: Mutex::default(), inside }
    }
}

thread_local! {
    static INSIDE: RefCell<Option<Arc<Run>>> = const { RefCell::new(None) };
}

fn run() -> Arc<Run> {
    static PROCESS: OnceLock<Arc<Run>> = OnceLock::new();
    INSIDE.with_borrow(Clone::clone).unwrap_or_else(|| PROCESS.get_or_init(|| Arc::new(Run::new(None))).clone())
}

/// What a run inside of a test is ended with.
struct Stopped;

/// Runs a part of the program on this thread, as if it had been started from `own` with these variables. It gives back nothing if it was
/// ended in the middle.
pub fn inside<T>(own: &Path, variables: BTreeMap<String, OsString>, act: impl FnOnce() -> T) -> Option<T> {
    INSIDE.set(Some(Arc::new(Run::new(Some((own.into(), variables))))));
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(act));
    INSIDE.set(None);
    match done {
        Ok(done) => Some(done),
        Err(why) if why.is::<Stopped>() => None,
        Err(why) => std::panic::resume_unwind(why),
    }
}

/// The file that a run inside of a test takes for its own.
pub(crate) fn own() -> Option<PathBuf> {
    INSIDE.with_borrow(|run| Some(run.as_ref()?.inside.as_ref()?.0.clone()))
}

pub(crate) fn variable(name: &str) -> Option<OsString> {
    match &run().inside {
        Some((_, variables)) => variables.get(name).cloned(),
        None => std::env::var_os(name),
    }
}

/// Writes down what would have been started.
pub(crate) fn launched(command: &Command) -> io::Result<()> {
    let arguments: Vec<_> = command.get_args().map(|argument| argument.to_string_lossy()).collect();
    let home = PathBuf::from(variable(HOME).expect("a test has a folder"));
    let mut started = OpenOptions::new().append(true).create(true).open(home.join("started.txt"))?;
    writeln!(started, "launched {} {}", command.get_program().to_string_lossy(), arguments.join(" "))
}

fn number(name: &str) -> Option<u64> {
    variable(name)?.to_str()?.parse().ok()
}

/// The next change is about to happen.
pub(crate) fn step() {
    if let Some(wait) = number(SLOW) {
        std::thread::sleep(std::time::Duration::from_millis(wait));
    }
    if is_the_one(&run()) {
        end();
    }
}

fn is_the_one(run: &Run) -> bool {
    run.stop.is_some_and(|stop| run.steps.fetch_add(1, Ordering::Relaxed) == stop)
}

/// Ends without cleaning up, as a program does that is ended from outside.
fn end() -> ! {
    let run = run();
    if run.power {
        // After a power cut NTFS knows how long a file is, but its new blocks are empty, or it still has its old length.
        for (at, path) in run.in_cache.lock().unwrap().iter().enumerate() {
            let length = fs::metadata(path).map_or(0, |about| about.len());
            if let Ok(mut file) = OpenOptions::new().write(true).truncate(true).open(path)
                && (at as u64 + run.stop.unwrap_or(0)).is_multiple_of(2)
            {
                let _ = file.write_all(&vec![0; length as usize]);
            }
        }
    }
    if run.inside.is_some() {
        // This only closes the files and gives the locks back, as Windows does it with a program that has ended.
        std::panic::resume_unwind(Box::new(Stopped));
    }
    std::process::exit(STOPPED);
}

/// Writes a piece, or the first half of it before the program ends or the disk is full.
pub(crate) fn write(file: &mut File, piece: &[u8]) -> io::Result<()> {
    let run = run();
    if is_the_one(&run) {
        let _ = file.write_all(&piece[..piece.len() / 2]);
        end();
    }
    if let Some(room) = &run.room {
        let left = room.fetch_sub(piece.len() as i64, Ordering::Relaxed);
        if left < piece.len() as i64 {
            let fits = left.max(0);
            room.store(0, Ordering::Relaxed);
            file.write_all(&piece[..fits as usize])?;
            return Err(io::ErrorKind::StorageFull.into());
        }
    }
    file.write_all(piece)
}

pub(crate) fn unsafe_yet(path: &Path) {
    run().in_cache.lock().unwrap().insert(path.to_path_buf());
}

pub(crate) fn safe_now(path: &Path) {
    run().in_cache.lock().unwrap().remove(path);
}

pub(crate) fn renamed(from: &Path, to: &Path) {
    let run = run();
    let mut cache = run.in_cache.lock().unwrap();
    if cache.remove(from) {
        cache.insert(to.to_path_buf());
    }
}

pub(crate) fn linked(from: &Path, to: &Path) {
    let run = run();
    let mut links = run.links.lock().unwrap();
    match links.iter_mut().find(|same| same.contains(from)) {
        Some(same) => drop(same.insert(to.into())),
        None => links.push([from, to].map(Path::to_path_buf).into()),
    }
}

pub(crate) fn freed(path: &Path, bytes: u64) {
    safe_now(path);
    let run = run();
    let is_last = run.links.lock().unwrap().iter_mut().find(|same| same.contains(path)).is_none_or(|same| same.remove(path) && same.is_empty());
    if let Some(room) = run.room.as_ref().filter(|_| is_last) {
        room.fetch_add(bytes as i64, Ordering::Relaxed);
    }
}

/// Says of an installation that was copied to another folder which earlier Hex it replaces.
pub fn replaces(home: &Home, trust: &Trust, earlier: Vec<PathBuf>) {
    home.change(trust, |state| state.earlier = earlier).unwrap();
}

/// How much shorter waits are.
pub(crate) fn hurry() -> u32 {
    number(HURRY).unwrap_or(1).max(1) as u32
}

/// Stands for shortcuts, the search path, the list of apps and the Recycle Bin. It writes down what it was asked for.
pub struct StandIn {
    home: PathBuf,
}

impl StandIn {
    /// Keeps its files in this folder.
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    /// The one that the environment names. Without one a test program does nothing at all.
    pub fn of_the_test() -> Self {
        Self::new(variable(HOME).expect("a program for tests runs only in a folder of a test"))
    }

    /// Writes down that an earlier Hex has its entries, with the endings for which it is offered.
    pub fn enter_earlier(&self, all: &BTreeMap<PathBuf, Vec<String>>) {
        fs::write(self.home.join("earlier.json"), serde_json::to_vec_pretty(all).unwrap()).unwrap();
    }

    /// The earlier ones that still have their entries.
    pub fn earlier_entries(&self) -> BTreeMap<PathBuf, Vec<String>> {
        fs::read(self.home.join("earlier.json")).map_or_else(|_| BTreeMap::new(), |bytes| serde_json::from_slice(&bytes).unwrap())
    }
}

impl System for StandIn {
    fn free(&self, folder: &Path) -> io::Result<u64> {
        number(FREE).map_or_else(|| fs4::available_space(folder), Ok)
    }

    fn recycle(&self, path: &Path) -> Result<(), String> {
        step();
        let bin = self.home.join("recycled");
        fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let place = (0..).map(|copy| bin.join(format!("{copy}-{name}"))).find(|place| !place.exists()).unwrap();
        fs::rename(path, place).map_err(|error| error.to_string())
    }

    fn enter(&self, entries: &Entries) -> Result<(), String> {
        fs::write(self.home.join("entries.json"), serde_json::to_vec_pretty(entries).unwrap()).map_err(|error| error.to_string())
    }

    fn withdraw(&self, _root: &Path) -> Result<(), String> {
        match fs::remove_file(self.home.join("entries.json")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    fn installed(&self) -> Option<PathBuf> {
        let entries: Entries = serde_json::from_slice(&fs::read(self.home.join("entries.json")).ok()?).unwrap();
        Some(entries.root)
    }

    fn earlier(&self) -> Vec<PathBuf> {
        self.earlier_entries().into_keys().collect()
    }

    fn earlier_endings(&self, root: &Path) -> Vec<String> {
        self.earlier_entries().remove(root).unwrap_or_default()
    }

    fn withdraw_earlier(&self, root: &Path) -> Result<(), String> {
        step();
        let mut all = self.earlier_entries();
        if all.remove(root).is_some() {
            self.enter_earlier(&all);
        }
        Ok(())
    }
}
