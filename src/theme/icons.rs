//! The Codicons of the workbench.

use horizon_ui::display::codicon_char;

use crate::bridge::SidebarView;
use horizon_ui::look::Icon;

/// One button of the activity bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityEntry {
    pub icon: Icon,
    pub name: &'static str,
    /// The keys that do the same.
    pub keys: &'static str,
    /// The view of the side bar that it shows. The tests have a place of their own.
    pub view: Option<SidebarView>,
}

/// The icon of a path in a list. A list of the palette shows a file by its kind.
#[must_use]
pub fn file_icon_for_path(path: &std::path::Path) -> &'static str {
    if path.is_dir() { "folder" } else { "file" }
}

/// The views in the order of the activity bar, from top to bottom. The settings are at its foot.
pub const ACTIVITY_ENTRIES: [ActivityEntry; 6] = [
    ActivityEntry {
        icon: Icon::FILES,
        name: "Explorer",
        keys: "Ctrl+Shift+E",
        view: Some(SidebarView::Explorer),
    },
    ActivityEntry {
        icon: Icon::SEARCH,
        name: "Search",
        keys: "Ctrl+Shift+F",
        view: Some(SidebarView::Search),
    },
    ActivityEntry {
        icon: Icon::GIT,
        name: "Source Control",
        keys: "Ctrl+Shift+G",
        view: Some(SidebarView::SourceControl),
    },
    ActivityEntry {
        icon: Icon::DEBUG,
        name: "Run and Debug",
        keys: "Ctrl+Shift+D",
        view: Some(SidebarView::Tools),
    },
    ActivityEntry {
        icon: Icon::TESTS,
        name: "Tests",
        keys: "",
        view: None,
    },
    ActivityEntry {
        icon: Icon::GEAR,
        name: "Settings",
        keys: "Ctrl+,",
        view: Some(SidebarView::Settings),
    },
];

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
