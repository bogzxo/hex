//! Hex workbench menu bar, main application menus, and context-sensitive menu builders.
//!
//! Direct Rust port of C# `Hex.Dawn/Shell/DawnScene.Menus.cs` and
//! `Hex.Dawn/Documents/DawnScene.Recent.cs` built directly on Horizon's native
//! [`CommandRegistry`], [`MenuBar`], and [`MenuModel`].
//!
//! Uses [`KeyUse::Shown`] for displayed shortcut hints so `app::commands` remains the
//! single owner of global keyboard shortcut dispatch (no duplicate command execution).
//! Every registered menu item maps to a real [`AppAction`] (no dead IDs or empty submenus).

use std::collections::HashMap;
use std::path::PathBuf;

use horizon_ui::commands::{CommandRegistry, KeyUse, MenuItemModel, MenuModel};
use horizon_ui::compare::CompareLook;
use horizon_ui::menus::MenuBar;
use horizon_ui::{Action, Ui, WidgetId};

use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::editor::ChangeAction;
use crate::palette::{CommandSource, PaletteCommand};
use crate::settings::{RecentFiles, SHOWN_RECENT};

use super::catalog::AVAILABLE_THEMES;

/// The icon of a path in a list. A list of the palette shows a file by its kind.
#[must_use]
pub fn file_icon_for_path(path: &std::path::Path) -> &'static str {
    if path.is_dir() { "folder" } else { "file" }
}

/// Live workbench context snapshot used to compute menu enablement, checkmarks,
/// and dynamic submenus (`Open Recent`, `Theme`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuState {
    pub has_active_file: bool,
    pub has_active_path: bool,
    pub has_dirty_files: bool,
    pub has_workspace: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Text is selected in the active editor, so Cut and Copy have something to take.
    pub has_selection: bool,
    /// The active editor can resolve symbols for its right-click navigation commands.
    pub has_symbol_navigation: bool,
    pub open_tab_count: usize,
    pub sidebar_visible: bool,
    pub sidebar_view: SidebarView,
    pub bottom_visible: bool,
    pub bottom_tab: BottomTab,
    pub has_terminal: bool,
    /// A debug session is running, so stopping, restarting and stepping mean something.
    pub is_debugging: bool,
    /// A game Hex started is running, so there is something to stop without a debug session.
    pub game_running: bool,
    pub active_theme_key: String,
    pub recent_files: Vec<PathBuf>,
    /// Code is open in the active tab, so the top-level `Selection` menu is on the bar.
    pub code_active: bool,
    /// A `.hor` layout is on screen in the designer, so the `Layout` menu is on the bar.
    pub designer_active: bool,
    /// A `.ipynb` notebook is open, so the `Notebook` menu is on the bar.
    pub notebook_active: bool,
    /// The last test run had failures (`Run Failed Tests`).
    pub tests_failed: bool,
    /// A test run exists that `Repeat Last Run` can repeat.
    pub tests_last_run: bool,
    /// The agents module is in this build; the `Agents` rows are live.
    pub agents_ready: bool,
    /// The menus sit in the `...` hamburger (C# Compact Title Bar).
    pub compact_title_bar: bool,
    /// The folder is a Git repository, so the Git submenus have something to work on.
    pub has_repository: bool,
    pub editor_shows: EditorShows,
}

/// What the editor shows beside the text itself, each with a row of its own in the View menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditorShows {
    pub word_wrap: bool,
    pub minimap: bool,
    pub whitespace: bool,
    pub sticky_scroll: bool,
    pub breadcrumbs: bool,
    pub column_selection: bool,
    /// The history of a program below the code.
    pub time_travel: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorPart {
    WordWrap,
    Minimap,
    Whitespace,
    StickyScroll,
    Breadcrumbs,
    ColumnSelection,
    TimeTravel,
}

impl EditorShows {
    const fn has(self, part: EditorPart) -> bool {
        match part {
            EditorPart::WordWrap => self.word_wrap,
            EditorPart::Minimap => self.minimap,
            EditorPart::Whitespace => self.whitespace,
            EditorPart::StickyScroll => self.sticky_scroll,
            EditorPart::Breadcrumbs => self.breadcrumbs,
            EditorPart::ColumnSelection => self.column_selection,
            EditorPart::TimeTravel => self.time_travel,
        }
    }
}

impl Default for MenuState {
    fn default() -> Self {
        Self {
            has_active_file: false,
            has_active_path: false,
            has_dirty_files: false,
            has_workspace: false,
            can_undo: false,
            can_redo: false,
            has_selection: false,
            has_symbol_navigation: false,
            open_tab_count: 0,
            sidebar_visible: true,
            sidebar_view: SidebarView::Explorer,
            bottom_visible: false,
            bottom_tab: BottomTab::Terminal,
            has_terminal: false,
            is_debugging: false,
            game_running: false,
            active_theme_key: super::USUAL_THEME.to_owned(),
            recent_files: Vec::new(),
            code_active: false,
            designer_active: false,
            notebook_active: false,
            tests_failed: false,
            tests_last_run: false,
            agents_ready: false,
            compact_title_bar: false,
            has_repository: false,
            editor_shows: EditorShows::default(),
        }
    }
}

impl MenuState {
    /// Replace recent files from [`crate::settings::RecentFiles`] (at most [`SHOWN_RECENT`]).
    pub fn set_recent_files(&mut self, recent: &RecentFiles) {
        self.recent_files = recent.entries().iter().take(SHOWN_RECENT).cloned().collect();
    }
}

/// Enablement/checkmark rule attached to each registered menu command ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Always,
    ActiveFile,
    DirtyFile,
    ActivePath,
    ActivePathAndDirty,
    Workspace,
    CanUndo,
    CanRedo,
    MultipleTabs,
    SidebarChecked(SidebarView),
    BottomChecked(BottomTab),
    SidebarOpen,
    BottomOpen,
    SettingsOpen,
    HasTerminal,
    Debugging,
    /// A debug session or a game that Hex started.
    Running,
    /// A command of a module this build does not have; its row is shown greyed out.
    /// Always disabled until the command exists.
    #[allow(dead_code)]
    Unavailable,
    /// The designer shows a layout.
    Designer,
    /// A notebook is the active tab.
    Notebook,
    /// The last test run had failures.
    FailedTests,
    /// There is a test run to repeat.
    LastTestRun,
    /// The agents module is present.
    AgentsReady,
    /// The folder is a Git repository.
    Repository,
    /// Checked while the compact title bar is on.
    CompactChecked,
    /// Checked while the editor shows this.
    Shows(EditorPart),
    ThemeIndex(usize),
}

impl Rule {
    fn is_enabled(self, state: &MenuState) -> bool {
        match self {
            Self::Always
            | Self::SidebarChecked(_)
            | Self::BottomChecked(_)
            | Self::SidebarOpen
            | Self::BottomOpen
            | Self::SettingsOpen
            | Self::ThemeIndex(_) => true,
            Self::ActiveFile => state.has_active_file,
            Self::DirtyFile => state.has_dirty_files,
            Self::ActivePath => state.has_active_path,
            Self::ActivePathAndDirty => state.has_active_path && state.has_dirty_files,
            Self::Workspace => state.has_workspace,
            Self::CanUndo => state.can_undo,
            Self::CanRedo => state.can_redo,
            Self::MultipleTabs => state.open_tab_count > 1,
            Self::HasTerminal => state.has_terminal,
            Self::Debugging => state.is_debugging,
            Self::Running => state.is_debugging || state.game_running,
            Self::Unavailable => false,
            Self::Designer => state.designer_active,
            Self::Notebook => state.notebook_active,
            Self::FailedTests => state.tests_failed,
            Self::LastTestRun => state.tests_last_run,
            Self::AgentsReady => state.agents_ready,
            Self::Repository => state.has_repository,
            Self::CompactChecked | Self::Shows(_) => true,
        }
    }

    fn is_checked(self, state: &MenuState) -> bool {
        match self {
            Self::SidebarChecked(view) => state.sidebar_visible && state.sidebar_view == view,
            Self::BottomChecked(tab) => state.bottom_visible && state.bottom_tab == tab,
            Self::SidebarOpen => state.sidebar_visible,
            Self::BottomOpen => state.bottom_visible,
            Self::SettingsOpen => {
                state.sidebar_visible && state.sidebar_view == SidebarView::Settings
            }
            Self::CompactChecked => state.compact_title_bar,
            Self::Shows(part) => state.editor_shows.has(part),
            Self::ThemeIndex(idx) => AVAILABLE_THEMES
                .get(idx)
                .is_some_and(|(key, _)| key.eq_ignore_ascii_case(&state.active_theme_key)),
            _ => false,
        }
    }
}

/// Entry stored for each menu command ID produced by [`CommandRegistry`].
#[derive(Debug, Clone)]
struct MenuEntry {
    action: AppAction,
    rule: Rule,
    /// Its menu, its words, its keys and its icon, for the command palette. Empty words keep it out of there.
    menu: String,
    label: String,
    shortcut: String,
    icon: String,
}

/// Top-level menu indices matching the order declared in [`MainMenuController`].
pub mod menu_index {
    pub const FILE: usize = 0;
    pub const EDIT: usize = 1;
    pub const VIEW: usize = 2;
    pub const GO: usize = 3;
    pub const RUN: usize = 4;
    pub const TEST: usize = 5;
    pub const TERMINAL: usize = 6;
    pub const GIT: usize = 7;
    pub const AGENTS: usize = 8;
    pub const HELP: usize = 9;
    // These are the positions with no contextual menu on the bar. `Selection` follows `Edit`,
    // `Layout` and `Notebook` follow it, so `MainMenuController::titles` is the truth.
}

/// The title of the menu the folded menus live under.
pub const OVERFLOW_TITLE: &str = "...";
/// The id of the submenu group of the folded menus.
const OVERFLOW_GROUP: &str = "more";

/// Controller wrapping Horizon's native [`MenuBar`] with Hex's real C#-aligned menus,
/// live context-sensitive enable/check state, dynamic `Open Recent` and `Theme` submenus,
/// keyboard navigation/dismiss, and direct [`AppAction`] translation.
#[derive(Debug)]
pub struct MainMenuController {
    widget: Option<WidgetId>,
    registry: CommandRegistry,
    entries: HashMap<u64, MenuEntry>,
    last_state: Option<MenuState>,
    last_recent: Vec<PathBuf>,
    /// What the registry was last built for besides the recent files.
    last_shape: Option<MenuShape>,
    /// Top-level menus from this position on live under `...` (`0` is the compact title bar).
    fold_from: Option<usize>,
    /// The titles that are folded right now.
    folded: Vec<&'static str>,
    /// The submenus of folded menus, flattened: `File/open/recent` to its label.
    flat: HashMap<String, String>,
    /// The bar is Dusk's own, `Terminal  View  Help`, in place of Dawn's.
    dusk: bool,
}

/// What decides which top-level menus the bar has and what is in them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MenuShape {
    designer: bool,
    notebook: bool,
    fold_from: Option<usize>,
    dusk: bool,
    agents_ready: bool,
}

impl Default for MainMenuController {
    fn default() -> Self {
        Self::new()
    }
}

impl MainMenuController {
    /// Construct a lightweight, side-effect-free menu controller (no widget creation).
    #[must_use]
    pub fn new() -> Self {
        Self {
            widget: None,
            registry: CommandRegistry::new(),
            entries: HashMap::new(),
            last_state: None,
            last_recent: Vec::new(),
            last_shape: None,
            fold_from: None,
            folded: Vec::new(),
            flat: HashMap::new(),
            dusk: false,
        }
    }

    /// The top-level titles the bar has for `state`, in order. `Selection` always stays under
    /// `Edit > Selection` so opening a file never inserts a top-level title, folds `Git` into
    /// `...`, or shifts the Command Center and mode capsule sideways.
    #[must_use]
    pub fn titles(state: &MenuState) -> Vec<&'static str> {
        let mut titles = vec!["File", "Edit"];
        if state.designer_active {
            titles.push("Layout");
        }
        if state.notebook_active {
            titles.push("Notebook");
        }
        titles.extend([
            "View", "Go", "Run", "Test", "Terminal", "Git", "Agents", "Help",
        ]);
        titles
    }

    /// The top-level titles of the bar as last synced.
    #[must_use]
    pub fn current_titles(&self) -> Vec<&'static str> {
        match &self.last_state {
            Some(state) => Self::titles(state),
            None => Self::titles(&MenuState::default()),
        }
    }

    /// Folds the top-level menus from position `from` on into the `...` menu; `Some(0)` is the
    /// compact title bar's hamburger and `None` shows them all. The bar rebuilds on the next sync.
    pub fn set_fold(&mut self, from: Option<usize>) {
        self.fold_from = from;
    }

    /// Where the bar folds now.
    #[must_use]
    pub const fn fold(&self) -> Option<usize> {
        self.fold_from
    }

    /// Swaps the bar to Dusk's `Terminal  View  Help` (`crate::dusk_mode::menus`) and back.
    pub fn set_dusk(&mut self, dusk: bool) {
        self.dusk = dusk;
    }

    /// Where to fold when the menus of `widths` (the room each title of [`Self::titles`] needs, in
    /// order) do not fit in `room` next to the `...` button of `more_width`: `None` when they fit.
    #[must_use]
    pub fn fold_for_width(widths: &[f32], room: f32, more_width: f32) -> Option<usize> {
        let total: f32 = widths.iter().sum();
        if total <= room {
            return None;
        }
        let mut used = more_width;
        let mut fits = 0;
        for width in widths {
            if used + width > room {
                break;
            }
            used += width;
            fits += 1;
        }
        Some(fits)
    }

    /// Mounted Horizon [`MenuBar`] widget ID.
    #[must_use]
    pub const fn widget_id(&self) -> Option<WidgetId> {
        self.widget
    }

    /// Build a fresh [`MenuBar`] widget ready to mount in the title bar or header band.
    /// Does not modify `ui`; call [`Self::mount`] to bind it.
    #[must_use]
    pub fn build_widget(&mut self, state: &MenuState) -> MenuBar {
        self.rebuild_registry(state);
        let mut bar = MenuBar::new().with_transparent_background(true);
        self.apply_to_bar(&mut bar, state);
        self.last_state = Some(state.clone());
        bar
    }

    /// Create and mount the [`MenuBar`] under `parent` (or as a root when `None`).
    pub fn mount(
        &mut self,
        ui: &mut Ui,
        parent: Option<WidgetId>,
        state: &MenuState,
    ) -> WidgetId {
        if let Some(existing) = self.widget {
            return existing;
        }
        let bar = self.build_widget(state);
        let id = match parent {
            Some(p) => ui.add_child(p, bar),
            None => ui.add(bar),
        };
        self.widget = Some(id);
        id
    }

    /// Detach and optionally remove the widget from `ui`.
    pub fn unmount(&mut self, ui: &mut Ui) {
        if let Some(id) = self.widget.take() {
            ui.remove(id);
        }
        self.last_state = None;
    }

    /// Push updated active command state (enabled/checked/recent files) into the [`MenuBar`].
    /// No-op when `state` is unchanged since the last sync.
    pub fn sync_state(&mut self, ui: &mut Ui, state: &MenuState) {
        let Some(id) = self.widget else {
            return;
        };
        let shape = self.shape_of(state);
        if self.last_state.as_ref() == Some(state) && self.last_shape.as_ref() == Some(&shape) {
            return;
        }
        if self.last_recent != state.recent_files || self.last_shape.as_ref() != Some(&shape) {
            self.rebuild_registry(state);
        }
        if let Some(bar) = ui.get_mut::<MenuBar>(id) {
            self.apply_to_bar(bar, state);
        }
        self.last_state = Some(state.clone());
    }

    /// Whether any dropdown menu on the bar is currently open.
    #[must_use]
    pub fn is_open(&self, ui: &Ui) -> bool {
        self.widget
            .and_then(|id| ui.get::<MenuBar>(id))
            .is_some_and(MenuBar::is_open)
    }

    /// Programmatically open a top-level menu by index (see [`menu_index`]).
    pub fn open_menu(&self, ui: &mut Ui, index: usize) -> bool {
        self.widget
            .and_then(|id| ui.get_mut::<MenuBar>(id))
            .is_some_and(|bar| bar.open_menu(index))
    }

    /// Close any open dropdown menu cleanly (re-syncs the bar snapshot to reset open state).
    pub fn dismiss(&self, ui: &mut Ui) {
        let Some(id) = self.widget else {
            return;
        };
        if !self.is_open(ui) {
            return;
        }
        let state = self.last_state.clone().unwrap_or_default();
        if let Some(bar) = ui.get_mut::<MenuBar>(id) {
            let entries = &self.entries;
            bar.set_commands(
                &self.registry,
                |cmd| entries.get(&cmd).is_some_and(|e| e.rule.is_enabled(&state)),
                |cmd| entries.get(&cmd).is_some_and(|e| e.rule.is_checked(&state)),
                |_| true,
            );
        }
    }

    /// Translate a Horizon widget action from the managed [`MenuBar`] into a real [`AppAction`].
    #[must_use]
    pub fn handle_action(&self, widget: WidgetId, action: &Action) -> Option<AppAction> {
        if self.widget != Some(widget) {
            return None;
        }
        let Action::Command(id) = action else {
            return None;
        };
        self.entries.get(id).map(|entry| entry.action.clone())
    }

    /// Number of registered actionable menu entries (excluding separators/submenu headers).
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// What the menus offer, for the command palette, in the order of the menus. The palette is where people look first
    /// for something they have seen in a menu.
    #[must_use]
    pub fn palette_commands(&self, state: &MenuState) -> Vec<PaletteCommand> {
        let mut entries: Vec<_> = self.entries.iter().filter(|(_, entry)| !entry.label.is_empty()).collect();
        entries.sort_by_key(|(id, _)| **id);
        let command = |(_, entry): (&u64, &MenuEntry)| {
            let id = match &entry.action {
                AppAction::RunCommand(id) => id.clone(),
                _ => format!("menu:{}:{}", entry.menu, entry.label),
            };
            let mut row = PaletteCommand::new(id, entry.label.as_str(), entry.action.clone())
                .with_category(entry.menu.as_str())
                .with_shortcut(entry.shortcut.as_str());
            if !entry.icon.is_empty() {
                row = row.with_icon(entry.icon.as_str());
            }
            row.source = CommandSource::Menu;
            row.enabled = entry.rule.is_enabled(state);
            row
        };
        entries.into_iter().map(command).collect()
    }

    /// Access the underlying [`CommandRegistry`].
    #[must_use]
    pub const fn registry(&self) -> &CommandRegistry {
        &self.registry
    }

    // ---- Internal builder -----------------------------------------------------------------------

    fn apply_to_bar(
        &self,
        bar: &mut MenuBar,
        state: &MenuState,
    ) {
        let entries = &self.entries;
        bar.set_commands(
            &self.registry,
            |cmd| entries.get(&cmd).is_some_and(|e| e.rule.is_enabled(state)),
            |cmd| entries.get(&cmd).is_some_and(|e| e.rule.is_checked(state)),
            |_| true,
        );
    }

    fn shape_of(&self, state: &MenuState) -> MenuShape {
        MenuShape {
            designer: state.designer_active,
            notebook: state.notebook_active,
            fold_from: self.fold_from,
            dusk: self.dusk,
            agents_ready: state.agents_ready,
        }
    }

    /// Where `path` really is. The same, unless its top-level menu is folded into `...`: the
    /// registry has one level of submenus, so a folded menu is a submenu of `...` and what was a
    /// submenu of it is flattened into its group, each row's label led by the submenu's name.
    fn route(&self, path: &str) -> (String, Option<String>) {
        let parts: Vec<&str> = path.split('/').collect();
        let top = parts[0];
        if !self.folded.iter().any(|t| *t == top) {
            return (path.to_owned(), None);
        }
        let group = parts.get(1).copied().unwrap_or("");
        let target = format!("{OVERFLOW_TITLE}/{OVERFLOW_GROUP}/{top}:{group}");
        let prefix = parts.get(2).and_then(|sub| {
            let name = sub.split(':').next().unwrap_or(sub);
            self.flat.get(&format!("{top}/{group}/{name}")).cloned()
        });
        (target, prefix)
    }

    /// Declares a top-level menu, as a submenu of `...` when it is folded.
    fn declare_top(&mut self, title: &'static str, groups: &[&str]) {
        if self.folded.iter().any(|t| *t == title) {
            let parent = format!("{OVERFLOW_TITLE}/{OVERFLOW_GROUP}");
            let _ = self
                .registry
                .declare_submenu(&parent, title, title, "", groups);
        } else {
            self.registry.declare_menu(title, groups);
        }
    }

    /// `declare_submenu` on a menu that may be folded (see [`Self::route`]): a submenu of a folded
    /// menu is only remembered, so its rows can lead with its name.
    fn declare_sub(
        &mut self,
        parent: &str,
        id: &str,
        label: &str,
        icon: &str,
        groups: &[&str],
    ) -> bool {
        let top = parent.split('/').next().unwrap_or(parent);
        if self.folded.iter().any(|t| *t == top) {
            self.flat.insert(format!("{parent}/{id}"), label.to_owned());
            return true;
        }
        self.registry
            .declare_submenu(parent, id, label, icon, groups)
            .is_ok()
    }

    fn add(
        &mut self,
        where_path: &str,
        label: impl Into<String>,
        shortcut: &str,
        icon: &str,
        action: AppAction,
        rule: Rule,
    ) {
        let label: String = label.into();
        let entry = MenuEntry {
            action,
            rule,
            menu: where_path.split('/').next().unwrap_or_default().to_owned(),
            // The files that were open last are what Go to File is for.
            label: if where_path.starts_with("File/open/recent") { String::new() } else { label.clone() },
            shortcut: shortcut.to_owned(),
            icon: icon.to_owned(),
        };
        let (where_path, prefix) = self.route(where_path);
        let label = match prefix {
            Some(prefix) => format!("{prefix}: {label}"),
            None => label,
        };
        if let Ok(id) =
            self.registry
                .add_command(&where_path, label, shortcut, icon, KeyUse::Shown, false)
        {
            self.entries.insert(id, entry);
        }
    }

    fn rebuild_registry(&mut self, state: &MenuState) {
        self.registry = CommandRegistry::new();
        self.entries.clear();
        self.last_recent = state.recent_files.clone();
        self.last_shape = Some(self.shape_of(state));
        self.folded.clear();
        self.flat.clear();

        if self.dusk {
            self.build_dusk_menus();
            return;
        }

        // Declare top-level menus matching C# Hex.Dawn/Shell/DawnScene.Menus.cs `DeclareMenus`: the
        // groups are C#'s, in C#'s order. `Selection`, `Layout` and `Notebook` are there only
        // while code, a `.hor` layout or a `.ipynb` is on screen.
        let titles = Self::titles(state);
        if let Some(from) = self.fold_from {
            self.folded = titles.iter().skip(from).copied().collect();
        }
        let groups: [(&str, &[&str]); 13] = [
            (
                "File",
                &["new", "open", "save", "close", "path", "workspace", "exit"],
            ),
            (
                "Edit",
                &["history", "find", "files", "comment", "selection"],
            ),
            ("Selection", &["select", "lines", "carets"]),
            (
                "Layout",
                &[
                    "add", "group", "move", "select", "screen", "preview", "skin",
                ],
            ),
            ("Notebook", &["run", "cells", "clear", "export", "kernel"]),
            (
                "View",
                &["palette", "sides", "panels", "appearance", "editor", "zoom"],
            ),
            ("Go", &["places", "open", "symbols", "problems"]),
            (
                "Run",
                &["debug", "step", "inspect", "run", "tasks", "check"],
            ),
            ("Test", &["tests"]),
            ("Terminal", &["terminals", "tasks", "pane", "options"]),
            (
                "Git",
                &["commit", "conflicts", "operation", "menus", "settings"],
            ),
            ("Agents", &["open", "chats", "harness", "data"]),
            ("Help", &["help", "about"]),
        ];
        // The menus that stay on the bar first, then `...` and the ones folded into it.
        for folded in [false, true] {
            if folded && !self.folded.is_empty() {
                self.registry
                    .declare_menu(OVERFLOW_TITLE, &[OVERFLOW_GROUP]);
            }
            for title in &titles {
                if self.folded.contains(title) != folded {
                    continue;
                }
                if let Some((_, menu_groups)) = groups.iter().find(|(name, _)| name == title) {
                    self.declare_top(*title, menu_groups);
                }
            }
        }

        self.build_file_menu(&state.recent_files);
        self.build_edit_menus(false);
        if state.designer_active {
            self.build_layout_menu();
        }
        if state.notebook_active {
            self.build_notebook_menu();
        }
        self.build_view_menu();
        self.build_go_menu();
        self.build_run_menu();
        self.build_test_menu();
        self.build_terminal_menu();
        self.build_git_menu();
        self.build_agents_menu();
        self.build_help_menu();
    }

    /// Dusk's own bar (C# `DuskScene.Chrome.cs` `BuildMenus`): `Terminal`, `View` and `Help`, every
    /// row the command `dusk_mode::menus` names, run by `AppAction::RunCommand`. The groups are
    /// the runs between separators.
    fn build_dusk_menus(&mut self) {
        use crate::dusk_mode::DuskMenuEntry;
        const GROUPS: [&str; 6] = ["g0", "g1", "g2", "g3", "g4", "g5"];
        for menu in crate::dusk_mode::menus() {
            let separators = menu
                .entries
                .iter()
                .filter(|entry| matches!(entry, DuskMenuEntry::Separator))
                .count();
            let groups = &GROUPS[..=separators.min(GROUPS.len() - 1)];
            self.registry.declare_menu(menu.title, groups);
            let mut group = 0;
            for entry in &menu.entries {
                match entry {
                    DuskMenuEntry::Separator => group = (group + 1).min(GROUPS.len() - 1),
                    DuskMenuEntry::Item {
                        label,
                        command,
                        shortcut,
                        icon,
                    } => {
                        let path = format!("{}/{}", menu.title, GROUPS[group]);
                        self.add(&path, *label, shortcut, icon, run(command), Rule::Always);
                    }
                }
            }
        }
    }

    /// File (C# `DawnScene.Documents.cs`, `DawnScene.Settings.cs`, `HexExplorer.Workspace.cs`).
    fn build_file_menu(&mut self, recent_files: &[PathBuf]) {
        // C# binds Ctrl+N to New Scratchpad (`documents.new_scratchpad`); New File has no key.
        self.add(
            "File/new",
            "New Scratchpad",
            "Ctrl+N",
            "note",
            run("dawn.new_scratchpad"),
            Rule::Always,
        );
        self.add(
            "File/new",
            "New Scratchpad in...",
            "Ctrl+Alt+N",
            "note",
            run("dawn.new_scratchpad_in"),
            Rule::Always,
        );
        self.add(
            "File/new",
            "New File...",
            "",
            "file_add",
            AppAction::NewFile,
            Rule::Always,
        );
        self.add(
            "File/new",
            "New Window",
            "Ctrl+Shift+N",
            "empty-window",
            run("file.new_window"),
            Rule::Always,
        );
        self.add(
            "File/new",
            "New Project...",
            "",
            "new-folder",
            run("hidl.new_project"),
            Rule::Always,
        );
        self.add(
            "File/new",
            "HIDL Project Configuration...",
            "",
            "settings-gear",
            run("hidl.project_settings"),
            Rule::Always,
        );
        self.add(
            "File/open",
            "Open...",
            "Ctrl+O",
            "folder-opened",
            AppAction::OpenFileDialog,
            Rule::Always,
        );
        self.add(
            "File/open",
            "Open Folder...",
            "Ctrl+Alt+O",
            "root-folder-opened",
            AppAction::OpenFolderDialog,
            Rule::Always,
        );
        self.add("File/open", "Clone Repository...", "", "repo-clone", run("vcs.clone"), Rule::Always);
        if self.declare_sub(
            "File/open",
            "samples",
            "Open Sample Project",
            "package",
            &["items"],
        ) {
            for sample in crate::hidl_project::samples::BUNDLED_SAMPLES {
                self.add(
                    "File/open/samples:items",
                    sample.title,
                    "",
                    "play",
                    run(sample.command_id),
                    Rule::Always,
                );
            }
        }
        if !recent_files.is_empty()
            && self.declare_sub("File/open", "recent", "Open Recent", "history", &["items", "more"])
        {
            for (idx, path) in recent_files.iter().take(SHOWN_RECENT).enumerate() {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| path.display().to_string());
                let label = format!("{}. {name}", idx + 1);
                let action = if path.is_dir() {
                    AppAction::OpenFolder(path.clone())
                } else {
                    AppAction::OpenFile(path.clone())
                };
                self.add(
                    "File/open/recent:items",
                    label,
                    "",
                    file_icon_for_path(path),
                    action,
                    Rule::Always,
                );
            }
            self.add("File/open/recent:more", "More...", "", "", run("file.open_recent"), Rule::Always);
            self.add("File/open/recent:more", "Clear Recently Opened", "", "", run("file.clear_recent"), Rule::Always);
        }
        self.add(
            "File/save",
            "Save",
            "Ctrl+S",
            "save",
            AppAction::SaveActive,
            Rule::ActiveFile,
        );
        self.add(
            "File/save",
            "Save As...",
            "",
            "save-as",
            AppAction::SaveActiveAs,
            Rule::ActiveFile,
        );
        self.add(
            "File/save",
            "Save All",
            "Ctrl+Shift+S",
            "save-all",
            AppAction::SaveAll,
            Rule::DirtyFile,
        );
        self.add(
            "File/save",
            "Revert File",
            "",
            "discard",
            AppAction::RevertActive,
            Rule::ActivePathAndDirty,
        );
        self.add(
            "File/close",
            "Close Tab",
            "Ctrl+W",
            "close",
            AppAction::CloseActiveTab,
            Rule::ActiveFile,
        );
        self.add(
            "File/close",
            "Close Other Tabs",
            "",
            "clear-all",
            run("documents.close_others"),
            Rule::MultipleTabs,
        );
        self.add(
            "File/close",
            "Close Tabs to the Right",
            "",
            "",
            run("documents.close_right"),
            Rule::MultipleTabs,
        );
        self.add(
            "File/close",
            "Close All Tabs",
            "Ctrl+K Ctrl+W",
            "close-all",
            run("documents.close_all"),
            Rule::ActiveFile,
        );
        self.add(
            "File/close",
            "Close Folder",
            "Ctrl+K F",
            "",
            run("file.close_folder"),
            Rule::Workspace,
        );
        self.add(
            "File/close",
            "Pin or Unpin Tab",
            "Ctrl+K Shift+Enter",
            "pin",
            run("documents.pin"),
            Rule::ActiveFile,
        );
        self.add(
            "File/close",
            "Reopen Closed Editor",
            "Ctrl+Shift+T",
            "history",
            run("documents.reopen_closed"),
            Rule::Always,
        );
        self.add(
            "File/path",
            "Copy Path",
            "Shift+Alt+C",
            "link",
            run("file.copy_path"),
            Rule::ActivePath,
        );
        self.add(
            "File/path",
            "Copy Relative Path",
            "Ctrl+K Ctrl+Shift+C",
            "file-symlink-file",
            run("file.copy_relative_path"),
            Rule::ActivePath,
        );
        self.add(
            "File/path",
            "Reveal in File Explorer",
            "Shift+Alt+R",
            "files",
            run("file.reveal"),
            Rule::ActivePath,
        );
        self.add(
            "File/path",
            "Compare with Saved",
            "Ctrl+K D",
            "diff",
            run("diff.compare_saved"),
            Rule::ActivePath,
        );
        self.add(
            "File/path",
            "Compare with Clipboard",
            "Ctrl+K C",
            "diff",
            run("diff.compare_clipboard"),
            Rule::ActiveFile,
        );
        self.add(
            "File/workspace",
            "Refresh Explorer",
            "",
            "refresh",
            AppAction::RefreshWorkspace,
            Rule::Workspace,
        );
        if self.declare_sub(
            "File/workspace",
            "prefs",
            "Preferences",
            "settings-gear",
            &["main"],
        ) {
            self.add(
                "File/workspace/prefs:main",
                "Settings...",
                "Ctrl+,",
                "settings_gear",
                AppAction::OpenSettings,
                Rule::SettingsOpen,
            );
            self.add(
                "File/workspace/prefs:main",
                "Keyboard Shortcuts...",
                "Ctrl+K Ctrl+S",
                "keyboard",
                run("open_shortcuts"),
                Rule::Always,
            );
            self.add(
                "File/workspace/prefs:main",
                "Extensions...",
                "Ctrl+Shift+X",
                "extensions",
                run("extensions.manager"),
                Rule::Always,
            );
            self.add(
                "File/workspace/prefs:main",
                "Snippets...",
                "",
                "symbol-snippet",
                run("snippets.configure"),
                Rule::Always,
            );
        }
        self.add(
            "File/exit",
            "Exit",
            crate::settings::QUIT,
            "close",
            AppAction::Quit,
            Rule::Always,
        );
    }

    /// Edit and Selection (C# `DawnScene.Documents.cs`, `HexCodeEditing.FindBar.cs`, `DawnScene.Code.cs`).
    fn build_edit_menus(&mut self, code_menu: bool) {
        self.add(
            "Edit/history",
            "Undo",
            "Ctrl+Z",
            "discard",
            AppAction::Undo,
            Rule::CanUndo,
        );
        self.add(
            "Edit/history",
            "Redo",
            crate::settings::REDO,
            "redo",
            AppAction::Redo,
            Rule::CanRedo,
        );
        self.add("Edit/clipboard", "Cut", "Ctrl+X", "", run("edit.cut"), Rule::ActiveFile);
        self.add("Edit/clipboard", "Copy", "Ctrl+C", "copy", run("edit.copy"), Rule::ActiveFile);
        self.add("Edit/clipboard", "Paste", "Ctrl+V", "clippy", run("edit.paste"), Rule::ActiveFile);
        self.add("Edit/clipboard", "Copy with Syntax Highlighting", "", "", run("edit.copy_with_colors"), Rule::ActiveFile);
        self.add(
            "Edit/find",
            "Find...",
            "Ctrl+F",
            "search",
            AppAction::FindInFile,
            Rule::ActiveFile,
        );
        self.add(
            "Edit/find",
            "Replace...",
            crate::settings::REPLACE,
            "replace",
            AppAction::ReplaceInFile,
            Rule::ActiveFile,
        );
        self.add(
            "Edit/files",
            "Find in Files...",
            "Ctrl+Shift+F",
            "search",
            AppAction::OpenFindInFiles,
            Rule::Workspace,
        );
        self.add(
            "Edit/files",
            "Replace in Files...",
            "Ctrl+Shift+H",
            "replace-all",
            AppAction::ReplaceInFiles,
            Rule::Workspace,
        );
        self.add(
            "Edit/comment",
            "Toggle Line Comment",
            "Ctrl+/",
            "comment",
            run("edit.toggle_comment"),
            Rule::ActiveFile,
        );
        self.add(
            "Edit/comment",
            "Toggle Block Comment",
            "Shift+Alt+A",
            "comment-discussion",
            run("edit.toggle_block_comment"),
            Rule::ActiveFile,
        );
        self.add(
            "Edit/comment",
            "Format Document",
            "Shift+Alt+F",
            "check",
            AppAction::FormatActive,
            Rule::ActiveFile,
        );
        self.add(
            "Edit/comment",
            "Actions and Quick Fixes...",
            "Ctrl+.",
            "lightbulb",
            run("lsp.code_actions"),
            Rule::ActiveFile,
        );
        self.add("Edit/comment", "Organize Imports", "Shift+Alt+O", "", run("lsp.organize_imports"), Rule::ActiveFile);
        self.add("Edit/comment", "Fix All", "", "", run("lsp.fix_all"), Rule::ActiveFile);

        // Selection: select, lines, carets (C# `DawnScene.Code.cs`). It is under Edit always and a
        // menu of its own on the bar while code is on screen, as in C#.
        let _ = self.declare_sub(
            "Edit/selection",
            "selection",
            "Selection",
            "selection",
            &["select", "lines", "carets"],
        );
        let editing = [
            (
                "Edit/selection/selection:select",
                "Select All",
                "Ctrl+A",
                "selection",
                "edit.select_all",
            ),
            (
                "Edit/selection/selection:select",
                "Select Line",
                "Ctrl+L",
                "horizontal-rule",
                "edit.expand_selection",
            ),
            (
                "Edit/selection/selection:select",
                "Select Word",
                "",
                "whole-word",
                "edit.select_word",
            ),
            (
                "Edit/selection/selection:select",
                "Expand Selection",
                "Shift+Alt+Right",
                "add",
                "edit.grow_selection",
            ),
            (
                "Edit/selection/selection:select",
                "Shrink Selection",
                "Shift+Alt+Left",
                "remove",
                "edit.shrink_selection",
            ),
            (
                "Edit/selection/selection:select",
                "Select to Bracket",
                "",
                "",
                "edit.select_to_bracket",
            ),
            (
                "Edit/selection/selection:lines",
                "Remove Brackets",
                "Ctrl+Alt+Backspace",
                "",
                "edit.remove_brackets",
            ),
            (
                "Edit/selection/selection:lines",
                "Copy Line Up",
                "Shift+Alt+Up",
                "arrow-circle-up",
                "edit.copy_line_up",
            ),
            (
                "Edit/selection/selection:lines",
                "Copy Line Down",
                "Shift+Alt+Down",
                "arrow-circle-down",
                "edit.copy_line_down",
            ),
            (
                "Edit/selection/selection:lines",
                "Move Line Up",
                "Alt+Up",
                "arrow-up",
                "edit.move_line_up",
            ),
            (
                "Edit/selection/selection:lines",
                "Move Line Down",
                "Alt+Down",
                "arrow-down",
                "edit.move_line_down",
            ),
            (
                "Edit/selection/selection:lines",
                "Duplicate Line",
                "Ctrl+Shift+D",
                "clone",
                "edit.duplicate_line",
            ),
            (
                "Edit/selection/selection:lines",
                "Delete Line",
                "Ctrl+Shift+K",
                "trash",
                "edit.delete_line",
            ),
            (
                "Edit/selection/selection:lines",
                "Join Lines",
                "Ctrl+Shift+J",
                "link",
                "edit.join_lines",
            ),
            (
                "Edit/selection/selection:lines",
                "Insert Line Below",
                "Ctrl+Enter",
                "add",
                "edit.open_line_below",
            ),
            (
                "Edit/selection/selection:lines",
                "Insert Line Above",
                "Ctrl+Shift+Enter",
                "add",
                "edit.open_line_above",
            ),
            (
                "Edit/selection/selection:lines",
                "Sort Lines Ascending",
                "",
                "",
                "edit.sort_lines",
            ),
            (
                "Edit/selection/selection:lines",
                "Sort Lines Descending",
                "",
                "",
                "edit.sort_lines_backward",
            ),
            (
                "Edit/selection/selection:lines",
                "Delete Duplicate Lines",
                "",
                "",
                "edit.remove_double_lines",
            ),
            (
                "Edit/selection/selection:lines",
                "Surround with Snippet...",
                "",
                "",
                "snippets.surround",
            ),
            (
                "Edit/selection/selection:lines",
                "Trim Trailing Whitespace",
                "Ctrl+K Ctrl+X",
                "",
                "edit.trim_line_ends",
            ),
            (
                "Edit/selection/selection:carets",
                "Add Next Occurrence",
                "Ctrl+D",
                "add",
                "edit.add_next_occurrence",
            ),
            (
                "Edit/selection/selection:carets",
                "Select All Occurrences",
                "Ctrl+Shift+L",
                "list-filter",
                "edit.select_all_occurrences",
            ),
            (
                "Edit/selection/selection:carets",
                "Skip Occurrence",
                "Ctrl+K Ctrl+N",
                "",
                "edit.skip_occurrence",
            ),
            (
                "Edit/selection/selection:carets",
                "Undo Cursor Move",
                "Ctrl+U",
                "discard",
                "edit.undo_caret",
            ),
            (
                "Edit/selection/selection:carets",
                "Add Cursor Above",
                "Ctrl+Alt+Up",
                "arrow-small-up",
                "edit.add_caret_above",
            ),
            (
                "Edit/selection/selection:carets",
                "Add Cursor Below",
                "Ctrl+Alt+Down",
                "arrow-small-down",
                "edit.add_caret_below",
            ),
            (
                "Edit/selection/selection:carets",
                "Single Cursor",
                "Esc",
                "circle-small-filled",
                "edit.collapse_carets",
            ),
        ];
        for (path, label, shortcut, icon, id) in editing {
            self.add(path, label, shortcut, icon, run(id), Rule::ActiveFile);
            if code_menu {
                let group = path.rsplit(':').next().unwrap_or("select");
                self.add(
                    &format!("Selection/{group}"),
                    label,
                    shortcut,
                    icon,
                    run(id),
                    Rule::ActiveFile,
                );
            }
        }
        let columns = ["Edit/selection/selection:carets", "Selection/carets"];
        for path in columns.into_iter().take(if code_menu { 2 } else { 1 }) {
            let toggle = run("view.toggle_column_selection");
            self.add(path, "Column Selection Mode", "", "", toggle, Rule::Shows(EditorPart::ColumnSelection));
        }
    }

    /// Layout (C# `HexDesigner.Selection.cs`, `HexDesigner.cs`): the `.hor` designer's own menu.
    fn build_layout_menu(&mut self) {
        let rows = [
            (
                "Layout/group",
                "Group",
                "Ctrl+G",
                "group-by-ref-type",
                "designer.group",
            ),
            (
                "Layout/group",
                "Ungroup",
                "Ctrl+Shift+G",
                "ungroup-by-ref-type",
                "designer.ungroup",
            ),
            (
                "Layout/move",
                "Re-anchor on Drop",
                "",
                "pin",
                "designer.toggle_auto_anchor",
            ),
            (
                "Layout/move",
                "Anchor to Nearest Edge",
                "",
                "pin",
                "designer.anchor_nearest",
            ),
            (
                "Layout/select",
                "Select All",
                "Ctrl+A",
                "selection",
                "designer.select_all",
            ),
            (
                "Layout/select",
                "Deselect All",
                "Esc",
                "circle-slash",
                "designer.deselect_all",
            ),
            (
                "Layout/select",
                "Show All Layers",
                "",
                "eye",
                "designer.show_all_layers",
            ),
            (
                "Layout/select",
                "Unlock All",
                "",
                "unlock",
                "designer.unlock_all",
            ),
            (
                "Layout/select",
                "Show All Hidden",
                "",
                "eye",
                "designer.show_all_hidden",
            ),
            (
                "Layout/select",
                "Show Code",
                "F12",
                "code",
                "designer.show_code",
            ),
            (
                "Layout/select",
                "Go to Text",
                "Ctrl+F12",
                "symbol-key",
                "designer.go_to_text",
            ),
            (
                "Layout/select",
                "Edit Text",
                "Enter",
                "edit",
                "designer.edit_text",
            ),
            (
                "Layout/preview",
                "Open Comparison Report...",
                "",
                "report",
                "designer.open_matrix_report",
            ),
            (
                "Layout/preview",
                "Jump to Next Issue",
                "",
                "warning",
                "designer.next_screen_issue",
            ),
        ];
        for (path, label, shortcut, icon, id) in rows {
            self.add(path, label, shortcut, icon, run(id), Rule::Designer);
        }
    }

    /// Notebook (C# `NotebookController.Commands.cs`): run, cells, outputs and the kernel.
    fn build_notebook_menu(&mut self) {
        let rows = [
            (
                "Notebook/run",
                "Run Cell",
                "Ctrl+Enter",
                "play",
                "notebook.run_cell",
            ),
            (
                "Notebook/run",
                "Run Cell and Select Next",
                "Shift+Enter",
                "run-below",
                "notebook.run_and_next",
            ),
            (
                "Notebook/run",
                "Run Cell and Insert Below",
                "Alt+Enter",
                "add",
                "notebook.run_and_insert",
            ),
            ("Notebook/run", "Run All", "", "run-all", "notebook.run_all"),
            (
                "Notebook/run",
                "Run All Above",
                "",
                "run-above",
                "notebook.run_above",
            ),
            (
                "Notebook/run",
                "Run All Below",
                "",
                "run-below",
                "notebook.run_below",
            ),
            (
                "Notebook/cells",
                "Add Code Cell Below",
                "B",
                "add",
                "notebook.add_code",
            ),
            (
                "Notebook/cells",
                "Add Code Cell Above",
                "A",
                "add",
                "notebook.add_code_above",
            ),
            (
                "Notebook/cells",
                "Add Markdown Cell",
                "",
                "markdown",
                "notebook.add_markdown",
            ),
            (
                "Notebook/cells",
                "Delete Cell",
                "D D",
                "trash",
                "notebook.delete_cell",
            ),
            (
                "Notebook/cells",
                "Move Cell Up",
                "Ctrl+Shift+Up",
                "arrow-up",
                "notebook.move_up",
            ),
            (
                "Notebook/cells",
                "Move Cell Down",
                "Ctrl+Shift+Down",
                "arrow-down",
                "notebook.move_down",
            ),
            (
                "Notebook/cells",
                "Change to Code",
                "Y",
                "code",
                "notebook.to_code",
            ),
            (
                "Notebook/cells",
                "Change to Markdown",
                "M",
                "markdown",
                "notebook.to_markdown",
            ),
            (
                "Notebook/cells",
                "Change to Raw",
                "R",
                "file",
                "notebook.to_raw",
            ),
            (
                "Notebook/clear",
                "Toggle Output",
                "O",
                "fold",
                "notebook.toggle_output",
            ),
            (
                "Notebook/clear",
                "Copy Output",
                "",
                "copy",
                "notebook.copy_output",
            ),
            (
                "Notebook/clear",
                "Clear Outputs",
                "",
                "clear-all",
                "notebook.clear_outputs",
            ),
            (
                "Notebook/clear",
                "Clear All Outputs",
                "",
                "clear-all",
                "notebook.clear_all",
            ),
            (
                "Notebook/kernel",
                "Restart Kernel",
                "",
                "debug-restart",
                "notebook.restart_kernel",
            ),
            (
                "Notebook/kernel",
                "Interrupt Kernel",
                "",
                "debug-stop",
                "notebook.interrupt_kernel",
            ),
        ];
        for (path, label, shortcut, icon, id) in rows {
            self.add(path, label, shortcut, icon, run(id), Rule::Notebook);
        }
    }

    /// View (C# `DawnScene.Menus.cs` `AddWindowCommands`).
    fn build_view_menu(&mut self) {
        self.add(
            "View/palette",
            "Command Palette...",
            "Ctrl+Shift+P",
            "symbol-misc",
            AppAction::ToggleCommandPalette,
            Rule::Always,
        );
        self.add(
            "View/sides",
            "Explorer",
            "Ctrl+Shift+E",
            "files",
            AppAction::ShowSidebarView(SidebarView::Explorer),
            Rule::SidebarChecked(SidebarView::Explorer),
        );
        self.add(
            "View/sides",
            "Search",
            "",
            "search",
            AppAction::ShowSidebarView(SidebarView::Search),
            Rule::SidebarChecked(SidebarView::Search),
        );
        self.add(
            "View/sides",
            "Source Control",
            "Ctrl+Shift+G",
            "source_control",
            AppAction::ShowSidebarView(SidebarView::SourceControl),
            Rule::SidebarChecked(SidebarView::SourceControl),
        );
        self.add(
            "View/sides",
            "Tools",
            "",
            "tools",
            AppAction::ShowSidebarView(SidebarView::Tools),
            Rule::SidebarChecked(SidebarView::Tools),
        );
        self.add(
            "View/sides",
            "Refresh Source Control",
            "",
            "refresh",
            AppAction::RefreshVcs,
            Rule::Workspace,
        );
        self.add(
            "View/panels",
            "Problems",
            "Ctrl+Shift+M",
            "error",
            AppAction::ShowBottomTab(BottomTab::Problems),
            Rule::BottomChecked(BottomTab::Problems),
        );
        self.add(
            "View/panels",
            "Output",
            "",
            "output",
            AppAction::ShowBottomTab(BottomTab::Output),
            Rule::BottomChecked(BottomTab::Output),
        );
        self.add(
            "View/panels",
            "Debug Console",
            "Ctrl+Shift+Y",
            "debug_console",
            AppAction::RunCommand("debug.show_console".to_owned()),
            Rule::BottomChecked(BottomTab::DebugConsole),
        );
        self.add(
            "View/panels",
            "Terminal",
            "Ctrl+`",
            "terminal",
            AppAction::ToggleOrFocusTerminal,
            Rule::BottomChecked(BottomTab::Terminal),
        );
        self.add(
            "View/appearance",
            "Side Bar",
            "Ctrl+B",
            "layout-sidebar-left",
            AppAction::ToggleSidebar,
            Rule::SidebarOpen,
        );
        self.add(
            "View/appearance",
            "Panel",
            "Ctrl+J",
            "layout-panel",
            AppAction::ToggleBottomPanel,
            Rule::BottomOpen,
        );
        self.add(
            "View/appearance",
            "Toggle Full Screen",
            "Shift+Alt+Enter",
            "screen-full",
            run("view.full_screen"),
            Rule::Always,
        );
        self.add(
            "View/appearance",
            "Toggle Compact Title Bar",
            "",
            "layout-menubar",
            run("view.toggle_compact_title_bar"),
            Rule::CompactChecked,
        );
        if self.declare_sub(
            "View/appearance",
            "theme",
            "Theme",
            "symbol_misc",
            &["themes"],
        ) {
            for (idx, &(key, title)) in AVAILABLE_THEMES.iter().enumerate() {
                self.add(
                    "View/appearance/theme:themes",
                    title,
                    "",
                    "",
                    AppAction::RunCommand(format!("theme.set:{key}")),
                    Rule::ThemeIndex(idx),
                );
            }
        }
        self.add(
            "View/editor",
            "Split Editor",
            "Ctrl+\\",
            "split-horizontal",
            run("editor.split"),
            Rule::ActiveFile,
        );
        self.add(
            "View/editor",
            "Split Editor Down",
            "Ctrl+K Ctrl+\\",
            "split-vertical",
            run("editor.split_down"),
            Rule::ActiveFile,
        );
        self.add(
            "View/editor",
            "Tab Moves Focus",
            "Ctrl+M",
            "arrow-right",
            run("view.toggle_tab_moves_focus"),
            Rule::Always,
        );
        for (label, shortcut, id, part) in [
            ("Word Wrap", "Alt+Z", "dawn.word_wrap", EditorPart::WordWrap),
            ("Minimap", "", "view.toggle_minimap", EditorPart::Minimap),
            ("Render Whitespace", "", "view.toggle_whitespace", EditorPart::Whitespace),
            ("Sticky Scroll", "", "view.toggle_sticky_scroll", EditorPart::StickyScroll),
            ("Breadcrumbs", "", "view.toggle_breadcrumbs", EditorPart::Breadcrumbs),
        ] {
            self.add("View/shows", label, shortcut, "", run(id), Rule::Shows(part));
        }
        self.add(
            "View/zoom",
            "Zoom In",
            "Ctrl+=",
            "zoom-in",
            AppAction::ZoomIn,
            Rule::Always,
        );
        self.add(
            "View/zoom",
            "Zoom Out",
            "Ctrl+-",
            "zoom-out",
            AppAction::ZoomOut,
            Rule::Always,
        );
        self.add(
            "View/zoom",
            "Reset Zoom",
            "Ctrl+0",
            "screen-normal",
            AppAction::ZoomReset,
            Rule::Always,
        );
    }

    /// Go (C# `DawnScene.Find.cs`, `DawnScene.Places.cs`, `DawnScene.Diff.cs`, `DawnScene.Code.cs`).
    fn build_go_menu(&mut self) {
        self.add(
            "Go/places",
            "Back",
            crate::settings::GO_BACK,
            "arrow-left",
            run("places.back"),
            Rule::Always,
        );
        self.add(
            "Go/places",
            "Forward",
            crate::settings::GO_FORWARD,
            "arrow-right",
            run("places.forward"),
            Rule::Always,
        );
        self.add(
            "Go/places",
            "Last Edit Location",
            "Ctrl+K Ctrl+Q",
            "edit",
            run("places.last_edit"),
            Rule::Always,
        );
        self.add(
            "Go/places",
            "Next Change",
            "Alt+F5",
            "triangle-down",
            run("diff.next_change"),
            Rule::ActiveFile,
        );
        self.add(
            "Go/places",
            "Previous Change",
            "Shift+Alt+F5",
            "triangle-up",
            run("diff.prev_change"),
            Rule::ActiveFile,
        );
        self.add(
            "Go/open",
            "Go to File...",
            "Ctrl+P",
            "go-to-file",
            AppAction::OpenQuickOpen,
            Rule::Always,
        );
        self.add(
            "Go/open",
            "Go to Line...",
            "Ctrl+G",
            "list-ordered",
            AppAction::OpenGoToLine,
            Rule::ActiveFile,
        );
        self.add(
            "Go/open",
            "Go to Symbol...",
            "Ctrl+Shift+.",
            "symbol-variable",
            AppAction::OpenGoToSymbol,
            Rule::ActiveFile,
        );
        self.add(
            "Go/open",
            "Go to All...",
            "Ctrl+T",
            "symbol-class",
            AppAction::GoToAll,
            Rule::Always,
        );
        self.add(
            "Go/open",
            "Next Tab",
            "Ctrl+Tab",
            "",
            AppAction::NextTab,
            Rule::MultipleTabs,
        );
        self.add(
            "Go/open",
            "Previous Tab",
            "Ctrl+Shift+Tab",
            "",
            AppAction::PrevTab,
            Rule::MultipleTabs,
        );
        self.add(
            "Go/symbols",
            "Go to Definition",
            "F12",
            "target",
            AppAction::GoToDefinition,
            Rule::ActiveFile,
        );
        self.add(
            "Go/symbols",
            "Find All References",
            "Shift+F12",
            "references",
            AppAction::FindReferences,
            Rule::ActiveFile,
        );
        self.add(
            "Go/symbols",
            "Go to Implementation",
            "Ctrl+F12",
            "",
            run("lsp.go_to_implementation"),
            Rule::ActiveFile,
        );
        self.add("Go/symbols", "Go to Declaration", "", "", run("lsp.go_to_declaration"), Rule::ActiveFile);
        self.add(
            "Go/symbols",
            "Go to Type Definition",
            "",
            "",
            run("lsp.go_to_type_definition"),
            Rule::ActiveFile,
        );
        self.add(
            "Go/symbols",
            "Show Incoming Calls",
            "Alt+Shift+H",
            "",
            run("editor.callers"),
            Rule::ActiveFile,
        );
        self.add(
            "Go/symbols",
            "Show Outgoing Calls",
            "",
            "",
            run("editor.called"),
            Rule::ActiveFile,
        );
        self.add("Go/symbols", "Show Supertypes", "", "", run("editor.supertypes"), Rule::ActiveFile);
        self.add("Go/symbols", "Show Subtypes", "", "", run("editor.subtypes"), Rule::ActiveFile);
        self.add(
            "Go/symbols",
            "Rename Symbol...",
            "F2",
            "edit",
            run("lsp.rename"),
            Rule::ActiveFile,
        );
        self.add(
            "Go/symbols",
            "Show Hover",
            "Ctrl+Shift+I",
            "info",
            run("lsp.hover"),
            Rule::ActiveFile,
        );
    }

    /// Run (C# `HexDebugging.cs`, `DawnScene.Code.cs`, `HexTasks.cs`).
    fn build_run_menu(&mut self) {
        self.add(
            "Run/publish",
            "Publish Game...",
            "",
            "package",
            run("engine.publish_game"),
            Rule::Workspace,
        );
        self.add(
            "Run/publish",
            "Open in Engine",
            "",
            "preview",
            run("engine.open_in_engine"),
            Rule::ActiveFile,
        );
        self.add(
            "Run/debug",
            "Start Debugging",
            "F5",
            "debug-alt",
            run("debug.continue"),
            Rule::Workspace,
        );
        self.add(
            "Run/debug",
            "Stop Debugging",
            "Shift+F5",
            "debug-stop",
            run("debug.stop"),
            Rule::Running,
        );
        self.add(
            "Run/debug",
            "Restart Debugging",
            "Ctrl+Shift+F5",
            "debug-restart",
            run("debug.restart"),
            Rule::Debugging,
        );
        self.add(
            "Run/step",
            "Run to Cursor",
            "Ctrl+F10",
            "debug-continue",
            run("debug.run_to_cursor"),
            Rule::Debugging,
        );
        self.add(
            "Run/step",
            "Step Over",
            "F10",
            "debug-step-over",
            run("debug.step_over"),
            Rule::Debugging,
        );
        self.add(
            "Run/step",
            "Step Into",
            "F11",
            "debug-step-into",
            run("debug.step_into"),
            Rule::Debugging,
        );
        self.add(
            "Run/step",
            "Step Out",
            "Shift+F11",
            "debug-step-out",
            run("debug.step_out"),
            Rule::Debugging,
        );
        self.add(
            "Run/inspect",
            "Toggle Breakpoint",
            "F9",
            "debug-breakpoint",
            run("debug.toggle_breakpoint"),
            Rule::ActivePath,
        );
        self.add(
            "Run/inspect",
            "Edit Breakpoint Condition...",
            "",
            "debug-breakpoint-conditional",
            run("debug.breakpoint.condition"),
            Rule::ActivePath,
        );
        self.add(
            "Run/inspect",
            "Enable/Disable Breakpoint",
            "Ctrl+F9",
            "circle",
            run("debug.toggle_breakpoint_enabled"),
            Rule::ActivePath,
        );
        self.add(
            "Run/inspect",
            "Copy Call Stack",
            "",
            "copy",
            run("debug.copy_call_stack"),
            Rule::Debugging,
        );
        self.add(
            "Run/run",
            "Run Without Debugging",
            "Ctrl+F5",
            "play-circle",
            run("run.without_debugging"),
            Rule::Workspace,
        );
        self.add(
            "Run/run",
            "Select Launch Configuration...",
            "",
            "play",
            run("run.select_target"),
            Rule::Workspace,
        );
        self.add(
            "Run/hidl",
            "Step Back",
            "",
            "debug-step-back",
            run("hidl.step_back"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Reverse Continue",
            "Alt+F5",
            "debug-reverse-continue",
            run("hidl.reverse_continue"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Fix and Resume",
            "",
            "debug-restart-frame",
            run("hidl.fix_and_resume"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Time Travel",
            "",
            "history",
            run("debug.time_travel"),
            Rule::Shows(EditorPart::TimeTravel),
        );
        self.add(
            "Run/hidl",
            "Toggle Inline Live Values",
            "",
            "eye",
            run("hidl.toggle_live_values"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Toggle Execution Heatmap",
            "",
            "flame",
            run("hidl.toggle_heatmap"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Record Deterministic Replay",
            "",
            "record",
            run("hidl.replay_record"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Verify Replay",
            "",
            "verified",
            run("hidl.replay_verify"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "Build Standalone HIDL Executable (.exe)",
            "",
            "package",
            run("hidl.build_exe"),
            Rule::Always,
        );
        self.add(
            "Run/hidl",
            "HIDL Build Center...",
            "",
            "tools",
            run("hidl.build_center"),
            Rule::Always,
        );
        self.add(
            "Run/tasks",
            "Configure Tasks...",
            "",
            "tools",
            run("tasks.configure_tasks"),
            Rule::Workspace,
        );
        self.add(
            "Run/check",
            "Trigger Completion",
            "Ctrl+Space",
            "symbol-keyword",
            AppAction::TriggerCompletion,
            Rule::ActiveFile,
        );
    }

    /// Terminal (C# `DawnScene.Menus.cs` `AddTerminalCommands`, `HexTasks.cs`).
    fn build_terminal_menu(&mut self) {
        self.add(
            "Terminal/terminals",
            "New Terminal",
            "Ctrl+Shift+`",
            "add",
            AppAction::NewTerminal,
            Rule::Always,
        );
        self.add(
            "Terminal/terminals",
            "New Terminal with Profile...",
            "",
            "terminal",
            run("terminal.new_with_profile"),
            Rule::Always,
        );
        self.add(
            "Terminal/terminals",
            "Split Terminal",
            "",
            "split-horizontal",
            run("terminal.split"),
            Rule::Always,
        );
        self.add(
            "Terminal/tasks",
            "Run Build Task",
            "Ctrl+Shift+B",
            "tools",
            run("tasks.run_build_task"),
            Rule::Workspace,
        );
        self.add(
            "Terminal/tasks",
            "Run Task...",
            "",
            "run-all",
            run("tasks.run_task"),
            Rule::Workspace,
        );
        self.add(
            "Terminal/tasks",
            "Run Selected Text",
            "",
            "run",
            run("terminal.run_selection"),
            Rule::ActiveFile,
        );
        self.add(
            "Terminal/tasks",
            "Configure Tasks",
            "",
            "settings-gear",
            run("tasks.configure_tasks"),
            Rule::Workspace,
        );
        self.add(
            "Terminal/pane",
            "Clear Terminal",
            "",
            "clear-all",
            run("terminal:clear"),
            Rule::HasTerminal,
        );
        self.add(
            "Terminal/pane",
            "Rename Terminal...",
            "",
            "edit",
            run("terminal:rename_tab"),
            Rule::HasTerminal,
        );
        self.add(
            "Terminal/pane",
            "Kill Terminal",
            "",
            "trash",
            run("terminal:close_tab"),
            Rule::HasTerminal,
        );
    }

    /// Test (C# `HexTestExplorer.cs`): all seven rows run `testing`'s commands.
    fn build_test_menu(&mut self) {
        let rows = [
            (
                "Run All Tests",
                "Ctrl+R A",
                "run-all",
                "test.run_all",
                Rule::Workspace,
            ),
            (
                "Run Tests in Context",
                "Ctrl+R T",
                "beaker",
                "test.run_here",
                Rule::ActiveFile,
            ),
            (
                "Debug Tests in Context",
                "Ctrl+R Ctrl+T",
                "debug-alt",
                "test.debug_context",
                Rule::ActiveFile,
            ),
            (
                "Run Failed Tests",
                "",
                "error",
                "test.run_failed",
                Rule::FailedTests,
            ),
            (
                "Rerun Last Run",
                "Ctrl+R L",
                "redo",
                "test.repeat",
                Rule::LastTestRun,
            ),
            (
                "Refresh Tests",
                "",
                "refresh",
                "test.refresh",
                Rule::Workspace,
            ),
            (
                "Test Explorer",
                "Ctrl+E T",
                "beaker",
                "test.explorer",
                Rule::Always,
            ),
        ];
        for (label, shortcut, icon, id, rule) in rows {
            self.add("Test/tests", label, shortcut, icon, run(id), rule);
        }
    }

    /// Git (C# `DawnScene.Conflicts.cs`, `DawnScene.Diff.cs`, `HexGit.*.cs`): the source control
    /// view, the merge editor's choices and the diff, then the `menus` group's submenus
    /// `Changes`, `Commit`, `Branches`, `Remote`, `Stash`, `History` and `Tags`.
    fn build_git_menu(&mut self) {
        self.add(
            "Git/commit",
            "Source Control",
            "Ctrl+Shift+G",
            "source_control",
            AppAction::ShowSidebarView(SidebarView::SourceControl),
            Rule::SidebarChecked(SidebarView::SourceControl),
        );
        self.add(
            "Git/commit",
            "Refresh Source Control",
            "",
            "refresh",
            AppAction::RefreshVcs,
            Rule::Workspace,
        );
        let conflicts = [
            ("Accept Current Change", "Alt+1", "vcs.merge.accept_current"),
            (
                "Accept Incoming Change",
                "Alt+2",
                "vcs.merge.accept_incoming",
            ),
            ("Accept Both Changes", "Alt+3", "vcs.merge.accept_both"),
            ("Next Conflict", "", "vcs.merge.next"),
            ("Previous Conflict", "", "vcs.merge.prev"),
            ("Open Merge Editor", "", "vcs.show_merge"),
        ];
        for (label, shortcut, id) in conflicts {
            self.add(
                "Git/conflicts",
                label,
                shortcut,
                "git-merge",
                run(id),
                Rule::Workspace,
            );
        }

        // (submenu, label, icon, groups, rows: group, label, shortcut, icon, command, rule)
        // Only commands `vcs.rs`, `diff` and the editor register are here; staging lives in the
        // Source Control view (Git > Source Control).
        type Row = (
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            Rule,
        );
        let submenus: [(&str, &str, &str, &[&str], &[Row]); 7] = [
            (
                "changes",
                "Changes",
                "diff",
                &["open", "caret"],
                &[
                    (
                        "open",
                        "Compare with Saved",
                        "",
                        "diff",
                        "diff.compare_saved",
                        Rule::ActiveFile,
                    ),
                    (
                        "open",
                        "Toggle Diff View Mode",
                        "",
                        "split-horizontal",
                        "diff.toggle_mode",
                        Rule::ActiveFile,
                    ),
                    (
                        "open",
                        "Next Change",
                        "",
                        "arrow-down",
                        "diff.next_change",
                        Rule::ActiveFile,
                    ),
                    (
                        "open",
                        "Previous Change",
                        "",
                        "arrow-up",
                        "diff.prev_change",
                        Rule::ActiveFile,
                    ),
                    (
                        "open",
                        "Toggle Blame",
                        "",
                        "git-commit",
                        "vcs.toggle_blame",
                        Rule::ActivePath,
                    ),
                    (
                        "caret",
                        "Stage Change at Cursor",
                        "",
                        "add",
                        "vcs.stage_change",
                        Rule::ActivePath,
                    ),
                    (
                        "caret",
                        "Revert Change at Cursor",
                        "",
                        "discard",
                        "vcs.revert_change",
                        Rule::ActivePath,
                    ),
                ],
            ),
            (
                "commit",
                "Commit",
                "git-commit",
                &["fix"],
                &[
                    (
                        "fix",
                        "Undo Last Commit",
                        "",
                        "discard",
                        "vcs.undo_commit",
                        Rule::Repository,
                    ),
                    (
                        "fix",
                        "Amend Last Commit",
                        "",
                        "edit",
                        "vcs.toggle_amend",
                        Rule::Repository,
                    ),
                ],
            ),
            (
                "branches",
                "Branches",
                "git-branch",
                &["branch", "join", "going"],
                &[
                    ("branch", "Switch Branch...", "", "git-branch", "vcs.switch_branch", Rule::Repository),
                    ("branch", "New Branch...", "", "add", "vcs.new_branch", Rule::Repository),
                    ("branch", "Rename Branch...", "", "edit", "vcs.rename_branch", Rule::Repository),
                    ("branch", "Delete Branch...", "", "trash", "vcs.delete_branch", Rule::Repository),
                    ("join", "Merge a Branch...", "", "git-merge", "vcs.merge_branch", Rule::Repository),
                    ("join", "Rebase onto a Branch...", "", "git-branch", "vcs.rebase_branch", Rule::Repository),
                    ("going", "Continue Merge or Rebase", "", "check", "vcs.continue", Rule::Repository),
                    ("going", "Abort Merge or Rebase", "", "close", "vcs.abort", Rule::Repository),
                ],
            ),
            (
                "tags",
                "Tags",
                "tag",
                &["tag"],
                &[
                    ("tag", "New Tag...", "", "add", "vcs.new_tag", Rule::Repository),
                    ("tag", "Delete Tag...", "", "trash", "vcs.delete_tag", Rule::Repository),
                ],
            ),
            (
                "remote",
                "Remote",
                "cloud",
                &["sync"],
                &[
                    (
                        "sync",
                        "Fetch",
                        "",
                        "cloud-download",
                        "vcs.fetch",
                        Rule::Repository,
                    ),
                    (
                        "sync",
                        "Pull",
                        "",
                        "arrow-down",
                        "vcs.pull",
                        Rule::Repository,
                    ),
                    (
                        "sync",
                        "Pull (Rebase)",
                        "",
                        "arrow-down",
                        "vcs.pull_rebase",
                        Rule::Repository,
                    ),
                    ("sync", "Push", "", "arrow-up", "vcs.push", Rule::Repository),
                    ("sync", "Sync", "", "sync", "vcs.sync", Rule::Repository),
                ],
            ),
            (
                "stash",
                "Stash",
                "git-stash",
                &["stash"],
                &[
                    (
                        "stash",
                        "Stash Changes",
                        "",
                        "git-stash",
                        "vcs.stash_push",
                        Rule::Repository,
                    ),
                    (
                        "stash",
                        "Pop Latest Stash",
                        "",
                        "git-stash-pop",
                        "vcs.stash_pop",
                        Rule::Repository,
                    ),
                ],
            ),
            (
                "history",
                "History",
                "history",
                &["history"],
                &[
                    (
                        "history",
                        "File History",
                        "",
                        "history",
                        "vcs.file_history",
                        Rule::ActivePath,
                    ),
                    (
                        "history",
                        "Show Commit of Line",
                        "",
                        "git-commit",
                        "vcs.show_line_commit",
                        Rule::ActivePath,
                    ),
                    (
                        "history",
                        "Copy Permalink to Line",
                        "",
                        "link",
                        "vcs.copy_permalink",
                        Rule::ActivePath,
                    ),
                    (
                        "history",
                        "Open Permalink to Line",
                        "",
                        "link-external",
                        "vcs.open_permalink",
                        Rule::ActivePath,
                    ),
                ],
            ),
        ];
        for (id, label, icon, groups, rows) in submenus {
            if !self.declare_sub("Git/menus", id, label, icon, groups) {
                continue;
            }
            for (group, label, shortcut, icon, command, rule) in rows {
                let path = format!("Git/menus/{id}:{group}");
                self.add(&path, *label, shortcut, icon, run(command), *rule);
            }
        }
    }

    /// Agents (C# `DawnScene.Agent*.cs`, `DawnScene.Noon.*.cs`): command ids `agentic` registers;
    /// the rows are live once `MenuState::agents_ready` is set.
    fn build_agents_menu(&mut self) {
        let rows = [
            (
                "Agents/open",
                "Show Agents or Code",
                "Ctrl+Alt+A",
                "robot",
                "agentic.toggle",
            ),
            ("Agents/open", "New Chat", "", "add", "agents.new"),
            (
                "Agents/open",
                "Show How to Connect Claude Code (MCP)",
                "",
                "plug",
                "agentic.connect",
            ),
            (
                "Agents/chats",
                "Next Chat That Needs Me",
                "Ctrl+Alt+.",
                "bell",
                "agentic.next_needing_me",
            ),
            (
                "Agents/chats",
                "Next Chat",
                "Alt+PageDown",
                "arrow-down",
                "agentic.next",
            ),
            (
                "Agents/chats",
                "Previous Chat",
                "Alt+PageUp",
                "arrow-up",
                "agentic.previous",
            ),
            (
                "Agents/chats",
                "Go to Parent Chat",
                "Alt+Home",
                "arrow-up",
                "agentic.parent",
            ),
            (
                "Agents/chats",
                "Stop",
                "Ctrl+Alt+Shift+.",
                "stop",
                "agentic.stop",
            ),
            (
                "Agents/stage",
                "Chat",
                "Alt+1",
                "comment",
                "agentic.stage_chat",
            ),
            (
                "Agents/stage",
                "Inbox",
                "Alt+2",
                "inbox",
                "agentic.stage_inbox",
            ),
            (
                "Agents/stage",
                "Changes",
                "Alt+3",
                "diff",
                "agentic.stage_changes",
            ),
            (
                "Agents/stage",
                "Plan",
                "Alt+4",
                "checklist",
                "agentic.stage_plan",
            ),
        ];
        for (path, label, shortcut, icon, id) in rows {
            self.add(path, label, shortcut, icon, run(id), Rule::AgentsReady);
        }
    }

    /// Help (C# `DawnScene.Commands.cs`).
    fn build_help_menu(&mut self) {
        self.add(
            "Help/help",
            "Getting Started with Hex",
            "",
            "book",
            run("help.guide"),
            Rule::Always,
        );
        self.add(
            "Help/help",
            "Your First 3D Game",
            "",
            "book",
            run("help.first_3d_game"),
            Rule::Always,
        );
        self.add(
            "Help/help",
            "Writing an Extension",
            "",
            "book",
            run("help.extensions"),
            Rule::Always,
        );
        self.add(
            "Help/help",
            "HIDL Reference...",
            "",
            "book",
            run("help.hidl"),
            Rule::Always,
        );
        self.add(
            "Help/help",
            "New in Hex",
            "",
            "history",
            run("help.release_notes"),
            Rule::Always,
        );
        self.add(
            "Help/about",
            "About Hex",
            "",
            "info",
            run("help.about"),
            Rule::Always,
        );
    }
}

/// A menu entry that runs the host command `id` (`AppAction::RunCommand`).
fn run(id: &str) -> AppAction {
    AppAction::RunCommand(id.to_owned())
}

/// Build the context menu model for the active code editor surface with matching [`AppAction`] map.
#[must_use]
pub fn build_editor_context_menu(state: &MenuState) -> (MenuModel, HashMap<u64, AppAction>) {
    let mut model = MenuModel::new("Editor");
    let mut actions = HashMap::new();
    let mut next_id = 1u64;

    let mut push =
        |model: &mut MenuModel, label: &str, shortcut: &str, enabled: bool, action: AppAction| {
            let id = next_id;
            next_id += 1;
            let mut item = MenuItemModel::action(id, label);
            item.shortcut = shortcut.to_owned();
            item.enabled = enabled;
            model.add_item(item);
            actions.insert(id, action);
        };

    // The rows and their order are C#'s `HexCodeEditing.ShowCodeMenu`.
    let active = state.has_active_file;
    let run = |id: &str| AppAction::RunCommand(id.to_owned());
    if state.has_symbol_navigation {
        push(
            &mut model,
            "Go to Definition",
            "F12",
            true,
            AppAction::GoToDefinition,
        );
        push(
            &mut model,
            "Find All References",
            "Shift+F12",
            true,
            AppAction::FindReferences,
        );
        push(
            &mut model,
            "Show Incoming Calls",
            "Alt+Shift+H",
            true,
            run("editor.callers"),
        );
        push(
            &mut model,
            "Rename Symbol...",
            "F2",
            true,
            run("lsp.rename"),
        );
        model.add_separator();
    }
    push(
        &mut model,
        "Cut",
        "Ctrl+X",
        state.has_selection,
        run("edit.cut"),
    );
    push(
        &mut model,
        "Copy",
        "Ctrl+C",
        state.has_selection,
        run("edit.copy"),
    );
    push(&mut model, "Paste", "Ctrl+V", active, run("edit.paste"));
    push(
        &mut model,
        "Select All",
        "Ctrl+A",
        active,
        run("edit.select_all"),
    );
    model.add_separator();
    push(
        &mut model,
        "Toggle Line Comment",
        "Ctrl+/",
        active,
        run("edit.toggle_comment"),
    );
    push(
        &mut model,
        "Toggle Block Comment",
        "Shift+Alt+A",
        active,
        run("edit.toggle_block_comment"),
    );
    push(
        &mut model,
        "Copy Line Down",
        "Shift+Alt+Down",
        active,
        run("edit.copy_line_down"),
    );
    push(
        &mut model,
        "Add Next Occurrence",
        "Ctrl+D",
        active,
        run("edit.add_next_occurrence"),
    );
    model.add_separator();
    push(
        &mut model,
        "Undo",
        "Ctrl+Z",
        state.can_undo,
        AppAction::Undo,
    );
    push(
        &mut model,
        "Redo",
        crate::settings::REDO,
        state.can_redo,
        AppAction::Redo,
    );
    push(
        &mut model,
        "Find...",
        "Ctrl+F",
        active,
        AppAction::FindInFile,
    );
    push(
        &mut model,
        "Format Document",
        "Shift+Alt+F",
        active,
        AppAction::FormatActive,
    );
    // The six actions with AI have a submenu of their own.
    model.add_separator();
    let mut ai_menu = MenuModel::new("AI");
    for (label, shortcut, id) in [
        ("Edit with AI...", "Ctrl+I", "ai.edit"),
        ("Fix Problems Here", "", "ai.action_fix"),
        ("Add Documentation Comments", "", "ai.action_document"),
        ("Simplify", "", "ai.action_simplify"),
        ("Add Error Handling", "", "ai.action_errors"),
        ("Make It Faster", "", "ai.action_faster"),
    ] {
        push(&mut ai_menu, label, shortcut, active, run(id));
    }
    model.add_item(MenuItemModel::submenu("AI", ai_menu));

    (model, actions)
}

/// What the right-click menu of a comparison has to know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComparisonMenu {
    /// What can be done with one change here, and whether the click was on one.
    pub actions: Vec<ChangeAction>,
    pub on_change: bool,
    pub has_selection: bool,
    /// The side that was clicked can be edited.
    pub can_type: bool,
    pub look: CompareLook,
    pub has_file: bool,
}

/// What the menu at the end of the row of tabs has to know about a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComparisonOptions {
    pub look: CompareLook,
    /// The row has no room for the two ways to show it.
    pub is_narrow: bool,
    pub has_file: bool,
    /// Whether there is something to save, `None` where neither side can be edited.
    pub can_save: Option<bool>,
}

/// A menu of the comparison while it is put together, the rows named by what they run.
struct ComparisonRows {
    model: MenuModel,
    actions: HashMap<u64, AppAction>,
}

impl ComparisonRows {
    fn new() -> Self {
        Self { model: MenuModel::new("Comparison"), actions: HashMap::new() }
    }

    fn push(&mut self, (label, shortcut, action): (&str, &str, AppAction), enabled: bool, checked: bool) {
        let number = self.actions.len() as u64 + 1;
        let mut item = MenuItemModel::action(number, label);
        shortcut.clone_into(&mut item.shortcut);
        (item.enabled, item.checked) = (enabled, checked);
        self.model.add_item(item);
        self.actions.insert(number, action);
    }

    fn push_look(&mut self, look: CompareLook, with_unified: bool) {
        if with_unified {
            self.push(("Unified View", "", run("diff.toggle_mode")), true, look.unified);
        }
        self.push(("Ignore Whitespace at Line Ends", "", run("diff.toggle_whitespace")), true, look.ignore_space);
        self.push(("Collapse Unchanged Lines", "", run("diff.toggle_unchanged")), true, look.hide_unchanged);
    }

    fn done(self) -> (MenuModel, HashMap<u64, AppAction>) {
        (self.model, self.actions)
    }
}

/// The menu at the end of the row of tabs while a comparison is in the window.
#[must_use]
pub fn build_comparison_options(facts: &ComparisonOptions) -> (MenuModel, HashMap<u64, AppAction>) {
    let mut rows = ComparisonRows::new();
    rows.push_look(facts.look, facts.is_narrow);
    rows.model.add_separator();
    rows.push(("Open File", "", run("diff.open_file")), facts.has_file, false);
    if let Some(has_changes) = facts.can_save {
        rows.push(("Save", "Ctrl+S", AppAction::SaveActive), has_changes, false);
    }
    rows.done()
}

/// What the menu of a merge needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOptions {
    /// What the own side and the other one are called.
    pub sides: [String; 2],
    /// How many conflicts aren't decided.
    pub open: usize,
    pub shows_base: bool,
    /// The row of tabs has no room for all of the tools.
    pub is_narrow: bool,
    pub has_changes: bool,
    pub file: PathBuf,
}

/// The menu at the end of the row of tabs while a merge is in the window.
#[must_use]
pub fn build_merge_options(facts: &MergeOptions) -> (MenuModel, HashMap<u64, AppAction>) {
    let mut rows = ComparisonRows::new();
    let [mine, theirs] = &facts.sides;
    if facts.is_narrow {
        rows.push(("Show Base", "", run("vcs.merge.base")), true, facts.shows_base);
        rows.model.add_separator();
    }
    rows.push((&format!("Both, {mine} First"), "Alt+3", run("vcs.merge.accept_both")), true, false);
    rows.push((&format!("Both, {theirs} First"), "Alt+4", run("vcs.merge.accept_both_theirs_first")), true, false);
    rows.push(("Start This Conflict Over", "", run("vcs.merge.reset")), true, false);
    rows.model.add_separator();
    rows.push((&format!("Take {mine} for the Rest"), "", run("vcs.merge.rest_current")), facts.open > 0, false);
    rows.push((&format!("Take {theirs} for the Rest"), "", run("vcs.merge.rest_incoming")), facts.open > 0, false);
    rows.push(("Start the File Over", "", run("vcs.merge.start_over")), facts.has_changes, false);
    rows.model.add_separator();
    rows.push(("Open File", "", AppAction::OpenFile(facts.file.clone())), true, false);
    rows.done()
}

/// The right-click menu of a comparison.
#[must_use]
pub fn build_comparison_menu(facts: &ComparisonMenu) -> (MenuModel, HashMap<u64, AppAction>) {
    let mut rows = ComparisonRows::new();
    for action in &facts.actions {
        let (label, command) = match action {
            ChangeAction::Stage => ("Stage Change", "vcs.stage_change"),
            ChangeAction::Unstage => ("Unstage Change", "vcs.unstage_change"),
            ChangeAction::Revert => ("Revert Change", "vcs.revert_change"),
        };
        rows.push((label, "", run(command)), facts.on_change, false);
    }
    if !facts.actions.is_empty() {
        rows.model.add_separator();
    }
    rows.push(("Previous Change", "Shift+Alt+F5", run("diff.prev_change")), true, false);
    rows.push(("Next Change", "Alt+F5", run("diff.next_change")), true, false);
    rows.model.add_separator();
    rows.push(("Cut", "Ctrl+X", run("edit.cut")), facts.has_selection && facts.can_type, false);
    rows.push(("Copy", "Ctrl+C", run("edit.copy")), facts.has_selection, false);
    rows.push(("Paste", "Ctrl+V", run("edit.paste")), facts.can_type, false);
    rows.push(("Select All", "Ctrl+A", run("edit.select_all")), true, false);
    rows.model.add_separator();
    rows.push_look(facts.look, true);
    rows.model.add_separator();
    rows.push(("Open File", "", run("diff.open_file")), facts.has_file, false);
    rows.done()
}

/// What the right-click menu of the terminal needs to know about the pane that was clicked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalMenu {
    pub has_selection: bool,
    /// The tab has several panes, so one of them can be closed alone.
    pub is_split: bool,
}

/// The right-click menu of the terminal, and of one of its tabs without `pane`. `shortcut` says the keys of a command.
#[must_use]
pub fn build_terminal_menu(
    pane: Option<TerminalMenu>,
    shortcut: &dyn Fn(&str) -> String,
) -> (MenuModel, HashMap<u64, AppAction>) {
    let mut model = MenuModel::new("Terminal");
    let mut actions = HashMap::new();
    let mut push = |model: &mut MenuModel, label: &str, id: &str, enabled: bool| {
        let number = actions.len() as u64 + 1;
        let mut item = MenuItemModel::action(number, label);
        item.shortcut = shortcut(id);
        item.enabled = enabled;
        model.add_item(item);
        actions.insert(number, run(id));
    };
    if let Some(pane) = pane {
        push(&mut model, "Copy", "terminal.copy", pane.has_selection);
        push(&mut model, "Paste", "terminal.paste", true);
        push(&mut model, "Select All", "terminal.select_all", true);
        model.add_separator();
        push(&mut model, "Find...", "terminal.find", true);
        push(&mut model, "Copy Output of Last Command", "terminal.copy_output", true);
        push(&mut model, "Clear", "terminal.clear", true);
        model.add_separator();
    }
    push(&mut model, "New Terminal", "terminal.new", true);
    push(&mut model, "Split Terminal", "terminal.split", true);
    push(&mut model, "Split Terminal Down", "terminal.split_down", true);
    model.add_separator();
    push(&mut model, "Rename Terminal...", "terminal.rename_tab", true);
    if pane.is_some_and(|pane| pane.is_split) {
        push(&mut model, "Close Pane", "terminal.close_pane", true);
    }
    push(&mut model, "Kill Terminal", "terminal.close_tab", true);
    (model, actions)
}

/// What a picked entry of an editor tab's context menu does (C# `DawnScene.ShowTabMenu`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabMenuAction {
    /// Close the tab, asking about unsaved work first.
    Close,
    /// Close every other tab but the pinned ones.
    CloseOthers,
    /// Close the tabs behind this one but the pinned ones.
    CloseRight,
    /// Close the tabs with nothing to save, but the pinned ones.
    CloseSaved,
    /// Close every tab but the pinned ones.
    CloseAll,
    /// Keep the tab, which the next file would take over.
    KeepOpen,
    /// Pin the tab, or unpin it.
    TogglePin,
    /// Open the tab beside the active one.
    OpenToSide,
    /// Copy the file's full path.
    CopyPath,
    /// Copy the file's path from the workspace folder.
    CopyRelativePath,
    /// Show the file in the explorer.
    Reveal,
}

/// What the tab menu needs to know about its tab and the others to enable its entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TabMenuFacts {
    /// The tab is pinned, so its pin entry unpins.
    pub pinned: bool,
    /// The next file that is looked at takes the tab over, so there is an entry to keep it.
    pub preview: bool,
    /// The tab is a file on disk, not a new one with no path.
    pub has_path: bool,
    /// The tab can be opened beside the active one (a code tab; the active one is then shown twice).
    pub can_open_to_side: bool,
    /// At least one tab beside this one is open.
    pub has_others: bool,
    /// At least one tab is to the right of this one.
    pub has_right: bool,
    /// At least one tab, this one or another, has nothing to save and is not pinned.
    pub has_saved: bool,
}

/// The entries of an editor tab's context menu with what each does, keyed by the entry's id.
/// `shortcut` says the live shortcut of a command id, `""` for none.
#[must_use]
pub fn build_tab_context_menu(
    facts: TabMenuFacts,
    shortcut: &dyn Fn(&str) -> String,
) -> (MenuModel, HashMap<u64, TabMenuAction>) {
    let mut model = MenuModel::new("Tab");
    let mut actions = HashMap::new();
    let mut next_id = 1u64;

    let mut push = |model: &mut MenuModel,
                    label: &str,
                    shortcut: String,
                    icon: &str,
                    enabled: bool,
                    action: TabMenuAction| {
        let id = next_id;
        next_id += 1;
        let mut item = MenuItemModel::action(id, label);
        item.shortcut = shortcut;
        item.icon = icon.to_owned();
        item.enabled = enabled;
        model.add_item(item);
        actions.insert(id, action);
    };

    push(
        &mut model,
        "Close",
        shortcut("file.close_tab"),
        "close",
        true,
        TabMenuAction::Close,
    );
    push(
        &mut model,
        "Close Others",
        shortcut("documents.close_others"),
        "clear-all",
        facts.has_others,
        TabMenuAction::CloseOthers,
    );
    push(
        &mut model,
        "Close to the Right",
        shortcut("documents.close_right"),
        "arrow-right",
        facts.has_right,
        TabMenuAction::CloseRight,
    );
    push(
        &mut model,
        "Close Saved",
        String::new(),
        "chrome-close",
        facts.has_saved,
        TabMenuAction::CloseSaved,
    );
    push(
        &mut model,
        "Close All",
        shortcut("documents.close_all"),
        "close-all",
        true,
        TabMenuAction::CloseAll,
    );
    model.add_separator();
    if facts.preview {
        push(
            &mut model,
            "Keep Open",
            shortcut("documents.keep_open"),
            "",
            true,
            TabMenuAction::KeepOpen,
        );
    }
    push(
        &mut model,
        if facts.pinned { "Unpin" } else { "Pin" },
        shortcut("documents.pin"),
        if facts.pinned { "pinned" } else { "pin" },
        true,
        TabMenuAction::TogglePin,
    );
    push(
        &mut model,
        "Open to the Side",
        shortcut("editor.split"),
        "split-horizontal",
        facts.can_open_to_side,
        TabMenuAction::OpenToSide,
    );
    model.add_separator();
    push(
        &mut model,
        "Copy Path",
        String::new(),
        "link",
        facts.has_path,
        TabMenuAction::CopyPath,
    );
    push(
        &mut model,
        "Copy Relative Path",
        String::new(),
        "file-symlink-file",
        facts.has_path,
        TabMenuAction::CopyRelativePath,
    );
    push(
        &mut model,
        "Reveal in File Explorer",
        String::new(),
        "files",
        facts.has_path,
        TabMenuAction::Reveal,
    );

    (model, actions)
}

