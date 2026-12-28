//! The quiet readiness line above open code (`O2`, `N1`): `Python 3.12 found · Ready to run · Without
//! pyright there are no suggestions`, or `No C compiler found`, with one button that installs what is
//! missing, a progress bar while that runs, and nothing at all once everything is there.
//!
//! [`Readiness`] is the model: it looks for each language's tools once a session, off the UI
//! thread. [`ReadinessLine::bar`] is what it says as a bar of Horizon UI. The host owns the
//! placement and carries out [`ReadinessEvent`]s; nothing here installs or runs anything.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon_ui::look::Variant;
use horizon_ui::notices::{NoticeBar, Pressed};

use crate::tools::catalog::locate_on_path;
use crate::tools::programs::{self, Real};

/// How often the tools are looked for again while something is being installed (seconds).
const RECHECK_SECS: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Python,
    C,
    Cpp,
    CSharp,
    Rust,
    Hidl,
}

const LANGUAGES: usize = 6;

impl Language {
    #[must_use]
    pub fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        let is = |wanted: &str| extension.eq_ignore_ascii_case(wanted);
        if is("py") || is("pyw") {
            Some(Self::Python)
        } else if is("c") {
            Some(Self::C)
        } else if is("cpp") || is("cc") || is("cxx") {
            Some(Self::Cpp)
        } else if is("cs") {
            Some(Self::CSharp)
        } else if is("rs") {
            Some(Self::Rust)
        } else if is("hor") {
            Some(Self::Hidl)
        } else {
            None
        }
    }

    const fn index(self) -> usize {
        self as usize
    }

    /// The name of what runs the code, as the line says it.
    const fn tool_name(self) -> &'static str {
        match self {
            Self::Python => "Python",
            Self::C => "C compiler",
            Self::Cpp => "C++ compiler",
            Self::CSharp => ".NET SDK",
            Self::Rust => "Rust",
            Self::Hidl => "HIDL",
        }
    }

    /// Programs that run or build the language, the first found wins.
    const fn runners(self) -> &'static [&'static str] {
        match self {
            Self::Python => &["python", "python3", "py"],
            Self::C => &["clang", "gcc"],
            Self::Cpp => &["clang++", "g++"],
            Self::CSharp => &["dotnet"],
            Self::Rust => &["rustc"],
            Self::Hidl => &[],
        }
    }

    /// The language server that gives completion and errors while typing.
    const fn helpers(self) -> &'static [&'static str] {
        match self {
            Self::Python => &["pyright-langserver"],
            Self::C | Self::Cpp => &["clangd"],
            Self::CSharp => &["csharp-ls"],
            Self::Rust => &["rust-analyzer"],
            Self::Hidl => &[],
        }
    }

    /// What a button offers to install, by the name it is known by.
    const fn package(self, need: Need) -> &'static str {
        match (need, self) {
            // A package manager installs the version it has.
            (Need::Runner, Self::Python) if cfg!(not(windows)) => "Python",
            (Need::Runner, Self::CSharp) if cfg!(not(windows)) => ".NET SDK",
            (_, Self::C | Self::Cpp) if cfg!(target_os = "linux") => "Clang",
            (Need::Runner, Self::Python) => "Python 3.12",
            (_, Self::C | Self::Cpp) => "LLVM",
            (Need::Runner, Self::CSharp) => ".NET SDK 9",
            (Need::Runner, Self::Rust) => "Rust",
            (Need::Helper, Self::Python) => "pyright",
            (Need::Helper, Self::CSharp) => "csharp-ls",
            (Need::Helper, Self::Rust) => "rust-analyzer",
            (_, Self::Hidl) => "",
        }
    }

    /// The name of its language server in the catalog.
    pub const fn server_name(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::C | Self::Cpp => "cpp",
            Self::CSharp => "csharp",
            Self::Rust => "rust",
            Self::Hidl => "hidl",
        }
    }

    /// The command that installs the compiler or interpreter, to be run where the user can watch it. On Linux and macOS it is
    /// the one of the package manager that is there. If that needs the password, it asks in the terminal.
    #[must_use]
    pub fn install_command(self, need: Need) -> Option<&'static str> {
        if cfg!(not(windows)) {
            return managers::install_command(managers::manager(), self, need);
        }
        match (need, self) {
            (Need::Runner, Self::Python) => Some("winget install -e --id Python.Python.3.12"),
            (Need::Runner, Self::C | Self::Cpp) => Some("winget install -e --id LLVM.LLVM"),
            (Need::Runner, Self::CSharp) => Some("winget install -e --id Microsoft.DotNet.SDK.9"),
            (Need::Runner, Self::Rust) => Some("winget install -e --id Rustlang.Rustup"),
            (Need::Helper, Self::Python) => Some("pip install pyright"),
            (Need::Helper, Self::C | Self::Cpp) => Some("winget install -e --id LLVM.LLVM"),
            (Need::Helper, Self::CSharp) => Some("dotnet tool install --global csharp-ls"),
            (Need::Helper, Self::Rust) => Some("rustup component add rust-analyzer"),
            (_, Self::Hidl) => None,
        }
    }
}

/// What installs programs on Linux and macOS.
#[cfg_attr(windows, allow(dead_code))]
mod managers {
    use std::sync::OnceLock;

    use super::{Language, Need, is_installed};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Manager {
        Apt,
        Dnf,
        Pacman,
        Zypper,
        Brew,
    }

    /// The first that is there. It stays the same as long as Hex runs.
    pub(super) fn manager() -> Option<Manager> {
        static KNOWN: OnceLock<Option<Manager>> = OnceLock::new();
        *KNOWN.get_or_init(|| {
            // Homebrew is also there for Linux, where the distribution has a manager of its own.
            let known: &[(&str, Manager)] = if cfg!(target_os = "macos") {
                &[("brew", Manager::Brew)]
            } else {
                &[("apt-get", Manager::Apt), ("dnf", Manager::Dnf), ("pacman", Manager::Pacman), ("zypper", Manager::Zypper)]
            };
            known
                .iter()
                .copied()
                .find_map(|(program, manager)| is_installed(program).then_some(manager))
        })
    }

    /// Nothing for what a distribution has under another name in each version, such as the .NET SDK.
    pub(super) const fn install_command(manager: Option<Manager>, language: Language, need: Need) -> Option<&'static str> {
        // These need no package manager.
        match (language, need) {
            // A new Ubuntu has no curl.
            (Language::Rust, Need::Runner) => {
                return Some(match manager {
                    Some(Manager::Apt) => "sudo apt-get install curl && curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
                    _ => "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
                });
            }
            (Language::Rust, Need::Helper) => return Some("rustup component add rust-analyzer"),
            (Language::CSharp, Need::Helper) => return Some("dotnet tool install --global csharp-ls"),
            _ => {}
        }
        let Some(manager) = manager else { return None };
        Some(match (language, need, manager) {
            (Language::Python, Need::Runner, Manager::Apt) => "sudo apt-get install python3 python3-venv",
            (Language::Python, Need::Runner, Manager::Dnf) => "sudo dnf install python3",
            (Language::Python, Need::Runner, Manager::Pacman) => "sudo pacman -S --needed python",
            (Language::Python, Need::Runner, Manager::Zypper) => "sudo zypper install python3",
            (Language::Python, Need::Runner, Manager::Brew) => "brew install python",
            // pip refuses to install anything for a Python that belongs to the distribution. pipx keeps it apart.
            (Language::Python, Need::Helper, Manager::Apt) => "sudo apt-get install pipx && pipx install pyright",
            (Language::Python, Need::Helper, Manager::Dnf) => "sudo dnf install pipx && pipx install pyright",
            (Language::Python, Need::Helper, Manager::Pacman) => "sudo pacman -S --needed python-pipx && pipx install pyright",
            (Language::Python, Need::Helper, Manager::Zypper) => "sudo zypper install python3-pipx && pipx install pyright",
            (Language::Python, Need::Helper, Manager::Brew) => "brew install pyright",
            (Language::C | Language::Cpp, _, Manager::Apt) => "sudo apt-get install clang clangd",
            (Language::C | Language::Cpp, _, Manager::Dnf) => "sudo dnf install clang clang-tools-extra",
            (Language::C | Language::Cpp, _, Manager::Pacman) => "sudo pacman -S --needed clang",
            (Language::C | Language::Cpp, _, Manager::Zypper) => "sudo zypper install clang clang-tools",
            (Language::C | Language::Cpp, _, Manager::Brew) => "brew install llvm",
            (Language::CSharp, _, Manager::Brew) => "brew install --cask dotnet-sdk",
            (Language::Rust | Language::CSharp | Language::Hidl, ..) => return None,
        })
    }
}

/// What is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The compiler or interpreter: without it the code does not run.
    Runner,
    /// The language server: without it there is no completion.
    Helper,
}

/// What was found on this machine for one language.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Report {
    /// The runner's version (`3.12`), empty when it did not say one; `None` when there is no
    /// runner.
    runner: Option<String>,
    helper: bool,
}

/// What the bar says now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessLine {
    pub language: Language,
    pub text: String,
    /// What the button installs, `None` for no button.
    pub add: Option<Need>,
    /// Whether the green Run button shows.
    pub run: bool,
    pub installing: bool,
}

/// What the host has to do after a click on the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadinessEvent {
    /// Run `command` in a terminal, then call [`Readiness::install_finished`].
    Install {
        language: Language,
        need: Need,
        command: &'static str,
    },
    /// The same as `F5`: `AppAction::RunCommand("run.start")`.
    Run,
    Dismissed,
}

/// The model. [`Default`] does no work.
#[derive(Default)]
pub struct Readiness {
    reports: [Option<Report>; LANGUAGES],
    probing: Vec<(Language, Receiver<Report>)>,
    /// Languages the user closed the line for, this session.
    dismissed: [bool; LANGUAGES],
    installing: Option<(Language, Need)>,
    /// The language whose server came in since the host last asked.
    installed: Option<Language>,
    since_check: f32,
    current: Option<Language>,
    line: Option<ReadinessLine>,
}

impl Readiness {
    /// What the bar says for the active file, `None` for no bar.
    #[must_use]
    pub fn line(&self) -> Option<&ReadinessLine> {
        self.line.as_ref()
    }

    /// Call every frame with the active file. `true` when the line changed. Nothing is allocated
    /// while the file's language and what is known about it stay the same.
    pub fn tick(&mut self, active: Option<&Path>, dt: f32) -> bool {
        let language = active.and_then(Language::of_path);
        let mut changed = false;
        if language != self.current {
            self.current = language;
            changed = true;
        }
        if let Some(language) = language
            && self.reports[language.index()].is_none()
        {
            self.probe(language);
        }

        if let Some((installing, _)) = self.installing {
            self.since_check += dt;
            if self.since_check >= RECHECK_SECS {
                self.since_check = 0.0;
                self.probe(installing);
            }
        }

        let mut at = 0;
        while at < self.probing.len() {
            match self.probing[at].1.try_recv() {
                Ok(report) => {
                    let (language, _) = self.probing.swap_remove(at);
                    self.take(language, report);
                    changed = true;
                }
                Err(TryRecvError::Empty) => at += 1,
                Err(TryRecvError::Disconnected) => {
                    self.probing.swap_remove(at);
                }
            }
        }

        if changed {
            let line = self.compose();
            changed = line != self.line;
            self.line = line;
        }
        changed
    }

    /// In how many seconds it wants to look again whether something is installed by now.
    #[must_use]
    pub fn looks_in(&self) -> Option<f32> {
        self.installing.as_ref().map(|_| (RECHECK_SECS - self.since_check).max(0.0))
    }

    /// Whether a check is running or something installs. A check wakes the window when it ends.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.probing.is_empty() || self.installing.is_some()
    }

    /// What was found for the language of a file, its runner and maybe what gives suggestions.
    /// A search that is still under way doesn't come back later with something else.
    #[cfg(test)]
    pub fn found(&mut self, file: &Path, helper: bool) {
        let language = Language::of_path(file).expect("a language Hex knows");
        self.probing.retain(|(searched, _)| *searched != language);
        self.reports[language.index()] = Some(Report { runner: Some("1.0".to_owned()), helper });
        self.line = self.compose();
    }

    /// A click on the bar. `name` is the [`Action::Custom`] it emitted.
    pub fn handle(&mut self, pressed: Pressed) -> Option<ReadinessEvent> {
        let line = self.line.as_ref()?;
        let language = line.language;
        let event = match line.meant(pressed)? {
            Pick::Install => {
                let need = line.add?;
                let command = language.install_command(need)?;
                self.installing = Some((language, need));
                self.since_check = 0.0;
                ReadinessEvent::Install {
                    language,
                    need,
                    command,
                }
            }
            Pick::Run => ReadinessEvent::Run,
            Pick::Close => {
                self.dismissed[language.index()] = true;
                ReadinessEvent::Dismissed
            }
        };
        self.line = self.compose();
        Some(event)
    }

    /// The install command ended, well or not: stop the progress bar and look once more.
    pub fn install_finished(&mut self) {
        if let Some((language, _)) = self.installing.take() {
            self.probe(language);
            self.line = self.compose();
        }
    }

    /// The language whose server is there now and was not before, once.
    pub fn take_installed(&mut self) -> Option<Language> {
        self.installed.take()
    }

    fn take(&mut self, language: Language, report: Report) {
        if report.helper && self.reports[language.index()].as_ref().is_some_and(|old| !old.helper) {
            self.installed = Some(language);
        }
        if let Some((installing, need)) = self.installing
            && installing == language
        {
            let there = match need {
                Need::Runner => report.runner.is_some(),
                Need::Helper => report.helper,
            };
            if there {
                self.installing = None;
            }
        }
        self.reports[language.index()] = Some(report);
    }

    fn compose(&self) -> Option<ReadinessLine> {
        let language = self.current?;
        if self.dismissed[language.index()] {
            return None;
        }
        let report = self.reports[language.index()].as_ref()?;
        let installing = self.installing.is_some_and(|(of, _)| of == language);
        // HIDL comes with Hex: there is nothing to say.
        if language == Language::Hidl {
            return None;
        }
        let name = language.tool_name();
        let (text, add, run) = match &report.runner {
            None => (format!("No {name} found"), Some(Need::Runner), false),
            // Everything is there: the bar has no reason to stay.
            Some(_) if report.helper => return None,
            Some(version) => (
                {
                    let space = if version.is_empty() { "" } else { " " };
                    let helper = match language {
                        Language::C | Language::Cpp => "clangd",
                        _ => language.package(Need::Helper),
                    };
                    format!(
                        "{name}{space}{version} found \u{b7} Ready to run \u{b7} Without {helper} there are no suggestions"
                    )
                },
                Some(Need::Helper),
                true,
            ),
        };
        let text = if installing {
            format!("Installing for {name}\u{2026}")
        } else {
            text
        };
        Some(ReadinessLine {
            language,
            text,
            add: if installing { None } else { add },
            run,
            installing,
        })
    }

    fn probe(&mut self, language: Language) {
        if language == Language::Hidl {
            self.reports[language.index()] = Some(Report {
                runner: Some(String::new()),
                helper: true,
            });
            return;
        }
        if self.probing.iter().any(|(of, _)| *of == language) {
            return;
        }
        if self.installing.is_some() {
            programs::forget();
        }
        let (tx, rx) = crate::answers::channel();
        let started = std::thread::Builder::new()
            .name("hex-readiness".to_owned())
            .spawn(move || {
                let runner = language.runners().iter().find_map(|p| version_of(p));
                let helper = language.helpers().iter().any(|p| is_installed(p));
                let _ = tx.send(Report { runner, helper });
            });
        if started.is_ok() {
            self.probing.push((language, rx));
        }
    }
}

/// The `major.minor` `program --version` reports; `None` when it cannot be run or says it failed
/// (the Windows Store's `python` stub does).
fn version_of(program: &str) -> Option<String> {
    let mut command = horizon_tooling::process::hidden(program);
    command.arg("--version");
    let said = programs::ask(command, programs::VERSION_LIMIT)?;
    said.ok.then(|| short_version(&said.out))
}

/// Whether the program is where Hex looks for it when it starts one, a script of npm's too.
fn is_installed(program: &str) -> bool {
    locate_on_path(program).is_some_and(|found| matches!(programs::real(&found, None), Real::Here(_)))
}

/// `Python 3.12.4` -> `3.12`; empty when the first line has no version.
fn short_version(text: &str) -> String {
    let first = text.lines().next().unwrap_or_default();
    let Some(word) = first
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.'))
    else {
        return String::new();
    };
    let mut parts = word.split('.');
    match (parts.next(), parts.next()) {
        (Some(major), Some(minor)) => format!("{major}.{minor}"),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// The widget
// ---------------------------------------------------------------------------------------------

/// What a press on the bar is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Install,
    Run,
    Close,
}

impl ReadinessLine {
    fn install(&self) -> Option<(Need, &'static str)> {
        let need = self.add?;
        Some((need, self.language.install_command(need)?))
    }

    fn meant(&self, pressed: Pressed) -> Option<Pick> {
        let choices = [self.install().map(|_| Pick::Install), self.run.then_some(Pick::Run)];
        match pressed {
            Pressed::Closed => Some(Pick::Close),
            Pressed::Choice(at) => choices.into_iter().flatten().nth(at),
        }
    }

    /// The line over the code.
    #[must_use]
    pub fn bar(&self) -> NoticeBar {
        let mut bar = NoticeBar::new(&self.text).that_waits(self.installing);
        if let Some((need, command)) = self.install() {
            let says = format!("Install {}", self.language.package(need));
            bar = bar.with_choice(says, format!("Runs `{command}` in a terminal"), Variant::Secondary);
        }
        if self.run {
            bar = bar.with_choice("Run", "", Variant::Go);
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_versions() {
        assert_eq!(short_version("Python 3.12.4\n"), "3.12");
        assert_eq!(short_version("clang version 18.1.8"), "18.1");
        assert_eq!(short_version("9.0.101"), "9.0");
        assert_eq!(short_version("no number here"), "");
    }

    #[test]
    fn knows_languages_by_extension() {
        assert_eq!(Language::of_path(Path::new("a.PY")), Some(Language::Python));
        assert_eq!(Language::of_path(Path::new("a.hor")), Some(Language::Hidl));
        assert_eq!(Language::of_path(Path::new("a.txt")), None);
    }

    #[test]
    fn the_button_says_what_it_installs_and_how() {
        let mut model = Readiness { current: Some(Language::Rust), ..Readiness::default() };
        model.take(Language::Rust, Report { runner: Some("1.90".to_owned()), helper: false });
        let line = model.compose().expect("a line");
        assert_eq!(line.text, "Rust 1.90 found \u{b7} Ready to run \u{b7} Without rust-analyzer there are no suggestions");
        assert_eq!(line.bar().choices().collect::<Vec<_>>(), ["Install rust-analyzer", "Run"]);
        let meant = [Pressed::Choice(0), Pressed::Choice(1), Pressed::Closed].map(|pressed| line.meant(pressed));
        assert_eq!(meant, [Some(Pick::Install), Some(Pick::Run), Some(Pick::Close)]);
        assert_eq!(model.take_installed(), None);
        model.take(Language::Rust, Report { runner: Some("1.90".to_owned()), helper: true });
        assert_eq!(model.take_installed(), Some(Language::Rust));
        assert_eq!(model.take_installed(), None);
    }

    #[test]
    fn no_system_is_offered_the_command_of_another() {
        use super::managers::{Manager, install_command};

        let managers = [
            (Manager::Apt, "sudo apt-get "),
            (Manager::Dnf, "sudo dnf "),
            (Manager::Pacman, "sudo pacman "),
            (Manager::Zypper, "sudo zypper "),
            (Manager::Brew, "brew "),
        ];
        for (manager, begins) in managers {
            for need in [Need::Runner, Need::Helper] {
                for language in [Language::Python, Language::C, Language::Cpp] {
                    let command = install_command(Some(manager), language, need).expect("a command");
                    assert!(command.starts_with(begins), "{command}");
                }
                assert!(!install_command(Some(manager), Language::Rust, need).expect("a command").contains("winget"));
            }
        }
        assert_eq!(install_command(None, Language::C, Need::Runner), None);
        if cfg!(not(windows)) {
            let all = [Language::Python, Language::C, Language::Cpp, Language::CSharp, Language::Rust, Language::Hidl];
            let offered = all.iter().flat_map(|language| [Need::Runner, Need::Helper].map(|need| language.install_command(need)));
            assert!(offered.flatten().all(|command| !command.contains("winget")));
        }
    }

    /// npm writes no program but a script, which Windows doesn't start by its bare name.
    #[test]
    fn every_server_offered_here_is_the_one_hex_starts() {
        let catalog = crate::tools::catalog::ServerCatalog::default();
        for language in [Language::Python, Language::C, Language::CSharp, Language::Rust] {
            let spec = (catalog.servers().iter()).find(|spec| spec.name == language.server_name());
            let command = spec.map(|spec| spec.command.as_str());
            assert_eq!(command, language.helpers().first().copied(), "{language:?}");
        }
    }

    #[test]
    fn says_what_is_missing_and_goes_away_when_nothing_is() {
        let mut model = Readiness {
            current: Some(Language::C),
            ..Readiness::default()
        };
        model.reports[Language::C.index()] = Some(Report {
            runner: None,
            helper: false,
        });
        model.line = model.compose();
        let line = model.line().expect("a line");
        assert_eq!(line.text, "No C compiler found");
        assert_eq!(line.add, Some(Need::Runner));
        assert!(matches!(
            model.handle(Pressed::Choice(0)),
            Some(ReadinessEvent::Install { .. })
        ));
        assert!(model.line().expect("installing").installing);
        model.take(
            Language::C,
            Report {
                runner: Some("18.1".to_owned()),
                helper: true,
            },
        );
        assert_eq!(model.compose(), None);
    }
}
