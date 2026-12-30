//! Copies of unsaved text, so that a crash, a kill or a power cut loses at most the last second.
//!
//! Every running Hex keeps its copies in a folder of its own, `backups/run-…/<key>.hor`, and holds
//! `backups/run-….lock` for as long as it lives. The system lets go of the lock however the process
//! ends, so a folder nobody holds belongs to a Hex that is gone and the next one takes it over. Two
//! windows never write or delete each other's copies.
//!
//! Nothing here is dropped without a word. A copy is deleted when its text was saved, thrown away by
//! the person, or is safely in a newer copy. One that can't be read stays on disk and the report
//! names it. The files being edited are only ever read.
//!
//! The copies are written by a thread. They are forced to the disk before they take the place of the
//! ones before them, which takes many times as long as a frame.

use crate::editor::{Editor, EditorError, EditorTab, NUL_DISPLAY_CHAR, TabId};
use horizon_text::TextPosition;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread::JoinHandle,
    time::{Duration, SystemTime},
};

pub const BACKUP_HEADER: &str = "// hex backup of ";
pub const BACKUP_UNTITLED: &str = "untitled:";
/// Stands behind the name of a copy that came from the Engine workspace, where a tab has its caret.
const SCENE: &str = "\tscene";
/// How long after a change its copy is written.
pub const BACKUP_AFTER: Duration = Duration::from_secs(1);
/// How long after a copy could not be written it is tried again.
pub const BACKUP_AGAIN: Duration = Duration::from_secs(5);
/// Where copies go that can't be read, for a person to look at.
const UNREADABLE: &str = "unreadable";
/// Copies of a text that Hex may have ended with, below the root.
const NOT_OPENED: &str = "not opened";
/// Where scenes wait whose project isn't open. Any Hex may take one from there.
const WAITING: &str = "waiting";
const RUN: &str = "run-";

/// One recovered backup entry read from a backup `.hor` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub key: String,
    /// Original file path on disk, or `None` for an untitled buffer.
    pub path: Option<PathBuf>,
    pub name: String,
    pub text: String,
    /// Where the caret was in this very text.
    pub caret: Option<TextPosition>,
    /// It was a scene or a prefab of the Engine workspace, and not a tab.
    pub scene: bool,
    pub backup_file: PathBuf,
}

/// Summary returned when restoring unsaved buffer backups into [`Editor`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupRestoreReport {
    /// Tabs that have their unsaved text again.
    pub restored: Vec<String>,
    /// Files that were written after the copy was (a checkout, another editor), or had two different
    /// unsaved texts. They are shown as they are, the unsaved text is in a tab of its own beside them.
    pub beside: Vec<String>,
    /// Copies of what the file says already.
    pub skipped_clean: usize,
    /// Scenes and prefabs of the Engine workspace, which it still has to get back.
    pub scenes: Vec<BackupEntry>,
    /// Scenes and prefabs of another project, which come back when that one is opened.
    pub waiting: Vec<String>,
    /// Copies that could not be read and where they are now.
    pub unreadable: Vec<PathBuf>,
    /// Names of texts that were not opened, since Hex may end with one of them, and where their copies are now.
    pub not_opened: Vec<(String, PathBuf)>,
}

/// Moves a copy into `folder`, under a name that is free there. Where it is then.
fn move_into(folder: &Path, copy: PathBuf) -> PathBuf {
    let _ = fs::create_dir_all(folder);
    let named = |n: usize| folder.join(format!("{}-{n}.hor", std::process::id()));
    let free = (0..).map(named).find(|file| !file.exists());
    free.filter(|place| fs::rename(&copy, place).is_ok()).unwrap_or(copy)
}

/// What is said when unsaved text can't be kept. `names` are the tabs it is about, none for all of them. The system's
/// own words only stand where Hex has none for it.
pub fn no_copy(names: &[String], error: &io::Error) -> String {
    let of = match names {
        [] => "unsaved changes".to_owned(),
        names => format!("unsaved changes in {}", names.join(", ")),
    };
    let start = format!("Can't back up {of}");
    match error.kind() {
        io::ErrorKind::StorageFull => {
            format!("{start}: disk full. Save your files or free up disk space.")
        }
        io::ErrorKind::QuotaExceeded => {
            format!(
                "{start}: disk quota exceeded. Save your files or free up disk space."
            )
        }
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!(
                "{start}: no write permission for the Hex data folder. Save your files manually until this is fixed."
            )
        }
        _ => format!(
            "{start}: {error}. Save your files manually until this is fixed."
        ),
    }
}

/// Whether `file` was written after `backup` was.
/// A time that can't be read says no: the file is opened with the unsaved text in it, which one undo
/// takes back.
fn written_after(file: &Path, backup: &Path) -> bool {
    let modified = |path: &Path| fs::metadata(path).and_then(|m| m.modified());
    matches!((modified(file), modified(backup)), (Ok(file), Ok(backup)) if file > backup)
}

/// `text` with the line ends and the NULs as a tab shows them.
fn as_shown(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', &NUL_DISPLAY_CHAR.to_string())
}

/// Deterministic portable backup file stem matching `HexBackups.KeyOf`.
///
/// Uses FNV-1a 64-bit hex so no extra cryptographic crate is needed.
pub fn backup_key_of(path: Option<&Path>, name: &str) -> String {
    match path {
        None => {
            let stem: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let hash = fnv1a_64(name.as_bytes());
            let tag = format!("{:08x}", (hash >> 32) as u32);
            if stem.is_empty() {
                format!("untitled-{tag}")
            } else {
                // Some systems allow 255 bytes for a name.
                format!("untitled-{}-{tag}", &stem[..stem.len().min(60)])
            }
        }
        Some(p) => {
            let mut normalized = p.to_string_lossy().replace('\\', "/");
            if cfg!(any(windows, target_os = "macos")) {
                normalized = normalized.to_lowercase();
            }
            let hash = fnv1a_64(normalized.as_bytes());
            format!("{hash:016x}")
        }
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Formats a backup `.hor` file payload with the C# `// hex backup of ` header line. The caret stands
/// behind the name, after a tab, so that it and the text are always of the same moment.
pub fn format_backup_text(
    path: Option<&Path>,
    name: &str,
    text: &str,
    caret: TextPosition,
) -> String {
    let target = match path {
        None => format!("{BACKUP_UNTITLED}{name}"),
        Some(p) if cfg!(windows) => p.to_string_lossy().replace('\\', "/"),
        Some(p) => p.to_string_lossy().into_owned(),
    };
    let TextPosition { line, column } = caret;
    format!("{BACKUP_HEADER}{target}\t{line}:{column}\n{text}")
}

fn scene_key_of(path: &Path) -> String {
    format!("{}-scene", backup_key_of(Some(path), ""))
}

/// Parses a single backup `.hor` file payload. Returns `None` if header is missing/invalid.
pub fn parse_backup_text(raw: &str, backup_file: PathBuf) -> Option<BackupEntry> {
    let rest = raw.strip_prefix(BACKUP_HEADER)?;
    let nl = rest.find('\n')?;
    let target = rest[..nl].trim_end_matches('\r');
    let scene = target.ends_with(SCENE);
    let target = target.strip_suffix(SCENE).unwrap_or(target);
    // Copies of before had no caret, and a name may have a tab in it.
    let split = target.rsplit_once('\t').and_then(|(target, place)| {
        let (line, column) = place.split_once(':')?;
        let place = TextPosition::new(line.parse().ok()?, column.parse().ok()?);
        Some((target, place))
    });
    let caret = split.map(|(_, place)| place);
    let target = split.map_or(target, |(target, _)| target);
    let text = rest[nl + 1..].to_string();
    let (path, name) = if let Some(untitled_name) = target.strip_prefix(BACKUP_UNTITLED) {
        (None, untitled_name.to_string())
    } else {
        let p = PathBuf::from(target);
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(target)
            .to_string();
        (Some(p), name)
    };
    let key = match &path {
        Some(path) if scene => scene_key_of(path),
        _ => backup_key_of(path.as_deref(), &name),
    };
    Some(BackupEntry {
        key,
        path,
        name,
        text,
        caret,
        scene,
        backup_file,
    })
}

/// Result of [`UnsavedBackups::retarget`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupRetarget {
    /// The unsaved text goes to the copy of the new path; the old one is removed after that.
    Moved,
    /// The tab is clean at its new path, so the obsolete old backup was dropped.
    Dropped,
    /// No backup existed for the old path (or backups are not attached): nothing to migrate.
    Untracked,
    /// The old backup stays untouched (reason is non-secret text).
    Kept(String),
}

enum Job {
    /// Writes a copy, then deletes the ones it stands for.
    Keep {
        key: String,
        name: String,
        file: PathBuf,
        payload: String,
        instead_of: Vec<PathBuf>,
        /// How many copies handed over this one stands for.
        turns: usize,
    },
    Remove(Vec<PathBuf>),
    Flush(Sender<()>),
}

struct Outcome {
    key: String,
    name: String,
    turns: usize,
    /// What the copy was to stand for, when it could not be written.
    left: Vec<PathBuf>,
    result: io::Result<()>,
}

/// Writes `payload` so that `file` has either all of it or what it had before, also after a power cut.
fn write_through(file: &Path, payload: &str) -> io::Result<()> {
    let temporary = file.with_extension("tmp");
    let written = (|| {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut out = File::create(&temporary)?;
        out.write_all(payload.as_bytes())?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temporary, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Leaves out every copy a later one in the same turn replaces anyway.
fn without_overtaken(jobs: Vec<Job>) -> Vec<Job> {
    let mut later: HashMap<PathBuf, (usize, Vec<PathBuf>)> = HashMap::new();
    let mut kept: Vec<Job> = Vec::with_capacity(jobs.len());
    for job in jobs.into_iter().rev() {
        match job {
            Job::Keep {
                key,
                name,
                file,
                payload,
                instead_of,
                turns,
            } => {
                if let Some(carried) = later.get_mut(&file) {
                    carried.0 += turns;
                    carried.1.extend(instead_of);
                } else {
                    later.insert(file.clone(), (turns, instead_of));
                    kept.push(Job::Keep {
                        key,
                        name,
                        file,
                        payload,
                        instead_of: Vec::new(),
                        turns: 0,
                    });
                }
            }
            other => kept.push(other),
        }
    }
    kept.reverse();
    for job in &mut kept {
        if let Job::Keep {
            file,
            instead_of,
            turns,
            ..
        } = job
        {
            (*turns, *instead_of) = later.remove(file).unwrap_or_default();
        }
    }
    kept
}

fn write_copies(jobs: &Receiver<Job>, outcomes: &Sender<Outcome>) {
    while let Ok(first) = jobs.recv() {
        let mut turn = vec![first];
        turn.extend(jobs.try_iter());
        for job in without_overtaken(turn) {
            match job {
                Job::Keep {
                    key,
                    name,
                    file,
                    payload,
                    instead_of,
                    turns,
                } => {
                    let result = write_through(&file, &payload);
                    let left = if result.is_ok() {
                        for old in instead_of.iter().filter(|old| **old != file) {
                            let _ = fs::remove_file(old);
                        }
                        Vec::new()
                    } else {
                        instead_of
                    };
                    let _ = outcomes.send(Outcome {
                        key,
                        name,
                        turns,
                        left,
                        result,
                    });
                }
                Job::Remove(files) => {
                    for file in files {
                        let _ = fs::remove_file(file);
                    }
                }
                Job::Flush(done) => {
                    let _ = done.send(());
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SeenTab {
    tab: TabId,
    version: u64,
}

struct Home {
    folder: PathBuf,
    /// Held for as long as this Hex lives.
    lock: File,
    lock_file: PathBuf,
    jobs: Option<Sender<Job>>,
    outcomes: Receiver<Outcome>,
    writer: Option<JoinHandle<()>>,
}

impl Home {
    fn new(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |at| at.as_nanos());
        let name = format!("{RUN}{}-{now:x}", std::process::id());
        // Held before the folder is there, so nobody ever sees the folder without the lock.
        let lock_file = root.join(format!("{name}.lock"));
        let lock = File::create(&lock_file)?;
        lock.lock()?;
        let folder = root.join(name);
        fs::create_dir_all(&folder)?;
        let (jobs, todo) = channel();
        let (said, outcomes) = channel();
        let writer = std::thread::Builder::new()
            .name("hex-unsaved-text".to_owned())
            .spawn(move || write_copies(&todo, &said))?;
        Ok(Self {
            folder,
            lock,
            lock_file,
            jobs: Some(jobs),
            outcomes,
            writer: Some(writer),
        })
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        // Only an empty folder goes. What is left in it is for the next Hex.
        if fs::remove_dir(&self.folder).is_ok() {
            let _ = fs::remove_file(&self.lock_file);
        }
        let _ = self.lock.unlock();
    }
}

fn copies_in(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|item| item.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|item| item.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("hor"))
        })
        .collect();
    files.sort();
    files
}

/// Keeps copies of the unsaved text of all tabs.
#[derive(Default)]
pub struct UnsavedBackups {
    root: Option<PathBuf>,
    home: Option<Home>,
    /// Keys whose copy is written or on its way.
    kept: HashSet<String>,
    seen: HashMap<String, SeenTab>,
    /// The scenes that have a copy, and the state each is of.
    scenes: HashMap<String, u64>,
    /// Copies of an earlier Hex that a tab was restored from, by the key of that tab. They go when
    /// the tab's own copy is on the disk.
    taken: HashMap<String, Vec<PathBuf>>,
    waiting: usize,
    /// Tabs whose copy could not be written.
    failing: HashSet<String>,
    /// There was no folder to be had for this Hex, and whether a text needs it.
    homeless: bool,
    in_need: bool,
}

impl UnsavedBackups {
    /// Copies under `root`. Nothing is touched before [`Self::start`].
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }

    pub fn set_folder(&mut self, root: Option<PathBuf>) {
        self.root = root;
    }

    /// The folder of this Hex, once it has one.
    pub fn folder(&self) -> Option<&Path> {
        self.home.as_ref().map(|home| home.folder.as_path())
    }

    /// Makes the folder of this Hex. Without it nothing is kept.
    pub fn start(&mut self) -> io::Result<()> {
        if self.home.is_none()
            && let Some(root) = &self.root
        {
            self.homeless = true;
            self.home = Some(Home::new(root)?);
            self.homeless = false;
        }
        Ok(())
    }

    /// Moves every copy a Hex that is gone has left into the folder of this one and reads them.
    /// The second list has the ones that can't be read and where they are now.
    pub fn take_over(&mut self) -> (Vec<BackupEntry>, Vec<PathBuf>) {
        let (mut entries, mut unreadable) = (Vec::new(), Vec::new());
        let (Some(root), Some(home)) = (&self.root, &self.home) else {
            return (entries, unreadable);
        };
        // Copies from before every Hex had a folder of its own lie in the root itself.
        let mut left = copies_in(root);
        let mut empty: Vec<(PathBuf, PathBuf, File)> = Vec::new();
        for item in fs::read_dir(root).into_iter().flatten().flatten() {
            let folder = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if folder == home.folder
                || !name.starts_with(RUN)
                || !item.file_type().is_ok_and(|kind| kind.is_dir())
            {
                continue;
            }
            let lock_file = root.join(format!("{name}.lock"));
            let Ok(lock) = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&lock_file)
            else {
                continue;
            };
            match lock.try_lock() {
                Ok(()) => {
                    left.extend(copies_in(&folder));
                    empty.push((folder, lock_file, lock));
                }
                // That Hex is running.
                Err(TryLockError::WouldBlock) => {}
                // A disk without locks. Better to see a text twice than never.
                Err(TryLockError::Error(_)) => left.extend(copies_in(&folder)),
            }
        }
        for (n, file) in left.into_iter().enumerate() {
            let mine = home.folder.join(format!("taken-{n}.hor"));
            // Another Hex that starts now may have been faster.
            if fs::rename(&file, &mine).is_err() {
                continue;
            }
            let read = fs::read(&mine)
                .ok()
                .and_then(|raw| String::from_utf8(raw).ok());
            match read.and_then(|raw| parse_backup_text(&raw, mine.clone())) {
                Some(entry) => entries.push(entry),
                None => unreadable.push(move_into(&root.join(UNREADABLE), mine)),
            }
        }
        for (folder, lock_file, lock) in empty {
            for item in fs::read_dir(&folder).into_iter().flatten().flatten() {
                // A copy that was being written when its Hex went, the one before it is whole.
                if item.path().extension().is_some_and(|ext| ext == "tmp") {
                    let _ = fs::remove_file(item.path());
                }
            }
            if fs::remove_dir(&folder).is_ok() {
                let _ = fs::remove_file(&lock_file);
            }
            let _ = lock.unlock();
        }
        (entries, unreadable)
    }

    /// Puts a copy where no Hex takes it from. Its name and where it is now.
    pub fn keep_aside(&self, entry: BackupEntry) -> (String, PathBuf) {
        let place = self.root.as_ref().map(|root| root.join(NOT_OPENED));
        let at = place.map_or(entry.backup_file.clone(), |place| move_into(&place, entry.backup_file));
        (entry.name, at)
    }

    /// Puts the copy of a scene where every Hex looks that opens a project. Its time stays.
    pub fn set_aside(&self, entry: &BackupEntry) {
        let Some(waiting) = self.root.as_ref().map(|root| root.join(WAITING)) else { return };
        let named = |n: usize| waiting.join(format!("{}-{}-{n}.hor", entry.key, std::process::id()));
        // Where that fails it stays in the folder of this Hex, and the next one finds it there.
        if fs::create_dir_all(&waiting).is_ok()
            && let Some(place) = (0..).map(named).find(|file| !file.exists())
        {
            let _ = fs::rename(&entry.backup_file, place);
        }
    }

    /// Takes the waiting scenes that are in an open project, as `is_here` says of a file, the newest first.
    pub fn take_waiting(&self, is_here: &dyn Fn(&Path) -> bool) -> Vec<BackupEntry> {
        let (Some(root), Some(folder)) = (&self.root, self.folder()) else { return Vec::new() };
        let mut found = Vec::new();
        for file in copies_in(&root.join(WAITING)) {
            let read = fs::read_to_string(&file).ok().and_then(|raw| parse_backup_text(&raw, file.clone()));
            let Some(mut entry) = read.filter(|entry| entry.path.as_deref().is_some_and(is_here)) else { continue };
            let named = |n: usize| folder.join(format!("waited-{n}.hor"));
            let Some(mine) = (0..).map(named).find(|file| !file.exists()) else { continue };
            // Another Hex may have been faster.
            if fs::rename(&file, &mine).is_ok() {
                entry.backup_file = mine;
                found.push(entry);
            }
        }
        found.sort_by_key(|entry| {
            std::cmp::Reverse(fs::metadata(&entry.backup_file).and_then(|about| about.modified()).ok())
        });
        found
    }

    fn file_of(&self, key: &str) -> Option<PathBuf> {
        Some(self.folder()?.join(format!("{key}.hor")))
    }

    fn keep(&mut self, key: &str, tab: &EditorTab, path: Option<&Path>, gone: Vec<PathBuf>) {
        let Some(file) = self.file_of(key) else {
            return;
        };
        let document = match tab.diff() {
            Some(diff) => diff.right_editor().document(),
            None => tab.document(),
        };
        let mut instead_of = self.taken.remove(key).unwrap_or_default();
        instead_of.extend(gone);
        self.kept.insert(key.to_owned());
        self.waiting += 1;
        if let Some(home) = &self.home {
            home.send(Job::Keep {
                key: key.to_owned(),
                name: tab.name().to_owned(),
                file,
                payload: format_backup_text(path, tab.name(), &document.text(), document.caret()),
                instead_of,
                turns: 1,
            });
        }
    }

    fn forget(&mut self, key: &str) {
        self.seen.remove(key);
        self.scenes.remove(key);
        self.failing.remove(key);
        let mut files = self.taken.remove(key).unwrap_or_default();
        if self.kept.remove(key) {
            files.extend(self.file_of(key));
        }
        if !files.is_empty()
            && let Some(home) = &self.home
        {
            home.send(Job::Remove(files));
        }
    }

    /// Removes a document's copy after it was saved or its changes were thrown away.
    pub fn drop_backup(&mut self, path: Option<&Path>, name: &str) {
        self.forget(&backup_key_of(path, name));
    }

    /// The next [`Self::sync_editor`] writes the copy of this document again, also when its text is the same.
    pub fn copy_again(&mut self, path: Option<&Path>, name: &str) {
        self.seen.remove(&backup_key_of(path, name));
    }

    /// Everything was saved or thrown away by the person, so no copy is needed any more.
    pub fn drop_all(&mut self) {
        let keys: HashSet<String> = self.kept.iter().chain(self.taken.keys()).cloned().collect();
        for key in keys {
            self.forget(&key);
        }
        self.seen.clear();
    }

    /// Hands every scene of the Engine workspace that isn't saved to the writer, with a number that is another one
    /// after each change. The copies of all others go.
    pub fn sync_scenes<'a>(&mut self, unsaved: impl Iterator<Item = (&'a Path, u64, Cow<'a, str>)>) {
        let unsaved: Vec<_> = unsaved.collect();
        if self.homeless && (unsaved.is_empty() || self.start().is_err()) {
            return;
        }
        let Some(folder) = self.folder().map(Path::to_owned) else { return };
        let mut open = HashSet::new();
        for (path, state, text) in unsaved {
            let key = scene_key_of(path);
            open.insert(key.clone());
            if self.scenes.insert(key.clone(), state) == Some(state) {
                continue;
            }
            self.kept.insert(key.clone());
            self.waiting += 1;
            let target = path.to_string_lossy();
            let target = if cfg!(windows) { target.replace('\\', "/") } else { target.into_owned() };
            if let Some(home) = &self.home {
                home.send(Job::Keep {
                    file: folder.join(format!("{key}.hor")),
                    name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    payload: format!("{BACKUP_HEADER}{target}{SCENE}\n{text}"),
                    instead_of: self.taken.remove(&key).unwrap_or_default(),
                    key,
                    turns: 1,
                });
            }
        }
        let known = self.kept.iter().chain(self.taken.keys());
        let gone: Vec<String> =
            known.filter(|key| key.ends_with("-scene") && !open.contains(*key)).cloned().collect();
        for key in gone {
            self.forget(&key);
        }
    }

    /// Whether the copy of a scene could not be written and has to be tried again.
    pub fn has_failed_scene(&self) -> bool {
        self.failing.iter().any(|key| key.ends_with("-scene"))
    }

    /// The Engine workspace has the scene of `entry` again. The old copy goes when there is a new one.
    pub fn scene_is_back(&mut self, entry: BackupEntry) {
        self.taken.entry(entry.key).or_default().push(entry.backup_file);
    }

    /// What a tab has that is not saved: its key, the file and the text.
    fn unsaved(tab: &EditorTab) -> (String, Option<&Path>, u64) {
        match tab.diff() {
            // The right side of a comparison is the file itself and can be typed into.
            Some(diff) => (
                format!("{}-diff", backup_key_of(Some(diff.path()), "")),
                Some(diff.path()),
                diff.right_editor().document().version(),
            ),
            None => (
                backup_key_of(tab.path(), tab.name()),
                tab.path(),
                tab.document().version(),
            ),
        }
    }

    /// Hands the changed text of every tab to the writer and drops the copies of clean ones.
    /// Returns how many copies are being written.
    pub fn sync_editor(&mut self, editor: &Editor) -> usize {
        if self.homeless {
            self.in_need = editor.tabs().iter().any(EditorTab::is_dirty);
            if !self.in_need || self.start().is_err() {
                return 0;
            }
        }
        if self.home.is_none() {
            return 0;
        }
        let mut writes = 0usize;
        let mut open = HashSet::new();
        for tab in editor.tabs() {
            let (key, path, version) = Self::unsaved(tab);
            open.insert(key.clone());
            let now = SeenTab {
                tab: tab.id(),
                version,
            };
            if self.seen.get(&key) == Some(&now) {
                continue;
            }
            if tab.is_dirty() {
                self.keep(&key, tab, path, Vec::new());
                writes += 1;
            } else {
                self.forget(&key);
            }
            self.seen.insert(key, now);
        }
        // Nobody says when a comparison is closed.
        let closed: Vec<String> = self
            .kept
            .iter()
            .filter(|key| key.ends_with("-diff") && !open.contains(*key))
            .cloned()
            .collect();
        for key in closed {
            self.forget(&key);
        }
        writes
    }

    /// Whether copies are still being written.
    pub fn is_waiting(&self) -> bool {
        self.waiting > 0
    }

    /// Whether copies could not be written and have to be tried again.
    pub fn has_failed(&self) -> bool {
        !self.failing.is_empty() || self.homeless && self.in_need
    }

    /// What the writer has to say: the tabs whose copy could not be written, said once until it
    /// works again, and why. The next [`Self::sync_editor`] tries them again.
    pub fn poll(&mut self) -> Option<(Vec<String>, io::Error)> {
        let home = self.home.as_ref()?;
        let mut names = Vec::new();
        let mut why = None;
        while let Ok(outcome) = home.outcomes.try_recv() {
            let Outcome { key, name, .. } = outcome;
            self.waiting = self.waiting.saturating_sub(outcome.turns);
            match outcome.result {
                Ok(()) => {
                    self.failing.remove(&key);
                }
                Err(err) => {
                    self.seen.remove(&key);
                    self.scenes.remove(&key);
                    if !outcome.left.is_empty() {
                        self.taken
                            .entry(key.clone())
                            .or_default()
                            .extend(outcome.left);
                    }
                    if self.failing.insert(key) {
                        names.push(name);
                        why = Some(err);
                    }
                }
            }
        }
        why.map(|why| (names, why))
    }

    /// Waits until everything handed over so far is on the disk. `false` if that took too long.
    pub fn flush(&self, at_most: Duration) -> bool {
        let Some(home) = &self.home else {
            return true;
        };
        let (done, wait) = channel();
        home.send(Job::Flush(done));
        wait.recv_timeout(at_most).is_ok()
    }

    /// Moves a document's copy to its new path after `Editor::retarget_path` succeeded for
    /// `old_path -> new_path`. The old copy goes once the new one, with the text of the tab as it is
    /// now, is on the disk. When no tab is open at `new_path` nothing changes.
    pub fn retarget(
        &mut self,
        editor: &Editor,
        old_path: &Path,
        new_path: &Path,
    ) -> BackupRetarget {
        if self.home.is_none() {
            return BackupRetarget::Untracked;
        }
        let old_key = backup_key_of(Some(old_path), "");
        let new_key = backup_key_of(Some(new_path), "");
        let had_old = self.kept.contains(&old_key) || self.taken.contains_key(&old_key);

        let Some(tab) = editor
            .index_of_path(new_path)
            .and_then(|index| editor.tab(index))
        else {
            return if had_old {
                BackupRetarget::Kept("no open tab at the new path; old backup kept".to_owned())
            } else {
                BackupRetarget::Untracked
            };
        };

        if !tab.is_dirty() {
            // Nothing is unsaved at the new path any more: the old backup is obsolete.
            self.forget(&old_key);
            return if had_old {
                BackupRetarget::Dropped
            } else {
                BackupRetarget::Untracked
            };
        }

        let mut gone = Vec::new();
        self.seen.remove(&old_key);
        self.seen.remove(&new_key);
        if old_key != new_key {
            gone = self.taken.remove(&old_key).unwrap_or_default();
            if self.kept.remove(&old_key) {
                gone.extend(self.file_of(&old_key));
            }
        }
        // Rewritten even when the key is unchanged (case-only rename) so the header names the new path.
        self.keep(&new_key, tab, Some(new_path), gone);
        BackupRetarget::Moved
    }

    /// Gives `editor` the unsaved text of [`Self::take_over`] back.
    ///
    /// - A copy that says what the file says is not needed any more.
    /// - A file that is there gets the text as one edit, with its caret and its place kept. One undo
    ///   shows what is on the disk.
    /// - A file that was written after the copy was, or that already got another unsaved text, is
    ///   shown as it is and the text is in a tab of its own.
    /// - A text without a file, or whose file is gone or can't be opened, gets a tab under its name.
    ///
    /// The caret goes where it was in that text. `newer_caret` knows a later one in the same text: it is
    /// asked with the file, the time of the copy and how long its text is.
    pub fn restore_into_editor(
        &mut self,
        entries: Vec<BackupEntry>,
        editor: &mut Editor,
        newer_caret: &dyn Fn(&Path, SystemTime, usize) -> Option<TextPosition>,
    ) -> BackupRestoreReport {
        let mut report = BackupRestoreReport::default();
        let active = editor.active_tab().map(EditorTab::id);
        for entry in entries {
            let shown = as_shown(&entry.text);
            let file = entry.path.as_deref().filter(|path| path.exists());
            if let Some(on_disk) = file.and_then(|path| fs::read_to_string(path).ok())
                && as_shown(&on_disk) == shown
            {
                report.skipped_clean += 1;
                self.done_with(&entry);
                continue;
            }
            let tab = file.and_then(|path| {
                match editor.open(path) {
                    Err(EditorError::BinaryFile { .. }) => editor.open_binary_as_text(path),
                    opened => opened,
                }
                .ok()
                .map(|id| (path, id))
            });
            if let Some((path, id)) = tab
                && let Some(tab) = editor.tab_by_id_mut(id)
            {
                if tab.document().text_equals(&shown) {
                    report.skipped_clean += 1;
                    self.done_with(&entry);
                    continue;
                }
                if !tab.is_dirty() && !written_after(path, &entry.backup_file) {
                    let scroll = tab.editor().scroll_pixels();
                    // Writes over everything as it is. A selection would come back with an undo, and the next letter
                    // typed would take the place of the whole text.
                    tab.document_mut().replace(&shown);
                    let written = fs::metadata(&entry.backup_file).and_then(|m| m.modified());
                    let newer = written
                        .ok()
                        .and_then(|time| newer_caret(path, time, shown.len()));
                    if let Some(caret) = newer.or(entry.caret) {
                        tab.document_mut().move_to(caret, false);
                    }
                    tab.editor_mut().set_scroll_pixels(scroll);
                    self.taken
                        .entry(backup_key_of(Some(path), ""))
                        .or_default()
                        .push(entry.backup_file);
                    report.restored.push(entry.name);
                    continue;
                }
            }
            let beside = tab.is_some();
            let id = editor.new_file_named(&if beside {
                format!("Unsaved {}", entry.name)
            } else {
                entry.name.clone()
            });
            if let Some(tab) = editor.tab_by_id_mut(id) {
                if entry.path.is_none() {
                    tab.restore_numbered_language();
                }
                tab.document_mut().set_text(shown);
                if let Some(caret) = entry.caret {
                    tab.document_mut().move_to(caret, false);
                }
                self.taken
                    .entry(backup_key_of(None, tab.name()))
                    .or_default()
                    .push(entry.backup_file);
                if beside {
                    report.beside.push(entry.name);
                } else {
                    report.restored.push(entry.name);
                }
            }
        }
        if let Some((index, _)) = active.and_then(|id| editor.tab_by_id(id)) {
            let _ = editor.select_tab(index);
        }
        report
    }

    /// Its text is on the disk already.
    pub fn done_with(&self, entry: &BackupEntry) {
        if let Some(home) = &self.home {
            home.send(Job::Remove(vec![entry.backup_file.clone()]));
        }
    }
}
