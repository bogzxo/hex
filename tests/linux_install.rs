//! `packaging/linux_install.sh`, which is `install.sh` in the archive for Linux. It never touches the folder with settings, keys and history,
//! and deletes only what it has put there itself.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const FILES: [(&str, &str); 7] = [
    ("hex-ide", "#!/bin/sh\necho hex\n"),
    ("hidl", "#!/bin/sh\necho hidl\n"),
    ("horizon-app", "app"),
    ("horizon-player", "player"),
    ("Assets/hex/extensions/one.json", "{}"),
    ("share/hex-ide.svg", "<svg xmlns='http://www.w3.org/2000/svg'/>"),
    ("licences/Crates.txt", "crates"),
];

/// An extracted archive and a home folder with a space in its name, in which somebody has used Hex.
struct Person {
    folder: tempfile::TempDir,
}

impl Person {
    fn new() -> Self {
        let person = Self { folder: tempfile::tempdir().unwrap() };
        for (name, text) in FILES {
            write(&person.archive().join(name), text);
        }
        for program in ["hex-ide", "hidl"] {
            fs::set_permissions(person.archive().join(program), fs::Permissions::from_mode(0o755)).unwrap();
        }
        write(&person.archive().join("install.sh"), include_str!("../packaging/linux_install.sh"));
        let names: Vec<_> = FILES.iter().map(|(name, _)| *name).chain(["install.sh"]).collect();
        write(&person.archive().join("installed_files.txt"), &(names.join("\n") + "\n"));
        for (name, text) in person.owned() {
            write(&name, text);
        }
        person
    }

    fn archive(&self) -> PathBuf {
        self.folder.path().join("HexRS-5.0.0-linux-x64")
    }

    fn home(&self) -> PathBuf {
        self.folder.path().join("home of a person")
    }

    fn program(&self) -> PathBuf {
        self.home().join(".local/opt/hexrs")
    }

    /// What Hex keeps for its user, in the folder that `profile::user_root` gives on Linux.
    fn owned(&self) -> [(PathBuf, &'static str); 3] {
        let data = self.home().join(".local/share/hexrs");
        [(data.join("settings.hor"), "settings"), (data.join("history/today"), "history"), (data.join("agents/key"), "key")]
    }

    fn runs(&self, script: &Path, arguments: &[&str]) -> (bool, String) {
        let mut command = Command::new("bash");
        command.arg(script).args(arguments).env_clear().env("HOME", self.home()).env("PATH", "/usr/bin:/bin");
        let output = command.output().unwrap();
        for (path, text) in self.owned() {
            assert_eq!(fs::read_to_string(&path).unwrap_or_default(), text, "{} was touched by {arguments:?}", path.display());
        }
        (output.status.success(), String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned())
    }

    #[track_caller]
    fn installs(&self) {
        let (well, said) = self.runs(&self.archive().join("install.sh"), &[]);
        assert!(well, "{said}");
        for (name, text) in FILES {
            assert_eq!(fs::read_to_string(self.program().join(name)).unwrap(), text, "{name}");
        }
    }

    #[track_caller]
    fn uninstalls(&self) {
        let (well, said) = self.runs(&self.archive().join("install.sh"), &["--uninstall"]);
        assert!(well, "{said}");
        assert!(!self.home().join(".local/share/applications/hex-ide.desktop").exists());
    }

    fn command(&self, name: &str) -> PathBuf {
        self.home().join(".local/bin").join(name)
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn settings_stay_when_hex_is_installed_updated_and_removed() {
    let person = Person::new();
    person.installs();
    let said = Command::new(person.command("hidl")).output().unwrap();
    assert_eq!(said.stdout, b"hidl\n");
    person.installs();
    let folders: Vec<_> = fs::read_dir(person.program().parent().unwrap()).unwrap().flatten().map(|entry| entry.file_name()).collect();
    assert_eq!(folders, ["hexrs"], "nothing is left of the version before");
    // Also from the copy that is installed, which is the only one that somebody still has later.
    let (well, said) = person.runs(&person.program().join("install.sh"), &["--uninstall"]);
    assert!(well, "{said}");
    assert!(!person.program().exists() && !person.command("hex").is_symlink() && !person.command("hidl").is_symlink());
}

#[test]
fn a_file_of_the_person_in_the_program_folder_stays() {
    let person = Person::new();
    person.installs();
    write(&person.program().join("notes.txt"), "mine");
    person.uninstalls();
    assert_eq!(fs::read_to_string(person.program().join("notes.txt")).unwrap(), "mine");
    assert!(!person.program().join("hex-ide").exists());
    // Without its list the folder could be anybody's.
    let (well, said) = person.runs(&person.archive().join("install.sh"), &[]);
    assert!(!well && said.contains("Move it somewhere else first"), "{said}");
    assert_eq!(fs::read_to_string(person.program().join("notes.txt")).unwrap(), "mine");
}

#[test]
fn a_command_of_somebody_else_stays() {
    let person = Person::new();
    write(&person.command("hex"), "another program");
    person.installs();
    person.uninstalls();
    assert_eq!(fs::read_to_string(person.command("hex")).unwrap(), "another program");
}

#[test]
fn an_installation_that_was_cut_off_comes_back() {
    let person = Person::new();
    person.installs();
    let left = person.program().with_file_name("hexrs.old-7");
    fs::rename(person.program(), &left).unwrap();
    // The first thing that install.sh does is to put it back, whatever comes then.
    fs::remove_file(person.archive().join("hidl")).unwrap();
    let (well, said) = person.runs(&person.archive().join("install.sh"), &[]);
    assert!(!well && said.contains("hidl is missing"), "{said}");
    assert!(person.program().join("hex-ide").is_file() && !left.exists());
}

#[test]
fn a_list_that_leads_out_of_the_folder_is_refused() {
    let person = Person::new();
    person.installs();
    let list = person.program().join("installed_files.txt");
    let outside = "../../share/hexrs/settings.hor\n";
    fs::write(&list, outside.to_owned() + &fs::read_to_string(&list).unwrap()).unwrap();
    let (well, said) = person.runs(&person.archive().join("install.sh"), &["--uninstall"]);
    assert!(!well && said.contains("outside of the folder"), "{said}");
}
