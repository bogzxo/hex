//! The Hex before this one, up to 4.0.9, which was another program. This one takes its place.
//!
//! It is installed beside the earlier one and started. Only when it has shown that it runs, the earlier one is removed. So whatever ends
//! in between, one of the two always starts. What is removed is what the earlier installer wrote down itself, in `.hex-install.json` in
//! its folder, and what it is known to have entered in Windows. Settings, chats, extensions and whatever else lies there stay.
//!
//! The updater of the earlier Hex loads a package from the release that GitHub calls the latest one, copies the folder `installer` out of
//! it into the folder for temporary files and starts the `Hex.Installer` there. That is our installer under this name, with everything in
//! it. The earlier Hex Setup, and the updater on a Mac, put the whole package in the place of the old program instead, and start the `Hex`
//! that is in it. That is our starter, which starts the installer beside it.
//!
//! On Linux the archives up to 5.1 count as an earlier one too. `install.sh`, or somebody by hand, has put one into a folder, and
//! `installed_files.txt` in it names every file. This Hex may be installed into the same folder, beside those files. On macOS it is the app of a
//! disk image, which goes into the trash as a whole.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;

use crate::disk;
use crate::fault::{Fault, Result};
use crate::install::{Done, Work, remove_folders_of};
use crate::names::Name;
use crate::process;
use crate::source::{Event, Talk};
use crate::system::System;

/// What the earlier installer wrote down about itself.
pub const RECORD: &str = ".hex-install.json";
/// What an archive for Linux says about itself, one name on a line.
pub const ARCHIVE: &str = "installed_files.txt";
/// The app of Hex on macOS.
pub const APP: &str = "HexRS.app";
/// What Hex is called in every app of it.
const IDENTIFIER: &str = "<string>games.horizon.hex</string>";
/// The program in an archive and in the app of a disk image.
pub const ARCHIVE_PROGRAM: &str = "hex-ide";
/// The name of the earlier program.
pub const PROGRAM: &str = if cfg!(windows) { "Hex.exe" } else { "Hex" };
/// The name of the earlier installer, in the folder `installer`.
pub const INSTALLER: &str = if cfg!(windows) { "Hex.Installer.exe" } else { "Hex.Installer" };
/// The folders of both kinds of it, in the folder for programs of a user.
pub const FOLDERS: [&str; 2] = ["Hex", "Hex Dev"];
/// Its starter puts this behind the command line, so that nobody starts the same again when it goes wrong.
const OWN_START: &str = "--own-start";
/// The starter of Hex names the folder of the earlier one here, so that the first start can take along its settings.
pub const FOLDER: &str = "HEXRS_EARLIER";

/// The record of 4.0.9 has fifteen thousand bytes.
const RECORD_MOST: u64 = 16 << 20;
/// How long the earlier Hex may take to close. It has asked about unsaved files before it starts the installer.
const CLOSES_WITHIN: Duration = Duration::from_secs(if cfg!(feature = "testing") { 2 } else { 60 });
/// Its copies in the folder for temporary files.
const COPY: &str = "hex-setup-";
const COPY_MARK: &str = ".hex-setup-copy";
const COPY_PACKAGE: &str = "hex-update-package.zip";

/// What was chosen in the earlier installer, as far as there is the same here.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Choices {
    pub(crate) desktop_hex: bool,
    pub(crate) application_menu: bool,
    pub(crate) windows_explorer_menu: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self { desktop_hex: true, application_menu: true, windows_explorer_menu: false }
    }
}

#[derive(Deserialize)]
struct Record {
    product: String,
    schema: u32,
    #[serde(default)]
    integration: Option<Choices>,
    // A name that leads out of the folder makes the whole record worthless.
    files: Vec<Name>,
}

/// An earlier Hex in a folder.
pub(crate) struct Earlier {
    root: PathBuf,
    /// The file that names the others.
    record: &'static str,
    files: Vec<Name>,
    written: SystemTime,
    pub(crate) choices: Choices,
}

impl Earlier {
    /// Reads its record. There is nothing if no earlier Hex is there, or only a portable copy, which nobody installed.
    pub(crate) fn read(root: &Path) -> Result<Option<Self>> {
        if is_app(root) {
            return Ok(Some(Self::of_app(root)));
        }
        let open = |record: &str| -> Result<Option<(PathBuf, Vec<u8>)>> {
            let path = disk::inside(root, &Name::new(record).expect("a good name"))?;
            match disk::read_small(&path, RECORD_MOST) {
                Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
                other => other.map(|bytes| Some((path.clone(), bytes))).map_err(|error| disk::fault(&path, error)),
            }
        };
        let Some((path, bytes)) = open(RECORD)? else {
            let archive = if cfg!(any(target_os = "linux", feature = "testing")) { open(ARCHIVE)? } else { None };
            return archive.map(|(path, bytes)| Self::of_archive(root, &path, &bytes)).transpose();
        };
        let strange = |why: String| Fault::BadList(format!("{} {why}", path.display()));
        let record: Record = serde_json::from_slice(&bytes).map_err(|error| strange(format!("can't be read: {error}")))?;
        if record.product != "bogzxo.Hex" || record.schema != 1 {
            return Err(strange("belongs to another program".into()));
        }
        let written = fs::metadata(&path).and_then(|about| about.modified()).map_err(|error| disk::fault(&path, error))?;
        Ok(Some(Self { root: root.into(), record: RECORD, files: record.files, written, choices: record.integration.unwrap_or_default() }))
    }

    fn of_archive(root: &Path, path: &Path, bytes: &[u8]) -> Result<Self> {
        let strange = |why: &str| Fault::BadList(format!("{} {why}", path.display()));
        let text = std::str::from_utf8(bytes).map_err(|_| strange("isn't a text"))?;
        let files: Vec<_> = text.lines().filter(|line| !line.is_empty()).map(|line| Name::new(line.strip_prefix("./").unwrap_or(line)).map_err(|_| strange("names a file outside of the folder"))).collect::<Result<_>>()?;
        if !files.iter().any(|name| name.as_str() == ARCHIVE_PROGRAM) {
            return Err(strange("belongs to another program"));
        }
        let written = fs::metadata(path).and_then(|about| about.modified()).map_err(|error| disk::fault(path, error))?;
        Ok(Self { root: root.into(), record: ARCHIVE, files, written, choices: Choices { desktop_hex: false, ..Choices::default() } })
    }

    /// The app of a disk image, which has everything in it.
    fn of_app(app: &Path) -> Self {
        let programs = [ARCHIVE_PROGRAM, "hidl", "horizon-player", "horizon-app"].map(|name| Name::new(format!("Contents/MacOS/{name}")).expect("a good name"));
        Self { root: app.into(), record: INFO, files: programs.into(), written: SystemTime::now(), choices: Choices { desktop_hex: false, ..Choices::default() } }
    }

    fn is_archive(&self) -> bool {
        self.record == ARCHIVE
    }

    /// What it is called in a message.
    fn called(&self) -> &'static str {
        match self.record {
            ARCHIVE => "The Hex from the archive",
            INFO => "The Hex from the disk image",
            _ => "Hex 4",
        }
    }

    /// Whether one of its programs runs.
    pub(crate) fn runs(&self) -> bool {
        self.files.iter().filter(|name| self.record == INFO || name.as_str().ends_with(".exe") || [PROGRAM, "installer/Hex.Installer", ARCHIVE_PROGRAM].contains(&name.as_str())).any(|name| disk::runs(&name.under(&self.root)))
    }

    /// Removes it, and says whether nothing of it is left. What stays now is removed the next time, as its record goes last.
    fn remove(&self, system: &dyn System, talk: &mut dyn Talk) -> bool {
        if self.runs() {
            talk.say(Event::Note(&format!("{} in {} is running. It is removed after it is closed", self.called(), self.root.display())));
            return false;
        }
        let entries = system.withdraw_earlier(&self.root);
        if let Err(why) = &entries {
            talk.say(Event::Note(&format!("A shortcut or an entry of the earlier Hex couldn't be removed: {why}")));
        }
        if self.record == INFO {
            // In the folder for apps the new one has taken its place by now. Elsewhere it only has to go.
            let recycled = if is_app(&self.root) { system.recycle(&self.root) } else { Ok(()) };
            if let Err(why) = &recycled {
                talk.say(Event::Note(&format!("{} couldn't be moved to the trash: {why}", self.root.display())));
            }
            return entries.is_ok() && recycled.is_ok();
        }
        let mut left = self.remove_files(system);
        if !self.is_archive() {
            remove_modules(&self.root, system, &mut left);
            remove_leftovers(&self.root, system, talk, &mut left);
        }
        if let Some(first) = left.first() {
            talk.say(Event::Note(&format!("{} files of the earlier Hex are in use and are removed next time, including {}", left.len(), first.display())));
        }
        if entries.is_err() || !left.is_empty() {
            return false;
        }
        disk::remove(&self.root.join(self.record)).is_ok() && {
            disk::remove_empty(&self.root);
            true
        }
    }

    /// Deletes the files of the record. One that was changed after the installation goes into the Recycle Bin.
    fn remove_files(&self, system: &dyn System) -> Vec<PathBuf> {
        let mut left = Vec::new();
        // Some disks know the time only to two seconds.
        let changed = |about: &fs::Metadata| about.modified().is_ok_and(|time| time > self.written + Duration::from_secs(3));
        for name in &self.files {
            // Through a link it would be somebody else's file.
            let Ok(path) = disk::inside(&self.root, name) else { continue };
            let gone = match fs::symlink_metadata(&path) {
                Err(error) => matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory),
                Ok(about) if about.is_dir() => true,
                Ok(about) if changed(&about) => system.recycle(&path).is_ok(),
                Ok(_) => disk::remove(&path).is_ok(),
            };
            if !gone {
                left.push(path);
            }
        }
        remove_folders_of(&self.root, self.files.iter());
        left
    }
}

/// Puts the modules into the Recycle Bin that the earlier Hex had loaded. They aren't in its record, but it marks each of them.
fn remove_modules(root: &Path, system: &dyn System, left: &mut Vec<PathBuf>) {
    let Ok(folder) = disk::inside(root, &Name::new("data/modules").expect("a good name")) else { return };
    let is_module = |path: &Path| {
        let inside: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        let is_known = |path: &PathBuf| path.ends_with("active.txt") || path.join("module.json").is_file();
        inside.iter().any(|path| path.join("module.json").is_file()) && inside.iter().all(is_known)
    };
    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) && is_module(&entry.path()) && system.recycle(&entry.path()).is_err() {
            left.push(entry.path());
        }
    }
    disk::remove_empty(&folder);
    disk::remove_empty(&root.join("data"));
}

/// Whether this is a number as the earlier installer puts it behind a name.
fn is_number(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|sign| sign.is_ascii_hexdigit())
}

/// Removes what a broken update of the earlier Hex has left, beside its folder and in the one for temporary files.
fn remove_leftovers(root: &Path, system: &dyn System, talk: &mut dyn Talk, left: &mut Vec<PathBuf>) {
    let _ = disk::remove(&with_ending(root, ".install-lock"));
    let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let folders = |folder: &Path| -> Vec<(PathBuf, String)> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
        entries.map(|entry| (entry.path(), entry.file_name().to_string_lossy().into_owned())).collect()
    };
    for (path, called) in folders(root.parent().unwrap_or(root)) {
        let ending = called.strip_prefix(&name).and_then(|rest| rest.strip_prefix(".previous-").or_else(|| rest.strip_prefix(".stage-")));
        if !ending.is_some_and(is_number) {
            continue;
        }
        // It is a copy of the whole folder, with its own record and with settings that are kept as well.
        if let Ok(Some(copy)) = Earlier::read(&path) {
            let still = copy.remove_files(system);
            if still.is_empty() {
                let _ = disk::remove(&path.join(RECORD));
            }
            left.extend(still);
        }
        if !disk::remove_empty(&path) {
            talk.say(Event::Note(&format!("{} was left by an incomplete update of Hex 4 and contains other files, so it was kept", path.display())));
        }
    }
    let own = process::own().unwrap_or_default();
    for (path, called) in folders(&process::temporary()) {
        let marked = || fs::read_to_string(path.join(COPY_MARK)).is_ok_and(|mark| mark == called);
        if called.strip_prefix(COPY).is_some_and(is_number) && marked() && !own.starts_with(&path) {
            remove_copy(&path);
        }
    }
}

/// Deletes a copy of our installer in the folder for temporary files, with the package beside it. The mark goes last, so that the next try
/// knows it again.
fn remove_copy(folder: &Path) {
    if [INSTALLER, COPY_PACKAGE, COPY_MARK].iter().all(|name| disk::remove(&folder.join(name)).is_ok()) {
        disk::remove_empty(folder);
    }
}

/// Deletes the package beside our installer in the folder for temporary files. All that is in it is in this program as well, and its room is
/// needed.
pub(crate) fn forget_package(own: &Path) {
    let folder = own.parent().unwrap_or(own);
    let called = folder.file_name().unwrap_or_default().to_string_lossy();
    if called.strip_prefix(COPY).is_some_and(is_number) && fs::read_to_string(folder.join(COPY_MARK)).is_ok_and(|mark| mark == called) {
        let _ = disk::remove(&folder.join(COPY_PACKAGE));
    }
}

/// The same path with something behind its name.
fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    path.with_file_name(name)
}

impl Work<'_> {
    /// Finds the earlier Hex, in the folders that are named here and in those that the system knows, and remembers to take its place. It
    /// gives back what was chosen for the first of them.
    pub(crate) fn find_earlier(&mut self, named: Option<&Path>) -> Result<Option<(PathBuf, Choices)>> {
        let (mut found, mut known): (Vec<(PathBuf, Choices)>, _) = (Vec::new(), BTreeSet::new());
        for root in named.map(Path::to_path_buf).into_iter().chain(self.system.earlier()) {
            // An installed program is in one folder, however somebody wrote its path.
            if known.insert(root.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase())
                && let Ok(Some(earlier)) = Earlier::read(&root)
                && (self.home.root() != root || earlier.is_archive())
            {
                found.push((root, earlier.choices));
            }
        }
        let roots: Vec<_> = found.iter().map(|(root, _)| root.clone()).collect();
        self.change(|state| {
            for root in roots {
                if !state.earlier.contains(&root) {
                    state.earlier.push(root);
                }
            }
        })?;
        Ok(found.into_iter().next())
    }

    /// Lists this version in the system and removes the earlier Hex, if this one has shown that it runs. Before that, and as long as the earlier
    /// one runs, nothing is removed. If it was stopped in the middle, it goes on when it is called again.
    pub fn finish(&mut self) -> Result<Done> {
        let state = self.home.state(self.trust)?;
        let runs = state.trial.is_none() && state.current.as_ref().and_then(|name| state.sets.get(name)).is_some_and(|set| set.good);
        if !runs {
            return Ok(Done::Nothing);
        }
        if state.earlier.is_empty() {
            // While an update waited for its first start, the version before was the one to list.
            self.enter();
            return Ok(Done::Nothing);
        }
        for root in &state.earlier {
            let gone = match Earlier::read(root) {
                Ok(Some(earlier)) => earlier.remove(self.system, self.talk),
                Ok(None) => {
                    disk::remove_empty(root);
                    true
                }
                // Nobody knows what is its own there, now or later.
                Err(why @ (Fault::BadList(_) | Fault::Link(_))) => {
                    self.talk.say(Event::Note(&format!("The earlier Hex in {} was kept. {why}", root.display())));
                    true
                }
                Err(_) => false,
            };
            if gone {
                self.change(|state| state.earlier.retain(|other| other != root))?;
            }
        }
        // A kind of file may belong to nobody now.
        self.enter();
        Ok(Done::Now)
    }
}

/// What an app says about itself.
const INFO: &str = "Contents/Info.plist";

/// Whether this app is one of Hex.
pub(crate) fn has_our_mark(app: &Path) -> bool {
    disk::read_small(&app.join(INFO), 1 << 20).is_ok_and(|text| String::from_utf8_lossy(&text).contains(IDENTIFIER))
}

/// Whether this is the app of a disk image, with everything in it.
pub(crate) fn is_app(app: &Path) -> bool {
    app.join("Contents/MacOS").join(ARCHIVE_PROGRAM).is_file() && has_our_mark(app)
}

/// The files of an archive in this folder, by their first part. This Hex can be installed beside them.
pub(crate) fn archive_in(root: &Path) -> Option<BTreeSet<String>> {
    let earlier = Earlier::read(root).ok()??;
    let first = |name: &Name| name.as_str().split('/').next().unwrap_or_default().to_owned();
    earlier.is_archive().then(|| earlier.files.iter().map(first).chain([ARCHIVE.to_owned()]).collect())
}

/// Uninstalls the earlier Hex because somebody asked for that, whether or not this one is installed.
pub(crate) fn uninstall(root: &Path, system: &dyn System, talk: &mut dyn Talk) -> Result<()> {
    let earlier = Earlier::read(root)?.ok_or_else(|| Fault::NotInstalled(root.into()))?;
    if earlier.runs() {
        return Err(Fault::Running);
    }
    if earlier.remove(system, talk) { Ok(()) } else { Err(Fault::Held(root.into())) }
}

/// What the earlier Hex, or its entry in the list of apps, asks of an installer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Handover {
    /// Its folder.
    pub(crate) root: PathBuf,
    /// What was open in it.
    pub(crate) open: Option<PathBuf>,
    /// The list of folders that was open in it, which only the earlier one reads.
    workspace: Option<PathBuf>,
    /// It shall go, and nothing take its place.
    pub(crate) uninstall: bool,
    /// The package was put in the place of the earlier program, so there is no earlier program any more that could start again.
    own_start: bool,
    /// The program that started this one for uninstalling.
    pub(crate) after: Option<PathBuf>,
}

impl Handover {
    /// Reads the command line that all versions from 2.5.0 to 4.0.9 use. What isn't known is left out, as there is nobody who could put it
    /// right. It is nothing if it is one of our own.
    pub(crate) fn read(arguments: &[String]) -> Option<Self> {
        let mut handover = Self::default();
        let mut rest = arguments.iter();
        while let Some(argument) = rest.next() {
            match argument.as_str() {
                "--target" => handover.root = rest.next()?.into(),
                "--restart-folder" => handover.open = rest.next().map(PathBuf::from).or(handover.open),
                "--restart-workspace" => handover.workspace = rest.next().map(PathBuf::from),
                "--after" => handover.after = rest.next().map(PathBuf::from),
                "--version" | "--channel" | "--package" | "--wait-pid" | "--wait-start" | "--restart-user" => drop(rest.next()),
                "--uninstall" => handover.uninstall = true,
                OWN_START => handover.own_start = true,
                _ => {}
            }
        }
        handover.root.is_absolute().then_some(handover)
    }

    /// Waits until the earlier Hex has closed. It keeps its settings when it does. If it takes too long, this one is installed all the same.
    pub(crate) fn wait(&self) {
        let until = Instant::now() + CLOSES_WITHIN;
        while disk::runs(&self.root.join(PROGRAM)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Where this Hex goes, beside the earlier one, so on the disk that somebody chose for it.
    pub(crate) fn place(&self) -> PathBuf {
        self.root.with_file_name("HexRS")
    }

    /// Starts the earlier Hex again with what was open, after this one couldn't be installed. Nothing in its folder has changed.
    pub(crate) fn start_again(&self) {
        let program = self.root.join(PROGRAM);
        if self.own_start || !program.is_file() {
            return;
        }
        let mut command = std::process::Command::new(&program);
        command.current_dir(&self.root).args(["--window", "--resume-update"]);
        for (name, open) in [("--workspace-file", &self.workspace), ("--folder", &self.open)] {
            if let Some(open) = open {
                command.arg(name).arg(open);
            }
        }
        let _ = process::launch(&mut command);
    }
}

/// The installer beside a starter that was put in the place of the earlier program.
pub(crate) fn installer_beside(own: &Path) -> Option<PathBuf> {
    let is_named = own.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.eq_ignore_ascii_case(PROGRAM));
    let installer = own.with_file_name("installer").join(INSTALLER);
    (is_named && installer.is_file()).then_some(installer)
}

/// Starts that installer. Windows and other programs still start the earlier Hex for things that nobody waits for, and get a quiet end.
pub(crate) fn start_installer(own: &Path, installer: &Path, arguments: &[String]) -> Result<i32> {
    if arguments.iter().any(|argument| argument == "--background" || argument.eq_ignore_ascii_case("-Embedding") || argument.starts_with("--mcp")) {
        return Ok(0);
    }
    let mut command = std::process::Command::new(installer);
    command.arg("--target").arg(own.parent().unwrap_or(own)).arg(OWN_START);
    if let Some(open) = arguments.iter().find(|argument| Path::new(argument).is_dir()) {
        command.arg("--restart-folder").arg(open);
    }
    process::launch(&mut command).map(|()| 0).map_err(|error| disk::fault(installer, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &[&str]) -> Option<Handover> {
        Handover::read(&line.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn the_command_line_of_every_earlier_version_is_read() {
        let root = if cfg!(windows) { r"C:\Users\kim\AppData\Local\Programs\Hex" } else { "/home/kim/.local/opt/hex" };
        let folder = if cfg!(windows) { r"D:\my project" } else { "/home/kim/my project" };
        let plain = Handover { root: root.into(), ..Handover::default() };
        // 2.5.0, 2.6.0, 3.1.0 and 3.7.5, each with what came new in it.
        let mut line = vec!["--target", root, "--update", "--version", "v5.0.0", "--wait-pid", "1234", "--wait-start", "638000000000000000"];
        assert_eq!(read(&line), Some(plain.clone()));
        line.extend(["--package", "a.zip"]);
        assert_eq!(read(&line), Some(plain.clone()));
        line.extend(["--channel", "stable"]);
        assert_eq!(read(&line), Some(plain.clone()));
        line.extend(["--restart-workspace", "a.hexws", "--restart-folder", folder, "--restart-user", "S-1-5-21"]);
        assert_eq!(read(&line), Some(Handover { open: Some(folder.into()), workspace: Some("a.hexws".into()), ..plain.clone() }));
        assert_eq!(read(&["--uninstall", "--target", root]), Some(Handover { uninstall: true, ..plain.clone() }));
        assert_eq!(read(&["--target", root, OWN_START]), Some(Handover { own_start: true, ..plain }));
        // Ours, and those with which nobody can do anything.
        for line in [vec!["--quiet", "--uninstall", "--into", root], vec![], vec!["--target"], vec!["--target", "Hex", "--update"], vec!["--target", ""]] {
            assert_eq!(read(&line), None, "{line:?}");
        }
    }

    #[test]
    fn a_record_that_leads_somewhere_else_or_isn_t_one_removes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("Hex");
        fs::create_dir_all(&root).unwrap();
        assert!(Earlier::read(&root).unwrap().is_none(), "a portable copy has no record");
        for bad in [
            "",
            "{",
            r#"{"product":"bogzxo.Hex","schema":1}"#,
            r#"{"product":"bogzxo.Hex","schema":2,"files":[]}"#,
            r#"{"product":"another","schema":1,"files":[]}"#,
            r#"{"product":"bogzxo.Hex","schema":1,"files":["Hex.exe","../notes.txt"]}"#,
            r#"{"product":"bogzxo.Hex","schema":1,"files":["C:/Windows/notepad.exe"]}"#,
        ] {
            fs::write(root.join(RECORD), bad).unwrap();
            assert!(matches!(Earlier::read(&root), Err(Fault::BadList(_))), "{bad} went through");
        }
        fs::write(root.join(RECORD), r#"{"product":"bogzxo.Hex","schema":1,"version":"2.5.0","files":["Hex.exe"]}"#).unwrap();
        assert_eq!(Earlier::read(&root).unwrap().unwrap().choices, Choices::default(), "2.5.0 had no choices");
        fs::write(root.join(RECORD), r#"{"product":"bogzxo.Hex","schema":1,"integration":{"desktop_hex":false,"windows_explorer_menu":true,"modules":{"photos":false}},"files":[]}"#).unwrap();
        assert_eq!(Earlier::read(&root).unwrap().unwrap().choices, Choices { desktop_hex: false, application_menu: true, windows_explorer_menu: true });
    }
}
