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
use std::sync::PoisonError;

use horizon_tooling::{ADAPTER_LISTENS, ADAPTER_PORT};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use super::browser::{Page, WEBVIEW2_ARGUMENTS};
use super::java::Prepared;
use super::page_server::Served;
use super::stacks::Shows;
use horizon_tooling::dap_session::{CORECLR, DELVE, JAVA, LaunchOptions, NODE, PYTHON};

use crate::tools::built::{self, NodeStart};
use crate::tools::catalog::{DebugAdapterSpec, DiscoveredTarget, Does, ProjectKind, ProjectSummary, locate_on_path};
use crate::tools::debug::{DebugLaunchConfig, DebugManager};
use crate::tools::hidl::{
    HIDL_ADAPTER_ID, HIDL_COMMAND, HIDL_DAP_KIND, HIDL_PROJECT_FILE, HIDL_SERVER_NAME,
    package_manifest_above, sibling_of_current_exe,
};
use crate::tools::languages::DEBUGPY;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::programs::Started;
use crate::tools::project_commands::{self, Programs, call_of};
use crate::tools::tasks::{HexTask, TaskGroup, TaskPlan, TaskTerminal, chain_command_line};
use crate::tools::stacks::{self, Stack};
use crate::tools::{DapState, Tools, arguments as typed, cargo, dotnet, targets, wanted};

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
    /// Whether it is run, or only tested or built.
    pub does: Does,
    /// The name of the program in Cargo, or the framework in .NET where a project has several.
    pub which: Option<String>,
    /// The one of its project that starts when nobody says which.
    pub is_default: bool,
    /// What the project is built with.
    pub stack: Option<&'static Stack>,
    /// Programs that start with this one, such as the server that a page asks.
    pub beside: Vec<LaunchConfiguration>,
}

impl LaunchConfiguration {
    /// What was found in the workspace.
    #[must_use]
    pub fn of_target(target: &DiscoveredTarget) -> Self {
        // One of several programs has its name in the id too.
        let which = target.which.clone().or_else(|| target.program_hint.as_ref().map(|_| target.name.clone()));
        let which = which.map(|which| format!("#{which}")).unwrap_or_default();
        Self {
            id: format!("{}:{}{which}", kind_label(target.kind), target.manifest_path.display()),
            name: target.name.clone(),
            kind: target.kind,
            adapter_id: target.adapter_id.clone(),
            entry: target.manifest_path.clone(),
            working_directory: target.working_directory.clone(),
            origin: LaunchOrigin::Workspace,
            program: target.program_hint.clone(),
            does: target.does,
            which: target.which.clone(),
            is_default: target.is_default,
            stack: target.stack.as_deref().and_then(stacks::stack),
            beside: Vec::new(),
        }
    }

    /// All programs of it, the one that the others start with at the end.
    pub fn parts(&self) -> impl Iterator<Item = &Self> {
        self.beside.iter().chain([self])
    }

    /// Its name for a menu, with what is done to it unless it is run.
    #[must_use]
    pub fn title(&self) -> String {
        match self.does {
            Does::Run => self.name.clone(),
            Does::Test => format!("{} (tests)", self.name),
            Does::Build => format!("{} (library)", self.name),
        }
    }

    /// `"name  (kind, relative/path)"` for lists.
    pub fn label(&self, root: Option<&Path>) -> String {
        format!("{}  ({})", self.name, self.says(root))
    }

    /// What it is and where, like `HIDL, game/project.hor`.
    pub fn says(&self, root: Option<&Path>) -> String {
        if !self.beside.is_empty() {
            let parts = [self].into_iter().chain(&self.beside);
            let mut names: Vec<&str> = parts.filter_map(|part| part.stack).map(|stack| stack.name.as_str()).collect();
            // The halves of Tauri have one name.
            names.dedup();
            return names.join(" and ");
        }
        let shown = root
            .and_then(|r| self.entry.strip_prefix(r).ok())
            .unwrap_or(self.entry.as_path());
        let kind = self
            .file_language()
            .map_or_else(|| self.stack.map_or(kind_label(self.kind), |stack| stack.name.as_str()), FileLanguage::label);
        let what = match self.does {
            Does::Run => "",
            Does::Test => " tests",
            Does::Build => " library",
        };
        format!("{kind}{what}, {}", shown.display())
    }

    /// Whether it is a page with the program that shows it, which one script starts and the debugger one by one.
    #[must_use]
    fn is_opened(&self) -> bool {
        !self.beside.is_empty() && self.stack.is_some_and(|stack| stack.opens.is_some())
    }

    /// Whether it is a page that Hex serves itself.
    #[must_use]
    pub fn is_served(&self) -> bool {
        self.stack.is_some_and(|stack| stack.is_served)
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
        ProjectKind::Java => "Java",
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
                "Can't run: this folder isn't trusted. Use Trust and Run (tools.trust_workspace) to trust it and start."
            ),
            Self::NoTarget => write!(
                f,
                "Nothing to run. Open a file that Hex can run (HIDL, Python, C, C++, C#, D, Go, JavaScript, Rust) or a folder with a project (.csproj, Cargo.toml, project.hor)."
            ),
            Self::Ambiguous(names) => write!(
                f,
                "Several launch configurations available. Choose one with Select Launch Configuration (run.select_target): {}",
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
                "Debug adapter '{adapter}' not found (searched for '{looked_for}'). {hint}"
            ),
            Self::NotBuilt { what, hint } => {
                write!(f, "No build output of {what} to debug. {hint}")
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
    /// Where the last build of a configuration put its program, as Cargo or MSBuild said it.
    built: BTreeMap<String, PathBuf>,
    /// How the program of a configuration in Java is started, as the language server said it after the last build.
    prepared: BTreeMap<String, Prepared>,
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
    if let Some(mut config) = active_file.and_then(|file| active_file_configuration(file, roots)) {
        // A file of an application in Python isn't run by itself unless it is written for that, like a script for its database.
        let of_application = config.kind == ProjectKind::Python
            && summary.is_some_and(|summary| summary.debug_targets.iter().any(|target| target.kind == ProjectKind::Python && target.stack.is_some() && config.entry.starts_with(&target.working_directory)))
            && !std::fs::read_to_string(&config.entry).is_ok_and(|text| text.contains("__main__"));
        config.is_default = !of_application && config.is_default;
        // A source file of a project in the workspace is run through that project. Scripts are run
        // by themselves either way.
        let of_a_project = !matches!(config.kind, ProjectKind::Python | ProjectKind::Hidl)
            && summary.is_some_and(|summary| {
                summary.debug_targets.iter().any(|target| {
                    // A project that lies too deep to be found is another one than the one around it.
                    let is_file = FileLanguage::of(&config.entry).is_some();
                    target.kind == config.kind
                        && (target.manifest_path == config.entry || is_file && config.entry.starts_with(&target.working_directory))
                })
            });
        // A page of a project is shown by its server.
        let is_shown = config.is_served() && summary.is_some_and(|summary| !summary.node_packages.is_empty() || summary.debug_targets.iter().any(|target| target.does == Does::Run && !targets::is_page(target)));
        if !of_a_project && !is_shown {
            found.push(config);
        }
    }
    if let Some(summary) = summary {
        for target in &summary.debug_targets {
            let config = LaunchConfiguration::of_target(target);
            match found.iter_mut().find(|known| known.id == config.id) {
                // The file in front is where the application begins.
                Some(known) if config.stack.is_some() && known.kind == ProjectKind::Python => *known = config,
                Some(_) => {}
                None => found.push(config),
            }
        }
    }
    found.extend(opened(&found));
    found.extend(together(&found));
    found
}

/// Pages with the program that shows each in its window. One F5 starts both.
fn opened(all: &[LaunchConfiguration]) -> Vec<LaunchConfiguration> {
    let with_window = |page: &LaunchConfiguration| {
        let opens = page.stack?.opens.as_ref()?;
        let shows = |one: &&LaunchConfiguration| one.does == Does::Run && one.stack.is_some_and(|stack| stack.id == *opens) && one.working_directory.starts_with(&page.working_directory);
        let window = all.iter().find(shows)?;
        Some(LaunchConfiguration { id: format!("{TOGETHER}{}+{}", page.id, window.id), is_default: true, beside: vec![window.clone()], ..page.clone() })
    };
    all.iter().filter_map(with_window).collect()
}

/// The page of a workspace with the servers beside it, which one F5 starts. With a single server that is what is meant.
fn together(all: &[LaunchConfiguration]) -> Option<LaunchConfiguration> {
    const MOST: usize = 4;
    let shows = |what: Shows| {
        let of_it = move |config: &&LaunchConfiguration| config.does == Does::Run && config.adapter_id.is_some() && config.stack.is_some_and(|stack| stack.shows == what);
        all.iter().filter(of_it).cloned().collect::<Vec<_>>()
    };
    let (pages, servers) = (shows(Shows::Page), shows(Shows::Server));
    let [page] = &pages[..] else { return None };
    if servers.is_empty() || servers.len() > MOST {
        return None;
    }
    let parts = || [page].into_iter().chain(&servers);
    Some(LaunchConfiguration {
        id: format!("{TOGETHER}{}", parts().map(|part| part.id.as_str()).collect::<Vec<_>>().join("+")),
        name: parts().map(|part| part.name.as_str()).collect::<Vec<_>>().join(" + "),
        is_default: servers.len() == 1,
        beside: servers.clone(),
        ..page.clone()
    })
}

const TOGETHER: &str = "together:";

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
                        .is_some_and(|e| e.eq_ignore_ascii_case("csproj") || e.eq_ignore_ascii_case("fsproj"))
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
                does: Does::Run,
                which: None,
                is_default: true,
                stack: None,
                beside: Vec::new(),
            })
        }
        "html" | "htm" => {
            // From the root of the workspace if that is a page, as its files name each other from there.
            let root = roots.iter().find(|root| file.starts_with(root) && root.join("index.html").is_file());
            let mut config = LaunchConfiguration::of_target(&targets::page(file, root.unwrap_or(&folder)));
            config.origin = LaunchOrigin::ActiveFile;
            Some(config)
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
                does: Does::Run,
                which: None,
                is_default: true,
                stack: None,
                beside: Vec::new(),
            })
        }
        _ => {
            let language = FileLanguage::of(file)?;
            let kind = language.project_kind();
            let (entry, name, prefix) = match project_manifest_above(file, kind) {
                Some(manifest) if matches!(kind, ProjectKind::Cargo | ProjectKind::DotNet) => {
                    let found = if kind == ProjectKind::Cargo { targets::of_cargo(&manifest) } else { targets::of_dotnet(&manifest) };
                    let configs: Vec<LaunchConfiguration> = found.iter().map(LaunchConfiguration::of_target).collect();
                    let one = the_one(&configs.iter().collect::<Vec<_>>(), Some(file)).or_else(|| configs.first())?.clone();
                    return Some(LaunchConfiguration { origin: LaunchOrigin::ActiveFile, ..one });
                }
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
                does: Does::Run,
                which: None,
                is_default: true,
                stack: None,
                beside: Vec::new(),
            })
        }
    }
}

/// The one that is meant of some configurations: the only one, the one that `file` belongs to, or the one that is the default.
fn the_one<'a>(among: &[&'a LaunchConfiguration], file: Option<&Path>) -> Option<&'a LaunchConfiguration> {
    if let [only] = among {
        return Some(*only);
    }
    let of_file = |one: &&&LaunchConfiguration| file.is_some_and(|file| targets::belongs_to(one.kind, &one.working_directory, one.which.as_deref(), one.program.as_ref(), file));
    if let Some(found) = among.iter().find(of_file) {
        return Some(*found);
    }
    let mut defaults: Vec<&LaunchConfiguration> = among.iter().copied().filter(|one| one.is_default).collect();
    // The program in the folder of a workspace goes before its helpers further down.
    if let Some(top) = defaults.iter().copied().find(|top| defaults.iter().all(|other| *other == *top || other.working_directory != top.working_directory && other.working_directory.starts_with(&top.working_directory))) {
        defaults = vec![top];
    }
    match defaults[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// Picks the configuration F5 acts on: the one chosen, else the file on screen's own, else the program of the project over it, else
/// the program of the workspace. A library or tests are only meant where there is no program.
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
    let own = configs.iter().find(|c| c.origin == LaunchOrigin::ActiveFile);
    let is_part = |config: &LaunchConfiguration| config.is_single_file() && !config.is_default;
    if let Some(own) = own.filter(|own| own.does == Does::Run && !is_part(own)) {
        return Ok(own.clone());
    }
    let over = |among: &[&LaunchConfiguration]| -> Vec<LaunchConfiguration> {
        let Some(file) = active_file else { return Vec::new() };
        let around = among.iter().filter(|c| file.starts_with(&c.working_directory));
        let deepest = around.clone().map(|c| c.working_directory.components().count()).max();
        around.filter(|c| Some(c.working_directory.components().count()) == deepest).map(|&c| c.clone()).collect()
    };
    for does in [&[Does::Run][..], &[Does::Test, Does::Build]] {
        let among: Vec<&LaunchConfiguration> = configs.iter().filter(|c| does.contains(&c.does) && !is_part(c)).collect();
        if among.is_empty() {
            continue;
        }
        let around = over(&among);
        // A page and its server belong together, whichever of them is on screen.
        if let Some(all) = among.iter().find(|one| one.is_default && !one.beside.is_empty())
            && (around.is_empty() || around.iter().any(|one| one.id == all.id || all.beside.contains(one)))
        {
            return Ok((*all).clone());
        }
        if let Some(found) = the_one(&around.iter().collect::<Vec<_>>(), active_file) {
            return Ok(found.clone());
        }
        if !around.is_empty() {
            return Err(LaunchRefusal::Ambiguous(around.iter().map(|c| c.name.clone()).collect()));
        }
        if let Some(found) = the_one(&among, None) {
            return Ok(found.clone());
        }
        // The tests of a workspace of libraries say more than one of its builds.
        let tests: Vec<&LaunchConfiguration> = among.iter().copied().filter(|c| c.does == Does::Test).collect();
        if let [only] = tests[..] {
            return Ok(only.clone());
        }
        return Err(LaunchRefusal::Ambiguous(among.iter().map(|c| c.name.clone()).collect()));
    }
    Err(LaunchRefusal::NoTarget)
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
            "{} is a project file, not a script. Open the .py file to run or debug, then press F5 or Ctrl+F5.",
            config.entry.display()
        )))
    }
}

/// What would end the path of an address or stand for something else in it.
const NOT_IN_A_PATH: &AsciiSet = &CONTROLS.add(b' ').add(b'#').add(b'?').add(b'%').add(b'"').add(b'<').add(b'>');

/// A port that nothing listens on at the moment.
pub fn free_port() -> Option<u16> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).ok()?;
    Some(listener.local_addr().ok()?.port())
}

// ---------------------------------------------------------------------------------------------
// Built programs

/// What says where the build of `config` has put its program, `None` for what is found without asking. It is meant for the moment
/// after a build, when it only takes a moment itself.
#[must_use]
pub fn asks_where(config: &LaunchConfiguration) -> Option<ProgramCall> {
    if config.is_single_file() || config.does != Does::Run {
        return None;
    }
    match config.kind {
        ProjectKind::Cargo => cargo::build_that_says_where(&config.entry, config.which.as_deref()),
        ProjectKind::DotNet => Some(dotnet::asks_where(&config.entry, config.which.as_deref())),
        _ => None,
    }
}

/// The path in the answer to [`asks_where`].
#[must_use]
pub fn said_where(config: &LaunchConfiguration, answer: &str) -> Option<PathBuf> {
    match config.kind {
        ProjectKind::Cargo => cargo::built_in(answer, &config.entry, config.which.as_deref()?),
        ProjectKind::DotNet => dotnet::said_where(answer),
        _ => None,
    }
}

/// The program that is meant of those that a project has: the only one, or the one called like the project.
fn one_of(config: &LaunchConfiguration, mut programs: Vec<(String, PathBuf)>) -> Result<PathBuf, LaunchRefusal> {
    let at = programs.iter().position(|(name, _)| *name == config.name).or((programs.len() == 1).then_some(0));
    match at {
        Some(at) => Ok(programs.swap_remove(at).1),
        None if programs.is_empty() => Err(LaunchRefusal::NotBuilt {
            what: config.name.clone(),
            hint: "Build it first, or check that the project has an executable.".to_owned(),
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
    for arg in args.iter().filter(|arg| !arg.starts_with(ADAPTER_LISTENS)) {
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
    /// The line as somebody would type it, with quotes only where a shell needs them.
    #[must_use]
    pub fn plain_line(&self, powershell: bool) -> String {
        let is_plain = |word: &str| {
            let letters = word.chars().all(|c| c.is_alphanumeric() || "_./\\:=+-".contains(c));
            // PowerShell takes such an option apart, and only its own shell has a backslash that is nothing special.
            letters && !word.is_empty() && (powershell || !word.contains('\\')) && !(powershell && word.starts_with('-') && word.contains(['.', ':']))
        };
        let program = if is_plain(&self.program) { self.program.clone() } else { command_line(&self.program, true, &[], powershell) };
        let arguments = self.arguments.iter().map(|word| if is_plain(word) { word.clone() } else { quote(word, powershell) });
        std::iter::once(program).chain(arguments).collect::<Vec<_>>().join(" ")
    }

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
            "Can't run {}: no {} toolchain found (searched for {looked_for}). {install}",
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
            let install = "Running a single .cs file requires the .NET 10 SDK or later.";
            let dotnet = locate("dotnet").ok_or_else(|| missing("dotnet", install))?;
            let major = |v: &String| v.split('.').next().and_then(|n| n.parse::<u32>().ok());
            if let Some(sdks) = wanted::installed_sdks(&dotnet)
                && !sdks.iter().filter_map(major).any(|major| major >= 10)
            {
                return Err(LaunchRefusal::Unsupported(format!(
                    "{install} Installed: {}. Update the SDK, or open the folder of the .csproj instead.",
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

    /// Arguments given to the program of a configuration. None at all is a choice too, so nobody is asked again.
    pub fn set_launch_arguments(&mut self, id: impl Into<String>, arguments: Vec<String>) {
        self.launch.arguments.insert(id.into(), arguments);
    }

    /// What was chosen for the programs of the open folder, by the ids of their configurations.
    pub const fn launch_arguments(&self) -> &BTreeMap<String, Vec<String>> {
        &self.launch.arguments
    }

    /// Puts what was kept of a project in the place of what there is.
    pub fn take_launch_arguments(&mut self, arguments: BTreeMap<String, Vec<String>>) {
        self.launch.arguments = arguments;
    }

    /// Whether the program does little without arguments and nobody has said which it gets.
    pub fn wants_arguments(&self, config: &LaunchConfiguration) -> bool {
        config.does == Does::Run && config.stack.is_some_and(|stack| stack.asks_arguments) && !self.launch.arguments.contains_key(&config.id)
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
        self.resolve_adapter_for(id, self.workspace_root().unwrap_or(Path::new("")))
    }

    /// The same for what lies at `place`, as the debugger of Python is a part of the Python that runs it.
    fn resolve_adapter_for(&self, id: &str, place: &Path) -> Result<DebugAdapterSpec, LaunchRefusal> {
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
            if spec.id == DEBUGPY {
                spec.command = self.python_for(place).program;
            }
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
                    let hint = "The path is set in the settings (debugger_path). Correct it, or leave it empty to use the debugger that Hex finds.";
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
        self.debug_plan_for(config, None)
    }

    /// The same with other arguments than those that are kept for it, unless there are none.
    pub(crate) fn debug_plan_with(&self, config: LaunchConfiguration, arguments: Vec<String>) -> Result<DebugPlan, LaunchRefusal> {
        if !self.runs_without_trust(&config) {
            self.require_trust()?;
        }
        self.debug_plan_for(config, Some(arguments).filter(|given| !given.is_empty()))
    }

    /// What `file` is debugged as, or without one what F5 would mean.
    pub(crate) fn launch_for(&self, summary: Option<&ProjectSummary>, file: Option<&Path>) -> Result<LaunchConfiguration, LaunchRefusal> {
        let selected = self.launch.selected.as_deref().filter(|_| file.is_none());
        choose(&self.launch_configurations(summary, file), selected, file)
    }

    fn debug_plan_for(&self, config: LaunchConfiguration, given: Option<Vec<String>>) -> Result<DebugPlan, LaunchRefusal> {
        let adapter_id = config.adapter_id.clone().ok_or_else(|| {
            LaunchRefusal::Unsupported(format!(
                "No debug adapter available for {} projects. Use Ctrl+F5 or a task instead.",
                kind_label(config.kind)
            ))
        })?;
        let mut adapter = self.resolve_adapter_for(&adapter_id, &config.entry)?;
        let mut arguments = given.or_else(|| self.launch.arguments.get(&config.id).cloned()).unwrap_or_default();
        let folder = config.working_directory.to_string_lossy().into_owned();
        let mut notes = Vec::new();
        let options = match config.kind {
            _ if let Some(language) = config.file_language().filter(|language| language.is_built()) => {
                let program = single_file_built(language, &config.entry);
                if !program.is_file() {
                    return Err(LaunchRefusal::NotBuilt {
                        what: config.name.clone(),
                        hint: "The compiler didn't produce an executable.".to_owned(),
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
                if let Some((stack, begin)) = config.stack.filter(|stack| !stack.debug.is_empty()).and_then(|stack| Some((stack, stack.begin(&config.working_directory)?))) {
                    let mut words = stack.fill(&stack.debug, Some(&begin), "").into_iter().peekable();
                    if words.next_if(|word| word == "-m").is_some() {
                        options.more = vec![("program".to_owned(), serde_json::Value::Null), ("module".to_owned(), words.next().into())];
                    } else {
                        options.program = config.working_directory.join(words.next().unwrap_or_default()).to_string_lossy().into_owned();
                    }
                    arguments = words.chain(arguments).collect();
                }
                notes.push("Python debugging requires debugpy. If the session ends immediately, run `pip install debugpy`.".to_owned());
                options
            }
            ProjectKind::DotNet => {
                let dll = self.built_program(&config)?;
                notes.push(format!("Program: {}", dll.display()));
                let mut options = LaunchOptions::new(dll.to_string_lossy(), folder);
                options.kind = CORECLR.to_owned();
                if let Some(profile) = dotnet::profile(&config.working_directory) {
                    if arguments.is_empty() {
                        arguments = typed::split(&profile.arguments);
                    }
                    options.environment = profile.environment;
                }
                options
            }
            ProjectKind::Cargo => {
                let exe = self.built_program(&config)?;
                notes.push(format!("Program: {}", exe.display()));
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
                notes.push(format!("Program: {}", program.display()));
                let mut options = LaunchOptions::new(program.to_string_lossy(), folder);
                options.kind.clone_from(&adapter.dap_kind);
                options
            }
            ProjectKind::Dub => {
                let program = built::dub_program(&config.entry)
                    .ok_or_else(|| LaunchRefusal::Unsupported(format!("{} is a library and has no program to debug. Run its tests with dub test.", config.name)))?;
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
            ProjectKind::Java => {
                let prepared = self.launch.prepared.get(&config.id);
                let prepared = prepared.ok_or_else(|| LaunchRefusal::NotBuilt { what: config.name.clone(), hint: "The Java language server builds it when debugging starts.".to_owned() })?;
                notes.push(format!("Program: {}", prepared.class));
                adapter.args = vec![format!("{ADAPTER_LISTENS}{}", prepared.port)];
                let mut options = LaunchOptions::new("", folder);
                options.kind = JAVA.to_owned();
                options.more = prepared.launch(&arguments);
                options
            }
            ProjectKind::NodeTypeScript if config.is_served() => {
                let mut options = LaunchOptions::new("", folder);
                options.kind = NODE.to_owned();
                options
            }
            ProjectKind::NodeTypeScript => {
                let start = match () {
                    () if config.is_single_file() => Some(NodeStart::File(config.entry.clone())),
                    () if config.is_opened() => built::page_start(&config.working_directory),
                    () => built::node_start(&config.working_directory),
                };
                let mut options = LaunchOptions::new("", folder);
                options.kind = NODE.to_owned();
                match start {
                    Some(NodeStart::File(file)) => options.program = file.to_string_lossy().into_owned(),
                    Some(NodeStart::Script { manager, name, arguments }) => {
                        let words = [&["run", name], &arguments[..]].concat();
                        notes.push(format!("Start command: {manager} {}.", words.join(" ")));
                        options.more = vec![
                            ("program".to_owned(), serde_json::Value::Null),
                            ("runtimeExecutable".to_owned(), manager.into()),
                            ("runtimeArgs".to_owned(), words.into()),
                        ];
                    }
                    None => {
                        return Err(LaunchRefusal::Unsupported(format!(
                            "{} has no start or dev script and no main file. Open the file to debug and press F5.",
                            config.name
                        )));
                    }
                }
                options
            }
        };
        let node = config.stack.filter(|_| config.kind == ProjectKind::NodeTypeScript);
        let shows = node.and_then(|stack| match (stack.shows, &stack.window_port) {
            (Shows::Page, _) => Some(None),
            (_, Some(flag)) => free_port().map(|port| Some((port, flag.replace("{port}", &port.to_string())))),
            _ => None,
        });
        let mut page = shows.map(|window| {
            let (port, flag) = window.unzip();
            arguments.extend(flag);
            Page { root: config.working_directory.clone(), profile: None, port, url: None }
        });
        // Between a script of npm and what its program gets.
        let runner = options.more.iter().find(|(name, _)| name == "runtimeExecutable").and_then(|(_, runner)| runner.as_str());
        if let Some(separator) = runner.filter(|_| !arguments.is_empty()).and_then(|runner| project_commands::separator(config.kind, runner)) {
            arguments.insert(0, separator.to_owned());
        }
        let mut plans = config.beside.iter().map(|one| self.debug_plan_for(one.clone(), None)).collect::<Result<Vec<_>, _>>()?;
        let window = plans.iter_mut().find(|plan| config.is_opened() && cfg!(windows) && plan.configuration.stack.is_some_and(|stack| stack.is_webview2));
        if let Some((window, port)) = window.zip(free_port()) {
            window.launch.options.environment.push((WEBVIEW2_ARGUMENTS.to_owned(), format!("--remote-debugging-port={port}")));
            page = Some(Page { root: config.working_directory.clone(), profile: None, port: Some(port), url: None });
        }
        if let Some(page) = page.as_mut().filter(|_| config.is_served()) {
            let url = self.serve_page(&config).map_err(LaunchRefusal::Unsupported)?;
            notes.push(format!("Hex serves the page at {url}"));
            page.url = Some(url);
        }
        for plan in &plans {
            notes.push(format!("With {}: {}", plan.configuration.name, plan.command_line));
            notes.extend(plan.notes.iter().cloned());
        }
        let beside = plans.into_iter().map(|plan| (plan.configuration.name, plan.launch)).collect();
        let mut options = options;
        options.arguments = arguments;
        let command_line = command_line(&adapter.command, true, &without_port(&adapter.args), cfg!(windows));
        Ok(DebugPlan {
            configuration: config,
            launch: DebugLaunchConfig {
                adapter,
                options,
                terminate_on_stop: true,
                page,
                beside,
            },
            command_line,
            notes,
        })
    }

    /// Serves the page of `config` until [`stop_pages`](Self::stop_pages), and says where.
    pub fn serve_page(&self, config: &LaunchConfiguration) -> Result<String, String> {
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = &config.working_directory;
        if !pages.contains_key(folder) {
            let served = Served::new(folder, true).map_err(|why| format!("Can't serve {}: {why}", folder.display()))?;
            pages.insert(folder.clone(), served);
        }
        let file = config.entry.strip_prefix(folder).map(|file| file.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        let file = if file == "index.html" { String::new() } else { utf8_percent_encode(&file, NOT_IN_A_PATH).to_string() };
        Ok(format!("{}{file}", pages[folder].address))
    }

    /// Where the pages are that Hex serves.
    #[must_use]
    pub fn page_addresses(&self) -> Vec<String> {
        self.pages.lock().unwrap_or_else(PoisonError::into_inner).values().map(|page| page.address.clone()).collect()
    }

    /// Whether there was one to stop.
    pub fn stop_pages(&mut self) -> bool {
        !std::mem::take(self.pages.get_mut().unwrap_or_else(PoisonError::into_inner)).is_empty()
    }

    /// What Ctrl+F5 starts beside the program of `config`, each in a tab of its own.
    pub fn plans_beside(&self, config: &LaunchConfiguration, powershell: bool) -> Result<Vec<RunPlan>, LaunchRefusal> {
        let beside: &[_] = if config.is_opened() { &[] } else { &config.beside };
        beside.iter().map(|one| self.project_plan(one, false, powershell)).collect()
    }

    /// The program of `config` where its last build has put it. A build that Hex didn't make is asked for by building again, which
    /// takes a moment when nothing changed.
    fn built_program(&self, config: &LaunchConfiguration) -> Result<PathBuf, LaunchRefusal> {
        let not_built = |hint: String| LaunchRefusal::NotBuilt { what: config.name.clone(), hint };
        let place = self.launch.built.get(&config.id).ok_or_else(|| not_built("Build the project first (Run > Run Build Task).".to_owned()))?;
        if place.is_file() { Ok(place.clone()) } else { Err(not_built(format!("{} doesn't exist. Build the project again.", place.display()))) }
    }

    /// Keeps where the last build of a configuration has put its program.
    pub fn note_built(&mut self, config: &LaunchConfiguration, place: PathBuf) {
        self.launch.built.insert(config.id.clone(), place);
    }

    /// Keeps what the language server said about a program in Java. It counts until the next build.
    pub fn note_prepared(&mut self, config: &LaunchConfiguration, prepared: Prepared) {
        self.launch.prepared.insert(config.id.clone(), prepared);
    }

    /// Whether it is known where the last build of a configuration has put its program.
    #[must_use]
    pub fn knows_built(&self, config: &LaunchConfiguration) -> bool {
        self.launch.built.contains_key(&config.id)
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

    /// Debugs a test that listens for its debugger, as `launch` says. `runner` has started it.
    pub fn debug_listening_test(&mut self, name: &str, launch: DebugLaunchConfig, runner: Started) -> Result<(), String> {
        let adapter = launch.adapter.display_name.clone();
        let line = command_line(&launch.adapter.command, true, &without_port(&launch.adapter.args), cfg!(windows));
        self.begin_session(name, &adapter, &line, &[], |debug| debug.launch_waiting(launch, runner))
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
        self.log_launch(format!("Starting {name} with {adapter}: {line}"), false);
        for note in notes {
            self.log_launch(note.clone(), false);
        }
        self.launch.announced = false;
        match start(&mut self.debug) {
            Ok(()) => {
                self.launch.pending = true;
                self.log_launch(format!("{adapter} started, waiting for the launch of {name}"), false);
                Ok(())
            }
            Err(error) => {
                self.launch.pending = false;
                self.log_launch(format!("Can't start {adapter}: {error}"), true);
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
        self.log_launch("Restarting the last debug session", false);
        match self.debug.restart() {
            Ok(()) => {
                self.launch.pending = true;
                Ok(())
            }
            Err(error) => {
                self.log_launch(format!("Can't restart: {error}"), true);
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
        // Of several run tasks none is meant unless one is the default one.
        let own = self.refresh_tasks(active.as_deref(), None);
        let is_clear = own.iter().any(|task| task.group == TaskGroup::Run && task.is_default) || own.iter().filter(|task| task.group == TaskGroup::Run).count() == 1;
        let planned = if is_clear { self.plan_default_task(&TaskGroup::Run, active.as_deref(), powershell) } else { Ok(None) };
        match planned {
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
                    "Can't resolve the run task: {error}"
                )));
            }
        }

        let config = chosen?;
        if let Some(language) = config.file_language() {
            return self.single_file_plan(&config, language, consented, powershell);
        }
        self.project_plan(&config, consented, powershell)
    }

    /// The own command of a project.
    fn project_plan(&self, config: &LaunchConfiguration, consented: bool, powershell: bool) -> Result<RunPlan, LaunchRefusal> {
        let arguments = self
            .launch
            .arguments
            .get(&config.id)
            .cloned()
            .unwrap_or_default();
        if config.kind == ProjectKind::Python && config.does == Does::Run {
            python_script(config)?;
        }
        let python = |place: &Path| self.python_for(place).program;
        let programs = Programs { python: &python, ..Programs::by_name() };
        let mut call = call_of(config, &programs).ok_or_else(|| match config.kind {
            ProjectKind::CMake => LaunchRefusal::NotBuilt {
                what: config.name.clone(),
                hint: "Build the project first (Run > Run Build Task).".to_owned(),
            },
            _ => LaunchRefusal::Unsupported(format!("{} has nothing to run. Add a run task to tasks.hor (Configure Tasks), then press Ctrl+F5.", config.name)),
        })?;
        if config.does == Does::Run && !arguments.is_empty() {
            call.arguments.extend(project_commands::separator(config.kind, &call.program).map(str::to_owned));
            call.arguments.extend(arguments);
        }
        let line = call.plain_line(powershell);
        Ok(self.run_plan(
            config,
            vec![line],
            RunSource::ProjectCommand,
            consented,
            powershell,
        ))
    }

    /// What builds `config` before it is debugged, `None` for what isn't built. Nothing is started here.
    pub fn debug_build(&self, config: &LaunchConfiguration) -> Result<Option<ProgramCall>, LaunchRefusal> {
        if let Some(language) = config.file_language().filter(|language| language.is_built()) {
            let file = &config.entry;
            let steps = single_file_commands(language, file, &[], true, &|name| locate_on_path(name))?;
            return Ok(steps.into_iter().next());
        }
        if config.does != Does::Run {
            return Ok(None);
        }
        let entry = config.entry.to_string_lossy().into_owned();
        let (program, arguments) = match config.kind {
            ProjectKind::Cargo => {
                let manifest = cargo::Manifest::read(&config.entry);
                let program = manifest.as_ref().and_then(|manifest| Some(manifest.arguments("build", manifest.program(config.which.as_deref())?)));
                let arguments = program.ok_or_else(|| LaunchRefusal::Unsupported(format!("{} has no program to debug.", config.entry.display())))?;
                ("cargo", arguments)
            }
            // `Release` may be what an environment variable asks for, and there the debugger finds little.
            ProjectKind::DotNet => {
                let framework = config.which.iter().flat_map(|name| ["--framework".to_owned(), name.clone()]);
                ("dotnet", ["build".to_owned(), entry, "--configuration".to_owned(), "Debug".to_owned()].into_iter().chain(framework).collect())
            }
            ProjectKind::CMake => {
                let build = built::cmake_build(&config.working_directory);
                return build.map(Some).map_err(|why| LaunchRefusal::Unsupported(format!("Can't prepare the build: {why}")));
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
            let of_folder = (name == "python").then(|| self.python_for(&config.entry).path()).flatten();
            of_folder.or_else(|| locate_on_path(name))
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
        let (verb, group) = match config.does {
            Does::Run => ("Run", TaskGroup::Run),
            Does::Test => ("Test", TaskGroup::Test),
            Does::Build => ("Build", TaskGroup::Build),
        };
        let chain: Vec<HexTask> = commands
            .into_iter()
            .enumerate()
            .map(|(step, command)| HexTask {
                name: if step == last {
                    format!("{verb} {}", config.name)
                } else {
                    format!("Compile {}", config.name)
                },
                command,
                folder: String::new(),
                group: group.clone(),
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
            RunSource::ProjectCommand => "the run command of the project".to_owned(),
            RunSource::SingleFile => "the toolchain of the file type".to_owned(),
        };
        self.output.append_line(
            OutputChannelId::Tasks,
            format!(
                "Run without debugging with {how} in {}: {}",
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
                self.log_launch("Debug session started", false);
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
    use crate::tools::python::Environment;

    #[test]
    fn the_environment_of_a_trusted_folder_runs_and_debugs_its_scripts() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path().to_path_buf();
        crate::tools::python::tests::make(&root, &[]);
        let own = Environment::of(&root).expect("its environment").python.to_string_lossy().into_owned();
        let script = root.join("main.py");
        std::fs::write(&script, "print('it runs')\n").expect("a script");
        let mut tools = Tools::default();
        tools.set_workspace_roots(Some(root.clone()), Vec::new());
        let runs = |tools: &Tools| tools.python_for(&script).program;
        assert_ne!(runs(&tools), own, "nobody trusts what lies in the folder yet");
        tools.trust_workspace(true);
        assert_eq!(runs(&tools), own);
        let config = tools.launch_for(None, Some(&script)).expect("a script can be run");
        assert_eq!(tools.debug_plan_of(config).expect("a plan").launch.adapter.command, own);
        // The one that somebody chose goes first.
        let other = root.with_extension("python.exe");
        std::fs::write(&other, "").expect("another Python");
        let other_program = other.to_string_lossy().into_owned();
        tools.chosen_pythons.insert(crate::settings::workspace_trust_key(&root), other_program.clone());
        assert_eq!(runs(&tools), other_program);
        let config = tools.launch_for(None, Some(&script)).expect("a script can be run");
        assert_eq!(tools.debug_plan_of(config).expect("a plan").launch.adapter.command, other_program);
        std::fs::remove_file(&other).expect("it goes");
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

    use crate::tools::targets::tests::{found_in, write};

    /// The tools for a folder that is trusted, with what was found in it.
    fn opened(root: &Path) -> (Tools, ProjectSummary) {
        let mut tools = Tools::default();
        tools.set_workspace_roots(Some(root.to_path_buf()), Vec::new());
        tools.trust_workspace(true);
        (tools, found_in(root))
    }

    fn runs(tools: &mut Tools, summary: &ProjectSummary, file: Option<&Path>) -> Result<String, LaunchRefusal> {
        Ok(tools.plan_run(Some(summary), file, true)?.task.command_line)
    }

    /// `dotnet run` was the answer for all of them.
    #[test]
    fn a_library_is_built_tests_are_run_and_beside_a_program_the_program_starts() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "Cart/Cart.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>");
        let source = write(root, "Cart/Cart.cs", "");
        let (mut tools, summary) = opened(root);
        assert_eq!(runs(&mut tools, &summary, Some(&source)).expect("a plan"), "dotnet build Cart.csproj");
        let chosen = tools.chosen_launch(Some(&summary), None).expect("the only one");
        assert_eq!((chosen.adapter_id, chosen.does), (None, Does::Build), "F5 builds it too");

        write(root, "Cart.Tests/Cart.Tests.csproj", "<Project Sdk=\"MSTest.Sdk/4.0.0\"></Project>");
        let summary = found_in(root);
        assert_eq!(runs(&mut tools, &summary, None).expect("a plan"), "dotnet test Cart.Tests.csproj");

        write(root, "Shop/Shop.csproj", "<Project Sdk=\"Microsoft.NET.Sdk.Web\"></Project>");
        let summary = found_in(root);
        assert_eq!(runs(&mut tools, &summary, Some(&source)).expect("a plan"), "dotnet run --project Shop.csproj");
    }

    #[test]
    fn one_of_several_programs_is_the_one_of_the_file_or_the_chosen_one() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "Cargo.toml", "[workspace]\nmembers = [\"shop\", \"cart\"]\n");
        write(root, "shop/Cargo.toml", "[package]\nname = \"shop\"\n");
        write(root, "shop/src/main.rs", "fn main() {}");
        let till = write(root, "shop/src/bin/till.rs", "fn main() {}");
        write(root, "cart/Cargo.toml", "[package]\nname = \"cart\"\n");
        let library = write(root, "cart/src/lib.rs", "");
        let (mut tools, summary) = opened(root);
        assert_eq!(runs(&mut tools, &summary, Some(&till)).expect("a plan"), "cargo run --bin till");
        let names = ["shop".to_owned(), "till".to_owned()].to_vec();
        assert_eq!(runs(&mut tools, &summary, Some(&library)), Err(LaunchRefusal::Ambiguous(names)));
        let of_till = tools.launch_configurations(Some(&summary), None).into_iter().find(|one| one.name == "till").expect("it is one");
        let build = tools.debug_build(&of_till).expect("it can be built").expect("it has to be");
        assert_eq!(build.arguments, ["build", "--bin", "till"]);
        tools.select_launch(Some(of_till.id));
        assert_eq!(runs(&mut tools, &summary, Some(&library)).expect("a plan"), "cargo run --bin till");
        write(root, "shop/Cargo.toml", "[package]\nname = \"shop\"\ndefault-run = \"shop\"\n");
        tools.select_launch(None);
        assert_eq!(runs(&mut tools, &found_in(root), None).expect("a plan"), "cargo run --bin shop");
    }

    /// F5 ran the file in front, which defines an application and ends.
    #[test]
    fn an_application_in_python_is_started_by_its_server() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "requirements.txt", "fastapi\nuvicorn\n");
        let main = write(root, "app/main.py", "from fastapi import FastAPI\napp = FastAPI()\n");
        let part = write(root, "app/orders.py", "def total(): return 1\n");
        let script = write(root, "app/fill.py", "if __name__ == '__main__':\n    print('filled')\n");
        let (mut tools, summary) = opened(root);
        for file in [None, Some(main.as_path()), Some(part.as_path())] {
            let line = runs(&mut tools, &summary, file).expect("it runs");
            assert!(line.ends_with("-m uvicorn app.main:app --reload"), "{file:?}: {line}");
        }
        assert!(runs(&mut tools, &summary, Some(&script)).expect("it runs").contains("fill.py"));
        let config = tools.chosen_launch(Some(&summary), Some(&main)).expect("one");
        assert_eq!(config.says(Some(root)).replace('\\', "/"), "FastAPI, app/main.py");
        // The debugger gets the module, without the watcher that would start the program a second time.
        if let Ok(plan) = tools.debug_plan_of(config) {
            assert_eq!(plan.launch.options.arguments, ["app.main:app"]);
            assert!(plan.launch.options.more.contains(&("module".to_owned(), "uvicorn".into())));
        }
    }

    /// F5 asked which of the two was meant, and the page was of no use without its server.
    #[test]
    fn a_page_and_the_server_beside_it_start_together() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "api/requirements.txt", "fastapi\nuvicorn\n");
        let api = write(root, "api/main.py", "from fastapi import FastAPI\napp = FastAPI()\n");
        write(root, "web/package.json", r#"{ "scripts": { "dev": "vite" }, "dependencies": { "react-dom": "19" }, "devDependencies": { "vite": "8" } }"#);
        let page = write(root, "web/src/App.tsx", "");
        let tool = write(root, "tools/count/go.mod", "module count\n");
        write(root, "tools/count/main.go", "package main\n");
        let (mut tools, summary) = opened(root);
        for file in [None, Some(api.as_path()), Some(page.as_path())] {
            let config = tools.chosen_launch(Some(&summary), file).expect("both");
            assert_eq!((config.name.as_str(), config.says(None).as_str()), ("web + api", "React and FastAPI"), "{file:?}");
        }
        assert_eq!(tools.chosen_launch(Some(&summary), Some(&tool)).expect("the tool").name, "count");
        assert_eq!(runs(&mut tools, &summary, None).expect("a plan"), "npm run dev");
        let config = tools.chosen_launch(Some(&summary), None).expect("both");
        let beside = tools.plans_beside(&config, false).expect("a plan");
        assert!(matches!(&beside[..], [plan] if plan.task.command_line.ends_with("-m uvicorn main:app --reload")), "{beside:?}");
        if let Ok(plan) = tools.debug_plan_of(config) {
            assert!(plan.launch.page.is_some());
            let [(name, launch)] = &plan.launch.beside[..] else { panic!("one server") };
            assert_eq!((name.as_str(), launch.options.kind.as_str()), ("api", PYTHON));
        }

        // One of them alone is still there, and with a second server somebody has to say which ones.
        let page_alone = tools.launch_configurations(Some(&summary), None).into_iter().find(|config| config.name == "web").expect("the page");
        tools.select_launch(Some(page_alone.id));
        assert_eq!(tools.chosen_launch(Some(&summary), Some(&api)).expect("the page").name, "web");
        tools.select_launch(None);
        write(root, "mail/package.json", r#"{ "scripts": { "start": "node mail.js" }, "dependencies": { "express": "5" } }"#);
        let summary = found_in(root);
        assert_eq!(tools.chosen_launch(Some(&summary), Some(&api)).expect("its own").name, "api");
        assert!(tools.launch_configurations(Some(&summary), None).iter().any(|config| config.beside.len() == 2));
    }

    /// A page without a server was nothing to start.
    #[test]
    fn a_page_alone_is_served_by_hex() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "index.html", "<h1>Shop</h1>");
        let about = write(root, "about us.html", "<h1>About</h1>");
        let (mut tools, summary) = opened(root);
        let config = tools.chosen_launch(Some(&summary), None).expect("the page");
        assert!(config.is_served() && config.says(Some(root)) == "Web Page, index.html", "{}", config.says(Some(root)));
        let address = tools.serve_page(&config).expect("an address");
        assert_eq!(tools.page_addresses(), [address.clone()]);
        let other = tools.chosen_launch(Some(&summary), Some(&about)).expect("the one on screen");
        assert_eq!(tools.serve_page(&other).expect("the same server"), format!("{address}about%20us.html"));
        assert!(tools.stop_pages() && tools.page_addresses().is_empty() && !tools.stop_pages());

        // With something that serves it, that is what runs.
        write(root, "package.json", r#"{ "scripts": { "dev": "vite" }, "devDependencies": { "vite": "8" } }"#);
        let summary = found_in(root);
        for file in [None, Some(about.as_path())] {
            let config = tools.chosen_launch(Some(&summary), file).expect("the server");
            assert!(!config.is_served(), "{config:?}");
        }
    }

    /// The debugger of Node knew nothing of the half in Rust, and that half alone had no page.
    #[test]
    fn a_page_starts_with_the_program_that_shows_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "package.json", r#"{ "name": "till", "scripts": { "dev": "vite", "tauri": "tauri" }, "devDependencies": { "@tauri-apps/cli": "2", "vite": "8" } }"#);
        write(root, "src-tauri/Cargo.toml", "[package]\nname = \"till\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\ntauri = \"2\"\n");
        let rust = write(root, "src-tauri/src/main.rs", "fn main() {}\n");
        let page = write(root, "src/main.ts", "");
        let (mut tools, summary) = opened(root);
        for file in [None, Some(rust.as_path()), Some(page.as_path())] {
            let config = tools.chosen_launch(Some(&summary), file).expect("both");
            assert_eq!((config.beside.len(), config.says(None).as_str()), (1, "Tauri"), "{file:?}");
        }
        assert_eq!(runs(&mut tools, &summary, None).expect("a plan"), "npm run tauri dev");
        let config = tools.chosen_launch(Some(&summary), None).expect("both");
        assert!(tools.plans_beside(&config, false).expect("nothing more").is_empty(), "the script starts both");
        tools.note_built(&config.beside[0], rust);
        if let Ok(plan) = tools.debug_plan_of(config) {
            assert!(plan.launch.options.more.iter().any(|(name, words)| name == "runtimeArgs" && *words == serde_json::json!(["run", "dev"])));
            let [(_, window)] = &plan.launch.beside[..] else { panic!("one window") };
            let port = plan.launch.page.and_then(|page| page.port);
            assert_eq!(port.is_some(), cfg!(windows));
            let listens = port.map(|port| (WEBVIEW2_ARGUMENTS.to_owned(), format!("--remote-debugging-port={port}")));
            assert_eq!(window.options.environment.last(), listens.as_ref());
        }
    }

    #[test]
    fn a_run_task_goes_first_only_if_it_is_clear_which() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "go.mod", "module shop\n");
        write(root, "main.go", "package main\n");
        let tasks = |second: &str| write(root, "tasks.hor", &format!("let tasks = {{ a: {{ command: \"one\", group: \"run\" }}{second} }};"));
        tasks("");
        let (mut tools, summary) = opened(root);
        assert_eq!(runs(&mut tools, &summary, None).expect("a plan"), "one");
        let file = tasks(", b: { command: \"two\", group: \"run\" }");
        tools.tasks.invalidate(&file);
        assert_eq!(runs(&mut tools, &summary, None).expect("a plan"), "go run .");
    }

    fn output(call: &ProgramCall, folder: &Path) -> String {
        let mut command = horizon_tooling::process::hidden(&call.program);
        // This test may have been built with one of them.
        command.args(&call.arguments).current_dir(folder).env_remove("CARGO_TARGET_DIR").env_remove("CARGO_BUILD_TARGET_DIR");
        let output = command.output().expect("it starts");
        assert!(output.status.success(), "{call:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// It was looked for in `target/debug` under the name of the package.
    #[test]
    fn a_rust_program_is_debugged_where_cargo_has_put_it() {
        if locate_on_path("cargo").is_none() {
            return;
        }
        let folder = tempfile::tempdir().expect("a folder");
        let root = dunce::canonicalize(folder.path()).expect("it is there");
        write(&root, ".cargo/config.toml", "[build]\ntarget-dir = \"elsewhere\"\n");
        write(&root, "Cargo.toml", "[workspace]\nmembers = [\"shop\"]\nresolver = \"2\"\n");
        write(&root, "shop/Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[[bin]]\nname = \"till\"\npath = \"src/main.rs\"\n");
        write(&root, "shop/src/main.rs", "fn main() {}\n");
        let (mut tools, summary) = opened(&root);
        let config = tools.chosen_launch(Some(&summary), None).expect("the only program");
        assert!(matches!(tools.built_program(&config), Err(LaunchRefusal::NotBuilt { .. })));
        output(&tools.debug_build(&config).expect("a build").expect("a build"), &config.working_directory);
        let said = output(&asks_where(&config).expect("Cargo knows"), &config.working_directory);
        let place = said_where(&config, &said).expect("a path");
        assert!(place.starts_with(root.join("elsewhere")), "{}", place.display());
        tools.note_built(&config, place.clone());
        assert_eq!(tools.built_program(&config).expect("it is there"), place);
        std::fs::remove_file(&place).expect("it goes");
        let why = tools.built_program(&config).expect_err("it is gone").to_string();
        assert!(why.contains(&*place.to_string_lossy()), "{why}");
    }

    /// It was the newest DLL with the name of the project file, so one of a release build or none.
    #[test]
    fn a_dotnet_program_is_debugged_where_msbuild_says() {
        let Some(sdks) = locate_on_path("dotnet").and_then(|dotnet| wanted::installed_sdks(&dotnet)) else { return };
        // Older ones can't be asked for a property.
        if !sdks.iter().filter_map(|version| version.split('.').next()?.parse::<u32>().ok()).any(|major| major >= 8) {
            return;
        }
        let folder = tempfile::tempdir().expect("a folder");
        let root = dunce::canonicalize(folder.path()).expect("it is there");
        let text = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><AssemblyName>till</AssemblyName><TargetFrameworks>net8.0;net7.0</TargetFrameworks></PropertyGroup></Project>";
        write(&root, "Shop/Shop.csproj", text);
        write(&root, "Shop/bin/Release/net8.0/Shop.dll", "");
        let (tools, summary) = opened(&root);
        let first = tools.chosen_launch(Some(&summary), None).expect("the first framework");
        assert_eq!(first.name, "Shop (net8.0)");
        let build = tools.debug_build(&first).expect("a build").expect("a build").arguments.join(" ");
        assert!(build.ends_with("--configuration Debug --framework net8.0"), "{build}");
        for config in tools.launch_configurations(Some(&summary), None) {
            let framework = config.which.clone().expect("it has several");
            let said = output(&asks_where(&config).expect("MSBuild knows"), &config.working_directory);
            let place = said_where(&config, &said).expect("a path");
            assert_eq!(place, root.join("Shop/bin/Debug").join(framework).join("till.dll").components().collect::<PathBuf>());
        }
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
                does: Does::Run,
                which: Some("app".to_owned()),
                is_default: true,
                stack: None,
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
