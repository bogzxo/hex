//! Whether Hex may start git in a repository.
//!
//! The settings of a repository come with its folder, and git runs what they name. So before anything else Hex reads
//! them, which starts nothing, and compares them with those known to be harmless ([`super::harmless`]). With any other
//! the user is asked. It is the same with what lies in the git folder ([`super::layout`]). A yes holds for exactly what
//! was shown and is kept in Hex's own folder. The files that git runs as hooks are asked about in the same way, before
//! anything that writes.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use super::harmless::{
    Around, Setting, has_an_address, is_harmless, is_of_the_network, is_same_folder, leads_elsewhere, local_path,
};
use super::layout::{Layout, Part, folders_in, is_link_elsewhere, is_missing, read_by_git};
use super::process::{DEFAULT_TIMEOUT, finish, run_bytes};
use super::refs::{LINE_ENDS, git_folders, is_whole};
use crate::modules::sha256_hex;
use crate::trust_record::{Kind, Record};

/// Where git is told to look when it must not know the repository.
const NOWHERE: &str = "/dev/null/none";
/// What tells git that it runs for another git. Hex may have been started as the editor of one.
const OF_ANOTHER_GIT: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CONFIG",
];
const MOST_INCLUDES: usize = 64;
/// As many as git follows.
const MOST_ALTERNATES: usize = 5;
const MOST_NESTED: usize = 8;
const LONGEST_SHOWN: usize = 160;
const MOST_IN_HOOKS: u64 = 256 * 1024 * 1024;

/// What Hex has to ask before it starts git.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// The repository it is about. That can be a submodule of the one that is open.
    pub folder: PathBuf,
    pub about: About,
    /// The settings or the names of the files, ready to be shown.
    pub shown: Vec<String>,
    /// Why a yes isn't possible.
    pub why: Option<String>,
    /// What to open for a closer look.
    pub file: Option<PathBuf>,
    /// The places in the record, and the checksum of what was shown.
    yes: Option<(Vec<String>, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    Settings,
    Hooks,
}

impl Asked {
    #[must_use]
    pub fn can_be_trusted(&self) -> bool {
        self.yes.is_some()
    }

    /// Whether it is about the repository that is open and not about one in it.
    #[must_use]
    pub fn is_of(&self, folder: &Path) -> bool {
        self.folder == folder || real(&self.folder).is_some_and(|own| Some(own) == real(folder))
    }

    fn refused(folder: &Path, about: About, why: String) -> Arc<Self> {
        let why = Some(plain(&why));
        Arc::new(Self { folder: folder.to_path_buf(), about, shown: Vec::new(), why, file: None, yes: None })
    }

    /// One line, for what can't show a question.
    #[must_use]
    pub fn told(&self) -> String {
        let name = self.folder.file_name().unwrap_or(self.folder.as_os_str()).to_string_lossy();
        let name = plain(&name);
        let first = self.shown.first().map_or_else(String::new, |first| format!(" ({first})"));
        match (&self.why, self.about) {
            (Some(why), _) => format!("Git is blocked for {name}. {why}"),
            (None, About::Settings) => {
                format!("Git is blocked for {name} until you trust the repository{first}. Open Source Control to decide.")
            }
            (None, About::Hooks) => format!("{name} contains hooks that you haven't trusted yet{first}."),
        }
    }
}

struct Records {
    settings: Record,
    hooks: Record,
}

impl Records {
    fn of(&mut self, about: About) -> &mut Record {
        match about {
            About::Settings => &mut self.settings,
            About::Hooks => &mut self.hooks,
        }
    }
}

const OF_SETTINGS: Kind = Kind {
    word: "trusted_repositories",
    about: "// The repositories whose settings may start programs, each with a checksum of those settings.\n",
};
const OF_HOOKS: Kind = Kind {
    word: "trusted_hooks",
    about: "// The folders whose files git may run as hooks, each with a checksum of those files.\n",
};

static RECORDS: Mutex<Records> =
    Mutex::new(Records { settings: Record::empty(OF_SETTINGS), hooks: Record::empty(OF_HOOKS) });
static KEPT: Mutex<BTreeMap<PathBuf, (Seen, Arc<Found>)>> = Mutex::new(BTreeMap::new());
/// When an index was last written, how long it was and the folders in it that are repositories themselves.
type Links = (Option<(SystemTime, u64)>, Vec<Vec<u8>>);
static LINKS: Mutex<BTreeMap<PathBuf, Links>> = Mutex::new(BTreeMap::new());

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads what was trusted from Hex's own folder and keeps it there from now on. Says what can't be read.
pub fn keep_in(folder: &Path) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut read = |kind: Kind| {
        let file = folder.join(format!("{}.hor", kind.word));
        let (mut record, why) = Record::read(kind, file.clone());
        if let Some(why) = why {
            wrong.push(format!("{}: {why}", file.display()));
        }
        record.forget(|key| is_gone(Path::new(key)));
        record
    };
    let records = Records { settings: read(OF_SETTINGS), hooks: read(OF_HOOKS) };
    *held(&RECORDS) = records;
    wrong
}

/// A drive that isn't plugged in says nothing about what is on it.
fn is_gone(folder: &Path) -> bool {
    let has_drive = || folder.ancestors().last().is_some_and(Path::exists);
    !leads_elsewhere(Path::new(""), folder) && has_drive() && !folder.exists()
}

/// Everything that was trusted, for a list of it.
#[must_use]
pub fn trusted() -> Vec<(About, String)> {
    let mut records = held(&RECORDS);
    let mut all = Vec::new();
    for about in [About::Settings, About::Hooks] {
        let record = records.of(about);
        record.read_again();
        all.extend(record.keys().map(|key| (about, key.clone())));
    }
    all
}

/// From now on what was shown is trusted. An error says that this isn't kept for the next start.
pub fn give(asked: &Asked) -> Result<(), String> {
    let Some((keys, sum)) = &asked.yes else { return Err(asked.told()) };
    let mut records = held(&RECORDS);
    let record = records.of(asked.about);
    keys.iter().map(|key| record.give(key.clone(), sum.clone())).fold(Ok(()), Result::and)
}

pub fn take_back(about: About, key: &str) -> Result<(), String> {
    held(&RECORDS).of(about).take_back(key)
}

fn is_trusted_now(about: About, keys: &[String], sum: &str) -> bool {
    let mut records = held(&RECORDS);
    let record = records.of(about);
    // Another window of Hex may have given or taken it.
    record.read_again();
    keys.iter().any(|key| record.sum_of(key) == Some(sum))
}

thread_local! {
    static IS_OFF: Cell<bool> = const { Cell::new(false) };
}

/// So that a test can look at what lies behind this. It is only for the thread it runs in.
#[cfg(test)]
pub(super) fn switch_off(is_off: bool) {
    IS_OFF.set(is_off);
}

/// What Hex knows of the settings of a repository.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Harmless,
    Trusted,
    Unknown(Arc<Asked>),
}

/// Looks at the settings of the repository that git would use in `folder`.
pub(super) fn look(folder: &Path) -> Verdict {
    if IS_OFF.get() {
        return Verdict::Harmless;
    }
    found(folder, true).map_or_else(Verdict::Unknown, |found| found.verdict())
}

/// What is known of a repository by now, for a question that needs no git of its own.
pub(super) struct AtHand {
    /// The git folder of this work tree.
    pub own: PathBuf,
    pub has_remote: bool,
}

/// `None` where git may not be asked either.
pub(super) fn at_hand(folder: &Path) -> Option<AtHand> {
    let found = found(folder, true).ok()?;
    let may_be_asked = IS_OFF.get() || !matches!(found.verdict(), Verdict::Unknown(_));
    may_be_asked.then(|| AtHand { own: found.place.own.clone(), has_remote: found.has_remote })
}

/// What has to be asked before something writes: about the settings, the hooks, the submodules that are checked out,
/// since a commit looks into them, and for a push the repositories on this computer that it goes to. Nothing if all of
/// it is known.
pub(super) fn before_writing(folder: &Path, pushes: bool, is_first: bool) -> Vec<Arc<Asked>> {
    if IS_OFF.get() {
        return Vec::new();
    }
    let mut gathered = Gathered { pushes, asked: Vec::new(), looked_at: Vec::new() };
    gathered.repository(folder, !is_first, 0);
    gathered.asked
}

/// Whether a push can end in the repository itself. The git at the other end doesn't know what this one was told.
pub(super) fn may_push_to_itself(folder: &Path) -> bool {
    if IS_OFF.get() {
        return false;
    }
    let Ok(found) = found(folder, true) else { return true };
    let Place { root, own, common, .. } = &found.place;
    let head = fs::read_to_string(own.join("HEAD")).unwrap_or_default();
    let branch = head.trim_end().strip_prefix("ref: refs/heads/");
    let is_home = |to: &PathBuf| Place::at(to).is_ok_and(|place| real(&place.common) == real(common));
    let mut addresses = found.addresses.iter();
    branch.is_some_and(|branch| found.at_home.iter().any(|name| name == branch))
        || addresses.any(|address| targets(root, address).iter().any(is_home))
}

/// The folders that git tries for an address on this computer.
fn targets(root: &Path, address: &str) -> Vec<PathBuf> {
    let Some(to) = local_path(address).map(|to| root.join(to)) else { return Vec::new() };
    let text = to.to_string_lossy().into_owned();
    // Git takes these off before it tries another name.
    match text.trim_end_matches(|c| c == '/' || cfg!(windows) && c == '\\') {
        "" => vec![to],
        whole => vec![PathBuf::from(whole), PathBuf::from(format!("{whole}.git"))],
    }
}

/// The paths of the submodules in a list of `ls-files -s`.
fn links_in(listed: &[u8]) -> impl Iterator<Item = &[u8]> {
    let links = listed.split(|byte| *byte == 0).filter(|entry| entry.starts_with(b"160000 "));
    links.filter_map(|entry| entry.iter().position(|byte| *byte == b'\t').map(|at| &entry[at + 1..]))
}

/// Whether a switch in a terminal brings the submodules along. In Hex they stay as they are.
pub(super) fn recurses(folder: &Path) -> bool {
    !IS_OFF.get() && found(folder, true).is_ok_and(|found| found.recurses)
}

/// What a push would do with the submodules in a terminal, if that is anything. Hex leaves it out.
pub(super) fn push_mode(folder: &Path) -> Option<&'static str> {
    if IS_OFF.get() {
        return None;
    }
    found(folder, true).ok()?.push_mode
}

/// The hooks that the repository's own settings name.
pub(super) fn own_hooks(folder: &Path) -> Vec<String> {
    if IS_OFF.get() {
        return Vec::new();
    }
    found(folder, true).map_or_else(|_| Vec::new(), |found| found.own_hooks.clone())
}

/// The entries of the repository's own config, as git writes them and in its order. `None` where only git can say what
/// holds now: when a file is taken in, when something changed in between, and with a git that can't tell the scope.
pub(super) fn own_entries(folder: &Path) -> Option<Vec<Vec<u8>>> {
    let found = found(folder, true).ok()?;
    // What is kept is looked at again with every question.
    let is_kept = held(&KEPT).get(&found.place.root).is_some_and(|(_, kept)| Arc::ptr_eq(kept, &found));
    found.own_entries.clone().filter(|_| is_kept)
}

pub(super) fn is_of_another_git(git: &mut Command) {
    for name in OF_ANOTHER_GIT {
        git.env_remove(name);
    }
}

/// Where git finds a repository.
struct Place {
    /// Git runs hooks and relative paths from here.
    root: PathBuf,
    own: PathBuf,
    common: PathBuf,
    is_bare: bool,
}

impl Place {
    /// The one that git takes for `folder`, which can be further up.
    fn of(folder: &Path) -> Result<Self, String> {
        let folder = std::path::absolute(folder).map_err(|error| error.to_string())?;
        for at in folder.ancestors() {
            if fs::symlink_metadata(at.join(".git")).is_ok() {
                let whole = git_folders(at).filter(|(own, common)| is_whole(own, common));
                let (own, common) = whole.ok_or_else(|| {
                    format!("The .git in {} is incomplete or points to another computer.", at.display())
                })?;
                return Ok(Self { root: at.to_path_buf(), own, common, is_bare: false });
            }
            let is_there = |name: &str| fs::symlink_metadata(at.join(name)).is_ok();
            if is_there("HEAD") && (is_there("objects") || is_there("commondir")) {
                if is_there("commondir") || !is_whole(at, at) {
                    return Err(format!("{} looks like a repository, but it is incomplete.", at.display()));
                }
                return Ok(Self { root: at.to_path_buf(), own: at.to_path_buf(), common: at.to_path_buf(), is_bare: true });
            }
        }
        Err("No repository found.".to_owned())
    }

    /// The one that is `folder` itself.
    fn at(folder: &Path) -> Result<Self, String> {
        let place = Self::of(folder)?;
        let is_here = real(&place.root).is_some_and(|root| Some(root) == real(folder));
        is_here.then_some(place).ok_or_else(|| format!("{} isn't a complete repository.", folder.display()))
    }

    /// The folder of the submodule at `path` if there is a repository.
    fn submodule_at(&self, path: &[u8]) -> Result<Option<PathBuf>, String> {
        let path = std::str::from_utf8(path).map_err(|_| "A submodule has a name that isn't valid UTF-8.")?;
        let path = Path::new(path);
        if !path.components().all(|part| matches!(part, Component::Normal(_))) {
            return Err(format!("A submodule is outside the repository ({}).", path.display()));
        }
        let folder = self.root.join(path);
        Ok(fs::symlink_metadata(folder.join(".git")).is_ok().then_some(folder))
    }

    /// Whether the git folder shares the settings of another one, as that of a linked work tree does.
    fn is_linked(&self) -> bool {
        real(&self.own) != real(&self.common)
    }

    /// Whether the git folder is made for this folder. Anything can name the git folder of another project as its own,
    /// and what was trusted there may start programs by where it runs.
    fn belongs(&self) -> bool {
        let Some(root) = real(&self.root) else { return false };
        let (Some(own), Some(common)) = (real(&self.own), real(&self.common)) else { return false };
        if own == common {
            return self.is_bare || own == root.join(".git");
        }
        own.parent() == Some(&common.join("worktrees")) && self.leads_back()
    }

    /// Whether the git folder of a linked work tree says that it is for this one.
    fn leads_back(&self) -> bool {
        let Ok(back) = fs::read_to_string(self.own.join("gitdir")) else { return false };
        let back = self.own.join(back.trim_end_matches(LINE_ENDS));
        !leads_elsewhere(&self.root, &back) && real(&back).is_some_and(|back| Some(back) == real(&self.root.join(".git")))
    }
}

/// The files that decide what the settings are, as they were. While they stay the same the answer does.
#[derive(PartialEq, Eq)]
struct Seen {
    own: PathBuf,
    common: PathBuf,
    /// What a linked work tree says about where it is.
    back: Vec<u8>,
    config: Vec<u8>,
    of_tree: Vec<u8>,
    /// What isn't ordinary in the git folder, with every place on another computer where git would look for objects or
    /// for a work tree.
    parts: Vec<Part>,
    /// Those of remotes that aren't in the config.
    addresses: Vec<String>,
    /// What a yes to anything else holds for as well.
    read_by_git: Vec<(&'static str, Vec<u8>)>,
}

impl Seen {
    fn of(place: &Place) -> Result<Self, String> {
        let read = |file: PathBuf| match fs::read(&file) {
            Ok(bytes) => Ok(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(format!("{}: {error}", file.display())),
        };
        // This comes first, since it finds the links to other computers.
        let Layout { mut parts, mut addresses } = Layout::of(&place.common, false)?;
        if place.is_linked() {
            let own = Layout::of(&place.own, place.belongs())?;
            parts.extend(own.parts.into_iter().map(|part| Part { is_of_tree: true, ..part }));
            addresses.extend(own.addresses);
        }
        let mut far = Vec::new();
        alternates(&place.root, &place.common.join("objects"), 0, &mut far)?;
        for tree in folders_in(&place.common.join("worktrees"))? {
            let Ok(back) = fs::read(tree.join("gitdir")) else { continue };
            let back = String::from_utf8_lossy(&back);
            let back = back.trim_end_matches(LINE_ENDS);
            if leads_elsewhere(&place.root, &tree.join(back)) {
                let name = tree.file_name().unwrap_or_default().to_string_lossy();
                far.push(format!("worktrees/{name}/gitdir = {back}"));
            }
        }
        far.sort();
        parts.extend(far.into_iter().map(|line| Part::new(line, b"")));
        Ok(Self {
            own: place.own.clone(),
            common: place.common.clone(),
            back: if place.is_linked() { read(place.own.join("gitdir"))? } else { Vec::new() },
            config: read(place.common.join("config"))?,
            of_tree: read(place.own.join("config.worktree"))?,
            parts,
            addresses,
            read_by_git: read_by_git(&place.common)?,
        })
    }

    fn mentions(&self, word: &str) -> bool {
        [&self.config, &self.of_tree].into_iter().any(|bytes| {
            let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
            text.replace("worktreeconfig", "").contains(word)
        })
    }

    /// Whether git must find something in there.
    fn says_something(&self) -> bool {
        self.config.split(|byte| *byte == b'\n').map(<[u8]>::trim_ascii).any(|line| {
            let is_heading = line.first() == Some(&b'[') && line.last() == Some(&b']');
            !(line.is_empty() || line.starts_with(b"#") || line.starts_with(b";") || is_heading)
        })
    }
}

/// Collects the folders on other computers that a store of objects continues in, without going there.
fn alternates(root: &Path, objects: &Path, depth: usize, far: &mut Vec<String>) -> Result<(), String> {
    let file = objects.join("info").join("alternates");
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if is_missing(&error) => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    if depth > MOST_ALTERNATES {
        return Ok(());
    }
    for line in bytes.split(|byte| *byte == b'\n') {
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        let path = std::str::from_utf8(line).ok().filter(|line| !line.starts_with('"'));
        let path = path.ok_or_else(|| format!("{} contains a path that Hex can't read.", file.display()))?;
        let next = objects.join(path);
        if leads_elsewhere(root, &next) {
            far.push(format!("objects/info/alternates = {path}"));
        } else {
            alternates(root, &next, depth + 1, far)?;
        }
    }
    Ok(())
}

/// One entry as git lists it.
struct Line {
    setting: Setting,
    raw: Vec<u8>,
    /// Whether it isn't from the settings of the user or the computer.
    is_own: bool,
}

struct HooksPath {
    path: String,
    is_own: bool,
}

/// What Hex found in the settings of a repository.
struct Found {
    place: Place,
    shown: Vec<String>,
    keys: Vec<String>,
    /// `None` if everything is harmless.
    sum: Option<String>,
    hooks_path: Option<HooksPath>,
    own_hooks: Vec<String>,
    addresses: Vec<String>,
    /// The branches whose remote is the repository itself.
    at_home: Vec<String>,
    /// Whether a switch in a terminal brings the submodules along.
    recurses: bool,
    /// What a push would do with the submodules in a terminal, `check` or `on-demand`.
    push_mode: Option<&'static str>,
    /// Whether there is a remote to fetch from or to push to.
    has_remote: bool,
    /// What git wrote of the repository's own entries, if it said of each entry where it counts.
    own_entries: Option<Vec<Vec<u8>>>,
}

impl Found {
    fn verdict(&self) -> Verdict {
        match &self.sum {
            None => Verdict::Harmless,
            Some(sum) if is_trusted_now(About::Settings, &self.keys, sum) => Verdict::Trusted,
            Some(sum) => Verdict::Unknown(Arc::new(Asked {
                folder: self.place.root.clone(),
                about: About::Settings,
                shown: self.shown.clone(),
                why: None,
                file: Some(self.place.common.join("config")),
                yes: Some((self.keys.clone(), sum.clone())),
            })),
        }
    }

    /// The question about the hooks of the repository, if there are any that nobody has trusted.
    fn hooks(&self) -> Option<Arc<Asked>> {
        let Place { root, common, .. } = &self.place;
        let folder = match &self.hooks_path {
            None => common.join("hooks"),
            Some(HooksPath { path, is_own }) => {
                let named = expand(path.strip_prefix(":(optional)").unwrap_or(path));
                // What the user has set for all repositories is their own, unless it leads into this one.
                if !is_own && named.as_ref().is_none_or(|named| named.has_root()) {
                    return None;
                }
                match named {
                    Some(named) => root.join(named),
                    None => return Some(Asked::refused(root, About::Hooks, format!("Can't determine the hooks folder ({path})."))),
                }
            }
        };
        match self.hooks_in(&folder) {
            Ok(None) => None,
            Ok(Some(asked)) => {
                let is_known = asked.yes.as_ref().is_some_and(|(keys, sum)| is_trusted_now(About::Hooks, keys, sum));
                (!is_known).then(|| Arc::new(asked))
            }
            Err(why) => Some(Asked::refused(root, About::Hooks, format!("Can't read the hooks. {why}"))),
        }
    }

    fn hooks_in(&self, folder: &Path) -> Result<Option<Asked>, String> {
        let told = |error: std::io::Error| format!("{}: {error}", folder.display());
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(told(error)),
        };
        let mut files = BTreeMap::new();
        let mut left = MOST_IN_HOOKS;
        for entry in entries {
            let path = entry.map_err(told)?.path();
            let name = path.file_name().and_then(|name| name.to_str()).ok_or("A hook has a name that isn't valid UTF-8.")?.to_owned();
            let about = fs::metadata(&path).map_err(told)?;
            if about.is_dir() || name.ends_with(".sample") {
                continue;
            }
            left = left.checked_sub(about.len()).ok_or("The hooks are too large to check.")?;
            let bytes = fs::read(&path).map_err(told)?;
            if !is_of_lfs(&name, &bytes) {
                files.insert(name, bytes);
            }
        }
        if files.is_empty() {
            return Ok(None);
        }
        let folder = real(folder).ok_or("The hooks folder doesn't exist.")?;
        let parts = files.iter().flat_map(|(name, bytes)| [name.as_bytes(), bytes.as_slice()]);
        let sum = checksum(parts);
        let mut keys = vec![text_of(&folder)?];
        if self.place.belongs() {
            keys.push(text_of(&real(&self.place.common).ok_or("The Git folder doesn't exist.")?)?);
        } else {
            // The same files would run somewhere else.
            keys = vec![text_of(&real(&self.place.root).ok_or("The repository folder doesn't exist.")?)?];
        }
        Ok(Some(Asked {
            folder: self.place.root.clone(),
            about: About::Hooks,
            shown: files.keys().map(|name| plain(name)).collect(),
            why: None,
            file: files.keys().next().map(|name| folder.join(name)),
            yes: Some((keys, sum)),
        }))
    }

    /// The folders in the index that are repositories themselves, as git would go into them.
    fn submodules(&self) -> Result<Vec<PathBuf>, String> {
        if self.place.is_bare {
            return Ok(Vec::new());
        }
        let root = &self.place.root;
        let stamp = fs::metadata(self.place.own.join("index")).ok().and_then(|index| Some((index.modified().ok()?, index.len())));
        let known = held(&LINKS).get(root).filter(|(of, _)| *of == stamp).map(|(_, links)| links.clone());
        let links = match known {
            Some(links) => links,
            None => {
                let listed = run_bytes(root, &["ls-files", "-s", "-z"], DEFAULT_TIMEOUT)?;
                let links: Vec<Vec<u8>> = links_in(&listed).map(<[u8]>::to_vec).collect();
                held(&LINKS).insert(root.clone(), (stamp, links.clone()));
                links
            }
        };
        let mut folders = Vec::new();
        for link in links {
            folders.extend(self.place.submodule_at(&link)?);
        }
        Ok(folders)
    }
}

struct Gathered {
    pushes: bool,
    asked: Vec<Arc<Asked>>,
    /// The git folders whose settings and hooks are known or asked about.
    looked_at: Vec<PathBuf>,
}

impl Gathered {
    fn repository(&mut self, folder: &Path, may_keep: bool, depth: usize) {
        let found = match found(folder, may_keep) {
            Ok(found) => found,
            Err(why) => return self.asked.push(why),
        };
        let Place { root, own, .. } = &found.place;
        self.looked_at.extend(real(own));
        if let Verdict::Unknown(why) = found.verdict() {
            return self.asked.push(why);
        }
        self.asked.extend(found.hooks());
        match found.submodules() {
            Ok(folders) if depth >= MOST_NESTED && !folders.is_empty() => {
                self.asked.push(Asked::refused(root, About::Settings, "Submodules are nested too deeply.".to_owned()));
            }
            Ok(folders) => folders.iter().for_each(|folder| self.repository(folder, true, depth + 1)),
            Err(why) => self.asked.push(Asked::refused(root, About::Settings, why)),
        }
        if self.pushes {
            for address in &found.addresses {
                self.target(root, address, depth);
            }
        }
    }

    /// Looks at what a push to `address` goes to, if that is on this computer.
    fn target(&mut self, root: &Path, address: &str, depth: usize) {
        for to in targets(root, address) {
            if is_link_elsewhere(root, &to) || fs::metadata(&to).is_ok_and(|to| to.is_file()) {
                let why = "Not a folder. Symbolic links aren't followed.".to_owned();
                self.asked.push(Asked::refused(&to, About::Settings, why));
                continue;
            }
            let is_there = |name: &str| fs::symlink_metadata(to.join(name)).is_ok();
            // A push to the repository itself has its answer already.
            if !(is_there(".git") || is_there("HEAD")) || real(&to) == real(root) {
                continue;
            }
            match Place::at(&to) {
                Ok(place) if real(&place.own).is_some_and(|own| self.looked_at.contains(&own)) => {}
                Ok(_) if depth >= MOST_NESTED => {
                    self.asked.push(Asked::refused(&to, About::Settings, "Too many repositories that push to each other.".to_owned()));
                }
                Ok(_) => {
                    // Git doesn't push on from there.
                    self.pushes = false;
                    self.repository(&to, true, depth + 1);
                    self.pushes = true;
                }
                Err(why) => self.asked.push(Asked::refused(&to, About::Settings, why)),
            }
        }
    }
}

fn found(folder: &Path, may_keep: bool) -> Result<Arc<Found>, Arc<Asked>> {
    let refused = |why| Asked::refused(folder, About::Settings, why);
    let place = Place::of(folder).map_err(refused)?;
    let seen = Seen::of(&place).map_err(refused)?;
    let root = place.root.clone();
    if may_keep && let Some((of, found)) = held(&KEPT).get(&root).filter(|(of, _)| *of == seen) {
        debug_assert!(of.own == found.place.own);
        return Ok(Arc::clone(found));
    }
    // What is taken in from elsewhere can change without a trace in these files.
    let has_include = seen.mentions("include");
    let found = Arc::new(read(place, &seen).map_err(refused)?);
    let is_the_same = || Seen::of(&found.place).is_ok_and(|now| now == seen);
    if !has_include && is_the_same() {
        held(&KEPT).insert(root, (seen, Arc::clone(&found)));
    } else {
        held(&KEPT).remove(&root);
    }
    Ok(found)
}

fn read(place: Place, seen: &Seen) -> Result<Found, String> {
    let files = [place.common.join("config"), place.own.join("config.worktree")];
    let has_include = seen.mentions("include");
    // Git goes to every folder that is named there, so a path to another computer has to be found before.
    let taken_in = if has_include || seen.mentions("worktree") { taken_in(&place, &files)? } else { Vec::new() };
    let (lines, has_scopes) = settings_in(&place.root)?;

    let own: Vec<&Line> = lines.iter().filter(|line| line.is_own).collect();
    let of_file = |line: &Line| real(&place.root.join(&line.setting.origin));
    if !has_include {
        let known: Vec<PathBuf> = files.iter().filter_map(|file| real(file)).collect();
        if let Some(line) = own.iter().find(|line| of_file(line).is_none_or(|file| !known.contains(&file))) {
            return Err(format!("Git reads settings from {}, which Hex hasn't checked.", line.setting.origin));
        }
    }
    if own.is_empty() && seen.says_something() {
        return Err(why_not_read(&place.root)?);
    }
    let own_entries = has_scopes.then(|| own.iter().map(|line| line.raw.clone()).collect());
    Ok(Found { own_entries, ..judge(place, seen, &lines, &taken_in)? })
}

/// Compares what stands in the settings and lies beside them with what is harmless.
fn judge(place: Place, seen: &Seen, lines: &[Line], taken_in: &[TakenIn]) -> Result<Found, String> {
    let own: Vec<&Line> = lines.iter().filter(|line| line.is_own).collect();
    let of_file = |line: &Line| real(&place.root.join(&line.setting.origin));
    let settings: Vec<Setting> = own.iter().map(|line| line.setting.clone()).collect();
    let around = Around::of(&place.root, &place.own, &settings);
    let is_unknown = |setting: &Setting| !is_harmless(setting, &around);
    let mut shown: Vec<String> = settings.iter().filter(|setting| is_unknown(setting)).map(told).collect();
    let mut keys: Vec<&str> = settings.iter().filter(|setting| is_unknown(setting)).map(|setting| setting.key.as_str()).collect();
    for (_, _, lines) in taken_in {
        // Also what only counts on another branch.
        for line in lines.iter().filter(|line| is_unknown(&line.setting)) {
            keys.push(&line.setting.key);
            let line = told(&line.setting);
            if !shown.contains(&line) {
                shown.push(line);
            }
        }
    }
    let mut parts = seen.parts.clone();
    // A submodule and its git folder name each other. Anything else could be the git folder of another project.
    let tree = settings.iter().rfind(|setting| setting.key == "core.worktree").and_then(|setting| setting.value.as_ref());
    let is_submodule = !place.is_linked() && tree.is_some_and(|tree| is_same_folder(&place.own.join(tree), &place.root));
    if !place.is_bare && !place.root.join(".git").is_dir() && !is_submodule && !place.belongs() {
        parts.push(Part::new(format!(".git points to {}", place.own.display()), b""));
    }
    if place.is_linked() && !place.belongs() {
        parts.push(Part::new(format!("Uses the settings and hooks in {}", place.common.display()), b""));
    }
    shown.extend(parts.iter().map(|part| shortened(&part.shown)));

    let sum = if shown.is_empty() {
        None
    } else {
        // A new address could get a password or a program from one of these.
        let with_addresses = keys.iter().any(|key| is_of_the_network(key));
        let mut raw: Vec<Vec<u8>> = Vec::new();
        for (line, setting) in own.iter().zip(&settings) {
            if is_unknown(setting) || with_addresses && has_an_address(&setting.key) {
                let file = of_file(line).ok_or_else(|| format!("{} doesn't exist.", setting.origin))?;
                raw.push(text_of(&file)?.into_bytes());
                raw.push(line.raw.clone());
            }
        }
        for (file, bytes, _) in taken_in {
            raw.push(text_of(file)?.into_bytes());
            raw.push(bytes.clone());
        }
        raw.push(b"beside".to_vec());
        raw.extend(parts.iter().map(|part| part.raw.clone()));
        raw.push(b"read by git".to_vec());
        for (name, bytes) in &seen.read_by_git {
            raw.extend([name.as_bytes().to_vec(), bytes.clone()]);
            if !shown.iter().any(|line| line.starts_with(name)) {
                shown.push((*name).to_owned());
            }
        }
        Some(checksum(raw.iter().map(Vec::as_slice)))
    };
    let mut keys = Vec::new();
    if sum.is_some() {
        // What only counts in one work tree says nothing about the others.
        let of_tree = real(&place.own.join("config.worktree"));
        let is_of_tree = |line: &&&Line| of_file(line).is_some_and(|file| Some(file) == of_tree);
        let has_own = own.iter().filter(is_of_tree).any(|line| is_unknown(&line.setting));
        let has_own = has_own || parts.iter().any(|part| part.is_of_tree);
        let folders = match (place.belongs(), has_own) {
            (true, true) => vec![&place.own],
            (true, false) => vec![&place.own, &place.common],
            (false, _) => vec![&place.root],
        };
        for folder in folders {
            let key = text_of(&real(folder).ok_or_else(|| format!("{} doesn't exist.", folder.display()))?)?;
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    let value = |line: &Line| line.setting.value.clone().unwrap_or_default();
    let hooks_path = lines.iter().rfind(|line| line.setting.key == "core.hookspath");
    let hooks_path = hooks_path.map(|line| HooksPath { path: value(line), is_own: line.is_own });
    let own_hooks = settings.iter().filter_map(|setting| setting.key.strip_prefix("hook.")?.rsplit_once('.'));
    let mut own_hooks: Vec<String> = own_hooks.map(|(name, _)| format!("hook.{name}")).collect();
    own_hooks.dedup();
    let addresses = own.iter().filter(|line| line.setting.key.starts_with("remote.") && has_an_address(&line.setting.key));
    let addresses = addresses.map(|line| value(line)).chain(seen.addresses.iter().cloned()).collect();
    let at_home = settings.iter().filter(|setting| setting.value.as_deref() == Some(".")).filter_map(|setting| {
        let name = setting.key.strip_prefix("branch.")?;
        name.strip_suffix(".remote").or_else(|| name.strip_suffix(".pushremote")).map(str::to_owned)
    });
    let at_home = at_home.collect();
    let recurses = lines.iter().rfind(|line| line.setting.key == "submodule.recurse");
    let is_no = |value: &str| ["", "false", "no", "off", "0"].iter().any(|no| no.eq_ignore_ascii_case(value));
    let recurses = recurses.is_some_and(|line| !line.setting.value.as_deref().is_some_and(is_no));
    // Git takes the last of the two, whichever it is.
    let push_mode = lines.iter().rev().find_map(|line| {
        let value = line.setting.value.as_deref();
        match line.setting.key.as_str() {
            "push.recursesubmodules" => Some(value.and_then(|value| {
                ["check", "on-demand", "only"].into_iter().find(|mode| mode.eq_ignore_ascii_case(value))
            })),
            "submodule.recurse" => Some((!value.is_some_and(is_no)).then_some("on-demand")),
            _ => None,
        }
    });
    let push_mode = push_mode.flatten();
    // Some have a line about `origin` for all repositories in their own settings, which is no remote yet.
    let has_remote = lines.iter().any(|Line { setting, .. }| {
        let what = setting.key.strip_prefix("remote.").and_then(|key| key.rsplit_once('.')).map(|(_, what)| what);
        matches!(what, Some("url" | "pushurl" | "vcs")) && setting.value.as_ref().is_some_and(|value| !value.is_empty())
    });
    Ok(Found { place, shown, keys, sum, hooks_path, own_hooks, addresses, at_home, recurses, push_mode, has_remote, own_entries: None })
}

/// A file that others take in: where it really is, what is in it, and its entries.
type TakenIn = (PathBuf, Vec<u8>, Vec<Line>);

/// The files that `files` take in, whatever they make that depend on. An error if one of the paths leads to another
/// computer or can't be followed.
fn taken_in(place: &Place, files: &[PathBuf]) -> Result<Vec<TakenIn>, String> {
    let mut taken: Vec<TakenIn> = Vec::new();
    let mut open: Vec<(PathBuf, bool)> = files.iter().rev().map(|file| (file.clone(), true)).collect();
    while let Some((file, is_first)) = open.pop() {
        let Some(at) = real(&file) else { continue };
        if taken.iter().any(|(known, _, _)| *known == at) {
            continue;
        }
        if taken.len() >= MOST_INCLUDES {
            return Err("The settings include too many files.".to_owned());
        }
        let lines = settings_of_file(&at)?;
        let folder = file.parent().unwrap_or(&place.root);
        for Line { setting: Setting { key, value, .. }, .. } in &lines {
            let is_include = key == "include.path" || key.starts_with("includeif.") && key.ends_with(".path");
            if !is_include && key != "core.worktree" {
                continue;
            }
            let value = value.as_deref().unwrap_or_default();
            let named = expand(value).ok_or_else(|| format!("Can't determine the target of {}.", shortened(&format!("{key} = {value}"))))?;
            let next = if is_include { folder.join(named) } else { place.own.join(named) };
            if leads_elsewhere(&place.root, &next) {
                return Err(format!("The settings point to another computer ({}).", shortened(&format!("{key} = {value}"))));
            }
            if is_include {
                open.push((next, false));
            }
        }
        if !is_first {
            let bytes = fs::read(&at).map_err(|error| format!("{}: {error}", at.display()))?;
            taken.push((at, bytes, lines));
        }
    }
    Ok(taken)
}

fn hidden_git() -> Command {
    let mut git = horizon_tooling::process::hidden("git");
    is_of_another_git(&mut git);
    git.env("LC_ALL", "C");
    git
}

fn said(git: Command) -> Result<Vec<u8>, String> {
    match finish(git, &["config", "--list"], None, DEFAULT_TIMEOUT)? {
        (0, said, _) => Ok(said),
        (_, _, why) => Err(String::from_utf8_lossy(&why).trim().to_owned()),
    }
}

/// The entries of one file, read without looking at any repository.
fn settings_of_file(file: &Path) -> Result<Vec<Line>, String> {
    let mut git = hidden_git();
    git.current_dir(std::env::temp_dir()).env("GIT_DIR", NOWHERE);
    git.args(["config", "--file"]).arg(file).args(["--no-includes", "-z", "--list"]);
    let said = said(git)?;
    let entries = said.split(|byte| *byte == 0).filter(|entry| !entry.is_empty());
    Ok(entries.map(|entry| line_of(entry, String::new(), true)).collect())
}

/// Every entry that counts in `root`, in the order in which git reads them, and whether git said of each where it counts.
fn settings_in(root: &Path) -> Result<(Vec<Line>, bool), String> {
    let ask = |scope: &[&str]| {
        let mut git = hidden_git();
        git.current_dir(root).args(["config", "--list", "--show-origin", "-z"]).args(scope);
        said(git)
    };
    let said = match ask(&["--show-scope"]) {
        // One from before 2020 can't tell where an entry counts, but it can leave out what isn't the repository's own.
        Err(why) if why.contains("show-scope") => {
            let mut lines = Vec::new();
            for scope in [&["--local", "--includes"][..], &[][..]] {
                let said = ask(scope)?;
                let mut parts = said.split(|byte| *byte == 0);
                while let (Some(origin), Some(entry)) = (parts.next(), parts.next()) {
                    lines.push(line_of(entry, origin_of(origin), !scope.is_empty()));
                }
            }
            return Ok((as_own_where_known(lines), false));
        }
        said => said?,
    };
    let mut parts = said.split(|byte| *byte == 0);
    let mut lines = Vec::new();
    while let (Some(scope), Some(origin), Some(entry)) = (parts.next(), parts.next(), parts.next()) {
        let is_own = ![b"system".as_slice(), b"global", b"command"].contains(&scope);
        lines.push(line_of(entry, origin_of(origin), is_own));
    }
    Ok((lines, true))
}

/// From one list of the repository's own entries and one of all, the second with what is its own marked. What is only
/// in the second and lies in no file of the user can't be told apart, so it counts as the repository's.
fn as_own_where_known(lines: Vec<Line>) -> Vec<Line> {
    let (own, mut all): (Vec<Line>, Vec<Line>) = lines.into_iter().partition(|line| line.is_own);
    let of_the_user = |origin: &str| {
        let path = Path::new(origin);
        path.is_absolute() && (path.ends_with(".gitconfig") || path.ends_with("gitconfig") || path.ends_with("git/config"))
    };
    for line in &mut all {
        let origin = &line.setting.origin;
        line.is_own = own.iter().any(|own| own.setting.origin == *origin) || !of_the_user(origin);
    }
    all
}

fn origin_of(origin: &[u8]) -> String {
    let origin = String::from_utf8_lossy(origin);
    origin.strip_prefix("file:").unwrap_or(&origin).to_owned()
}

fn line_of(entry: &[u8], origin: String, is_own: bool) -> Line {
    let end = entry.iter().position(|byte| *byte == b'\n');
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let key = text(&entry[..end.unwrap_or(entry.len())]);
    let value = end.map(|end| text(&entry[end + 1..]));
    let is_text = std::str::from_utf8(entry).is_ok();
    Line { setting: Setting { key, value, origin, is_text }, raw: entry.to_vec(), is_own }
}

/// What git says about a folder whose settings it passes over, for example because it belongs to another user.
fn why_not_read(root: &Path) -> Result<String, String> {
    let mut git = hidden_git();
    git.current_dir(root).args(["rev-parse", "--absolute-git-dir"]);
    let (_, _, why) = finish(git, &["rev-parse"], None, DEFAULT_TIMEOUT)?;
    let why = String::from_utf8_lossy(&why);
    let why = why.trim();
    Ok(if why.is_empty() { "Git can't read the settings and reports no reason.".to_owned() } else { why.to_owned() })
}

/// A path as git reads one from its settings. `None` for the home of somebody else, the folder git is installed in and
/// what git may give a meaning of its own.
fn expand(path: &str) -> Option<PathBuf> {
    if path == "~" || path.starts_with("~/") {
        let home = std::env::var_os("HOME").map(PathBuf::from).or_else(std::env::home_dir)?;
        return Some(home.join(path[1..].trim_start_matches('/')));
    }
    (!path.is_empty() && !path.starts_with('~') && !path.starts_with("%(") && !path.starts_with(":(")).then(|| PathBuf::from(path))
}

fn real(path: &Path) -> Option<PathBuf> {
    dunce::canonicalize(path).ok()
}

fn text_of(path: &Path) -> Result<String, String> {
    path.to_str().map(str::to_owned).ok_or_else(|| format!("{} has a name that isn't valid UTF-8.", path.display()))
}

/// Each part with its length, so that nothing can move from one to the next.
fn checksum<'a>(parts: impl Iterator<Item = &'a [u8]>) -> String {
    let mut all = Vec::new();
    for part in parts {
        all.extend((part.len() as u64).to_le_bytes());
        all.extend(part);
    }
    sha256_hex(&all)
}

fn told(setting: &Setting) -> String {
    match &setting.value {
        Some(value) => shortened(&format!("{} = {value}", setting.key)),
        None => shortened(&setting.key),
    }
}

fn shortened(text: &str) -> String {
    let text = plain(text);
    match text.char_indices().nth(LONGEST_SHOWN) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// Without what turns the letters round, hides them or begins another line.
fn plain(text: &str) -> String {
    let is_odd = |c: char| {
        let hidden = matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}');
        c.is_control() || hidden || matches!(c, '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    text.chars().map(|c| if is_odd(c) { '\u{fffd}' } else { c }).collect()
}

/// Whether Git LFS has written this hook. It always writes the same text, which has changed a few times over the years.
fn is_of_lfs(name: &str, bytes: &[u8]) -> bool {
    const HEAD: &str = "#!/bin/sh\n";
    const LOOK: &str = "command -v git-lfs >/dev/null 2>&1 || { ";
    const LOST: &str = "This repository is configured for Git LFS but 'git-lfs' was not found on your path. If you no longer \
                        wish to use Git LFS, remove this hook by deleting ";
    if !["pre-push", "post-checkout", "post-commit", "post-merge"].contains(&name) {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else { return false };
    let Some(text) = text.trim_end_matches('\n').strip_prefix(HEAD) else { return false };
    let call = format!("git lfs {name} \"$@\"");
    let in_folder = format!("the '{name}' file in the hooks directory (set by 'core.hookspath'; usually '.git/hooks').");
    let echo = |text: &str, exit: u8| format!("{LOOK}echo >&2 \"\\n{text}\\n\"; exit {exit}; }}\n{call}");
    let set_up = "This repository has been set up with Git LFS but Git LFS is not installed.";
    let mut known = vec![
        call.clone(),
        echo(set_up, 0),
        echo(set_up, 2),
        echo(&format!("{LOST}.git/hooks/{name}."), 2),
        echo(&format!("{LOST}'.git/hooks/{name}'."), 2),
        echo(&format!("{LOST}{in_folder}"), 2),
        format!("{LOOK}printf >&2 \"\\n%s\\n\\n\" \"{LOST}{in_folder}\"; exit 2; }}\n{call}"),
    ];
    if name == "pre-push" {
        known.extend(["git lfs push --stdin $*", "git lfs push --stdin \"$@\""].map(str::to_owned));
    }
    known.iter().any(|known| known == text)
}

#[cfg(test)]
mod tests;
