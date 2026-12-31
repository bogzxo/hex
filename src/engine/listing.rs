//! What is in the project's folder. It is looked at beside the window, so a file that another program puts there, takes
//! away or writes is noticed without anybody waiting for the disk.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, channel, sync_channel};
use std::time::{Duration, Instant, SystemTime};

use super::assets_dock::AssetsDock;
use super::moved::Moved;
use crate::workspace::paths::{is_gone, may_pass};

/// When a file was written and how long it is.
pub(super) type Stamp = (Option<SystemTime>, u64);

/// At most this often. A big project is looked at less often, for the disk to have rest.
const EVERY: Duration = Duration::from_secs(1);
/// How often when nobody asks, so that a new file is there before the pointer is over the list.
const IDLE: Duration = Duration::from_secs(2);
/// How many times as long as a look took nobody looks again.
const REST: u32 = 20;

/// What a look at the folder of a project found.
#[derive(Debug, Default)]
pub(super) struct Scan {
    /// In the order of their paths.
    pub files: Vec<(PathBuf, Stamp)>,
    /// Files and folders that are there but couldn't be read. Nothing is known of what is in them now.
    pub unread: Vec<(PathBuf, io::Error)>,
}

impl Scan {
    /// `path` couldn't be read. One that went while the folder was looked at isn't in it any more.
    pub fn missed(&mut self, path: PathBuf, why: io::Error) {
        if !is_gone(&why) {
            self.unread.push((path, why));
        }
    }

    /// What couldn't be read although it may be, and why.
    pub fn failures(&self) -> impl Iterator<Item = (&Path, String)> {
        self.unread.iter().filter(|(_, why)| may_pass(why)).map(|(path, why)| (&**path, why.to_string()))
    }

    /// The paths, for who needs all of them.
    pub fn whole(self) -> Result<Vec<PathBuf>, String> {
        if let Some((path, why)) = self.failures().next() {
            return Err(format!("{}: {why}", path.display()));
        }
        Ok(self.files.into_iter().map(|(path, _)| path).collect())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Listing {
    /// In the order of their paths.
    pub files: Vec<(PathBuf, Stamp)>,
    /// `project.hor`, which is no asset.
    pub manifest: Option<Stamp>,
}

impl Listing {
    pub fn of(root: &Path) -> Self {
        Self::since(&Self::default(), root)
    }

    /// The folder now, after it was as in `known`. Where it can't be read it still is.
    pub fn since(known: &Self, root: &Path) -> Self {
        let Scan { mut files, unread } = AssetsDock::scan(root);
        if !unread.is_empty() {
            let mut all: BTreeMap<_, _> = files.into_iter().collect();
            let is_unread = |path: &Path| unread.iter().any(|(place, _)| path.starts_with(place));
            all.extend(known.files.iter().filter(|(path, _)| is_unread(path)).cloned());
            files = all.into_iter().collect();
        }
        let manifest = match std::fs::metadata(root.join("project.hor")) {
            Ok(file) => Some(stamp(&file)),
            Err(why) if is_gone(&why) => None,
            Err(_) => known.manifest,
        };
        Self { files, manifest }
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.files.iter().map(|(path, _)| path.clone()).collect()
    }

    /// What is different in `now`.
    pub fn changes(&self, now: &Self) -> Changes {
        let mut before: HashMap<&Path, &Stamp> = self.files.iter().map(|(path, stamp)| (&**path, stamp)).collect();
        let mut changes = Changes { manifest: self.manifest != now.manifest, ..Changes::default() };
        let mut came = Vec::new();
        for (path, stamp) in &now.files {
            match before.remove(&**path) {
                Some(known) if known == stamp => {}
                Some(_) => changes.written.push(path.clone()),
                None => {
                    came.push((&**path, stamp));
                    changes.moved = true;
                    changes.written.push(path.clone());
                }
            }
        }
        changes.gone = before.keys().map(|path| path.to_path_buf()).collect();
        changes.renamed = super::moved::moved(before.into_iter().collect(), &came);
        changes.moved |= !changes.gone.is_empty();
        changes
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Changes {
    /// New files, and those with another content.
    pub written: Vec<PathBuf>,
    pub gone: Vec<PathBuf>,
    /// Those of both that are the same file under another name.
    pub renamed: Vec<Moved>,
    /// Whether other files are there than before.
    pub moved: bool,
    pub manifest: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        !self.moved && !self.manifest && self.written.is_empty()
    }
}

pub(super) fn stamp(file: &std::fs::Metadata) -> Stamp {
    (file.modified().ok(), file.len())
}

/// Looks at the folder on a thread, at most as often as somebody asks. The window is only woken when something is different
/// there, so one at rest draws nothing.
#[derive(Default)]
pub(super) struct Lister {
    known: Listing,
    /// When `known` was found, by whoever gave it to [`Self::start`].
    looked: Option<Instant>,
    /// Whether it also looks when nobody asks.
    alone: bool,
    watch: Option<Watch>,
}

struct Watch {
    /// Has room for one, which stands for all since the last look.
    asks: SyncSender<()>,
    news: Receiver<(Listing, Changes)>,
    /// How many looks are over.
    #[cfg(test)]
    looks: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

impl Lister {
    /// One that goes on looking while nothing else wakes the window.
    pub fn alone() -> Self {
        Self { alone: true, ..Self::default() }
    }

    /// Takes what the folder has now as known. What a look finds that is under way is too old after this.
    pub fn start(&mut self, now: Listing) {
        *self = Self { known: now, looked: Some(Instant::now()), alone: self.alone, watch: None };
    }

    /// What is different since the last time, once a look found something.
    pub fn poll(&mut self, root: &Path) -> Option<(Listing, Changes)> {
        if self.watch.is_none() {
            self.watch = self.begin(root);
        }
        let watch = self.watch.as_ref()?;
        match watch.news.try_recv() {
            Ok((now, changes)) => {
                self.known = now.clone();
                return Some((now, changes));
            }
            // When there is no room somebody has asked already.
            Err(TryRecvError::Empty) => _ = watch.asks.try_send(()),
            Err(TryRecvError::Disconnected) => self.watch = None,
        }
        None
    }

    /// What was in the folder at the last look.
    pub fn known(&self) -> &Listing {
        &self.known
    }

    /// Nobody follows the folder for now. The next [`Self::poll`] has it looked at at once.
    pub fn leave(&mut self) {
        self.watch = None;
    }

    pub fn is_at_work(&self) -> bool {
        self.watch.is_some()
    }

    fn begin(&self, root: &Path) -> Option<Watch> {
        let (asks, asked) = sync_channel(1);
        let (tell, news) = channel();
        let (root, mut known, alone) = (root.to_path_buf(), self.known.clone(), self.alone);
        let mut rest = self.looked.map_or(Duration::ZERO, |at| EVERY.saturating_sub(at.elapsed()));
        #[cfg(test)]
        let looks = std::sync::Arc::<std::sync::atomic::AtomicU32>::default();
        #[cfg(test)]
        let count = looks.clone();
        let work = move || {
            loop {
                std::thread::sleep(rest);
                // Those who asked until now are answered by this look.
                if matches!(asked.try_recv(), Err(TryRecvError::Disconnected)) {
                    return;
                }
                let began = Instant::now();
                let now = Listing::since(&known, &root);
                rest = EVERY.max(began.elapsed() * REST);
                let changes = known.changes(&now);
                if !changes.is_empty() {
                    known = now.clone();
                    if tell.send((now, changes)).is_err() {
                        return;
                    }
                    crate::answers::wake();
                }
                #[cfg(test)]
                count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                let looked = Instant::now();
                let ask = if alone { asked.recv_timeout(rest.max(IDLE)) } else { asked.recv().map_err(RecvTimeoutError::from) };
                if matches!(ask, Err(RecvTimeoutError::Disconnected)) {
                    return;
                }
                rest = rest.saturating_sub(looked.elapsed());
            }
        };
        std::thread::Builder::new().name("project files".into()).spawn(work).ok()?;
        Some(Watch {
            asks,
            news,
            #[cfg(test)]
            looks,
        })
    }

    /// The next [`Self::poll`] has the folder looked at at once.
    #[cfg(test)]
    pub fn hurry(&mut self) {
        (self.looked, self.watch) = (None, None);
    }

    /// Whether a look is over since then.
    #[cfg(test)]
    pub fn has_looked(&self) -> bool {
        self.watch.as_ref().is_some_and(|watch| watch.looks.load(std::sync::atomic::Ordering::Acquire) > 0)
    }
}

/// The files of a project while its code is in front. The tree of files only watches the folders that are open in it,
/// but a script can be wrong because of any file in the project.
#[derive(Default)]
pub(crate) struct ProjectFiles {
    root: PathBuf,
    lister: Lister,
    /// The first look only says what is there.
    begun: bool,
    /// What got another name, for who asks.
    pub renamed: Vec<Moved>,
}

impl ProjectFiles {
    /// The HIDL files below `root` that are new, written or gone since the last time, and whether they are there.
    pub fn poll(&mut self, root: &Path) -> Vec<(PathBuf, bool)> {
        if self.root != root {
            *self = Self { root: root.to_path_buf(), ..Self::default() };
        }
        let Some((_, changes)) = self.lister.poll(root) else { return Vec::new() };
        if !std::mem::replace(&mut self.begun, true) {
            return Vec::new();
        }
        self.renamed.extend(changes.renamed);
        let manifest = changes.manifest.then(|| root.join("project.hor"));
        let written = changes.written.into_iter().chain(manifest).map(|path| (path, true));
        let all = written.chain(changes.gone.into_iter().map(|path| (path, false)));
        all.filter(|(path, _)| path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("hor"))).collect()
    }

    /// Whether it is known what is there, so that the next look can say what is new.
    pub fn has_begun(&self) -> bool {
        self.begun
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(files: &[(&str, u64)], manifest: u64) -> Listing {
        Listing {
            files: files.iter().map(|(name, len)| (PathBuf::from(name), (None, *len))).collect(),
            manifest: Some((None, manifest)),
        }
    }

    #[test]
    fn what_came_went_and_was_written_is_told_apart() {
        let before = at(&[("a.png", 1), ("b.glb", 1), ("c.hor", 1)], 1);
        assert!(before.changes(&before.clone()).is_empty());

        let changes = before.changes(&at(&[("a.png", 1), ("b.glb", 1), ("c.hor", 2)], 1));
        assert_eq!(changes, Changes { written: vec!["c.hor".into()], ..Changes::default() });

        let changes = before.changes(&at(&[("a.png", 1), ("c.hor", 1), ("d.glb", 1)], 2));
        let (written, gone) = (vec!["d.glb".into()], vec!["b.glb".into()]);
        let wanted = Changes { written, gone, moved: true, manifest: true, ..Changes::default() };
        assert_eq!(changes, wanted);
    }

    #[test]
    fn a_folder_that_cannot_be_read_loses_no_file() {
        use crate::workspace::paths::unreadable;
        let folder = tempfile::tempdir().unwrap();
        let (root, deep) = (folder.path(), folder.path().join("prefabs/deep"));
        std::fs::create_dir_all(&deep).unwrap();
        for file in ["project.hor", "main.scene.hor", "prefabs/one.prefab.hor", "prefabs/deep/two.prefab.hor"] {
            std::fs::write(root.join(file), file).unwrap();
        }
        let known = Listing::of(root);
        assert_eq!(known.files.len(), 4);
        for places in [vec![root], vec![&*deep], vec![&*root.join("prefabs"), &*deep]] {
            unreadable::set(&places);
            assert!(known.changes(&Listing::since(&known, root)).is_empty(), "{places:?}");
            assert!(AssetsDock::scan(root).whole().is_err());
        }

        // What can be read is still followed.
        unreadable::set(&[&deep]);
        std::fs::remove_file(root.join("prefabs/one.prefab.hor")).unwrap();
        std::fs::write(root.join("new.scene.hor"), "").unwrap();
        let now = Listing::since(&known, root);
        let changes = known.changes(&now);
        assert_eq!(changes.gone, [root.join("prefabs/one.prefab.hor")]);
        assert_eq!(changes.written, [root.join("new.scene.hor")]);

        // And one that is gone is gone.
        std::fs::remove_dir_all(&deep).unwrap();
        unreadable::set(&[]);
        assert_eq!(now.changes(&Listing::since(&now, root)).gone, [deep.join("two.prefab.hor")]);
    }

    /// In a program of its own, since the limit counts for all tests.
    #[cfg(unix)]
    #[test]
    fn a_project_stays_when_no_more_files_can_be_opened() {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        const CHILD: &str = "HEX_TEST_OPEN_FILES";
        if std::env::var_os(CHILD).is_none() {
            let name = "engine::listing::tests::a_project_stays_when_no_more_files_can_be_opened";
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            let run = child.args([name, "--exact", "--nocapture"]).env(CHILD, "1").output().unwrap();
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&run.stderr));
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        for file in ["project.hor", "scenes/main.scene.hor", "Cargo.toml", "one.sln"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        let known = Listing::of(root);
        let mut workspace = crate::workspace::Workspace::open(root).unwrap();
        workspace.set_view_mode(crate::workspace::ExplorerViewMode::Folders);
        // It was opened, which is an event as well.
        workspace.check_changes_now();
        let rows = workspace.visible_rows().to_vec();
        assert!(known.files.len() == 2 && rows.len() == 4 && workspace.solution_tree().is_some());

        let maximum = getrlimit(Resource::Nofile).maximum;
        setrlimit(Resource::Nofile, Rlimit { current: Some(64), maximum }).unwrap();
        let held: Vec<_> = std::iter::from_fn(|| std::fs::File::open("/dev/null").ok()).collect();
        assert!(!held.is_empty() && std::fs::read_dir(root).is_err());
        let now = Listing::since(&known, root);
        let events = workspace.check_changes_now();
        workspace.refresh();
        drop(held);
        assert!(known.changes(&now).is_empty());
        assert!(events.is_empty(), "{events:?}");
        assert!(workspace.visible_rows() == rows && workspace.solution_tree().is_some() && workspace.cargo_info().is_some());
    }

    #[test]
    fn a_script_in_any_folder_is_noticed_and_the_first_look_says_nothing() {
        let folder = std::env::temp_dir().join(format!("hex-project-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("prefabs/deep")).unwrap();
        let (one, two) = (folder.join("prefabs/deep/one.prefab.hor"), folder.join("two.hor"));
        std::fs::write(&one, "1").unwrap();
        std::fs::write(&two, "2").unwrap();
        let mut files = ProjectFiles::default();
        let mut look = || {
            files.lister.hurry();
            let mut found = files.poll(&folder);
            while !files.lister.has_looked() {
                std::thread::sleep(Duration::from_millis(2));
            }
            found.extend(files.poll(&folder));
            found
        };
        assert!(look().is_empty());
        std::fs::write(&one, "longer").unwrap();
        std::fs::write(folder.join("picture.png"), "no script").unwrap();
        std::fs::remove_file(&two).unwrap();
        assert_eq!(look(), [(one, true), (two, false)]);
        assert!(look().is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Asks until the thread has something, at most for `most`.
    fn found(lister: &mut Lister, folder: &Path, most: Duration) -> Option<Changes> {
        let began = Instant::now();
        while began.elapsed() < most {
            if let Some((_, changes)) = lister.poll(folder) {
                return Some(changes);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn one_that_looks_alone_finds_a_file_without_being_asked_and_says_nothing_before() {
        let folder = std::env::temp_dir().join(format!("hex-looks-alone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("one.hor"), "1").unwrap();
        let mut lister = Lister::alone();
        lister.start(Listing::of(&folder));
        assert!(lister.poll(&folder).is_none());
        let watch = lister.watch.as_ref().expect("a thread");
        assert!(watch.news.recv_timeout(EVERY + IDLE).is_err(), "nothing is different");
        std::fs::write(folder.join("two.hor"), "2").unwrap();
        let (now, changes) = watch.news.recv_timeout(4 * IDLE).expect("the new file");
        assert_eq!((now.files.len(), changes.written), (2, vec![folder.join("two.hor")]));

        // Not while nobody follows the folder, and at once when somebody does again. What it said last was never taken.
        lister.leave();
        std::fs::write(folder.join("three.hor"), "3").unwrap();
        lister.looked = None;
        let changes = found(&mut lister, &folder, 10 * IDLE).expect("both files");
        assert_eq!(changes.written.len(), 2);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_disk_has_its_rest_however_often_somebody_asks() {
        let folder = std::env::temp_dir().join(format!("hex-looks-seldom-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut lister = Lister::default();
        assert!(found(&mut lister, &folder, EVERY + EVERY / 2).is_none());
        let looks = lister.watch.as_ref().expect("a thread").looks.load(std::sync::atomic::Ordering::Acquire);
        assert!((1..=2).contains(&looks), "{looks}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
