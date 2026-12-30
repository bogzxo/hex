//! The parts of Hex that can be switched off, and where the programs lie that belong to two of them.
//!
//! `hidl` and the player come with Hex and lie beside it. The installer puts them there and keeps them up to date, Hex itself
//! only looks for them.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::app::args::ModuleOverride;

/// What can be switched off. The rest is the editor itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModuleId {
    Hidl,
    Engine,
    Agentic,
    LocalAi,
    Dusk,
    Designer,
    Notebooks,
    Photos,
}

impl ModuleId {
    /// All optional modules in display order.
    pub const ALL: [Self; 8] = [
        Self::Hidl,
        Self::Engine,
        Self::Agentic,
        Self::LocalAi,
        Self::Dusk,
        Self::Designer,
        Self::Notebooks,
        Self::Photos,
    ];

    /// Dense array index (`0..Self::ALL.len()`).
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// The name of the module on the command line and in the settings.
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
            Self::Photos => "Image Viewer",
        }
    }

    /// Short description shown in `Settings -> Hex -> Modules`.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Hidl => "HIDL language support: language server, debugger, semantic diff",
            Self::Engine => "Scene editor, play mode and publishing for Horizon projects",
            Self::Agentic => "Coding agents in the project and the MCP tools of Hex",
            Self::LocalAi => "Edit predictions and AI edits with models on this machine",
            Self::Dusk => "Full-window terminals and a drop-down terminal",
            Self::Designer => "Visual designer for HIDL layouts with a property inspector",
            Self::Notebooks => "Notebooks with executable cells, data tables",
            Self::Photos => "Image viewer with image comparison",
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
            "photos" | "photo" => Some(Self::Photos),
            _ => None,
        }
    }
}

/// Which modules are on, by the settings and the command line, and whose program is missing.
#[derive(Debug, Clone)]
pub struct ModuleRegistry {
    enabled: [bool; ModuleId::ALL.len()],
    forced: [Option<bool>; ModuleId::ALL.len()],
    missing: [bool; ModuleId::ALL.len()],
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
            missing: [false; ModuleId::ALL.len()],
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

    /// Whether the program of the module isn't there. `false` until [`Self::discover`] has looked.
    #[must_use]
    pub fn is_missing(&self, id: ModuleId) -> bool {
        self.missing[id.index()]
    }

    /// Looks for the programs, which is left for after the first frame.
    pub fn discover(&mut self) {
        self.missing = ModuleId::ALL.map(|id| id.binary_name().is_some_and(|stem| resolve_module_binary(id, stem).is_none()));
    }

    #[cfg(test)]
    pub fn set_missing(&mut self, id: ModuleId) {
        self.missing[id.index()] = true;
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

fn exe_filename(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_owned()
    }
}

/// The program of a module, `hidl` or `horizon-player`: in `modules/<id>` beside Hex, beside Hex itself, or in
/// [`own_builds`] for a Hex that is being worked on.
#[must_use]
pub fn resolve_module_binary(id: ModuleId, stem: &str) -> Option<PathBuf> {
    let program = std::env::current_exe().ok();
    let folder = program.as_deref().and_then(Path::parent);
    if let Some(program) = beside(id, stem, folder) {
        return Some(program);
    }
    if crate::profile::in_test_run() {
        if let Some(programs) = std::env::var_os("HEX_TEST_PROGRAMS") {
            return beside(id, stem, Some(Path::new(&programs)));
        }
        let profile = folder.filter(|folder| folder.ends_with("deps")).and_then(Path::parent);
        return beside(id, stem, profile);
    }
    own_builds().map(|folder| folder.join(exe_filename(stem))).filter(|program| program.is_file())
}

fn beside(id: ModuleId, stem: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let (folder, file) = (folder?, exe_filename(stem));
    [folder.join("modules").join(id.id()).join(&file), folder.join(&file)].into_iter().find(|program| program.is_file())
}

/// The folder where the computer that Hex is written on has its newest programs, for tests and trials, which run far
/// from any `hidl`. A published Hex has its programs beside it and knows nothing of this folder.
pub(crate) fn own_builds() -> Option<&'static Path> {
    (cfg!(windows) && cfg!(debug_assertions) && !crate::profile::in_test_run()).then(|| Path::new(r"D:\Dev\rust\bin"))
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
    fn a_program_is_taken_from_its_folder_beside_hex_then_from_beside_hex() {
        let folder = tempfile::tempdir().expect("a folder");
        let find = || beside(ModuleId::Hidl, "hidl", Some(folder.path()));
        assert_eq!(find(), None);
        let here = folder.path().join(exe_filename("hidl"));
        std::fs::write(&here, "").expect("a file");
        assert_eq!(find(), Some(here));
        let of_module = folder.path().join("modules").join("hidl");
        std::fs::create_dir_all(&of_module).expect("a folder");
        std::fs::write(of_module.join(exe_filename("hidl")), "").expect("a file");
        assert_eq!(find(), Some(of_module.join(exe_filename("hidl"))));
    }
}
