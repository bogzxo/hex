//! Tells a window at rest that another program changed something it shows.
//!
//! The tree of files and the open files compare themselves with the disk in frames, and a window that nobody touches draws none.
//! So a thread listens to the system here, and wakes the window when a file in an open folder or an open file has changed. What
//! changed is found by the comparison as before, this only says when to look.
//!
//! What a build writes, and Git, wakes nobody. Git's own changes are seen by the thread that runs it.

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::paths::path_key;

/// An editor writes a file in several steps, so what changes is collected for this long.
const COLLECTS: Duration = Duration::from_millis(200);
/// Something that never stops writing wakes the window no more often than this.
const APART: Duration = Duration::from_secs(1);
/// How often a folder is looked at that can't be watched.
const LOOKS_EVERY: Duration = Duration::from_secs(2);
/// Folders that programs write into all the time. An open file in one of them still counts.
const LEFT_OUT: [&str; 3] = [".git", "target", "node_modules"];

/// What the window shows of the disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub roots: Vec<PathBuf>,
    /// The folders that are open in the tree. What lies directly in them counts.
    pub folders: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
}

impl Shown {
    /// The folders to watch. Windows and macOS watch all below a folder with one request, and on Windows nobody could rename a
    /// folder above one that is watched by itself. Linux needs a request for each folder, so it only gets those that count.
    fn watches(&self) -> BTreeMap<PathBuf, RecursiveMode> {
        let whole = !cfg!(target_os = "linux");
        let (all, mode) = if whole { (&self.roots, RecursiveMode::Recursive) } else { (&self.folders, RecursiveMode::NonRecursive) };
        let mut watches: BTreeMap<PathBuf, RecursiveMode> = all.iter().map(|folder| (folder.clone(), mode)).collect();
        for above in self.files.iter().filter_map(|file| file.parent()) {
            if !(whole && self.roots.iter().any(|root| above.starts_with(root))) {
                watches.entry(above.to_path_buf()).or_insert(RecursiveMode::NonRecursive);
            }
        }
        watches
    }

    /// When all of it that lies below one of `folders` was written.
    fn stamps(&self, folders: &[PathBuf]) -> Vec<Option<(SystemTime, u64)>> {
        let is_in = |path: &&PathBuf| folders.iter().any(|folder| path.starts_with(folder));
        let shown = self.folders.iter().chain(&self.files).filter(is_in);
        shown.map(|path| std::fs::metadata(path).ok().and_then(|now| Some((now.modified().ok()?, now.len())))).collect()
    }
}

/// The same for looking up what an event names.
#[derive(Default)]
struct Counts {
    roots: Vec<PathBuf>,
    folders: HashSet<String>,
    files: HashSet<String>,
    /// The folders that are watched each by itself. Linux stops watching one that is moved or deleted, and says nothing of it.
    alone: HashSet<String>,
}

impl Counts {
    fn of(shown: &Shown) -> Self {
        let keys = |paths: &[PathBuf]| paths.iter().map(|path| path_key(path)).collect();
        let alone = if cfg!(target_os = "linux") { shown.watches().keys().map(|path| path_key(path)).collect() } else { HashSet::new() };
        Self { roots: shown.roots.clone(), folders: keys(&shown.folders), files: keys(&shown.files), alone }
    }

    /// Whether a folder that is watched by itself came or went.
    fn is_lost(&self, event: &Event) -> bool {
        let is_move = matches!(event.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
        is_move && !self.alone.is_empty() && event.paths.iter().any(|path| self.alone.contains(&path_key(path)))
    }

    fn has(&self, path: &Path) -> bool {
        if self.files.contains(&path_key(path)) {
            return true;
        }
        let Some(above) = path.parent() else { return false };
        // The project itself may lie below such a folder, and one that comes or goes is a line in the tree.
        let in_project = self.roots.iter().find_map(|root| above.strip_prefix(root).ok());
        let is_left_out = |part: Component<'_>| LEFT_OUT.iter().any(|name| part.as_os_str() == *name);
        let is_inside = in_project.is_some_and(|inside| inside.components().any(is_left_out));
        !is_inside && self.folders.contains(&path_key(above))
    }
}

enum Told {
    Shown(Shown),
    Changed,
    /// The system watches something no more, as after its folder was moved or deleted.
    Broken,
    /// The window is in front again.
    InFront,
    End,
}

/// Watches as long as it lives.
#[derive(Debug)]
pub struct DiskWatch {
    tells: Sender<Told>,
    has_changed: Arc<AtomicBool>,
    is_in_front: Arc<AtomicBool>,
}

impl DiskWatch {
    /// `wake` is called on another thread when something changed. `None` if the system gives no thread.
    pub fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (tells, told) = channel();
        let watch = Self { tells: tells.clone(), has_changed: Arc::default(), is_in_front: Arc::default() };
        let (has_changed, is_in_front) = (watch.has_changed.clone(), watch.is_in_front.clone());
        let work = move || Watching::new(tells, is_in_front).run(&told, &|| {
            has_changed.store(true, Ordering::Release);
            wake();
        });
        std::thread::Builder::new().name("hex-disk".to_owned()).spawn(work).ok()?;
        Some(watch)
    }

    pub fn show(&self, shown: Shown) {
        let _ = self.tells.send(Told::Shown(shown));
    }

    /// A folder that can't be watched is only looked at while the window is in front.
    pub fn set_in_front(&self, is_in_front: bool) {
        if self.is_in_front.swap(is_in_front, Ordering::AcqRel) != is_in_front && is_in_front {
            let _ = self.tells.send(Told::InFront);
        }
    }

    /// Whether something changed since the last time.
    pub fn take_changed(&self) -> bool {
        self.has_changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for DiskWatch {
    fn drop(&mut self) {
        // The watcher holds a sender too, so the thread would wait for ever.
        let _ = self.tells.send(Told::End);
    }
}

struct Watching {
    tells: Sender<Told>,
    is_in_front: Arc<AtomicBool>,
    counts: Arc<Mutex<Counts>>,
    /// Something changed, and the thread knows.
    is_told: Arc<AtomicBool>,
    shown: Shown,
    watcher: Option<RecommendedWatcher>,
    watched: BTreeMap<PathBuf, RecursiveMode>,
    /// Those that can't be watched, and how what is shown of them was at the last look.
    looked_at: Vec<PathBuf>,
    stamps: Vec<Option<(SystemTime, u64)>>,
}

impl Watching {
    fn new(tells: Sender<Told>, is_in_front: Arc<AtomicBool>) -> Self {
        Self {
            tells,
            is_in_front,
            counts: Arc::default(),
            is_told: Arc::default(),
            shown: Shown::default(),
            watcher: None,
            watched: BTreeMap::new(),
            looked_at: Vec::new(),
            stamps: Vec::new(),
        }
    }

    fn run(mut self, told: &Receiver<Told>, wake: &dyn Fn()) {
        let mut changed: Option<Instant> = None;
        let mut last = None::<Instant>;
        loop {
            let looks = !self.looked_at.is_empty() && self.is_in_front.load(Ordering::Acquire);
            let due = changed.map(|at| last.map_or(at + COLLECTS, |last| (at + COLLECTS).max(last + APART)));
            let next = match due {
                Some(due) => told.recv_timeout(due.saturating_duration_since(Instant::now())),
                None if looks => told.recv_timeout(LOOKS_EVERY),
                None => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match next {
                Ok(Told::Shown(shown)) => {
                    *self.counts.lock().unwrap_or_else(PoisonError::into_inner) = Counts::of(&shown);
                    self.shown = shown;
                    self.watch();
                }
                Ok(Told::Changed) => _ = changed.get_or_insert_with(Instant::now),
                Ok(Told::Broken) => {
                    self.watched.clear();
                    self.watcher = None;
                    self.watch();
                    changed.get_or_insert_with(Instant::now);
                }
                Ok(Told::InFront) => {}
                Err(RecvTimeoutError::Timeout) if changed.take().is_some() => {
                    last = Some(Instant::now());
                    // What changes from here on is told again.
                    self.is_told.store(false, Ordering::Release);
                    wake();
                }
                Err(RecvTimeoutError::Timeout) => {
                    let now = self.shown.stamps(&self.looked_at);
                    if now != self.stamps {
                        self.stamps = now;
                        changed = Some(Instant::now());
                    }
                    if self.looked_at.iter().any(|folder| folder.is_dir() && !is_remote(folder)) {
                        self.watch();
                    }
                }
                Ok(Told::End) | Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Has the system watch what is shown, no more and no less.
    fn watch(&mut self) {
        let wanted = self.shown.watches();
        if self.watcher.is_none() {
            self.watcher = self.listener();
        }
        let mut failed = Vec::new();
        if let Some(watcher) = &mut self.watcher {
            self.watched.retain(|folder, mode| {
                let stays = wanted.get(folder) == Some(mode);
                if !stays {
                    let _ = watcher.unwatch(folder);
                }
                stays
            });
        }
        for (folder, mode) in wanted {
            if self.watched.contains_key(&folder) {
                continue;
            }
            let watcher = self.watcher.as_mut().filter(|_| !is_remote(&folder));
            if watcher.is_some_and(|watcher| watcher.watch(&folder, mode).is_ok()) {
                self.watched.insert(folder, mode);
            } else {
                failed.push(folder);
            }
        }
        self.stamps = self.shown.stamps(&failed);
        self.looked_at = failed;
    }

    fn listener(&self) -> Option<RecommendedWatcher> {
        let (tells, counts, is_told) = (self.tells.clone(), self.counts.clone(), self.is_told.clone());
        // Called for each file that a build writes, so what doesn't count goes no further than this.
        let hears = move |event: notify::Result<Event>| {
            let Ok(event) = event else {
                let _ = tells.send(Told::Broken);
                return;
            };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let counts = counts.lock().unwrap_or_else(PoisonError::into_inner);
            if counts.is_lost(&event) {
                let _ = tells.send(Told::Broken);
                return;
            }
            if is_told.load(Ordering::Acquire) {
                return;
            }
            // A folder is written to whenever something in it comes or goes, which is told by its own name if it counts.
            let is_written = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));
            let has_changed = |path: &PathBuf| counts.has(path) && !(is_written && path.is_dir());
            if (event.need_rescan() || event.paths.iter().any(has_changed)) && !is_told.swap(true, Ordering::AcqRel) {
                let _ = tells.send(Told::Changed);
            }
        };
        notify::recommended_watcher(hears).ok()
    }
}

/// Whether the folder lies on another computer, whose changes the system often doesn't tell.
fn is_remote(folder: &Path) -> bool {
    use std::path::Prefix;
    if !cfg!(windows) {
        return false;
    }
    // A letter that stands for a folder on the network is resolved by this.
    let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let first = real.components().next();
    matches!(first, Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc::Receiver;

    use super::*;

    const SOON: Duration = Duration::from_secs(10);
    /// Longer than two wakes are apart.
    const NOTHING: Duration = Duration::from_millis(1500);

    struct Project {
        folder: tempfile::TempDir,
        watch: DiskWatch,
        wakes: Receiver<()>,
    }

    impl Project {
        /// A folder `src` that is open, one `closed` that isn't, and what a build and Git write into.
        fn new() -> Self {
            let folder = tempfile::tempdir().expect("a folder");
            for name in ["src", "closed", "target/debug", ".git", "node_modules/a"] {
                fs::create_dir_all(folder.path().join(name)).expect("a folder in it");
            }
            fs::write(folder.path().join("src/open.rs"), "1").expect("a file");
            let (tells, wakes) = channel();
            let watch = DiskWatch::start(move || _ = tells.send(())).expect("a thread");
            let project = Self { folder, watch, wakes };
            project.show();
            // The thread has begun once it says something. The system may also still tell of what was made above.
            while project.wakes.recv_timeout(NOTHING).is_ok() {}
            project.watch.take_changed();
            project
        }

        fn at(&self, name: &str) -> PathBuf {
            self.folder.path().join(name)
        }

        fn show(&self) {
            let root = self.folder.path().to_path_buf();
            self.watch.show(Shown { roots: vec![root.clone()], folders: vec![root, self.at("src")], files: vec![self.at("src/open.rs")] });
        }

        fn wakes(&self) -> bool {
            self.wakes.recv_timeout(SOON).is_ok() && self.watch.take_changed()
        }

        fn sleeps(&self) -> bool {
            self.wakes.recv_timeout(NOTHING).is_err()
        }
    }

    #[test]
    fn a_change_in_an_open_folder_wakes_the_window_and_one_that_nobody_sees_doesnt() {
        let project = Project::new();
        for name in ["closed/a.rs", "target/debug/a.d", ".git/index", "node_modules/a/b.js"] {
            fs::write(project.at(name), "1").expect("written");
        }
        assert!(project.sleeps());
        fs::write(project.at("src/new.rs"), "1").expect("written");
        assert!(project.wakes(), "a new file in an open folder");
        while project.wakes.recv_timeout(NOTHING).is_ok() {}
        fs::write(project.at("src/open.rs"), "22").expect("written");
        assert!(project.wakes(), "an open file");
        while project.wakes.recv_timeout(NOTHING).is_ok() {}
        fs::remove_file(project.at("src/new.rs")).expect("deleted");
        assert!(project.wakes(), "a file that is gone");
    }

    #[test]
    fn many_changes_wake_it_once_a_second() {
        let project = Project::new();
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(3) {
            fs::write(project.at("src/open.rs"), format!("{:?}", began.elapsed())).expect("written");
            std::thread::sleep(Duration::from_millis(5));
        }
        let woken = project.wakes.try_iter().count();
        assert!((1..=4).contains(&woken), "{woken} times");
    }

    #[test]
    fn a_folder_that_comes_back_is_watched_again() {
        let project = Project::new();
        project.watch.set_in_front(true);
        let (away, src) = (project.at("away"), project.at("src"));
        fs::rename(&src, &away).expect("renamed");
        assert!(project.wakes(), "it is gone");
        fs::rename(&away, &src).expect("renamed back");
        while project.wakes.recv_timeout(NOTHING + LOOKS_EVERY).is_ok() {}
        fs::write(src.join("later.rs"), "1").expect("written");
        assert!(project.wakes(), "it is watched again");
    }

    #[test]
    fn what_a_build_and_git_write_counts_only_for_an_open_file() {
        let shown = Shown {
            roots: vec!["/p".into()],
            folders: vec!["/p".into(), "/p/target".into()],
            files: vec!["/p/target/debug/out.rs".into()],
        };
        let counts = Counts::of(&shown);
        for (path, has) in [("/p/target/a", false), ("/p/target/debug/out.rs", true), ("/p/.git/index", false), ("/p/target", true), ("/p/a.rs", true), ("/p/b/a.rs", false)] {
            assert_eq!(counts.has(Path::new(path)), has, "{path}");
        }
    }
}
