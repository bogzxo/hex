//! Configuration, typed host events, localized status labels, and status snapshots
//! for Hex's integrated terminal dock.

use horizon_terminal::intellisense::help::DEFAULT_TOOLS;
use horizon_terminal::problems::links::TerminalLink;
use horizon_terminal::settings::{NameSet, TerminalSettings};

use super::tab::TerminalTabId;
use super::tasks::TerminalProblem;

/// How the terminal bell is surfaced to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TerminalBellMode {
    #[default]
    Flash,
    Sound,
    None,
}

impl TerminalBellMode {
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "sound" => Self::Sound,
            "none" | "off" => Self::None,
            _ => Self::Flash,
        }
    }
}

/// Where a new terminal starts by default (mirrors `settings.hor` `start_in`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TerminalStartIn {
    #[default]
    Workspace,
    File,
}

impl TerminalStartIn {
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        if value.eq_ignore_ascii_case("file") {
            Self::File
        } else {
            Self::Workspace
        }
    }
}

/// Localized strings used by the terminal pane, ended bar, find bar, and status bar
/// (mirrors C# `HexTerminalStatus.Words`).
#[derive(Clone, Debug)]
pub struct TerminalStatusTexts {
    pub exited: String,
    pub exited_code_prefix: String,
    pub restart_hint: String,
    pub return_live: String,
    pub return_live_tip: String,
    pub task_ended_prefix: String,
    pub empty_hint: String,
    pub new_tab_label: String,
    pub split_label: String,
    pub clear_label: String,
    pub close_label: String,
    pub find_label: String,
    pub zoom_label: String,
}

impl Default for TerminalStatusTexts {
    fn default() -> Self {
        Self {
            exited: "Exited".to_owned(),
            exited_code_prefix: "Exited with code".to_owned(),
            restart_hint: "Press Enter to restart".to_owned(),
            return_live: "Return to live".to_owned(),
            return_live_tip: "Scroll back to the bottom of the terminal".to_owned(),
            task_ended_prefix: "Task exited with code".to_owned(),
            empty_hint: "No open terminals".to_owned(),
            new_tab_label: "+".to_owned(),
            split_label: "Split".to_owned(),
            clear_label: "Clear".to_owned(),
            close_label: "×".to_owned(),
            find_label: "Find".to_owned(),
            zoom_label: "Zoom".to_owned(),
        }
    }
}

impl TerminalStatusTexts {
    #[must_use]
    pub fn format_exit(&self, code: i32) -> String {
        if code == 0 {
            self.exited.clone()
        } else {
            format!("{} {code}", self.exited_code_prefix)
        }
    }

    #[must_use]
    pub fn format_task_ended(&self, code: i32) -> String {
        format!("{} {code}", self.task_ended_prefix)
    }
}

/// Host options controlling Hex's integrated terminal dock.
///
/// Defaults are cheap and safe: no shell launches automatically, OSC 52 clipboard writes
/// are refused, and disk reads are deferred until the host explicitly requests them.
#[derive(Clone, Debug)]
pub struct TerminalOptions {
    pub start_in: TerminalStartIn,
    pub default_profile: Option<String>,
    pub scrollback: usize,
    pub minimap: bool,
    pub animations: bool,
    pub cursor_glide: f32,
    pub font_size: f32,
    pub with_wsl: bool,
    pub close_on_exit: bool,
    pub history_enabled: bool,
    pub history_limit: usize,
    pub restore_sessions: bool,
    pub shell_integration: bool,
    pub allow_clipboard_write: bool,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub multi_line_paste_warning: bool,
    pub bell: TerminalBellMode,
    pub ligatures: bool,
    pub split_ligatures_at_cursor: bool,
    pub smart_blocks: bool,
    /// The line typed at a prompt is coloured, except in the profiles named after it.
    pub highlight_line: bool,
    pub plain_profiles: NameSet,
    /// The word being typed is completed, and those after the named programs too.
    pub completion: bool,
    pub completion_tools: NameSet,
    pub highlight_output: bool,
    /// When `false` (default during port/headless use), opening a tab creates a real emulator
    /// pane without spawning an OS shell until the host explicitly calls `start_shell_in_tab`.
    pub spawn_on_open: bool,
    pub initial_cols: usize,
    pub initial_rows: usize,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            start_in: TerminalStartIn::Workspace,
            default_profile: None,
            scrollback: 5000,
            minimap: true,
            animations: true,
            cursor_glide: 0.036,
            font_size: 13.5,
            with_wsl: cfg!(windows),
            close_on_exit: true,
            history_enabled: true,
            history_limit: 1000,
            restore_sessions: true,
            shell_integration: true,
            allow_clipboard_write: false,
            copy_on_select: false,
            right_click_paste: false,
            multi_line_paste_warning: true,
            bell: TerminalBellMode::Flash,
            ligatures: true,
            split_ligatures_at_cursor: true,
            smart_blocks: true,
            highlight_line: true,
            plain_profiles: NameSet::new(),
            completion: true,
            completion_tools: NameSet::from_names(DEFAULT_TOOLS),
            highlight_output: false,
            spawn_on_open: false,
            initial_cols: 80,
            initial_rows: 24,
        }
    }
}

impl TerminalOptions {
    /// Updates options from Horizon's shared [`TerminalSettings`].
    pub fn apply_settings(&mut self, settings: &TerminalSettings) {
        self.start_in = TerminalStartIn::from_setting(&settings.start_in);
        self.default_profile = (!settings.profile.is_empty()).then(|| settings.profile.clone());
        self.scrollback = settings.scrollback.max(0) as usize;
        self.minimap = settings.minimap;
        self.animations = settings.animations;
        self.cursor_glide = if settings.animations {
            settings.cursor_glide.max(0.0)
        } else {
            0.0
        };
        self.with_wsl = settings.wsl;
        self.close_on_exit = settings.close_on_exit;
        self.history_enabled = settings.history;
        self.history_limit = settings.history_size.max(10) as usize;
        self.restore_sessions = settings.restore_sessions;
        self.shell_integration = settings.shell_integration;
        self.allow_clipboard_write = settings.clipboard_write;
        self.copy_on_select = settings.copy_on_select;
        self.right_click_paste = settings.right_click_paste;
        self.multi_line_paste_warning = settings.multi_line_paste_warning;
        self.bell = TerminalBellMode::from_setting(&settings.bell);
        self.highlight_line = settings.highlight_line;
        self.plain_profiles.clone_from(&settings.plain_profiles);
        self.completion = settings.completion;
        self.completion_tools.clone_from(&settings.completion_tools);
        self.highlight_output = settings.highlight_output;
    }
}

/// Typed events emitted by [`crate::terminal::Terminal`] for the Hex app/bridge to handle.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalEvent {
    /// A new problem was parsed from terminal output (e.g. rustc, dotnet, gcc, python, hidl).
    Problem(TerminalProblem),
    /// A terminal cleared its problems (e.g. user cleared or shell requested).
    ProblemsCleared,
    /// A watched task completed with an exit code and captured output text.
    TaskFinished {
        tab: TerminalTabId,
        key: Option<String>,
        code: i32,
        output: String,
    },
    /// A tab was closed and its transports/PTYs were torn down.
    TabClosed { tab: TerminalTabId },
    /// Tabs or split layout changed and the workspace session should be saved.
    SessionDirty,
    /// A non-file hyperlink was primary-clicked (OSC 8 or URL).
    LinkRequested { target: String },
    /// A resolved workspace file link was primary-clicked.
    FileLinkRequested(TerminalLink),
    /// A shell sent an OSC 1717 host request (e.g. `dawn;inline;...`).
    HostRequest { tab: TerminalTabId, payload: String },
    /// A smart-block header button requested a host action (`rerun` / `ask_agent_to_fix`).
    BlockAction { tab: TerminalTabId, action: String },
    /// The user asked to see the first error of a failed command (0-based line and column).
    BlockOpen {
        path: String,
        line: usize,
        column: usize,
    },
    /// A tab rang the bell.
    Bell { tab: TerminalTabId },
    /// The active tab's title changed.
    TitleChanged { tab: TerminalTabId, title: String },
    /// Text should be placed on the system clipboard.
    ClipboardWrite(String),
    /// A transient message for the host status bar or notification toast.
    StatusMessage { text: String, error: bool },
    /// The user or a terminal command asked to open the command palette.
    PaletteRequested,
    /// The user or a terminal command asked to open terminal settings.
    SettingsRequested,
    /// The user asked to rename a tab.
    RenameRequested { tab: TerminalTabId, current: String },
    /// The user pressed a Hex shell-toggle shortcut while the terminal had focus.
    CommandTriggered { name: String },
    /// A transport/PTY error occurred in a tab.
    TransportError { tab: TerminalTabId, message: String },
    /// A pane requested a restart after exiting (pressed Enter on ended bar).
    RestartRequested { tab: TerminalTabId },
    /// A right click wants the text of the clipboard ([`crate::terminal::Terminal::paste_or_ask`]).
    PasteRequested { tab: TerminalTabId },
    /// Somebody has to say whether these lines are pasted, which the shell would run at once.
    PasteOfLines { tab: TerminalTabId, text: String },
    /// A terminal command asked for bigger or smaller text by `steps` (0 resets).
    ZoomRequested { steps: f32 },
    /// The user right-clicked a tab, which is in front now, or a pane, which has the keyboard now.
    /// `at` is the pointer position in window space.
    MenuRequested { at: glam::Vec2, of_tab: bool },
    /// The user asked to rename the active pane (not the tab).
    RenamePaneRequested { tab: TerminalTabId, current: String },
    /// `new_tab_with`: the user wants to pick the shell a new tab opens with.
    ChooseShellRequested,
    /// `list_commands` / `keys`: every command of the terminal as `(name, "title   key")`.
    CommandListRequested { entries: Vec<(String, String)> },
    /// `history_search`: the history, newest first, to pick a line from for the prompt.
    HistorySearchRequested { lines: Vec<String> },
    /// `open_keys`: the user wants to edit the terminal's `keys.hor`.
    OpenKeysRequested,
    /// A command of the terminal that Hex does not host yet (`history_toggle`, `run_in_split`,
    /// `broadcast`), by name, for a status message.
    Unavailable { command: String },
}

/// Lightweight status summary for Hex's status bar and MCP/bridge queries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalStatusSnapshot {
    pub tab_count: usize,
    pub active_tab: Option<TerminalTabId>,
    pub active_title: String,
    pub active_cwd: Option<String>,
    pub scrolled_up: usize,
    pub alternate_screen: bool,
    pub running_job: bool,
    pub bell_count: usize,
    pub problem_count: usize,
    pub ended_with: Option<i32>,
    /// Exit code of the last command the active pane's shell finished (shell integration), `None`
    /// before any command ended or when the shell sends no marks.
    pub last_exit: Option<i32>,
    /// The active pane's shell is waiting at a prompt (shell integration).
    pub at_prompt: bool,
}

impl TerminalStatusSnapshot {
    /// Mirrors C# `HexTerminalStatus.AddLive` visibility rule: shown when scrolled up
    /// on the main screen.
    #[must_use]
    pub fn return_live_visible(&self) -> bool {
        self.scrolled_up > 0 && !self.alternate_screen
    }
}
