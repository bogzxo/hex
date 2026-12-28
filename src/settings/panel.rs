//! What stands in the Settings window: the page of settings and the page of keyboard shortcuts, one at a time.
//!
//! Both are pages of Horizon and know nothing of Hex. Here is what they show, and what becomes of a change. It holds at once and is
//! written at once, so there is nothing to save and nothing to cancel. Hex hears of it through [`SettingsPanel::take_events`].
mod keys;
mod links;
mod looks;
mod modules;
mod profile;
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
use crate::modules::{ModuleId, ModuleRegistry};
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
    /// Whether a module is to be installed or removed.
    Module {
        id: ModuleId,
        install: bool,
    },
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
    tab: SettingsPanelTab,
    /// The shortcuts were opened from the settings, so closing them leads back there.
    is_over_settings: bool,
    scope: SettingsScope,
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
            tab: SettingsPanelTab::default(),
            is_over_settings: false,
            scope: SettingsScope::User,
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
            self.build_page_again();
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
            self.say_what_the_system_wants();
            self.page.refresh();
        }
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
        }
        let storage = self.files.as_ref().map(|files| Rc::clone(&files.storage));
        page.add_source(Box::new(HexSettingsSource::new(settings(), self.scope, storage)));
        // A project has no say in the terminal, the extensions and the modules of whoever opens it.
        if is_mine {
            page.add_source(Box::new(TerminalSettingsSource::new(settings())));
            let groups = self.settings.borrow().extension_schema.clone();
            page.add_source(Box::new(ExtensionSettingsSource::new(settings(), &groups)));
            page.add_source(Box::new(modules::ModuleSettingsSource::new(settings(), &self.modules)));
            page.add_source(Box::new(links::LinksSource::new()));
        }
        page.order_parts(BUILT_IN_PARTS);
        page.note_of = Some(self.notes());
        page
    }

    /// What stands beside the name of a setting: what the other scope says of it, or whether its module is there.
    fn notes(&self) -> Box<dyn Fn(&str) -> Option<String>> {
        let badges = modules::badges(&self.modules);
        let (settings, scope) = (Rc::clone(&self.settings), self.scope);
        let project = self.project().unwrap_or_default();
        Box::new(move |key| {
            if let Some((_, badge)) = badges.iter().find(|(of, _)| *of == key) {
                return Some((*badge).to_owned());
            }
            Some(match settings.borrow().scope_note(key, scope)? {
                ScopeNote::SetByWorkspace { .. } => format!("{project} has its own"),
                ScopeNote::AlsoInUser { .. } => "changed for you".to_owned(),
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

    /// The names of the scopes, the foot and what the system wants.
    fn dress_page_again(&mut self) {
        let names = match self.project() {
            Some(project) => vec!["For Me".to_owned(), format!("For {project}")],
            None => Vec::new(),
        };
        self.page.set_scopes(names, usize::from(self.scope == SettingsScope::Workspace));
        let buttons = [("Open as a File", "The same settings as text"), ("Keyboard Shortcuts", "Which keys do what")];
        let buttons = buttons.map(|(text, tip)| PageButton::new(text).with_tip(tip));
        self.page.set_foot("", buttons.into());
        self.say_whether_saved(None);
        self.say_what_the_system_wants();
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
        let of_the_file = self.settings.borrow().load_error().map(str::to_owned);
        let trouble = trouble.map(str::to_owned).or(of_the_file.filter(|_| self.scope == SettingsScope::User));
        match (trouble, &self.files) {
            (Some(trouble), _) => self.page.say_in_foot(&trouble, Tone::Danger),
            (None, Some(_)) => {
                let says = format!("{}, saved", self.name_of_the_file());
                self.page.say_in_foot(&says, Tone::Neutral);
            }
            (None, None) => self.page.say_in_foot("Only until Hex ends", Tone::Warning),
        }
    }

    fn say_what_the_system_wants(&mut self) {
        let settings = Rc::clone(&self.settings);
        let system = self.system;
        // Rows with a line of their own cost more, so there is none while the system wants nothing.
        self.page.status_of = (system != OsAccessibility::default()).then(|| {
            let says: Box<dyn Fn(&str) -> Option<String>> = Box::new(move |key| {
                let wants = appearance::os_overrides(&settings.borrow(), system);
                wants.into_iter().find(|want| want.kind.setting_key().unwrap_or("theme") == key).map(|want| want.message)
            });
            says
        });
    }

    /// Does what somebody changed or pressed on the page of settings.
    fn follow_page(&mut self) {
        let mut is_changed = false;
        let mut note = None;
        for event in self.page.take_events() {
            match event {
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
                        note = Some(format!("Changed for you, but {project} has its own, and that one counts in it"));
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
                    self.events.extend(modules::pressed(&self.modules, &key));
                }
                SettingsEvent::Scope(which) => {
                    self.set_scope(if which == 0 { SettingsScope::User } else { SettingsScope::Workspace });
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
        if count > 0 {
            self.before = Some(Before { scope: self.scope, values, keys: None });
            let message = match count {
                1 => "1 setting is back to its default".to_owned(),
                _ => format!("{count} settings are back to their defaults"),
            };
            let message = if stays_off { format!("{message}. AI features stay off.") } else { message };
            self.events.push(SettingsPanelEvent::CanTakeBack { message });
        }
        (count == 0 && stays_off).then(|| "AI features stay off.".to_owned())
    }

    fn save_settings(&mut self) -> Result<(), String> {
        let Some(files) = self.files.clone() else {
            return Err("there is no file for the settings".to_owned());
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
        if self.is_look_changed && !self.page.is_busy() {
            self.is_look_changed = false;
            self.look_at_presets();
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
