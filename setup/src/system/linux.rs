//! The menu entry, the file type `.hor`, the commands in `~/.local/bin` and the trash of the user who runs this. The names are those that
//! `install.sh` has used up to 5.1, so an entry of it is replaced and never there twice.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{Entries, System};
use crate::earlier;

const MARK: &str = include_str!("../../../assets/mark/mark.svg");
const TYPE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="text/x-hidl">
    <comment>HIDL file</comment>
    <sub-class-of type="text/plain"/>
    <glob pattern="*.hor"/>
  </mime-type>
</mime-info>
"#;
/// The line in the menu entry that says whose it is.
const FOLDER: &str = "X-HexRS-Folder=";
/// The commands, each with the program that `install.sh` has linked it to.
const COMMANDS: [(&str, &str); 2] = [("hex", earlier::ARCHIVE_PROGRAM), ("hidl", "hidl")];

/// The part of the system that belongs to one user. A test has a folder of its own for it.
pub struct Linux {
    home: PathBuf,
    /// `~/.local/share`, or what XDG_DATA_HOME says.
    data: PathBuf,
    /// The desktop hears of a change.
    tells: bool,
}

impl Linux {
    /// The user who runs this.
    pub fn new() -> io::Result<Self> {
        let home = std::env::home_dir().filter(|home| home.is_absolute()).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME isn't set"))?;
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|data| data.is_absolute()).unwrap_or_else(|| home.join(".local/share"));
        Ok(Self { home, data, tells: true })
    }

    fn entry(&self) -> PathBuf {
        self.data.join("applications/hex-ide.desktop")
    }

    fn icon(&self) -> PathBuf {
        self.data.join("icons/hicolor/scalable/apps/hex-ide.svg")
    }

    fn kind(&self) -> PathBuf {
        self.data.join("mime/packages/hex-ide.xml")
    }

    /// The folder in the menu entry, if this installer has written it.
    fn folder(&self) -> Option<PathBuf> {
        let text = fs::read_to_string(self.entry()).ok()?;
        text.lines().find_map(|line| line.strip_prefix(FOLDER)).map(|folder| PathBuf::from(folder.replace("\\n", "\n").replace("\\\\", "\\")))
    }

    /// Whether the menu entry starts the program that `install.sh` has put into this folder.
    fn is_of_archive(&self, root: &Path) -> bool {
        let line = format!("Exec=\"{}\" %F", root.join(earlier::ARCHIVE_PROGRAM).display());
        fs::read_to_string(self.entry()).is_ok_and(|text| text.lines().any(|other| other == line))
    }

    fn remove_entry(&self) -> io::Result<()> {
        [self.entry(), self.icon(), self.kind()].iter().map(|path| gone(fs::remove_file(path))).collect()
    }

    /// Links the commands that this folder has. One of the same name that leads somewhere else isn't touched.
    fn commands(&self, root: &Path, on: bool) -> Result<(), String> {
        let folder = self.home.join(".local/bin");
        let mut foreign = Vec::new();
        for (name, _) in COMMANDS {
            let (link, program) = (folder.join(name), root.join("bin").join(name));
            let leads_to = fs::read_link(&link).ok();
            let is_ours = leads_to.as_ref().is_some_and(|to| to.starts_with(root));
            let failed = |error: io::Error| format!("{}: {error}", link.display());
            if on && program.is_file() {
                if leads_to.as_ref() == Some(&program) {
                    continue;
                }
                if !is_ours && fs::symlink_metadata(&link).is_ok() {
                    foreign.push(link.display().to_string());
                    continue;
                }
                fs::create_dir_all(&folder).map_err(failed)?;
                // There is one of the two at every moment.
                let new = folder.join(format!(".{name}.new"));
                gone(fs::remove_file(&new)).and_then(|()| std::os::unix::fs::symlink(&program, &new)).and_then(|()| fs::rename(&new, &link)).map_err(failed)?;
            } else if is_ours && !leads_to.is_some_and(|to| is_archive(root, &to)) {
                fs::remove_file(&link).map_err(failed)?;
            }
        }
        if foreign.is_empty() { Ok(()) } else { Err(format!("{} belongs to another program and was kept", foreign.join(" and "))) }
    }

    fn write_entry(&self, entries: &Entries) -> io::Result<()> {
        let program = |name: &str| quoted(&entries.root.join(name));
        let types = if entries.files { "text/x-hidl;text/plain;" } else { "text/plain;" };
        let folder = entries.root.to_string_lossy().replace('\\', "\\\\").replace('\n', "\\n");
        let text = format!(
            "[Desktop Entry]\nVersion=1.0\nType=Application\nName=HexRS\nGenericName=Code Editor\nComment=Editor, terminal, debugger and the Horizon engine\n\
             Exec={} %F\nIcon=hex-ide\nTerminal=false\nCategories=Development;IDE;\nMimeType={types}\nStartupNotify=true\nStartupWMClass=hex-ide\nNoDisplay={}\n\
             Actions=setup;\n{FOLDER}{folder}\n\n[Desktop Action setup]\nName=Modules and Updates\nExec={}\n",
            program("HexRS"),
            !entries.start_menu,
            program("HexRS-Setup")
        );
        write(&self.entry(), &text)?;
        write(&self.icon(), MARK)?;
        if entries.files { write(&self.kind(), TYPE) } else { gone(fs::remove_file(self.kind())) }
    }

    /// The desktop reads its lists again. A system without these programs has none to refresh.
    fn refresh(&self) {
        if !self.tells {
            return;
        }
        for (program, options, folder) in [("update-desktop-database", &[][..], "applications"), ("update-mime-database", &[], "mime"), ("gtk-update-icon-cache", &["-q", "-f", "-t"], "icons/hicolor")] {
            let _ = Command::new(program).args(options).arg(self.data.join(folder)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

impl System for Linux {
    fn free(&self, folder: &Path) -> io::Result<u64> {
        fs4::available_space(folder)
    }

    fn recycle(&self, path: &Path) -> Result<(), String> {
        #[cfg(not(feature = "testing"))]
        return trash::delete(path).map_err(|error| error.to_string());
        #[cfg(feature = "testing")]
        Err(format!("{} stays, a test has no trash", path.display()))
    }

    fn enter(&self, entries: &Entries) -> Result<(), String> {
        let entry = self.write_entry(entries).map_err(|error| error.to_string());
        let commands = self.commands(&entries.root, entries.search_path);
        self.refresh();
        entry.and(commands)
    }

    fn withdraw(&self, root: &Path) -> Result<(), String> {
        let entry = if self.folder().is_some_and(|folder| folder == root) { self.remove_entry().map_err(|error| error.to_string()) } else { Ok(()) };
        let commands = self.commands(root, false);
        self.refresh();
        entry.and(commands)
    }

    fn installed(&self) -> Option<PathBuf> {
        self.folder()
    }

    fn earlier(&self) -> Vec<PathBuf> {
        vec![self.home.join(".local/opt/hexrs")]
    }

    fn earlier_endings(&self, _: &Path) -> Vec<String> {
        Vec::new()
    }

    fn withdraw_earlier(&self, root: &Path) -> Result<(), String> {
        for (name, _) in COMMANDS {
            let link = self.home.join(".local/bin").join(name);
            if fs::read_link(&link).is_ok_and(|to| is_archive(root, &to)) {
                fs::remove_file(&link).map_err(|error| format!("{}: {error}", link.display()))?;
            }
        }
        if self.is_of_archive(root) {
            self.remove_entry().map_err(|error| error.to_string())?;
        }
        self.refresh();
        Ok(())
    }
}

/// Whether a command leads to a program that `install.sh` has put into this folder.
fn is_archive(root: &Path, to: &Path) -> bool {
    COMMANDS.iter().any(|(_, program)| to == root.join(program))
}

/// That something isn't there is fine too.
fn gone(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Writes a file so that there is either the old one or the new one, and only if they differ.
fn write(path: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|there| there == text) {
        return Ok(());
    }
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    let new = path.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(&new, path)
}

/// A path as a word of `Exec`. The signs that a shell knows get a backslash, and each backslash is doubled, as the value is a text by itself.
fn quoted(path: &Path) -> String {
    let mut word = String::from("\"");
    for sign in path.to_string_lossy().chars() {
        match sign {
            '"' | '`' | '$' => word.extend(["\\\\", &sign.to_string()]),
            '\\' => word.push_str("\\\\\\\\"),
            '%' => word.push_str("%%"),
            _ => word.push(sign),
        }
    }
    word + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> (tempfile::TempDir, Linux) {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("kim");
        let linux = Linux { data: home.join(".local/share"), home, tells: false };
        (folder, linux)
    }

    /// A folder with the commands of these modules.
    fn hex(linux: &Linux, name: &str, commands: &[&str]) -> Entries {
        let root = linux.home.join(name);
        fs::create_dir_all(root.join("bin")).unwrap();
        commands.iter().for_each(|command| fs::write(root.join("bin").join(command), "").unwrap());
        Entries { root, version: "5.2.0".into(), kilobytes: 1, start_menu: true, desktop: false, search_path: true, files: true, images: false, explorer: false, endings: vec![] }
    }

    fn all(folder: &Path) -> Vec<PathBuf> {
        let inside: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        inside.into_iter().flat_map(|path| if path.is_dir() && !path.is_symlink() { all(&path) } else { vec![path] }).collect()
    }

    #[test]
    fn what_was_entered_goes_again_and_nothing_else() {
        let (_folder, linux) = world();
        let settings = linux.data.join("hexrs/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, "{}").unwrap();
        let entries = hex(&linux, ".local/opt/hexrs", &["hex", "hidl"]);
        linux.enter(&entries).unwrap();
        assert_eq!(linux.installed(), Some(entries.root.clone()));
        for name in ["hex", "hidl"] {
            assert_eq!(fs::read_link(linux.home.join(".local/bin").join(name)).unwrap(), entries.root.join("bin").join(name));
        }
        let text = fs::read_to_string(linux.entry()).unwrap();
        assert!(text.contains(&format!("Exec=\"{}\" %F\n", entries.root.join("HexRS").display())) && text.contains("NoDisplay=false") && text.contains("text/x-hidl"));
        assert!(linux.icon().is_file() && linux.kind().is_file());
        // The switches, one after the other.
        linux.enter(&Entries { files: false, start_menu: false, ..entries.clone() }).unwrap();
        assert!(!linux.kind().exists() && fs::read_to_string(linux.entry()).unwrap().contains("NoDisplay=true"));
        fs::remove_file(entries.root.join("bin/hidl")).unwrap();
        linux.enter(&entries).unwrap();
        assert!(!linux.home.join(".local/bin/hidl").is_symlink(), "the command of a module that is gone");
        // Another folder has nothing to say here.
        linux.withdraw(&linux.home.join("other")).unwrap();
        assert!(linux.entry().is_file() && linux.home.join(".local/bin/hex").is_symlink());
        linux.withdraw(&entries.root).unwrap();
        assert_eq!(all(&linux.home.join(".local/bin")), Vec::<PathBuf>::new());
        assert_eq!(all(&linux.data), [settings]);
        assert_eq!(linux.installed(), None);
    }

    #[test]
    fn a_command_of_somebody_else_stays() {
        let (_folder, linux) = world();
        let entries = hex(&linux, "HexRS", &["hex", "hidl"]);
        let bin = linux.home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("hex"), "a hex viewer").unwrap();
        let said = linux.enter(&entries).unwrap_err();
        assert!(said.contains("belongs to another program") && !said.contains("hidl"), "{said}");
        assert_eq!(fs::read_to_string(bin.join("hex")).unwrap(), "a hex viewer");
        assert!(bin.join("hidl").is_symlink() && linux.entry().is_file(), "the rest is there all the same");
        linux.withdraw(&entries.root).unwrap();
        assert_eq!(all(&bin), [bin.join("hex")]);
    }

    /// What `install.sh` has entered leads to the new program at once, or goes with the old one.
    #[test]
    fn the_entries_of_the_archive_are_taken_over() {
        for takes_over in [true, false] {
            let (_folder, linux) = world();
            let entries = hex(&linux, ".local/opt/hexrs", &["hex", "hidl"]);
            let bin = linux.home.join(".local/bin");
            fs::create_dir_all(&bin).unwrap();
            for (name, program) in COMMANDS {
                std::os::unix::fs::symlink(entries.root.join(program), bin.join(name)).unwrap();
            }
            write(&linux.entry(), &format!("[Desktop Entry]\nExec=\"{}\" %F\n", entries.root.join("hex-ide").display())).unwrap();
            assert_eq!(linux.installed(), None);
            if takes_over {
                linux.enter(&entries).unwrap();
                linux.withdraw_earlier(&entries.root).unwrap();
                assert_eq!(linux.installed(), Some(entries.root.clone()));
                assert_eq!(fs::read_link(bin.join("hex")).unwrap(), entries.root.join("bin/hex"));
            } else {
                // Without the command the old one works until the old Hex goes.
                linux.commands(&entries.root, false).unwrap();
                assert!(bin.join("hex").is_symlink());
                linux.withdraw_earlier(&entries.root).unwrap();
                assert!(all(&bin).is_empty() && !linux.entry().exists());
            }
        }
    }

    #[test]
    fn a_path_with_special_signs_is_read_as_it_was_written() {
        let (_folder, linux) = world();
        let entries = hex(&linux, "a $b \"c\" 100% \\d", &["hex"]);
        linux.enter(&entries).unwrap();
        assert_eq!(linux.installed(), Some(entries.root));
        assert_eq!(quoted(Path::new("/a $b/100%\\")), r#""/a \\$b/100%%\\\\""#);
    }
}
