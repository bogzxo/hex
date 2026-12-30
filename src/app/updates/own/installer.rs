//! The installer of a newer version for a Hex that came without one. The signed file of a release names it. A release that names none is
//! downloaded by hand.

use std::path::{Path, PathBuf};
use std::process::Child;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::super::Programs;
use super::{Own, is_newer};

/// Where the downloads of a version are, below its tag.
const RELEASES: &str = "https://github.com/bogzxo/hex/releases/download";
/// Beside the settings. There is only ever one.
const FOLDER: &str = "installer";
const FILE: &str = "HexRS-Setup";
/// It has 25 MB. The signed file says the exact size.
const MOST: u64 = 200_000_000;
/// The installer's default destination, with the home folder expanded for the confirmation dialog.
pub(in super::super) fn destination() -> Option<PathBuf> {
    let home = horizon::desktop::PlatformPaths::home().ok().filter(|path| path.is_absolute())?;
    let relative = if cfg!(target_os = "macos") { "Library/Application Support/HexRS Versions" } else { ".local/opt/hexrs" };
    Some(home.join(relative))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in super::super) struct Installer {
    /// Its name among the downloads of the release.
    name: String,
    /// Its bytes.
    pub(in super::super) size: u64,
    sha256: String,
    /// The bytes that it loads for the new version.
    pub(in super::super) load: u64,
}

impl Installer {
    /// From the signed file. One that this version doesn't understand is none.
    pub(super) fn read(said: serde_json::Value) -> Option<Self> {
        serde_json::from_value(said).ok().filter(Self::is_valid)
    }

    fn is_valid(&self) -> bool {
        let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        let is_name = self.name.starts_with(|sign: char| sign.is_ascii_alphanumeric()) && self.name.bytes().all(is_plain);
        is_name && (1..=MOST).contains(&self.size) && self.sha256.len() == 64
    }

    /// Whether this file is the one that was signed.
    fn is(&self, file: &Path) -> bool {
        std::fs::metadata(file).is_ok_and(|about| about.len() == self.size)
            && std::fs::read(file).is_ok_and(|bytes| format!("{:x}", Sha256::digest(bytes)) == self.sha256)
    }
}

/// Loads an address into a file that has at most so many bytes.
pub(super) type Fetches = fn(&str, &Path, u64) -> Result<(), String>;

impl Own {
    /// Downloads the installer of the newest version, unless it is there already. The signed file is loaded once more, because what is kept
    /// beside the settings isn't signed.
    pub(in super::super) fn installer(&self) -> Result<PathBuf, String> {
        let found = self.newest()?.filter(|found| is_newer(&found.version, self.version)).ok_or("there is no newer version")?;
        let installer = found.installer.ok_or("this version has no installer")?;
        let folder = self.file.with_file_name(FOLDER);
        let (file, new) = (folder.join(FILE), folder.join(format!("{FILE}.new")));
        let at = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
        if !installer.is(&file) {
            std::fs::create_dir_all(&folder).map_err(|error| at(&folder, error))?;
            let done = (self.fetches)(&format!("{RELEASES}/v{}/{}", found.version, installer.name), &new, installer.size);
            if let Err(why) = done.and_then(|()| if installer.is(&new) { Ok(()) } else { Err("the download is damaged".to_owned()) }) {
                let _ = std::fs::remove_file(&new);
                return Err(why);
            }
            std::fs::rename(&new, &file).map_err(|error| at(&file, error))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).map_err(|error| at(&file, error))?;
        }
        Ok(file)
    }

    /// Opens the installer, which then puts this Hex under its care. It goes on when Hex ends.
    pub(in super::super) fn open_installer(&self) -> Result<Child, String> {
        let program = self.installer()?;
        let mut command = Programs::command(&program);
        command.arg("--take-over").arg(&self.copy);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command.spawn().map_err(|error| format!("{}: {error}", program.display()))
    }
}

/// What the installer takes the place of: the app on macOS, and otherwise the folder of the program.
pub(super) fn copy_of(program: &Path) -> Option<&Path> {
    program.ancestors().find(|folder| folder.extension().is_some_and(|ending| ending == "app")).or_else(|| program.parent())
}

/// With curl, like the version file. A connection that stands still for half a minute ends it.
pub(super) fn fetch(address: &str, to: &Path, size: u64) -> Result<(), String> {
    let mut command = horizon_tooling::process::hidden("curl");
    command.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "30"]);
    command.args(["--max-filesize", &size.to_string(), "-o"]).arg(to).arg(address);
    let said = command.output().map_err(|error| format!("can't start curl: {error}"))?;
    if said.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&said.stderr).trim().to_owned()) }
}
