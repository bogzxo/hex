//! Primary Hex IDE shell (`HexApp`) integrating all real feature widgets onto
//! Horizon's 2D engine, `horizon-ui`, and `DockWorkbenchHost`.

pub mod agent_tools;
pub mod agentic;
mod ai_edit;
mod ai_off;
mod ask;
mod at_work;
mod auto_save;
pub mod args;
#[cfg(test)]
mod caret_tests;
#[cfg(test)]
mod changed_tests;
#[cfg(test)]
mod command_tests;
mod checked;
mod chrome;
mod ci_checks;
mod color_card;
mod comparing;
mod conflicts;
pub mod commands;
pub mod panels;

mod database;
mod dawn_extras;
mod designer;
mod documents;
mod dropped;
mod dusk_mode;
mod engine_mode;
#[cfg(test)]
mod engine_window_tests;
mod extensions;
mod farewell;
mod file_views;
mod formatting;
mod guidance;
pub(crate) mod help;
mod hover_card;
mod kind_card;
mod project_page;
mod intelligence;
mod joined;
mod lightness;
mod live_edit;
pub mod measure;
mod multibuffer;
mod navigation;
mod new_project;
mod notebooks;
mod outline;
mod sections;
mod preferences;
mod preview_tabs;
mod previews;
mod readiness;
mod snippets;
mod start;
mod words;
mod rename;
mod rooms;
pub(crate) mod session;
mod settings_files;
mod settings_profile;
#[cfg(test)]
pub(crate) mod session_tests;
mod shell;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod replace_tests;
#[cfg(test)]
mod focus_tests;
#[cfg(test)]
mod lost_work_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod notice_tests;
#[cfg(test)]
mod old_project_tests;
#[cfg(test)]
mod safety_tests;
#[cfg(test)]
mod panel_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod rest_tests;
#[cfg(test)]
mod shortcut_tests;
pub mod single_instance;
mod subwindows;
mod table_tab;
#[cfg(test)]
mod split_tests;
#[cfg(test)]
mod terminal_tests;
#[cfg(test)]
mod stops_tests;
#[cfg(test)]
mod tab_tests;
mod terminal;
mod testing;
mod tools;
#[cfg(test)]
mod trust_tests;
mod typed_ahead;
#[cfg(test)]
mod typing_tests;
mod updates;
mod vcs;
mod vscode_import;
mod waits;
mod whole_file;
pub(crate) mod convert_all;
mod window_commands;
mod windows;
#[cfg(test)]
mod wiring_tests;
mod workspace;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use horizon::core::diagnostics::SlowRender;
use horizon::desktop::DesktopCommandQueue;
use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::scene3d::Pipeline3D;
use horizon::ui::choices::{TabItem, TabStrip};
use horizon::ui::editor::CodeEditor;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::lists::TabStripView;
use horizon::ui::panels::{StatusBar, TitleBar, window_action};
use horizon::ui::platform::PlatformAppearance;
use horizon::ui::{Action, Ui, WidgetId};
use horizon_input::{InputEvent, InputState, Phase};
use horizon_text::TextPosition;
use web_time::Instant;

use crate::bridge::{
    ActionQueue, AppAction, AppSnapshot, BottomTab, CommandDescriptor, DiagnosticItem,
    DocumentLocation, SidebarView, StatusInfo,
};
use crate::dock::{ActionOrigin, BOTTOM_ID, Dock, DockWorkbenchHost, RoutedAction, SIDEBAR_ID};
use crate::editor::{
    ClosePromptChoice, Editor, EditorError, EditorTab, ExternalChangeKind, OpenOutcome, PendingClosePrompt, SaveOutcome, TabId,
};
use crate::extensions::Extensions;
use horizon_ui::controls::{Button, Rail, RailEntry, Toolbar};
use horizon_ui::look::{Icon, height, space, width};
use horizon_ui::terminal_tabs::TerminalTabs;
use crate::search::SearchPanel;
use crate::settings::{Keybindings, RecentFiles, SHOWN_RECENT, Settings, SettingsPanelTab};
use crate::start_screen::WelcomeView;
use crate::theme::Theme as HexTheme;
use crate::tools::output::{OutputChannelId, OutputStream};
pub(crate) use self::dawn_extras::key_of;
use self::tools::logs::{CHANNELS_TOP, OUTPUT_TOP, mount_output};
use crate::tools::{DebugPanel, Problems, ProblemsPanel, Tools};
use crate::vcs::{MergeSession, SourceControl, SourceControlPanel, SourceControlView};
use crate::words::counted;
use crate::workspace::ExplorerPanel;

pub use agentic::by_hand;
pub use args::LaunchOptions;
pub use engine_mode::window::{CodeWindow, EngineWindow};
pub(crate) use session::data_root_dir;

/// As tall as the system's own bar on macOS, whose three buttons stand in its middle.
const TITLE_BAR_H: f32 = if cfg!(target_os = "macos") {
    horizon::desktop::FrameInsets::MACOS_TRAFFIC_LIGHTS.height
} else {
    height::BAR
};
const STATUS_BAR_H: f32 = height::STATUS;
const ACTIVITY_BAR_W: f32 = width::RAIL;
const TAB_STRIP_H: f32 = height::HEAD;
/// The two buttons that make the bottom panel large and put it away.
const PANEL_BUTTONS_W: f32 = space::NEAR + height::BUTTON * 2.0;

/// What fills a panel below a header of this height. With an offset the lower end would be past the edge of the panel.
fn below_header(height: f32) -> Style {
    Style {
        fill: Fill::Both,
        margin: horizon_core::Insets::new(0.0, height, 0.0, 0.0),
        ..Style::default()
    }
}

/// How many characters are selected. Counting them copies the selected text, so it is done once for
/// each selection and not once a frame.
#[derive(Clone, Copy)]
struct SelectedChars {
    tab: TabId,
    version: u64,
    selection: horizon_text::TextSelection,
    count: usize,
}

impl SelectedChars {
    /// The count for what is selected in `editor`, taken from `known` when that is still about the
    /// same selection of the same text. `None` with nothing selected.
    fn of(known: Option<Self>, tab: TabId, editor: &CodeEditor) -> Option<Self> {
        let doc = editor.document();
        if !doc.has_selection() {
            return None;
        }
        let (version, selection) = (doc.version(), doc.selection());
        known
            .filter(|k| k.tab == tab && k.version == version && k.selection == selection)
            .or_else(|| {
                Some(Self {
                    tab,
                    version,
                    selection,
                    count: doc.selected_text().chars().count(),
                })
            })
    }
}

struct StatusSlots {
    /// How the program that is debugged is.
    execution: usize,
    workspace: usize,
    branch: usize,
    message: usize,
    cursor: usize,
    indent: usize,
    language: usize,
    encoding: usize,
    diagnostics: usize,
    /// What is chosen in the scene of the Engine workspace, and how many entities there are.
    scene: [usize; 2],
    /// The shell, its size and the number of terminals, in the Terminal workspace.
    terminal: [usize; 3],
}

/// Interactive Hex IDE application scene coordinating all workbench modules.
pub struct HexApp {
    ui: Ui,
    options: LaunchOptions,
    started_at: Instant,
    commands: Vec<CommandDescriptor>,
    queue: ActionQueue,

    // Integrated feature controllers
    theme: HexTheme,
    settings: Rc<RefCell<Settings>>,
    keybindings: Rc<RefCell<Keybindings>>,
    modules: crate::modules::ModuleRegistry,
    module_last_enabled: [bool; crate::modules::ModuleId::ALL.len()],
    /// The recent folders and files of the welcome page and the File menu.
    recent_files: RecentFiles,
    editor: Editor,
    mounted_tab: Option<TabId>,
    gutter_tab: Option<TabId>,
    dock: Dock,
    welcome: WelcomeView,
    start: start::StartState,
    vcs: Rc<RefCell<SourceControl>>,
    tools: Tools,
    extensions: Extensions,

    // Host-side state owned by the per-feature app submodules (all cheap, inert defaults)
    session_state: session::SessionState,
    /// The profile a test hands to `build_ui`, so its startup runs in the order a launch does.
    #[cfg(test)]
    test_data_dir: Option<PathBuf>,
    /// What time it is in a test that has stopped the clock.
    #[cfg(test)]
    test_clock: Option<u64>,
    extensions_state: extensions::ExtensionsState,
    vcs_state: vcs::VcsState,
    ask_state: ask::AskState,
    tools_state: tools::ToolsState,
    snippets: snippets::SnippetsState,
    workspace_state: workspace::WorkspaceState,
    shell_state: shell::ShellState,
    documents_state: documents::DocumentsState,
    whole_file: whole_file::WholeFileState,
    convert_all: convert_all::ConvertAll,
    navigation_state: navigation::NavigationState,
    typed_ahead: typed_ahead::TypedAhead,
    file_drop: dropped::FileDrop,
    preferences_state: preferences::PreferencesState,
    auto_save: auto_save::AutoSave,
    intelligence_state: intelligence::IntelligenceState,
    previews_state: previews::PreviewsState,
    designer_state: designer::DesignerState,
    terminal_state: terminal::TerminalState,
    outline_state: outline::OutlineState,
    /// What stands below the tree of the Explorer.
    sections: sections::Sections,
    dawn_state: dawn_extras::DawnState,
    testing_state: testing::TestingState,
    dusk_mode_state: dusk_mode::DuskModeState,
    engine_state: engine_mode::EngineState,
    agentic_state: agentic::AgenticState,
    help_state: help::HelpState,
    agent_tools: agent_tools::AgentTools,
    new_project_state: new_project::NewProjectState,
    project_page: project_page::ProjectPageState,
    ai_edit_state: ai_edit::AiEditState,
    conflicts: conflicts::Conflicts,
    multibuffer_state: multibuffer::MultibufferState,
    notebooks_state: notebooks::NotebooksState,
    /// The table file that is shown as a table in place of its text.
    table_tab: Option<table_tab::TableTab>,
    database_state: database::DatabaseState,
    subwindows_state: subwindows::SubwindowsState,
    /// The order of the open floating windows.
    windows: horizon_ui::WindowStack,
    single_instance: Option<single_instance::SingleInstance>,
    single_instance_started: bool,
    /// Whether the bottom pane's tab strip row is away (Dusk) and its panels sit at the top.
    bottom_tabs_hidden: bool,
    bottom_mounted: bool,
    dawn_core_mounted: bool,
    extensions_started: bool,
    deferred_startup_done: bool,
    /// The restored workspace and documents still have to be told to the tools.
    restored_tools_pending: bool,
    startup_frames: u8,
    /// Actions that ask the user something, held until the window has drawn a frame. A
    /// question asked before that is never shown.
    ask_once_shown: Vec<AppAction>,

    // Top-level chrome & workbench host
    title_bar: Option<WidgetId>,
    menu_bar: Option<WidgetId>,
    activity_bar: Option<WidgetId>,
    workbench_host: Option<WidgetId>,
    dock_animations_ready: bool,
    status_bar: Option<WidgetId>,
    status_slots: StatusSlots,
    /// `Some` while a navigation picker or the command palette is open (refreshed each frame
    /// in `update`); `documents.rs` and `terminal.rs` read it to keep keys out of the editor.
    palette: Option<()>,

    // Widgets mounted inside DockWorkbenchHost pane UIs
    explorer_panel: Option<WidgetId>,
    search_panel: Option<WidgetId>,
    vcs_panel: Option<WidgetId>,
    debug_panel: Option<WidgetId>,
    editor_slot: Option<WidgetId>,
    bottom_tabs: Option<WidgetId>,
    bottom_collapse: Option<WidgetId>,
    bottom_maximize: Option<WidgetId>,
    /// The buttons of the terminal in the head of the panel.
    bottom_tools: Option<WidgetId>,
    /// The button is dressed for a panel that has the place of the editor too.
    bottom_large: bool,
    terminal_panel: Option<WidgetId>,
    problems_panel: Option<WidgetId>,
    output_panel: Option<WidgetId>,

    // Workbench state
    sidebar_view: SidebarView,
    sidebar_visible: bool,
    bottom_tab: BottomTab,
    bottom_visible: bool,
    terminal_problems: Vec<DiagnosticItem>,
    status: StatusInfo,

    // Layout / dirty tracking
    last_viewport: Vec2,
    /// How large the interface is drawn, on top of the display's own scale. The engine takes it
    /// up with the next frame.
    interface_scale: f32,
    layout_dirty: bool,
    tabs_dirty: bool,
    diagnostics_dirty: bool,
    /// Something new is wrong, and it is shown at this time if nothing more is typed until then.
    problems_due: Option<u64>,
    should_quit: bool,
    window_focused: bool,
    /// Last light/dark answer of the operating system (`None` until first polled) and the time
    /// since it was asked; a change re-resolves a theme that follows the system.
    system_dark: Option<Option<bool>>,
    appearance_poll: f32,
    /// Seconds since the open files were last compared with the disk.
    external_poll: f32,
    /// When somebody last did something, or a thread answered.
    stirred_at: Instant,
    shown_status: [String; 7],
    /// Scalar cache for `sync_status_bar` to avoid per-frame `format!`/clone churn on steady frames.
    status_cache: Option<(Option<TabId>, usize, usize, usize, usize, usize, &'static str, u32, bool)>,
    /// The characters in the selection of the mounted editor, and the selection they were counted for.
    selected_chars: Option<SelectedChars>,
    /// What is still ending while Hex closes; waited for when the app is dropped.
    farewell: farewell::Farewell,
    updates: updates::Updates,

    /// Window chrome the C# Hex 3 top bar, rail, panel strip, toast and work indicator keep.
    chrome: chrome::ChromeState,
    /// The readiness line, tools that appear on first use, the lightness card and explanations.
    guidance: guidance::GuidanceState,
    live_edit_state: live_edit::LiveEditState,
    rooms_state: rooms::RoomsState,
}

/// The commands of the parts of Hex that are on.
fn all_commands(tools: &Tools, is_on: impl Fn(crate::modules::ModuleId) -> bool) -> Vec<CommandDescriptor> {
    use crate::modules::ModuleId;

    let mut all = commands::catalog();
    all.extend(tools.commands());
    all.extend(host_commands());
    all.extend(commands::dawn_catalog());
    all.extend(HexApp::testing_commands());
    all.extend(HexApp::rooms_commands());
    if is_on(ModuleId::Dusk) {
        all.extend(HexApp::dusk_commands());
    }
    if is_on(ModuleId::Engine) {
        all.extend(HexApp::engine_commands());
    }
    if is_on(ModuleId::Engine) || is_on(ModuleId::Hidl) {
        all.push(HexApp::publish_command());
    }
    all.extend(HexApp::vscode_import_commands());
    all.extend(HexApp::snippets_commands());
    all.extend(tools::stop_menu::stop_commands());
    all.extend(HexApp::documents_commands());
    if is_on(ModuleId::Photos) {
        all.extend(HexApp::previews_commands());
    }
    if is_on(ModuleId::Designer) {
        all.extend(HexApp::designer_commands());
    }
    if is_on(ModuleId::Agentic) {
        all.extend(agentic::agentic_commands());
    }
    if is_on(ModuleId::Hidl) {
        all.extend(HexApp::help_commands());
        all.extend(HexApp::project_page_commands());
    }
    if is_on(ModuleId::LocalAi) {
        all.extend(ai_edit::ai_edit_commands());
    }
    all.extend(HexApp::new_project_commands());
    all.extend(HexApp::extensions_own_commands());
    all.extend(HexApp::multibuffer_commands());
    all.extend(HexApp::database_commands());
    if is_on(ModuleId::Notebooks) {
        all.extend(HexApp::notebooks_commands());
        all.extend(HexApp::table_commands());
    }
    all
}

impl HexApp {
    pub fn new(options: LaunchOptions) -> Self {
        use crate::modules::{ModuleId, ModuleRegistry};
        crate::tools::shell_help::install();
        let mut modules = ModuleRegistry::new();
        modules.apply_cli_overrides(&options.module_overrides);
        let raw_args: Vec<String> = std::env::args().skip(1).collect();
        modules.apply_raw_args(&raw_args);
        let module_last_enabled = std::array::from_fn(|i| modules.is_enabled(ModuleId::ALL[i]));

        // Hex 3 starts with the explorer closed and the welcome page filling the canvas; a folder
        // named on the command line opens it (a restored session can still say otherwise).
        let sidebar_initial = options.folder.is_some();
        let tools = Tools::default();
        let all_commands = all_commands(&tools, |module| modules.is_enabled(module));

        Self {
            ui: Ui::new(),
            options,
            started_at: Instant::now(),
            commands: all_commands,
            queue: ActionQueue::new(),

            theme: HexTheme::default(),
            settings: Rc::new(RefCell::new(Settings::default())),
            keybindings: Rc::new(RefCell::new(Keybindings::default())),
            modules,
            module_last_enabled,
            recent_files: RecentFiles::new(),
            editor: Editor::default(),
            mounted_tab: None,
            gutter_tab: None,
            dock: Dock::new(),
            welcome: WelcomeView::default(),
            start: start::StartState::default(),
            vcs: Rc::new(RefCell::new(SourceControl::new())),
            tools,
            extensions: Extensions::default(),

            session_state: session::SessionState::default(),
            #[cfg(test)]
            test_data_dir: None,
            #[cfg(test)]
            test_clock: None,
            extensions_state: extensions::ExtensionsState::default(),
            vcs_state: vcs::VcsState::default(),
            ask_state: ask::AskState::default(),
            tools_state: tools::ToolsState::default(),
            snippets: snippets::SnippetsState::default(),
            workspace_state: workspace::WorkspaceState::default(),
            shell_state: shell::ShellState::default(),
            documents_state: documents::DocumentsState::default(),
            whole_file: whole_file::WholeFileState::default(),
            convert_all: convert_all::ConvertAll::default(),
            navigation_state: navigation::NavigationState::default(),
            typed_ahead: typed_ahead::TypedAhead::default(),
            file_drop: dropped::FileDrop::default(),
            preferences_state: preferences::PreferencesState::default(),
            auto_save: auto_save::AutoSave::default(),
            intelligence_state: intelligence::IntelligenceState::default(),
            previews_state: previews::PreviewsState::default(),
            designer_state: designer::DesignerState::default(),
            terminal_state: terminal::TerminalState::default(),
            outline_state: outline::OutlineState::default(),
            sections: sections::Sections::default(),
            dawn_state: dawn_extras::DawnState::default(),
            testing_state: testing::TestingState::default(),
            dusk_mode_state: dusk_mode::DuskModeState::default(),
            engine_state: engine_mode::EngineState::default(),
            agentic_state: Default::default(),
            help_state: Default::default(),
            agent_tools: Default::default(),
            new_project_state: Default::default(),
            project_page: Default::default(),
            ai_edit_state: Default::default(),
            conflicts: Default::default(),
            multibuffer_state: Default::default(),
            notebooks_state: Default::default(),
            table_tab: None,
            database_state: database::DatabaseState::default(),
            subwindows_state: Default::default(),
            windows: Default::default(),
            single_instance: None,
            single_instance_started: false,
            bottom_tabs_hidden: false,
            bottom_mounted: false,
            dawn_core_mounted: false,
            extensions_started: false,
            deferred_startup_done: false,
            restored_tools_pending: false,
            startup_frames: 0,
            ask_once_shown: Vec::new(),

            title_bar: None,
            menu_bar: None,
            activity_bar: None,
            workbench_host: None,
            dock_animations_ready: false,
            status_bar: None,
            status_slots: StatusSlots {
                execution: 0,
                workspace: 1,
                branch: 2,
                message: 3,
                cursor: 4,
                indent: 5,
                language: 6,
                encoding: 7,
                diagnostics: 8,
                scene: [9, 10],
                terminal: [11, 12, 13],
            },
            palette: None,

            explorer_panel: None,
            search_panel: None,
            vcs_panel: None,
            debug_panel: None,
            editor_slot: None,
            bottom_tabs: None,
            bottom_collapse: None,
            bottom_maximize: None,
            bottom_tools: None,
            bottom_large: false,
            terminal_panel: None,
            problems_panel: None,
            output_panel: None,

            sidebar_view: SidebarView::Explorer,
            sidebar_visible: sidebar_initial,
            bottom_tab: BottomTab::Terminal,
            bottom_visible: false,
            terminal_problems: Vec::new(),
            status: StatusInfo::default(),

            last_viewport: Vec2::ZERO,
            interface_scale: 1.0,
            layout_dirty: true,
            tabs_dirty: true,
            diagnostics_dirty: false,
            problems_due: None,
            should_quit: false,
            window_focused: true,
            system_dark: None,
            appearance_poll: 0.0,
            external_poll: 1.5,
            stirred_at: Instant::now(),
            shown_status: std::array::from_fn(|_| String::new()),
            status_cache: None,
            selected_chars: None,
            farewell: farewell::Farewell::default(),
            updates: updates::Updates::default(),

            chrome: chrome::ChromeState::default(),
            guidance: guidance::GuidanceState::default(),
            live_edit_state: live_edit::LiveEditState::default(),
            rooms_state: rooms::RoomsState::default(),
        }
    }

    fn now_ms(&self) -> u64 {
        #[cfg(test)]
        if let Some(now) = self.test_clock {
            return now;
        }
        self.started_at.elapsed().as_millis() as u64
    }

    fn with_sidebar_ui<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let wb_id = self.workbench_host?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let mut pane_ui = wb.dock_host.ensure_pane_ui(SIDEBAR_ID);
        Some(f(&mut pane_ui))
    }

    /// Only looks at what is in the side bar, which doesn't draw anything again.
    fn read_sidebar_ui<R>(&self, f: impl FnOnce(&Ui) -> R) -> Option<R> {
        let host = self.ui.get::<DockWorkbenchHost>(self.workbench_host?)?;
        let pane_ui = host.dock_host.ensure_pane_ui(SIDEBAR_ID);
        Some(f(&pane_ui))
    }

    /// Only looks at what is in the bottom panel.
    fn read_bottom_ui<R>(&self, f: impl FnOnce(&Ui) -> R) -> Option<R> {
        let host = self.ui.get::<DockWorkbenchHost>(self.workbench_host?)?;
        let pane_ui = host.dock_host.ensure_pane_ui(BOTTOM_ID);
        Some(f(&pane_ui))
    }

    /// Gives the keyboard to `widget` of the side bar: the side pane of the workbench, then the
    /// widget in it. Without the first the keys keep going to the editor in the centre.
    fn sidebar_take_keyboard(&mut self, widget: Option<WidgetId>) {
        self.dock.focus_tool_panel(SIDEBAR_ID);
        if let Some(host) = self.workbench_host {
            if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(host) {
                wb.focus_pane(SIDEBAR_ID);
            }
            self.ui.set_keyboard_focus(Some(host));
        }
        self.with_sidebar_ui(|pane_ui| pane_ui.set_keyboard_focus(widget));
    }

    /// Whether the side bar shows `view`.
    fn sidebar_shows(&self, view: SidebarView) -> bool {
        self.sidebar_visible && self.sidebar_view == view && !self.testing_sidebar_active()
    }

    /// Brings a view of the side bar up, also from behind a mode that hid the panels.
    fn reveal_sidebar_view(&mut self, view: SidebarView) {
        self.dawn_leave_focus_modes();
        // The tests stand over the view that was there when they came, which can be this one.
        self.testing_hide_explorer();
        self.sidebar_view = view;
        self.sidebar_visible = true;
        self.dock.set_tool_panel_visible(SIDEBAR_ID, true);
        self.sync_sidebar_visibility();
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    fn reveal_bottom_tab(&mut self, tab: BottomTab) {
        self.ensure_bottom_mounted();
        // A tab is chosen: the values and the task picker give way.
        self.tools_hide_values();
        self.bottom_tab = tab;
        self.bottom_visible = true;
        self.dock.set_tool_panel_visible(BOTTOM_ID, true);
        self.bottom_mark_tab(tab);
        self.sync_bottom_visibility();
        self.layout_dirty = true;
    }

    /// The tab at the head of the bottom panel that is lit.
    fn bottom_mark_tab(&mut self, tab: BottomTab) {
        let tabs = self.bottom_tabs;
        self.with_bottom_ui(|pane_ui| {
            if let Some(tabs) = tabs.and_then(|id| pane_ui.get_mut::<TabStripView>(id))
                && let Some(at) = BottomTab::ALL.iter().position(|each| *each == tab)
            {
                tabs.strip.set_active(at);
            }
        });
    }

    /// The tool pane that has the keyboard, `None` when the text or a window has it.
    fn keyboard_pane(&self) -> Option<String> {
        let host = self.workbench_host?;
        self.ui.get::<DockWorkbenchHost>(host)?.keyboard_pane()
    }

    /// The page of the bottom panel that belongs to `tab`.
    fn bottom_page(&self, tab: BottomTab) -> Option<WidgetId> {
        match tab {
            BottomTab::Terminal => self.terminal_panel,
            BottomTab::Problems => self.problems_panel,
            BottomTab::Output => self.output_panel,
            BottomTab::DebugConsole => self.tools_state.panel_ids.console,
        }
    }

    /// Shows the page of `tab` in the bottom panel and hides the others.
    fn bottom_show_page(&mut self, tab: BottomTab) {
        let pages = BottomTab::ALL.map(|each| (self.bottom_page(each), each == tab));
        let channels = (self.tools_state.panel_ids.channels, tab == BottomTab::Output);
        self.with_bottom_ui(|pane_ui| {
            for (page, shown) in pages.into_iter().chain([channels]) {
                if let Some(page) = page {
                    pane_ui.set_visible(page, shown);
                }
            }
        });
    }

    /// Gives the keyboard to the page of the bottom panel that is in front.
    fn bottom_take_keyboard(&mut self) {
        let page = self.bottom_page(self.bottom_tab);
        self.dock.focus_tool_panel(BOTTOM_ID);
        if let Some(host) = self.workbench_host {
            if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(host) {
                wb.focus_pane(BOTTOM_ID);
            }
            self.ui.set_keyboard_focus(Some(host));
        }
        self.with_bottom_ui(|pane_ui| pane_ui.set_keyboard_focus(page));
    }

    /// A panel that is put away gives the keyboard back to the text.
    fn leave_hidden_pane(&mut self) {
        let hidden = match self.keyboard_pane().as_deref() {
            Some(SIDEBAR_ID) => !self.sidebar_visible,
            Some(BOTTOM_ID) => !self.bottom_visible,
            _ => false,
        };
        if hidden {
            self.keyboard_to_text();
        }
    }

    /// The panel's tabs keep their accent only while the panel has the keyboard. The strip is
    /// touched when that changes, since touching it draws it again.
    fn quiet_bottom_tabs(&mut self) {
        let (Some(wb_id), Some(strip)) = (self.workbench_host, self.bottom_tabs) else {
            return;
        };
        let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) else {
            return;
        };
        let quiet = wb.keyboard_pane().as_deref() != Some(BOTTOM_ID);
        let mut pane_ui = wb.dock_host.ensure_pane_ui(BOTTOM_ID);
        if pane_ui
            .get::<TabStripView>(strip)
            .is_some_and(|view| view.is_quiet() != quiet)
            && let Some(view) = pane_ui.get_mut::<TabStripView>(strip)
        {
            view.set_quiet(quiet);
        }
    }

    fn with_bottom_ui<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let wb_id = self.workbench_host?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let mut pane_ui = wb.dock_host.ensure_pane_ui(BOTTOM_ID);
        Some(f(&mut pane_ui))
    }

    fn with_center_ui<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let wb_id = self.workbench_host?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let center_ui = wb.ensure_center_ui();
        Some(f(center_ui))
    }

    /// [`Self::with_center_ui`] for looking only, which leaves the layout alone.
    fn read_center_ui<R>(&self, f: impl FnOnce(&Ui) -> R) -> Option<R> {
        self.ui
            .get::<DockWorkbenchHost>(self.workbench_host?)?
            .read_center_ui(f)
    }

    /// Runs `f` on the active tab and the widget with its text, which is in the editor slot while
    /// the tab is mounted. The widgets only change places when some other tab is mounted; mount
    /// the editor again after that.
    fn read_active_editor<R>(&mut self, f: impl FnOnce(&EditorTab, &CodeEditor) -> R) -> Option<R> {
        let actions = self.editor.take_actions();
        self.queue.extend(actions);
        let id = self.editor.active_tab()?.id();
        if self.mounted_tab == Some(id) {
            let slot_id = self.editor_slot?;
            let tab = self.editor.active_tab()?;
            return self
                .read_center_ui(|ui| ui.get::<CodeEditor>(slot_id).map(|widget| f(tab, widget)))
                .flatten();
        }
        self.unmount_active_editor();
        let tab = self.editor.active_tab()?;
        Some(f(tab, tab.editor()))
    }

    fn read_workspace_folders<R>(&self, f: impl FnOnce(&[PathBuf]) -> R) -> Option<R> {
        let wb = self.ui.get::<DockWorkbenchHost>(self.workbench_host?)?;
        let pane_ui = wb.dock_host.ensure_pane_ui(SIDEBAR_ID);
        let panel = pane_ui.get::<ExplorerPanel>(self.explorer_panel?)?;
        Some(f(panel.workspace().folders()))
    }

    fn workspace_folders(&self) -> Vec<PathBuf> {
        self.read_workspace_folders(<[PathBuf]>::to_vec)
            .unwrap_or_default()
    }

    fn primary_root(&self) -> Option<PathBuf> {
        self.read_workspace_folders(|folders| folders.first().cloned())
            .flatten()
    }

    /// Read-only snapshot of current workbench state for external modules.
    pub fn snapshot(&self) -> AppSnapshot {
        AppSnapshot {
            workspace_root: self.primary_root(),
            active_file: self.editor.active_path().map(Path::to_path_buf),
            open_files: self.editor.open_paths(),
            sidebar_view: self.sidebar_view,
            sidebar_visible: self.sidebar_visible,
            open_parts: self.sections.said_open(),
            bottom_tab: self.bottom_tab,
            bottom_visible: self.bottom_visible,
            engine_open: self.engine_has_keys(),
            code_zoom: self.editor.zoom(),
        }
    }

    /// The debugger behind F5: its session, call stack, scopes, console and breakpoints.
    pub fn debug_manager(&self) -> &crate::tools::debug::DebugManager {
        &self.tools.debug
    }

    /// [`Self::debug_manager`] for hosts that select frames or ask for more variables.
    pub fn debug_manager_mut(&mut self) -> &mut crate::tools::debug::DebugManager {
        &mut self.tools.debug
    }

    /// The text of the document in front, unsaved edits included. `None` when no document is open.
    pub fn buffer_text(&mut self) -> Option<String> {
        self.read_active_editor(|_, widget| widget.document().text())
    }

    /// Replaces a zero-based line of the document in front, as one undoable edit that the
    /// language server and the debugger hear about like typing. `false` when no document is
    /// open, the line does not exist or the text did not change. Works without a window.
    pub fn replace_buffer_line(&mut self, line: usize, text: &str) -> bool {
        let changed = self.with_editor(|ed| {
            let Some(tab) = ed.active_tab_mut().filter(|tab| !tab.is_diff()) else {
                return false;
            };
            let Some(length) = tab.document().lines().get(line).map(String::len) else {
                return false;
            };
            tab.editor_mut().replace_range(
                TextPosition::new(line, 0),
                TextPosition::new(line, length),
                text,
            )
        });
        if changed {
            self.tabs_dirty = true;
            if let Some((path, lines)) = self.documents_edit_snapshot() {
                self.tools_on_document_edited(&path, lines);
            }
        }
        self.mount_active_editor();
        self.ui.request_redraw();
        changed
    }

    /// What the status bar says right now.
    pub fn status_info(&self) -> &StatusInfo {
        &self.status
    }

    /// Enqueue an action to be processed by the app host.
    pub fn enqueue(&mut self, action: AppAction) {
        self.queue.push(action);
    }

    /// Append a line to the Output panel channel and sync the widget.
    pub fn log_output(&mut self, line: impl Into<String>) {
        let text = line.into();
        self.tools
            .output
            .append_line(OutputChannelId::Tasks, text, OutputStream::Stdout, false);
        self.ui.request_redraw();
    }

    /// Set the status bar message and mirror it to the Output log.
    pub fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        let mut msg = text.into();
        if cfg!(target_os = "macos") && ["Ctrl+", "Alt+"].iter().any(|k| msg.contains(k)) {
            msg = crate::settings::keys_shown(&msg);
        }
        self.status.message = msg.clone();
        self.status.message_is_error = is_error;
        if !msg.is_empty() {
            self.log_output(msg);
        }
    }

    /// Recompute combined diagnostics from `Tools` and `Terminal` and push to `Editor` + `ProblemsPanel`.
    fn sync_diagnostics(&mut self) {
        let mut combined = crate::tools::output::merge_owned_diagnostics(
            self.tools.all_diagnostics(),
            &self.terminal_problems,
        );
        combined.extend(self.extension_diagnostics());
        let now = self.now_ms();
        let rests = self
            .tools
            .lsp
            .edited_ms()
            .map(|at| at + crate::tools::lsp::NEW_PROBLEM_MS);
        let rests = rests.filter(|at| now < *at);
        let mut held = false;
        if rests.is_some() {
            held = crate::tools::lsp::hold_new_problems(
                self.editor.shared_diagnostics(),
                &mut combined,
            );
        }
        self.problems_due = rests.filter(|_| held);
        // It knows the column as well, and says the same of the text that is open.
        for fault in &self.engine_state.refused {
            if !combined.iter().any(|item| item.is_error() && (&item.path, item.line) == (&fault.path, fault.line)) {
                combined.push(fault.clone());
            }
        }
        // Where the language server has found something wrong itself, it says it better.
        for fault in &self.engine_state.unreadable {
            if !combined.iter().any(|item| item.is_error() && item.path == fault.path) {
                combined.push(fault.clone());
            }
        }
        let combined: Arc<[DiagnosticItem]> = combined.into();
        self.with_editor(|ed| ed.set_shared_diagnostics(std::sync::Arc::clone(&combined)));
        self.workspace_push_errors();
        (self.status.errors, self.status.warnings) =
            crate::tools::output::count_diagnostics(&combined);
        let problems_id = self.problems_panel;
        let (explanations, raw_first) = self.guidance_set_problems(Arc::clone(&combined));
        let problems = Problems { items: combined, explanations, raw_first, root: self.primary_root() };
        self.with_bottom_ui(|pane_ui| {
            if let Some(panel) = problems_id.and_then(|id| pane_ui.get_mut::<ProblemsPanel>(id)) {
                panel.show(problems);
            }
        });
        self.diagnostics_dirty = false;
        self.ui.request_redraw();
    }

    fn unmount_active_editor(&mut self) {
        // Diff viewer / second split pane first: they must be handed back even when no primary
        // editor is mounted.
        self.documents_unmount();
        let (Some(tab_id), Some(slot_id)) = (self.mounted_tab.take(), self.editor_slot) else {
            return;
        };
        if let Some(wb_id) = self.workbench_host {
            if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) {
                let center_ui = wb.ensure_center_ui();
                if let Some(slot) = center_ui.get_mut::<CodeEditor>(slot_id) {
                    self.editor.swap_tab_widget(tab_id, slot);
                }
            }
        }
    }

    /// Mounts the active tab's widget in the editor slot, then whatever the tab needs beside it
    /// (diff viewer, second split pane).
    fn mount_active_editor(&mut self) {
        self.mount_primary_editor();
        self.documents_mount();
    }

    fn mount_primary_editor(&mut self) {
        let wanted = self.editor.active_tab().map(|t| t.id());
        if self.mounted_tab == wanted {
            return;
        }
        self.unmount_active_editor();
        let (Some(tab_id), Some(slot_id)) = (wanted, self.editor_slot) else {
            return;
        };
        if let Some(wb_id) = self.workbench_host {
            if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) {
                let center_ui = wb.ensure_center_ui();
                if let Some(slot) = center_ui.get_mut::<CodeEditor>(slot_id) {
                    if self.editor.swap_tab_widget(tab_id, slot) {
                        slot.set_wrap_width_hint(None);
                        // A press on a colour swatch opens the picker.
                        slot.set_swatch_presses(true);
                        self.mounted_tab = Some(tab_id);
                        // A different tab's widget is now in the slot: its breakpoint marks and
                        // debug execution line must be re-synced by the tools host.
                        if self.gutter_tab != Some(tab_id) {
                            self.tools_state.last_gutter_path = None;
                            // A drag ends with the text it began in, whichever pane that was in.
                            slot.end_drag();
                            if let Some(left) = self.gutter_tab.replace(tab_id) {
                                self.editor.end_drag_in(left);
                            }
                            if center_ui.captured() == Some(slot_id) {
                                center_ui.cancel_capture();
                            }
                        }
                    }
                }
            }
        }
    }

    fn with_editor<R>(&mut self, f: impl FnOnce(&mut Editor) -> R) -> R {
        self.unmount_active_editor();
        let result = f(&mut self.editor);
        let actions = self.editor.take_actions();
        self.queue.extend(actions);
        result
    }

    /// The terminal workspace has the whole window for its panel already.
    fn toggle_maximized_panel(&mut self) {
        if self.dusk_active() {
            return;
        }
        if self.dock.toggle_maximize_bottom_panel() {
            self.bottom_visible = true;
            self.sync_bottom_visibility();
        } else {
            self.shell_sync_dock_panels();
        }
        // A click on the button takes the keyboard from the page, and somebody goes on typing there either way.
        self.bottom_take_keyboard();
        self.dress_maximized_panel();
    }

    /// Whoever wants to see the text finds it, also behind a panel that has taken its place.
    fn give_the_editor_its_place(&mut self) {
        if self.dock.bottom_maximized() && !self.dusk_active() {
            self.dock.set_bottom_maximized(false);
            self.dress_maximized_panel();
            self.shell_sync_dock_panels();
        }
    }

    /// The button that makes the panel large says what it does now.
    fn dress_maximized_panel(&mut self) {
        let is_large = self.dock.bottom_maximized() && self.bottom_visible;
        if self.bottom_large == is_large {
            return;
        }
        self.bottom_large = is_large;
        self.layout_dirty = true;
        let Some(button) = self.bottom_maximize else {
            return;
        };
        let (icon, says) = if is_large { (Icon::USUAL, "Restore Panel Size") } else { (Icon::WHOLE, "Maximize Panel") };
        self.with_bottom_ui(|pane_ui| {
            if let Some(button) = pane_ui.get_mut::<Button>(button) {
                button.set_sign(icon);
            }
            pane_ui.set_tooltip(button, Some(says));
        });
    }

    fn focus_editor_slot(&mut self) {
        self.give_the_editor_its_place();
        // Showing a document always leaves the extensions manager and a contributed view.
        if self.extensions_is_open() {
            self.close_extensions_manager();
        }
        if self.extensions_state.active_view_widget.is_some() {
            self.close_extension_view();
        }
        self.keyboard_to_text();
    }

    /// The last step of [`Self::focus_editor_slot`]: the keyboard goes to what is in the centre.
    fn keyboard_to_text(&mut self) {
        // A diff tab keeps the keyboard in its viewer rather than the (hidden) editor slot, and so does a merge.
        let slot_id = self
            .documents_focus_target()
            .or_else(|| self.vcs_merge_focus_target())
            .or(self.previews_focus_target())
            .or(self.designer_focus_target())
            .or(self.database_focus_target())
            .or(self.editor_slot);
        self.with_center_ui(|center_ui| {
            center_ui.set_keyboard_focus(slot_id);
        });
        if let Some(wb_id) = self.workbench_host {
            // Whatever has the keyboard gives it up. Only a click in the side bar, which shows a
            // file, leaves it there for the next one.
            if let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
                && wb.pressed_in() != Some(SIDEBAR_ID)
            {
                wb.focus_center();
            }
            self.ui.set_keyboard_focus(Some(wb_id));
        }
    }

    /// A click counts until the next key, letter or press: see [`Self::focus_editor_slot`].
    fn forget_press(&mut self, input: &InputState) {
        let another = input.events().iter().any(|event| match &event.event {
            InputEvent::Key { down, .. } => *down,
            InputEvent::Text(_) => true,
            InputEvent::Pointer(pointer) => pointer.phase == Phase::Down,
            _ => false,
        });
        if another
            && let Some(host) = self.workbench_host
            && self
                .ui
                .get::<DockWorkbenchHost>(host)
                .is_some_and(|wb| wb.pressed_in().is_some())
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(host)
        {
            wb.forget_press();
        }
    }

    /// Gives the keyboard to the text, from the side bar as well.
    fn focus_center(&mut self) {
        self.focus_editor_slot();
        self.take_keyboard_from_panels();
    }

    fn take_keyboard_from_panels(&mut self) {
        if let Some(host) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(host)
        {
            wb.focus_center();
        }
    }

    fn active_location(&mut self) -> Option<DocumentLocation> {
        self.with_editor(|ed| {
            let tab = ed.active_tab()?;
            let path = tab.path()?.to_path_buf();
            let pos = tab.caret();
            Some(DocumentLocation {
                path,
                line: pos.line,
                column: pos.column,
            })
        })
    }

    /// Whether a module is switched on. Without AI the agents and Local AI count as switched off, see [`Self::ai_is_off`].
    pub(super) fn module_enabled(&self, id: crate::modules::ModuleId) -> bool {
        self.modules.is_enabled(id) && !(ai_off::PARTS.contains(&id) && self.ai_is_off())
    }

    /// Tells the Settings window whose program is missing, if it was opened.
    fn show_modules(&mut self) {
        let modules = self.modules.clone();
        if let Some(panel) = self.settings_window() {
            panel.set_modules(modules);
        }
    }

    fn sync_modules_from_settings(&mut self) {
        use crate::modules::ModuleId;
        self.modules
            .sync_from_settings(|id| self.settings.borrow().module_enabled(id));
        let mut changed = false;
        let mut went_off = Vec::new();
        for id in ModuleId::ALL {
            let idx = id.index();
            let now = self.module_enabled(id);
            if now != self.module_last_enabled[idx] {
                self.module_last_enabled[idx] = now;
                changed = true;
                if !now {
                    went_off.push(id);
                }
            }
        }
        if changed {
            self.shell_sync_mode_pills();
            self.layout_dirty = true;
            let has_agents = self.terminal_has_agents();
            self.terminal_with(|term| term.set_offers_agent(has_agents));
        }
        self.ai_went_off(&went_off);
    }

    /// Lazily mounts a single sidebar view on first open rather than building all 4 on Frame 0.
    pub(super) fn ensure_sidebar_page_mounted(&mut self, view: SidebarView) {
        match view {
            SidebarView::Explorer if self.explorer_panel.is_none() => {
                self.sections_mount();
            }
            SidebarView::Search if self.search_panel.is_none() => {
                if let Some(w) = self.with_sidebar_ui(|pane_ui| {
                    let w = pane_ui.add(SearchPanel::new());
                    pane_ui.set_style(
                        w,
                        Style {
                            anchor: Origin::TopLeft,
                            pivot: Some(Origin::TopLeft),
                            fill: Fill::Both,
                            ..Default::default()
                        },
                    );
                    w
                }) {
                    self.search_panel = Some(w);
                }
            }
            SidebarView::SourceControl if self.vcs_panel.is_none() => {
                let vcs_shared = Rc::clone(&self.vcs);
                let font = self.theme.code_font_face();
                if let Some(w) = self.with_sidebar_ui(|pane_ui| {
                    let mut view = SourceControlView::of(SourceControlPanel::new(vcs_shared));
                    view.set_code_font(&font);
                    let w = pane_ui.add(view);
                    pane_ui.set_style(
                        w,
                        Style {
                            anchor: Origin::TopLeft,
                            pivot: Some(Origin::TopLeft),
                            fill: Fill::Both,
                            ..Default::default()
                        },
                    );
                    w
                }) {
                    self.vcs_panel = Some(w);
                }
            }
            SidebarView::Tools if self.debug_panel.is_none() => {
                let mut panel = DebugPanel::new();
                panel.set_code_font(&self.theme.code_font_face());
                if let Some(w) = self.with_sidebar_ui(|pane_ui| {
                    let w = pane_ui.add(panel);
                    pane_ui.set_style(
                        w,
                        Style {
                            anchor: Origin::TopLeft,
                            pivot: Some(Origin::TopLeft),
                            fill: Fill::Both,
                            ..Default::default()
                        },
                    );
                    w
                }) {
                    self.debug_panel = Some(w);
                }
            }
            _ => {}
        }
    }

    /// Lazily mounts the bottom dock widgets (`Terminal`, `ProblemsPanel`, the Output) on
    /// first open (`Ctrl+J`, `Dusk`, or terminal command) instead of eagerly on Frame 0.
    pub(super) fn ensure_bottom_mounted(&mut self) {
        self.ensure_bottom_mounted_inner(true);
    }

    fn ensure_bottom_mounted_minimal(&mut self) {
        self.ensure_bottom_mounted_inner(false);
    }

    fn ensure_bottom_mounted_inner(&mut self, mount_debug_widgets: bool) {
        if self.bottom_mounted {
            if mount_debug_widgets {
                self.tools_mount_debug_widgets();
            }
            return;
        }
        let face = self.theme.code_font_face();
        let Some((btabs, bcollapse, bmaximize, btools, term_w, prob_w, out_w, channels)) = self.with_bottom_ui(|pane_ui| {
            let mut tabs = TabStripView::from_labels(chrome::STRIP.map(chrome::StripWord::label));
            tabs.strip.set_face(horizon_ui::look::tabs::WORDS);
            let btabs = pane_ui.add(tabs);
            pane_ui.set_style(
                btabs,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Horizontal,
                    size: vec2(0.0, TAB_STRIP_H),
                    margin: horizon_core::Insets::new(space::GAP, 0.0, PANEL_BUTTONS_W, 0.0),
                    ..Default::default()
                },
            );
            let mut add_button = |icon: Icon, says: &str, from_the_right: f32| {
                let button = pane_ui.add(Button::icon_tool(icon));
                pane_ui.set_tooltip(button, Some(says));
                pane_ui.set_z(button, 2);
                pane_ui.set_style(
                    button,
                    Style {
                        anchor: Origin::TopRight,
                        pivot: Some(Origin::TopRight),
                        position: vec2(-from_the_right, (TAB_STRIP_H - height::BUTTON) * 0.5),
                        size: Vec2::splat(height::BUTTON),
                        ..Default::default()
                    },
                );
                button
            };
            let bcollapse = add_button(Icon::DOWN, &crate::settings::keys_shown("Hide Panel (Ctrl+J)"), space::NEAR);
            let bmaximize = add_button(Icon::WHOLE, "Maximize Panel", space::NEAR + height::BUTTON);
            let btools = pane_ui.add(Toolbar::default());
            pane_ui.set_z(btools, 2);
            pane_ui.set_style(
                btools,
                Style {
                    anchor: Origin::TopRight,
                    pivot: Some(Origin::TopRight),
                    position: vec2(-PANEL_BUTTONS_W, (TAB_STRIP_H - height::BUTTON) * 0.5),
                    ..Default::default()
                },
            );
            let term_w = pane_ui.add(TerminalTabs::new());
            let prob_w = pane_ui.add(ProblemsPanel::new());
            for w in [term_w, prob_w] {
                pane_ui.set_style(w, below_header(TAB_STRIP_H));
            }
            let (out_w, channels) = mount_output(pane_ui, face);
            (btabs, bcollapse, bmaximize, btools, term_w, prob_w, out_w, channels)
        }) else {
            return;
        };
        self.bottom_mounted = true;
        self.bottom_tabs = Some(btabs);
        // The last run may have chosen a tab before there was a strip to mark it on.
        self.session_select_bottom_tab(self.bottom_tab);
        // Problems that arrived before the panel existed have not reached it.
        self.diagnostics_dirty = true;
        self.bottom_collapse = Some(bcollapse);
        self.bottom_maximize = Some(bmaximize);
        self.bottom_tools = Some(btools);
        self.terminal_panel = Some(term_w);
        self.problems_panel = Some(prob_w);
        self.push_checked();
        self.output_panel = Some(out_w);
        self.tools_state.panel_ids.channels = Some(channels);
        self.tools_state.logs.output_is_new();
        self.terminal_after_build();
        if mount_debug_widgets {
            self.tools_mount_debug_widgets();
        }
    }

    /// Mounts the Dawn editor slot, welcome screen, and extensions host (deferred on `--face=terminal`).
    pub(super) fn ensure_dawn_core_mounted(&mut self) {
        if self.dawn_core_mounted {
            if self.deferred_startup_done && !self.extensions_started {
                self.extensions_started = true;
                timed("the extensions", "start", || self.extensions_startup());
            }
            return;
        }
        self.dawn_core_mounted = true;
        let mut slot_editor = CodeEditor::new("");
        self.preferences_style_editor(&mut slot_editor);
        if let Some(slot) = self.with_center_ui(|center_ui| {
            let slot = center_ui.add(slot_editor);
            center_ui.set_style(
                slot,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Default::default()
                },
            );
            slot
        }) {
            self.editor_slot = Some(slot);
            if let Some(wb) = self
                .workbench_host
                .and_then(|id| self.ui.get_mut::<DockWorkbenchHost>(id))
            {
                wb.set_center_editor(slot);
            }
        }
        self.tools_mount_over_the_code();
        self.welcome.mount(&mut self.ui, None, &self.theme);
        self.start_feed();
        self.init_extensions_ui();
        if self.deferred_startup_done && !self.extensions_started {
            self.extensions_started = true;
            self.extensions_startup();
        }
    }

    fn build_ui(&mut self) {
        // Disk discovery (`modules.discover()`) and built-in extension activation are deferred
        // until after Frame 1 paints so Dawn and `--face=terminal` open immediately.
        self.theme.apply_to_ui(&mut self.ui);
        if let Some(scale) = self.options.ui_scale {
            self.interface_scale = scale;
        }

        // Title bar (frameless desktop chrome)
        let mut bar = TitleBar::new("HexRS");
        bar.height = TITLE_BAR_H;
        bar.window_buttons = !cfg!(target_os = "macos");
        let title_bar = self.ui.add(bar);
        self.ui.set_style(
            title_bar,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                fill: Fill::Horizontal,
                size: vec2(0.0, TITLE_BAR_H),
                ..Default::default()
            },
        );
        self.title_bar = Some(title_bar);

        // Menu bar
        // The menu sits on the unified title bar; the shell places it (`shell_place_menu_in_title_bar`).
        let menu_bar = self.shell_mount_menu_bar();
        self.menu_bar = Some(menu_bar);

        // Hex mark, mode pills and the panel strip of the C# Hex 3 top bar
        self.chrome_build();

        // The views from top to bottom, and the gear at the foot.
        let entries = crate::theme::ACTIVITY_ENTRIES.iter().map(|entry| {
            let shown = RailEntry::new(entry.icon, entry.name).with_keys(crate::settings::keys_shown(entry.keys));
            if entry.view == Some(SidebarView::Settings) { shown.at_foot() } else { shown }
        });
        let bar = self.ui.add(Rail::new(entries.collect()));
        self.ui.set_style(bar, Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), ..Style::default() });
        self.activity_bar = Some(bar);

        // Real DockWorkbenchHost owning sidebar, bottom dock, splitters, and center editor slot
        let wb_id = self.dock.attach_workbench_host(&mut self.ui);
        self.ui.set_style(
            wb_id,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                ..Default::default()
            },
        );
        self.workbench_host = Some(wb_id);
        let fast_dusk = crate::dusk_mode::wants_dusk(self.options.face.as_deref())
            && self.module_enabled(crate::modules::ModuleId::Dusk);

        // Lazy Frame-0 mounting: only construct the active sidebar view when visible, and skip
        // Dawn editor/sidebar/extensions entirely when launched directly into `--face=terminal`.
        if !fast_dusk {
            if self.sidebar_visible {
                self.ensure_sidebar_page_mounted(self.sidebar_view);
            }
            if self.bottom_visible {
                self.ensure_bottom_mounted();
            }
            self.ensure_dawn_core_mounted();
        } else {
            self.ensure_bottom_mounted_minimal();
        }

        // Status bar
        let mut bar = StatusBar::new();
        // Agents that need somebody come first, then how a debugged program is, how much is wrong, what Hex works on, the
        // project, its branch and what was said.
        self.shell_add_agents_items(&mut bar);
        let execution_slot = bar.add("", false);
        let diagnostics_slot = bar.add(String::new(), false);
        self.chrome_add_work_item(&mut bar);
        let shell_slot = bar.add("", false);
        let workspace_slot = bar.add("No Folder", false);
        let branch_slot = bar.add("", false);
        let message_slot = bar.add("", false);
        let cursor_slot = bar.add("", true);
        let indent_slot = bar.add("", true);
        let encoding_slot = bar.add("", true);
        let language_slot = bar.add("", true);
        let scene_slots = [bar.add("", true), bar.add("", true)];
        let terminal_slots = [shell_slot, bar.add("", true), bar.add("", true)];
        self.status_slots = StatusSlots {
            execution: execution_slot,
            workspace: workspace_slot,
            branch: branch_slot,
            message: message_slot,
            cursor: cursor_slot,
            indent: indent_slot,
            language: language_slot,
            encoding: encoding_slot,
            diagnostics: diagnostics_slot,
            scene: scene_slots,
            terminal: terminal_slots,
        };
        let status_bar = self.ui.add(bar);
        self.ui.set_style(
            status_bar,
            Style {
                anchor: Origin::BottomLeft,
                pivot: Some(Origin::BottomLeft),
                fill: Fill::Horizontal,
                size: vec2(0.0, STATUS_BAR_H),
                ..Default::default()
            },
        );
        self.status_bar = Some(status_bar);

        // Restore the previous session (separate Rust data dir, never C# Hex's folder) and apply
        // CLI folder/files/scale on top of it; without a data dir only the CLI is applied.
        let data_dir = session::rust_hex_data_dir();
        #[cfg(test)]
        let data_dir = self.test_data_dir.clone().or(data_dir);
        self.session_startup(data_dir, None, None);
        self.modules
            .sync_from_settings(|id| self.settings.borrow().module_enabled(id));
        for id in crate::modules::ModuleId::ALL {
            self.module_last_enabled[id.index()] = self.module_enabled(id);
        }
        self.shell_sync_mode_pills();
        self.announce_restored_state();
        self.load_palette_recents();
        self.chrome_apply_launch();

        // Last word on first-frame panel state: a fresh launch, or one with no workspace and no
        // files, starts with Welcome filling the frame whatever a restore or launch step toggled.
        if self.options.fresh
            || (self.options.folder.is_none()
                && self.options.files.is_empty()
                && self.workspace_folders().is_empty()
                && self.editor.is_empty())
        {
            self.sidebar_visible = false;
            self.bottom_visible = false;
            self.dock.set_tool_panel_visible(SIDEBAR_ID, false);
            self.dock.set_tool_panel_visible(BOTTOM_ID, false);
        }

        self.sync_sidebar_visibility();
        self.sync_bottom_visibility();
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.tabs_dirty = true;
        self.layout_dirty = true;

        // Hex starts ready to type in the file it shows, unless something else has asked already.
        let free = self
            .ui
            .focused()
            .is_none_or(|id| Some(id) == self.workbench_host);
        let other = self.engine_active() || self.dusk_active() || self.agentic_is_active();
        if free && !other && !self.editor.is_empty() {
            self.focus_editor_slot();
        }
        self.start_take_keyboard();
    }

    /// Whether it is open then. It isn't while somebody is asked about unsaved files.
    fn open_folder(&mut self, folder: PathBuf) -> bool {
        if self.recent_is_gone(&folder) {
            return false;
        }
        // Prompting about unsaved merge choices, the switch itself and everything that follows it
        // (merge teardown, navigation index, welcome recents, terminal root) happen in the
        // workspace host, once. Nothing project-supplied runs: a task only starts on command.
        let before = self.workspace_folders();
        self.start_keep_note();
        let is_open = self.workspace_open_path(folder);
        if is_open {
            self.leave_files_of(&before);
            self.reveal_explorer_sidebar();
        }
        is_open
    }

    /// Another folder is open now. The files of those `before` go with them, or two files called Main.scene.hor would stand
    /// side by side and the errors of a game that is closed would count for the new one. What isn't saved stays.
    fn leave_files_of(&mut self, before: &[PathBuf]) {
        let now = self.workspace_folders();
        let is_in = |folders: &[PathBuf], path: &Path| folders.iter().any(|folder| path.starts_with(folder));
        let left: Vec<_> = self.with_editor(|editor| {
            let left = editor.tabs().iter().filter(|tab| {
                !tab.is_dirty() && tab.path().is_some_and(|path| is_in(before, path) && !is_in(&now, path))
            });
            left.map(|tab| tab.id()).collect()
        });
        for id in &left {
            if let Some(at) = self.editor.tabs().iter().position(|tab| tab.id() == *id) {
                self.close_tab(at);
            }
        }
        // An open file keeps its repository, so the one of the folder goes only now.
        if !left.is_empty() {
            self.vcs_attach(now);
        }
    }

    /// Opening a folder shows what is in it: the side bar opens on the Explorer. For opens the
    /// user asks for, not for the ones startup restores.
    fn reveal_explorer_sidebar(&mut self) {
        self.dawn_leave_focus_modes();
        self.sidebar_view = SidebarView::Explorer;
        self.sidebar_visible = true;
        self.dock.set_tool_panel_visible(SIDEBAR_ID, true);
        self.sync_sidebar_visibility();
        self.layout_dirty = true;
    }

    /// Where the palette's recently used commands live: beside the session this run started
    /// with, so a run with a data folder of its own never writes into the user's.
    fn palette_recents_path(&self) -> Option<PathBuf> {
        let session = self.session_state.terminal_file.as_ref()?;
        Some(session.with_file_name("palette-recents.json"))
    }

    /// Restores the palette's recently used commands saved by the last run.
    fn load_palette_recents(&mut self) {
        let Some(path) = self.palette_recents_path() else {
            return;
        };
        if let Ok(raw) = std::fs::read_to_string(path) {
            self.shell_state.palette.set_recent_from_json(&raw);
        }
    }

    /// Saves the palette's recently used commands; a failed write only loses the ordering.
    fn save_palette_recents(&mut self) {
        let Some(path) = self.palette_recents_path() else {
            return;
        };
        let json = self.shell_state.palette.recent_as_json();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, json);
    }

    /// Rebuilds the welcome list (files, then folders on top) from the session controller.
    fn refresh_welcome_recents(&mut self) {
        let ctl = &self.session_state.controller;
        let (folders, files) = (ctl.recent_folders().entries(), ctl.recent_files().entries());
        // Many folders leave half of the room to the files.
        let of_files = files.len().min(SHOWN_RECENT / 2).max(SHOWN_RECENT.saturating_sub(folders.len()));
        let of_folders = SHOWN_RECENT - of_files;
        let mut merged = RecentFiles::new();
        for path in files.iter().take(of_files).rev().chain(folders.iter().take(of_folders).rev()) {
            merged.remember(path, None);
        }
        self.recent_files = merged;
        self.start_feed();
    }

    /// After a session-driven startup restored tabs and the workspace directly, announce them
    /// to the hosts that `open_folder` / `open_file_at` normally notify. The CLI-only path
    /// (no data dir) already announced everything through those methods.
    fn announce_restored_state(&mut self) {
        if self.session_state.storage.is_none() {
            return;
        }
        if let Some(primary) = self.primary_root() {
            // Only where the folders are; what is in them is read by `announce_restored_tools`.
            let extra = self.workspace_folders().into_iter().skip(1).collect();
            self.tools.set_workspace_roots(Some(primary), extra);
            self.terminal_sync_workspace();
        }
        self.restored_tools_pending = true;
        let active = self.editor.active_path().map(Path::to_path_buf);
        if let Some(path) = active {
            self.vcs.borrow_mut().set_open_file(Some(path.clone()));
            self.notify_extension_open(&path);
        }
        timed("the recent files", "show", || self.refresh_welcome_recents());
    }

    /// The part of [`Self::announce_restored_state`] that reads the project from the disk, looks
    /// for the language servers and starts them. It waits until the first frame is on the screen.
    fn announce_restored_tools(&mut self) {
        if !std::mem::take(&mut self.restored_tools_pending) {
            return;
        }
        if let Some(primary) = self.primary_root() {
            let extra = self.workspace_folders().into_iter().skip(1).collect();
            self.tools_on_workspace_opened(Some(primary), extra);
        }
        let paths: Vec<PathBuf> = self
            .editor
            .tabs()
            .iter()
            .filter(|t| !t.is_diff())
            .filter_map(|t| t.path().map(Path::to_path_buf))
            .collect();
        for path in &paths {
            self.tools_on_document_opened(path);
        }
    }

    /// Window title stays empty on the in-window `TitleBar` across all modes and widths so it
    /// never overlaps the Command Center or mode pills (workspace name shows inside Search pill).
    fn sync_title(&mut self) {
        if let Some(bar) = self
            .title_bar
            .and_then(|id| self.ui.get_mut::<TitleBar>(id))
        {
            if !bar.title.is_empty() {
                bar.title.clear();
            }
            if !bar.caption.is_empty() {
                bar.caption.clear();
            }
        }
    }

    fn new_untitled_file(&mut self) {
        let name = self.with_editor(|ed| {
            ed.new_file();
            ed.active_tab()
                .map(|t| t.name().to_owned())
                .unwrap_or_else(|| "Untitled".to_owned())
        });
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        self.set_status(format!("Created {name}"), false);
    }

    fn open_file_at(&mut self, path: PathBuf, line: Option<usize>, column: Option<usize>) {
        // One that was put together from the path of the project and one inside it can have both slashes on Windows.
        let path: PathBuf = path.components().collect();
        // Pictures open in the preview viewer, never as text.
        if self.previews_open_picture(&path) {
            return;
        }
        // A database opens as its tables.
        if self.database_open(&path) {
            return;
        }
        // A `.ipynb` opens as its cells in an ordinary tab.
        if self.notebooks_wants(&path) {
            self.notebooks_open(&path);
            return;
        }
        // Nothing of it could be read as text, so there is nothing to ask.
        let kind = path.extension().and_then(|kind| kind.to_str()).map(str::to_ascii_lowercase);
        let what = match kind.as_deref() {
            Some("glb") => Some("a 3D model. Drag it from Assets in the Engine workspace into a 3D scene."),
            Some("ogg" | "wav") => Some("an audio file. Audio components play it in a scene."),
            Some("mp3" | "flac") => Some("an audio file. Horizon plays Ogg and WAV files."),
            _ => None,
        };
        if let Some(what) = what {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.set_status(format!("{name} is {what}"), false);
            return;
        }
        let outcome = timed("a file", "read", || self.with_editor(|ed| ed.open_checked(&path)));
        match outcome {
            Ok(opened @ (OpenOutcome::Opened(_) | OpenOutcome::AlreadyOpen(_))) => {
                let newly_opened = matches!(opened, OpenOutcome::Opened(_));
                if let Some(l) = line {
                    self.with_editor(|ed| ed.go_to_position(l, column.unwrap_or(0)));
                }
                timed("the session", "note", || self.session_on_file_opened(&path));
                self.refresh_welcome_recents();
                if newly_opened {
                    timed("the tools for a file", "find", || self.tools_on_document_opened(&path));
                    timed("the extensions for a file", "find", || self.notify_extension_open(&path));
                }
                self.vcs.borrow_mut().set_open_file(Some(path.clone()));
                self.sync_editor_visibility();
                timed("the text of a file", "show", || self.mount_active_editor());
                if line.is_some() {
                    self.previews_reveal_source();
                }
                self.focus_editor_slot();
                self.tabs_dirty = true;
                self.layout_dirty = true;
                self.set_status(format!("Opened {}", path.display()), false);
            }
            Ok(OpenOutcome::BinaryPrompt { path, .. }) => {
                let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
                let question = ask::Question::new(
                    format!("binary {}", path.display()),
                    format!("{name} is a binary file"),
                    "Hex can open it as text, read-only.",
                    ["Open as Text", "Cancel"],
                );
                self.ask_if(question, move |app| app.open_binary_as_text(&path, line, column));
            }
            // What never was there isn't gone either.
            Err(_) if self.session_state.controller.is_recent(&path) && self.recent_is_gone(&path) => {}
            Err(_) if path.try_exists().is_ok_and(|there| !there) => self.set_status(format!("File not found: {}", path.display()), true),
            Err(err) => {
                self.set_status(format!("Can't open {}: {err}", path.display()), true);
            }
        }
    }

    /// Shows a file that is no text as if it was one, after somebody asked for that.
    fn open_binary_as_text(&mut self, path: &Path, line: Option<usize>, column: Option<usize>) {
        if let Err(err) = self.with_editor(|ed| ed.open_binary_as_text(path)) {
            return self.set_status(format!("Can't open {}: {err}", path.display()), true);
        }
        if let Some(l) = line {
            self.with_editor(|ed| ed.go_to_position(l, column.unwrap_or(0)));
        }
        self.session_on_file_opened(path);
        self.refresh_welcome_recents();
        self.tools_on_document_opened(path);
        self.notify_extension_open(path);
        self.vcs.borrow_mut().set_open_file(Some(path.to_path_buf()));
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        self.set_status(format!("Opened {} as text", path.display()), false);
    }

    fn select_tab(&mut self, index: usize) {
        let changed = self.with_editor(|ed| ed.select_tab(index));
        if changed {
            self.after_tab_change();
        }
    }

    /// What follows when another tab is in front.
    fn after_tab_change(&mut self) {
        self.vcs
            .borrow_mut()
            .set_open_file(self.editor.active_path().map(Path::to_path_buf));
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        // Whoever puts a tab somewhere wants to find it there again.
        self.keep_tab(self.editor.tab(from).map(EditorTab::id));
        if self.with_editor(|ed| ed.move_tab(from, to)) {
            self.session_state.controller.mark_dirty();
        }
        // The strip has moved it already, and a pinned tab may have to go back.
        self.tabs_dirty = true;
    }

    /// Whether the tabs of `prompt` are closed now. If somebody has to say first what becomes of their changes, `again` is done
    /// after the answer.
    fn resolve_dirty_prompt(&mut self, prompt: PendingClosePrompt, again: impl Fn(&mut Self) + 'static) -> bool {
        self.from_the_beginning(again, |app| app.resolve_dirty_prompt_now(&prompt))
    }

    fn resolve_dirty_prompt_now(&mut self, prompt: &PendingClosePrompt) -> bool {
        let is_auto_saved = self.auto_save_to_close(&prompt.tab_ids);
        let answer = if is_auto_saved {
            Some(ask::SAVE)
        } else if self.whole_file_closes(&prompt.tab_ids) {
            // Somebody has said so already, and the files are getting ready for it.
            None
        } else if prompt.tab_ids.iter().all(|id| self.remembered_answer(&save_key(*id)) == Some(ask::SAVE)) {
            // Some of the tabs that the question was about are saved or closed by now.
            Some(ask::SAVE)
        } else {
            let question = self.documents_ask_to_save(prompt);
            self.answer_to(question)
        };
        if answer == Some(ask::SAVE) && !is_auto_saved {
            prompt.tab_ids.iter().for_each(|id| self.remember_answer(save_key(*id), ask::SAVE));
        }
        let mut new_files = Vec::new();
        let choice = match answer {
            Some(ask::SAVE) if !is_auto_saved && !self.save_new_files(&prompt.tab_ids, &mut new_files) => ClosePromptChoice::Cancel,
            // The texts of a notebook and of excerpts aren't their files, so their tabs can't save themselves.
            Some(ask::SAVE)
                if !(self.notebooks_save_to_close(&prompt.tab_ids) && self.multibuffer_save_to_close(&prompt.tab_ids)) =>
            {
                ClosePromptChoice::Cancel
            }
            Some(ask::SAVE) if !is_auto_saved && self.whole_file_before_close_of(&prompt.tab_ids) => ClosePromptChoice::Cancel,
            Some(ask::SAVE) => ClosePromptChoice::Save,
            Some(ask::DONT_SAVE) => ClosePromptChoice::DontSave,
            _ => ClosePromptChoice::Cancel,
        };
        let closed = match self.with_editor(|ed| ed.resolve_close_prompt(choice)) {
            Ok(closed) => closed,
            Err(err) => {
                self.set_status(format!("Can't save before closing: {err}"), true);
                false
            }
        };
        // Whoever closes them knows them only without a file.
        for path in new_files {
            if !self.editor.tabs().iter().any(|tab| tab.path() == Some(&*path)) {
                self.tools_on_document_closed(&path);
                self.vcs_forget_tab(&path);
            }
        }
        self.say_what_stays_open();
        closed
    }

    /// Asks for a file for each new text among `tabs` and saves it there. False when one has none in the end, which leaves all
    /// that aren't saved open.
    fn save_new_files(&mut self, tabs: &[TabId], saved: &mut Vec<PathBuf>) -> bool {
        // These have no file of their own either, and they save themselves.
        let own = [self.notebooks_tab(), self.multibuffer_tab()];
        for &id in tabs.iter().filter(|id| !own.contains(&Some(**id))) {
            let new = self.with_editor(|ed| {
                let (index, tab) = ed.tab_by_id(id)?;
                (tab.path().is_none() && !tab.is_diff() && tab.is_dirty()).then(|| (index, tab.name().to_owned()))
            });
            let Some((index, name)) = new else { continue };
            // Behind the dialog stands the text that it is about.
            self.select_tab(index);
            let request = self.save_as_request(name);
            if !self.pick_to_go_on(&request, move |app, picked| app.save_tab_as(Some(id), Path::new(&picked), false)) {
                return false;
            }
            saved.extend(self.editor.tab_by_id(id).and_then(|(_, tab)| tab.path()).map(Path::to_path_buf));
        }
        true
    }

    /// As [`Self::whole_file_before_close`], for those of `tabs` that still have changes.
    fn whole_file_before_close_of(&mut self, tabs: &[TabId]) -> bool {
        let is_changed = |ed: &Editor, id: TabId| ed.tab_by_id(id).is_some_and(|(_, tab)| tab.is_dirty());
        let changed: Vec<TabId> = self.with_editor(|ed| tabs.iter().copied().filter(|id| is_changed(ed, *id)).collect());
        !changed.is_empty() && self.whole_file_before_close(&changed)
    }

    /// Why tabs that somebody wanted to save and close are still open. Nothing of it is left for the next that closes.
    fn say_what_stays_open(&mut self) {
        let Some(stays) = self.editor.pending_close_prompt().cloned() else { return };
        let _ = self.with_editor(|ed| ed.resolve_close_prompt(ClosePromptChoice::Cancel));
        for (id, name) in stays.tab_ids.into_iter().zip(stays.names) {
            let cannot = self.with_editor(|ed| ed.tab_by_id(id).is_some_and(|(_, tab)| tab.is_read_only() || tab.bytes_lost()));
            if cannot {
                self.set_status(format!("Not closed: {name} is read-only. Use Save As."), true);
            } else {
                self.documents_ask_changed(documents::Changed::Tab(id));
            }
        }
    }

    /// `(path, name, is_diff)` of a tab, captured before it can close.
    fn tab_identity(&self, index: Option<usize>) -> Option<(Option<PathBuf>, String, bool)> {
        let tab = match index {
            Some(i) => self.editor.tab(i),
            None => self.editor.active_tab(),
        }?;
        Some((
            tab.path().map(Path::to_path_buf),
            tab.name().to_owned(),
            // Diffs and pictures never reach Tools (LSP) or the session's backups.
            tab.is_diff() || self.previews_is_picture_tab(tab.id()),
        ))
    }

    /// Tell Tools (LSP) and the session (crash-recovery backups) that a tab really closed.
    fn notify_tab_closed(&mut self, closed: Option<(Option<PathBuf>, String, bool)>) {
        let Some((path, name, is_diff)) = closed else {
            return;
        };
        if is_diff {
            return;
        }
        if let Some(p) = path.as_deref() {
            self.tools_on_document_closed(p);
            self.vcs_forget_tab(p);
        }
        self.session_on_document_closed(path.as_deref(), &name);
    }

    /// Closes a tab wherever it is by now.
    fn close_tab_of(&mut self, id: Option<TabId>) {
        if let Some((index, _)) = id.and_then(|id| self.editor.tab_by_id(id)) {
            self.close_tab(index);
        }
    }

    fn close_tab(&mut self, index: usize) {
        let id = self.editor.tab(index).map(EditorTab::id);
        let closing = self.tab_identity(Some(index));
        let prompt = self.with_editor(|ed| ed.request_close_tab(index));
        let closed = match prompt {
            None => true,
            Some(p) => self.resolve_dirty_prompt(p, move |app| app.close_tab_of(id)),
        };
        if closed {
            self.notify_tab_closed(closing);
        }
        self.vcs
            .borrow_mut()
            .set_open_file(self.editor.active_path().map(Path::to_path_buf));
        self.sync_editor_visibility();
        self.mount_active_editor();
        if !self.editor.is_empty() {
            self.focus_editor_slot();
        }
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }

    fn close_active_tab(&mut self) {
        let (group, front) = (self.editor.group_in_use(), self.editor.active_tab().map(EditorTab::id));
        // The other group has the file too, so only this one is done with it.
        if front.is_some_and(|tab| self.with_editor(|ed| ed.leave_group(tab, group))) {
            self.after_tab_change();
            return;
        }
        let closing = self.tab_identity(None);
        let prompt = self.with_editor(|ed| ed.request_close_active());
        let closed = match prompt {
            None => true,
            Some(p) => self.resolve_dirty_prompt(p, move |app| app.close_tab_of(front)),
        };
        if closed {
            self.notify_tab_closed(closing);
        }
        self.vcs
            .borrow_mut()
            .set_open_file(self.editor.active_path().map(Path::to_path_buf));
        self.sync_editor_visibility();
        self.mount_active_editor();
        if !self.editor.is_empty() {
            self.focus_editor_slot();
        }
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }

    /// Asks before writing a merge result that still has conflict markers (the VCS host pauses
    /// such a save). Cancel leaves the file and the merge editor state untouched.
    fn resolve_pending_merge_save(&mut self) {
        const KEY: &str = "a merge that isn't decided";
        let Some((path, unresolved)) = self
            .vcs_pending_merge_save()
            .map(|req| (req.path.clone(), req.unresolved_count))
        else {
            return;
        };
        if self.is_asked(KEY) {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let question = ask::Question::careful(
            KEY,
            format!("Save {name} with {}?", counted(unresolved, "unresolved conflict")),
            "Unresolved conflicts are saved with your version of the lines.",
            ["Save", "Cancel"],
        );
        self.ask(question, |app, answer| app.vcs_confirm_pending_merge_save(answer == Some(0)));
    }

    /// Guards unsaved merge-editor choices before something that drops them: quitting (the
    /// process ends, so a kept draft would vanish) or a workspace change (the session is closed
    /// and only an in-memory draft survives). Returns `false` until somebody has decided; the merge
    /// editor comes to the front with the question, so that the choices can be seen and saved. Continuing on quit
    /// is the explicit decision to discard them (the caller tears the session down); on a
    /// workspace change they stay as an in-memory draft. The caller says with `from_the_beginning` what follows.
    fn confirm_merge_choices_loss(&mut self, quitting: bool) -> bool {
        // Quitting loses the loaded session and every stashed draft (all repositories); a
        // workspace switch only closes the loaded session, whose choices stay as a draft.
        let at_risk = if quitting {
            self.vcs_has_unsaved_drafts()
        } else {
            self.vcs_merge_dirty()
        };
        if !at_risk {
            return true;
        }
        let files = self.vcs_unsaved_merge_files();
        if files.is_empty() {
            return true;
        }
        let names = files
            .iter()
            .take(6)
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let more = files.len().saturating_sub(6);
        let list = if more > 0 {
            format!("{names} and {more} more")
        } else {
            names
        };
        let question = if quitting {
            ask::Question::careful(
                "the merge results at the end",
                "Quit without saving the merge results?",
                format!("The merge results for {list} aren't saved. Quitting discards them."),
                ["Discard and Quit", "Cancel"],
            )
        } else {
            ask::Question::new(
                "the merge results of the workspace",
                "Close the merge?",
                format!("The merge results for {list} aren't saved. They are kept as a draft until Hex quits."),
                ["Dismiss", "Cancel"],
            )
        };
        if self.answer_to(question).is_some() {
            return true;
        }
        if self.vcs_has_active_merge() {
            self.vcs_show_merge();
        }
        self.sync_editor_visibility();
        false
    }

    /// Exit sequence shared by Quit, the title-bar close button and window close requests.
    ///
    /// The session (open tabs, dock layout, dirty-buffer backups) is captured while every
    /// document is still open, because closing all tabs below discards clean ones. If the user
    /// cancels, the session host is re-armed. After a confirmed close, backups of the tabs that
    /// were just saved or discarded are dropped so they are not "recovered" next launch.
    ///
    /// `false` also means that a question is up. After its answer Hex quits by itself.
    fn confirm_and_shutdown(&mut self) -> bool {
        self.from_the_beginning(|app| app.dispatch(AppAction::Quit), Self::confirm_and_shutdown_now)
    }

    fn confirm_and_shutdown_now(&mut self) -> bool {
        // Unsaved merge choices are asked about first: nothing below can keep them past exit.
        if !self.confirm_merge_choices_loss(true) {
            return false;
        }
        self.start_keep_note();
        self.unmount_active_editor();
        self.session_shutdown();
        // What was saved a moment ago isn't asked about.
        self.editor.finish_saves();
        self.saves_tick();
        self.unmount_active_editor();
        if !self.confirm_close_all_for_exit() || !self.confirm_engine_documents_for_exit() {
            self.session_state.shutting_down = false;
            return false;
        }
        // Every change was saved or thrown away on purpose, so no copy may come back next time.
        self.session_state.controller.backups_mut().drop_all();
        // Confirmed (or nothing at risk): nothing is written; every unsaved merge choice is dropped.
        self.vcs_teardown_merge();
        self.vcs_discard_all_merge_drafts();
        self.save_palette_recents();
        // Closing is settled. A Hex started from here on opens its own window, it is not handed to
        // this one. What takes a while ends in the background: the window goes as soon as this
        // returns and the app, when it is dropped, waits for the rest.
        self.single_instance = None;
        self.nav_shutdown();
        self.vcs.borrow().close();
        for end in self.tools.endings() {
            self.farewell.run("hex-close-server", end);
        }
        self.terminal_shutdown();
        // A game started by Play must not outlive the window that started it.
        self.engine_stop(false);
        self.agentic_shutdown();
        self.ai_edit_shutdown();
        self.files_shutdown();
        self.updates_before_exit();
        true
    }

    fn confirm_close_all_for_exit(&mut self) -> bool {
        if let Some(prompt) = self.with_editor(Editor::request_exit)
            && !self.resolve_dirty_prompt(prompt, |app| app.dispatch(AppAction::Quit))
        {
            return false;
        }
        self.with_editor(|ed| ed.close_all(false)).is_empty()
    }

    /// Notify Tools (LSP didSave, `tasks.hor` refresh), the session (drop crash-recovery backup)
    /// and extensions that `p` was written to disk.
    ///
    /// The text is the one that was saved, which a tab can have left behind when the disk was slow.
    fn after_path_saved(&mut self, p: &Path) {
        let found = self
            .editor
            .tabs()
            .iter()
            .find(|t| t.path() == Some(p) && !t.is_diff())
            .map(|t| (t.saved_text().to_owned(), t.name().to_owned()));
        let (text, name) = match found {
            Some((text, name)) => (Some(text), name),
            None => (None, String::new()),
        };
        self.dawn_on_saved(p, text.as_deref());
        self.agentic_file_saved(p, text.as_deref());
        self.terminal_file_saved(p);
        self.settings_files_saved(p, true);
        self.testing_file_saved(p);
        self.engine_script_saved(p, text.as_deref());
        // A running game goes on with the script as it was saved.
        if let Some(name) = self.engine_script_name(p) {
            let text = text.clone().or_else(|| std::fs::read_to_string(p).ok());
            if let Some(text) = text {
                self.engine_reload_script(&name, &text, false);
            }
        }
        self.tools_on_document_saved(p, text);
        self.session_on_document_saved(Some(p), &name);
        self.notify_extension_save(p);
    }

    /// What a save nobody asked for brings with it.
    fn after_quiet_save(&mut self, path: &Path) {
        let tab = self.editor.tabs().iter().find(|t| t.path() == Some(path) && !t.is_diff());
        let (text, name) = tab.map(|tab| (tab.saved_text().to_owned(), tab.name().to_owned())).unzip();
        self.agentic_file_saved(path, text.as_deref());
        self.tools.on_document_saved(path, text);
        self.session_on_document_saved(Some(path), name.as_deref().unwrap_or_default());
        self.settings_files_saved(path, false);
        self.tabs_dirty = true;
    }

    /// Every frame: what a save brings with it, once a disk that took its time has the file. Says when to look again.
    fn saves_tick(&mut self) -> Option<std::time::Duration> {
        for done in self.editor.take_written() {
            match done.result {
                Ok(()) if done.quiet => self.after_quiet_save(&done.path),
                Ok(()) => {
                    let untouched = |ed: &mut Editor| ed.tab_by_id(done.tab).is_some_and(|(_, tab)| !tab.is_dirty());
                    if self.with_editor(untouched) {
                        self.designer_mark_saved(&done.path);
                    }
                    self.after_path_saved(&done.path);
                    self.set_status(format!("Saved {}", done.path.display()), false);
                }
                Err(err) if done.quiet => self.set_status(format!("Auto Save failed: {err}"), true),
                Err(err) => self.set_status(format!("Save failed: {err}"), true),
            }
            self.tabs_dirty = true;
        }
        let scenes = self.engine_saves_tick();
        (scenes || self.editor.is_writing()).then_some(std::time::Duration::from_millis(30))
    }

    /// Like [`Self::after_path_saved`] for the active tab, also covering Save As (path moved)
    /// and the first save of an untitled buffer, using the identity captured before saving.
    fn after_active_saved(
        &mut self,
        before: Option<(Option<PathBuf>, String, bool)>,
        saved: &Path,
    ) {
        let (old_path, old_name, is_diff) = before.unwrap_or_default();
        if is_diff {
            return;
        }
        self.designer_mark_saved(saved);
        match old_path.as_deref() {
            Some(old) if old != saved => {
                self.tools_on_document_moved(old, saved);
                self.session_on_document_saved(Some(old), &old_name);
                self.session_on_file_opened(saved);
                self.vcs
                    .borrow_mut()
                    .set_open_file(Some(saved.to_path_buf()));
                self.refresh_welcome_recents();
            }
            None => {
                self.tools_on_document_opened(saved);
                if !old_name.is_empty() {
                    self.session_on_document_saved(None, &old_name);
                }
                self.session_on_file_opened(saved);
                self.vcs
                    .borrow_mut()
                    .set_open_file(Some(saved.to_path_buf()));
                self.refresh_welcome_recents();
            }
            Some(_) => {}
        }
        self.after_path_saved(saved);
    }

    fn save_active(&mut self, ask_path: bool) {
        self.save_active_with(ask_path, true);
    }

    /// Saves the text on screen just as it is.
    fn save_without_formatting(&mut self) {
        if self.multibuffer_is_active() || self.notebooks_is_active() {
            self.dispatch(AppAction::SaveActive);
        } else if !self.rooms_save() {
            self.save_active_with(false, false);
        }
    }

    /// `tidy` does to the text what the settings want done when it's saved.
    fn save_active_with(&mut self, ask_path: bool, tidy: bool) {
        if ask_path || self.editor.active_path().is_none() {
            let default_name = self
                .editor
                .active_tab()
                .map(|t| t.name().to_owned())
                .unwrap_or_else(|| "Untitled.txt".to_owned());
            let req = self.save_as_request(default_name);
            let tab = self.editor.active_tab().map(EditorTab::id);
            self.pick(&req, move |app, picked| {
                app.save_tab_as(tab, Path::new(&picked), tidy);
            });
        } else {
            let before = self.tab_identity(None);
            let outcome = self.with_editor(|ed| ed.save_active_aside(tidy));
            self.after_save_of_active(before, outcome);
        }
    }

    fn save_as_request(&self, name: String) -> FileDialogRequest {
        let folder = self.primary_root().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        FileDialogRequest::save("Save File As", folder, name)
    }

    /// Saves `tab`, which was in front when its new file was asked for, in that file. Whether it is there now.
    fn save_tab_as(&mut self, tab: Option<TabId>, target: &Path, tidy: bool) -> bool {
        if self.editor.active_tab().map(EditorTab::id) != tab {
            let Some((index, _)) = tab.and_then(|tab| self.editor.tab_by_id(tab)) else {
                self.set_status("Not saved: the tab was closed while the file dialog was open", true);
                return false;
            };
            self.select_tab(index);
        }
        let before = self.tab_identity(None);
        self.session_keep_copies();
        let outcome = self.with_editor(|ed| ed.save_active_as(target));
        let has_new_file = matches!(outcome, Ok(SaveOutcome::Saved(_)));
        let is_there = has_new_file || matches!(outcome, Ok(SaveOutcome::Unchanged(_)));
        self.after_save_of_active(before, outcome);
        if has_new_file && tidy {
            self.whole_file_after_save_as();
        }
        is_there
    }

    /// Says what became of the save of the tab in front.
    fn after_save_of_active(&mut self, before: Option<(Option<PathBuf>, String, bool)>, outcome: Result<SaveOutcome, EditorError>) {
        match outcome {
            Ok(SaveOutcome::Saved(p)) => {
                self.after_active_saved(before, &p);
                self.tabs_dirty = true;
                self.set_status(format!("Saved {}", p.display()), false);
            }
            Ok(SaveOutcome::Writing(p)) => self.set_status(saving_words(&p), false),
            Ok(SaveOutcome::Unchanged(p)) => {
                self.set_status(format!("No changes in {}", p.display()), false);
            }
            Ok(SaveOutcome::ReadOnly) => {
                let lost = self.editor.active_tab().is_some_and(EditorTab::bytes_lost);
                self.set_status(
                    if lost {
                        "Can't save: this view doesn't contain the original bytes of the binary file. Use Save As."
                    } else {
                        "The file is read-only"
                    },
                    true,
                );
            }
            Ok(SaveOutcome::NeedsPath) => {
                self.save_active(true);
            }
            Ok(SaveOutcome::ExternalConflict(_)) => {
                if let Some(id) = self.editor.active_tab().map(EditorTab::id) {
                    self.documents_ask_changed(documents::Changed::Tab(id));
                }
            }
            Err(err) => {
                self.set_status(format!("Save failed: {err}"), true);
            }
        }
        self.mount_active_editor();
    }

    /// Saves everything for something that needs the files themselves, as a build or a run does.
    fn save_all_now(&mut self) {
        self.save_all();
        self.session_keep_copies();
        self.editor.finish_saves();
        self.engine_finish_saves();
        self.saves_tick();
        self.mount_active_editor();
    }

    fn save_all(&mut self) {
        let results = self.with_editor(|ed| ed.save_all_aside());
        // An editor of the engine looks at its file before it writes. What a tab has for the same file has to be there by then.
        if results.iter().any(|(_, result)| matches!(result, Ok(SaveOutcome::Writing(path)) if self.engine_edits(path))) {
            self.editor.finish_saves();
        }
        let mut saved = 0usize;
        let mut writing = 0usize;
        let mut failed = 0usize;
        match self.engine_save_all() {
            Some((done, pending)) => {
                saved += done;
                writing += pending;
            }
            None => failed += 1,
        }
        match self.notebooks_save_unsaved() {
            Some(true) => saved += 1,
            Some(false) => failed += 1,
            None => {}
        }
        for (id, res) in results {
            match res {
                Ok(SaveOutcome::Saved(p)) => {
                    self.after_path_saved(&p);
                    saved += 1;
                }
                Ok(SaveOutcome::Writing(_)) => writing += 1,
                Ok(SaveOutcome::ExternalConflict(_)) => {
                    failed += 1;
                    self.documents_ask_changed(documents::Changed::Tab(id));
                }
                Ok(_) => {}
                Err(_) => failed += 1,
            }
        }
        // Mount only after the per-file hooks, which read live document text from the editor.
        self.mount_active_editor();
        self.tabs_dirty = true;
        if failed > 0 {
            self.set_status(format!("{} saved, {failed} failed", counted(saved, "file")), true);
        } else if writing > 0 {
            self.set_status(format!("Saving {}, waiting for the disk", counted(writing, "file")), false);
        } else if saved == 0 {
            self.set_status("No unsaved changes", false);
        } else {
            self.set_status(format!("Saved {}", counted(saved, "file")), false);
        }
    }

    fn revert_active(&mut self) {
        let res = self.with_editor(|ed| ed.revert_active());
        self.mount_active_editor();
        match res {
            Ok(true) => {
                self.tabs_dirty = true;
                self.set_status("Reverted the file from disk", false);
            }
            Ok(false) => {
                self.set_status("Can't revert: the file was never saved", true);
            }
            Err(err) => {
                self.set_status(format!("Can't revert: {err}"), true);
            }
        }
    }

    /// Execute an `AppAction` immediately.
    pub fn dispatch(&mut self, action: AppAction) {
        if self.mode_covers_workbench() && commands::changes_the_code(&action) {
            self.set_status("No code was changed: the editor isn't visible", false);
            return;
        }
        // The keys go by the window they are pressed in, and this one has no tabs.
        let of_the_tabs = matches!(action, AppAction::CloseActiveTab | AppAction::NextTab | AppAction::PrevTab);
        if self.engine_state.windows.at_work && (of_the_tabs || commands::changes_the_code(&action)) {
            self.set_status("No code was changed: the keyboard focus is in the Engine window", false);
            return;
        }
        self.table_keep_typing();
        if self.nav_dispatch(&action) {
            return;
        }
        match action {
            AppAction::NewFile => self.new_untitled_file(),
            AppAction::OpenFile(path) => self.open_file_to_stay(path, None),
            AppAction::OpenFileAt { path, line, column } => self.open_file_to_stay(path, Some((line, column))),
            AppAction::OpenBeside { path, at } => self.open_file_beside(path, at),
            AppAction::PreviewFile { path, at } => self.preview_file(path, at),
            AppAction::OpenFileDialog => {
                let start = self
                    .primary_root()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let req = FileDialogRequest::open("Open File", start);
                self.pick(&req, |app, picked| app.open_file_at(PathBuf::from(picked), None, None));
            }
            AppAction::OpenFolder(path) => {
                self.open_folder(path);
            }
            AppAction::OpenFolderInNewWindow(path) => self.window_open_another(Some(&path)),
            AppAction::OpenFolderDialog => {
                let start = self
                    .primary_root()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let req = FileDialogRequest::folder("Open Folder", start);
                self.pick(&req, |app, picked| {
                    app.open_folder(PathBuf::from(picked));
                });
            }
            AppAction::SaveActive => {
                if self.vcs_merge_visible() {
                    self.vcs_run_command("vcs.merge.save");
                } else if self.rooms_save() {
                } else if self.multibuffer_is_active() {
                    self.multibuffer_save_all();
                } else if self.notebooks_is_active() {
                    self.notebooks_save();
                } else if !self.whole_file_before_save() {
                    self.save_active(false);
                }
            }
            AppAction::SaveActiveAs => {
                if self.notebooks_is_active() {
                    self.notebooks_save_as();
                } else {
                    self.save_active(true);
                }
            }
            AppAction::SaveAll => {
                if !self.whole_file_before_save_all() {
                    self.save_all();
                }
            }
            AppAction::RevertActive => self.revert_active(),
            AppAction::CloseActiveTab => self.close_active_tab(),
            AppAction::CloseTab(idx) => self.close_tab(idx),
            AppAction::SelectTab(idx) => self.select_tab(idx),
            AppAction::MoveTab(from, to) => self.move_tab(from, to),
            AppAction::NextTab => {
                if self.with_editor(|ed| ed.next_tab()) {
                    self.after_tab_change();
                }
            }
            AppAction::PrevTab => {
                if self.with_editor(|ed| ed.prev_tab()) {
                    self.after_tab_change();
                }
            }
            AppAction::RefreshWorkspace => {
                self.workspace_refresh();
                self.nav_invalidate_index();
            }
            AppAction::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                self.dock
                    .set_tool_panel_visible(SIDEBAR_ID, self.sidebar_visible);
                self.sync_sidebar_visibility();
                self.layout_dirty = true;
                self.ui.request_redraw();
            }
            AppAction::ShowSidebarView(SidebarView::Settings) => {
                self.subwindows_open_settings(SettingsPanelTab::Preferences);
            }
            AppAction::ShowSidebarView(view) => {
                if self.sidebar_shows(view) && self.keyboard_pane().as_deref() == Some(SIDEBAR_ID) {
                    self.dispatch(AppAction::ToggleSidebar);
                    return;
                }
                self.reveal_sidebar_view(view);
                if view == SidebarView::Search {
                    // Its box is ready to type in, as with Ctrl+Shift+F.
                    self.nav_show_search(false);
                } else {
                    let page = match view {
                        SidebarView::Explorer => self.explorer_panel,
                        SidebarView::SourceControl => self.vcs_panel,
                        SidebarView::Tools => self.debug_panel,
                        _ => None,
                    };
                    self.sidebar_take_keyboard(page);
                }
            }
            AppAction::RevealSidebarView(view) => self.reveal_sidebar_view(view),
            // The terminal workspace is that panel, with the whole window for it.
            AppAction::ToggleBottomPanel if self.dusk_active() => {}
            AppAction::ToggleBottomPanel => {
                self.bottom_visible = self.dock.toggle_bottom_panel();
                self.sync_bottom_visibility();
                self.layout_dirty = true;
                if self.bottom_visible {
                    self.bottom_take_keyboard();
                }
            }
            AppAction::ToggleMaximizedPanel => self.toggle_maximized_panel(),
            AppAction::ToggleOrFocusTerminal => {
                self.ensure_bottom_mounted();
                self.terminal_toggle_or_focus();
            }
            AppAction::ShowBottomTab(tab) => {
                self.ensure_bottom_mounted();
                if tab == BottomTab::Terminal && self.terminal_open_empty_tab() {
                    return;
                }
                self.reveal_bottom_tab(tab);
                self.bottom_take_keyboard();
            }
            AppAction::RevealBottomTab(tab) => self.reveal_bottom_tab(tab),
            // Lists to choose from and Find/Replace in Files are handled by `nav_dispatch` before this match.
            AppAction::ToggleCommandPalette
            | AppAction::OpenQuickOpen
            | AppAction::GoToAll
            | AppAction::OpenGoToSymbol
            | AppAction::OpenGoToLine
            | AppAction::OpenFindInFiles
            | AppAction::ReplaceInFiles => {}
            AppAction::OpenSettings => {
                self.subwindows_open_settings(SettingsPanelTab::Preferences);
            }
            AppAction::ZoomIn => {
                let zoom = self.with_editor(|ed| {
                    ed.zoom_in();
                    ed.zoom()
                });
                self.mount_active_editor();
                self.preferences_on_zoom_changed();
                self.set_status(format!("Zoom: {:.0}%", zoom * 100.0), false);
            }
            AppAction::ZoomOut => {
                let zoom = self.with_editor(|ed| {
                    ed.zoom_out();
                    ed.zoom()
                });
                self.mount_active_editor();
                self.preferences_on_zoom_changed();
                self.set_status(format!("Zoom: {:.0}%", zoom * 100.0), false);
            }
            AppAction::ZoomReset => {
                self.with_editor(|ed| ed.zoom_reset());
                self.mount_active_editor();
                self.preferences_on_zoom_changed();
                self.set_status("Zoom: 100%", false);
            }
            AppAction::Undo if self.vcs_merge_visible() => drop(self.vcs_run_command("vcs.merge.undo")),
            AppAction::Redo if self.vcs_merge_visible() => drop(self.vcs_run_command("vcs.merge.redo")),
            AppAction::Undo => {
                if self.with_editor(|ed| ed.undo()) {
                    self.tabs_dirty = true;
                }
                self.mount_active_editor();
            }
            AppAction::Redo => {
                if self.with_editor(|ed| ed.redo()) {
                    self.tabs_dirty = true;
                }
                self.mount_active_editor();
            }
            AppAction::FindInFile if self.vcs_takes_find() => {}
            AppAction::FindInFile => {
                self.with_editor(|ed| {
                    if let Some(widget) = ed.active_widget_mut() {
                        widget.open_find(false);
                    }
                });
                self.mount_active_editor();
                self.focus_center();
            }
            AppAction::ReplaceInFile => {
                self.with_editor(|ed| {
                    if let Some(widget) = ed.active_widget_mut() {
                        widget.open_find(true);
                    }
                });
                self.mount_active_editor();
                self.focus_center();
            }
            AppAction::GoToLine(line) => {
                self.with_editor(|ed| ed.go_to_line(line));
                self.mount_active_editor();
                self.previews_reveal_source();
                self.focus_center();
            }
            AppAction::FormatActive => self.tools_format_active(),
            AppAction::TriggerCompletion => self.tools_trigger_completion(),
            AppAction::GoToDefinition => {
                self.card_place_caret();
                if !self.vcs_compare_file_of_commit() {
                    self.tools_go_to_definition();
                }
            }
            AppAction::FindReferences => {
                self.card_place_caret();
                self.tools_find_references();
            }
            AppAction::NewTerminal => self.terminal_new_tab(None),
            AppAction::RefreshVcs => {
                self.dawn_leave_focus_modes();
                self.sidebar_view = SidebarView::SourceControl;
                self.sidebar_visible = true;
                self.dock.set_tool_panel_visible(SIDEBAR_ID, true);
                self.vcs_attach(self.workspace_folders());
                self.sync_sidebar_visibility();
                self.layout_dirty = true;
            }
            AppAction::RunCommand(cmd) => {
                // `Alt+F5` is Next Change in a diff and Reverse Continue (rewind) while debugging.
                let cmd = if cmd == "diff.next_change"
                    && !self.editor.active_tab().is_some_and(|t| t.is_diff())
                    && (self.tools.debug.is_stopped() || self.tools.debug.is_running())
                {
                    "debug.reverse_continue".to_owned()
                } else {
                    cmd
                };
                self.dawn_note_command(&cmd);
                if cmd == crate::search::OPEN_MULTIBUFFER_COMMAND {
                    let request = self
                        .search_panel
                        .and_then(|id| {
                            self.with_sidebar_ui(|ui| {
                                ui.get::<SearchPanel>(id)
                                    .and_then(|p| p.state().multibuffer_request())
                            })
                        })
                        .flatten();
                    match request {
                        Some((title, matches)) => self.multibuffer_open_search(&title, &matches),
                        None => self.set_status("No search results to open", true),
                    }
                    return;
                }
                if cmd == "agentic.toggle" {
                    let to = if self.agentic_is_active() {
                        "shell.mode.dawn"
                    } else {
                        "shell.mode.agentic"
                    };
                    self.shell_run_mode_command(to);
                    return;
                }
                if cmd.starts_with("agents.") && self.agentic_handle_command(&cmd) {
                    if self.agentic_is_active() {
                        self.shell_run_mode_command("shell.mode.agentic");
                    }
                    return;
                }
                if self.shell_run_command(&cmd)
                    || self.shell_run_mode_command(&cmd)
                    || self.preferences_run_appearance_command(&cmd)
                {
                    return;
                }
                if let Some(found) = self.commands.iter().find(|c| c.id == cmd).cloned() {
                    if matches!(&found.action, AppAction::RunCommand(inner) if inner == &cmd) {
                        if !self.run_host_command(&cmd) {
                            self.set_status(
                                format!("{}: not available here", found.label),
                                false,
                            );
                        }
                    } else {
                        self.dispatch(found.action);
                    }
                } else if self.dispatch_extension_command(&cmd) {
                    // handled by the extensions host (`ext:` and `ext-view:` namespaces)
                } else if !self.run_host_command(&cmd) {
                    self.set_status(format!("Unknown command: {cmd}"), true);
                }
            }
            AppAction::UndoWorkspaceEdit => self.tools_undo_workspace_edit(),
            AppAction::AnswerServer { question, answer } => self.tools_answer(question, answer),
            AppAction::AnswerAgent { question, answer } => self.agent_tools_answer(question, answer),
            AppAction::StatusMessage { text, is_error } => self.set_status(text, is_error),
            AppAction::Quit => {
                if self.confirm_and_shutdown() {
                    self.should_quit = true;
                }
            }
        }
    }

    /// Commands owned by the app host itself (not the shared catalog). Returns `true` when
    /// handled, so callers never double-dispatch or report an unknown command.
    fn run_host_command(&mut self, cmd: &str) -> bool {
        if cmd == "modules.list" {
            let summary = crate::modules::ModuleId::ALL
                .into_iter()
                .map(|id| {
                    let on = if self.module_enabled(id) { "on" } else { "off" };
                    let missing = if self.modules.is_missing(id) { "(not installed)" } else { "" };
                    format!("{}:{on}{missing}", id.id())
                })
                .collect::<Vec<_>>()
                .join(", ");
            self.set_status(format!("Modules: {summary}"), false);
            return true;
        }
        if self.subwindows_run_command(cmd) {
            return true;
        }
        if self.help_run_command(cmd) || self.new_project_run_command(cmd) || self.extensions_own_run_command(cmd) || self.project_page_command(cmd) {
            return true;
        }
        if cmd == "explorer.quicklook" {
            self.workspace_toggle_quicklook();
            return true;
        }
        if self.intelligence_handle_command(cmd) || self.rooms_run_command(cmd) {
            return true;
        }
        if self.dusk_run_command(cmd)
            || self.testing_run_command(cmd)
            || self.engine_run_command(cmd)
        {
            return true;
        }
        if self.shell_run_mode_command(cmd)
            || self.preferences_run_appearance_command(cmd)
            || self.agentic_handle_command(cmd)
            || self.ai_edit_handle_command(cmd)
            || self.multibuffer_run_command(cmd)
            || self.notebooks_run_command(cmd)
            || self.table_run_command(cmd)
            || self.database_run_command(cmd)
        {
            return true;
        }
        if self.vscode_import_run_command(cmd) || self.snippets_run_command(cmd) {
            return true;
        }
        if self.dawn_run_command(cmd) {
            return true;
        }
        if self.tools_handle_command(cmd) {
            // An explicit Run/Build command may start the prepared task; nothing else does.
            if Tools::normalize_command_id(cmd) == "tasks.run_build_task" {
                self.terminal_run_pending_task();
            }
            return true;
        }
        match cmd {
            "tasks.terminate" => {
                self.terminal_cancel_tasks();
                return true;
            }
            "extensions.manager" => {
                self.toggle_extensions_manager();
                return true;
            }
            "terminal.split" => {
                self.terminal_split(horizon_terminal::split_tree::SplitOrientation::Horizontal);
                return true;
            }
            "terminal.new_with_profile" => {
                self.terminal_choose_shell();
                return true;
            }
            _ if cmd.starts_with("terminal.new_with_profile:") => {
                self.terminal_new_tab(cmd.split_once(':').map(|(_, shell)| shell.to_owned()));
                return true;
            }
            "hex.lightness" => {
                self.guidance_toggle_card();
                return true;
            }
            "errors.fix_it" => {
                self.guidance_fix_at_caret();
                return true;
            }
            "errors.toggle_explanations" => {
                self.guidance_toggle_explain(false);
                return true;
            }
            "errors.toggle_raw_first" => {
                self.guidance_toggle_explain(true);
                return true;
            }
            "view.toggle_tab_moves_focus" => {
                let leaves = self.with_editor(|ed| ed.toggle_tab_moves_focus());
                self.set_status(
                    if leaves {
                        "Tab moves the focus"
                    } else {
                        "Tab indents"
                    },
                    false,
                );
                return true;
            }
            "vcs.toggle_blame" => {
                self.vcs_toggle_blame();
                return true;
            }
            "vcs.close_merge" => {
                self.vcs_close_merge();
                return true;
            }
            _ => {}
        }
        if self.documents_run_command(cmd)
            || self.previews_run_command(cmd)
            || self.designer_run_command(cmd)
            || self.vcs_run_command(cmd)
            || self.terminal_run_command(cmd)
        {
            return true;
        }
        let loc = self.active_location();
        let routed = self.tools.dispatch_command(cmd, loc.as_ref());
        if routed.is_empty() {
            return false;
        }
        self.queue.extend(routed);
        true
    }

    fn sync_sidebar_visibility(&mut self) {
        if !self.sidebar_visible {
            // Keep the selected child visible in the dock's closing viewport.
            self.leave_hidden_pane();
            self.shell_sync_dock_panels();
            return;
        }
        let view = self.sidebar_view;
        self.ensure_sidebar_page_mounted(view);
        let (exp, srch, vcs, dbg) = (
            self.sections_page(),
            self.search_panel,
            self.vcs_panel,
            self.debug_panel,
        );
        self.with_sidebar_ui(|pane_ui| {
            if let Some(w) = exp {
                pane_ui.set_visible(w, view == SidebarView::Explorer);
            }
            if let Some(w) = srch {
                pane_ui.set_visible(w, view == SidebarView::Search);
            }
            if let Some(w) = vcs {
                pane_ui.set_visible(w, view == SidebarView::SourceControl);
            }
            if let Some(w) = dbg {
                pane_ui.set_visible(w, view == SidebarView::Tools);
            }
        });
        self.testing_sync_sidebar_visibility();
        self.shell_sync_dock_panels();
    }

    /// Dusk gives the terminal the row of the bottom pane's tab strip: the strip goes and the
    /// panels (and the debug widgets of Tools) move up to the pane's top edge.
    fn sync_bottom_tab_strip(&mut self) {
        let hidden = self.dusk_hides_bottom_tabs();
        if hidden == self.bottom_tabs_hidden {
            return;
        }
        self.bottom_tabs_hidden = hidden;
        let ids = self.tools_state.panel_ids;
        let panels = [self.terminal_panel, self.problems_panel, ids.console, ids.values]
            .map(|panel| (panel, 0.0))
            .into_iter()
            .chain([(self.output_panel, OUTPUT_TOP), (ids.channels, CHANNELS_TOP)]);
        let strip = self.bottom_tabs;
        let buttons = [self.bottom_collapse, self.bottom_maximize];
        let top = if hidden { 0.0 } else { TAB_STRIP_H };
        self.with_bottom_ui(|pane_ui| {
            if let Some(strip) = strip {
                pane_ui.set_visible(strip, !hidden);
            }
            for button in buttons.into_iter().flatten() {
                pane_ui.set_visible(button, !hidden);
            }
            for (panel, below) in panels {
                if let Some(style) = panel.and_then(|panel| pane_ui.style_mut(panel)) {
                    style.margin.top = top + below;
                }
            }
        });
        self.layout_dirty = true;
    }

    fn sync_bottom_visibility(&mut self) {
        if !self.bottom_visible {
            // The host clips the existing tab contents until the panel has closed.
            self.leave_hidden_pane();
            self.shell_sync_dock_panels();
            return;
        }
        self.ensure_bottom_mounted();
        self.bottom_show_page(self.bottom_tab);
        self.shell_sync_dock_panels();
    }

    /// Keeps editor slot, tab bar, welcome view, extensions manager and contributed view
    /// consistent (owned by the extensions host).
    fn sync_editor_visibility(&mut self) {
        self.sync_extensions_visibility();
    }

    fn sync_editor_tabs(&mut self) {
        // The tab under the pointer stays the one it is until the button is up.
        let host = self.workbench_host.and_then(|id| self.ui.get::<DockWorkbenchHost>(id));
        if host.is_some_and(DockWorkbenchHost::holds_a_tab) {
            return;
        }
        let mut summaries = self.with_editor(|ed| {
            ed.keep_changed_tabs();
            ed.tab_summaries()
        });
        for tab in &mut summaries {
            // The text of a merge isn't that of the tab.
            tab.dirty |= self.vcs_merge_is_of(tab.id) && self.vcs_merge_has_dot();
        }
        let unsaved = summaries.iter().filter(|tab| tab.dirty).map(|tab| tab.id);
        self.documents_state.shown_unsaved = unsaved.collect();
        self.documents_state.shown_deleted = self.editor.deleted_tabs().collect();
        // Picture tabs show the preview's name; resolved before the Ui is borrowed.
        let summaries: Vec<_> = summaries
            .into_iter()
            .map(|mut s| {
                if let Some(name) = self.previews_tab_name(s.id) {
                    s.name = name;
                }
                s
            })
            .collect();
        let item = |s: &crate::editor::TabSummary| {
            let mut label = s.name.clone();
            if s.external_change == Some(ExternalChangeKind::Deleted) {
                label.push_str(" (deleted)");
            }
            TabItem::new(format!("tab-{}", s.id.0), label)
                .with_icon(s.name.clone())
                .with_note(s.note)
                .with_unsaved(s.dirty)
                .with_closable(!s.pinned)
                .with_slanted(s.preview)
        };
        let rows = [0, 1].map(|group| {
            let tabs: Vec<_> = self.editor.tabs_of_group(group).into_iter().map(|place| &summaries[place]).collect();
            let mut strip = TabStrip::new(tabs.iter().map(|tab| item(tab)).collect::<Vec<TabItem<String>>>());
            let shown = self.editor.shown_in_group(group);
            if let Some(at) = tabs.iter().position(|tab| Some(tab.id) == shown) {
                strip.set_active(at);
            }
            (tabs.iter().map(|tab| tab.id).collect(), strip)
        });
        let [(first, left), (second, right)] = rows;
        self.documents_state.rows = [first, second];
        if let Some(wb) = self.workbench_host.and_then(|id| self.ui.get_mut::<DockWorkbenchHost>(id)) {
            wb.set_tabs_of(0, TabStripView::new(left));
            wb.set_tabs_of(1, TabStripView::new(right));
        }
        self.tabs_dirty = false;
        self.status_cache = None;
    }

    fn sync_status_bar(&mut self) {
        if self.dusk_sync_status() {
            self.status_cache = None;
            return;
        }
        // Fast live probe when a regular code tab is mounted: skips `tab.summary(0)` and
        // `format!` allocations on steady/mouse-move frames.
        let zoom_percent = (self.settings.borrow().code_zoom * 100.0).round() as u32;
        let document_fields = self.status_shows_document_fields();
        if !self.vcs_merge_visible()
            && let Some(tab_id) = self.mounted_tab
            && self
                .editor
                .active_tab()
                .is_some_and(|t| t.id() == tab_id && !t.is_diff())
        {
            let (slot_id, known) = (self.editor_slot, self.selected_chars);
            let live = self
                .read_center_ui(|center_ui| {
                    let w = slot_id.and_then(|id| center_ui.get::<CodeEditor>(id))?;
                    let pos = w.caret_position();
                    Some((
                        pos.line + 1,
                        w.document().grapheme_column(pos) + 1,
                        SelectedChars::of(known, tab_id, w),
                    ))
                })
                .flatten();
            if let Some((ln, col, selected)) = live {
                self.selected_chars = selected;
                let sel = selected.map_or(0, |s| s.count);
                let key = (
                    Some(tab_id),
                    ln,
                    col,
                    sel,
                    self.status.errors,
                    self.status.warnings,
                    self.checked().word(),
                    zoom_percent,
                    document_fields,
                );
                if self.status_cache == Some(key)
                    && self.shown_status[2] == self.status.message
                    && self.previews_status_override().is_none()
                {
                    return;
                }
                self.status_cache = Some(key);
            }
        } else {
            self.status_cache = None;
        }

        let workspace_text = self
            .primary_root()
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "No Folder".to_string());

        let branch_text = {
            let base = self.vcs_branch_label();
            let ci = self.vcs_ci_status_item();
            let raw = if ci.is_empty() {
                base
            } else if base.is_empty() {
                ci
            } else {
                format!("{base}  {ci}")
            };
            raw
        };

        // Read active editor status straight from the mounted slot (never swap_tab_widget every frame).
        let (line, column, language, raw_enc, line_ending, selection_chars) = match self.mounted_tab
        {
            Some(tab_id)
                if self
                    .editor
                    .active_tab()
                    .is_some_and(|t| t.id() == tab_id && !t.is_diff()) =>
            {
                let (slot_id, known) = (self.editor_slot, self.selected_chars);
                let live = self
                    .read_center_ui(|center_ui| {
                        let w = slot_id.and_then(|id| center_ui.get::<CodeEditor>(id))?;
                        let pos = w.caret_position();
                        let selected = SelectedChars::of(known, tab_id, w);
                        Some((
                            pos.line + 1,
                            w.document().grapheme_column(pos) + 1,
                            selected.map_or(0, |s| s.count),
                        ))
                    })
                    .flatten();
                let (ln, col, sel) = live.unwrap_or((1, 1, 0));
                if let Some(tab) = self.editor.active_tab() {
                    let s = tab.summary(0);
                    (
                        ln,
                        col,
                        s.language_label,
                        s.encoding_label,
                        s.line_ending_label,
                        sel,
                    )
                } else {
                    (ln, col, "Plain Text".to_owned(), "UTF-8", "LF", sel)
                }
            }
            _ => {
                let (ed_status, line_ending) = self.with_editor(|ed| {
                    let status = ed.status_info();
                    let eol = ed
                        .active_tab()
                        .map(|t| t.summary(0).line_ending_label)
                        .unwrap_or("LF");
                    (status, eol)
                });
                let sel = if self.editor.has_selection() {
                    self.with_editor(|ed| ed.selected_text().chars().count())
                } else {
                    0
                };
                let raw_enc = ed_status.encoding.trim().to_owned();
                let enc: &'static str = if raw_enc.contains("UTF-16 LE") {
                    "UTF-16 LE"
                } else if raw_enc.contains("UTF-16 BE") {
                    "UTF-16 BE"
                } else if raw_enc.contains("UTF-8 BOM") {
                    "UTF-8 BOM"
                } else {
                    "UTF-8"
                };
                (
                    ed_status.line,
                    ed_status.column,
                    ed_status.language,
                    enc,
                    line_ending,
                    sel,
                )
            }
        };

        // The tab of a merge has no text of its own, it is that of the result.
        let merging = self.vcs_merge_visible().then(|| self.vcs_look_at_merge(|view| (view.line_and_column(), view.format()))).flatten();
        let (line, column) = merging.map_or((line, column), |(place, _)| place);
        let (language, raw_enc, line_ending) = match merging.and_then(|(_, format)| format) {
            Some((spoken, encoding, ending)) => (spoken.to_owned(), encoding, ending),
            None => (language, raw_enc, line_ending),
        };
        let cursor_text = format!("Line {line}, column {column}");
        let encoding_text = format!("{raw_enc}, {line_ending}");
        let (diag_text, _) = self.status_problems();
        let (cursor_text, language_text) = match self.previews_status_override() {
            Some((cursor, lang)) => (cursor, lang.to_owned()),
            None => (cursor_text, self.tools_language_text(language)),
        };

        // No line, language or encoding with no document, or where no document is on show.
        let (cursor_text, language_text, encoding_text) = if document_fields {
            (cursor_text, language_text, encoding_text)
        } else {
            (String::new(), String::new(), String::new())
        };

        let values = [
            workspace_text,
            branch_text,
            self.status.message.clone(),
            cursor_text,
            language_text,
            encoding_text,
            diag_text,
        ];
        let slots = [
            self.status_slots.workspace,
            self.status_slots.branch,
            self.status_slots.message,
            self.status_slots.cursor,
            self.status_slots.language,
            self.status_slots.encoding,
            self.status_slots.diagnostics,
        ];

        for (i, (slot, next)) in slots.into_iter().zip(values.into_iter()).enumerate() {
            if self.shown_status[i] != next {
                if let Some(bar) = self
                    .status_bar
                    .and_then(|id| self.ui.get_mut::<StatusBar>(id))
                {
                    bar.set_text(slot, &next);
                }
                self.shown_status[i] = next;
            }
        }

        // What the surface in front of the user says.
        let surface = if !document_fields {
            shell::SurfaceStatus::None
        } else {
            let zoom_percent = (self.settings.borrow().code_zoom * 100.0).round() as u32;
            shell::SurfaceStatus::Code {
                selection_chars,
                zoom_percent,
            }
        };
        self.shell_set_surface_status(surface);
    }

    fn fit_layout(&mut self, viewport: Rect) {
        let size = viewport.size();
        if size.x <= 0.0 || size.y <= 0.0 {
            return;
        }
        let changed = self.layout_dirty || (size - self.last_viewport).length_squared() >= 0.25;
        if changed {
            self.last_viewport = size;
            self.layout_dirty = false;

            // The Aero frame insets the content on every side; plain frames are one top bar
            // (mark, menus, title, mode pills and window buttons share its row).
            let frame = self.shell_frame_insets();
            let top_y = frame.top;
            let strip_h = self.chrome_strip_height();
            let body_h = (size.y - top_y - STATUS_BAR_H - frame.bottom - strip_h).max(100.0);
            // Stage Focus Mode and full-window modes (Agentic, Dusk, Engine) hide Dawn's Activity Bar rail.
            let agents_on = self.agentic_is_active();
            let dusk_on = self.dusk_covers_workbench();
            let engine_on = self.engine_covers_workbench();
            let mode_on = agents_on || dusk_on || engine_on;
            let rail_hidden = self.dawn_rail_hidden() || mode_on;
            let rail_w = if rail_hidden {
                0.0
            } else {
                self.dusk_rail_width()
            };
            if let Some(bar) = self.activity_bar {
                self.ui.set_visible(bar, !rail_hidden);
            }

            // The rail ends at the status bar, whether the strip of the closed panel is beside it or not.
            let rail_h = body_h + strip_h;
            if let Some(style) = self.activity_bar.and_then(|id| self.ui.style_mut(id)) {
                style.position = vec2(frame.left, top_y);
                style.size = vec2(ACTIVITY_BAR_W, rail_h);
            }

            // Ensure a full-body ground layer paints behind Dawn, Engine, Agentic, and Dusk.
            self.chrome_layout_body_ground(size, frame.left, top_y, frame.right, frame.bottom);

            let body_rect = Rect::new(
                frame.left + rail_w,
                top_y,
                (size.x - frame.left - frame.right - rail_w).max(160.0),
                body_h,
            );
            if self.dock.set_reference_size(body_rect.width, size.y) {
                self.shell_sync_dock_panels();
            }
            if let Some(wb) = self.workbench_host {
                self.ui.set_visible(wb, !mode_on);
                if let Some(style) = self.ui.style_mut(wb) {
                    style.position = body_rect.min();
                    style.size = body_rect.size();
                }
            }

            // Full-window modes take the entire body rect in place of Dawn's workbench.
            if agents_on {
                let view = self.agentic_mount();
                self.ui.set_visible(view, true);
                self.ui.set_style(
                    view,
                    Style {
                        anchor: Origin::TopLeft,
                        pivot: Some(Origin::TopLeft),
                        position: body_rect.min(),
                        size: body_rect.size(),
                        ..Default::default()
                    },
                );
            } else if let Some(view) = self.agentic_state_widget() {
                self.ui.set_visible(view, false);
            }
            if engine_on {
                let view = self.engine_mount();
                self.ui.set_visible(view, true);
                self.engine_layout(body_rect);
            } else if let Some(view) = self.engine_state_widget() {
                self.ui.set_visible(view, false);
            }
            if dusk_on {
                self.dusk_layout(body_rect);
            }
            if mode_on {
                self.welcome.set_visible(&mut self.ui, false);
            }

            self.workspace_quicklook_layout(viewport);
            self.vcs_rebase_layout(viewport);
            self.chrome_layout(size, frame.left + rail_w, frame.bottom);
        }

        self.sync_bottom_tab_strip();
        // Closing the panel ends it too.
        self.dress_maximized_panel();

        // Keep WelcomeView aligned to DockWorkbenchHost's arranged center body rect; hide it
        // unconditionally while a full-window mode (Agentic, Dusk, Engine) covers the workbench.
        if let Some(wb_id) = self.workbench_host {
            let ((tab_rect, center_body), foot) = self
                .ui
                .get::<DockWorkbenchHost>(wb_id)
                .map(|wb| (wb.center_rects(), wb.center_foot_rect()))
                .unwrap_or_default();
            let mode_on = self.mode_covers_workbench();
            self.debug_layout_time(if mode_on { Rect::ZERO } else { foot });
            if mode_on {
                self.welcome.set_visible(&mut self.ui, false);
            } else {
                self.chrome_layout_welcome(center_body);
            }
            if mode_on {
                self.outline_layout_crumbs(Rect::ZERO);
            } else {
                self.outline_layout_crumbs(center_body);
            }
            self.chrome_layout_bars(size, tab_rect);
        }
    }

    fn drain_ui_actions(&mut self, c: &mut SceneContext<'_>) {
        let emitted: Vec<(WidgetId, Action)> = self.ui.drain_actions().collect();
        for (widget, action) in emitted {
            // Hover / completion / code-action / rename popups (intelligence-owned)
            if self.intelligence_handle_ui_action(widget, &action) || self.stop_handle_ui_action(widget, &action) {
                continue;
            }
            if self.ai_edit_handle_ui_action(widget, &action) {
                continue;
            }

            // Terminal prompt overlay (shell picker, rename, confirmations)
            if self.terminal_handle_ui_action(widget, &action) {
                continue;
            }

            if self.start_handle_action(widget) {
                continue;
            }

            // Title bar window actions
            if self.title_bar == Some(widget) {
                if let Action::Custom(name) = &action {
                    match name.as_str() {
                        window_action::DRAG => c.commands.drag_window(),
                        window_action::MINIMIZE => c.commands.set_minimized(true),
                        window_action::MAXIMIZE => c.commands.set_maximized(true),
                        window_action::RESTORE => c.commands.set_maximized(false),
                        window_action::CLOSE => {
                            if self.confirm_and_shutdown() {
                                c.commands.exit();
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
            }

            // The Hex mark and the card it opens
            if self.live_edit_handle_ui_action(widget, &action) {
                continue;
            }
            if self.guidance_handle_ui_action(widget, &action) {
                continue;
            }

            // Menu bar command actions
            if self.shell_route_menu_action(widget, &action) {
                continue;
            }

            // Top bar mode pills, panel strip and toast
            if self.chrome_handle_action(widget, &action) {
                continue;
            }
            // Engine workspace controls, Quick Look overlay, VCS rebase dialog
            if self.engine_handle_action(widget, &action)
                || self.workspace_handle_quicklook_action(widget, &action)
                || self.vcs_handle_rebase_action(widget, &action)
                || self.ask_answered(widget, &action)
                || self.vcs_question_answered(widget, &action)
                || self.vcs_offer_answered(widget, &action)
            {
                continue;
            }
            // The Test Explorer's widgets
            if self.testing_handle_ui_action(widget, &action) {
                continue;
            }
            // Breadcrumbs, the Dawn pickers and the Quick Note
            if self.outline_handle_action(widget, &action)
                || self.extension_dialog_action(widget, &action)
                || self.dawn_handle_ui_action(widget, &action)
            {
                continue;
            }

            if self.activity_bar == Some(widget) {
                if let Action::Selected(entry) = action {
                    match crate::theme::ACTIVITY_ENTRIES[entry].view {
                        Some(view) if self.sidebar_shows(view) => self.queue.push(AppAction::ToggleSidebar),
                        Some(view) => self.queue.push(AppAction::ShowSidebarView(view)),
                        None if self.testing_sidebar_active() => self.queue.push(AppAction::ToggleSidebar),
                        None => self.testing_show_explorer(),
                    }
                }
                continue;
            }

            // DockWorkbenchHost actions
            if self.workbench_host == Some(widget) {
                let handled = if let Some(wb) = self.ui.get::<DockWorkbenchHost>(widget) {
                    self.dock.handle_host_action(&action, &wb.dock_host)
                } else {
                    false
                };
                if handled {
                    continue;
                }
            }

            // The list for everything
            if self.nav_handle_ui_action(widget, &action) {
                continue;
            }
        }

        // Tab strip + nested-Ui actions from DockWorkbenchHost, delivered once with the origin
        // Ui and the widget id inside that Ui.
        let Some(wb_id) = self.workbench_host else {
            return;
        };
        let (tabs_done, routed) = self
            .ui
            .get_mut::<DockWorkbenchHost>(wb_id)
            .map(|wb| (wb.drain_tab_events(), wb.drain_routed_actions()))
            .unwrap_or_default();

        for (group, done) in tabs_done {
            self.documents_hear_tabs(group, done);
        }

        let btabs = self.bottom_tabs;
        let bcollapse = self.bottom_collapse;
        let bmaximize = self.bottom_maximize;
        let btools = self.bottom_tools;
        let term_id = self.terminal_panel;
        let mut bottom_routed = Vec::new();
        let mut terminal_raw: Vec<String> = Vec::new();
        for RoutedAction {
            origin,
            widget,
            action,
        } in routed
        {
            match origin {
                ActionOrigin::Pane(pane) if pane == BOTTOM_ID => {
                    if btabs == Some(widget) {
                        if let Action::Selected(idx) = action {
                            if let Some(word) = chrome::STRIP.get(idx) {
                                bottom_routed.push(word.action());
                            }
                            // Tests are in the side bar, so the panel goes on showing the page it has.
                            self.session_select_bottom_tab(self.bottom_tab);
                        }
                    } else if bcollapse == Some(widget) && matches!(action, Action::Pressed) {
                        bottom_routed.push(AppAction::ToggleBottomPanel);
                    } else if bmaximize == Some(widget) && matches!(action, Action::Pressed) {
                        bottom_routed.push(AppAction::ToggleMaximizedPanel);
                    } else if btools == Some(widget) {
                        if let Action::Custom(tool) = action {
                            self.terminal_press_tool(&tool);
                        }
                    } else if term_id == Some(widget) {
                        if let Action::Custom(raw) = action {
                            if raw.starts_with("terminal.") {
                                terminal_raw.push(raw);
                            }
                        }
                    } else {
                        self.logs_handle_action(widget, &action);
                    }
                }
                ActionOrigin::Pane(pane) if pane == SIDEBAR_ID => {
                    if self.outline_handle_pane_action(widget, &action) || self.sections_handle_action(widget, &action) {
                        continue;
                    }
                    // Source control / graph / merge widgets emit `vcs:*` custom actions.
                    if let Action::Custom(raw) = &action {
                        if self.vcs_handle_custom_action(raw) {
                            continue;
                        }
                    }
                }
                ActionOrigin::Pane(_) => {}
                ActionOrigin::Center => {
                    // The merge editor lives in the center Ui.
                    let _ = self.followed_handle_center_action(&action)
                        || self.guidance_handle_center_action(widget, &action)
                        || self.previews_handle_center_action(widget, &action)
                        || self.table_handle_center_action(widget, &action)
                        || self.database_handle_center_action(widget, &action)
                        || self.vcs_handle_center_action(widget, &action);
                }
            }
        }
        self.queue.extend(bottom_routed);
        if !terminal_raw.is_empty() {
            self.terminal_handle_actions(terminal_raw);
        }
    }

    fn poll_background_modules(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        // An idle window draws no frames, so finished git work has to wake it to be shown.
        if !self.vcs.borrow().has_wake_callback() {
            if let Some(wake) = c.resources.get::<horizon::WakeHandle>().cloned() {
                crate::answers::set_window(move || wake.wake());
            }
            self.vcs
                .borrow()
                .set_wake_callback(std::sync::Arc::new(crate::answers::wake));
        }

        // A language server answers and a breakpoint is reached while nobody touches the window.
        if self.tools.debug.waker().is_none() {
            self.tools.lsp.set_woken(crate::answers::wake);
            self.tools.debug.set_woken(crate::answers::wake);
        }

        // 0. Dock host events & actions
        if let Some(wb_id) = self.workbench_host {
            if let Some(wb) = self.ui.get::<DockWorkbenchHost>(wb_id) {
                let before = (
                    self.dock.is_tool_panel_visible(SIDEBAR_ID),
                    self.dock.is_tool_panel_visible(BOTTOM_ID),
                );
                self.dock.poll_host_events(&wb.dock_host);
                let after = (
                    self.dock.is_tool_panel_visible(SIDEBAR_ID),
                    self.dock.is_tool_panel_visible(BOTTOM_ID),
                );
                // The host closed or opened a panel itself (its close button, a drag collapse):
                // mirror it, never toggle it.
                if before.0 != after.0 {
                    self.sidebar_visible = after.0;
                    self.layout_dirty = true;
                }
                if before.1 != after.1 {
                    self.bottom_visible = after.1;
                    self.layout_dirty = true;
                }
            }
        }

        // 1. Explorer actions, open requests and file-system events (unsaved-buffer guard,
        //    external rename/delete handling, Tools/Search refresh)
        timed("the files of the project", "follow", || self.workspace_poll_tick());

        // 2. SearchPanel background results & click actions (navigation-owned)
        timed("the search", "show what it found", || self.nav_poll_search(dt));

        // 3. SourceControl background Git worker: notices, real editor diffs, merge sessions,
        //    commit/stash previews, blame
        timed("Git", "show what it answered", || self.vcs_poll(dt));
        if self.workspace_push_git_status() {
            c.commands.request_redraw_after(std::time::Duration::ZERO);
        }

        // Typed text goes to whoever follows the buffer, ahead of anything that asks about it.
        timed("what was typed", "pass on", || self.documents_follow_typing());

        // 4. Tools: LSP/DAP polling, gutter + execution line, clipboard flush, Debug/Problems/Output
        //    panels (each drained exactly once per frame)
        timed("language servers and debuggers", "follow", || self.tools_poll(c));
        timed("help for the code", "show", || self.intelligence_poll());

        // Settings panel events are drained exactly once per frame by `preferences_tick`
        // (in `update`); terminal events by `terminal_poll`.
    }
}

/// Does it, and the log names it when the window had to wait long for it.
pub(crate) fn timed<R>(what: &'static str, doing: &'static str, work: impl FnOnce() -> R) -> R {
    let _slow = SlowRender::scope(what, doing);
    work()
}

impl HexApp {
    /// Whether a panel at the side or at the bottom is still on its way.
    fn panes_move(&self) -> bool {
        let host = self.workbench_host.filter(|id| self.ui.is_visible(*id));
        host.and_then(|id| self.ui.get::<DockWorkbenchHost>(id)).is_some_and(|host| host.dock_host.any_pane_animating())
    }

    fn frame(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        let frame_started = Instant::now();
        // Regaining window focus rescans expanded folders and project files at once.
        let focused = c.input.focused;
        let focus_changed = focused != self.window_focused;
        // Asked before anybody looks for answers, so that one which comes meanwhile wakes the window again.
        if crate::answers::take_news() || focus_changed || !c.input.events().is_empty() {
            self.stirred_at = frame_started;
        }
        if focused && !self.window_focused {
            timed("the project after a while in the background", "look at", || self.workspace_on_window_focus());
            // Somebody may have installed a language server meanwhile.
            crate::tools::places::look_again();
            // Files changed while the window was away are looked at at once.
            self.external_poll = 1.5;
        }
        self.window_focused = focused;
        self.workspace_take_disk_news(focused);
        if focus_changed {
            self.preferences_on_focus_changed(focused);
        }

        // What the system says of light and dark, motion and transparency is asked about once a second.
        self.appearance_poll += dt;
        if self.appearance_poll >= 1.0 {
            self.appearance_poll = 0.0;
            self.preferences_follow_system(&PlatformAppearance::preferences());
            let dark = PlatformAppearance::ui_appearance().dark;
            if self
                .system_dark
                .replace(dark)
                .is_some_and(|prev| prev != dark)
            {
                self.preferences_on_system_appearance(dark);
            }
        }

        if self.poll_file_drop(c.input.mouse) {
            c.commands.request_redraw();
        }

        self.palette = (self.nav_picker_open() || self.dawn_picker_open()).then_some(());
        // Copies and macro keys are read before the editor handles the frame's keys.
        timed("the keys for macros", "read", || self.dawn_pre_update(c.input));
        let walking = self.nav_walk_tabs_keys(c.input);
        let escape_taken = !walking && c.input.pressed(Key::Escape) && {
            // The window in front first; the chain below covers what it does not know.
            if let Some(taken) = self.escape_front_window() {
                taken
            } else if self.tools_close_cards_escape()
                || self.ai_edit_escape()
            {
                true
            } else if self.workspace_quicklook_visible() {
                self.workspace_quicklook_close();
                true
            } else {
                false
            }
        };
        let is_plain = c.input.modifiers == Default::default();
        let tab_taken = !walking && is_plain && c.input.pressed(Key::Tab) && self.extensions_take_tab();
        if !walking && !escape_taken && !tab_taken && !self.dusk_handle_input(c.input) {
            timed("a shortcut", "do", || self.shell_poll_shortcuts(c.input));
        }

        self.mount_active_editor();
        if let Some(host) = self.workbench_host.and_then(|id| self.ui.get::<DockWorkbenchHost>(id)) {
            host.note_escape(c.input.pressed(Key::Escape));
        }
        c.commands.set_interface_scale(self.interface_scale);
        self.fit_layout(c.viewport);
        // The editor takes `Ctrl+Z` and `Ctrl+Y` itself: the spot it changes still glows.
        if c.input.modifiers.primary() && (c.input.pressed(Key::Z) || c.input.pressed(Key::Y)) {
            self.nav_arm_landing(&AppAction::Undo);
        }
        self.forget_press(c.input);
        self.shell_drag_engine_out(c.input);
        if self.startup_frames >= 2 && self.module_enabled(crate::modules::ModuleId::Hidl) {
            let _slow = SlowRender::scope("the page of the project", "follow");
            self.project_page_tick();
        }
        {
            let _slow = SlowRender::scope("the interface of Hex", "take what was pressed");
            c.update_ui(&mut self.ui, dt);
        }
        {
            let _slow = SlowRender::scope("the actions of Hex", "do");
            self.drain_ui_actions(c);
        }
        self.shell_leave_closed_menu();
        self.live_edit_frame(c.input);
        if self.engine_state.out.is_none() {
            self.engine_color_tick();
            self.engine_kind_tick();
        }
        if c.input.scroll.y != 0.0 || c.input.gestures().magnify() != 0.0 {
            self.preferences_take_wheel_zoom();
        }
        self.startup_frames = self.startup_frames.saturating_add(1);
        let after_first_frame = self.startup_frames >= 2;
        if after_first_frame && !self.deferred_startup_done {
            self.deferred_startup_done = true;
            for action in std::mem::take(&mut self.ask_once_shown) {
                self.queue.push(action);
            }
            self.announce_restored_tools();
            timed("the modules", "look for", || self.modules.discover());
            self.show_modules();
            if self.dawn_core_mounted && !self.extensions_started {
                self.extensions_started = true;
                self.extensions_startup();
            }
        }
        timed("the window of the Engine", "follow", || self.windows_update());
        if after_first_frame && self.module_enabled(crate::modules::ModuleId::Hidl) {
            let _slow = SlowRender::scope("the HIDL project", "follow");
            self.engine_publish_tick();
        }
        timed("a new project", "follow", || self.new_project_tick());
        timed("a question", "follow", || self.ask_tick());
        timed("the value under the pointer", "show", || self.data_tip_poll());
        timed("the settings", "follow", || self.preferences_tick(dt));
        if after_first_frame {
            self.sync_modules_from_settings();
        }
        timed("what works in the background", "ask", || self.poll_background_modules(c, dt));
        if self.bottom_mounted && self.terminal_panel.is_some() {
            timed("the terminal", "follow", || self.terminal_poll(c));
            self.terminal_show_tools();
        }
        self.terminal_next_prompt();
        for text in self
            .extensions_take_clipboard()
            .into_iter()
            .chain(self.previews_take_clipboard())
            .chain(self.designer_take_clipboard())
        {
            c.commands.copy_text(text);
        }
        timed("the tests", "follow", || self.testing_poll(dt));
        if after_first_frame {
            timed("the tools of agents", "answer", || self.agent_tools_poll());
        }
        let dusk_only = self.dusk_active();
        if after_first_frame && (!dusk_only || self.agentic_is_ending()) {
            timed("the agents", "follow", || self.agentic_poll(c));
        }
        if after_first_frame && !dusk_only && self.module_enabled(crate::modules::ModuleId::LocalAi)
        {
            timed("a change by an agent", "follow", || self.ai_edit_poll());
        }
        if !dusk_only {
            timed("the page of results", "follow", || self.multibuffer_poll(dt));
        }
        if after_first_frame
            && !dusk_only
            && self.module_enabled(crate::modules::ModuleId::Notebooks)
        {
            timed("the notebooks", "follow", || self.notebooks_poll(dt));
            self.table_tick();
        }
        if !dusk_only {
            self.vcs_merge_tick();
            timed("the databases", "follow", || self.database_tick());
        }
        if after_first_frame
            && !dusk_only
            && (self.module_enabled(crate::modules::ModuleId::Engine) || self.engine_has_child())
        {
            self.engine_take_dropped(c.input.mouse);
            timed("the Engine", "follow", || self.engine_tick());
        }
        if after_first_frame && !dusk_only {
            timed("the extensions", "follow", || self.tick_extensions());
        }
        self.resolve_pending_merge_save();

        let pending: Vec<AppAction> = self.queue.drain().collect();
        for action in pending {
            let command = match &action {
                AppAction::RunCommand(id) if SlowRender::is_on() => Some(format!("the command {id}")),
                _ => None,
            };
            let started = SlowRender::start();
            self.dusk_dispatch(action);
            SlowRender::stop(started, command.as_deref().unwrap_or("what was asked for"), "do");
        }
        // Picker overlays opened by the queue above are laid out and focused after dispatch.
        timed("a list to choose from", "follow", || self.nav_tick(dt));

        if self.should_quit {
            // Session and Tools were already shut down by `confirm_and_shutdown`.
            c.exit();
            return;
        }

        // The disk is asked about the open files every 1.5 s (and on regaining focus), never every
        // frame: a window drag runs at the display rate.
        self.external_poll += dt;
        let due = self.external_poll >= 1.5;
        let external = if due {
            self.external_poll = 0.0;
            timed("the open files on the disk", "look at", || self.with_editor(Editor::poll_external_changes))
        } else {
            Vec::new()
        };
        if !external.is_empty() {
            self.tabs_dirty = true;
            self.documents_handle_external(external);
        }
        if due && !self.editor.deleted_tabs().eq(self.documents_state.shown_deleted.iter().copied()) {
            // The poll only names what is new, and a file can also come back.
            self.tabs_dirty = true;
        }

        if self.diagnostics_dirty || self.problems_due.is_some_and(|at| self.now_ms() >= at) {
            timed("the problems", "sort", || self.sync_diagnostics());
        }
        self.sync_checked();
        if self.tabs_dirty {
            timed("the tools of the new tabs", "tell of them", || self.documents_tell_of_new_tabs());
            timed("the tabs", "show", || self.sync_editor_tabs());
        }
        timed("the status bar", "fill", || self.sync_status_bar());
        self.rooms_answer();
        timed("what is between the lines", "lay out", || self.rooms_sync());
        timed("the menus", "follow", || self.shell_frame(dt, c.input.mouse));
        if self.module_enabled(crate::modules::ModuleId::Dusk) {
            timed("the terminal workspace", "follow", || self.dusk_tick(dt));
        }
        // Paste, a comparison or a snippet: ask the desktop for the clipboard, the text comes back
        // through `desktop_event`.
        let (asks, copied) = (self.shell_take_clipboard_requests(), self.shell_take_copied_html());
        if let Some(queue) = c.resources.get::<DesktopCommandQueue>() {
            (0..asks).for_each(|_| queue.request_clipboard_text());
            if let Some((html, text)) = copied {
                queue.copy_html(html, text);
            }
        }
        timed("the title", "write", || self.sync_title());
        timed("the frame of the window", "follow", || self.chrome_sync_window(c, dt));
        timed("the bars of the window", "follow", || self.chrome_tick(c, dt));
        {
            let desktop = c.resources.get::<DesktopCommandQueue>();
            self.single_instance_tick(desktop);
        }
        // Outline, breadcrumbs and the Dawn workflows read the editor while it is unmounted.
        let slow = SlowRender::scope("the open files", "follow");
        timed("the outline", "read", || self.outline_tick(dt));
        timed("the parts of the side bar", "follow", || self.sections_tick());
        timed("the tools of the editor", "follow", || self.dawn_tick(dt, c.input));
        self.mount_active_editor();
        self.fit_layout(c.viewport);
        // Copies of unsaved text and session saves; unmounts the editor only when one is due.
        if let Some(wait) = self.session_tick() {
            c.commands.request_redraw_after(wait);
        }
        let start = self.session_state.controller.start_tick(self.now_ms());
        if let Some(wait) = start {
            c.commands.request_redraw_after(std::time::Duration::from_millis(wait));
        }
        if let Some(wait) = self.updates_tick(start.is_none()) {
            c.commands.request_redraw_after(wait);
        }
        if let Some(wait) = self.saves_tick() {
            c.commands.request_redraw_after(wait);
        }
        timed("the start screen", "follow", || self.start_tick());
        let size = vec2(c.viewport.width, c.viewport.height);
        if self.engine_is_in_code_window()
            && let Some(wait) = self.start_watch_scene(c, size)
        {
            c.commands.request_redraw_after(wait);
        }
        self.mount_active_editor();
        // Split-view / diff shortcuts (Ctrl+\, Alt+Left/Right, Ctrl+Shift+T) last, on settled state.
        timed("the groups of tabs", "follow", || self.documents_tick(c.input));
        drop(slow);
        timed("the first steps", "follow", || self.guidance_tick(dt));
        self.help_frame(c.resources.get::<horizon::graphics::Card>(), c.scale_factor * self.interface_scale);
        if after_first_frame && !dusk_only && self.module_enabled(crate::modules::ModuleId::Photos)
        {
            timed("the previews", "follow", || self.previews_tick(dt));
        }
        if after_first_frame
            && !dusk_only
            && self.module_enabled(crate::modules::ModuleId::Designer)
        {
            timed("the designer", "follow", || self.designer_tick());
        }
        // A file opened in this frame is painted in it, in the code font.
        timed("the font of the code", "give out", || self.preferences_sync_center_face());
        // Everything after `update_ui` can still change the picture: the mode fade, the pill, a
        // dialog that opens. `update_ui` told the host about the frames it needs before that, and
        // painting clears the flag, so without asking here an animation stops half way until the
        // mouse moves. The ticks above only touch the Ui when something changed, so an idle window
        // still sleeps.
        if self.panes_move() || self.help_waits() || self.ui.needs_redraw() {
            c.request_redraw();
        }
        self.quiet_bottom_tabs();
        self.workspace_tell_disk();
        if let Some(wait) = crate::answers::comes_back_in(self.stirred_at.elapsed()) {
            c.commands.request_redraw_after(wait);
        }
        if let Some(wait) = self.waits() {
            c.commands.request_redraw_after(wait);
        }
        if let Some(after) = self.engine_poll_delay() {
            let after = after.min(self.tools_game_delay());
            c.commands.request_redraw_after(after);
        }
        if let Some(wait) = self.vcs_state.fetches_in {
            c.commands.request_redraw_after(wait);
        }
        if let Some(wait) = self.whole_file_due() {
            c.commands.request_redraw_after(wait.max(std::time::Duration::from_millis(1)));
        }
        if let Some(wait) = self.convert_all_due() {
            c.commands.request_redraw_after(wait);
        }
        if let Some(after) = self.checked_asks_again() {
            c.commands.request_redraw_after(after);
        }
        // Nothing else wakes a window that rests for these three.
        let sends = self.tools.lsp.sends_at_ms();
        let message = self.shell_message_ends_ms();
        if let Some(at) = sends.into_iter().chain(self.problems_due).chain(message).min() {
            let wait = at.saturating_sub(self.now_ms()).max(1);
            c.commands
                .request_redraw_after(std::time::Duration::from_millis(wait));
        }
        if let Some(due) = self.extensions.next_due() {
            let wait = due.saturating_duration_since(std::time::Instant::now());
            c.commands.request_redraw_after(wait.max(std::time::Duration::from_millis(1)));
        }
        self.guidance_frame(frame_started.elapsed().as_secs_f32() * 1000.0);
    }
}

impl Drop for HexApp {
    /// A game must not outlive the window either when Hex or a test fails and nothing is closed.
    fn drop(&mut self) {
        // Only a crash or a kill leaves the note that this start didn't get done.
        if !std::thread::panicking() {
            self.session_state.controller.start_is_done();
            self.updates.hex_ends();
        }
        self.engine_stop(false);
    }
}

impl Scene for HexApp {
    fn desktop_event(&mut self, _c: &mut SceneContext<'_>, event: &horizon::desktop::DesktopEvent) {
        if let horizon::desktop::DesktopEvent::ClipboardText(text) = event {
            self.shell_clipboard_text(text.as_deref().unwrap_or_default());
        }
    }

    fn initialize(&mut self, c: &mut SceneContext<'_>) {
        self.build_ui();
        self.fit_layout(c.viewport);
        self.dock_animations_ready = true;
    }

    fn update(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        // A key takes effect before the ones typed after it are handed on.
        let box_open = self.nav_picker_open()
            || self.dawn_picker_open()
            || self.shell_tab_menu_open()
            || self.intelligence_prompt_open();
        let list_due = self.nav_list_due();
        let Some(own) = self.typed_ahead.frame(c.input, box_open, list_due) else {
            self.frame(c, dt);
            return;
        };
        if self.typed_ahead.waits_long() {
            self.nav_say_it_searches();
        }
        self.frame(
            &mut SceneContext {
                world: &mut *c.world,
                resources: &mut *c.resources,
                input: &own,
                commands: &mut *c.commands,
                viewport: c.viewport,
                scale_factor: c.scale_factor,
                time: c.time,
                runtime: c.runtime,
                suspended: c.suspended,
                can_return: c.can_return,
            },
            dt,
        );
        if !self.typed_ahead.is_empty() {
            c.commands.request_redraw();
        }
    }

    fn draw(&mut self, c: &mut SceneContext<'_>, f: &mut Frame) {
        f.clear_color = if self.theme.backdrop_translucent() {
            horizon_core::Color::rgba(0.0, 0.0, 0.0, 0.0)
        } else {
            self.ui.theme.window()
        };
        timed("the interface of Hex", "draw", || f.draw_ui(&mut self.ui));
        let _slow = SlowRender::scope("the scene in Hex", "draw");
        let timed = self.engine_draw_3d(c.resources.get(), f);
        // Each step of a frame ends before the next one starts while it is timed, so it is only on while somebody reads the times.
        if c.resources.get::<Pipeline3D>().is_some_and(|pipeline| pipeline.time_steps) != timed {
            c.resources.insert(Pipeline3D { time_steps: timed, ..Pipeline3D::default() });
        }
    }

    /// As when another Hex hands over what it was started with.
    fn files_opened(&mut self, c: &mut SceneContext<'_>, paths: Vec<PathBuf>) {
        let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.is_dir());
        if let Some(folder) = folders.into_iter().next()
            && self.workspace_open_if_changed(folder)
        {
            self.reveal_explorer_sidebar();
        }
        for file in files.into_iter().filter(|file| file.exists()) {
            self.queue.push(AppAction::OpenFile(file));
        }
        c.commands.request_redraw();
    }

    fn file_hovered(&mut self, c: &mut SceneContext<'_>, path: Option<PathBuf>) {
        self.files_held(path);
        c.commands.request_redraw();
    }

    fn file_dropped(&mut self, c: &mut SceneContext<'_>, path: PathBuf) {
        self.file_let_go(c.input.mouse, path);
        c.commands.request_redraw();
    }

    fn close_requested(&mut self, _c: &mut SceneContext<'_>) -> bool {
        self.confirm_and_shutdown()
    }
}

/// Palette commands implemented by the app host (extensions manager and Git inline blame).
fn host_commands() -> Vec<CommandDescriptor> {
    let make = |id: &'static str, label: &'static str, category: &'static str| CommandDescriptor {
        id,
        label,
        category,
        shortcut: "",
        action: AppAction::RunCommand(id.to_owned()),
    };
    vec![
        CommandDescriptor {
            id: "extensions.manager",
            label: "Extensions: Manage Extensions",
            category: "Extensions",
            // C# `View/sides` Extensions
            shortcut: "Ctrl+Shift+X",
            action: AppAction::RunCommand("extensions.manager".to_owned()),
        },
        CommandDescriptor {
            id: "preferences.color_theme",
            label: "Preferences: Color Theme...",
            category: "Preferences",
            shortcut: "Ctrl+K Ctrl+T",
            action: AppAction::RunCommand("preferences.color_theme".to_owned()),
        },
        CommandDescriptor {
            id: "view.toggle_tab_moves_focus",
            label: "View: Toggle Tab Key Moves Focus",
            category: "View",
            shortcut: "Ctrl+M",
            action: AppAction::RunCommand("view.toggle_tab_moves_focus".to_owned()),
        },
        CommandDescriptor {
            id: "file.copy_path",
            label: "File: Copy Path",
            category: "File",
            shortcut: "Shift+Alt+C",
            action: AppAction::RunCommand("file.copy_path".to_owned()),
        },
        CommandDescriptor {
            shortcut: "Ctrl+K Ctrl+Shift+C",
            ..make("file.copy_relative_path", "File: Copy Relative Path", "File")
        },
        CommandDescriptor {
            shortcut: "Shift+Alt+R",
            ..make("file.reveal", "File: Reveal in File Explorer", "File")
        },
        make(
            "preferences.look",
            "Preferences: Appearance Preset...",
            "Preferences",
        ),
        make(
            "settings.appearance",
            "Preferences: Appearance Settings",
            "Preferences",
        ),
        make("help.hidl", "Help: HIDL Reference", "Help"),
        make(help::LOOK_UP, "Help: Look Up Symbol at Cursor", "Help"),
        make("help.release_notes", "Help: Release Notes", "Help"),
        make("help.check_updates", "Help: Check for Updates", "Help"),
        make("help.modules", "Help: Modules and Updates...", "Help"),
        make("help.about", "Help: About Hex", "Help"),
        make("vcs.toggle_blame", "Git: Toggle Inline Blame", "Git"),
        make("hex.lightness", "Help: Performance Overview", "Help"),
        make("errors.fix_it", "Errors: Quick Fix", "Errors"),
        make(
            "errors.toggle_explanations",
            "Errors: Toggle Plain Explanations",
            "Errors",
        ),
        make(
            "errors.toggle_raw_first",
            "Errors: Show Compiler Message First",
            "Errors",
        ),
        make(
            "hidl.toggle_heatmap",
            "HIDL: Toggle Line Execution Counts",
            "HIDL",
        ),
        make("terminal.split", "Terminal: Split Terminal", "Terminal"),
        make(
            "terminal.new_with_profile",
            "Terminal: New Terminal with Profile...",
            "Terminal",
        ),
        make("modules.list", "Modules: Show Status", "Hex"),
    ]
    .into_iter()
    .chain(
        vcs::VCS_MERGE_COMMANDS
            .iter()
            .map(|&(id, title, category)| make(id, title, category)),
    )
    .chain(terminal::TERMINAL_COMMANDS.iter().map(|&(id, title)| make(id, title, "Terminal")))
    .collect()
}

/// By which the answer is remembered that a tab is saved before it closes.
fn save_key(tab: TabId) -> String {
    format!("save the tab {tab:?}")
}

/// Said when a save goes on behind the window.
fn saving_words(path: &Path) -> String {
    format!("Saving {}, waiting for the disk", path.display())
}
