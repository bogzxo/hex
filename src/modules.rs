//! On-demand optional module manager matching C# `HexModuleCatalog` (`hex-module-v1`).
//!
//! Modules live separately from `hex-ide.exe` under `%LOCALAPPDATA%\HexRS\modules\<id>\<version>\`
//! (else in `<exe_dir>\modules\<id>\` or `<exe_dir>\`, where a published Hex has the programs that come with it),
//! keeping `hex-ide.exe` small, memory usage low, and `--no-module` / `--face=terminal` startup fast.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::args::ModuleOverride;
use crate::tools::is_newer_version;

/// Host ABI identifier matching C# `HexModuleManifest.CURRENT_HOST_ABI`.
pub const HOST_ABI: &str = "hex-module-v1";

/// Optional modules shipped separately from core `Dawn` (matches C# `HexModuleCatalog`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModuleId {
    Hidl,
    Engine,
    Agentic,
    LocalAi,
    Dusk,
    Designer,
    Notebooks,
    Link,
    Photos,
}

impl ModuleId {
    /// All optional modules in display order.
    pub const ALL: [Self; 9] = [
        Self::Hidl,
        Self::Engine,
        Self::Agentic,
        Self::LocalAi,
        Self::Dusk,
        Self::Designer,
        Self::Notebooks,
        Self::Link,
        Self::Photos,
    ];

    /// Dense array index (`0..Self::ALL.len()`).
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Stable module identifier (`module.json` `id`).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Hidl => "hidl",
            Self::Engine => "horizon",
            Self::Agentic => "agentic",
            Self::LocalAi => "local_ai",
            Self::Dusk => "dusk",
            Self::Designer => "designer",
            Self::Notebooks => "notebooks",
            Self::Link => "link",
            Self::Photos => "photos",
        }
    }

    /// Persisted `settings.hor` toggle key (keeps C# `module_horizon` compatibility).
    #[must_use]
    pub const fn setting_key(self) -> &'static str {
        match self {
            Self::Hidl => "module_hidl",
            Self::Engine => "module_horizon",
            Self::Agentic => "module_agentic",
            Self::LocalAi => "module_local_ai",
            Self::Dusk => "module_dusk",
            Self::Designer => "module_designer",
            Self::Notebooks => "module_notebooks",
            Self::Link => "module_link",
            Self::Photos => "module_photos",
        }
    }

    /// Human-readable title shown in `Settings -> Hex -> Modules`.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Hidl => "HIDL Toolchain",
            Self::Engine => "Horizon Engine",
            Self::Agentic => "Agentic Workspace",
            Self::LocalAi => "Local AI",
            Self::Dusk => "Terminal Workspace",
            Self::Designer => "Layout Designer",
            Self::Notebooks => "Notebooks",
            Self::Link => "Hex Link",
            Self::Photos => "Image Viewer",
        }
    }

    /// Short description shown in `Settings -> Hex -> Modules`.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Hidl => "The language of Horizon. Its server, its debugger, and comparisons of its files by what is in them.",
            Self::Engine => "Scenes and games of Horizon. Playing and publishing them.",
            Self::Agentic => "Agents that work in the project, and the tools of Hex for them.",
            Self::LocalAi => "Models on this computer, for suggestions and edits.",
            Self::Dusk => "Terminals over the whole window, and one that comes down from the top.",
            Self::Designer => "Layouts in HIDL drawn as they look, with the properties of every part.",
            Self::Notebooks => "Notebooks with cells to run, and tables.",
            Self::Link => "Work on a project together, and answer agents from another device.",
            Self::Photos => "Images in tabs of their own, and comparisons of two.",
        }
    }

    /// GitHub repository hosting latest release assets for on-demand download.
    #[must_use]
    pub const fn github_repo(self) -> &'static str {
        match self {
            Self::Hidl => "bogzxo/hidl",
            Self::Engine => "bogzxo/horizon",
            _ => "bogzxo/hex",
        }
    }

    /// Optional external executable stem belonging to this module.
    #[must_use]
    pub const fn binary_name(self) -> Option<&'static str> {
        match self {
            Self::Hidl => Some("hidl"),
            Self::Engine => Some("horizon-player"),
            _ => None,
        }
    }

    /// Default enabled state matching C# `HexModule` (`true`).
    #[must_use]
    pub const fn default_enabled(self) -> bool {
        true
    }

    /// Parse a module id or alias (`engine`/`horizon`, `terminal`/`dusk`, `local-ai`/`local_ai`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hidl" => Some(Self::Hidl),
            "engine" | "horizon" => Some(Self::Engine),
            "agentic" | "agents" | "noon" => Some(Self::Agentic),
            "local_ai" | "local-ai" | "localai" => Some(Self::LocalAi),
            "dusk" | "terminal" => Some(Self::Dusk),
            "designer" => Some(Self::Designer),
            "notebooks" | "notebook" => Some(Self::Notebooks),
            "link" | "hex_link" | "hex-link" => Some(Self::Link),
            "photos" | "photo" => Some(Self::Photos),
            _ => None,
        }
    }
}

/// On-disk `module.json` descriptor matching C# `HexModuleManifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleManifest {
    pub id: String,
    pub version: String,
    #[serde(rename = "hostAbi", default = "default_host_abi")]
    pub host_abi: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub requires: Vec<String>,
}

fn default_host_abi() -> String {
    HOST_ABI.to_owned()
}

fn default_kind() -> String {
    "native".to_owned()
}

impl ModuleManifest {
    /// Whether this manifest targets the current host ABI (`hex-module-v1`).
    #[must_use]
    pub fn is_compatible(&self) -> bool {
        self.host_abi == HOST_ABI
    }

    /// Reads and validates `module.json` inside `dir`.
    #[must_use]
    pub fn read_from_dir(dir: &Path) -> Option<Self> {
        let raw = fs::read_to_string(dir.join("module.json")).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Writes `module.json` into `dir`, creating parent directories as needed.
    pub fn write_to_dir(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(dir.join("module.json"), json)
    }
}

/// Local installation state of an optional module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleInstallState {
    NotInstalled,
    BuiltIn,
    Installed {
        version: String,
        path: PathBuf,
        dev_fallback: bool,
    },
    Downloading,
    Error(String),
}

impl ModuleInstallState {
    #[must_use]
    pub fn is_installed(&self) -> bool {
        matches!(self, Self::Installed { .. } | Self::BuiltIn)
    }

    #[must_use]
    pub fn badge(&self) -> &'static str {
        match self {
            Self::NotInstalled => "not installed",
            Self::BuiltIn => "built-in",
            Self::Installed {
                dev_fallback: true, ..
            } => "comes with Hex",
            Self::Installed { .. } => "installed",
            Self::Downloading => "downloading",
            Self::Error(_) => "error",
        }
    }
}

/// Background GitHub release install completion event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallEvent {
    Completed {
        id: ModuleId,
        version: String,
        path: PathBuf,
    },
    Failed {
        id: ModuleId,
        message: String,
    },
}

/// Per-instance module enablement, CLI override, and installation registry.
#[derive(Debug, Clone)]
pub struct ModuleRegistry {
    enabled: [bool; ModuleId::ALL.len()],
    forced: [Option<bool>; ModuleId::ALL.len()],
    installed: [ModuleInstallState; ModuleId::ALL.len()],
    discovered: bool,
}

impl Default for ModuleRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ModuleRegistry {
    /// Inert default: every optional module follows its default enabled flag with zero disk I/O.
    #[must_use]
    pub fn new() -> Self {
        Self {
            enabled: [true; ModuleId::ALL.len()],
            forced: [None; ModuleId::ALL.len()],
            installed: std::array::from_fn(|_| ModuleInstallState::NotInstalled),
            discovered: false,
        }
    }

    /// Applies parsed `--enable-module` / `--no-module` / `--disable-module` overrides.
    pub fn apply_cli_overrides(&mut self, overrides: &[ModuleOverride]) {
        for entry in overrides {
            if let Some(id) = ModuleId::parse(&entry.id) {
                self.forced[id.index()] = Some(entry.enable);
            }
        }
    }

    /// Parses raw CLI flags including bare `--no-module` (pure core `Dawn` with zero optional
    /// modules), `--no-module=<csv>`, `--disable-module <csv>`, and `--enable-module <csv>`.
    pub fn apply_raw_args(&mut self, args: &[String]) {
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_str();
            if arg == "--no-module" {
                let next_is_value = args.get(i + 1).is_some_and(|next| {
                    !next.starts_with('-')
                        && ModuleId::parse(next.split(',').next().unwrap_or("")).is_some()
                });
                if next_is_value {
                    self.apply_csv(&args[i + 1], false);
                    i += 2;
                    continue;
                }
                // Bare `--no-module`: pure core Dawn editor with all optional modules off.
                for id in ModuleId::ALL {
                    self.forced[id.index()] = Some(false);
                }
            } else if let Some(csv) = arg.strip_prefix("--no-module=") {
                self.apply_csv(csv, false);
            } else if arg == "--disable-module" {
                if let Some(csv) = args.get(i + 1) {
                    self.apply_csv(csv, false);
                    i += 2;
                    continue;
                }
            } else if let Some(csv) = arg.strip_prefix("--disable-module=") {
                self.apply_csv(csv, false);
            } else if arg == "--enable-module" {
                if let Some(csv) = args.get(i + 1) {
                    self.apply_csv(csv, true);
                    i += 2;
                    continue;
                }
            } else if let Some(csv) = arg.strip_prefix("--enable-module=") {
                self.apply_csv(csv, true);
            }
            i += 1;
        }
    }

    fn apply_csv(&mut self, csv: &str, enable: bool) {
        for raw in csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(id) = ModuleId::parse(raw) {
                self.forced[id.index()] = Some(enable);
            }
        }
    }

    /// Refreshes persisted preferences from `settings.hor` without overriding CLI flags.
    pub fn sync_from_settings(&mut self, is_enabled: impl Fn(&str) -> bool) {
        for id in ModuleId::ALL {
            self.enabled[id.index()] = is_enabled(id.id());
        }
    }

    /// Effective runtime enablement (`forced` CLI override wins over `settings.hor`).
    #[must_use]
    pub fn is_enabled(&self, id: ModuleId) -> bool {
        self.forced[id.index()].unwrap_or(self.enabled[id.index()])
    }

    /// Whether a CLI flag pinned `id` for this process.
    #[must_use]
    pub fn is_forced(&self, id: ModuleId) -> bool {
        self.forced[id.index()].is_some()
    }

    /// Live-updates the persisted state for `id` (CLI override still takes precedence).
    pub fn set_enabled(&mut self, id: ModuleId, enabled: bool) {
        self.enabled[id.index()] = enabled;
    }

    /// Installation state discovered for `id`.
    #[must_use]
    pub fn install_state(&self, id: ModuleId) -> &ModuleInstallState {
        &self.installed[id.index()]
    }

    /// Updates installation state for `id`.
    pub fn set_install_state(&mut self, id: ModuleId, state: ModuleInstallState) {
        self.installed[id.index()] = state;
    }

    /// Whether disk discovery has run at least once (deferred until after Frame 1).
    #[must_use]
    pub fn is_discovered(&self) -> bool {
        self.discovered
    }

    /// Scans `%LOCALAPPDATA%\HexRS\modules\`, `<exe_dir>\modules\`, and dev fallback folders.
    pub fn discover(&mut self) {
        self.discovered = true;
        let root = modules_root_dir();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        for id in ModuleId::ALL {
            self.installed[id.index()] = discover_one(id, root.as_deref(), exe_dir.as_deref());
        }
    }
}

/// Computes lowercase hex SHA-256 of `bytes` using the cached `sha2` crate.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256_bytes(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Computes raw 32-byte SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

/// Platform-appropriate user-writable module installation root:
/// `%LOCALAPPDATA%\HexRS\modules` on Windows.
#[must_use]
pub fn modules_root_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("HEX_RUST_MODULES_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(crate::profile::guard(PathBuf::from(trimmed)));
        }
    }
    Some(crate::profile::user_root()?.join("modules"))
}

fn exe_filename(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_owned()
    }
}

fn latest_compatible_version_dir(base: &Path) -> Option<(ModuleManifest, PathBuf)> {
    let entries = fs::read_dir(base).ok()?;
    let mut best: Option<(ModuleManifest, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Some(manifest) = ModuleManifest::read_from_dir(&path)
            && manifest.is_compatible()
        {
            if best.as_ref().is_none_or(|(found, _)| is_newer_version(&manifest.version, &found.version)) {
                best = Some((manifest, path));
            }
        }
    }
    best
}

fn discover_one(
    id: ModuleId,
    modules_root: Option<&Path>,
    exe_dir: Option<&Path>,
) -> ModuleInstallState {
    if id.binary_name().is_none() {
        return ModuleInstallState::BuiltIn;
    }
    if let Some(root) = modules_root {
        let mod_dir = root.join(id.id());
        if let Some((manifest, path)) = latest_compatible_version_dir(&mod_dir) {
            return ModuleInstallState::Installed {
                version: manifest.version,
                path,
                dev_fallback: false,
            };
        }
    }
    if let Some(dir) = exe_dir {
        let bundled = dir.join("modules").join(id.id());
        if let Some(manifest) = ModuleManifest::read_from_dir(&bundled)
            && manifest.is_compatible()
        {
            return ModuleInstallState::Installed {
                version: manifest.version,
                path: bundled,
                dev_fallback: false,
            };
        }
    }
    if let Some(stem) = id.binary_name()
        && let Some(bin) = resolve_module_binary_with(id, stem, modules_root, exe_dir)
    {
        return ModuleInstallState::Installed {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            path: bin,
            dev_fallback: true,
        };
    }
    ModuleInstallState::NotInstalled
}

/// Resolves an external module executable (such as `hidl` or `horizon-player`) by checking:
/// 1. `%LOCALAPPDATA%\HexRS\modules\<id>\<version>\<bin>`
/// 2. `<exe_dir>\modules\<id>\<bin>`
/// 3. `<exe_dir>\<bin>`
/// 4. [`own_builds`], in a Hex that is being worked on
#[must_use]
pub fn resolve_module_binary(id: ModuleId, stem: &str) -> Option<PathBuf> {
    let root = modules_root_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_module_binary_with(id, stem, root.as_deref(), exe_dir.as_deref())
}

/// Testable variant of [`resolve_module_binary`] with explicit search roots.
#[must_use]
pub fn resolve_module_binary_with(
    id: ModuleId,
    stem: &str,
    modules_root: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    let file = exe_filename(stem);
    if let Some(root) = modules_root {
        let mod_dir = root.join(id.id());
        if let Some((_, ver_dir)) = latest_compatible_version_dir(&mod_dir) {
            let candidate = ver_dir.join(&file);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(dir) = exe_dir {
        for candidate in [
            dir.join("modules").join(id.id()).join(&file),
            dir.join(&file),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    own_builds().map(|folder| folder.join(&file)).filter(|program| program.is_file())
}

/// The folder where the computer that Hex is written on has its newest programs, for tests and trials, which run far
/// from any `hidl`. A published Hex has its programs beside it and knows nothing of this folder.
pub(crate) fn own_builds() -> Option<&'static Path> {
    (cfg!(windows) && cfg!(debug_assertions)).then(|| Path::new(r"D:\Dev\rust\bin"))
}

/// Removes downloaded files for `id` under `%LOCALAPPDATA%\HexRS\modules\<id>`.
pub fn uninstall_module(id: ModuleId) -> io::Result<bool> {
    let Some(root) = modules_root_dir() else {
        return Ok(false);
    };
    let target = root.join(id.id());
    if !target.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(target)?;
    Ok(true)
}

/// Downloads the latest compatible release asset for `id` from GitHub Releases on a
/// background thread using `curl.exe` / `curl` (no extra HTTP crate required).
pub fn spawn_github_install(id: ModuleId) -> Receiver<InstallEvent> {
    let (tx, rx) = channel();
    thread::Builder::new()
        .name(format!("hex-module-install-{}", id.id()))
        .spawn(move || {
            let outcome = match install_from_github(id) {
                Ok((version, path)) => InstallEvent::Completed { id, version, path },
                Err(message) => InstallEvent::Failed { id, message },
            };
            let _ = tx.send(outcome);
        })
        .expect("spawn module install thread");
    rx
}

fn install_from_github(id: ModuleId) -> Result<(String, PathBuf), String> {
    let root = modules_root_dir().ok_or("No writable module directory configured")?;
    let api_url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        id.github_repo()
    );
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = horizon_tooling::process::hidden(curl)
        .args([
            "-sSL",
            "--fail",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: Hex",
            &api_url,
        ])
        .output()
        .map_err(|e| format!("failed to run {curl}: {e}"))?;
    if !output.status.success() {
        return Err(format!("GitHub API request failed ({})", output.status));
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("invalid release JSON: {e}"))?;
    let tag = meta["tag_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("release missing tag_name")?;
    let version = tag.trim_start_matches('v').to_owned();
    let needle = id.binary_name().unwrap_or(id.id());
    let platform = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let assets = meta["assets"].as_array().ok_or("release has no assets")?;
    let asset = assets
        .iter()
        .find(|a| {
            let name = a["name"].as_str().unwrap_or("").to_ascii_lowercase();
            name.contains(needle) && name.contains(platform) && !name.ends_with(".sha256")
        })
        .or_else(|| {
            assets.iter().find(|a| {
                let name = a["name"].as_str().unwrap_or("").to_ascii_lowercase();
                name.contains(needle) && !name.ends_with(".sha256")
            })
        })
        .ok_or_else(|| format!("no matching release asset found for '{}'", id.id()))?;
    let asset_name = asset["name"].as_str().ok_or("asset missing name")?;
    let download_url = asset["browser_download_url"]
        .as_str()
        .ok_or("asset missing browser_download_url")?;
    let dest_dir = root.join(id.id()).join(&version);
    fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    let file_name = id
        .binary_name()
        .map(exe_filename)
        .unwrap_or_else(|| asset_name.to_owned());
    let dest_path = dest_dir.join(&file_name);
    let tmp_path = dest_dir.join(format!("{file_name}.part"));
    let dl = horizon_tooling::process::hidden(curl)
        .args(["-sSL", "--fail", "-o"])
        .arg(&tmp_path)
        .arg(download_url)
        .status()
        .map_err(|e| format!("failed to download asset: {e}"))?;
    if !dl.success() {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("asset download failed ({dl})"));
    }
    let bytes = fs::read(&tmp_path).map_err(|e| e.to_string())?;
    let actual_sha = sha256_hex(&bytes);
    if let Some(expected_asset) = assets.iter().find(|a| {
        a["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(&format!("{asset_name}.sha256")))
    }) && let Some(sha_url) = expected_asset["browser_download_url"].as_str()
        && let Ok(sha_out) = horizon_tooling::process::hidden(curl)
            .args(["-sSL", "--fail", sha_url])
            .output()
        && sha_out.status.success()
    {
        let text = String::from_utf8_lossy(&sha_out.stdout);
        if let Some(expected) = text.split_whitespace().next()
            && !expected.eq_ignore_ascii_case(&actual_sha)
        {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "SHA-256 mismatch for {asset_name}: expected {expected}, got {actual_sha}"
            ));
        }
    }
    fs::rename(&tmp_path, &dest_path).map_err(|e| e.to_string())?;
    let manifest = ModuleManifest {
        id: id.id().to_owned(),
        version: version.clone(),
        host_abi: HOST_ABI.to_owned(),
        kind: "native".to_owned(),
        binary: id.binary_name().map(exe_filename),
        sha256: Some(actual_sha),
        files: vec![file_name],
        requires: Vec::new(),
    };
    manifest
        .write_to_dir(&dest_dir)
        .map_err(|e| e.to_string())?;
    Ok((version, dest_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_module_disables_all_optional_modules() {
        let mut reg = ModuleRegistry::new();
        reg.apply_raw_args(&["--no-module".to_owned()]);
        for id in ModuleId::ALL {
            assert!(
                !reg.is_enabled(id),
                "{id:?} should be disabled by bare --no-module"
            );
            assert!(reg.is_forced(id));
        }
    }

    #[test]
    fn disable_and_enable_csv_override_settings() {
        let mut reg = ModuleRegistry::new();
        reg.sync_from_settings(|_| true);
        reg.apply_raw_args(&[
            "--disable-module".to_owned(),
            "engine,agentic,dusk".to_owned(),
            "--enable-module=dusk".to_owned(),
        ]);
        assert!(!reg.is_enabled(ModuleId::Engine));
        assert!(!reg.is_enabled(ModuleId::Agentic));
        assert!(reg.is_enabled(ModuleId::Dusk));
        assert!(reg.is_enabled(ModuleId::Hidl));
    }

    #[test]
    fn manifest_round_trip_and_abi_check() {
        let tmp = std::env::temp_dir().join(format!("hex_mod_test_{}", std::process::id()));
        let mod_dir = tmp.join("hidl").join("0.2.0");
        let manifest = ModuleManifest {
            id: "hidl".to_owned(),
            version: "0.2.0".to_owned(),
            host_abi: HOST_ABI.to_owned(),
            kind: "native".to_owned(),
            binary: Some(exe_filename("hidl")),
            sha256: Some(sha256_hex(b"hello")),
            files: vec![exe_filename("hidl")],
            requires: Vec::new(),
        };
        manifest.write_to_dir(&mod_dir).expect("write manifest");
        let read_back = ModuleManifest::read_from_dir(&mod_dir).expect("read manifest");
        assert_eq!(read_back, manifest);
        assert!(read_back.is_compatible());

        let mut incompatible = manifest.clone();
        incompatible.host_abi = "hex-module-v999".to_owned();
        assert!(!incompatible.is_compatible());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_binary_prefers_versioned_modules_dir_then_exe_dir() {
        let tmp = std::env::temp_dir().join(format!("hex_bin_res_{}", std::process::id()));
        let modules_root = tmp.join("modules");
        let exe_dir = tmp.join("bin");
        let ver_dir = modules_root.join("hidl").join("1.0.0");
        fs::create_dir_all(&ver_dir).unwrap();
        fs::create_dir_all(&exe_dir).unwrap();
        let file = exe_filename("hidl");
        let ver_bin = ver_dir.join(&file);
        let exe_bin = exe_dir.join(&file);
        fs::write(&exe_bin, b"exe").unwrap();
        assert_eq!(
            resolve_module_binary_with(ModuleId::Hidl, "hidl", Some(&modules_root), Some(&exe_dir)),
            Some(exe_bin.clone())
        );

        let manifest = ModuleManifest {
            id: "hidl".to_owned(),
            version: "1.0.0".to_owned(),
            host_abi: HOST_ABI.to_owned(),
            kind: "native".to_owned(),
            binary: Some(file.clone()),
            sha256: None,
            files: vec![file],
            requires: Vec::new(),
        };
        manifest.write_to_dir(&ver_dir).unwrap();
        fs::write(&ver_bin, b"ver").unwrap();
        assert_eq!(
            resolve_module_binary_with(ModuleId::Hidl, "hidl", Some(&modules_root), Some(&exe_dir)),
            Some(ver_bin)
        );

        // The numbers count and not the letters, by which 1.10 comes before 1.9.
        for version in ["1.9.0", "1.10.0"] {
            let dir = modules_root.join("hidl").join(version);
            ModuleManifest { version: version.to_owned(), ..manifest.clone() }.write_to_dir(&dir).unwrap();
            fs::write(dir.join(exe_filename("hidl")), version).unwrap();
        }
        assert_eq!(
            resolve_module_binary_with(ModuleId::Hidl, "hidl", Some(&modules_root), Some(&exe_dir)),
            Some(modules_root.join("hidl").join("1.10.0").join(exe_filename("hidl")))
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
