//! What is in the project's folder. It is looked at beside the window, so a file that another program puts there, takes
//! away or writes is noticed without anybody waiting for the disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, channel, sync_channel};
use std::time::{Duration, Instant, SystemTime};

use super::assets_dock::AssetsDock;
use super::moved::Moved;

/// When a file was written and how long it is.
pub(super) type Stamp = (Option<SystemTime>, u64);

/// At most this often. A big project is looked at less often, for the disk to have rest.
const EVERY: Duration = Duration::from_secs(1);
/// How often when nobody asks, so that a new file is there before the pointer is over the list.
const IDLE: Duration = Duration::from_secs(2);
/// How many times as long as a look took nobody looks again.
const REST: u32 = 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Listing {
    /// In the order of their paths.
    pub files: Vec<(PathBuf, Stamp)>,
    /// `project.hor`, which is no asset.
    pub manifest: Option<Stamp>,
}

impl Listing {
    pub fn of(root: &Path) -> Self {
        Self {
            files: AssetsDock::scan(root),
            manifest: std::fs::metadata(root.join("project.hor")).ok().map(|file| stamp(&file)),
        }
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
                let now = Listing::of(&root);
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
