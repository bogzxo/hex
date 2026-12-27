//! The Codicons of the workbench.

use horizon_ui::display::codicon_char;

use crate::bridge::SidebarView;
use crate::look::Icon;

/// One button of the activity bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityEntry {
    /// Stable id of the button (`"explorer"`, `"search"`, ...).
    pub id: &'static str,
    pub icon: Icon,
    /// What the pointer resting on it says.
    pub tooltip: &'static str,
    /// The sidebar view it shows, `None` for the ones this build has no view for yet.
    pub view: Option<SidebarView>,
}

/// The views in the order of the activity bar, from top to bottom.
pub const ACTIVITY_ENTRIES: [ActivityEntry; 8] = [
    ActivityEntry {
        id: "explorer",
        icon: Icon::Files,
        tooltip: "Explorer (Ctrl+Shift+E)",
        view: Some(SidebarView::Explorer),
    },
    ActivityEntry {
        id: "search",
        icon: Icon::Search,
        tooltip: "Search (Ctrl+Shift+F)",
        view: Some(SidebarView::Search),
    },
    ActivityEntry {
        id: "source_control",
        icon: Icon::Git,
        tooltip: "Source Control (Ctrl+Shift+G)",
        view: Some(SidebarView::SourceControl),
    },
    ActivityEntry {
        id: "agents",
        icon: Icon::Agent,
        tooltip: "Agents (Ctrl+Alt+A)",
        view: None,
    },
    ActivityEntry {
        id: "structure",
        icon: Icon::Outline,
        tooltip: "Outline (Ctrl+Shift+O)",
        view: None,
    },
    ActivityEntry {
        id: "run",
        icon: Icon::Debug,
        tooltip: "Run & Debug (Ctrl+Shift+D)",
        view: Some(SidebarView::Tools),
    },
    ActivityEntry {
        id: "testing",
        icon: Icon::Tests,
        tooltip: "Testing",
        view: None,
    },
    ActivityEntry {
        id: "extensions",
        icon: Icon::Extensions,
        tooltip: "Extensions (Ctrl+Shift+X)",
        view: None,
    },
];

/// The Settings gear at the bottom of the activity bar.
pub const ACTIVITY_SETTINGS_ICON: Icon = Icon::Gear;

/// Standard workbench Codicon names used across menus, toolbars, trees, and status bar.
pub mod names {
    pub const FILE: &str = "file";
    pub const FOLDER: &str = "folder";
    pub const GIT_BRANCH: &str = "git_branch";
    pub const PLAY: &str = "play";
    pub const REFRESH: &str = "refresh";
    pub const SAVE: &str = "save";
    pub const ADD: &str = "add";
    pub const CLOSE: &str = "close";
    pub const CHECK: &str = "check";
    pub const ERROR: &str = "error";
    pub const WARNING: &str = "warning";
    pub const INFO: &str = "info";
    pub const CHEVRON_RIGHT: &str = "chevron_right";
    pub const CHEVRON_DOWN: &str = "chevron_down";
    pub const DEBUG: &str = "debug_alt";
    pub const EXTENSIONS: &str = "extensions";
}

/// Look up any Codicon glyph by name (`"git-branch"` or `"git_branch"`).
#[must_use]
pub fn icon_char(name: &str) -> Option<char> {
    codicon_char(name)
}
