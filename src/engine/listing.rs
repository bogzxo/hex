//! What is in the project's folder. It is looked at beside the window, so a file that another program puts there, takes
//! away or writes is noticed without anybody waiting for the disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

use super::assets_dock::AssetsDock;
use super::moved::Moved;

/// When a file was written and how long it is.
pub(super) type Stamp = (Option<SystemTime>, u64);

/// At most this often. A big project is looked at less often, for the disk to have rest.
const EVERY: Duration = Duration::from_secs(1);
/// How often when nothing else wakes the window, so that a new file is there before the pointer is over the list.
const IDLE: Duration = Duration::from_secs(2);
/// How many times as long as a look took nobody looks again.
const REST: u32 = 20;
/// How soon the window comes back for the answer of a look.
const SOON: Duration = Duration::from_millis(30);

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

/// Looks at the folder now and then.
#[derive(Default)]
pub(super) struct Lister {
    known: Listing,
    /// The answer of a look that is under way, with how long it took.
    looking: Option<Receiver<(Listing, Duration)>>,
    looked: Option<Instant>,
    rest: Duration,
    /// Somebody asked too early. They get their look when it's time, also if nothing else wakes the window.
    owed: bool,
}

impl Lister {
    /// Takes what the folder has now as known. The answer of a look that is under way is too old after this.
    pub fn start(&mut self, now: Listing) {
        *self = Self { known: now, looked: Some(Instant::now()), rest: EVERY, ..Self::default() };
    }

    /// What is different since the last time, once a look that found something is over.
    pub fn poll(&mut self, root: &Path) -> Option<(Listing, Changes)> {
        if let Some(answer) = &self.looking {
            let (now, took) = match answer.try_recv() {
                Ok(answer) => answer,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.looking = None;
                    return None;
                }
            };
            self.rest = EVERY.max(took * REST);
            self.looking = None;
            self.looked = Some(Instant::now());
            let changes = self.known.changes(&now);
            if changes.is_empty() {
                return None;
            }
            self.known = now.clone();
            return Some((now, changes));
        }
        if self.looked.is_some_and(|at| at.elapsed() < self.rest) {
            self.owed = true;
            return None;
        }
        self.owed = false;
        let (answer, answers) = channel();
        let root = root.to_path_buf();
        let look = std::thread::Builder::new().name("project files".into());
        let look = look.spawn(move || {
            let began = Instant::now();
            let now = Listing::of(&root);
            answer.send((now, began.elapsed()))
        });
        self.looking = look.is_ok().then_some(answers);
        None
    }

    /// When [`Self::poll`] has something to do.
    pub fn delay(&self) -> Option<Duration> {
        if self.looking.is_some() {
            return Some(SOON);
        }
        let rest = if self.owed { self.rest } else { self.rest.max(IDLE) };
        Some(rest.saturating_sub(self.looked?.elapsed()).max(Duration::from_millis(1)))
    }

    #[cfg(test)]
    pub fn hurry(&mut self) {
        self.looked = None;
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

    /// When the answer of a look is to be fetched. Nothing else wakes the window for this.
    pub fn delay(&self) -> Option<Duration> {
        self.lister.looking.is_some().then_some(SOON)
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
            while files.delay().is_some() {
                std::thread::sleep(Duration::from_millis(2));
                found.extend(files.poll(&folder));
            }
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

    /// A window that loads a scene fetches the answer late. The disk had its rest meanwhile.
    #[test]
    fn a_look_is_as_long_as_it_took_and_not_as_long_as_its_answer_lay_there() {
        let mut lister = Lister::default();
        assert!(lister.poll(Path::new("nowhere")).is_none());
        std::thread::sleep(Duration::from_secs(1));
        while lister.looking.is_some() {
            assert!(lister.poll(Path::new("nowhere")).is_none());
        }
        assert!(lister.rest < REST * Duration::from_secs(1), "{:?}", lister.rest);
    }

    #[test]
    fn it_looks_now_and_then_and_sooner_when_somebody_asks() {
        let mut lister = Lister::default();
        assert_eq!(lister.delay(), None, "without a project there is nothing to look at");
        lister.start(Listing::default());
        assert!(lister.delay().is_some_and(|wait| wait > EVERY && wait <= IDLE));
        assert!(lister.poll(Path::new("nowhere")).is_none());
        assert!(lister.delay().is_some_and(|wait| wait <= EVERY), "who asked too early gets a look later");
        lister.hurry();
        assert!(lister.poll(Path::new("nowhere")).is_none());
        assert_eq!(lister.delay(), Some(SOON));
        while lister.looking.is_some() {
            assert!(lister.poll(Path::new("nowhere")).is_none(), "there was nothing and there is nothing");
            std::thread::sleep(Duration::from_millis(1));
        }
        // A look that took long, as on a busy machine, is followed by a longer rest.
        assert!(lister.delay().is_some_and(|wait| wait > EVERY));
    }
}
