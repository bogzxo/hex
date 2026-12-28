//! The start screen as a part of the app: what it is told of the projects somebody worked on, what becomes of a press on it, and
//! the notes and images of the projects that it shows later.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon::prelude::*;
use horizon_ui::WidgetId;
use horizon_ui::commands::Choice;
use horizon_ui::look::{Family, Icon};
use horizon_ui::start_page::{StartArt, StartBrand};

use super::HexApp;
use super::dawn_extras::lessons::{LESSON_FIELD, LESSON_SAMPLE, LESSON_SCRIPT, find_field};
use super::dawn_extras::{DawnPick, data_folder};
use crate::bridge::AppAction;
use crate::hidl_project::samples::text_of;
use crate::modules::ModuleId;
use crate::start_screen::looking::{Looking, Seen, excerpt_of};
use crate::start_screen::notes::{Notes, ProjectNote};
use crate::start_screen::{Card, Line, Page, StartScreen, Steps, Wish};
use crate::words::{ago, counted, local_time, when};

/// The large card and the small ones below it.
const CARDS: usize = 4;
/// How often the note of an open project is written, if there is something new.
const NOTED_EVERY: Duration = Duration::from_secs(60);
/// How long a scene has to stand still before an image is taken of it, and how long if something in it is chosen, whose outline
/// would be on the image.
const STILL: [Duration; 2] = [Duration::from_secs(3), Duration::from_secs(12)];
/// How long after one the next image is taken at the earliest.
const AGAIN: Duration = Duration::from_secs(30);
/// What stands over the edges of a scene, at the left and right, at the top, and at the bottom.
const OVER_IT: [f32; 3] = [8.0, 64.0, 40.0];

/// What the screen was made from.
#[derive(Debug, Clone, Default, PartialEq)]
struct Told {
    shown: Vec<PathBuf>,
    /// Grows with everything that was found out about them.
    found: usize,
    projects: usize,
    minute: i64,
    steps: Option<Steps>,
    keys: Vec<String>,
    code: String,
    has_installer: bool,
}

/// The scene that stands still at the moment.
struct Still {
    seen: u64,
    since: Instant,
}

#[derive(Default)]
pub(super) struct StartState {
    looking: Looking,
    /// What is known of those on show.
    seen: HashMap<PathBuf, Seen>,
    found: usize,
    told: Option<Told>,
    /// It was there when the window was laid out last.
    is_there: bool,
    noted: Option<(Instant, ProjectNote)>,
    still: Option<Still>,
    /// What was kept of projects that nobody can go back to is gone.
    is_tidy: bool,
    /// The last image: of which project, what it shows, when it was taken, and whether nothing in it was chosen.
    taken: Option<(PathBuf, u64, Instant, bool)>,
}

fn notes() -> Option<Notes> {
    data_folder("projects").map(Notes::new)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// The folder something is in, with a short sign for the user's own.
fn folder_of(path: &Path) -> String {
    let folder = path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
    let folder = folder.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(folder);
    let home = std::env::home_dir().map(|home| home.display().to_string()).filter(|home| !home.is_empty());
    match home.and_then(|home| folder.strip_prefix(&home).map(str::to_owned)) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("~{rest}"),
        _ => folder,
    }
}

fn ago_of(seconds: i64) -> String {
    local_time(seconds).map(|at| ago(at, chrono::Local::now().naive_local())).unwrap_or_default()
}

fn when_of(seconds: i64) -> String {
    local_time(seconds).map(|at| when(at, chrono::Local::now().naive_local())).unwrap_or_default()
}

fn listed(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
}

/// What the cards say of a project that was left as `note` tells, the short words and those of the large card.
fn words_of(note: &ProjectNote) -> [String; 2] {
    let front = note.front.as_deref().map(name_of).unwrap_or_default();
    let place = if note.errors > 0 {
        counted(note.errors, "error")
    } else if !front.is_empty() && !note.in_engine && note.line > 1 {
        format!("line {}", note.line)
    } else {
        String::new()
    };
    let open = if front.is_empty() { String::new() } else { format!("{front} is open") };
    let git = match (note.changes, note.branch.as_str()) {
        (_, "") => String::new(),
        (0, branch) => format!("no changes on {branch}"),
        (changes, branch) => format!("{} on {branch}", counted(changes, "change")),
    };
    [listed([front, place.clone(), when_of(note.left)]), listed([open, place, git, ago_of(note.left)])]
}

/// The card of a project or a file, with what was found out about it so far.
fn card_of(path: &Path, seen: &Seen, has_engine: bool) -> Card {
    let known = seen.clone();
    let mut does = Vec::new();
    let (says, says_large);
    if known.is_gone {
        says = "isn't there any more".to_owned();
        says_large = format!("{} isn't there any more", path.display());
        does.push(AppAction::OpenFile(path.to_path_buf()));
    } else if let Some(note) = &known.note {
        [says, says_large] = words_of(note);
        does.push(AppAction::OpenFolder(path.to_path_buf()));
        if let Some(front) = note.front.as_ref().map(|front| path.join(front)) {
            let line = note.line.saturating_sub(1);
            does.push(AppAction::OpenFileAt { path: front, line: if note.in_engine { 0 } else { line }, column: 0 });
            if note.in_engine && has_engine {
                does.push(AppAction::RunCommand("engine.open_in_engine".to_owned()));
            }
        }
    } else {
        let is_told = !known.is_folder && known.changed > 0;
        let changed = if is_told { when_of(known.changed) } else { String::new() };
        says = listed([folder_of(path), changed]);
        says_large = says.clone();
        let open = if known.is_folder { AppAction::OpenFolder } else { AppAction::OpenFile };
        does.push(open(path.to_path_buf()));
    }
    let art = match (known.image, known.excerpt) {
        (Some(image), _) => StartArt::Image(image),
        (None, Some(excerpt)) => StartArt::Code(excerpt),
        (None, None) if known.is_folder => StartArt::Sign(Icon::FOLDER, Family::Other),
        (None, None) => StartArt::Sign(Icon::FILE, Family::Other),
    };
    Card {
        name: name_of(path),
        says,
        says_large,
        button: if known.is_folder { "Go On" } else { "Open" }.to_owned(),
        art,
        tip: path.display().to_string(),
        does: Wish::Do(does),
        forget: Some(("Remove from Recent".to_owned(), Wish::Forget(path.to_path_buf()))),
    }
}

/// What there is to begin with for somebody who has opened nothing yet.
fn first_cards(has_engine: bool) -> Vec<Card> {
    let run = |command: &str| Wish::from(AppAction::RunCommand(command.to_owned()));
    let card = |name: &str, [says, says_large]: [&str; 2], button: &str, art, does| Card {
        name: name.to_owned(),
        says: says.to_owned(),
        says_large: says_large.to_owned(),
        button: button.to_owned(),
        art,
        tip: String::new(),
        does,
        forget: None,
    };
    let code = |file: &str, text: &str, line| StartArt::Code(Arc::new(excerpt_of(Path::new(file), text, line)));
    let mut cards = Vec::new();
    // The number that the lesson is about, as it stands in the game that it opens.
    if has_engine && let Some(lesson) = text_of(LESSON_SAMPLE, LESSON_SCRIPT) {
        cards.push(card(
            "Make it jump higher",
            ["one number in a small game", "Change one number in a small game and watch what becomes of it, in about a minute"],
            "Start",
            code(LESSON_SCRIPT, &lesson, find_field(lesson.lines(), LESSON_FIELD).map(|field| field.line)),
            run("welcome.step.lesson"),
        ));
    }
    let write = ["Python, C, C# or HIDL", "A file with a few lines that run, in Python, C, C# or HIDL"];
    cards.push(card("Write code", write, "Begin", code("hello.py", FIRST_PROGRAM, None), run("welcome.write")));
    let new = ["a game, an app or a library", "A game, an app, a program for the terminal or a library"];
    cards.push(card("New project", new, "Begin", StartArt::Sign(Icon::ADD, Family::Other), run("project.new")));
    let folder = ["with its languages, Git and tasks", "Hex finds its languages, Git and its tasks"];
    cards.push(card("Open a folder", folder, "Open", StartArt::Sign(Icon::FOLDER, Family::Other), AppAction::OpenFolderDialog.into()));
    cards
}

const FIRST_PROGRAM: &str = "\
name = \"world\"
print(f\"Hello, {name}!\")

for number in range(1, 11):
    square = number * number
    print(f\"{number} times {number} is {square}\")
";

impl HexApp {
    /// What the cards are about, the last one first. While a folder is open these are its files, and the other projects.
    fn start_shown(&self) -> Vec<PathBuf> {
        let recent = &self.session_state.controller;
        let (folders, files) = (recent.recent_folders().entries(), recent.recent_files().entries());
        let open = self.workspace_folders();
        let is_in = |folders: &[PathBuf], path: &Path| folders.iter().any(|folder| path.starts_with(folder));
        let mine = files.iter().filter(|file| is_in(&open, file));
        let others = folders.iter().filter(|folder| !open.contains(folder));
        // A file of a project that has a card is on that one.
        let alone = files.iter().filter(|file| !is_in(&open, file) && !is_in(folders, file));
        mine.chain(others).chain(alone).take(CARDS).cloned().collect()
    }

    /// The next of the first steps, `None` once all are done or if somebody doesn't want to see them.
    fn start_steps(&self) -> Option<Steps> {
        let settings = self.settings.borrow();
        if settings.welcome_checklist_hidden {
            return None;
        }
        let marked = |step: &str| settings.welcome_done.split(',').any(|done| done == step);
        let has_look = !settings.preset.is_empty() && settings.preset != crate::theme::USUAL_LOOK;
        let has_agents = self.module_enabled(ModuleId::Agentic);
        let steps = [
            ("run", true, self.dawn_ran_program(), "Run a first program", "Three lines that are there already, and the button that runs them"),
            (
                "lesson",
                self.module_enabled(ModuleId::Engine),
                marked("lesson"),
                "Change one number, watch the jump go higher",
                "A small game that takes what you type while it runs",
            ),
            ("look", true, marked("look") || has_look, "Choose how Hex looks", "Theme, material and size"),
            ("servers", true, marked("servers"), "Set up your languages", "Which of them are ready, and what the others need"),
            ("agents", has_agents, marked("agents"), "Meet the agents", "Start a chat with one, or leave them off"),
        ];
        let steps: Vec<_> = steps.into_iter().filter(|(_, is_there, ..)| *is_there).collect();
        let done = steps.iter().filter(|(_, _, is_done, ..)| *is_done).count();
        let (id, _, _, next, tip) = *steps.iter().find(|(_, _, is_done, ..)| !is_done)?;
        let command = if id == "run" { "welcome.run_first".to_owned() } else { format!("welcome.step.{id}") };
        Some(Steps {
            title: "First steps".to_owned(),
            done,
            of: steps.len(),
            next: next.to_owned(),
            tip: tip.to_owned(),
            does: AppAction::RunCommand(command).into(),
            hide: Some(("Hide First Steps".to_owned(), Wish::HideSteps)),
        })
    }

    /// Tells the screen what there is to show, if something of it is new. It costs nothing while the screen isn't there.
    pub(super) fn start_feed(&mut self) {
        let Some(root) = self.welcome.root() else {
            return;
        };
        if !self.welcome_belongs_in_center() || self.mode_covers_workbench() {
            return;
        }
        let shown = self.start_shown();
        let keys = |command: &str| {
            let bindings = self.keybindings.borrow();
            crate::settings::keys_shown(super::commands::shortcut_for_command_id(command, &bindings).unwrap_or_default())
        };
        let told = Told {
            found: self.start.found,
            projects: self.session_state.controller.recent_folders().entries().len(),
            minute: now() / 60,
            steps: self.start_steps(),
            keys: ["file.new", "file.open_folder", "file.open", "view.settings", "file.open_recent"].map(keys).into(),
            code: self.settings.borrow().code_font.clone(),
            has_installer: self.updates.has_installer(),
            shown,
        };
        if self.start.told.as_ref() == Some(&told) {
            return;
        }
        let is_new_list = self.start.told.as_ref().is_none_or(|before| before.shown != told.shown);
        if is_new_list {
            self.start_look(&told.shown);
        }
        let page = self.start_page(&told);
        let font = self.theme.code_font_face();
        if let Some(screen) = self.ui.get_mut::<StartScreen>(root) {
            screen.set_code_font(font);
            screen.show(page);
        }
        self.start.told = Some(told);
    }

    /// Asks the disk about those that are on show now. Whether one is a file or a folder is known before it answers, so a card
    /// that somebody presses right away opens the right way.
    fn start_look(&mut self, shown: &[PathBuf]) {
        self.start.seen.retain(|path, _| shown.contains(path));
        let folders = self.session_state.controller.recent_folders().entries();
        for path in shown {
            let begins = || Seen { is_folder: folders.contains(path), ..Seen::default() };
            self.start.seen.entry(path.clone()).or_insert_with(begins);
        }
        let Some(notes) = notes() else {
            return;
        };
        for path in shown {
            self.start.looking.ask(&notes, path.clone(), self.tools.debug.waker());
        }
    }

    fn start_page(&self, told: &Told) -> Page {
        let [new_file, open_folder, open_file, settings, recent] = told.keys.as_slice() else {
            return Page::default();
        };
        let run = |command: &str| Wish::from(AppAction::RunCommand(command.to_owned()));
        let has_engine = self.module_enabled(ModuleId::Engine);
        let cards = if told.shown.is_empty() {
            first_cards(has_engine)
        } else {
            let seen = |path| Some((path, self.start.seen.get(path)?));
            told.shown.iter().filter_map(seen).map(|(path, seen)| card_of(path, seen, has_engine)).collect()
        };
        let all = Line::new(Icon::FOLDER, format!("{} in all", counted(told.projects, "project")), run("file.open_recent"));
        let news = format!("New in {}", crate::SHORT_VERSION);
        let modules = told.has_installer.then(|| Line::new(Icon::REFRESH, "Modules and Updates...", run("help.modules")));
        Page {
            brand: StartBrand {
                icon: Some(crate::look::mark::ICON.clone()),
                name: "Hex".to_owned(),
                name_end: "RS".to_owned(),
                version: crate::SHORT_VERSION.to_owned(),
            },
            things: vec![
                Line::new(Icon::FILE, "New File", AppAction::NewFile.into()).with_keys(new_file.clone()),
                Line::new(Icon::ADD, "New Project...", run("project.new")),
                Line::new(Icon::FOLDER, "Open Folder...", AppAction::OpenFolderDialog.into()).with_keys(open_folder.clone()),
                Line::new(Icon::FILES, "Open File...", AppAction::OpenFileDialog.into()).with_keys(open_file.clone()),
                Line::new(Icon::BRANCH, "Clone Repository...", run("vcs.clone")),
            ],
            steps: told.steps.clone(),
            more: [
                Some(Line::new(Icon::INFO, news, run("help.release_notes"))),
                modules,
                Some(Line::new(Icon::GEAR, "Settings", AppAction::OpenSettings.into()).with_keys(settings.clone())),
            ]
            .into_iter()
            .flatten()
            .collect(),
            cards,
            all: (told.projects > 0).then(|| all.with_keys(recent.clone())),
            hint: "Drop a file or folder here to open it".to_owned(),
        }
    }

    /// Does what was pressed on the screen. `true` if `widget` is the screen.
    pub(super) fn start_handle_action(&mut self, widget: WidgetId) -> bool {
        if self.welcome.root() != Some(widget) {
            return false;
        }
        let wishes = self.ui.get_mut::<StartScreen>(widget).map(StartScreen::take).unwrap_or_default();
        for wish in wishes {
            match wish {
                Wish::Do(does) => self.queue.extend(does),
                Wish::HideSteps => {
                    self.settings.borrow_mut().welcome_checklist_hidden = true;
                    self.welcome_save();
                    self.set_status("The first steps are hidden. The guide in the menu Help has them too.", false);
                }
                Wish::Forget(path) => {
                    self.session_state.controller.forget_recent(&path);
                    self.start_forget(Some(&path));
                    self.refresh_welcome_recents();
                }
            }
        }
        self.start_feed();
        true
    }

    /// The languages a first program can be written in.
    pub(super) fn start_pick_language(&mut self) {
        let row = |name: &str, extension: &str| {
            (Choice::new("", name), DawnPick::Run(format!("welcome.write.{extension}")))
        };
        let rows = vec![row("Python", "py"), row("C", "c"), row("C#", "cs"), row("HIDL", "hor")];
        self.dawn_pick("Select a language to begin with", rows);
    }

    /// The screen that comes back shows what was closed a moment ago, and not what there was to show before.
    pub(super) fn start_comes_or_goes(&mut self, is_there: bool) {
        if std::mem::replace(&mut self.start.is_there, is_there) || !is_there {
            return;
        }
        self.start_feed();
        // At the start the files of the last session come first.
        if self.deferred_startup_done {
            self.start_take_keyboard();
        }
    }

    /// The keyboard belongs to the screen when nothing else has it, so Enter goes on with the last project.
    pub(super) fn start_take_keyboard(&mut self) {
        let Some(root) = self.welcome.root() else {
            return;
        };
        let is_free = self.ui.focused().is_none_or(|id| Some(id) == self.workbench_host);
        if is_free && self.ui.is_visible(root) && self.keyboard_pane().is_none() {
            self.ui.set_focus(Some(root));
        }
    }

    /// Every frame: what was found out about the projects on show, and what is to be kept of the one that is open.
    pub(super) fn start_tick(&mut self) {
        if !self.engine_on_show() {
            self.start.still = None;
        }
        if self.deferred_startup_done && !self.start.is_tidy {
            self.start.is_tidy = true;
            self.start_forget(None);
        }
        let mut is_new = false;
        for (path, mut seen) in self.start.looking.take() {
            // Of a folder on a stick that isn't plugged in the disk can't say what it is.
            seen.is_folder |= self.start.seen.get(&path).is_some_and(|before| before.is_folder);
            self.start.seen.insert(path, seen);
            is_new = true;
        }
        if is_new {
            self.start.found += 1;
            self.start_feed();
        }
        let due = self.start.noted.as_ref().is_none_or(|(at, _)| at.elapsed() >= NOTED_EVERY);
        if due && let Some(note) = self.start_note() {
            let is_same = self.start.noted.as_ref().is_some_and(|(_, before)| before.says_the_same(&note));
            if !is_same && let Some(notes) = notes() {
                let kept = note.clone();
                // A slow disk mustn't hold up the frame.
                let _ = std::thread::Builder::new().name("hex-project-note".to_owned()).spawn(move || notes.keep(&kept));
            }
            self.start.noted = Some((Instant::now(), note));
        }
    }

    /// How long until the screen says other times, or until what somebody did since is noted of the open project.
    pub(super) fn start_waits(&self) -> Option<Duration> {
        if self.start.is_there {
            return Some(Duration::from_secs(60 - now().rem_euclid(60).unsigned_abs()));
        }
        let (at, _) = self.start.noted.as_ref().filter(|_| self.primary_root().is_some())?;
        (self.stirred_at > *at).then(|| NOTED_EVERY.saturating_sub(at.elapsed()))
    }

    /// How the open project is at the moment.
    fn start_note(&mut self) -> Option<ProjectNote> {
        let folder = self.primary_root()?;
        let scene = self.engine_scene_in_front();
        let in_engine = scene.is_some();
        let code = || self.editor.active_tab().filter(|tab| !tab.is_diff()).and_then(|tab| tab.path()).map(Path::to_path_buf);
        let front = scene.or_else(code).and_then(|path| path.strip_prefix(&folder).ok().map(Path::to_path_buf));
        let line = if in_engine || front.is_none() { 0 } else { self.start_line() };
        Some(ProjectNote {
            left: now(),
            front,
            line,
            in_engine,
            branch: self.vcs_branch(),
            changes: self.vcs_changes(),
            errors: self.status.errors,
            folder,
        })
    }

    fn start_line(&mut self) -> usize {
        self.read_active_editor(|_, code| code.caret_position().line + 1).unwrap_or(0)
    }

    /// Keeps how the open project is before another one is opened or Hex closes.
    pub(super) fn start_keep_note(&mut self) {
        let (Some(note), Some(notes)) = (self.start_note(), notes()) else {
            return;
        };
        self.start.seen.remove(&note.folder);
        // It is only for the start screen, so nobody is told if it can't be kept.
        let _ = notes.keep(&note);
        self.start.noted = None;
        self.start.told = None;
    }

    /// Takes away what was kept of `gone` and of every project that isn't among the last ones any more.
    pub(super) fn start_forget(&self, gone: Option<&Path>) {
        let Some(notes) = notes() else {
            return;
        };
        let folders = self.session_state.controller.recent_folders().entries();
        let left: Vec<_> = folders.iter().filter(|folder| Some(folder.as_path()) != gone).cloned().collect();
        // Nobody waits for it, and what couldn't be taken away now is the next time.
        let _ = std::thread::Builder::new().name("hex-project-notes".to_owned()).spawn(move || notes.keep_only(&left));
    }

    /// Takes an image of the scene in the Engine once it stands still, for the card of its project. `size` is that of the window
    /// `c` belongs to. Says when to look again.
    pub(super) fn start_watch_scene(&mut self, c: &mut SceneContext<'_>, size: Vec2) -> Option<Duration> {
        let scene = self.engine_stands_still().zip(self.primary_root());
        let Some((scene, project)) = scene else {
            self.start.still = None;
            return None;
        };
        if self.start.still.as_ref().is_none_or(|still| still.seen != scene.seen) {
            self.start.still = Some(Still { seen: scene.seen, since: Instant::now() });
        }
        let since = self.start.still.as_ref()?.since;
        let mut wait = STILL[usize::from(!scene.is_clear)].saturating_sub(since.elapsed());
        if let Some((of, seen, at, was_clear)) = &self.start.taken
            && *of == project
        {
            // One with an outline in it never takes the place of one without.
            if *seen == scene.seen || *was_clear && !scene.is_clear {
                return None;
            }
            wait = wait.max(AGAIN.saturating_sub(at.elapsed()));
        }
        if !wait.is_zero() {
            return Some(wait);
        }
        if self.engine_is_covered(scene.area) {
            return Some(STILL[0]);
        }
        self.start.taken = Some((project.clone(), scene.seen, Instant::now(), scene.is_clear));
        let notes = notes()?;
        let [side, above, below] = OVER_IT;
        let area = scene.area.inset(Insets::new(side, above, side, below));
        c.commands.capture_pixels(move |frame| {
            let Ok(frame) = frame else {
                return;
            };
            let work = move || {
                let scale = frame.width as f32 / size.x.max(1.0);
                let part = [area.x, area.y, area.width, area.height].map(|side| (side * scale).max(0.0) as u32);
                notes.keep_image(&project, &frame, part)
            };
            // An image that can't be kept leaves the card without one.
            let _ = std::thread::Builder::new().name("hex-project-image".to_owned()).spawn(work);
        });
        None
    }
}

#[cfg(test)]
#[path = "start_tests.rs"]
mod tests;
