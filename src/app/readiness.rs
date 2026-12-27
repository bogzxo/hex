//! The quiet readiness line above open code (`O2`, `N1`): `Python 3.12 found · Ready to run · Without
//! pyright there are no suggestions`, or `No C compiler found`, with one button that installs what is
//! missing, a progress bar while that runs, and nothing at all once everything is there.
//!
//! [`Readiness`] is the model: it looks for each language's tools once a session, off the UI
//! thread. [`ReadinessBar`] is the widget that draws what the model says. The host owns the
//! placement and carries out [`ReadinessEvent`]s; nothing here installs or runs anything.

use std::cell::Cell;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use glam::{Vec2, vec2};
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use crate::tools::catalog::locate_on_path;
use crate::tools::programs::{self, Real};

/// The bar's height.
pub const BAR_H: f32 = 30.0;

/// [`Action::Custom`] names the bar emits.
pub const ACTION_ADD: &str = "readiness.add";
pub const ACTION_RUN: &str = "readiness.run";
pub const ACTION_DISMISS: &str = "readiness.dismiss";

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

    /// The command that installs the compiler or interpreter on Windows, to be run where the
    /// user can watch it.
    #[must_use]
    pub const fn install_command(self, need: Need) -> Option<&'static str> {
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

    /// Whether the host has to keep frames coming (a check is running or something installs).
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.probing.is_empty() || self.installing.is_some()
    }

    /// What was found for the language of a file, its runner and maybe what gives suggestions.
    /// A search that is still under way doesn't come back later with something else.
    #[cfg(test)]
    pub fn found(&mut self, file: &Path, helper: bool) {
        let language = Language::of_path(file).expect("a language HexRS knows");
        self.probing.retain(|(searched, _)| *searched != language);
        self.reports[language.index()] = Some(Report { runner: Some("1.0".to_owned()), helper });
        self.line = self.compose();
    }

    /// A click on the bar. `name` is the [`Action::Custom`] it emitted.
    pub fn handle(&mut self, name: &str) -> Option<ReadinessEvent> {
        let line = self.line.as_ref()?;
        let language = line.language;
        let event = match name {
            ACTION_ADD => {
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
            ACTION_RUN => ReadinessEvent::Run,
            ACTION_DISMISS => {
                self.dismissed[language.index()] = true;
                ReadinessEvent::Dismissed
            }
            _ => return None,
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
        let (tx, rx) = mpsc::channel();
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Add,
    Run,
    Close,
}

/// The bar. Give it the model's line with [`Self::set_line`] and hide it when there is none.
#[derive(Default)]
pub struct ReadinessBar {
    text: String,
    /// What the button installs and with which command, and how wide its text was painted.
    add: Option<(String, &'static str)>,
    add_width: Cell<f32>,
    run: bool,
    installing: bool,
    /// Where the progress bar's moving part is, 0..1.
    phase: f32,
    hover: Option<Spot>,
}

impl ReadinessBar {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_line(&mut self, line: &ReadinessLine) {
        line.text.clone_into(&mut self.text);
        self.add = line.add.and_then(|need| {
            let command = line.language.install_command(need)?;
            Some((format!("Install {}", line.language.package(need)), command))
        });
        self.run = line.run;
        self.installing = line.installing;
    }

    fn close_rect(bounds: Rect) -> Rect {
        Rect::new(bounds.x + bounds.width - 28.0, bounds.y + 5.0, 20.0, 20.0)
    }

    /// The Run button and the Add button, from the right.
    fn buttons(&self, bounds: Rect) -> (Option<Rect>, Option<Rect>) {
        let mut right = Self::close_rect(bounds).x - 8.0;
        let mut place = |width: f32| {
            right -= width;
            let rect = Rect::new(right, bounds.y + 4.0, width, 22.0);
            right -= 8.0;
            rect
        };
        let run = self.run.then(|| place(64.0));
        let add = self.add.as_ref().map(|_| place(self.add_width.get().max(48.0) + 24.0));
        (run, add)
    }

    fn spot(&self, bounds: Rect, point: Vec2) -> Option<Spot> {
        let (run, add) = self.buttons(bounds);
        if Self::close_rect(bounds).contains(point) {
            Some(Spot::Close)
        } else if run.is_some_and(|r| r.contains(point)) {
            Some(Spot::Run)
        } else if add.is_some_and(|r| r.contains(point)) {
            Some(Spot::Add)
        } else {
            None
        }
    }
}

impl Widget for ReadinessBar {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        vec2(available.x, BAR_H)
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.spot(bounds, point).map(|_| Cursor::Pointer)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        match (self.spot(bounds, point)?, &self.add) {
            (Spot::Add, Some((_, command))) => Some(format!("Runs `{command}` in a terminal")),
            _ => None,
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.installing {
            self.phase = (self.phase + dt * 0.8).fract();
            ctx.redraw();
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (font, theme, b) = (ctx.font, ctx.theme, ctx.bounds);
        let px = 12.5;
        ctx.canvas.fill_rect(b, theme.elevated);
        ctx.canvas.fill_rect(
            Rect::new(b.x, b.y + b.height - 1.0, b.width, 1.0),
            theme.hairline(),
        );
        let text_y = b.y + (b.height - font.line_height(px)) * 0.5;
        ctx.canvas
            .text(font, &self.text, vec2(b.x + 14.0, text_y), px, theme.muted);

        if let Some((label, _)) = &self.add {
            self.add_width.set(font.measure(label, px).x);
        }
        let (run, add) = self.buttons(b);
        if let Some(r) = run {
            let alpha = if self.hover == Some(Spot::Run) {
                1.0
            } else {
                0.9
            };
            ctx.canvas
                .rounded_rect(r, 5.0, theme.success.with_alpha(alpha));
            ctx.canvas.text(
                font,
                "\u{25b6} Run",
                vec2(r.x + 12.0, r.y + (r.height - font.line_height(px)) * 0.5),
                px,
                theme.background,
            );
        }
        if let (Some(r), Some((label, _))) = (add, &self.add) {
            let fill = if self.hover == Some(Spot::Add) {
                theme.hover
            } else {
                theme.background
            };
            ctx.canvas.rounded_rect(r, 5.0, fill);
            ctx.canvas.stroke_rect(r, 5.0, 1.0, theme.accent);
            let width = font.measure(label, px).x;
            ctx.canvas.text(
                font,
                label,
                vec2(
                    r.x + (r.width - width) * 0.5,
                    r.y + (r.height - font.line_height(px)) * 0.5,
                ),
                px,
                theme.text,
            );
        }
        let close = Self::close_rect(b);
        if self.hover == Some(Spot::Close) {
            ctx.canvas.rounded_rect(close, 4.0, theme.hover);
        }
        ctx.canvas
            .text(font, "\u{d7}", vec2(close.x + 6.0, text_y), px, theme.muted);

        if self.installing {
            // How long it takes is not known, so a part of the line moves.
            let width = b.width * 0.25;
            let x = b.x + (b.width + width) * self.phase - width;
            let left = x.max(b.x);
            let right = (x + width).min(b.x + b.width);
            if right > left {
                ctx.canvas.fill_rect(
                    Rect::new(left, b.y + b.height - 2.0, right - left, 2.0),
                    theme.accent,
                );
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let hover = self.spot(ctx.bounds, p.position);
                if hover != self.hover {
                    self.hover = hover;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                if let Some(spot) = self.spot(ctx.bounds, p.position) {
                    let name = match spot {
                        Spot::Add => ACTION_ADD,
                        Spot::Run => ACTION_RUN,
                        Spot::Close => ACTION_DISMISS,
                    };
                    ctx.emit(Action::Custom(name.to_owned()));
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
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
        let mut bar = ReadinessBar::new();
        bar.set_line(&line);
        let (label, command) = bar.add.as_ref().expect("a button");
        assert_eq!(label, "Install rust-analyzer");
        let bounds = Rect::new(0.0, 0.0, 900.0, BAR_H);
        let button = bar.buttons(bounds).1.expect("a button");
        assert!(bar.tooltip_at(bounds, button.center()).is_some_and(|tip| tip.contains(command)));
        assert_eq!(model.take_installed(), None);
        model.take(Language::Rust, Report { runner: Some("1.90".to_owned()), helper: true });
        assert_eq!(model.take_installed(), Some(Language::Rust));
        assert_eq!(model.take_installed(), None);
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
            model.handle(ACTION_ADD),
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
