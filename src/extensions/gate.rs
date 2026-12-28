//! The one gate for every path that an extension gives.
//!
//! First the text alone is looked at. Whatever names another computer, a device or a drive on which nothing is open is
//! refused there, since asking the disk about such a path already sends its text over the network. Then links and short
//! names are followed, and the real path has to lie where the extension may go.

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf, Prefix};
use std::rc::Rc;

use super::runtime::canonical_lenient;

/// The folders in Hex's profile that hold what the user writes.
const OF_THE_USER: [&str; 3] = ["scratchpads", "notes", "first_programs"];
/// More links in a row than this lead in a circle.
const MOST_LINKS: usize = 40;

/// The folders that no extension may change, whether they lie in an open one or not. They stay where they are while Hex
/// runs, so their real paths are only looked for once.
#[derive(Debug, Clone, Default)]
pub struct Guarded {
    /// Where Hex keeps its settings, what is trusted and the extensions of the user. They can't be read either.
    profile: Option<PathBuf>,
    /// What the user writes in there.
    of_the_user: Vec<PathBuf>,
    /// Where the program lies.
    program: Option<PathBuf>,
    /// Folders of extensions and folders with extensions in them. None lies in another.
    extensions: Vec<PathBuf>,
    /// The folders as they were given.
    known: Vec<PathBuf>,
}

impl Guarded {
    #[must_use]
    pub fn new(profile: Option<&Path>, program: Option<&Path>) -> Self {
        Self {
            of_the_user: profile.map_or_else(Vec::new, |at| OF_THE_USER.iter().map(|name| real_of(&at.join(name))).collect()),
            profile: profile.map(real_of),
            program: program.map(real_of),
            ..Self::default()
        }
    }

    /// Adds a folder of an extension or one with extensions in it.
    pub fn guard(&mut self, folder: &Path) {
        if self.known.iter().any(|known| known == folder) {
            return;
        }
        self.known.push(folder.to_path_buf());
        let real = real_of(folder);
        if !self.extensions.iter().any(|known| is_within(&real, known)) {
            self.extensions.retain(|known| !is_within(known, &real));
            self.extensions.push(real);
        }
    }
}

/// Where one extension may go right now.
#[derive(Default)]
pub(super) struct Gate {
    pub own: PathBuf,
    pub open: Vec<PathBuf>,
    /// The folder for what it keeps.
    pub kept: Option<PathBuf>,
    /// What the user picked in its settings.
    pub picked: Vec<PathBuf>,
    pub on_screen: Option<PathBuf>,
    pub guarded: Rc<Guarded>,
    /// It came with Hex.
    pub is_part_of_hex: bool,
}

/// A path that came through the gate.
#[derive(Debug)]
pub(super) struct Reached {
    /// As it was named, without `.` and `..`, for whatever shows it or opens it.
    pub path: PathBuf,
    /// With all links and short names followed. Files are read and written by this one.
    pub real: PathBuf,
    pub is_on_screen: bool,
}

impl Gate {
    /// The place that `raw` names, if the extension may read there. Says why not otherwise.
    pub fn reach(&self, raw: &str) -> Result<Reached, String> {
        let path = self.named(raw)?;
        let real = self.followed(&path).ok_or_else(|| format!("{raw} leads out of the folders that are open"))?;
        let is_on_screen = self.on_screen.as_deref().is_some_and(|file| parts(&real_of(file)) == parts(&real));
        if !is_on_screen && !self.roots().any(|root| is_within(&real, &real_of(root))) {
            return Err(format!("{raw} isn't in a folder that is open"));
        }
        if self.is_private(&real) {
            return Err(format!("{raw} belongs to Hex itself"));
        }
        Ok(Reached { path, real, is_on_screen })
    }

    /// Whether the extension may put a file there.
    pub fn may_write(&self, place: &Reached) -> Result<(), String> {
        self.may_change(place, false)
    }

    /// Whether it may change the text of the file on screen, which is only written when the user saves it. What comes
    /// with Hex is part of the editor there.
    pub fn may_type(&self) -> Result<(), String> {
        match &self.on_screen {
            Some(file) if !self.is_part_of_hex => {
                let place = Reached { path: file.clone(), real: real_of(file), is_on_screen: true };
                self.may_change(&place, true)
            }
            _ => Ok(()),
        }
    }

    fn may_change(&self, place: &Reached, is_typed: bool) -> Result<(), String> {
        let real = &place.real;
        let refused = |why: &str| Err(format!("{} can't be changed by an extension, {why}", place.path.display()));
        let kept = self.kept.as_deref().map(real_of).filter(|kept| is_within(real, kept));
        // Hex's profile can have such a name itself.
        let skipped = kept.as_ref().map_or(0, |kept| parts(kept).len());
        let mut names = parts(real).into_iter().skip(skipped).chain(parts(&place.path).into_iter().skip(skipped));
        let is_config = is_config_of_git(real) || is_config_of_git(&place.path);
        if names.any(|name| is_of_git_or_hex(&name)) || is_config || would_be_a_repository(real) {
            return refused("it belongs to git or to Hex");
        }
        if kept.is_some() {
            return Ok(());
        }
        if is_within(real, &real_of(&self.own)) {
            return refused("it lies in the folder of the extension itself. What it keeps goes into hex.kept_folder()");
        }
        if self.is_in_profile(real) && !(is_typed && self.is_text_of_the_user(real)) {
            return refused("it is where Hex keeps its own files");
        }
        if self.guarded.extensions.iter().any(|folder| is_within(real, folder)) {
            return refused("it belongs to an extension");
        }
        if self.is_part_of_the_program(real) {
            return refused("it belongs to the program of Hex");
        }
        Ok(())
    }

    /// The nearest folder at or over `from` that has something called `name` in it.
    pub fn find_up(&self, from: &str, name: &str, exists: impl Fn(&Reached) -> bool) -> Result<Option<PathBuf>, String> {
        let mut names = Path::new(name).components();
        let is_plain = !name.is_empty() && names.all(|part| matches!(part, Component::Normal(name) if is_a_name(name)));
        // Only what comes with Hex looks for a file in a folder.
        if !is_plain || !self.is_part_of_hex && name.contains(['/', '\\']) {
            return Err(format!("{name} is no name of a file"));
        }
        let from = self.reach(from)?;
        let mut at = if from.real.is_dir() { Some(from.path.as_path()) } else { from.path.parent() };
        while let Some(folder) = at {
            let found = folder.join(name);
            match found.to_str().map(|found| self.reach(found)) {
                Some(Ok(found)) if exists(&found) => return Ok(Some(folder.to_path_buf())),
                Some(Ok(_)) => at = folder.parent(),
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// The path in the extension's own folder, with `/` in it.
    pub fn in_own_folder(&self, place: &Reached) -> Option<String> {
        let own = real_of(&self.own);
        if !is_within(&place.real, &own) {
            return None;
        }
        let within = place.real.components().skip(own.components().count());
        Some(within.map(|part| part.as_os_str().to_str()).collect::<Option<Vec<_>>>()?.join("/"))
    }

    fn roots(&self) -> impl Iterator<Item = &Path> {
        let mine = std::iter::once(&self.own).chain(&self.kept).chain(&self.picked);
        mine.chain(&self.open).map(PathBuf::as_path)
    }

    /// What `raw` means, without a look at the disk.
    fn named(&self, raw: &str) -> Result<PathBuf, String> {
        if raw.trim().is_empty() {
            return Err("a path is needed".to_owned());
        }
        let given = Path::new(raw);
        if let Some(Component::Prefix(drive)) = given.components().next() {
            let drive = drive_of(drive.kind());
            let is_known = drive.is_some() && self.roots().chain(self.on_screen.as_deref()).any(|root| drive_in(root) == drive);
            if !is_known || !given.has_root() {
                return Err(format!("{raw} is on another computer or drive than the folders that are open"));
            }
        }
        let names_a_file = |part: Component| !matches!(part, Component::Normal(name) if !is_a_name(name));
        if !given.components().all(names_a_file) {
            return Err(format!("{raw} isn't a path that a file can have"));
        }
        Ok(cleaned(&self.own.join(given)))
    }

    /// The real path. Each link below the folders that are open is looked at before it is followed, since one that came
    /// with a project can lead to another computer. `None` if one does.
    fn followed(&self, path: &Path) -> Option<PathBuf> {
        let mut path = path.to_path_buf();
        for _ in 0..MOST_LINKS {
            let known = self.roots().filter(|root| is_within(&path, &cleaned(root))).map(|root| parts(&cleaned(root)).len());
            let known = known.max().unwrap_or(0);
            let mut below: Vec<&Path> = path.ancestors().filter(|at| parts(at).len() > known).collect();
            below.reverse();
            let link = below.into_iter().find_map(|at| Some((at, std::fs::read_link(at).ok()?)));
            let Some((at, target)) = link else { return Some(canonical_lenient(&path)) };
            let target = cleaned(&at.parent()?.join(target));
            let drive = drive_in(&target);
            if !self.roots().any(|root| drive_in(root) == drive || drive_in(&real_of(root)) == drive) {
                return None;
            }
            let rest = path.strip_prefix(at).ok()?;
            path = if rest.as_os_str().is_empty() { target } else { target.join(rest) };
        }
        None
    }

    fn is_in_profile(&self, real: &Path) -> bool {
        self.guarded.profile.as_deref().is_some_and(|profile| is_within(real, profile))
    }

    fn is_text_of_the_user(&self, real: &Path) -> bool {
        self.guarded.of_the_user.iter().any(|folder| is_within(real, folder))
    }

    /// Whether it is one of the files in which Hex keeps what it knows, or belongs to another extension.
    fn is_private(&self, real: &Path) -> bool {
        let is_mine = std::iter::once(&self.own).chain(&self.kept).any(|own| is_within(real, &real_of(own)));
        self.is_in_profile(real) && !is_mine && !self.is_text_of_the_user(real)
    }

    /// A project may lie below the folder of a Hex that is carried along on a stick, but not the other way round.
    fn is_part_of_the_program(&self, real: &Path) -> bool {
        let Some(program) = self.guarded.program.as_deref() else { return false };
        let is_project_below = |root: &PathBuf| {
            let root = real_of(root);
            is_within(real, &root) && parts(&root).len() > parts(program).len()
        };
        is_within(real, program) && !self.open.iter().any(is_project_below)
    }
}

/// `.` and `..` taken out without a look at the disk.
fn cleaned(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            part => out.push(part.as_os_str()),
        }
    }
    out
}

fn real_of(path: &Path) -> PathBuf {
    canonical_lenient(&cleaned(path))
}

/// The drive or the computer that a path begins with. The forms with and without `\\?\` mean the same.
fn drive_of(prefix: Prefix) -> Option<String> {
    match prefix {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(char::from(drive).to_ascii_lowercase().to_string()),
        Prefix::UNC(computer, share) | Prefix::VerbatimUNC(computer, share) => {
            Some(format!("//{}/{}", computer.to_str()?, share.to_str()?).to_lowercase())
        }
        Prefix::DeviceNS(_) | Prefix::Verbatim(_) => None,
    }
}

fn drive_in(path: &Path) -> Option<String> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => drive_of(prefix.kind()),
        _ => None,
    }
}

/// The parts of a path as they are compared, which on Windows is without regard to capitals.
fn parts(path: &Path) -> Vec<OsString> {
    let part = |part: Component| match part {
        Component::Prefix(prefix) => {
            drive_of(prefix.kind()).map_or_else(|| prefix.as_os_str().to_owned(), OsString::from)
        }
        part if cfg!(windows) => OsString::from(part.as_os_str().to_ascii_lowercase()),
        part => part.as_os_str().to_owned(),
    };
    path.components().map(part).collect()
}

fn is_within(path: &Path, folder: &Path) -> bool {
    let folder = parts(folder);
    !folder.is_empty() && parts(path).starts_with(&folder)
}

/// Whether a file can be called this. Windows opens something else for the others: a stream of a file for one with a
/// colon, a device for `con.txt`, and the file without them for one that ends with dots or blanks.
fn is_a_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else { return !cfg!(windows) };
    if !cfg!(windows) {
        return !name.contains('\0');
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
    let is_port = |port: &str| {
        let number = stem.strip_prefix(port).map(|rest| rest.chars().collect::<Vec<_>>());
        matches!(number.as_deref(), Some(['0'..='9' | '¹' | '²' | '³']))
    };
    let is_device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || is_port("COM") || is_port("LPT");
    !is_device && !name.ends_with(['.', ' ']) && !name.contains(|c: char| c.is_control() || ":/\\<>\"|?*".contains(c))
}

/// What git runs programs from, and what Hex takes for its own.
fn is_of_git_or_hex(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    [".git", ".hex"].contains(&name.as_str()) || name.ends_with(".hex-workspace")
}

/// Whether git reads it in every repository of the user, `~/.gitconfig` and `~/.config/git/config`. What they name runs,
/// and a folder with settings that somebody keeps in git often has them under such a name too.
fn is_config_of_git(path: &Path) -> bool {
    let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (file, folder) = (name(path), path.parent().map(name).unwrap_or_default());
    file.starts_with(".gitconfig") || file == "gitconfig" || file == "config" && folder == "git"
}

/// Whether a folder over it is one that git keeps a repository in, whatever it is called, or would be one with this
/// file in it. A `commondir` says that the other half of one lies elsewhere.
fn would_be_a_repository(real: &Path) -> bool {
    if real.file_name().is_some_and(|name| name.eq_ignore_ascii_case("commondir")) {
        return true;
    }
    let mut below = real;
    real.ancestors().skip(1).any(|folder| {
        let added = below.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
        below = folder;
        (added == "head" || folder.join("HEAD").is_file())
            && ["objects", "refs"].iter().all(|name| added == *name || folder.join(name).is_dir())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn gate(open: &str) -> Gate {
        Gate { own: PathBuf::from(open).join("own"), open: vec![open.into()], ..Gate::default() }
    }

    /// `named` never asks the disk, so none of these is looked for anywhere.
    #[cfg(windows)]
    #[test]
    fn another_computer_a_device_and_another_drive_are_refused_by_their_text() {
        let here = gate(r"C:\work");
        for raw in [
            "//host/share/x",
            r"\\host\share\x",
            r"/\host\share\x",
            r"\\?\UNC\host\share\x",
            r"\\.\pipe\x",
            r"\\?\pipe\x",
            r"\\.\C:\work\x",
            r"\\?\GLOBALROOT\Device\x",
            "D:/work/x",
            r"\\?\D:\work\x",
            "D:x",
            "C:x",
        ] {
            assert!(here.named(raw).unwrap_err().contains("another computer or drive"), "{raw}");
            assert!(here.reach(raw).is_err(), "{raw}");
        }
        assert_eq!(here.named("c:/work/a/../b.txt"), Ok(PathBuf::from(r"c:\work\b.txt")));
        assert_eq!(here.named("b.txt"), Ok(PathBuf::from(r"C:\work\own\b.txt")));
        assert_eq!(here.named("/../../work/b.txt"), Ok(PathBuf::from(r"C:\work\b.txt")));

        let far = gate(r"\\host\share");
        for raw in ["//host/share/x", "//HOST/Share/x", r"\\?\UNC\host\share\x"] {
            assert!(far.named(raw).is_ok(), "{raw}");
        }
        for raw in ["//host/other/x", "//host2/share/x", "C:/x"] {
            assert!(far.named(raw).is_err(), "{raw}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_name_that_windows_takes_for_something_else_is_refused() {
        let here = gate(r"C:\work");
        for name in [
            "a.txt:hidden",
            ".git::$INDEX_ALLOCATION/config",
            ".git./config",
            ".git /config",
            "...",
            "con",
            "NUL.txt",
            "com1",
            "LPT¹.x",
            "conin$",
            "a\u{0}b",
            "a\nb",
        ] {
            assert!(here.named(&format!("C:/work/{name}")).unwrap_err().contains("isn't a path"), "{name}");
        }
        for name in ["console.txt", ".config/x.hor", "com.txt", "com10", "a..b", "Ünï çødé.txt"] {
            assert!(here.named(&format!("C:/work/{name}")).is_ok(), "{name}");
        }
    }

    /// `open` is a project, and beside it lies `secret.txt`.
    fn place() -> (TempDir, Gate, impl Fn(&str) -> String) {
        let folder = tempfile::tempdir().unwrap();
        for within in ["open/sub", "own", "data/extensions/other", "data/extension_files/mine", "data/notes", "program/tools"] {
            fs::create_dir_all(folder.path().join(within)).unwrap();
        }
        fs::write(folder.path().join("secret.txt"), "x").unwrap();
        let at = |name: &str| folder.path().join(name);
        let mut guarded = Guarded::new(Some(&at("data")), Some(&at("program")));
        guarded.guard(&at("brought"));
        let gate = Gate {
            own: at("own"),
            open: vec![at("open")],
            kept: Some(at("data/extension_files/mine")),
            guarded: Rc::new(guarded),
            ..Gate::default()
        };
        let base = folder.path().to_string_lossy().replace('\\', "/");
        (folder, gate, move |name: &str| format!("{base}/{name}"))
    }

    fn writes(gate: &Gate, raw: &str) -> Result<(), String> {
        gate.reach(raw).and_then(|place| gate.may_write(&place))
    }

    #[test]
    fn what_starts_programs_is_never_written() {
        let (folder, mut gate, at) = place();
        assert_eq!(writes(&gate, &at("open/new/a.txt")), Ok(()));
        assert_eq!(writes(&gate, &at("open/.github/a.yml")), Ok(()));
        assert_eq!(writes(&gate, &at("data/extension_files/mine/a.txt")), Ok(()));
        for exists in [false, true] {
            if exists {
                fs::create_dir_all(folder.path().join("open/.git/hooks")).unwrap();
                fs::create_dir_all(folder.path().join("open/.hex")).unwrap();
            }
            for name in [
                ".git/config",
                ".GIT/config",
                "sub/../.git/hooks/pre-commit",
                ".git",
                "sub/.git",
                ".hex/settings.hor",
                ".Hex/settings.hor",
                "all.hex-workspace",
                "ALL.HEX-WORKSPACE",
            ] {
                let refused = writes(&gate, &at(&format!("open/{name}"))).unwrap_err();
                assert!(refused.contains("belongs to git or to Hex") && refused.contains("open"), "{name}: {refused}");
            }
        }
        // Not even if that folder itself is open, or the repository has another name.
        gate.open.push(folder.path().join("open/.git"));
        assert!(writes(&gate, &at("open/.git/config")).is_err());
        let bare = folder.path().join("open/bare");
        for within in ["objects", "refs", "hooks"] {
            fs::create_dir_all(bare.join(within)).unwrap();
        }
        fs::write(bare.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert!(writes(&gate, &at("open/bare/config")).is_err());
        assert!(writes(&gate, &at("open/bare/hooks/pre-commit")).is_err());
    }

    #[test]
    fn a_config_that_git_reads_everywhere_is_never_written() {
        let (folder, mut gate, at) = place();
        for name in [".gitconfig", ".GitConfig", ".gitconfig.local", "gitconfig", ".config/git/config", "git/config"] {
            let refused = writes(&gate, &at(&format!("open/{name}"))).unwrap_err();
            assert!(refused.contains("belongs to git or to Hex"), "{name}: {refused}");
            gate.on_screen = Some(folder.path().join("open").join(name));
            assert!(gate.may_type().is_err(), "{name}");
        }
        gate.on_screen = None;
        for name in ["config", ".config/other/config", "git/config.txt", "git/config/a.txt", ".gitattributes", "GitConfig.cs", "gitconfig_reader.py"] {
            assert_eq!(writes(&gate, &at(&format!("open/{name}"))), Ok(()), "{name}");
        }
    }

    /// Whatever comes last would make git take the folder for one.
    #[test]
    fn a_repository_isnt_put_together_file_by_file() {
        let (folder, gate, at) = place();
        let files = ["HEAD", "objects/a", "refs/a"];
        for last in files {
            let name = format!("open/last-{}", last.replace('/', "-"));
            for file in files.into_iter().filter(|file| *file != last) {
                let raw = at(&format!("{name}/{file}"));
                assert_eq!(writes(&gate, &raw), Ok(()), "{file}");
                fs::create_dir_all(Path::new(&raw).parent().unwrap()).unwrap();
                fs::write(raw, "ref: refs/heads/main\n").unwrap();
            }
            assert!(writes(&gate, &at(&format!("{name}/{last}"))).unwrap_err().contains("belongs to git"), "{last}");
            assert!(writes(&gate, &at(&format!("{name}/{last}/deeper/x"))).is_err() || last == "HEAD", "{last}");
            assert_eq!(writes(&gate, &at(&format!("{name}/config"))), Ok(()), "it isn't one yet");
            assert!(!folder.path().join(&name).join(last).exists());
        }
        assert_eq!(writes(&gate, &at("open/head")), Ok(()));
        for name in ["commondir", "x/CommonDir"] {
            assert!(writes(&gate, &at(&format!("open/{name}"))).is_err(), "{name}");
        }
        assert_eq!(writes(&gate, &at("open/commondir.txt")), Ok(()));
    }

    #[test]
    fn a_folder_in_a_guarded_one_is_not_kept_twice() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let mut guarded = Guarded::default();
        for name in ["all/a", "all/b", "all", "all/c", "alone", "all"] {
            guarded.guard(&at(name));
        }
        assert_eq!(guarded.extensions, [real_of(&at("all")), real_of(&at("alone"))]);
    }

    #[test]
    fn hex_and_the_extensions_are_never_written_even_if_all_of_it_is_open() {
        let (folder, mut gate, at) = place();
        gate.open.push(folder.path().to_path_buf());
        for name in [
            "own/main.hor",
            "data/notes/a.txt",
            "brought/other/main.hor",
            "program/hex.exe",
            "program/tools/x",
        ] {
            assert!(gate.reach(&at(name)).is_ok(), "{name}");
            let refused = writes(&gate, &at(name)).unwrap_err();
            assert!(refused.contains(name.rsplit('/').next().unwrap()), "{name}: {refused}");
        }
        for name in ["data/settings.hor", "data/extensions/other/main.hor", "data/extension_files/other/a.txt"] {
            assert!(gate.reach(&at(name)).unwrap_err().contains("belongs to Hex itself"), "{name}");
        }
        // A project that lies below the program is one all the same.
        gate.open.push(folder.path().join("program/tools"));
        assert_eq!(writes(&gate, &at("program/tools/x")), Ok(()));
        assert!(writes(&gate, &at("program/hex.exe")).is_err());
    }

    #[test]
    fn the_text_on_screen_follows_the_same_rules_for_an_extension_of_the_user() {
        let (folder, mut gate, _) = place();
        let cases = [("open/a.txt", true), ("data/notes/a.txt", true), ("secret.txt", true), ("open/.git/COMMIT_EDITMSG", false), ("data/settings.hor", false), ("own/main.hor", false)];
        for (name, may) in cases {
            gate.on_screen = Some(folder.path().join(name));
            gate.is_part_of_hex = false;
            assert_eq!(gate.may_type().is_ok(), may, "{name}");
            gate.is_part_of_hex = true;
            assert_eq!(gate.may_type(), Ok(()), "{name}");
        }
        gate.on_screen = None;
        assert_eq!(gate.may_type(), Ok(()));
    }

    #[test]
    fn find_up_takes_the_name_of_a_file_and_nothing_else() {
        let (folder, mut gate, at) = place();
        for name in ["project.hor", ".config/x.hor"] {
            let file = folder.path().join("open").join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        let find = |gate: &Gate, name: &str| gate.find_up(&at("open/sub/a.txt"), name, |place| place.real.exists());
        assert_eq!(find(&gate, "project.hor"), Ok(Some(PathBuf::from(at("open")))));
        assert_eq!(find(&gate, "secret.txt"), Ok(None), "it lies over the folder that is open");
        let outside = at("secret.txt");
        let names = ["", ".", "..", "../secret.txt", "../../../x", ".config/x.hor", "/x", &outside, "//host/a/b"];
        for name in names {
            assert!(find(&gate, name).unwrap_err().contains("no name of a file"), "{name}");
        }
        // What comes with Hex looks for a file in a folder too, and still can't leave.
        gate.is_part_of_hex = true;
        assert!(find(&gate, ".config/x.hor").unwrap().is_some());
        for name in ["", "..", "../secret.txt", &outside, "//host/a/b"] {
            assert!(find(&gate, name).is_err(), "{name}");
        }
    }

    #[test]
    fn a_link_leads_nowhere_that_is_not_open() {
        let (folder, gate, at) = place();
        let link = |to: &Path, name: &str| {
            let from = folder.path().join("open").join(name);
            #[cfg(unix)]
            std::os::unix::fs::symlink(to, &from).unwrap();
            #[cfg(windows)]
            {
                // One of these needs no rights that a user doesn't have, but it takes a `/` for an option. The folder for
                // what is temporary can have some, as a shell writes it.
                let [from, to] = [from.as_path(), to].map(|path| path.to_string_lossy().replace('/', "\\"));
                let made = horizon_tooling::process::hidden("cmd").args(["/c", "mklink", "/J"]).args([from, to]).output().unwrap();
                assert!(made.status.success(), "{made:?}");
            }
        };
        fs::create_dir_all(folder.path().join("open/.git")).unwrap();
        link(folder.path(), "out");
        link(&folder.path().join("open/.git"), "inner");
        link(&folder.path().join("open/sub"), "fine");
        link(&folder.path().join("open/circle"), "circle");
        assert!(gate.reach(&at("open/out/secret.txt")).is_err());
        assert!(writes(&gate, &at("open/inner/config")).unwrap_err().contains("belongs to git"));
        assert_eq!(writes(&gate, &at("open/fine/a.txt")), Ok(()));
        assert!(gate.reach(&at("open/circle/a.txt")).is_err());
        assert!(gate.reach(&at("open/../secret.txt")).is_err());
    }
}
