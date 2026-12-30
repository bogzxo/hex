//! New Project in the File menu. Horizon UI has the form and `crate::new_project` the table of languages and types, and here the
//! two come together. The programs of the languages, the folder and the files of the project are looked after on threads, so the
//! window opens at once and never waits for a slow disk or a program that thinks about its version.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::Vec2;
use horizon::graphics::{Filter, Image};
use horizon::ui::FloatingWindow;
use horizon::ui::file_browser::FileDialogRequest;
use horizon_ui::look::files::kind_of;
use horizon_ui::new_project::{
    MissingTool, NewProject, OptionValue, PlaceSays, ProjectDownload, ProjectFact, ProjectForm, ProjectFormEvent, ProjectLanguage, ProjectOption,
    ProjectProgress, ProjectType, SaysOf, Thumbnail,
};
use horizon_ui::theme::Tone;
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};

use super::HexApp;
use super::updates::Offered;
use super::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::write_atomic;
use crate::hidl_project::TypingMode;
use crate::hidl_project::samples::{find_sample, is_installed};
use crate::modules::ModuleId;
use crate::tools::tasks::{HexTask, TaskGroup, TaskPlan, TaskTerminal, chain_command_line};
use crate::new_project::{self as projects, Choice, Found, Goes, Group, Made, Order, Place, Table, Tool};

const LEAST: Vec2 = Vec2::new(720.0, 420.0);
const SIZE: Vec2 = Vec2::new(1140.0, 600.0);
/// What a project is called until somebody writes a name.
const NAME: &str = "my_project";
/// What is made within this time isn't worth a word about how far it is.
const SLOW: Duration = Duration::from_millis(300);
/// In the folder of the settings.
const REMEMBERED: &str = "new_project.json";
/// What stands beside a folder that a project can go into.
pub(super) const FREE: &str = "available";
const GIT: &str = "git";
const NAMESPACE: &str = "namespace";
const TYPING: &str = "typing";
/// Copies the skills that Hex ships into the project, for agents outside of Hex.
const SKILLS: &str = "skills";
/// The tab of the terminal that loads the packages of a new project.
const LOADS_TAB: &str = "new project\ninstall";
/// The thumbnails that types name in the table.
static THUMBNAILS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/src/new_project/thumbnails");

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}

/// What the next project begins with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Remembered {
    /// The folder that the last one went into.
    parent: String,
}

/// How it is with a folder.
struct Seen {
    folder: PathBuf,
    place: Place,
    /// One beside it that is free, if this one isn't.
    instead: Option<PathBuf>,
    /// The repository of Git around it.
    repository: Option<PathBuf>,
}

enum News {
    Tool(String, Found),
    Thumbnail(String, Image),
}

struct Making {
    wanted: NewProject,
    /// The module that is loaded first, and how large it is.
    module: Option<(String, String)>,
    since: Instant,
    result: Receiver<Result<Made, String>>,
    is_stopped: Arc<AtomicBool>,
}

#[derive(Default)]
pub(in crate::app) struct NewProjectState {
    window: Option<Mounted>,
    remembered: Remembered,
    /// The folder that the next project goes into, unless its type belongs into another one.
    usual: String,
    /// By the command that starts the tool.
    tools: HashMap<String, Found>,
    thumbnails: HashMap<String, Image>,
    news: Option<Receiver<News>>,
    /// Nobody has written a name yet, so it may be another one if that folder is taken.
    has_own_name: bool,
    looking: Option<Receiver<Seen>>,
    seen: Option<Seen>,
    making: Option<Making>,
    /// Another window is in front of it, such as the one that sets up tools.
    is_covered: bool,
    /// Also the types that nobody has tried yet.
    pub(in crate::app) shows_all: bool,
}

/// Adds the module of a sample. Whoever stops it keeps what was loaded, and the installer goes on from there the next time.
fn add_module(mut installer: Command, name: &str, is_stopped: &AtomicBool) -> Result<(), String> {
    let failed = |why: &str| format!("Can't download {name}: {why}");
    let mut running = installer.spawn().map_err(|error| failed(&error.to_string()))?;
    let ended = loop {
        if is_stopped.load(Ordering::Relaxed) {
            let _ = running.kill();
            let _ = running.wait();
            return Err(projects::STOPPED.to_owned());
        }
        match running.try_wait().map_err(|error| failed(&error.to_string()))? {
            Some(ended) => break ended,
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    if ended.success() {
        return Ok(());
    }
    let mut why = Vec::new();
    if let Some(mut said) = running.stderr.take() {
        let _ = said.read_to_end(&mut why);
    }
    let why = String::from_utf8_lossy(&why).trim().to_owned();
    Err(failed(if why.is_empty() { "the installer failed" } else { &why }))
}

/// The language of the folder that is open, by what its projects are.
fn facts_of(one: &projects::ProjectType) -> Vec<ProjectFact> {
    let named = [("Run", &one.starts), ("Debug", &one.debugs), ("Tests", &one.tests)];
    let said = named.into_iter().filter(|(_, says)| !says.is_empty());
    said.map(|(name, says)| {
        let (keys, says) = says.strip_prefix("F5 ").map_or(("", says.as_str()), |rest| ("F5", rest));
        ProjectFact { name: name.to_owned(), keys: keys.to_owned(), says: says.to_owned() }
    })
    .collect()
}

impl HexApp {
    pub(super) fn new_project_commands() -> Vec<CommandDescriptor> {
        vec![CommandDescriptor {
            id: "project.new",
            label: "New Project...",
            category: "File",
            shortcut: "",
            action: AppAction::RunCommand("project.new".to_owned()),
        }]
    }

    pub(super) fn new_project_run_command(&mut self, id: &str) -> bool {
        if id == "project.new" {
            self.new_project_open(None);
        }
        id == "project.new"
    }

    /// Opens the window, with a language and one of its types chosen if somebody knows them already.
    pub(in crate::app) fn new_project_open(&mut self, at: Option<(&str, &str)>) {
        let window = match self.new_project_state.window {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("New Project").with_resizable(LEAST).with_own_head().with_dismiss_outside(false);
                let window = mount_window(&mut self.ui, frame, ProjectForm::new(Vec::new(), 0).with_words(projects::word_of));
                let place = self.subwindows_place(SIZE);
                if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
                    frame.place(place);
                }
                self.new_project_state.window = Some(window);
                window
            }
        };
        if !self.window_is_open(window) && self.new_project_state.making.is_none() {
            self.new_project_begin();
        }
        if let (Some((language, one)), Some(form)) = (at, self.new_project_form()) {
            form.open_at(language, Some(one));
        }
        self.window_show(window);
        self.new_project_follow();
    }

    pub(in crate::app) fn new_project_form(&mut self) -> Option<&mut ProjectForm> {
        self.ui.get_mut::<ProjectForm>(self.new_project_state.window?.body)
    }

    /// What was typed for the project before is gone, where it went is not.
    fn new_project_begin(&mut self) {
        let remembered = self.new_project_file().and_then(|file| std::fs::read(file).ok());
        let remembered: Remembered = remembered.and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
        let parent = if remembered.parent.is_empty() {
            // Not among the extensions if one of them is open. Hex would take the next project for one.
            let own = self.extensions_own_root();
            let beside = self.primary_root().and_then(|root| root.parent().map(Path::to_path_buf)).filter(|folder| Some(folder) != own.as_ref());
            beside.or_else(super::dawn_extras::onboarding::starter_folder).map(|folder| folder.to_string_lossy().into_owned())
        } else {
            Some(remembered.parent.clone())
        };
        self.new_project_state.remembered = remembered;
        let parent = parent.unwrap_or_default();
        self.new_project_state.usual.clone_from(&parent);
        (self.new_project_state.has_own_name, self.new_project_state.seen) = (false, None);
        self.new_project_ask_for_news();
        let languages = self.new_project_languages();
        if let Some(form) = self.new_project_form() {
            form.set_languages(languages, 0);
            form.begin(NAME, &parent);
        }
    }

    /// For the driver, with which a type is tried before anybody gets to see it.
    pub fn new_project_shows_all(&mut self) {
        self.new_project_state.shows_all = true;
    }

    /// Opens the window with one of them chosen, by the ids that the table has.
    pub fn new_project_tries(&mut self, language: &str, one: &str) {
        self.new_project_shows_all();
        self.new_project_open(Some((language, one)));
    }

    fn new_project_file(&self) -> Option<PathBuf> {
        Some(self.session_state.controller.paths()?.settings_file.parent()?.join(REMEMBERED))
    }

    /// The sample that a type is made from, if its module has to be loaded first.
    fn new_project_module(&self, one: &projects::ProjectType) -> Option<&Offered> {
        let sample = find_sample(one.hidl.as_deref()?).filter(|sample| !is_installed(sample.slug))?;
        self.updates.offers(sample.module_id)
    }

    /// Something else can be offered now, by a tool that was found or a module that the installer has.
    pub(super) fn new_project_offer_again(&mut self) {
        let languages = self.new_project_languages();
        if let Some(form) = self.new_project_form() {
            form.set_languages(languages, 0);
            self.ui.request_redraw();
        }
    }

    /// What is offered: the types that were tried, without those of modules that are off.
    fn new_project_table(&self) -> Table {
        let mut table = if self.new_project_state.shows_all { projects::table().clone() } else { projects::table().shown() };
        table.keep_samples(|slug| is_installed(slug) || find_sample(slug).is_some_and(|sample| self.updates.offers(sample.module_id).is_some()));
        if !self.module_enabled(ModuleId::Hidl) {
            table.languages.retain(|language| language.id != "hidl");
        }
        table
    }

    fn new_project_languages(&self) -> Vec<ProjectLanguage> {
        self.new_project_table().in_order().into_iter().map(|language| self.new_project_language(language)).collect()
    }

    fn new_project_language(&self, language: &projects::Language) -> ProjectLanguage {
        let found = language.tool.as_ref().and_then(|tool| Some((tool, self.new_project_state.tools.get(&tool.command)?)));
        let (state, tone) = match found {
            Some((_, Found::Missing)) => ("not installed".to_owned(), Tone::Warning),
            Some((_, Found::Without(builder))) => (format!("{builder} not installed"), Tone::Warning),
            Some((tool, Found::Here(Some(version)))) => {
                // Beside its own name a language doesn't say it twice.
                let version = tool.short(version);
                (if tool.name == language.name { version } else { format!("{} {version}", tool.name) }, Tone::Neutral)
            }
            Some((_, Found::Here(None))) => ("installed".to_owned(), Tone::Neutral),
            None => (language.needs.clone(), Tone::Neutral),
        };
        let missing = found.and_then(|(tool, found)| match found {
            Found::Missing => Some(&tool.name),
            Found::Without(builder) => Some(builder),
            Found::Here(_) => None,
        });
        let missing = missing.map(|name| MissingTool {
            title: format!("{name} isn't installed"),
            says: format!("You can still create the project. Running it requires {name}."),
            button: format!("Set Up {name}..."),
        });
        let has_groups = language.types.iter().any(|one| one.group != Group::Plain);
        let group = |group: Group| match group {
            _ if !has_groups => "",
            Group::Plain => "Templates",
            Group::Stacks => "Popular Stacks",
            Group::Games => "Sample Games",
        };
        let has_skills = language.id == "hidl" && !crate::skills::shipped().is_empty();
        let types = language.types.iter().map(|one| {
            let options = one.options.iter().map(|option| match option {
                Choice::Namespace => NAMESPACE.to_owned(),
                Choice::Typing => TYPING.to_owned(),
            });
            let thumbnail = self.new_project_state.thumbnails.get(&one.shows).cloned().map(Thumbnail::Image);
            let letters = || Thumbnail::Letters(if THUMBNAILS.get_file(format!("{}.jpg", one.shows)).is_some() { String::new() } else { one.shows.clone() });
            ProjectType {
                id: one.id.clone(),
                name: one.name.clone(),
                about: one.about.clone(),
                says: one.says.clone(),
                words: one.words.clone(),
                group: group(one.group).to_owned(),
                thumbnail: thumbnail.or_else(|| (!one.shows.is_empty()).then(letters)),
                facts: facts_of(one),
                download: one.download.as_ref().map(|download| ProjectDownload {
                    from: download.from.clone(),
                    says: download.says.clone(),
                    commands: projects::loads_of(one, NAME, "").join("\n"),
                    warns: download.warns.clone(),
                }).or_else(|| {
                    self.new_project_module(one).map(|module| ProjectDownload {
                        from: "github.com".to_owned(),
                        says: format!("Installs the module {}, {}. Remove it in Help > Modules and Updates.", module.name, megabytes(module.load)),
                        commands: format!("HexRS-Setup --quiet --add {}", module.id),
                        warns: String::new(),
                    })
                }),
                later: one.later.clone(),
                options: options.chain([GIT.to_owned()]).chain(has_skills.then(|| SKILLS.to_owned())).collect(),
            }
        });
        let kind = (!language.file.is_empty()).then(|| kind_of(Path::new(&language.file)).0);
        ProjectLanguage {
            id: language.id.clone(),
            name: language.name.clone(),
            letters: Path::new(&language.file).extension().map(|ending| ending.to_string_lossy().into_owned()).unwrap_or_default(),
            ink: kind.map(|kind| kind.color(&self.ui.theme)),
            about: language.known_for(),
            words: language.words.clone(),
            state,
            tone,
            missing,
            types: types.collect(),
        }
    }

    /// Looks for the tools of all languages, each on a thread of its own since one of them can take its time, and for the
    /// thumbnails that weren't there before.
    fn new_project_ask_for_news(&mut self) {
        if self.new_project_state.news.is_some() {
            return;
        }
        let table = self.new_project_table();
        let (send, news) = channel();
        let wake = self.tools.debug.waker();
        let mut commands = HashSet::new();
        for tool in table.languages.iter().filter_map(|language| language.tool.clone()) {
            if commands.insert(tool.command.clone()) {
                let (send, wake) = (send.clone(), wake.clone());
                std::thread::spawn(move || {
                    let _ = send.send(News::Tool(tool.command.clone(), projects::look_for(&tool)));
                    wake.inspect(|wake| wake());
                });
            }
        }
        let shown: HashSet<String> = table.languages.iter().flat_map(|language| &language.types).map(|one| one.shows.clone()).collect();
        let missing: Vec<_> = shown.into_iter().filter(|name| !self.new_project_state.thumbnails.contains_key(name)).collect();
        std::thread::spawn(move || {
            for name in missing {
                let file = THUMBNAILS.get_file(format!("{name}.jpg"));
                if let Some(image) = file.and_then(|file| Image::decode(file.contents(), Filter::Linear).ok()) {
                    let _ = send.send(News::Thumbnail(name, image));
                    wake.iter().for_each(|wake| wake());
                }
            }
        });
        self.new_project_state.news = Some(news);
    }

    /// Per frame while the window is open or something is being made.
    pub(super) fn new_project_tick(&mut self) {
        self.new_project_take_made();
        let Some(window) = self.new_project_state.window.filter(|window| self.window_is_open(*window)) else { return };
        // Whoever comes back from the setup has perhaps installed something.
        let is_covered = self.floating_front() != Some(window.frame);
        if std::mem::replace(&mut self.new_project_state.is_covered, is_covered) && !is_covered {
            self.new_project_ask_for_news();
        }
        self.new_project_take_news();
        for event in self.new_project_form().map(ProjectForm::take_events).unwrap_or_default() {
            match event {
                ProjectFormEvent::Close => self.window_hide(window),
                ProjectFormEvent::Changed => self.new_project_follow(),
                ProjectFormEvent::Browse => self.new_project_browse(),
                ProjectFormEvent::GetTool(language) => {
                    let file = projects::table().language(&language).map(|language| PathBuf::from(&language.file));
                    self.tools_open_setup_of(file.as_deref());
                }
                ProjectFormEvent::CopyCommands(commands) => {
                    self.tools_state.pending_clipboard = Some(commands);
                    self.set_status("Commands copied", false);
                }
                ProjectFormEvent::Create(wanted) => self.new_project_make(wanted),
                ProjectFormEvent::Stop => {
                    if let Some(making) = &self.new_project_state.making {
                        making.is_stopped.store(true, Ordering::Relaxed);
                    }
                }
                ProjectFormEvent::ShowOutput => {}
            }
        }
        self.new_project_look_at_folder();
    }

    fn new_project_take_news(&mut self) {
        let mut has_news = false;
        while let Some(news) = &self.new_project_state.news {
            match news.try_recv() {
                Ok(News::Tool(command, found)) => {
                    has_news |= self.new_project_state.tools.insert(command, found.clone()) != Some(found);
                }
                Ok(News::Thumbnail(name, image)) => {
                    self.new_project_state.thumbnails.insert(name, image);
                    has_news = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.new_project_state.news = None,
            }
        }
        if has_news {
            self.new_project_offer_again();
        }
    }

    /// What goes along with the name, the folder and the type.
    fn new_project_follow(&mut self) {
        self.new_project_follow_type();
        let repository = self.new_project_state.seen.as_ref().and_then(|seen| seen.repository.clone());
        let Some(form) = self.new_project_form() else { return };
        let (name, word) = (form.name().to_owned(), form.word().to_owned());
        let chosen = form.chosen_language().zip(form.chosen_type()).map(|(language, one)| (language.id.clone(), one.id.clone()));
        let git = match form.own_value(GIT) {
            Some(OptionValue::Switch(on)) => *on,
            _ => true,
        };
        let namespace = match form.own_value(NAMESPACE) {
            Some(OptionValue::Text(text)) => text.clone(),
            _ => projects::namespace_of(&name, &word),
        };
        let typing = match form.own_value(TYPING) {
            Some(OptionValue::Choice(_, at)) => *at,
            _ => TypingMode::ALL.iter().position(|mode| *mode == TypingMode::default()).unwrap_or_default(),
        };
        let git = match repository.as_deref().and_then(Path::file_name) {
            Some(around) => {
                let says = format!("inside the repository {}", around.to_string_lossy());
                (OptionValue::Says(says.clone()), says)
            }
            None => (OptionValue::Switch(git), if git { "Git on" } else { "Git off" }.to_owned()),
        };
        // Nobody gets files for agents without having asked for them.
        let skills = matches!(form.own_value(SKILLS), Some(OptionValue::Switch(true)));
        let modes = TypingMode::ALL.iter().map(|mode| mode.label().to_owned()).collect();
        let types = format!("{} typing", TypingMode::ALL[typing].label().to_lowercase());
        for (id, name, (value, short)) in [
            (GIT, "Git", git),
            (NAMESPACE, "Namespace", (OptionValue::Text(namespace.clone()), format!("namespace {namespace}"))),
            (TYPING, "Typing", (OptionValue::Choice(modes, typing), types)),
            (SKILLS, "Agent Skills", (OptionValue::Switch(skills), if skills { "agent skills on" } else { "agent skills off" }.to_owned())),
        ] {
            form.set_option(ProjectOption { id: id.to_owned(), name: name.to_owned(), value, short, is_own: false });
        }
        let one = chosen.and_then(|(language, one)| projects::table().find(&language, &one));
        form.set_files(one.map(|one| projects::files_of(one, &name, &word)).unwrap_or_default());
        self.new_project_say_place();
        self.ui.request_redraw();
    }

    /// An extension goes where Hex starts extensions from, and anything else beside the last project, until somebody writes
    /// another folder.
    fn new_project_follow_type(&mut self) {
        let Some(extensions) = self.extensions_own_root().map(|root| root.to_string_lossy().into_owned()) else { return };
        let usual = self.new_project_state.usual.clone();
        let Some(form) = self.new_project_form() else { return };
        let Some((language, one)) = form.chosen_language().zip(form.chosen_type()) else { return };
        let goes = projects::table().find(&language.id, &one.id).map_or(Goes::Anywhere, |one| one.goes);
        let (from, to) = if goes == Goes::Extensions { (usual, extensions) } else { (extensions, usual) };
        if from != to && Path::new(form.folder()).parent() == Some(Path::new(&from)) {
            form.set_parent(&to);
        }
    }

    /// The folder as it is written now, whole.
    fn new_project_folder(&mut self) -> Option<PathBuf> {
        Some(PathBuf::from(self.new_project_form()?.folder().trim()))
    }

    /// Looks at the folder of the form if it is another one than the last time. One look at a time: a drive in the network can
    /// take seconds for its answer.
    fn new_project_look_at_folder(&mut self) {
        let Some(folder) = self.new_project_folder() else { return };
        if let Some(looking) = &self.new_project_state.looking {
            match looking.try_recv() {
                Ok(seen) => {
                    self.new_project_state.looking = None;
                    let is_it = seen.folder == folder;
                    self.new_project_state.seen = Some(seen);
                    if is_it {
                        self.new_project_take_free_name();
                        self.new_project_follow();
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.new_project_state.looking = None,
            }
        }
        let Some(folder) = self.new_project_folder() else { return };
        if self.new_project_state.making.is_some() || self.new_project_state.seen.as_ref().is_some_and(|seen| seen.folder == folder) {
            return;
        }
        let (send, looking) = channel();
        let wake = self.tools.debug.waker();
        std::thread::spawn(move || {
            let place = Place::of(&folder);
            let instead = matches!(place, Place::Taken(..) | Place::AFile).then(|| projects::free_beside(&folder)).flatten();
            let repository = projects::repository_around(&folder);
            let _ = send.send(Seen { folder, place, instead, repository });
            wake.inspect(|wake| wake());
        });
        self.new_project_state.looking = Some(looking);
    }

    /// The name that nobody has written is the first one that is free.
    fn new_project_take_free_name(&mut self) {
        let free = self.new_project_state.seen.as_ref().and_then(|seen| seen.instead.as_ref()?.file_name()).map(|name| name.to_string_lossy().into_owned());
        let begins = |name: &str| name.strip_prefix(NAME).is_some_and(|rest| rest.is_empty() || rest.starts_with('_'));
        if let (Some(free), Some(form)) = (free, self.new_project_form())
            && form.name() == NAME
            && begins(&free)
        {
            form.set_name(&free);
        }
    }

    fn new_project_say_place(&mut self) {
        let Some(folder) = self.new_project_folder() else { return };
        let seen = self.new_project_state.seen.as_ref().filter(|seen| seen.folder == folder);
        let seen = seen.map(|seen| (seen.place.refusal(), seen.instead.as_ref().map(|other| other.to_string_lossy().into_owned())));
        let Some(form) = self.new_project_form() else { return };
        let wrong_name = projects::wrong_name(form.name()).map(|says| (says, SaysOf::Name));
        let wrong = wrong_name.or_else(|| projects::wrong_word(form.word()).map(|says| (says, SaysOf::Word)));
        let place = match (wrong, seen) {
            (Some((says, of)), _) => PlaceSays { says, tone: Tone::Danger, refuses: true, of, ..PlaceSays::default() },
            (None, Some((Some(says), instead))) => PlaceSays { says, tone: Tone::Danger, refuses: true, instead, ..PlaceSays::default() },
            (None, Some((None, _))) => PlaceSays { says: FREE.to_owned(), tone: Tone::Success, ..PlaceSays::default() },
            // Until it is known what is there, the word of the folder before stays, or it would blink with each letter.
            (None, None) if form.place().refuses => PlaceSays::default(),
            (None, None) => return,
        };
        form.set_place(place);
    }

    fn new_project_browse(&mut self) {
        let start = self.new_project_folder().and_then(|folder| folder.parent().map(Path::to_path_buf)).unwrap_or_default();
        let request = FileDialogRequest::folder("Select Location", start.to_string_lossy().into_owned());
        self.pick(&request, |app, folder| {
            if let Some(form) = app.new_project_form() {
                form.set_parent(&folder);
                app.ui.request_redraw();
            }
        });
    }

    fn new_project_make(&mut self, wanted: NewProject) {
        if self.new_project_state.making.is_some() {
            return;
        }
        let table = projects::table();
        let (Some(language), Some(one)) = (table.language(&wanted.language), table.find(&wanted.language, &wanted.project_type)) else { return };
        let tool: Option<&'static Tool> = language.tool.as_ref();
        let version = tool.and_then(|tool| self.new_project_state.tools.get(&tool.command)?.version().map(str::to_owned));
        let module = self.new_project_module(one).cloned();
        let installer = module.as_ref().and_then(|module| self.updates.adds(&module.id));
        let module = module.map(|module| (module.name, megabytes(module.load)));
        let Some(form) = self.new_project_form() else { return };
        let order = Order {
            name: wanted.name.clone(),
            word: wanted.word.clone(),
            folder: PathBuf::from(&wanted.folder),
            tool_version: version,
            git: matches!(form.option(GIT), Some(OptionValue::Switch(true))),
            namespace: if let Some(OptionValue::Text(text)) = form.option(NAMESPACE) { text.clone() } else { String::new() },
            typing: match form.option(TYPING) {
                Some(OptionValue::Choice(_, at)) => TypingMode::ALL.get(*at).copied().unwrap_or_default(),
                _ => TypingMode::default(),
            },
        };
        // The switch keeps its value while another language is chosen, which has none.
        let has_skills = wanted.language == "hidl" && matches!(form.option(SKILLS), Some(OptionValue::Switch(true)));
        let is_stopped = Arc::new(AtomicBool::new(false));
        let (send, result) = channel();
        let (wake, stopped) = (self.tools.debug.waker(), Arc::clone(&is_stopped));
        let name = module.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            let loaded = installer.map_or(Ok(()), |installer| add_module(installer, &name, &stopped));
            let made = loaded.and_then(|()| projects::make(one, tool, &order, &|| stopped.load(Ordering::Relaxed))).map(|mut made| {
                if has_skills && let Err(why) = crate::skills::shipped().add_to_new_project(&made.folder) {
                    let why = format!("agent skills not added: {why}");
                    made.but = Some(made.but.take().map_or_else(|| why.clone(), |but| format!("{but}. {why}")));
                }
                made
            });
            let _ = send.send(made);
            wake.inspect(|wake| wake());
        });
        self.new_project_state.making = Some(Making { wanted, module, since: Instant::now(), result, is_stopped });
        self.ui.request_redraw();
    }

    fn new_project_take_made(&mut self) {
        let Some(making) = &self.new_project_state.making else { return };
        let result = match making.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err("Internal error while creating the project".to_owned()),
            Err(TryRecvError::Empty) => {
                if making.since.elapsed() > SLOW {
                    let (title, says) = match &making.module {
                        Some((name, load)) => (format!("Downloading {name}"), load.clone()),
                        None => (format!("Creating {}", making.wanted.name), making.wanted.folder.clone()),
                    };
                    if let Some(form) = self.new_project_form() {
                        form.set_progress(Some(ProjectProgress { title, says, share: None }));
                    }
                }
                self.ui.request_redraw();
                return;
            }
        };
        self.new_project_finish(result);
    }

    fn new_project_finish(&mut self, result: Result<Made, String>) {
        let Some(making) = self.new_project_state.making.take() else { return };
        // The folder is another one now, whatever became of it.
        self.new_project_state.seen = None;
        let Some(form) = self.new_project_form() else { return };
        form.set_progress(None);
        match result {
            Ok(made) => {
                self.new_project_remember(&making.wanted);
                if let Some(window) = self.new_project_state.window {
                    self.window_hide(window);
                }
                self.new_project_show(made);
            }
            Err(why) if why == projects::STOPPED => {}
            Err(why) => form.fail(why, "The files created so far were removed."),
        }
        self.ui.request_redraw();
    }

    fn new_project_remember(&mut self, wanted: &NewProject) {
        let remembered = &mut self.new_project_state.remembered;
        let goes = projects::table().find(&wanted.language, &wanted.project_type).map_or(Goes::Anywhere, |one| one.goes);
        if let Some(parent) = Path::new(&wanted.folder).parent().filter(|_| goes == Goes::Anywhere) {
            remembered.parent = parent.to_string_lossy().into_owned();
        }
        let text = serde_json::to_vec_pretty(&self.new_project_state.remembered);
        // Without it the next project begins with what is usual.
        if let (Some(file), Ok(text)) = (self.new_project_file(), text) {
            let _ = write_atomic(&file, &text);
        }
    }

    /// Runs what loads the packages of a new project in the terminal, where one sees how it goes. The files are all there already,
    /// so when the network fails, the same can be done again with the task `install`.
    fn new_project_load(&mut self, folder: &Path, commands: &[String]) {
        let step = |command: &String| HexTask {
            name: "Install Packages".to_owned(),
            command: command.clone(),
            folder: String::new(),
            group: TaskGroup::Custom("install".to_owned()),
            is_default: false,
            depends_on: String::new(),
            terminal: TaskTerminal::default(),
            root: folder.to_path_buf(),
        };
        let chain: Vec<HexTask> = commands.iter().map(step).collect();
        let Some(last) = chain.last().cloned() else { return };
        let command_line = chain_command_line(&chain, self.terminal_tasks_use_powershell());
        let plan = TaskPlan { root_task: last, chain, tab_id: LOADS_TAB.to_owned(), working_folder: folder.to_path_buf(), command_line };
        // The commands stood beside the button that was pressed.
        self.terminal_run_consented_plan(plan);
    }

    /// Opens the project and the file to begin with. A game begins with its scene, which the Engine shows.
    fn new_project_show(&mut self, made: Made) {
        let again = made.clone();
        let is_open = self.from_the_beginning(move |app| app.new_project_show(again.clone()), |app| {
            // Hex wrote every file in it.
            app.tools.policy.set_trust(&made.folder, true);
            app.open_folder(made.folder.clone())
        });
        if !is_open {
            return;
        }
        let is_scene = made.opens.as_ref().is_some_and(|file| file.to_string_lossy().ends_with(".scene.hor"));
        self.queue.extend(made.opens.map(AppAction::OpenFile));
        self.new_project_load(&made.folder, &made.loads);
        // It has just done so if it was open.
        if is_scene && !self.engine_on_show() && self.module_enabled(ModuleId::Engine) {
            self.queue.push(AppAction::RunCommand("engine.open_in_engine".to_owned()));
        }
        match made.but {
            Some(but) => self.set_status(but, true),
            None => self.set_status(format!("Created {}", made.folder.display()), false),
        }
    }
}

#[cfg(test)]
mod tests;
