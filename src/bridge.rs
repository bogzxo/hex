//! Shared integration contract between the Hex IDE app host (`src/app.rs`) and
//! independently owned feature modules (`workspace`, `editor`, `dock`, `theme`,
//! `terminal`, `search`, `settings`, `vcs`, `tools`).
//!
//! Keep this module small, stable, side-effect-free, and free of concrete widget
//! ownership so external authors can deliver self-contained models, controllers,
//! and widget constructors without coupling to `HexApp`.

use std::path::PathBuf;

/// Primary sidebar views corresponding to Hex's activity bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidebarView {
    #[default]
    Explorer,
    Search,
    SourceControl,
    Tools,
    Settings,
}

impl SidebarView {
    pub const ALL: [Self; 5] = [
        Self::Explorer,
        Self::Search,
        Self::SourceControl,
        Self::Tools,
        Self::Settings,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Explorer => "Explorer",
            Self::Search => "Search",
            Self::SourceControl => "Source Control",
            Self::Tools => "Tools",
            Self::Settings => "Settings",
        }
    }

    pub const fn badge(self) -> &'static str {
        match self {
            Self::Explorer => "EXP",
            Self::Search => "SRC",
            Self::SourceControl => "VCS",
            Self::Tools => "TLS",
            Self::Settings => "SET",
        }
    }
}

/// Bottom panel tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BottomTab {
    #[default]
    Terminal,
    Problems,
    Output,
    DebugConsole,
}

impl BottomTab {
    pub const ALL: [Self; 4] = [Self::Terminal, Self::Problems, Self::Output, Self::DebugConsole];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Problems => "Problems",
            Self::Output => "Output",
            Self::DebugConsole => "Debug Console",
        }
    }
}

/// Shared action bus dispatched by menus, shortcuts, the command palette,
/// and feature modules back to the Hex app host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppAction {
    // Files & workspace
    NewFile,
    OpenFile(PathBuf),
    OpenFileAt {
        path: PathBuf,
        line: usize,
        column: usize,
    },
    /// The file comes up beside the one in use, in the other half of the editor or in a new one, at a line and column if
    /// there is one.
    OpenBeside {
        path: PathBuf,
        at: Option<(usize, usize)>,
    },
    /// The file is only looked at, at a line and column if there is one: its tab is the one of the file that was looked
    /// at before.
    PreviewFile {
        path: PathBuf,
        at: Option<(usize, usize)>,
    },
    OpenFileDialog,
    OpenFolder(PathBuf),
    OpenFolderInNewWindow(PathBuf),
    OpenFolderDialog,
    SaveActive,
    SaveActiveAs,
    SaveAll,
    RevertActive,
    CloseActiveTab,
    CloseTab(usize),
    SelectTab(usize),
    /// The tab at the first place was dragged to the second.
    MoveTab(usize, usize),
    NextTab,
    PrevTab,
    RefreshWorkspace,

    // Chrome & navigation
    ToggleSidebar,
    /// A person goes there: the view has the keyboard afterwards. Asked again from inside it, the
    /// side bar closes.
    ShowSidebarView(SidebarView),
    /// The view is brought up because something happened. The keyboard stays where it is.
    RevealSidebarView(SidebarView),
    ToggleBottomPanel,
    /// The panel at the bottom takes the place of the editor too, or gives it back.
    ToggleMaximizedPanel,
    /// A person goes there: the tab has the keyboard afterwards.
    ShowBottomTab(BottomTab),
    /// The tab is brought up because something happened. The keyboard stays where it is.
    RevealBottomTab(BottomTab),
    ToggleOrFocusTerminal,
    ToggleCommandPalette,
    OpenQuickOpen,
    GoToAll,
    OpenGoToLine,
    OpenGoToSymbol,
    OpenFindInFiles,
    ReplaceInFiles,
    OpenSettings,
    ZoomIn,
    ZoomOut,
    ZoomReset,

    // Editor & language tooling
    Undo,
    Redo,
    FindInFile,
    ReplaceInFile,
    GoToLine(usize),
    FormatActive,
    TriggerCompletion,
    GoToDefinition,
    FindReferences,

    // Terminal, VCS & arbitrary command routing
    NewTerminal,
    RefreshVcs,
    RunCommand(String),
    /// Takes the last change across files back, a rename for example.
    UndoWorkspaceEdit,
    /// The button of that number answers a question of a language server. `None` when its card was closed.
    AnswerServer {
        question: u64,
        answer: Option<usize>,
    },

    /// The button of that number answers whether an agent may do what it asked for. `None` when the card was closed.
    AnswerAgent {
        question: u64,
        answer: Option<usize>,
    },

    // Status & lifecycle
    StatusMessage {
        text: String,
        is_error: bool,
    },
    Quit,
}

/// Descriptor for a registered command surfaced in menus and the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub shortcut: &'static str,
    pub action: AppAction,
}

/// A file location (0-based line and column) shared across search, diagnostics,
/// navigation, and editor tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLocation {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// How serious a problem is, as LSP counts it (`1..=4`). The order is the one problems are listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    /// For a source that only tells errors from warnings (compiler output, extensions, terminal).
    pub fn of(error: bool) -> Self {
        if error { Self::Error } else { Self::Warning }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Hint => "hint",
        }
    }

    /// The word a compiler writes in front of a diagnostic.
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "error" | "fatal error" => Some(Self::Error),
            "warning" => Some(Self::Warning),
            "info" | "note" => Some(Self::Info),
            "hint" | "help" => Some(Self::Hint),
            _ => None,
        }
    }
}

/// `P001`..`P099`, the family of HIDL's performance diagnostics.
pub fn is_performance_code(code: &str) -> bool {
    code.strip_prefix('P').is_some_and(|number| {
        number.len() == 3
            && number.starts_with('0')
            && number != "000"
            && number.bytes().all(|b| b.is_ascii_digit())
    })
}

/// A diagnostic item displayed in the Problems panel and status bar counts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiagnosticItem {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    /// How much of the line it is about, 0 when that is not known.
    pub length: usize,
    /// What is wrong, with the code after it in brackets when it has one.
    pub message: String,
    pub severity: Severity,
    /// Who says so, such as `rustc`. Empty when that is not known.
    pub source: String,
}

impl DiagnosticItem {
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// The code the message ends with (`P005`), empty when it has none.
    pub fn code(&self) -> String {
        crate::tools::problems::code_of(&self.message)
    }

    /// A performance diagnostic: a `P` code that is not an error.
    pub fn is_perf(&self) -> bool {
        !self.is_error() && is_performance_code(&self.code())
    }
}

/// Read-only snapshot of workbench status for rendering the status bar or
/// inspecting state from feature modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusInfo {
    pub branch: Option<String>,
    pub file_label: String,
    pub language: String,
    pub line: usize,
    pub column: usize,
    pub encoding: String,
    pub errors: usize,
    pub warnings: usize,
    pub message: String,
    pub message_is_error: bool,
}

impl Default for StatusInfo {
    fn default() -> Self {
        Self {
            branch: None,
            file_label: String::new(),
            language: "Plain Text".to_string(),
            line: 1,
            column: 1,
            encoding: "UTF-8".to_string(),
            errors: 0,
            warnings: 0,
            message: String::new(),
            message_is_error: false,
        }
    }
}

/// Read-only snapshot of current app state passed to feature modules.
#[derive(Debug, Clone, PartialEq)]
pub struct AppSnapshot {
    pub workspace_root: Option<PathBuf>,
    pub active_file: Option<PathBuf>,
    pub open_files: Vec<PathBuf>,
    pub sidebar_view: SidebarView,
    pub sidebar_visible: bool,
    /// The parts below the Explorer that are open, by name.
    pub open_parts: Vec<String>,
    pub bottom_tab: BottomTab,
    pub bottom_visible: bool,
    /// The Engine workspace is in front and not Dawn.
    pub engine_open: bool,
    pub code_zoom: f32,
}

impl Default for AppSnapshot {
    fn default() -> Self {
        Self {
            workspace_root: None,
            active_file: None,
            open_files: Vec::new(),
            sidebar_view: SidebarView::Explorer,
            sidebar_visible: true,
            open_parts: Vec::new(),
            bottom_tab: BottomTab::Terminal,
            bottom_visible: false,
            engine_open: false,
            code_zoom: 1.0,
        }
    }
}

/// Lightweight queue for collecting actions from UI callbacks and feature modules.
#[derive(Debug, Default, Clone)]
pub struct ActionQueue {
    actions: Vec<AppAction>,
}

impl ActionQueue {
    pub const fn new() -> Self {
        Self {
            actions: Vec::new(),
        }
    }

    pub fn push(&mut self, action: AppAction) {
        self.actions.push(action);
    }

    pub fn extend(&mut self, iter: impl IntoIterator<Item = AppAction>) {
        self.actions.extend(iter);
    }

    pub fn drain(&mut self) -> std::vec::Drain<'_, AppAction> {
        self.actions.drain(..)
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.actions.len()
    }
}
