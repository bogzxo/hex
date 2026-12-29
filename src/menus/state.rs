//! What the menus of the bar say depends on this. It is only put together when one of them opens.

use std::path::PathBuf;

use crate::agentic::model::Side;
use crate::bridge::{BottomTab, SidebarView};
use crate::vcs::GitOperation;

/// The workspaces that a window can show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Workspace {
    #[default]
    Code,
    Engine,
    Agentic,
    Terminal,
}

impl MenuState {
    /// Whether somebody can be asked about a command that failed.
    pub(super) const fn has_agents(&self) -> bool {
        self.workspaces.agentic && !self.agents.is_off
    }
}

impl Workspace {
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Engine => "Engine",
            Self::Agentic => "Agentic",
            Self::Terminal => "Terminal",
        }
    }
}

/// How things stand in the window.
#[derive(Debug, Clone, Default)]
pub struct MenuState {
    /// The text on screen. There is none where the keys go to a scene.
    pub file: FileState,
    /// What the Engine workspace shows, while the menus are for it.
    pub scene: Option<SceneState>,
    /// Some open file has changes that aren't saved.
    pub has_unsaved: bool,
    pub open_tabs: usize,
    pub can_reopen: bool,
    /// There is a place to go back to, and one to go forward to.
    pub can_go: [bool; 2],
    /// Errors and warnings.
    pub problems: usize,
    /// The name of the folder that is open, `None` without one.
    pub folder: Option<String>,
    /// What was open last, the newest first.
    pub recent_folders: Vec<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    /// What the side bar and the panel show, `None` while they are closed.
    pub side: Option<SidebarView>,
    pub panel: Option<BottomTab>,
    pub shows: EditorShows,
    pub workspace: Workspace,
    pub workspaces: Workspaces,
    pub theme: String,
    /// The size of the interface in percent.
    pub zoom: u32,
    pub is_full_screen: bool,
    pub run: RunState,
    pub tests: TestState,
    pub terminal: TerminalState,
    /// The shells that a terminal can be opened with, each with its id and its name. None are known before the first one was opened.
    pub shells: Vec<(String, String)>,
    /// The repository in use, `None` without one.
    pub git: Option<GitState>,
    pub agents: AgentState,
    /// No model may be asked to change code.
    pub ai_edits_off: bool,
    /// The layout designer is on screen, and so is its menu.
    pub has_layout: bool,
    /// The same for a notebook.
    pub has_notebook: bool,
    /// Hex was installed with the installer, so Modules and Updates is available.
    pub has_installer: bool,
}

/// The file on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileState {
    pub is_open: bool,
    /// It is on the disk, not only in its tab.
    pub has_path: bool,
    pub is_unsaved: bool,
    pub is_pinned: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_selection: bool,
    /// Something here knows where the names in it are defined.
    pub has_symbols: bool,
}

/// The scene or prefab on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SceneState {
    pub is_open: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// What the editor shows beside the text itself, each with a row of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditorShows {
    pub word_wrap: bool,
    pub minimap: bool,
    pub breadcrumbs: bool,
    pub sticky_scroll: bool,
    pub line_numbers: bool,
    pub inlay_hints: bool,
    pub whitespace: bool,
    pub tab_moves_focus: bool,
    pub column_selection: bool,
    pub blame: bool,
    /// The history of a program below the code, the values behind its lines, and how often each line ran.
    pub time_travel: bool,
    pub live_values: bool,
    pub heatmap: bool,
}

/// Which workspaces there are besides Code, and whether Engine has a window of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Workspaces {
    pub engine: bool,
    pub agentic: bool,
    pub terminal: bool,
    pub engine_is_out: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RunState {
    pub is_debugging: bool,
    /// The program that is debugged stands still.
    pub is_stopped: bool,
    /// A game that Hex has started runs, with or without the debugger.
    pub game_runs: bool,
    /// It stands where one can go back from.
    pub can_go_back: bool,
    /// What can be started, by the id and the name, and which one is.
    pub launches: Vec<(String, String)>,
    pub launch: Option<usize>,
    /// Where a server that runs can be reached, in a few words, empty without one.
    pub address: String,
    pub breakpoints: usize,
    /// The project is one that can be published, and one whose runs are recorded.
    pub can_publish: bool,
    pub can_time_travel: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TestState {
    pub is_running: bool,
    pub failed: usize,
    pub has_run: bool,
}

/// The terminal in front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalState {
    pub is_open: bool,
    pub has_selection: bool,
    /// How many panes its tab has.
    pub panes: usize,
    /// Its last command ended with an error.
    pub has_failed: bool,
    /// A command of its tab runs again at every save.
    pub runs_on_save: bool,
    /// The terminals hang from the top of the window and leave the rest of it free.
    pub is_dropped_down: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitState {
    /// `None` where no branch is checked out.
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub has_remote: bool,
    pub staged: usize,
    pub changed: usize,
    pub stashes: usize,
    /// What Git is in the middle of, what comes in with it, and how many conflicts are left.
    pub operation: GitOperation,
    pub other: Option<String>,
    pub conflicts: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgentState {
    /// Agents are switched off.
    pub is_off: bool,
    /// There is a program or a model to talk to.
    pub is_set_up: bool,
    pub is_running: bool,
    pub has_chats: bool,
    /// The tab at the right of a chat.
    pub side: Side,
}
