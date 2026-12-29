//! What each language needs: what runs its programs, what checks the code while somebody writes, what debugs and what formats it.
//! From what was found on the computer and in the folder this makes the parts that the window Languages and Tools shows, and the
//! steps that put a missing one there. Nothing here is started or installed.

pub mod folder;
pub mod installs;
#[cfg(test)]
mod tests;
pub mod view;

use std::path::{Path, PathBuf};

use crate::tools::catalog::{LanguageServerSpec, ServerCatalog, ToolRequirement, is_newer_version};
use crate::tools::debuggers::download_for;
use crate::tools::hidl::HIDL_SERVER_NAME;
use crate::tools::python::Source;
use crate::tools::setup_flow::{Does, Found, Program, Step};

/// Python's debugger is a package of the Python that it debugs.
pub const DEBUGPY: &str = "debugpy";

/// What formats the code of a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Formats {
    /// The program that checks it does that too.
    AsItChecks,
    /// Nothing does, which is said where somebody would look for it.
    NotYet,
    /// Nobody expects it.
    No,
}

/// A language as somebody looks for it. One with several servers, such as HTML and CSS, stands in the list once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    pub id: String,
    pub name: String,
    /// Its servers in the catalog. The files that they read are the files of the language.
    servers: Vec<String>,
    /// The tools that run its programs. The first one that is there does it, and the first one is offered when none is.
    runs_with: &'static [&'static str],
    formats: Formats,
}

/// The languages that Hex knows by their names.
const KNOWN: [(&str, &str, &[&str], &[&str], Formats); 21] = [
    ("c", "C and C++", &["cpp"], &["clang", "gcc"], Formats::AsItChecks),
    ("csharp", "C#", &["csharp"], &["dotnet"], Formats::AsItChecks),
    ("d", "D", &["d"], &["dcompiler"], Formats::AsItChecks),
    ("docker", "Dockerfile", &["docker"], &[], Formats::AsItChecks),
    ("go", "Go", &["go"], &["go"], Formats::AsItChecks),
    ("hidl", "HIDL", &[HIDL_SERVER_NAME], &[], Formats::AsItChecks),
    ("web", "HTML and CSS", &["html", "css"], &[], Formats::AsItChecks),
    ("java", "Java", &["java"], &["jdk"], Formats::AsItChecks),
    ("javascript", "JavaScript and TypeScript", &["typescript"], &["node"], Formats::AsItChecks),
    ("json", "JSON", &["json"], &[], Formats::AsItChecks),
    ("markdown", "Markdown", &["markdown"], &[], Formats::No),
    ("python", "Python", &["python"], &["python"], Formats::NotYet),
    ("rust", "Rust", &["rust"], &["cargo"], Formats::AsItChecks),
    ("shell", "Shell", &["bash"], &[], Formats::No),
    ("slang", "Slang", &["slang"], &[], Formats::AsItChecks),
    ("svelte", "Svelte", &["svelte"], &[], Formats::AsItChecks),
    ("angular", "Angular", &["angular"], &[], Formats::No),
    ("tailwind", "Tailwind CSS", &["tailwind"], &[], Formats::No),
    ("toml", "TOML", &["toml"], &[], Formats::AsItChecks),
    ("vue", "Vue", &["vue", "vtsls"], &[], Formats::AsItChecks),
    ("yaml", "YAML", &["yaml"], &[], Formats::AsItChecks),
];

/// All of them by their names, those that somebody added in the settings among them.
#[must_use]
pub fn all(catalog: &ServerCatalog) -> Vec<Language> {
    let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    let known = KNOWN.iter().map(|(id, name, servers, runs_with, formats)| Language {
        id: (*id).to_owned(),
        name: (*name).to_owned(),
        servers: owned(servers),
        runs_with,
        formats: *formats,
    });
    let mut all: Vec<_> = known.collect();
    let added = catalog.servers().iter().filter(|spec| !KNOWN.iter().any(|(_, _, servers, ..)| servers.contains(&spec.name.as_str())));
    all.extend(added.map(|spec| {
        let mut name = spec.language_id.clone();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        Language { id: format!("added {}", spec.name), name, servers: vec![spec.name.clone()], runs_with: &[], formats: Formats::No }
    }));
    all.sort_by_cached_key(|language| language.name.to_lowercase());
    all
}

/// The name of the language that a server is for.
#[must_use]
pub fn name_of(catalog: &ServerCatalog, server: &str) -> String {
    all(catalog).into_iter().find(|language| language.has_server(server)).map_or_else(|| server.to_owned(), |language| language.name)
}

impl Language {
    fn is_hidl(&self) -> bool {
        self.servers.iter().any(|server| server == HIDL_SERVER_NAME)
    }

    /// Whether programs are written in it.
    fn is_run(&self) -> bool {
        !self.runs_with.is_empty() || self.is_hidl()
    }

    pub fn has_server(&self, name: &str) -> bool {
        self.servers.iter().any(|server| server.eq_ignore_ascii_case(name))
    }

    fn specs<'a>(&'a self, catalog: &'a ServerCatalog) -> impl Iterator<Item = &'a LanguageServerSpec> {
        self.servers.iter().filter_map(|name| catalog.server(name))
    }

    /// How many files of the folder are written in it.
    fn files_in(&self, catalog: &ServerCatalog, found: &Found) -> usize {
        let endings = self.specs(catalog).flat_map(|spec| &spec.extensions);
        endings.filter_map(|ending| found.folder.endings.get(&ending.to_ascii_lowercase())).sum()
    }

    /// Whether what somebody typed may mean this one: its name, one of its programs or an ending.
    fn goes_with(&self, query: &str, catalog: &ServerCatalog) -> bool {
        let query = query.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        has(&self.name)
            || self.runs_with.iter().any(|tool| has(called(tool)))
            || self.specs(catalog).any(|spec| has(&server_called(spec)) || spec.extensions.contains(&query) || spec.extensions.contains(&format!(".{query}")))
    }
}

/// What a row of the page is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    Runs,
    Checks,
    Debugs,
    Formats,
    /// Something of the folder that is open, by its number.
    Folder(usize),
}

/// How it is with a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Nobody has looked yet.
    Looking,
    /// It is a part of Hex.
    OfHex,
    Here { place: String },
    /// It is there. It can run code of the folder, which nobody has trusted.
    WaitsForTrust,
    /// It is there, and it is too old.
    TooOld { at_least: String },
    /// It is there and doesn't say which version it is, as what rustup leaves in the place of something that isn't installed.
    DoesNotRun,
    Missing,
    /// Nothing is wrong without it.
    CouldBeHere,
    /// Hex has nothing for it.
    NotYet,
    /// It comes with the program that checks the code, which isn't there.
    ComesWith,
    /// Somebody turned it off.
    Off,
}

impl State {
    /// Whether somebody misses something.
    const fn is_missing(&self) -> bool {
        matches!(self, Self::TooOld { .. } | Self::DoesNotRun | Self::Missing)
    }

    const fn works(&self) -> bool {
        matches!(self, Self::OfHex | Self::Here { .. })
    }
}

/// One part of what a language needs, a row of its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub id: String,
    pub slot: Slot,
    pub label: String,
    /// `Pyright 1.1.420`.
    pub name: String,
    pub state: State,
    /// What somebody has of it, how large it is and where it comes from.
    pub good_for: String,
    /// What puts it there, in this order, and the button for it.
    pub steps: Vec<Step>,
    pub button: &'static str,
    /// Where it is explained how somebody gets it, if Hex can't get it here.
    pub page: Option<String>,
    /// The program behind it that the settings can name another one for.
    pub can_change: Option<Changes>,
}

/// What of the settings names the program of a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changes {
    Server(String),
    Debugger,
}

/// The name that people know a tool by. Its version stands behind it.
fn called(tool: &str) -> &str {
    match tool {
        "clang" => "Clang",
        "gcc" => "GCC",
        "dotnet" => ".NET SDK",
        "dcompiler" => "D compiler",
        "go" => "Go",
        "jdk" => "Java JDK",
        "node" => "Node.js",
        "python" => "Python",
        "cargo" => "Cargo",
        "rustup" => "rustup",
        _ => tool,
    }
}

fn server_called(spec: &LanguageServerSpec) -> String {
    let known = match spec.name.as_str() {
        "python" => "Pyright",
        "cpp" => "clangd",
        "typescript" => "TypeScript",
        "html" | "css" | "json" => "VS Code's language servers",
        "markdown" => "Marksman",
        "java" => "Eclipse JDT",
        "toml" => "Taplo",
        "docker" => "dockerfile-language-server",
        "slang" => "slangd",
        _ => return Path::new(&spec.command).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
    };
    known.to_owned()
}

/// Roughly how much comes through the line, where that is known.
fn size_of(what: &str) -> Option<&'static str> {
    // What Homebrew and the package managers of Linux bring is of another size.
    Some(match what {
        "dotnet" if cfg!(windows) => "220 MB",
        "dcompiler" if cfg!(windows) => "36 MB",
        "go" if cfg!(windows) => "66 MB",
        "jdk" if cfg!(windows) => "180 MB",
        "node" if cfg!(windows) => "37 MB",
        "python" if cfg!(windows) => "29 MB",
        "server:python" => "20 MB",
        "server:typescript" => "35 MB",
        "server:rust" => "20 MB",
        "server:d" => "5 MB",
        DEBUGPY => "3 MB",
        _ => return None,
    })
}

/// Where a command gets it from, as the end of `20 MB …` and of `It comes …`.
fn source_of(command: &str) -> &'static str {
    let sources = [
        ("npm ", "from npmjs.com"),
        ("pip install", "from pypi.org"),
        ("winget ", "from the vendor, through winget"),
        ("brew ", "through Homebrew"),
        ("dotnet tool", "from nuget.org"),
        ("go install", "as source code, compiled by Go"),
        ("cargo install", "as source code, compiled by Cargo in a few minutes"),
        ("rustup ", "through rustup"),
        ("github.com", "from GitHub"),
    ];
    sources.iter().find(|(start, _)| command.contains(start)).map_or("with the command below", |(_, source)| source)
}

/// `20 MB from npmjs.com.`
fn comes_from(what: &str, command: &str) -> String {
    let source = source_of(command);
    size_of(what).map_or_else(|| format!("Installed {source}."), |size| format!("{size} {source}."))
}

/// Everything that the parts are made from.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub catalog: &'a ServerCatalog,
    /// `None` until somebody has looked.
    pub found: Option<&'a Found>,
    /// The servers that are turned off.
    pub is_off: &'a dyn Fn(&str) -> bool,
}

/// The steps to something that needs other tools, or the page of the first of them that Hex can't install here.
fn steps_to(tools: &[String], known: Known<'_>, last: Option<Step>, page: Option<String>) -> (Vec<Step>, Option<String>) {
    fn collect<'a>(id: &str, catalog: &'a ServerCatalog, into: &mut Vec<&'a ToolRequirement>) {
        let Some(tool) = catalog.tools().iter().find(|tool| tool.id == id) else { return };
        for before in &tool.needs {
            collect(before, catalog, into);
        }
        if !into.iter().any(|one| one.id == id) {
            into.push(tool);
        }
    }
    let mut all = Vec::new();
    for id in tools {
        collect(id, known.catalog, &mut all);
    }
    let mut steps = Vec::new();
    for tool in all.into_iter().filter(|tool| !tool_state(tool, known).works()) {
        let Some(command) = &tool.install_command else { return (Vec::new(), tool.download_url.clone()) };
        steps.push(Step::install(called(&tool.id), Does::Run { command: command.clone(), folder: None }));
    }
    match last {
        Some(last) => steps.push(last),
        None if page.is_some() => return (Vec::new(), page),
        None => {}
    }
    (steps, None)
}

fn place_of(program: &Program) -> String {
    let path = program.path.as_deref().unwrap_or(Path::new(""));
    dunce::simplified(path).to_string_lossy().into_owned()
}

fn with_version(name: &str, program: Option<&Program>) -> String {
    match program.and_then(|program| program.version.as_deref()) {
        Some(version) => format!("{name} {version}"),
        None => name.to_owned(),
    }
}

fn tool_state(tool: &ToolRequirement, known: Known<'_>) -> State {
    let Some(found) = known.found else { return State::Looking };
    let Some(program) = found.tools.get(&tool.id).filter(|program| program.path.is_some()) else { return State::Missing };
    match (&program.version, &tool.min_version) {
        (Some(version), Some(least)) if is_newer_version(least, version) => State::TooOld { at_least: least.clone() },
        (None, Some(_)) => State::DoesNotRun,
        _ => State::Here { place: place_of(program) },
    }
}

/// Which come before the last one, `Node.js comes first, because Pyright needs it.`
fn what_comes_first(steps: &[Step], name: &str) -> String {
    let before: Vec<_> = steps.iter().take(steps.len().saturating_sub(1)).map(|step| step.name.as_str()).collect();
    match before.as_slice() {
        [] => String::new(),
        [one] => format!(" {one} is installed first, {name} requires it."),
        [all @ .., last] => format!(" {} and {last} are installed first, {name} requires them.", all.join(", ")),
    }
}

impl Language {
    /// The rows of its page. Those of the folder are only there when the folder has files of it.
    #[must_use]
    pub fn parts(&self, known: Known<'_>) -> Vec<Part> {
        let mut parts: Vec<_> = self.runs(known).into_iter().chain(self.checks(known)).collect();
        let checks = parts.iter().find(|part| part.slot == Slot::Checks).cloned();
        parts.extend(self.debugs(known));
        parts.extend(checks.and_then(|checks| self.formats(&checks)));
        if let Some(found) = known.found.filter(|found| self.files_in(known.catalog, found) > 0) {
            let facts = self.servers.iter().filter_map(|server| found.folder.facts.get(server)).flatten().enumerate();
            parts.extend(facts.map(|(at, fact)| fact.part(self.part(Slot::Folder(at), fact.label, String::new(), State::Looking), &found.folder)));
        }
        parts
    }

    fn part(&self, slot: Slot, label: &str, name: String, state: State) -> Part {
        let which = match slot {
            Slot::Runs => "runs".to_owned(),
            Slot::Checks => "checks".to_owned(),
            Slot::Debugs => "debugs".to_owned(),
            Slot::Formats => "formats".to_owned(),
            Slot::Folder(at) => format!("folder {at}"),
        };
        let label = label.to_owned();
        let id = format!("{}/{which}", self.id);
        Part { id, slot, label, name, state, good_for: String::new(), steps: Vec::new(), button: "Install", page: None, can_change: None }
    }

    fn runs(&self, known: Known<'_>) -> Option<Part> {
        const LABEL: &str = "Runtime";
        if self.is_hidl() {
            return Some(self.part(Slot::Runs, LABEL, "Included in Hex".to_owned(), State::OfHex));
        }
        let tools = || self.runs_with.iter().filter_map(|id| known.catalog.tools().iter().find(|tool| tool.id == *id));
        let first = tools().next()?;
        let (tool, state) = tools().map(|tool| (tool, tool_state(tool, known))).find(|(_, state)| state.works()).unwrap_or_else(|| (first, tool_state(first, known)));
        let name = called(&tool.id);
        let program = known.found.and_then(|found| found.tools.get(&tool.id));
        let mut part = self.part(Slot::Runs, LABEL, with_version(name, program), state);
        if part.state.is_missing() {
            (part.steps, part.page) = steps_to(&[tool.id.clone()], known, None, None);
            let from = part.steps.last().and_then(Step::line).map(|line| comes_from(&tool.id, line)).unwrap_or_default();
            part.good_for = format!("{name} is required to run programs. {from}{}", what_comes_first(&part.steps, name));
        }
        Some(part)
    }

    fn checks(&self, known: Known<'_>) -> Option<Part> {
        const LABEL: &str = "Language Server";
        let found_of = |spec: &LanguageServerSpec| known.found.and_then(|found| found.servers.get(&spec.name));
        let state_of = |spec: &LanguageServerSpec| {
            if (known.is_off)(&spec.name) {
                return State::Off;
            }
            let Some(found) = known.found else { return State::Looking };
            let Some(program) = found_of(spec).filter(|program| program.path.is_some()) else { return State::Missing };
            if spec.name == HIDL_SERVER_NAME {
                State::Here { place: place_of(program) }
            } else if spec.version_args.is_some() && program.version.is_none() {
                State::DoesNotRun
            } else if self.files_in(known.catalog, found) > 0 && found.folder.path.is_some() && !found.folder.is_trusted {
                State::WaitsForTrust
            } else {
                State::Here { place: place_of(program) }
            }
        };
        // Of several servers the first one that isn't there.
        let specs: Vec<_> = self.specs(known.catalog).map(|spec| (spec, state_of(spec))).collect();
        let (spec, state) = specs.iter().find(|(_, state)| !state.works()).or(specs.first()).cloned()?;
        if self.is_hidl() && state.works() {
            return Some(self.part(Slot::Checks, LABEL, "Included in Hex".to_owned(), State::OfHex));
        }
        let name = server_called(spec);
        let mut part = self.part(Slot::Checks, LABEL, with_version(&name, found_of(spec)), state);
        part.can_change = (!self.is_hidl()).then(|| Changes::Server(spec.name.clone()));
        match part.state {
            State::WaitsForTrust => part.good_for = format!("{name} can run code of the project, so it only starts in a folder you trust."),
            State::Missing | State::DoesNotRun => {
                let download = download_for(&spec.command).filter(|_| spec.install.is_none());
                let own = spec.install.clone().map(|command| Does::Run { command, folder: None });
                let own = own.or_else(|| download.map(|download| Does::Fetch(download.adapter.to_owned()))).map(|does| Step::install(name.clone(), does));
                (part.steps, part.page) = steps_to(&spec.tools, known, own, spec.releases_page());
                let does = if self.is_run() { ", completes names and goes to definitions" } else { " and completes code" };
                let shows = if self.is_run() { "shows errors while you type" } else { "shows errors" };
                let from = part.steps.last().and_then(Step::line).map(|line| comes_from(&format!("server:{}", spec.name), line));
                let from = from.or_else(|| download.map(|download| format!("{} from {}.", download.size, download.site()))).unwrap_or_default();
                part.good_for = format!("{name} {shows}{does}. {from}{}", what_comes_first(&part.steps, &name));
            }
            _ => {}
        }
        Some(part)
    }

    fn debugs(&self, known: Known<'_>) -> Option<Part> {
        const LABEL: &str = "Debugger";
        if !self.is_run() {
            return None;
        }
        if self.is_hidl() {
            return Some(self.part(Slot::Debugs, LABEL, "Included in Hex".to_owned(), State::OfHex));
        }
        let mut endings = self.specs(known.catalog).flat_map(|spec| &spec.extensions);
        let Some(adapter) = endings.find_map(|ending| known.catalog.adapter_for_path(Path::new(&format!("a{ending}")))) else {
            return Some(self.part(Slot::Debugs, LABEL, "no recent items".to_owned(), State::NotYet));
        };
        let program = known.found.and_then(|found| found.debuggers.get(&adapter.id));
        let is_here = program.is_some_and(|program| program.path.is_some());
        let download = download_for(&adapter.id);
        let is_codelldb = program.and_then(|program| program.path.as_deref()).and_then(Path::file_stem).is_some_and(|stem| stem.eq_ignore_ascii_case("codelldb"));
        let name = match &download {
            Some(download) if !is_here || is_codelldb => download.title,
            _ => adapter.id.as_str(),
        };
        let state = match program {
            _ if known.found.is_none() => State::Looking,
            Some(program) if is_here => State::Here { place: place_of(program) },
            _ => State::Missing,
        };
        let mut part = self.part(Slot::Debugs, LABEL, with_version(name, program), state);
        part.can_change = (adapter.id == "netcoredbg").then_some(Changes::Debugger);
        if part.state == State::Missing {
            let does = "breakpoints, stepping and variables when you start with F5";
            if adapter.id == DEBUGPY {
                let step = known.found.map(|found| debugpy_step(found, known.catalog));
                (part.steps, part.page) = steps_to(&["python".to_owned()], known, step, None);
                let from = comes_from(DEBUGPY, "pip install");
                let into = if known.found.is_some_and(|found| found.folder.usable_python().is_some()) { " Installed into the virtual environment of this folder." } else { "" };
                part.good_for = format!("{name} adds {does}. {from}{into}{}", what_comes_first(&part.steps, name));
            } else if let Some(download) = download {
                part.steps = vec![Step::install(name, Does::Fetch(download.adapter.to_owned()))];
                part.good_for = format!("{name} adds {does}. {} from {}.", download.size, download.site());
            } else {
                part.good_for = format!("{name} adds {does}.");
            }
        }
        Some(part)
    }

    fn formats(&self, checks: &Part) -> Option<Part> {
        const LABEL: &str = "Formatter";
        let part = |name: &str, state| Some(self.part(Slot::Formats, LABEL, name.to_owned(), state));
        match self.formats {
            Formats::No => None,
            Formats::NotYet => part("no recent items", State::NotYet),
            Formats::AsItChecks => match &checks.state {
                State::Here { .. } => part(&checks.name, State::Here { place: "same program as the language server".to_owned() }),
                State::OfHex | State::Looking => part(&checks.name, checks.state.clone()),
                State::NotYet | State::CouldBeHere | State::ComesWith | State::Off => None,
                _ => part(&checks.name, State::ComesWith),
            },
        }
    }
}

/// What installs Python's debugger: into the Python of the folder, if it has one that may be started.
fn debugpy_step(found: &Found, catalog: &ServerCatalog) -> Step {
    let chosen = found.python.as_ref().filter(|python| python.source != Source::Machine).map(|python| PathBuf::from(&python.program));
    let of_folder = chosen.or_else(|| Some(found.folder.usable_python()?.python.clone()));
    let (python, folder) = match (of_folder, &found.folder.path) {
        (Some(python), Some(root)) => {
            let inside = python.strip_prefix(root).unwrap_or(&python);
            (inside.to_string_lossy().into_owned(), Some(root.clone()))
        }
        _ => (catalog.adapter(DEBUGPY).map_or("python", |adapter| adapter.command.as_str()).to_owned(), None),
    };
    let python = if python.contains(' ') { format!("\"{python}\"") } else { python };
    Step::install(DEBUGPY, Does::Run { command: format!("{python} -m pip install {DEBUGPY}"), folder })
}

/// `Runs, is checked while you write, can't be debugged yet`.
#[must_use]
pub fn says(parts: &[Part]) -> String {
    let mut said = Vec::new();
    for part in parts {
        said.push(match (&part.slot, &part.state) {
            (_, State::Looking) => return "Checking installed tools".to_owned(),
            (Slot::Runs, state) => if state.works() { "runs" } else { "runtime not installed" },
            (Slot::Checks, State::WaitsForTrust) => "diagnostics blocked until you trust the folder",
            (Slot::Checks, State::Off) => "diagnostics disabled",
            (Slot::Checks, state) => if state.works() { "live diagnostics" } else { "no language server installed" },
            (Slot::Debugs, State::NotYet) => "debugging not supported",
            (Slot::Debugs, state) => if state.works() { "debugging" } else { "no debugger installed" },
            (Slot::Formats | Slot::Folder(_), _) => continue,
        });
    }
    let mut said = said.join(", ");
    if let Some(first) = said.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    said
}
