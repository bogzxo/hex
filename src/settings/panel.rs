//! What stands in the Settings window: the page of settings and the page of keyboard shortcuts, one at a time.
//!
//! Both are pages of Horizon and know nothing of Hex. Here is what they show, and what becomes of a change. It holds at once and is
//! written at once, so there is nothing to save and nothing to cancel. Hex hears of it through [`SettingsPanel::take_events`].
mod keys;
mod links;
mod looks;
mod modules;
mod profile;
mod project;
pub(super) mod updates;
#[cfg(test)]
mod tests;

pub use profile::ProfileChanges;

use super::appearance::{self, OsAccessibility, PRESET_KEYS};
use super::choices::host_choices;
use super::extensions::ExtensionSettingsSource;
use super::keybindings::Keybindings;
use super::model::{CredentialStore, HexSettings, NO_AI, PREDICTION_API_KEY, SettingsScope, WORKSPACE_FOLDER};
use super::persistence::save_to_with_store;
use super::terminal::TerminalSettingsSource;
use super::ui::{BUILT_IN_PARTS, HexSettingsSource};
use super::workspace::{ScopeNote, is_workspace_key};
use crate::hidl_project::values::{Change, Help, Measured, Place};
use crate::modules::ModuleRegistry;
use glam::Vec2;
use horizon_core::Rect;
use horizon_core::diagnostics::SlowRender;
use horizon_graphics::Font;
use horizon_hidl::Value;
use horizon_input::{Event, InputEvent, Key};
use horizon_ui::accessibility::AccessNode;
use horizon_ui::settings::{OnMalformed, PageButton, SettingsEvent, SettingsPage, SettingsStorage};
use horizon_ui::shortcuts::ShortcutsPage;
use horizon_ui::theme::Tone;
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};
use std::{cell::RefCell, path::Path, path::PathBuf, rc::Rc};

/// How soon the page looks again for what the machine offers, while that is still looked for.
const LOOKS_AGAIN: f32 = 0.25;
/// The buttons at the foot of the settings.
const AS_A_FILE: usize = 0;
const SHORTCUTS: usize = 1;
/// From here on are those that mend `project.hor`.
const HELPS: usize = 2;

/// Which page is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsPanelTab {
    #[default]
    Preferences,
    KeyboardShortcuts,
}

/// Where the settings and the shortcuts are written. Without it a change only counts until Hex ends.
#[derive(Clone)]
pub struct SettingsFiles {
    pub storage: Rc<dyn SettingsStorage>,
    pub settings: PathBuf,
    pub keys: PathBuf,
    pub secrets: Rc<dyn CredentialStore>,
}

/// What Hex has to do after something was pressed or changed in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsPanelEvent {
    SettingsChanged,
    KeybindingsChanged,
    /// The files are written, but there is no safe place for the key of an online service on this machine.
    KeyNotKept,
    SaveFailed {
        message: String,
    },
    /// A lot changed at once. [`SettingsPanel::take_back`] undoes it.
    CanTakeBack {
        message: String,
    },
    /// What was changed of `project.hor`, which Hex writes.
    Project(Vec<Change>),
    /// What mends the mistake in `project.hor`, or leads to it.
    MendProject(Help),
    /// A command of Hex by its id.
    Run(String),
    CloseRequested,
}

/// What was there before a lot of it changed at once.
struct Before {
    scope: SettingsScope,
    values: Vec<(String, Value)>,
    /// None if the keys stayed as they were.
    keys: Option<Box<Keybindings>>,
}

pub struct SettingsPanel {
    settings: Rc<RefCell<HexSettings>>,
    keybindings: Rc<RefCell<Keybindings>>,
    files: Option<SettingsFiles>,
    /// What is installed, as Hex knows it.
    modules: ModuleRegistry,
    /// What the system asks of every program.
    system: OsAccessibility,
    updates: updates::SharedSwitches,
    tab: SettingsPanelTab,
    /// The shortcuts were opened from the settings, so closing them leads back there.
    is_over_settings: bool,
    scope: SettingsScope,
    /// What `project.hor` of the open folder says.
    project_file: Rc<RefCell<project::ProjectFile>>,
    /// It may have other rows now, which the page gets as soon as nobody types in it.
    is_project_new: bool,
    /// The program has put something else on the page, and the next tick has it drawn.
    is_page_new: bool,
    /// Whether the foot is about `project.hor` and not about the settings beside it.
    is_foot_of_project: bool,
    page: SettingsPage,
    shortcuts: ShortcutsPage,
    theme: Option<Theme>,
    /// The fonts and shells of the machine are still looked for, and when to ask again.
    waits: Option<f32>,
    /// A setting that is part of a preset is another one, so the settings may be another preset or none.
    is_look_changed: bool,
    before: Option<Before>,
    events: Vec<SettingsPanelEvent>,
    #[cfg(test)]
    pages_made: std::cell::Cell<usize>,
}

impl SettingsPanel {
    pub fn new(
        settings: Rc<RefCell<HexSettings>>,
        keybindings: Rc<RefCell<Keybindings>>,
        files: Option<SettingsFiles>,
        modules: ModuleRegistry,
    ) -> Self {
        let mut shortcuts = ShortcutsPage::default();
        shortcuts.show_close = true;
        let mut panel = Self {
            settings,
            keybindings,
            files,
            modules,
            system: OsAccessibility::default(),
            updates: Rc::default(),
            tab: SettingsPanelTab::default(),
            is_over_settings: false,
            scope: SettingsScope::User,
            project_file: Rc::default(),
            is_project_new: false,
            is_page_new: false,
            is_foot_of_project: false,
            page: SettingsPage::new(),
            shortcuts,
            theme: None,
            waits: Some(0.0),
            is_look_changed: false,
            before: None,
            events: Vec::new(),
            #[cfg(test)]
            pages_made: Default::default(),
        };
        panel.page = panel.new_page();
        panel.dress_page_again();
        panel
    }

    pub const fn tab(&self) -> SettingsPanelTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: SettingsPanelTab) {
        self.is_over_settings = false;
        self.tab = tab;
        if tab == SettingsPanelTab::KeyboardShortcuts {
            self.show_shortcuts();
        }
    }

    pub const fn scope(&self) -> SettingsScope {
        self.scope
    }

    /// The settings of a person or those of the open project, if one is open.
    pub fn set_scope(&mut self, scope: SettingsScope) {
        if self.scope != scope && (scope == SettingsScope::User || self.project().is_some()) {
            self.scope = scope;
            self.project_file.borrow_mut().forget_refused();
            self.build_page_again();
        }
    }

    /// Opens the page of the project at what it is, at how its scripts run while somebody works on it, or in a finished build.
    pub fn open_project(&mut self, place: Place) {
        self.tab = SettingsPanelTab::Preferences;
        self.set_scope(SettingsScope::Workspace);
        self.page.set_search("");
        let section = self.project_file.borrow().section_of(place);
        self.page.go_to(section);
        self.say_whether_saved(None);
        self.is_page_new = true;
    }

    /// What `project.hor` says now, nothing if the folder has none. `scenes` are those a game can begin with.
    pub fn show_project(&mut self, text: Option<String>, scenes: Vec<String>) {
        if self.project_file.borrow_mut().show(text, scenes) && self.scope == SettingsScope::Workspace {
            self.page.refresh();
            self.is_project_new = true;
            self.is_page_new = true;
            self.say_whether_saved(None);
            self.say_what_is_beside_rows();
        }
    }

    pub fn has_project_changes(&self) -> bool {
        self.project_file.borrow().has_changes()
    }

    /// `project.hor` couldn't be changed, and why.
    pub fn say_project_stays(&mut self, why: &str) {
        self.project_file.borrow_mut().refuse(format!("Can't change project.hor: {why}"));
        self.say_whether_saved(None);
        self.is_page_new = true;
    }

    /// What the running game says of its history.
    pub fn measure_game(&mut self, is_running: bool, measured: Option<Measured>) {
        let is_news = self.project_file.borrow_mut().measure(is_running, measured) && self.scope == SettingsScope::Workspace;
        if is_news {
            self.say_what_is_beside_rows();
            self.page.refresh();
            self.is_page_new = true;
        }
    }

    pub fn page(&self) -> &SettingsPage {
        &self.page
    }

    pub fn page_mut(&mut self) -> &mut SettingsPage {
        &mut self.page
    }

    pub fn shortcuts(&self) -> &ShortcutsPage {
        &self.shortcuts
    }

    /// Whether every key that is pressed belongs to the window, because a command gets new ones.
    pub fn takes_keys(&self) -> bool {
        self.tab == SettingsPanelTab::KeyboardShortcuts && self.shortcuts.takes_keys()
    }

    pub fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    pub fn take_events(&mut self) -> Vec<SettingsPanelEvent> {
        std::mem::take(&mut self.events)
    }

    /// Shows what the settings and the shortcuts are now, after something else changed them.
    pub fn refresh(&mut self) {
        if self.scope == SettingsScope::Workspace && self.project().is_none() {
            self.scope = SettingsScope::User;
            self.build_page_again();
        } else {
            self.page.refresh();
            self.dress_page_again();
            self.look_at_presets();
        }
        self.show_shortcuts();
    }

    /// Something was installed or removed.
    pub fn set_modules(&mut self, modules: ModuleRegistry) {
        self.modules = modules;
        self.build_page_again();
    }

    /// Whether the system asks for less motion, less transparency or more contrast, which counts more than a setting.
    pub fn set_system(&mut self, system: OsAccessibility) {
        if self.system != system {
            self.system = system;
            self.say_what_is_beside_rows();
            self.page.refresh();
        }
    }

    /// How Hex gets its updates, shared with what asks for them. Called again when that has changed there.
    pub fn show_updates(&mut self, switches: &updates::SharedSwitches) {
        self.updates = Rc::clone(switches);
        self.build_page_again();
    }

    /// The enabled extensions have other settings than before, each a row under the name of its extension.
    pub fn show_extension_settings(&mut self) {
        self.build_page_again();
    }

    /// Undoes the last [`SettingsPanelEvent::CanTakeBack`].
    pub fn take_back(&mut self) {
        let Some(Before { scope, values, keys }) = self.before.take() else { return };
        if !values.is_empty() {
            self.set_scope(scope);
            for (key, value) in values {
                self.page.enter(&key, value);
            }
            self.follow_page();
        }
        if let Some(keys) = keys {
            *self.keybindings.borrow_mut() = *keys;
            self.keys_changed();
        }
    }

    /// Writes everything again, such as after a mistake in one of the files was repaired.
    pub fn save(&mut self) -> Result<(), String> {
        let (settings, keys) = (self.save_settings(), self.save_keys());
        settings.and(keys)
    }

    // ---- The page of settings ---------------------------------------------------------------------------------------

    /// The open project as the window names it.
    fn project(&self) -> Option<String> {
        let settings = self.settings.borrow();
        Some(settings.workspace_folder()?.file_name()?.to_string_lossy().into_owned())
    }

    fn new_page(&self) -> SettingsPage {
        let _slow = SlowRender::scope("the settings", "put together");
        #[cfg(test)]
        self.pages_made.set(self.pages_made.get() + 1);
        let mut page = SettingsPage::new();
        page.show_close = true;
        page.ask_before_reset_all = true;
        if let Some(theme) = &self.theme {
            page.theme_changed(theme);
        }
        let settings = || Rc::clone(&self.settings);
        let is_mine = self.scope == SettingsScope::User;
        if is_mine {
            page.add_source(Box::new(looks::LooksSource::new(settings())));
        } else {
            page.add_source(Box::new(project::ProjectSource::new(Rc::clone(&self.project_file))));
        }
        let storage = self.files.as_ref().map(|files| Rc::clone(&files.storage));
        page.add_source(Box::new(HexSettingsSource::new(settings(), self.scope, storage)));
        // A project has no say in the terminal, the extensions and the modules of whoever opens it.
        if is_mine {
            page.add_source(Box::new(TerminalSettingsSource::new(settings())));
            let groups = self.settings.borrow().extension_schema.clone();
            page.add_source(Box::new(ExtensionSettingsSource::new(settings(), &groups)));
            page.add_source(Box::new(modules::ModuleSettingsSource::new(settings(), &self.modules)));
            page.add_source(Box::new(updates::UpdatesSource::new(Rc::clone(&self.updates))));
            page.add_source(Box::new(links::LinksSource::new()));
        }
        page.order_parts(BUILT_IN_PARTS);
        page.note_of = Some(self.notes());
        page
    }

    /// What stands beside the name of a setting: what the other scope says of it, or whether its module is there.
    fn notes(&self) -> Box<dyn Fn(&str) -> Option<String>> {
        let missing = modules::missing(&self.modules);
        let (settings, scope) = (Rc::clone(&self.settings), self.scope);
        let project = self.project().unwrap_or_default();
        Box::new(move |key| {
            if missing.contains(&key) {
                return Some("not installed".to_owned());
            }
            Some(match settings.borrow().scope_note(key, scope)? {
                ScopeNote::SetByWorkspace { .. } => format!("Overridden in {project}"),
                ScopeNote::AlsoInUser { .. } => "Also set for User".to_owned(),
            })
        })
    }

    /// The page as it has to be now, with the reader where they were.
    fn build_page_again(&mut self) {
        let page = self.new_page();
        let before = std::mem::replace(&mut self.page, page);
        self.page.take_over(before);
        self.dress_page_again();
    }

    /// Which preset the settings are now, and what can be done with it.
    fn look_at_presets(&mut self) {
        let row = looks::row(&self.settings.borrow());
        if self.page.setting(looks::PRESET).is_some_and(|shown| *shown != row) {
            self.build_page_again();
        } else {
            self.page.refresh();
        }
    }

    /// The rows that `project.hor` has now, which are others for a game and as long as the values are none of the choices.
    fn look_at_project(&mut self) {
        self.is_project_new = false;
        let rows = self.project_file.borrow().settings();
        let shown = self.page.settings().iter().filter(|setting| project::is_key(&setting.key));
        if self.scope == SettingsScope::Workspace && !shown.eq(rows.iter()) {
            self.build_page_again();
        }
    }

    /// Whether what is shown is of `project.hor` and not of the settings that Hex has for the project.
    fn is_in_project_file(&self) -> bool {
        let file = self.project_file.borrow();
        let is_in = |group: &str| [project::PROJECT, project::FILES, project::PACKAGES, project::WORK, project::MAY].contains(&group)
            || group == file.section_of(Place::Build);
        // While it can't be read there is nothing of it on the page but the reason.
        self.scope == SettingsScope::Workspace
            && file.is_there()
            && (file.trouble().is_some_and(|trouble| trouble.is_locked) || self.page.current_group().is_some_and(is_in))
    }

    /// The names of the scopes, the foot and what stands beside the rows.
    fn dress_page_again(&mut self) {
        let names = match self.project() {
            Some(project) => vec!["User".to_owned(), format!("Project: {project}")],
            None => Vec::new(),
        };
        self.page.set_scopes(names, usize::from(self.scope == SettingsScope::Workspace));
        self.say_whether_saved(None);
        self.say_what_is_beside_rows();
    }

    /// The file that a change goes into, as people call it.
    fn name_of_the_file(&self) -> String {
        let name = |file: &Path| file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let settings = self.settings.borrow();
        match self.scope {
            SettingsScope::User => self.files.as_ref().map(|files| name(&files.settings)).unwrap_or_default(),
            SettingsScope::Workspace => {
                settings.workspace_path().map(|file| format!("{WORKSPACE_FOLDER}/{}", name(file))).unwrap_or_default()
            }
        }
    }

    /// The foot says whether what is shown is in the file, and what is wrong if it isn't.
    fn say_whether_saved(&mut self, trouble: Option<&str>) {
        let buttons = [("Open Settings File", "Edit the settings as text"), ("Keyboard Shortcuts", "View and change keyboard shortcuts")];
        let mut buttons: Vec<_> = buttons.map(|(text, tip)| PageButton::new(text).with_tip(tip)).into();
        self.is_foot_of_project = self.is_in_project_file();
        if self.is_foot_of_project {
            let file = self.project_file.borrow();
            let helps = file.trouble().map(|trouble| self.helps().map(|help| PageButton::new(help.label(trouble))).collect::<Vec<_>>());
            buttons.extend(helps.unwrap_or_default());
            let (says, tone) = match (file.trouble(), file.refused()) {
                (Some(trouble), _) => (format!("project.hor: {}", trouble.what), Tone::Danger),
                (None, Some(why)) => (why.to_owned(), Tone::Warning),
                (None, None) => {
                    let project = self.project().unwrap_or_default();
                    (format!("Saved in project.hor, shared with everyone working on {project}"), Tone::Neutral)
                }
            };
            self.page.set_foot("", buttons);
            self.page.say_in_foot(&says, tone);
            return;
        }
        self.page.set_foot("", buttons);
        let of_the_file = self.settings.borrow().load_error().map(str::to_owned);
        let trouble = trouble.map(str::to_owned).or(of_the_file.filter(|_| self.scope == SettingsScope::User));
        match (trouble, &self.files) {
            (Some(trouble), _) => self.page.say_in_foot(&trouble, Tone::Danger),
            (None, Some(_)) => {
                let says = format!("Saved to {}", self.name_of_the_file());
                self.page.say_in_foot(&says, Tone::Neutral);
            }
            (None, None) => self.page.say_in_foot("Not saved to a file. Changes are lost when Hex is closed.", Tone::Warning),
        }
    }

    /// The lines under rows: what the system wants instead, what is wrong with a value, and what the running game says.
    fn say_what_is_beside_rows(&mut self) {
        let settings = Rc::clone(&self.settings);
        let system = self.system;
        let project = (self.scope == SettingsScope::Workspace).then(|| Rc::clone(&self.project_file));
        let wants = system != OsAccessibility::default();
        let of_project = project.clone().filter(|file| file.borrow().has_status());
        // Rows with a line of their own cost more, so there is none while nothing has to be said.
        self.page.status_of = (wants || of_project.is_some()).then(|| {
            let says: Box<dyn Fn(&str) -> Option<String>> = Box::new(move |key| {
                if let Some(said) = of_project.as_ref().and_then(|file| file.borrow().status(key)) {
                    return Some(said);
                }
                let wants = appearance::os_overrides(&settings.borrow(), system);
                wants.into_iter().find(|want| want.kind.setting_key().unwrap_or("theme") == key).map(|want| want.message)
            });
            says
        });
        self.page.disabled_reason_of = project.map(|file| {
            let says: Box<dyn Fn(&str) -> Option<String>> = Box::new(move |key| file.borrow().is_off(key));
            says
        });
    }

    /// What mends `project.hor`, in the order of the buttons.
    fn helps(&self) -> impl Iterator<Item = Help> + use<> {
        let file = self.project_file.borrow();
        let helps: Vec<_> = file.trouble().into_iter().flat_map(|trouble| trouble.helps()).filter(|help| *help != Help::OpenFile).collect();
        helps.into_iter()
    }

    /// Tells what was changed of `project.hor`, and what can't be written there.
    fn follow_project(&mut self) {
        let changes = self.project_file.borrow_mut().take_changes();
        if !changes.is_empty() {
            self.events.push(SettingsPanelEvent::Project(changes));
        }
        // One row can set others, and what couldn't be written is shown as it was.
        self.page.refresh();
        self.is_project_new = true;
        self.say_whether_saved(None);
    }

    /// Does what somebody changed or pressed on the page of settings.
    fn follow_page(&mut self) {
        let mut is_changed = false;
        let mut note = None;
        for event in self.page.take_events() {
            match event {
                SettingsEvent::Changed { key, .. } | SettingsEvent::Reset { key }
                    if self.scope == SettingsScope::Workspace && project::is_key(&key) =>
                {
                    self.follow_project();
                }
                SettingsEvent::Changed { key, value } if key == looks::PRESET => {
                    self.events.extend(looks::chosen(&value).map(SettingsPanelEvent::Run));
                }
                SettingsEvent::Changed { key, .. } => {
                    is_changed = true;
                    self.is_look_changed |= PRESET_KEYS.contains(&key.as_str());
                    let is_hidden = self.scope == SettingsScope::User
                        && is_workspace_key(&key)
                        && self.settings.borrow().is_overridden(&key);
                    if is_hidden && let Some(project) = self.project() {
                        note = Some(format!("User setting changed, but {project} overrides it"));
                    }
                }
                SettingsEvent::Reset { key } => {
                    is_changed = true;
                    self.is_look_changed |= PRESET_KEYS.contains(&key.as_str());
                }
                SettingsEvent::Button { key, .. } if key == looks::PRESET => {
                    self.events.push(SettingsPanelEvent::Run(looks::pressed(&self.settings.borrow())));
                }
                SettingsEvent::Button { key, .. } if key == links::SHORTCUTS => self.lead_to_shortcuts(),
                SettingsEvent::Button { key, which } => {
                    self.events.extend(links::pressed(&key, which).map(|command| SettingsPanelEvent::Run(command.to_owned())));
                }
                SettingsEvent::Scope(which) => {
                    self.set_scope(if which == 0 { SettingsScope::User } else { SettingsScope::Workspace });
                }
                SettingsEvent::Foot(AS_A_FILE) if self.is_foot_of_project => {
                    self.events.push(SettingsPanelEvent::MendProject(Help::OpenFile));
                }
                SettingsEvent::Foot(which) if which >= HELPS => {
                    self.events.extend(self.helps().nth(which - HELPS).map(SettingsPanelEvent::MendProject));
                }
                SettingsEvent::Foot(AS_A_FILE) => {
                    let file = match self.scope {
                        SettingsScope::User => "settings.open_file",
                        SettingsScope::Workspace => "settings.open_project_file",
                    };
                    self.events.push(SettingsPanelEvent::Run(file.to_owned()));
                }
                SettingsEvent::Foot(SHORTCUTS) => self.lead_to_shortcuts(),
                SettingsEvent::Foot(_) | SettingsEvent::Link(_) => {}
                SettingsEvent::ResetAllAsked => {
                    note = self.reset_all().or(note);
                    is_changed = true;
                    self.is_look_changed = true;
                }
                SettingsEvent::Refused { key, why } => {
                    let name = self.page.setting(&key).map_or(key, |setting| setting.title.clone());
                    note = Some(format!("{name}: {why}"));
                }
                SettingsEvent::Close => self.events.push(SettingsPanelEvent::CloseRequested),
            }
        }
        if is_changed {
            self.events.push(SettingsPanelEvent::SettingsChanged);
            let _ = self.save_settings();
        }
        if let Some(note) = note {
            self.page.say_in_foot(&note, Tone::Warning);
        }
    }

    /// Closing the shortcuts leads back to the settings.
    fn lead_to_shortcuts(&mut self) {
        self.set_tab(SettingsPanelTab::KeyboardShortcuts);
        self.is_over_settings = true;
    }

    /// Everything on the page goes back to its default. No question comes first, as it can be taken back. Says what there is to
    /// know if nothing had to go back.
    fn reset_all(&mut self) -> Option<String> {
        // Nobody gets a key of an online service back from here, so it stays.
        let mut keys = self.page.modified_keys(None);
        // Whoever turned AI off doesn't get it back together with the colors and the fonts.
        let stays_off = keys.iter().any(|key| key == NO_AI);
        keys.retain(|key| key != PREDICTION_API_KEY && key != looks::PRESET && key != NO_AI);
        let values: Vec<_> = keys.iter().filter_map(|key| Some((key.clone(), self.page.value_of(key)?.clone()))).collect();
        let count = keys.iter().filter(|key| self.page.reset(key)).count();
        // What each of them says is known.
        self.page.take_events();
        self.follow_project();
        if count > 0 {
            self.before = Some(Before { scope: self.scope, values, keys: None });
            let message = match count {
                1 => "1 setting reset to its default".to_owned(),
                _ => format!("{count} settings reset to their defaults"),
            };
            let message = if stays_off { format!("{message}. AI features stay off.") } else { message };
            self.events.push(SettingsPanelEvent::CanTakeBack { message });
        }
        (count == 0 && stays_off).then(|| "AI features stay off.".to_owned())
    }

    fn save_settings(&mut self) -> Result<(), String> {
        let Some(files) = self.files.clone() else {
            return Err("no settings file is available".to_owned());
        };
        let storage = files.storage.as_ref();
        let saved = save_to_with_store(storage, &files.settings, &self.settings.borrow(), OnMalformed::Refuse, files.secrets.as_ref());
        if saved.as_ref().is_ok_and(|report| report.credential_warning.is_some()) {
            self.events.push(SettingsPanelEvent::KeyNotKept);
        }
        // A mistake in one of the files keeps none of the others from being written.
        let is_open = self.settings.borrow().workspace_path().is_some();
        let project = is_open.then(|| self.settings.borrow_mut().save_workspace(storage)).flatten();
        let failed: Vec<_> = saved.err().map(|error| error.to_string()).into_iter().chain(project).collect();
        self.tell_whether_saved(&failed.join("; "))
    }

    fn tell_whether_saved(&mut self, failed: &str) -> Result<(), String> {
        let trouble = (!failed.is_empty()).then_some(failed);
        self.say_whether_saved(trouble);
        match trouble {
            Some(trouble) => {
                self.events.push(SettingsPanelEvent::SaveFailed { message: trouble.to_owned() });
                Err(trouble.to_owned())
            }
            None => Ok(()),
        }
    }

    /// The fonts and the shells of the machine take a moment to find. The rows that offer them are made again once, when all are
    /// known, and not under a hand that is typing.
    fn look_for_choices(&mut self, ctx: &mut EventCtx, dt: f32) {
        let Some(left) = self.waits else {
            return;
        };
        let left = left - dt;
        if left <= 0.0 && !self.page.is_busy() && host_choices().is_complete {
            self.waits = None;
            self.build_page_again();
            ctx.redraw();
            return;
        }
        let left = if left <= 0.0 { LOOKS_AGAIN } else { left };
        self.waits = Some(left);
        ctx.redraw_after(left);
    }

    fn shown(&self) -> &dyn Widget {
        match self.tab {
            SettingsPanelTab::Preferences => &self.page,
            SettingsPanelTab::KeyboardShortcuts => &self.shortcuts,
        }
    }

    fn shown_mut(&mut self) -> &mut dyn Widget {
        match self.tab {
            SettingsPanelTab::Preferences => &mut self.page,
            SettingsPanelTab::KeyboardShortcuts => &mut self.shortcuts,
        }
    }

    /// Does what the pages want after they had an event or time went by.
    fn follow(&mut self, ctx: &mut EventCtx) {
        self.follow_page();
        self.follow_shortcuts();
        // Scrolled to the settings of the other file, the foot is about that one.
        if self.is_foot_of_project != self.is_in_project_file() {
            self.say_whether_saved(None);
            ctx.redraw();
        }
        if !self.events.is_empty() {
            ctx.emit(Action::Changed);
            ctx.redraw();
        }
    }
}

/// The page that is there does everything itself.
impl Widget for SettingsPanel {
    fn access_node(&self, bounds: Rect) -> Option<AccessNode> {
        self.shown().access_node(bounds)
    }

    fn theme_changed(&mut self, theme: &Theme) {
        self.theme = Some(*theme);
        self.page.theme_changed(theme);
        self.shortcuts.theme_changed(theme);
    }

    fn measure(&self, font: &Font, available: Vec2) -> Vec2 {
        self.shown().measure(font, available)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.shown().paint(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        // Everything is saved already, and the file in the editor isn't meant.
        let saves = matches!(event.event, InputEvent::Key { key: Key::S, down: true, .. })
            && event.modifiers.primary()
            && !self.takes_keys();
        if saves {
            let _ = self.save();
            ctx.consume();
        } else {
            self.shown_mut().event(ctx, event);
        }
        self.follow(ctx);
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.look_for_choices(ctx, dt);
        if std::mem::take(&mut self.is_page_new) {
            ctx.redraw();
        }
        if self.is_look_changed && !self.page.is_busy() {
            self.is_look_changed = false;
            self.look_at_presets();
            ctx.redraw();
        }
        if self.is_project_new && !self.page.is_busy() {
            self.look_at_project();
            ctx.redraw();
        }
        self.shown_mut().tick(ctx, dt);
        self.follow(ctx);
    }

    fn focusable(&self) -> bool {
        true
    }

    fn wants_tab(&self) -> bool {
        self.shown().wants_tab()
    }

    fn accepts_text(&self) -> bool {
        self.shown().accepts_text()
    }

    fn accepts_scroll(&self) -> bool {
        self.shown().accepts_scroll()
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        self.shown().can_autoscroll_at(bounds, point)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        self.shown_mut().autoscroll_at(bounds, anchor, delta_px)
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.shown().cursor(bounds, point)
    }

    fn tooltip(&self) -> Option<&str> {
        self.shown().tooltip()
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        self.shown().tooltip_at(bounds, point)
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.shown().context_menu_at(bounds, point)
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let did_it = self.shown_mut().on_context_menu_action(id, ctx);
        self.follow(ctx);
        did_it
    }

    fn overlay_bounds(&self, bounds: Rect, viewport: Rect) -> Option<Rect> {
        self.shown().overlay_bounds(bounds, viewport)
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        self.shown().paint_overlay(ctx);
    }
}
