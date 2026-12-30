//! Updates for macOS and Linux, which have no installer. A release has a small signed file for each of these systems that names its
//! version. Hex loads it with the rhythm that the installer has on Windows and says when there is a newer version. If the file names an installer
//! as well, Hex can download and open that, see [`installer`]. Hex itself installs nothing.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};

use super::{Look, Newer, Status};
use crate::editor::write_atomic;

pub(super) mod installer;

use installer::{Fetches, Installer};

/// The name of the system in the names of the downloads.
const PLATFORM: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("macos-arm64")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("linux-x64")
} else {
    None
};
const NEWEST: &str = "https://github.com/bogzxo/hex/releases/latest/download";
/// The same as in `setup/src/list.rs`, the usual one and the spare one.
const KEYS: [&str; 2] = ["RWToVy5lTKxW39KoDnUYi0fPvK2FNfZ+zUFCrgapYuMtD/JtlTX3CU24", "RWTo00VPSMm9SQlTFtnrEpjlxHP4BX9rXwqN8fsrT84WdUVSX8fW/9th"];
/// At which start since the last look Hex looks again, and after how many seconds if it stays open.
const THIRD: u32 = 3;
const DAILY: u64 = 20 * 3600;

/// Beside the settings.
const FILE: &str = "updates.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    look: bool,
    /// Starts since the last look.
    starts: u32,
    looked: Option<u64>,
    /// The version of the newest release at the last look.
    found: Option<String>,
    /// What that release said about its installer.
    installer: Option<Installer>,
}

impl Default for Kept {
    fn default() -> Self {
        Self { look: true, starts: 0, looked: None, found: None, installer: None }
    }
}

/// The signed file of a release.
#[derive(Deserialize)]
struct Released {
    program: String,
    platform: String,
    version: String,
    #[serde(default)]
    installer: serde_json::Value,
}

/// What a release has for this system.
struct Found {
    version: String,
    installer: Option<Installer>,
}

/// Loads an address. There may be nothing there.
type Loads = fn(&str) -> Result<Option<Vec<u8>>, String>;

#[derive(Clone)]
pub(super) struct Own {
    platform: &'static str,
    file: PathBuf,
    keys: [&'static str; 2],
    version: &'static str,
    loads: Loads,
    fetches: Fetches,
    /// The app or the folder that this Hex runs from.
    copy: PathBuf,
}

impl Own {
    /// For a Hex from a package, which has its notices beside it. One that somebody has built looks for nothing.
    pub(super) fn of(beside: &Path, settings: &Path) -> Option<Self> {
        let platform = PLATFORM.filter(|_| beside.join("THIRD_PARTY.md").is_file())?;
        let program = std::env::current_exe().ok()?;
        let copy = installer::copy_of(&program)?.to_path_buf();
        Some(Self { platform, file: settings.join(FILE), keys: KEYS, version: crate::VERSION, loads: load, fetches: installer::fetch, copy })
    }

    fn read(&self) -> Kept {
        std::fs::read(&self.file).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    /// If it can't be written, it counts for now.
    fn change(&self, act: impl FnOnce(&mut Kept)) -> Kept {
        let before = self.read();
        let mut kept = before.clone();
        act(&mut kept);
        if kept != before && let Ok(text) = serde_json::to_vec_pretty(&kept) {
            let _ = write_atomic(&self.file, &text);
        }
        kept
    }

    pub(super) fn counts_start(&self) -> bool {
        self.change(|kept| kept.starts = kept.starts.saturating_add(1)).starts >= THIRD
    }

    pub(super) fn set_look(&self, look: bool) {
        self.change(|kept| kept.look = look);
    }

    /// What the installer answers on Windows.
    pub(super) fn status(&self, look: Look, is_start: bool) -> Status {
        let is_third = if is_start { self.counts_start() } else { self.read().starts >= THIRD };
        let mut kept = self.read();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let is_due = match look {
            Look::Known => false,
            Look::Ran => kept.look && is_third,
            // A clock that was set back doesn't stop the search for good.
            Look::Again => kept.look && kept.looked.is_none_or(|looked| now < looked || now - looked > DAILY),
            Look::Now => true,
        };
        let mut error = None;
        if is_due {
            match self.newest() {
                Ok(found) => {
                    let (version, installer) = found.map(|found| (found.version, found.installer)).unzip();
                    kept = self.change(|kept| (kept.starts, kept.looked, kept.found, kept.installer) = (0, Some(now), version, installer.flatten()));
                }
                Err(why) => error = Some(why),
            }
        }
        let newer = kept.found.filter(|found| is_newer(found, self.version)).map(|version| Newer { version, load: 0, installer: kept.installer });
        Status { version: self.version.to_owned(), newer, error, look: Some(kept.look), ..Status::default() }
    }

    /// The newest release, if that has a package for this system.
    fn newest(&self) -> Result<Option<Found>, String> {
        let name = format!("hexrs-{}.json", self.platform);
        let address = format!("{NEWEST}/{name}");
        let Some(bytes) = (self.loads)(&address)? else { return Ok(None) };
        let signature = (self.loads)(&format!("{address}.minisig"))?.ok_or("the version file isn't signed")?;
        let is_signed = || {
            let signature = Signature::decode(std::str::from_utf8(&signature).ok()?).ok()?;
            // The name is signed as well, so the file of another system can't stand for this one.
            let is_ours = |key: &&str| PublicKey::from_base64(key).is_ok_and(|key| key.verify(&bytes, &signature, false).is_ok());
            (signature.trusted_comment() == format!("file:{name}") && self.keys.iter().any(is_ours)).then_some(())
        };
        is_signed().ok_or("the signature of the version file is invalid")?;
        let released: Released = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        if released.program != "hexrs" || released.platform != self.platform || numbers(&released.version).is_none() {
            return Err("the version file is for another program".to_owned());
        }
        Ok(Some(Found { version: released.version, installer: Installer::read(released.installer) }))
    }
}

/// `5.1.0` as numbers.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_newer(version: &str, own: &str) -> bool {
    numbers(version).zip(numbers(own)).is_some_and(|(version, own)| version > own)
}

/// With curl, which macOS has and most Linux systems too.
fn load(address: &str) -> Result<Option<Vec<u8>>, String> {
    let mut command = horizon_tooling::process::hidden("curl");
    command.args(["-sSL", "--proto", "=https", "--connect-timeout", "20", "--max-time", "60", "--max-filesize", "65536", "-w", "%{http_code}", address]);
    let said = command.output().map_err(|error| format!("can't start curl: {error}"))?;
    if !said.status.success() {
        return Err(String::from_utf8_lossy(&said.stderr).trim().to_owned());
    }
    // The code stands behind what was loaded.
    let mut bytes = said.stdout;
    let code = bytes.split_off(bytes.len().saturating_sub(3));
    match &code[..] {
        b"200" => Ok(Some(bytes)),
        b"404" => Ok(None),
        code => Err(format!("github.com answered with {}", String::from_utf8_lossy(code))),
    }
}

#[cfg(test)]
mod installer_tests;
#[cfg(test)]
mod tests;
