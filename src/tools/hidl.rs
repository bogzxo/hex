//! HIDL language server entry for the Rust Hex tools registry.
//!
//! The C# Hex answers HIDL in-process (`Hex.Core/Hidl/HidlServer.cs`, `Hex --lsp`). The Rust Hex
//! reuses the external `hidl lsp --stdio` server (built from `hidl-cli`) through the same
//! `horizon_tooling::LanguageServer` client every other catalog server uses; nothing here
//! spawns a process, installs anything or duplicates the LSP client.
//!
//! Three things live here:
//! - [`hidl_spec`]: the catalog entry (`languageId` `hidl`, `*.hor`, `project.hor` reload).
//! - [`resolve_hidl_binary`]: configured command, then a sibling of the running executable,
//!   then `PATH`. No machine-local path is ever assumed.
//! - [`classify_hor`]: which `.hor` files go to the server. All of them, unless the user set a
//!   file association to another language. `.hor` is also the format of Hex's own data files
//!   (settings, keys, tasks, localisation, themes, scenes), and the HIDL server reads those as
//!   typed HIDL data (`docs/spec/v1/authoring.md`; `catalogue.rs` indexes locale and theme files;
//!   C# `HexCodeEditing.IsHidlFile` and `HidlServer.WorkspaceFiles` take every `.hor`), so no
//!   file name or folder is excluded by guess.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::catalog::{DebugAdapterSpec, LanguageServerSpec, locate_on_path};

/// Registry key and LSP `languageId` of the HIDL server.
pub const HIDL_SERVER_NAME: &str = "hidl";
/// Default executable name (`hidl.exe` on Windows is found through `PATHEXT` / the `.exe` suffix).
pub const HIDL_COMMAND: &str = "hidl";
/// Arguments of the stdio launch contract: `hidl lsp --stdio`.
pub const HIDL_STDIO_ARGS: [&str; 2] = ["lsp", "--stdio"];
/// Embedded subcommand prefix used when Hex invokes itself (`hex-ide.exe hidl ...`).
pub const HIDL_EMBEDDED_PREFIX: &str = "hidl";

/// Returns `true` when `path` points to the currently running executable (embedded HIDL mode).
pub fn is_embedded_hidl(path: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    is_embedded_hidl_for(path, &exe)
}

/// Pure helper comparing `path` against `exe`.
pub fn is_embedded_hidl_for(path: &Path, exe: &Path) -> bool {
    if path == exe {
        return true;
    }
    match (path.canonicalize(), exe.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Prepends `"hidl"` to `args` when invoking Hex itself (`hex-ide.exe hidl ...`).
pub fn with_embedded_prefix(binary: &Path, args: Vec<String>) -> Vec<String> {
    if is_embedded_hidl(binary) && args.first().map(String::as_str) != Some(HIDL_EMBEDDED_PREFIX) {
        let mut out = args;
        out.insert(0, HIDL_EMBEDDED_PREFIX.to_owned());
        return out;
    }
    args
}

/// Pure helper variant of [`with_embedded_prefix`] comparing `binary` against `exe`.
pub fn with_embedded_prefix_for(binary: &Path, exe: &Path, mut args: Vec<String>) -> Vec<String> {
    if is_embedded_hidl_for(binary, exe)
        && args.first().map(String::as_str) != Some(HIDL_EMBEDDED_PREFIX)
    {
        args.insert(0, HIDL_EMBEDDED_PREFIX.to_owned());
    }
    args
}
/// Manifest file the server registers as a package root.
pub const HIDL_PROJECT_FILE: &str = "project.hor";
/// Generated lock file; the server skips it while indexing a workspace.
pub const HIDL_LOCK_FILE: &str = "project.lock.hor";

/// Id of the HIDL debug adapter in the catalog.
pub const HIDL_ADAPTER_ID: &str = "hidl";
/// Launch `type` the HIDL debug adapter is given (anything but coreclr/python gets the generic
/// launch request, which `hidl debug` accepts).
pub const HIDL_DAP_KIND: &str = "hidl";

/// Ancestor folders searched for a `project.hor` package manifest.
const MAX_ANCESTORS: usize = 24;

/// Which `.hor` dialect a file is, and why. `reason` is for output-channel feedback only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HorDialect {
    /// Send to the HIDL server.
    Hidl { reason: &'static str },
    /// A `.hor` file the user kept away from the HIDL server.
    Other { reason: &'static str },
}

impl HorDialect {
    pub fn is_hidl(&self) -> bool {
        matches!(self, HorDialect::Hidl { .. })
    }

    pub fn reason(&self) -> &'static str {
        match self {
            HorDialect::Hidl { reason } | HorDialect::Other { reason } => reason,
        }
    }
}

/// The catalog entry for the HIDL debug adapter: DAP over stdio from `hidl debug [INPUT [DEP...]]
/// [-- ARG...]`. The input and arguments belong to one launch, so the launch planner fills them in
/// ([`super::launch`]); the entry only carries the subcommand.
pub fn hidl_adapter(command: impl Into<String>) -> DebugAdapterSpec {
    DebugAdapterSpec {
        id: HIDL_ADAPTER_ID.to_owned(),
        display_name: "HIDL (hidl debug)".to_owned(),
        dap_kind: HIDL_DAP_KIND.to_owned(),
        command: command.into(),
        args: vec!["debug".to_owned()],
        extensions: vec![".hor".to_owned()],
        install_hint: "HIDL is included in Hex. Set a path only to use another hidl executable.".to_owned(),
    }
}

/// The folder that a debugger has to run in to debug `options`. That of HIDL runs the program itself, whose files are looked for from
/// there. Delve builds the program before it starts it, and Go only finds the `go.mod` from there. All others start it in the folder that
/// they are told, and stay out of it, since Python would take a `json.py` that lies there for its own.
pub fn debugger_folder(options: &horizon_tooling::LaunchOptions) -> Option<&Path> {
    let folder = Path::new(&options.working_directory);
    let is_from_there = [HIDL_DAP_KIND, horizon_tooling::dap_session::DELVE].contains(&options.kind.as_str());
    (is_from_there && folder.is_dir()).then_some(folder)
}

/// The catalog entry for the HIDL server. `command` is the configured executable or
/// [`HIDL_COMMAND`]; `args` empty means the default `lsp --stdio`.
pub fn hidl_spec(command: impl Into<String>, args: Vec<String>) -> LanguageServerSpec {
    let args = if args.is_empty() {
        HIDL_STDIO_ARGS.iter().map(|a| (*a).to_owned()).collect()
    } else {
        args
    };
    LanguageServerSpec {
        name: HIDL_SERVER_NAME.into(),
        command: command.into(),
        args,
        language_id: "hidl".into(),
        extensions: vec![".hor".into()],
        language_ids: BTreeMap::new(),
        about: "Language of Horizon's scripts, scenes and layouts. Hex includes the language server. To use another one, set its path under Editor · Language Servers."
            .into(),
        install: None,
        update: None,
        repo: None,
        version_args: None,
        reload_patterns: vec![HIDL_PROJECT_FILE.into()],
        needs_patterns: Vec::new(),
        settings: None,
        // `{}` and `null` both work; the server discovers `project.hor` package roots itself.
        initialization_options: Some(json!({})),
        pull_diagnostics: false,
        tools: Vec::new(),
        tools_optional: Vec::new(),
        project_checks: Vec::new(),
        instead_for: Vec::new(),
        beside_for: Vec::new(),
        forwards: None,
    }
}

/// Executable file names tried next to the running executable, most specific first.
pub fn executable_names(command: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        if !command.to_ascii_lowercase().ends_with(".exe") {
            return vec![format!("{command}.exe"), command.to_owned()];
        }
    }
    vec![command.to_owned()]
}

/// `hidl` next to the running executable, if present. Read-only metadata check.
pub fn sibling_of_current_exe(command: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    sibling_of(&exe, command)
}

/// `command` in the folder of `exe`. Split out so it can be checked against any folder.
pub fn sibling_of(exe: &Path, command: &str) -> Option<PathBuf> {
    let dir = exe.parent()?;
    executable_names(command)
        .into_iter()
        .map(|name| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Resolves the standalone `hidl` binary.
/// 1. `configured` (user path, or a name looked up on `PATH`) when it is not the default name.
/// 2. The one that comes with Hex (`resolve_module_binary(ModuleId::Hidl, "hidl")`).
/// 3. A sibling `hidl.exe` beside the running executable.
/// 4. `hidl` on `PATH` / standard toolchain directories.
///
/// Never mistakes `hex-ide.exe` (`exe`) for `hidl.exe`.
pub fn resolve_hidl_binary(configured: Option<&str>) -> Option<PathBuf> {
    resolve_hidl_binary_from(configured, std::env::current_exe().ok().as_deref())
}

/// [`resolve_hidl_binary`] with the running executable given, for callers that already hold it.
pub fn resolve_hidl_binary_from(configured: Option<&str>, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(cmd) = configured
        .map(str::trim)
        .filter(|c| !c.is_empty() && *c != HIDL_COMMAND)
    {
        return locate_on_path(cmd);
    }
    if let Some(found) =
        crate::modules::resolve_module_binary(crate::modules::ModuleId::Hidl, HIDL_COMMAND)
        && exe.is_none_or(|self_exe| !is_embedded_hidl_for(&found, self_exe))
    {
        return Some(found);
    }
    if let Some(self_exe) = exe
        && let Some(sibling) = sibling_of(self_exe, HIDL_COMMAND)
        && !is_embedded_hidl_for(&sibling, self_exe)
    {
        return Some(sibling);
    }
    if crate::profile::in_test_run() {
        return None;
    }
    locate_on_path(HIDL_COMMAND).filter(|found| exe.is_none_or(|self_exe| !is_embedded_hidl_for(found, self_exe)))
}

/// What to say when there is no `hidl` to run: where [`resolve_hidl_binary`] looked, and what to
/// do about it, in the paths and file names of this system.
pub fn missing_hidl(configured: Option<&str>) -> (String, String) {
    let exe = std::env::current_exe().ok();
    missing_hidl_from(
        configured,
        exe.as_deref().and_then(Path::parent),
    )
}

fn missing_hidl_from(
    configured: Option<&str>,
    exe_dir: Option<&Path>,
) -> (String, String) {
    const SETTING: &str = "under Editor · Language Servers";
    if let Some(path) = configured {
        return (
            path.to_owned(),
            format!(
                "This path is set {SETTING}. Correct it, or clear it to use the included one."
            ),
        );
    }
    let file = format!("{HIDL_COMMAND}{}", std::env::consts::EXE_SUFFIX);
    let mut places: Vec<String> = exe_dir
        .into_iter()
        .map(Path::to_path_buf)
        .chain(crate::modules::own_builds().map(Path::to_path_buf))
        .map(|dir| dir.display().to_string())
        .collect();
    places.push("the folders in PATH".to_owned());
    let beside = match exe_dir {
        Some(dir) => format!("into {}", dir.display()),
        None => "next to Hex".to_owned(),
    };
    (
        format!("{file} in {}", places.join(", ")),
        format!("It is included in Hex. Reinstall Hex, copy {file} {beside} or to a folder in PATH, or set its path {SETTING}."),
    )
}

/// Decides the dialect of a `.hor` file.
///
/// `association` is the language a user or the editor chose (`file_associations`, or a language set
/// on the document). `"hidl"`, or no choice at all, is HIDL; any other language is a choice to keep
/// the file away from the HIDL server.
pub fn classify_hor(association: Option<&str>) -> HorDialect {
    match association {
        Some(lang) if !lang.eq_ignore_ascii_case(HIDL_SERVER_NAME) => HorDialect::Other {
            reason: "the selected language isn't HIDL",
        },
        Some(_) => HorDialect::Hidl {
            reason: "the selected language is HIDL",
        },
        None => HorDialect::Hidl {
            reason: ".hor files contain HIDL source or typed HIDL data",
        },
    }
}

/// The nearest ancestor folder of `path` holding a `project.hor`, stopping above the workspace
/// root that contains `path` (or after [`MAX_ANCESTORS`] folders when none does).
pub fn package_manifest_above(path: &Path, workspace_roots: &[PathBuf]) -> Option<PathBuf> {
    let ceiling = workspace_roots
        .iter()
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.as_os_str().len());
    let mut cursor = path.parent();
    for _ in 0..MAX_ANCESTORS {
        let dir = cursor?;
        let manifest = dir.join(HIDL_PROJECT_FILE);
        if manifest.is_file() && manifest != path {
            return Some(manifest);
        }
        if ceiling.is_some_and(|root| root.as_path() == dir) {
            return None;
        }
        cursor = dir.parent();
    }
    None
}

/// `initializationOptions` for the server: the catalog defaults with `overlay` merged on top, so
/// a user can supply `packageRoots`, `hostBindings`, `contracts`, `locales`, `assets`,
/// `themeColors`, `goldenTests`, `gitRefs` or `runtimeEvidence` from settings. Unknown keys pass
/// through untouched.
pub fn initialization_options(overlay: Option<&Value>) -> Value {
    match overlay {
        Some(Value::Object(map)) => Value::Object(map.clone()),
        _ => json!({}),
    }
}

#[cfg(test)]
mod missing_tests {
    use super::*;

    #[test]
    fn delve_and_hidl_run_in_the_folder_of_the_project_and_no_other_does() {
        use horizon_tooling::dap_session::{CORECLR, DELVE, LLDB_DAP, NODE, PYTHON};
        let folder = std::env::temp_dir();
        let of = |kind: &str| {
            let mut options = horizon_tooling::LaunchOptions::new("main", folder.to_string_lossy());
            options.kind = kind.to_owned();
            debugger_folder(&options).map(Path::to_path_buf)
        };
        for kind in [HIDL_DAP_KIND, DELVE] {
            assert_eq!(of(kind), Some(folder.clone()), "{kind}");
        }
        for kind in [CORECLR, LLDB_DAP, NODE, PYTHON] {
            assert_eq!(of(kind), None, "{kind}");
        }
    }

    #[test]
    fn a_missing_hidl_names_the_folders_of_this_system_and_what_to_do() {
        let beside = std::env::temp_dir().join("hex-app");
        let (looked, hint) = missing_hidl_from(None, Some(&beside));
        assert!(looked.contains(&beside.display().to_string()) && looked.contains("PATH"), "{looked}");
        assert!(hint.contains(&beside.display().to_string()), "{hint}");
        assert!(hint.contains("Language Servers"), "{hint}");
        // Windows' file names and drives stay on Windows.
        assert_eq!(looked.contains("hidl.exe"), cfg!(windows), "{looked}");

        let (looked, hint) = missing_hidl_from(Some("/opt/hidl"), Some(&beside));
        assert_eq!(looked, "/opt/hidl");
        assert!(hint.contains("clear it"), "{hint}");
    }
}
