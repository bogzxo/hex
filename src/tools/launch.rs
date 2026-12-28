//! Run and debug launch planning: which target F5 and Ctrl+F5 act on, which debug adapter serves
//! it, and what honestly happens when something is missing.
//!
//! Mirrors the flow of C# `HexDebugging.DebugOrContinue` / `DawnScene.RunOrPlay` /
//! `RunWithoutDebugging` (Hex.Dawn): the target picked beside the Run button first, then the file
//! on screen, then the project over it, then the only project in the workspace. Where the C#
//! asks which of several projects to run, this returns [`LaunchRefusal::Ambiguous`] and the host
//! lists them.
//!
//! What lives here is planning plus the two explicit starts:
//! - [`Tools::plan_debug`] / [`Tools::plan_run`] read directories and files only. They never run
//!   anything, and refuse outright in a workspace that is not trusted.
//! - [`Tools::start_debugging`] is the one place a debug adapter process is created, and only
//!   from a plan the user asked for (F5, `run.start`, restart). It reports "started" only when
//!   [`DebugManager::launch`] returned `Ok`; that the program is actually running is said later,
//!   from the session's own state ([`Tools::note_session_progress`]), never earlier.
//! - [`Tools::plan_run`] builds a [`TaskPlan`]; the terminal host runs it. Nothing here spawns it.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use horizon_tooling::ADAPTER_PORT;
use horizon_tooling::dap_session::{CORECLR, DELVE, LaunchOptions, NODE, PYTHON};

use crate::tools::built::{self, NodeStart};
use crate::tools::catalog::{DebugAdapterSpec, ProjectKind, ProjectSummary, locate_on_path};
use crate::tools::debug::{DebugLaunchConfig, DebugManager};
use crate::tools::hidl::{
    HIDL_ADAPTER_ID, HIDL_COMMAND, HIDL_DAP_KIND, HIDL_PROJECT_FILE, HIDL_SERVER_NAME,
    package_manifest_above, sibling_of_current_exe,
};
use crate::tools::languages::DEBUGPY;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::programs::Started;
use crate::tools::python::Environment;
use crate::tools::tasks::{HexTask, TaskGroup, TaskPlan, TaskTerminal, chain_command_line};
use crate::tools::{DapState, Tools};

/// Where a launch configuration came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOrigin {
    /// A project the workspace holds (`.csproj`, `Cargo.toml`, `project.hor`, ...).
    Workspace,
    /// The file on screen: a script, or a single source file run without a project.
    ActiveFile,
}

/// One thing F5 / Ctrl+F5 can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchConfiguration {
    /// Stable id: `"<kind>:<entry>"`. What [`Tools::select_launch`] takes and settings keep.
    pub id: String,
    pub name: String,
    pub kind: ProjectKind,
    pub adapter_id: Option<String>,
    /// What the debugger or the run is given: the script, the manifest or the project file.
    pub entry: PathBuf,
    pub working_directory: PathBuf,
    pub origin: LaunchOrigin,
    /// Which one it is of the programs of a project that has several: where it was built, or its folder in Go.
    pub program: Option<PathBuf>,
}

impl LaunchConfiguration {
    /// `"name  (kind, relative/path)"` for lists.
    pub fn label(&self, root: Option<&Path>) -> String {
        format!("{}  ({})", self.name, self.says(root))
    }

    /// What it is and where, like `HIDL, game/project.hor`.
    pub fn says(&self, root: Option<&Path>) -> String {
        let shown = root
            .and_then(|r| self.entry.strip_prefix(r).ok())
            .unwrap_or(self.entry.as_path());
        let kind = self
            .file_language()
            .map_or_else(|| kind_label(self.kind), FileLanguage::label);
        format!("{kind}, {}", shown.display())
    }

    /// Whether this is one source file run on its own, not through a project.
    #[must_use]
    pub fn is_single_file(&self) -> bool {
        self.file_language().is_some()
    }

    fn file_language(&self) -> Option<FileLanguage> {
        (self.origin == LaunchOrigin::ActiveFile)
            .then(|| FileLanguage::of(&self.entry))
            .flatten()
    }
}

/// A language Hex can run one file of without a project around it. HIDL isn't here: a `.hor` file
/// always runs through `hidl`, package or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileLanguage {
    Python,
    C,
    Cpp,
    CSharp,
    D,
    Rust,
    Go,
    JavaScript,
    TypeScript,
}

impl FileLanguage {
    fn of(file: &Path) -> Option<Self> {
        Some(
            match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
                "py" | "pyw" => Self::Python,
                "c" => Self::C,
                "cpp" | "cc" | "cxx" | "c++" => Self::Cpp,
                "cs" => Self::CSharp,
                "d" => Self::D,
                "rs" => Self::Rust,
                "go" => Self::Go,
                "js" | "mjs" | "cjs" => Self::JavaScript,
                "ts" | "mts" | "cts" if !file.to_string_lossy().to_ascii_lowercase().contains(".d.") => Self::TypeScript,
                _ => return None,
            },
        )
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Python => "Python",
            Self::C => "C",
            Self::Cpp => "C++",
            Self::CSharp => "C#",
            Self::D => "D",
            Self::Rust => "Rust",
            Self::Go => "Go",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
        }
    }

    /// Whether it is built before it is debugged.
    const fn is_built(self) -> bool {
        matches!(self, Self::C | Self::Cpp | Self::Rust | Self::D | Self::CSharp)
    }

    /// The debugger for one file of it.
    const fn adapter(self) -> &'static str {
        match self {
            Self::Python => "debugpy",
            Self::C | Self::Cpp | Self::Rust | Self::D => "lldb-dap",
            Self::CSharp => "netcoredbg",
            Self::Go => "delve",
            Self::JavaScript | Self::TypeScript => "js-debug",
        }
    }

    /// The project kind a file of this language belongs to when there is a project.
    const fn project_kind(self) -> ProjectKind {
        match self {
            Self::Python => ProjectKind::Python,
            Self::C | Self::Cpp => ProjectKind::CMake,
            Self::CSharp => ProjectKind::DotNet,
            Self::D => ProjectKind::Dub,
            Self::Rust => ProjectKind::Cargo,
            Self::Go => ProjectKind::Go,
            Self::JavaScript | Self::TypeScript => ProjectKind::NodeTypeScript,
        }
    }
}

/// Short name of a project kind for lists and ids.
pub fn kind_label(kind: ProjectKind) -> &'static str {
    match kind {
        ProjectKind::Cargo => "Rust",
        ProjectKind::DotNet => ".NET",
        ProjectKind::Python => "Python",
        ProjectKind::NodeTypeScript => "Node",
        ProjectKind::CMake => "CMake",
        ProjectKind::Go => "Go",
        ProjectKind::Dub => "D",
        ProjectKind::Hidl => "HIDL",
    }
}

/// Why a run or debug launch did not happen. Each says what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRefusal {
    NotTrusted,
    NoTarget,
    Ambiguous(Vec<String>),
    NoAdapter(String),
    AdapterMissing {
        /// What the catalog knows it by.
        id: String,
        adapter: String,
        looked_for: String,
        hint: String,
    },
    NotBuilt {
        what: String,
        hint: String,
    },
    Unsupported(String),
}

impl fmt::Display for LaunchRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotTrusted => write!(
                f,
                "This workspace is not trusted yet. Trust and Run (tools.trust_workspace) lets it start."
            ),
            Self::NoTarget => write!(
                f,
                "Nothing to run: open a file Hex can run (HIDL, Python, C, C++, C#, D, Go, \
                 JavaScript, Rust), or a folder with a project (.csproj, Cargo.toml, project.hor)."
            ),
            Self::Ambiguous(names) => write!(
                f,
                "Several things can be run. Pick one with Select Launch Configuration \
                 (run.select_target): {}",
                names.join(", ")
            ),
            Self::NoAdapter(id) => write!(f, "No debug adapter '{id}' is registered."),
            Self::AdapterMissing {
                adapter,
                looked_for,
                hint,
                ..
            } => write!(
                f,
                "Debug adapter '{adapter}' was not found (looked for '{looked_for}'). {hint}"
            ),
            Self::NotBuilt { what, hint } => {
                write!(f, "{what} has no build output to debug yet. {hint}")
            }
            Self::Unsupported(why) => write!(f, "{why}"),
        }
    }
}

/// A debug start, fully resolved and not yet started.
#[derive(Debug, Clone)]
pub struct DebugPlan {
    pub configuration: LaunchConfiguration,
    pub launch: DebugLaunchConfig,
    /// The adapter command line, for the Output panel.
    pub command_line: String,
    /// Things worth saying with the start (for example which program is debugged).
    pub notes: Vec<String>,
}

/// Where a [`RunPlan`]'s command came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunSource {
    /// `hidl run`.
    Hidl,
    /// A `run` task of `tasks.hor`, by name.
    RunTask(String),
    /// The project's own run command (`dotnet run`, `cargo run`).
    ProjectCommand,
    /// One file run on its own (`python file.py`, `gcc file.c` and then the program).
    SingleFile,
}

/// A plain run, ready for the terminal host. Never executed by `tools`.
#[derive(Debug, Clone)]
pub struct RunPlan {
    pub configuration: Option<LaunchConfiguration>,
    pub task: TaskPlan,
    pub source: RunSource,
    /// A file of the user's own outside any workspace: pressing Run on it was the consent, so the
    /// host does not ask about workspace trust.
    pub consented: bool,
}

/// Where the HIDL binary was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HidlSource {
    /// A path set in settings (`server_paths["hidl"]`).
    Configured,
    /// Next to the running executable (`hidl.exe` beside `hex-ide.exe`).
    Bundled,
    /// On `PATH`.
    Path,
}

/// What the HIDL tooling resolves to right now, for the status report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidlStatus {
    pub binary: Option<PathBuf>,
    pub source: Option<HidlSource>,
    /// The path in settings, when there is one (found or not).
    pub configured: Option<String>,
    /// Language server contract: `hidl lsp --stdio`.
    pub lsp_ready: bool,
    /// Debug adapter contract: `hidl debug INPUT -- ARGS` over stdio.
    pub dap_ready: bool,
}

/// State of the launch workflow kept by [`Tools`].
#[derive(Debug, Default)]
pub struct LaunchState {
    selected: Option<String>,
    arguments: BTreeMap<String, Vec<String>>,
    adapter_paths: BTreeMap<String, String>,
    /// Whether the running session was already reported as live.
    announced: bool,
    /// A session was asked for and has not ended yet.
    pending: bool,
}

// ---------------------------------------------------------------------------------------------
// Configurations

/// Every configuration F5 could mean: the file on screen when it is a script of its own, then the
/// workspace's projects.
pub fn configurations(
    summary: Option<&ProjectSummary>,
    active_file: Option<&Path>,
    roots: &[PathBuf],
) -> Vec<LaunchConfiguration> {
    let mut found: Vec<LaunchConfiguration> = Vec::new();
    if let Some(config) = active_file.and_then(|file| active_file_configuration(file, roots)) {
        // A source file of a project in the workspace is run through that project. Scripts are run
        // by themselves either way.
        let of_a_project = !matches!(config.kind, ProjectKind::Python | ProjectKind::Hidl)
            && summary.is_some_and(|summary| {
                summary.debug_targets.iter().any(|target| {
                    target.kind == config.kind
                        && config.entry.starts_with(&target.working_directory)
                })
            });
        if !of_a_project {
            found.push(config);
        }
    }
    if let Some(summary) = summary {
        for target in &summary.debug_targets {
            let entry = target.manifest_path.clone();
            // One of several programs has its name in it too.
            let which = target.program_hint.as_ref().map(|_| format!("#{}", target.name)).unwrap_or_default();
            let id = format!("{}:{}{which}", kind_label(target.kind), entry.display());
            if found.iter().any(|c| c.id == id) {
                continue;
            }
            found.push(LaunchConfiguration {
                id,
                name: target.name.clone(),
                kind: target.kind,
                adapter_id: target.adapter_id.clone(),
                entry,
                working_directory: target.working_directory.clone(),
                origin: LaunchOrigin::Workspace,
                program: target.program_hint.clone(),
            });
        }
    }
    found
}

/// The project file over a source file of `kind` (`Cargo.toml`, a `.csproj`, `dub.json`), looked for
/// a few folders up. Reads folder listings only.
fn project_manifest_above(file: &Path, kind: ProjectKind) -> Option<PathBuf> {
    const LEVELS: usize = 8;
    let mut folders = file.ancestors().skip(1).take(LEVELS);
    match kind {
        ProjectKind::Cargo => folders.find_map(|folder| {
            // Cargo only builds what is in its own folders; another file beside it is on its own.
            let within = file.strip_prefix(folder).ok()?.components().next()?;
            let built = ["src", "examples", "tests", "benches"]
                .iter()
                .any(|name| within.as_os_str() == *name);
            let manifest = folder.join("Cargo.toml");
            (built && manifest.is_file()).then_some(manifest)
        }),
        ProjectKind::DotNet => folders.find_map(|folder| {
            std::fs::read_dir(folder)
                .ok()?
                .flatten()
                .map(|entry| entry.path())
                .find(|path| {
                    path.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("csproj"))
                })
        }),
        ProjectKind::Dub => folders.find_map(|folder| {
            ["dub.json", "dub.sdl"]
                .iter()
                .map(|name| folder.join(name))
                .find(|path| path.is_file())
        }),
        _ => None,
    }
}

/// The file on screen as a configuration of its own: a `.hor` file run as HIDL (through its
/// package's `project.hor` when it has one), a Python script, or a source file of another language
/// (through the project over it when there is one).
fn active_file_configuration(file: &Path, roots: &[PathBuf]) -> Option<LaunchConfiguration> {
    let ext = file.extension()?.to_str()?.to_ascii_lowercase();
    let folder = file.parent()?.to_path_buf();
    match ext.as_str() {
        "py" => {
            let name = file.file_name()?.to_string_lossy().into_owned();
            Some(LaunchConfiguration {
                id: format!("{}:{}", kind_label(ProjectKind::Python), file.display()),
                name,
                kind: ProjectKind::Python,
                adapter_id: Some("debugpy".to_owned()),
                entry: file.to_path_buf(),
                working_directory: folder,
                origin: LaunchOrigin::ActiveFile,
                program: None,
            })
        }
        "hor" => {
            let is_manifest = file
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(HIDL_PROJECT_FILE));
            let entry = if is_manifest {
                file.to_path_buf()
            } else {
                package_manifest_above(file, roots).unwrap_or_else(|| file.to_path_buf())
            };
            let working_directory = entry.parent().map(Path::to_path_buf).unwrap_or(folder);
            let name = if entry
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(HIDL_PROJECT_FILE))
            {
                working_directory
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "hidl".to_owned())
            } else {
                entry.file_name()?.to_string_lossy().into_owned()
            };
            Some(LaunchConfiguration {
                id: format!("{}:{}", kind_label(ProjectKind::Hidl), entry.display()),
                name,
                kind: ProjectKind::Hidl,
                adapter_id: Some(HIDL_ADAPTER_ID.to_owned()),
                entry,
                working_directory,
                origin: LaunchOrigin::ActiveFile,
                program: None,
            })
        }
        _ => {
            let language = FileLanguage::of(file)?;
            let kind = language.project_kind();
            let (entry, name, prefix) = match project_manifest_above(file, kind) {
                Some(manifest) => {
                    let name = manifest.parent()?.file_name().map_or_else(
                        || "project".to_owned(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    (manifest, name, kind_label(kind))
                }
                None => (
                    file.to_path_buf(),
                    file.file_name()?.to_string_lossy().into_owned(),
                    language.label(),
                ),
            };
            let working_directory = entry.parent().map(Path::to_path_buf).unwrap_or(folder);
            Some(LaunchConfiguration {
                id: format!("{prefix}:{}", entry.display()),
                name,
                kind,
                adapter_id: Some(language.adapter().to_owned()),
                entry,
                working_directory,
                origin: LaunchOrigin::ActiveFile,
                program: None,
            })
        }
    }
}

/// Picks the configuration F5 acts on: the one chosen, else the file on screen's own, else the
/// project over the file on screen, else the only one there is.
fn choose(
    configs: &[LaunchConfiguration],
    selected: Option<&str>,
    active_file: Option<&Path>,
) -> Result<LaunchConfiguration, LaunchRefusal> {
    if let Some(id) = selected
        && let Some(found) = configs.iter().find(|c| c.id == id)
    {
        return Ok(found.clone());
    }
    if let Some(own) = configs
        .iter()
        .find(|c| c.origin == LaunchOrigin::ActiveFile)
    {
        return Ok(own.clone());
    }
    if let Some(file) = active_file {
        let over = configs
            .iter()
            .filter(|c| file.starts_with(&c.working_directory))
            .max_by_key(|c| c.working_directory.as_os_str().len());
        if let Some(found) = over {
            return Ok(found.clone());
        }
    }
    match configs {
        [] => Err(LaunchRefusal::NoTarget),
        [only] => Ok(only.clone()),
        many => Err(LaunchRefusal::Ambiguous(
            many.iter().map(|c| c.name.clone()).collect(),
        )),
    }
}

/// A Python configuration must be a script: a project file (`pyproject.toml`) is not one.
fn python_script(config: &LaunchConfiguration) -> Result<(), LaunchRefusal> {
    let is_script = config
        .entry
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"));
    if is_script {
        Ok(())
    } else {
        Err(LaunchRefusal::Unsupported(format!(
            "{} is a project file, not a script. Open the .py file to run or debug and press F5 / Ctrl+F5 there.",
            config.entry.display()
        )))
    }
}

// ---------------------------------------------------------------------------------------------
// Built programs (read-only look at what a build left behind)

fn modified(path: &Path) -> SystemTime {
    path.metadata()
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn find_named(folder: &Path, name: &str, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let skip = path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("ref") || n.eq_ignore_ascii_case("refint"));
            if !skip {
                find_named(&path, name, depth + 1, found);
            }
        } else if path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            found.push(path);
        }
    }
}

/// The newest `<project>.dll` under the project's `bin` folder.
fn built_dotnet(project: &Path) -> Option<PathBuf> {
    let name = format!("{}.dll", project.file_stem()?.to_string_lossy());
    let mut found = Vec::new();
    find_named(&project.parent()?.join("bin"), &name, 0, &mut found);
    found.into_iter().max_by_key(|p| modified(p))
}

/// `[package] name` of a `Cargo.toml`, `None` for a workspace manifest without a package.
fn cargo_package_name(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package
            && let Some(rest) = line.strip_prefix("name")
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            return Some(value.trim().trim_matches('"').to_owned());
        }
    }
    None
}

/// The newest debug build of a Cargo package (`target/debug/<name>[.exe]`, in the package's own
/// `target` or a workspace's above it).
fn built_cargo(manifest: &Path, name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let mut targets: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        targets.push(PathBuf::from(dir));
    }
    for folder in manifest.parent()?.ancestors().take(6) {
        targets.push(folder.join("target"));
    }
    targets
        .into_iter()
        .map(|t| t.join("debug").join(&exe))
        .filter(|p| p.is_file())
        .max_by_key(|p| modified(p))
}

/// The program that is meant of those that a project has: the only one, or the one called like the project.
fn one_of(config: &LaunchConfiguration, mut programs: Vec<(String, PathBuf)>) -> Result<PathBuf, LaunchRefusal> {
    let at = programs.iter().position(|(name, _)| *name == config.name).or((programs.len() == 1).then_some(0));
    match at {
        Some(at) => Ok(programs.swap_remove(at).1),
        None if programs.is_empty() => Err(LaunchRefusal::NotBuilt {
            what: config.name.clone(),
            hint: "Build it first, or see whether it has a program at all.".to_owned(),
        }),
        None => Err(LaunchRefusal::Ambiguous(programs.into_iter().map(|(name, _)| name).collect())),
    }
}

// ---------------------------------------------------------------------------------------------
// Command lines

/// One shell word, quoted for the shell the terminal host uses.
fn quote(word: &str, powershell: bool) -> String {
    if powershell {
        format!("'{}'", word.replace('\'', "''"))
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// `program arg arg` with the program called by path when it is one.
pub(crate) fn command_line(program: &str, program_is_path: bool, args: &[String], powershell: bool) -> String {
    let mut line = match (program_is_path, powershell) {
        (true, true) => format!("& {}", quote(program, true)),
        (true, false) => quote(program, false),
        (false, _) => program.to_owned(),
    };
    for arg in args {
        line.push(' ');
        line.push_str(&quote(arg, powershell));
    }
    line
}

/// The arguments of an adapter without the port it is reached on, which is only chosen when it starts.
fn without_port(args: &[String]) -> Vec<String> {
    let mut shown: Vec<String> = Vec::with_capacity(args.len());
    for arg in args {
        if arg == ADAPTER_PORT {
            // "--port 4711" goes as a whole.
            shown.pop_if(|name| name.starts_with('-'));
        } else if !arg.contains(ADAPTER_PORT) {
            shown.push(arg.clone());
        }
    }
    shown
}

/// A program and what it is given, to start as it is or to write into a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramCall {
    /// Its path, or a name to look for.
    pub program: String,
    pub arguments: Vec<String>,
}

impl ProgramCall {
    pub fn line(&self, powershell: bool) -> String {
        command_line(&self.program, true, &self.arguments, powershell)
    }
}

// ---------------------------------------------------------------------------------------------
// Running one file without a project

/// Where a tool is, by name (`locate_on_path`, or a stand-in in tests).
type Locate<'a> = &'a dyn Fn(&str) -> Option<PathBuf>;

/// Where the program compiled from a single file goes: the temporary folder, under a name of the
/// file's own, so running it leaves nothing beside the source. The one to debug is another.
fn single_file_program(file: &Path, debugged: bool) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    std::env::temp_dir().join(format!(
        "hex_{}_{stem}_{:016x}{}",
        if debugged { "debug" } else { "run" },
        hasher.finish(),
        std::env::consts::EXE_SUFFIX
    ))
}

/// What is debugged of a single file that was built. .NET makes a folder with a library in it.
fn single_file_built(language: FileLanguage, file: &Path) -> PathBuf {
    let program = single_file_program(file, true);
    if language != FileLanguage::CSharp {
        return program;
    }
    program.with_extension("").join(format!("{}.dll", file.file_stem().unwrap_or_default().to_string_lossy()))
}

/// The versions in the `sdk` folder beside `dotnet`, `None` when it can't be read.
fn dotnet_sdks(dotnet: &Path) -> Option<Vec<String>> {
    let real = dotnet.canonicalize().ok()?;
    let entries = std::fs::read_dir(real.parent()?.join("sdk")).ok()?;
    Some(
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(|c: char| c.is_ascii_digit()))
            .collect(),
    )
}

/// What runs `file`, or builds it with what a debugger needs when it is `debugged`, in order, each only when the one
/// before it succeeded. Looks for the toolchain on the disk and starts nothing. Says what to install when there is
/// none.
fn single_file_commands(
    language: FileLanguage,
    file: &Path,
    arguments: &[String],
    debugged: bool,
    locate: Locate<'_>,
) -> Result<Vec<ProgramCall>, LaunchRefusal> {
    let source = file.to_string_lossy().into_owned();
    let call = |program: &Path, args: &[String]| ProgramCall {
        program: program.to_string_lossy().into_owned(),
        arguments: args.to_vec(),
    };
    let missing = |looked_for: &str, install: &str| {
        LaunchRefusal::Unsupported(format!(
            "Can't run {}: no {} toolchain was found (looked for {looked_for}). {install}",
            file.file_name().unwrap_or_default().to_string_lossy(),
            language.label(),
        ))
    };
    // A tool that runs the file itself: `python file.py`, `go run file.go`.
    let direct = |tools: &[(&str, &[&str])]| {
        tools.iter().find_map(|(name, before)| {
            let program = locate(name)?;
            let mut args: Vec<String> = before.iter().map(|a| (*a).to_owned()).collect();
            args.push(source.clone());
            args.extend(arguments.iter().cloned());
            Some(vec![call(&program, &args)])
        })
    };
    let output = single_file_program(file, debugged);
    let output_text = output.to_string_lossy().into_owned();
    let then_run = |compile: ProgramCall| {
        let run = (!debugged).then(|| call(&output, arguments));
        std::iter::once(compile).chain(run).collect::<Vec<_>>()
    };
    // A compiler that takes `-o`, and then the program it made.
    let compiled = |tools: &[(&str, &[&str])], after: &[&str]| {
        tools.iter().find_map(|(name, before)| {
            let program = locate(name)?;
            let mut args: Vec<String> = before.iter().map(|a| (*a).to_owned()).collect();
            args.extend(debugged.then(|| "-g".to_owned()));
            args.extend([source.clone(), "-o".to_owned(), output_text.clone()]);
            args.extend(after.iter().map(|a| (*a).to_owned()));
            Some(then_run(call(&program, &args)))
        })
    };
    // Microsoft's compiler, which is only on PATH in a developer prompt.
    let msvc = || {
        let program = locate("cl")?;
        let mut args = vec![
            "/nologo".to_owned(),
            "/EHsc".to_owned(),
            source.clone(),
            format!("/Fe:{output_text}"),
            format!("/Fo:{}", output.with_extension("obj").display()),
        ];
        if debugged {
            args.extend(["/Zi".to_owned(), format!("/Fd:{}", output.with_extension("pdb").display())]);
        }
        Some(then_run(call(&program, &args)))
    };
    let maths: &[&str] = if cfg!(windows) { &[] } else { &["-lm"] };

    match language {
        FileLanguage::Python if !cfg!(windows) => direct(&[("python3", &[]), ("python", &[])])
            .ok_or_else(|| missing("python3, python", "Install Python with the package manager or from python.org.")),
        FileLanguage::Python => direct(&[("python", &[]), ("python3", &[]), ("py", &[])])
            .ok_or_else(|| missing("python, python3, py", "Install Python from python.org.")),
        FileLanguage::C => compiled(
            &[
                ("gcc", &[]),
                ("clang", &[]),
                ("cc", &[]),
                ("tcc", &[]),
                ("zig", &["cc"]),
            ],
            maths,
        )
        .or_else(msvc)
        .ok_or_else(|| {
            missing(
                "gcc, clang, cc, tcc, zig, cl",
                "Install GCC or Clang, or start Hex from a Visual Studio developer prompt.",
            )
        }),
        FileLanguage::Cpp => compiled(
            &[
                ("g++", &[]),
                ("clang++", &[]),
                ("c++", &[]),
                ("zig", &["c++"]),
            ],
            &[],
        )
        .or_else(msvc)
        .ok_or_else(|| {
            missing(
                "g++, clang++, c++, zig, cl",
                "Install GCC or Clang, or start Hex from a Visual Studio developer prompt.",
            )
        }),
        FileLanguage::CSharp => {
            let install = "Running one .cs file needs the .NET 10 SDK or newer.";
            let dotnet = locate("dotnet").ok_or_else(|| missing("dotnet", install))?;
            let major = |v: &String| v.split('.').next().and_then(|n| n.parse::<u32>().ok());
            if let Some(sdks) = dotnet_sdks(&dotnet)
                && !sdks.iter().filter_map(major).any(|major| major >= 10)
            {
                return Err(LaunchRefusal::Unsupported(format!(
                    "{install} Installed: {}. Open the folder of its .csproj instead, or update the SDK.",
                    if sdks.is_empty() {
                        "none".to_owned()
                    } else {
                        sdks.join(", ")
                    }
                )));
            }
            if debugged {
                let into = output.with_extension("").to_string_lossy().into_owned();
                return Ok(vec![call(&dotnet, &["build".to_owned(), source, "--nologo".to_owned(), "-o".to_owned(), into])]);
            }
            let mut args = vec!["run".to_owned(), source.clone()];
            if !arguments.is_empty() {
                args.push("--".to_owned());
                args.extend(arguments.iter().cloned());
            }
            Ok(vec![call(&dotnet, &args)])
        }
        FileLanguage::D if debugged => [("dmd", "-of="), ("ldc2", "-of="), ("gdc", "-o")]
            .iter()
            .find_map(|(name, out)| Some(vec![call(&locate(name)?, &["-g".to_owned(), source.clone(), format!("{out}{output_text}")])]))
            .ok_or_else(|| missing("dmd, ldc2, gdc", "Install DMD or LDC from dlang.org.")),
        FileLanguage::D => direct(&[("rdmd", &[]), ("dmd", &["-run"]), ("ldc2", &["-run"])])
            .or_else(|| compiled(&[("gdc", &[])], &[]))
            .ok_or_else(|| missing("rdmd, dmd, ldc2, gdc", "Install DMD or LDC from dlang.org.")),
        FileLanguage::Rust => {
            // A name of our own: a file name isn't always a valid crate name.
            compiled(
                &[(
                    "rustc",
                    &["--edition", "2021", "--crate-name", "hex_run"] as &[&str],
                )],
                &[],
            )
            .ok_or_else(|| missing("rustc", "Install Rust from rustup.rs."))
        }
        FileLanguage::Go => {
            direct(&[("go", &["run"])]).ok_or_else(|| missing("go", "Install Go from go.dev."))
        }
        FileLanguage::JavaScript | FileLanguage::TypeScript => direct(&[("node", &[]), ("bun", &["run"]), ("deno", &["run"])])
            .ok_or_else(|| missing("node, bun, deno", "Install Node.js from nodejs.org.")),
    }
}

// ---------------------------------------------------------------------------------------------
// Tools: launch workflow

impl Tools {
    /// Everything F5 / Ctrl+F5 could act on right now.
    pub fn launch_configurations(
        &self,
        summary: Option<&ProjectSummary>,
        active_file: Option<&Path>,
    ) -> Vec<LaunchConfiguration> {
        configurations(summary, active_file, &self.workspace_roots)
    }

    /// The configuration id picked beside the Run button, if any.
    pub fn selected_launch(&self) -> Option<&str> {
        self.launch.selected.as_deref()
    }

    /// Picks (or, with `None`, clears) the configuration F5 and Ctrl+F5 act on. Persisting the
    /// id with the workspace is the host's.
    pub fn select_launch(&mut self, id: Option<String>) {
        self.launch.selected = id;
    }

    /// Arguments given to the program of a configuration.
    pub fn set_launch_arguments(&mut self, id: impl Into<String>, arguments: Vec<String>) {
        let id = id.into();
        if arguments.is_empty() {
            self.launch.arguments.remove(&id);
        } else {
            self.launch.arguments.insert(id, arguments);
        }
    }

    /// Points a debug adapter at an explicit executable (the `debugger_path` setting). The HIDL
    /// adapter follows the HIDL server path instead ([`Tools::hidl_binary`]).
    pub fn set_debug_adapter_path(
        &mut self,
        adapter_id: impl Into<String>,
        path: impl Into<String>,
    ) {
        let path = path.into();
        let id = adapter_id.into();
        if path.trim().is_empty() {
            self.launch.adapter_paths.remove(&id);
        } else {
            self.launch.adapter_paths.insert(id, path);
        }
    }

    /// The debuggers that the settings name, by their adapters.
    pub const fn debug_adapter_paths(&self) -> &BTreeMap<String, String> {
        &self.launch.adapter_paths
    }

    /// Whether the settings say where this adapter is.
    pub fn has_debug_adapter_path(&self, adapter_id: &str) -> bool {
        self.launch.adapter_paths.contains_key(adapter_id)
    }

    /// The configuration F5 acts on, or why there is none.
    pub fn chosen_launch(
        &self,
        summary: Option<&ProjectSummary>,
        active_file: Option<&Path>,
    ) -> Result<LaunchConfiguration, LaunchRefusal> {
        let configs = self.launch_configurations(summary, active_file);
        choose(&configs, self.launch.selected.as_deref(), active_file)
    }

    fn require_trust(&self) -> Result<(), LaunchRefusal> {
        if self.is_workspace_trusted() {
            Ok(())
        } else {
            Err(LaunchRefusal::NotTrusted)
        }
    }

    /// Standalone `.hor` scripts opened without a workspace folder (or unsaved scratchpads)
    /// execute inside the sandboxed HIDL desktop VM (`sys: None`), so they run immediately on
    /// F5 / Ctrl+F5 without blocking on workspace trust.
    fn is_sandboxed_hidl(&self, active_file: Option<&Path>) -> bool {
        let Some(file) = active_file else {
            return false;
        };
        let is_hor = file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("hor"));
        if !is_hor {
            return false;
        }
        let is_scratch = file
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == "untitled.hor" || n == "hex_scratch_run.hor");
        if is_scratch {
            return true;
        }
        self.is_outside_workspace(file)
    }

    fn is_outside_workspace(&self, file: &Path) -> bool {
        self.workspace_roots.iter().all(|root| !super::lifecycle::lies_in(file, root))
    }

    /// Whether `config` may start without workspace trust. Trust is about the code a folder brings
    /// along. One file the user opened from outside the workspace and pressed Run on is their own
    /// choice, and a `.hor` file runs in the sandboxed HIDL VM.
    pub(crate) fn runs_without_trust(&self, config: &LaunchConfiguration) -> bool {
        config.origin == LaunchOrigin::ActiveFile
            && (self.is_sandboxed_hidl(Some(&config.entry))
                || config.is_single_file() && self.is_outside_workspace(&config.entry))
    }

    /// Where HIDL resolves, the way the language server and the debug adapter will find it.
    /// File checks only.
    pub fn hidl_status(&self) -> HidlStatus {
        let configured = self
            .policy
            .command_override(HIDL_SERVER_NAME)
            .map(str::to_owned)
            .filter(|c| !c.trim().is_empty() && c.as_str() != HIDL_COMMAND);
        let binary = self.hidl_binary().or_else(|| {
            crate::modules::resolve_module_binary(crate::modules::ModuleId::Hidl, "hidl")
        });
        let source = binary.as_ref().map(|found| {
            if configured.is_some() {
                HidlSource::Configured
            } else if crate::tools::hidl::is_embedded_hidl(found)
                || sibling_of_current_exe(HIDL_COMMAND).as_ref() == Some(found)
                || found
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("modules")
            {
                HidlSource::Bundled
            } else {
                HidlSource::Path
            }
        });
        let ready = binary.is_some();
        HidlStatus {
            binary,
            source,
            configured,
            lsp_ready: ready,
            dap_ready: ready,
        }
    }

    /// The adapter of `id` with its command resolved to a file that exists.
    pub(crate) fn resolve_adapter(&self, id: &str) -> Result<DebugAdapterSpec, LaunchRefusal> {
        let mut spec = self
            .catalog
            .adapter(id)
            .cloned()
            .ok_or_else(|| LaunchRefusal::NoAdapter(id.to_owned()))?;
        let configured = self
            .launch
            .adapter_paths
            .get(&spec.id)
            .filter(|p| !p.trim().is_empty())
            .cloned();
        let located = if spec.id == HIDL_ADAPTER_ID {
            self.hidl_binary().or_else(|| {
                crate::modules::resolve_module_binary(crate::modules::ModuleId::Hidl, "hidl")
            })
        } else {
            if let Some(found) = super::debuggers::located(&spec, configured.as_deref()) {
                return Ok(found);
            }
            None
        };
        match located {
            Some(path) => {
                if spec.id == HIDL_ADAPTER_ID {
                    spec.args = crate::tools::hidl::with_embedded_prefix(&path, spec.args);
                }
                spec.command = path.to_string_lossy().into_owned();
                Ok(spec)
            }
            None => {
                let (looked_for, hint) = if spec.id == HIDL_ADAPTER_ID {
                    crate::tools::hidl::missing_hidl(self.hidl_status().configured.as_deref())
                } else if let Some(configured) = configured {
                    let hint = "That path is the one in the settings (debugger_path). Correct it, or leave it empty for the debugger that Hex finds by itself.";
                    (configured, hint.to_owned())
                } else {
                    (spec.command.clone(), spec.install_hint)
                };
                Err(LaunchRefusal::AdapterMissing {
                    id: spec.id,
                    adapter: spec.display_name,
                    looked_for,
                    hint,
                })
            }
        }
    }

    /// Plans F5 for the selected configuration (or the file on screen). Reads the disk, runs
    /// nothing, and refuses untrusted workspaces (except what [`Self::runs_without_trust`]).
    pub fn plan_debug(
        &self,
        summary: Option<&ProjectSummary>,
        active_file: Option<&Path>,
    ) -> Result<DebugPlan, LaunchRefusal> {
        self.debug_plan_of(self.chosen_launch(summary, active_file)?)
    }

    /// Plans to debug this configuration, whatever is on the screen.
    pub(crate) fn debug_plan_of(&self, config: LaunchConfiguration) -> Result<DebugPlan, LaunchRefusal> {
        if !self.runs_without_trust(&config) {
            self.require_trust()?;
        }
        self.debug_plan_for(config)
    }

    /// What `file` is debugged as, or without one what F5 would mean.
    pub(crate) fn launch_for(&self, summary: Option<&ProjectSummary>, file: Option<&Path>) -> Result<LaunchConfiguration, LaunchRefusal> {
        let selected = self.launch.selected.as_deref().filter(|_| file.is_none());
        choose(&self.launch_configurations(summary, file), selected, file)
    }

    fn debug_plan_for(&self, config: LaunchConfiguration) -> Result<DebugPlan, LaunchRefusal> {
        let adapter_id = config.adapter_id.clone().ok_or_else(|| {
            LaunchRefusal::Unsupported(format!(
                "No debug adapter is known for {} projects. Run it with Ctrl+F5 or a task instead.",
                kind_label(config.kind)
            ))
        })?;
        let mut adapter = self.resolve_adapter(&adapter_id)?;
        let arguments = self
            .launch
            .arguments
            .get(&config.id)
            .cloned()
            .unwrap_or_default();
        let folder = config.working_directory.to_string_lossy().into_owned();
        let mut notes = Vec::new();
        let options = match config.kind {
            _ if let Some(language) = config.file_language().filter(|language| language.is_built()) => {
                let program = single_file_built(language, &config.entry);
                if !program.is_file() {
                    return Err(LaunchRefusal::NotBuilt {
                        what: config.name.clone(),
                        hint: "The compiler made no program of it.".to_owned(),
                    });
                }
                let mut options = LaunchOptions::new(program.to_string_lossy(), folder);
                options.kind.clone_from(&adapter.dap_kind);
                options.rust = config.kind == ProjectKind::Cargo;
                options
            }
            ProjectKind::Hidl => {
                // `hidl debug [INPUT [DEP...]] [-- ARG...]`: preserve the embedded `"hidl"`
                // subcommand prefix when `adapter.command` points to `hex-ide.exe`.
                let mut args = vec![
                    "debug".to_owned(),
                    config.entry.to_string_lossy().into_owned(),
                ];
                if !arguments.is_empty() {
                    args.push("--".to_owned());
                    args.extend(arguments.iter().cloned());
                }
                adapter.args =
                    crate::tools::hidl::with_embedded_prefix(Path::new(&adapter.command), args);
                let mut options = LaunchOptions::new(config.entry.to_string_lossy(), folder);
                options.kind = HIDL_DAP_KIND.to_owned();
                options
            }
            ProjectKind::Python => {
                python_script(&config)?;
                let mut options = LaunchOptions::new(config.entry.to_string_lossy(), folder);
                options.kind = PYTHON.to_owned();
                if let Some(python) = self.python_of_folder(&config.entry) {
                    adapter.command = python;
                }
                notes.push("Python is debugged with debugpy; install it with `pip install debugpy` if the session ends at once.".to_owned());
                options
            }
            ProjectKind::DotNet => {
                let dll = built_dotnet(&config.entry).ok_or_else(|| LaunchRefusal::NotBuilt {
                    what: config.name.clone(),
                    hint: "Build it first (Run > Run Build Task); a project whose assembly name \
                           differs from its file name needs its .dll launched by name."
                        .to_owned(),
                })?;
                notes.push(format!("The program is {}.", dll.display()));
                let mut options = LaunchOptions::new(dll.to_string_lossy(), folder);
                options.kind = CORECLR.to_owned();
                options
            }
            ProjectKind::Cargo => {
                let name = cargo_package_name(&config.entry).ok_or_else(|| {
                    LaunchRefusal::Unsupported(format!(
                        "{} has no [package]: it is a workspace manifest. Pick one of its member crates.",
                        config.entry.display()
                    ))
                })?;
                let exe = built_cargo(&config.entry, &name).ok_or_else(|| LaunchRefusal::NotBuilt {
                        what: name.clone(),
                        hint: "Build it first (cargo build, Run > Run Build Task).".to_owned(),
                    })?;
                notes.push(format!("The program is {}.", exe.display()));
                let mut options = LaunchOptions::new(exe.to_string_lossy(), folder);
                options.kind.clone_from(&adapter.dap_kind);
                options.rust = true;
                options
            }
            ProjectKind::CMake => {
                let program = match &config.program {
                    Some(program) => program.clone(),
                    None => one_of(&config, built::cmake_programs(&config.working_directory))?,
                };
                notes.push(format!("The program is {}.", program.display()));
                let mut options = LaunchOptions::new(program.to_string_lossy(), folder);
                options.kind.clone_from(&adapter.dap_kind);
                options
            }
            ProjectKind::Dub => {
                let program = built::dub_program(&config.entry)
                    .ok_or_else(|| LaunchRefusal::Unsupported(format!("{} is a library, so there is no program to debug. Its tests run with dub test.", config.name)))?;
                if !program.is_file() {
                    return Err(LaunchRefusal::NotBuilt { what: config.name.clone(), hint: "Build it first (dub build).".to_owned() });
                }
                let mut options = LaunchOptions::new(program.to_string_lossy(), folder);
                options.kind.clone_from(&adapter.dap_kind);
                options
            }
            ProjectKind::Go => {
                // The debugger builds it itself, a file or the folder of a package.
                let program = match &config.program {
                    Some(program) => program.clone(),
                    None if config.is_single_file() => config.entry.clone(),
                    None => one_of(&config, built::go_programs(&config.working_directory))?,
                };
                let mut options = LaunchOptions::new(program.to_string_lossy(), folder);
                options.kind = DELVE.to_owned();
                options.more.push(("mode".to_owned(), "debug".into()));
                options
            }
            ProjectKind::NodeTypeScript => {
                let start = if config.is_single_file() { Some(NodeStart::File(config.entry.clone())) } else { built::node_start(&config.working_directory) };
                let mut options = LaunchOptions::new("", folder);
                options.kind = NODE.to_owned();
                match start {
                    Some(NodeStart::File(file)) => options.program = file.to_string_lossy().into_owned(),
                    Some(NodeStart::Script { manager, name }) => {
                        notes.push(format!("It is started with {manager} run {name}."));
                        options.more = vec![
                            ("program".to_owned(), serde_json::Value::Null),
                            ("runtimeExecutable".to_owned(), manager.into()),
                            ("runtimeArgs".to_owned(), vec!["run", name].into()),
                        ];
                    }
                    None => {
                        return Err(LaunchRefusal::Unsupported(format!(
                            "{} has no start or dev script and no main file. Open the file that is to be debugged and press F5 there.",
                            config.name
                        )));
                    }
                }
                options
            }
        };
        let mut options = options;
        options.arguments = arguments;
        let command_line = command_line(&adapter.command, true, &without_port(&adapter.args), cfg!(windows));
        Ok(DebugPlan {
            configuration: config,
            launch: DebugLaunchConfig {
                adapter,
                options,
                terminate_on_stop: true,
            },
            command_line,
            notes,
        })
    }

    /// Starts the planned session: the one place a debug adapter process is created. The adapter
    /// starting is not the program running; [`Tools::note_session_progress`] says that when the
    /// session reaches it.
    pub fn start_debugging(&mut self, plan: DebugPlan) -> Result<(), String> {
        let DebugPlan { configuration, launch, command_line, notes } = plan;
        let adapter = launch.adapter.display_name.clone();
        self.begin_session(&configuration.name, &adapter, &command_line, &notes, |debug| debug.launch(launch))
    }

    /// Debugs a test that is built already.
    pub fn debug_test(&mut self, name: &str, launch: DebugLaunchConfig) -> Result<(), String> {
        let adapter = launch.adapter.display_name.clone();
        let line = command_line(&launch.adapter.command, true, &without_port(&launch.adapter.args), cfg!(windows));
        self.begin_session(name, &adapter, &line, &[], |debug| debug.launch(launch))
    }

    /// Debugs a test whose host waits for a debugger. `runner` has started that.
    pub fn debug_waiting_test(&mut self, name: &str, adapter: &DebugAdapterSpec, process: u32, runner: Started) -> Result<(), String> {
        let line = command_line(&adapter.command, true, &without_port(&adapter.args), cfg!(windows));
        self.begin_session(name, &adapter.display_name, &line, &[], |debug| debug.attach_test(adapter, process, runner))
    }

    fn begin_session(
        &mut self,
        name: &str,
        adapter: &str,
        line: &str,
        notes: &[String],
        start: impl FnOnce(&mut DebugManager) -> Result<(), String>,
    ) -> Result<(), String> {
        self.output.set_active_channel(OutputChannelId::Debug);
        self.log_launch(format!("Starting {name} under {adapter}: {line}"), false);
        for note in notes {
            self.log_launch(note.clone(), false);
        }
        self.launch.announced = false;
        match start(&mut self.debug) {
            Ok(()) => {
                self.launch.pending = true;
                self.log_launch(format!("{adapter} started; waiting for it to confirm the launch of {name}."), false);
                Ok(())
            }
            Err(error) => {
                self.launch.pending = false;
                self.log_launch(format!("Could not start {adapter}: {error}"), true);
                Err(error)
            }
        }
    }

    /// Whether [`Self::restart_debugging`] has a launch that it may start again.
    pub fn can_launch_again(&self) -> bool {
        self.debug.can_launch_again() && self.require_trust().is_ok()
    }

    /// Restarts the last debug launch. Honest when there was none.
    pub fn restart_debugging(&mut self) -> Result<(), String> {
        if let Err(refusal) = self.require_trust() {
            let text = refusal.to_string();
            self.log_launch(text.clone(), true);
            return Err(text);
        }
        self.launch.announced = false;
        self.log_launch("Restarting the last debug launch.", false);
        match self.debug.restart() {
            Ok(()) => {
                self.launch.pending = true;
                Ok(())
            }
            Err(error) => {
                self.log_launch(format!("Could not restart: {error}"), true);
                Err(error)
            }
        }
    }

    /// Plans Ctrl+F5: `hidl run` for HIDL, otherwise a `run` task of `tasks.hor`, otherwise the
    /// project's own command. The terminal host runs the returned plan.
    pub fn plan_run(
        &mut self,
        summary: Option<&ProjectSummary>,
        active_file: Option<&Path>,
        powershell: bool,
    ) -> Result<RunPlan, LaunchRefusal> {
        let chosen = self.chosen_launch(summary, active_file);
        let consented = matches!(&chosen, Ok(config) if self.runs_without_trust(config));
        if !consented {
            // Without a folder there are no tasks either, so a missing target is the whole answer.
            if self.workspace_root.is_none()
                && let Err(refusal) = &chosen
            {
                return Err(refusal.clone());
            }
            self.require_trust()?;
        }

        if let Ok(config) = &chosen
            && config.kind == ProjectKind::Hidl
        {
            let binary = self.hidl_status().binary.ok_or_else(|| {
                let (looked_for, hint) =
                    crate::tools::hidl::missing_hidl(self.hidl_status().configured.as_deref());
                LaunchRefusal::AdapterMissing {
                    id: HIDL_ADAPTER_ID.to_owned(),
                    adapter: "HIDL".to_owned(),
                    looked_for,
                    hint,
                }
            })?;
            let args = crate::tools::hidl::with_embedded_prefix(&binary, {
                let mut a = vec![
                    "run".to_owned(),
                    config.entry.to_string_lossy().into_owned(),
                ];
                if let Some(extra) = self
                    .launch
                    .arguments
                    .get(&config.id)
                    .filter(|a| !a.is_empty())
                {
                    a.push("--".to_owned());
                    a.extend(extra.iter().cloned());
                }
                a
            });
            let line = command_line(&binary.to_string_lossy(), true, &args, powershell);
            return Ok(self.run_plan(config, vec![line], RunSource::Hidl, consented, powershell));
        }

        // The workspace's run task isn't about a file from outside it.
        if consented
            && let Ok(config) = &chosen
            && let Some(language) = config.file_language()
        {
            return self.single_file_plan(config, language, consented, powershell);
        }

        let active = active_file.map(Path::to_path_buf);
        match self.plan_default_task(&TaskGroup::Run, active.as_deref(), powershell) {
            Ok(Some(task)) => {
                let name = task.root_task.name.clone();
                return Ok(RunPlan {
                    configuration: chosen.ok(),
                    task,
                    source: RunSource::RunTask(name),
                    consented: false,
                });
            }
            Ok(None) => {}
            Err(error) => {
                return Err(LaunchRefusal::Unsupported(format!(
                    "Run task could not be resolved: {error}"
                )));
            }
        }

        let config = chosen?;
        if let Some(language) = config.file_language() {
            return self.single_file_plan(&config, language, consented, powershell);
        }
        let arguments = self
            .launch
            .arguments
            .get(&config.id)
            .cloned()
            .unwrap_or_default();
        let with_arguments = |mut base: Vec<String>| {
            if !arguments.is_empty() {
                base.push("--".to_owned());
                base.extend(arguments.iter().cloned());
            }
            base
        };
        let entry = config.entry.to_string_lossy().into_owned();
        let line = match config.kind {
            ProjectKind::DotNet => command_line(
                "dotnet",
                false,
                &with_arguments(vec!["run".to_owned(), "--project".to_owned(), entry]),
                powershell,
            ),
            ProjectKind::Cargo => command_line(
                "cargo",
                false,
                &with_arguments(vec!["run".to_owned(), "--manifest-path".to_owned(), entry]),
                powershell,
            ),
            ProjectKind::Dub => {
                let folder = config.working_directory.to_string_lossy().into_owned();
                command_line(
                    "dub",
                    false,
                    &with_arguments(vec!["run".to_owned(), format!("--root={folder}")]),
                    powershell,
                )
            }
            ProjectKind::Python => {
                python_script(&config)?;
                let mut args = vec![entry];
                args.extend(arguments.iter().cloned());
                command_line(&self.python_for(&config.entry), false, &args, powershell)
            }
            other => {
                return Err(LaunchRefusal::Unsupported(format!(
                    "No run command is known for {} projects. Add a run task to tasks.hor \
                     (Configure Tasks) and Ctrl+F5 runs it.",
                    kind_label(other)
                )));
            }
        };
        Ok(self.run_plan(
            &config,
            vec![line],
            RunSource::ProjectCommand,
            consented,
            powershell,
        ))
    }

    /// The Python that runs `file`: the one of the settings, that of an environment around the file, or the one of the computer.
    fn python_for(&self, file: &Path) -> String {
        let configured = self.launch.adapter_paths.get(DEBUGPY).cloned();
        let of_computer = || self.catalog.adapter(DEBUGPY).map_or_else(|| "python".to_owned(), |adapter| adapter.command.clone());
        configured.or_else(|| self.python_of_folder(file)).unwrap_or_else(of_computer)
    }

    /// The one of an environment around `file`. It comes with the folder, so only one that is trusted starts it, and the settings go
    /// first.
    fn python_of_folder(&self, file: &Path) -> Option<String> {
        if self.launch.adapter_paths.contains_key(DEBUGPY) {
            return None;
        }
        let mut around = self.workspace_roots.iter().filter(|root| file.starts_with(root) && self.policy.trusts(root));
        let environment = Environment::for_file(file, around.next()?)?;
        Some(environment.python.to_string_lossy().into_owned())
    }

    /// What builds `config` before it is debugged, `None` for what isn't built. Nothing is started here.
    pub fn debug_build(&self, config: &LaunchConfiguration) -> Result<Option<ProgramCall>, LaunchRefusal> {
        if let Some(language) = config.file_language().filter(|language| language.is_built()) {
            let file = &config.entry;
            let steps = single_file_commands(language, file, &[], true, &|name| locate_on_path(name))?;
            return Ok(steps.into_iter().next());
        }
        let entry = config.entry.to_string_lossy().into_owned();
        let (program, arguments) = match config.kind {
            ProjectKind::Cargo => ("cargo", vec!["build".to_owned(), "--manifest-path".to_owned(), entry]),
            ProjectKind::DotNet => ("dotnet", vec!["build".to_owned(), entry]),
            ProjectKind::CMake => {
                let build = built::cmake_build(&config.working_directory);
                return build.map(Some).map_err(|why| LaunchRefusal::Unsupported(format!("The build can't be prepared: {why}")));
            }
            ProjectKind::Dub => ("dub", vec!["build".to_owned(), "--build=debug".to_owned(), format!("--root={}", config.working_directory.to_string_lossy())]),
            _ => return Ok(None),
        };
        Ok(Some(ProgramCall { program: program.to_owned(), arguments }))
    }

    fn single_file_plan(
        &self,
        config: &LaunchConfiguration,
        language: FileLanguage,
        consented: bool,
        powershell: bool,
    ) -> Result<RunPlan, LaunchRefusal> {
        let arguments = self
            .launch
            .arguments
            .get(&config.id)
            .cloned()
            .unwrap_or_default();
        let locate = |name: &str| {
            // A Python picked for debugging is the one to run with as well.
            let picked = (name == "python").then(|| self.python_for(&config.entry));
            picked
                .and_then(|python| locate_on_path(&python))
                .or_else(|| locate_on_path(name))
        };
        let commands =
            single_file_commands(language, &config.entry, &arguments, false, &locate)?;
        let commands = commands.iter().map(|call| call.line(powershell)).collect();
        Ok(self.run_plan(
            config,
            commands,
            RunSource::SingleFile,
            consented,
            powershell,
        ))
    }

    /// The plan that runs `commands` one after the other in the configuration's folder.
    fn run_plan(
        &self,
        config: &LaunchConfiguration,
        commands: Vec<String>,
        source: RunSource,
        consented: bool,
        powershell: bool,
    ) -> RunPlan {
        let root = config.working_directory.clone();
        let last = commands.len().saturating_sub(1);
        let chain: Vec<HexTask> = commands
            .into_iter()
            .enumerate()
            .map(|(step, command)| HexTask {
                name: if step == last {
                    format!("Run {}", config.name)
                } else {
                    format!("Compile {}", config.name)
                },
                command,
                folder: String::new(),
                group: TaskGroup::Run,
                is_default: false,
                depends_on: String::new(),
                terminal: TaskTerminal::Panel,
                root: root.clone(),
            })
            .collect();
        let root_task = chain[last].clone();
        RunPlan {
            configuration: Some(config.clone()),
            source,
            consented,
            task: TaskPlan {
                tab_id: root_task.tab_id(),
                command_line: chain_command_line(&chain, powershell),
                chain,
                root_task,
                working_folder: root,
            },
        }
    }

    /// Writes a run plan to the Output panel (what is about to be handed to the terminal).
    pub fn note_run_plan(&mut self, plan: &RunPlan) {
        self.output.set_active_channel(OutputChannelId::Tasks);
        let how = match &plan.source {
            RunSource::Hidl => "hidl run".to_owned(),
            RunSource::RunTask(name) => format!("run task '{name}'"),
            RunSource::ProjectCommand => "the project's run command".to_owned(),
            RunSource::SingleFile => "the file's own toolchain".to_owned(),
        };
        self.output.append_line(
            OutputChannelId::Tasks,
            format!(
                "Run without debugging via {how} in {}: {}",
                plan.task.working_folder.display(),
                plan.task.command_line
            ),
            OutputStream::System,
            false,
        );
    }

    fn log_launch(&mut self, text: impl Into<String>, is_error: bool) {
        let stream = if is_error {
            OutputStream::Stderr
        } else {
            OutputStream::System
        };
        self.output
            .append_line(OutputChannelId::Debug, text, stream, is_error);
    }

    /// Called every poll. Says once that the session is truly live (the adapter answered the
    /// launch) and clears the pending flag when it ended.
    pub(crate) fn note_session_progress(&mut self) {
        if !self.launch.pending {
            return;
        }
        match self.debug.state() {
            Some(DapState::Running | DapState::Stopped) if !self.launch.announced => {
                self.launch.announced = true;
                self.log_launch("Debug session is live.", false);
            }
            Some(DapState::Ended) | None => {
                self.launch.pending = false;
            }
            _ => {}
        }
    }

    /// Whether a session was asked for and has neither gone live nor ended.
    pub fn launch_pending(&self) -> bool {
        self.launch.pending
    }

    /// Debug adapters and where they resolve right now, for the status report.
    pub fn adapter_report(&self) -> Vec<(String, Option<PathBuf>, String)> {
        self.catalog
            .adapters()
            .iter()
            .map(|a| {
                let located = self
                    .resolve_adapter(&a.id)
                    .ok()
                    .map(|s| PathBuf::from(s.command));
                (a.display_name.clone(), located, a.install_hint.clone())
            })
            .collect()
    }
}

#[cfg(test)]
mod launch_p0_tests {
    use super::*;

    #[test]
    fn the_environment_of_a_trusted_folder_runs_and_debugs_its_scripts() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path().to_path_buf();
        crate::tools::python::tests::make(&root, &[]);
        let own = Environment::of(&root).expect("its environment").python.to_string_lossy().into_owned();
        let script = root.join("src/main.py");
        let mut tools = Tools::default();
        tools.set_workspace_roots(Some(root), Vec::new());
        assert_eq!(tools.python_of_folder(&script), None, "nobody trusts what lies in the folder yet");
        assert_ne!(tools.python_for(&script), own);
        tools.trust_workspace(true);
        assert_eq!(tools.python_of_folder(&script), Some(own.clone()));
        assert_eq!(tools.python_for(&script), own);
        // The one that somebody chose goes first.
        tools.set_debug_adapter_path(DEBUGPY, "C:/other/python.exe");
        assert_eq!((tools.python_of_folder(&script), tools.python_for(&script)), (None, "C:/other/python.exe".to_owned()));
    }

    #[test]
    fn the_command_of_an_adapter_shows_no_place_for_a_port() {
        let args = |list: &[&str]| list.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>();
        assert_eq!(without_port(&args(&["--port", ADAPTER_PORT, "--quiet"])), args(&["--quiet"]));
        assert_eq!(without_port(&args(&["--listen=:{port}", "dap"])), args(&["dap"]));
        assert_eq!(without_port(&args(&["dap", ADAPTER_PORT])), args(&["dap"]));
    }

    #[test]
    fn embedded_hidl_debug_preserves_hidl_prefix() {
        let exe = Path::new("hex-ide.exe");
        let args = crate::tools::hidl::with_embedded_prefix_for(
            exe,
            exe,
            vec!["debug".to_owned(), "demo.hor".to_owned()],
        );
        assert_eq!(args, vec!["hidl", "debug", "demo.hor"]);
    }

    #[test]
    fn external_hidl_debug_does_not_add_prefix() {
        let exe = Path::new("hex-ide.exe");
        let hidl = Path::new("hidl.exe");
        let args = crate::tools::hidl::with_embedded_prefix_for(
            hidl,
            exe,
            vec!["debug".to_owned(), "demo.hor".to_owned()],
        );
        assert_eq!(args, vec!["debug", "demo.hor"]);
    }

    #[test]
    fn standalone_and_scratch_hor_bypass_trust_gate() {
        let mut tools = Tools::default();
        tools.trust_workspace(false);
        assert!(tools.is_sandboxed_hidl(Some(Path::new("demo.hor"))));
        assert!(tools.is_sandboxed_hidl(Some(Path::new("/tmp/hex_scratch_run.hor"))));
        assert!(!tools.is_sandboxed_hidl(Some(Path::new("main.rs"))));
    }

    #[test]
    fn a_wrong_path_in_the_settings_is_named() {
        let mut tools = Tools::default();
        assert!(!tools.has_debug_adapter_path("netcoredbg"));
        tools.set_debug_adapter_path("netcoredbg", "missing.exe");
        assert!(tools.has_debug_adapter_path("netcoredbg"));
        let why = tools.resolve_adapter("netcoredbg").unwrap_err().to_string();
        assert!(why.contains("missing.exe") && why.contains("debugger_path"), "{why}");
    }

    fn only(names: &'static [&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
        move |name| {
            names
                .contains(&name)
                .then(|| PathBuf::from(format!("/bin/{name}")))
        }
    }

    #[test]
    fn single_files_are_run_or_compiled_and_then_run() {
        let commands = |file: &str, tools: &'static [&'static str]| {
            let file = Path::new(file);
            let language = FileLanguage::of(file).expect("a language that runs");
            let calls = single_file_commands(language, file, &[], false, &only(tools))?;
            Ok::<Vec<_>, LaunchRefusal>(calls.iter().map(|call| call.line(false)).collect())
        };
        assert_eq!(
            commands("/w/hello.py", &["python3"]).unwrap(),
            vec!["'/bin/python3' '/w/hello.py'"]
        );
        let first = if cfg!(windows) { "python" } else { "python3" };
        assert_eq!(commands("/w/hello.py", &["python", "python3"]).unwrap(), [format!("'/bin/{first}' '/w/hello.py'")]);
        assert_eq!(commands("/w/hello.py", &["python"]).unwrap(), ["'/bin/python' '/w/hello.py'"]);
        assert_eq!(
            commands("/w/app.d", &["dmd"]).unwrap(),
            vec!["'/bin/dmd' '-run' '/w/app.d'"]
        );
        let compiled: [(&str, &'static [&'static str]); 3] = [
            ("/w/hello.c", &["clang"]),
            ("/w/hello.cpp", &["g++"]),
            ("/w/main.rs", &["rustc"]),
        ];
        for (file, tool) in compiled {
            let steps = commands(file, tool).unwrap();
            assert_eq!(steps.len(), 2, "{file}: compile, then run");
            assert!(steps[0].contains(tool[0]) && steps[0].contains(file));
            let program = single_file_program(Path::new(file), false);
            assert_eq!(steps[1], quote(&program.to_string_lossy(), false));
        }
        let rust = Path::new("/w/main.rs");
        let to_debug = single_file_commands(FileLanguage::Rust, rust, &[], true, &only(&["rustc"]));
        let to_debug = to_debug.unwrap();
        assert_eq!(to_debug.len(), 1, "the debugger runs it");
        let to_debug = to_debug[0].line(false);
        assert!(to_debug.contains("'-g'") && !to_debug.contains("hex_run_"));
        let refusal = commands("/w/hello.c", &[]).unwrap_err().to_string();
        assert!(refusal.contains("hello.c") && refusal.contains("gcc"));
    }

    #[test]
    fn a_file_outside_the_workspace_needs_no_trust_and_one_inside_does() {
        let mut tools = Tools::default();
        tools.trust_workspace(false);
        let outside = Path::new("/elsewhere/hello.py");
        let config = tools.chosen_launch(None, Some(outside)).unwrap();
        assert!(config.is_single_file() && tools.runs_without_trust(&config));

        // As the app does it, a window can have several roots.
        tools.set_workspace_roots(Some(PathBuf::from("/elsewhere")), Vec::new());
        assert!(!tools.runs_without_trust(&config));
        assert_eq!(
            tools.plan_debug(None, Some(outside)).unwrap_err(),
            LaunchRefusal::NotTrusted
        );
    }

    #[test]
    fn a_source_file_of_a_project_runs_through_the_project() {
        let mut summary = ProjectSummary::default();
        summary
            .debug_targets
            .push(crate::tools::catalog::DiscoveredTarget {
                name: "app".to_owned(),
                kind: ProjectKind::Cargo,
                adapter_id: Some("lldb-dap".to_owned()),
                manifest_path: PathBuf::from("/w/app/Cargo.toml"),
                working_directory: PathBuf::from("/w/app"),
                program_hint: None,
            });
        let tools = Tools::default();
        let inside = tools
            .chosen_launch(Some(&summary), Some(Path::new("/w/app/src/main.rs")))
            .unwrap();
        assert_eq!(inside.entry, Path::new("/w/app/Cargo.toml"));
        let beside = tools
            .chosen_launch(Some(&summary), Some(Path::new("/w/hello.rs")))
            .unwrap();
        assert!(beside.is_single_file());
    }
}
