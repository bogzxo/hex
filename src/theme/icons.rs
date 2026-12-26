//! Hex application icons and workbench Codicon mapping (matching C# `HexIdentity.ICON`
//! and `Horizon.UI` `UISymbols` / Codicon names).

use horizon_graphics::{Filter, Image, ImageError};
use horizon_ui::display::codicon_char;

use crate::bridge::{BottomTab, SidebarView};

/// Which Hex app icon variant to use (matching C# `HexIdentity.ICON`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppIconVariant {
    #[default]
    Stable,
    Dev,
    Debug,
}

impl AppIconVariant {
    /// Default variant matching build configuration (Debug -> `Debug`, otherwise `Stable`).
    #[must_use]
    pub const fn for_current_build() -> Self {
        if cfg!(debug_assertions) {
            Self::Debug
        } else {
            Self::Stable
        }
    }

    /// Raw embedded PNG bytes for the Hex icon (no decoding until requested).
    #[must_use]
    pub const fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Stable => include_bytes!("../../assets/icons/hex_icon.png"),
            Self::Dev => include_bytes!("../../assets/icons/hex_icon_dev.png"),
            Self::Debug => include_bytes!("../../assets/icons/hex_icon_gray.png"),
        }
    }

    /// Raw embedded Windows ICO bytes for the Hex icon.
    #[must_use]
    pub const fn ico_bytes(self) -> &'static [u8] {
        match self {
            Self::Stable => include_bytes!("../../assets/icons/hex_icon.ico"),
            Self::Dev => include_bytes!("../../assets/icons/hex_icon_dev.ico"),
            Self::Debug => include_bytes!("../../assets/icons/hex_icon_gray.ico"),
        }
    }

    /// Decode the icon PNG into a Horizon [`Image`] with linear filtering.
    pub fn decode(self) -> Result<Image, ImageError> {
        Image::decode(self.png_bytes(), Filter::Linear)
    }
}

/// Embedded vector monogram layer (`Assets/macos/Hex.icon/Assets/Monogram.svg`).
pub const MONOGRAM_SVG: &str = include_str!("../../assets/icons/Monogram.svg");

/// Embedded vector accent sweep layer (`Assets/macos/Hex.icon/Assets/Sweep.svg`).
pub const SWEEP_SVG: &str = include_str!("../../assets/icons/Sweep.svg");

/// Codicon name for a primary sidebar activity-bar view.
#[must_use]
pub const fn sidebar_icon_name(view: SidebarView) -> &'static str {
    match view {
        SidebarView::Explorer => "files",
        SidebarView::Search => "search",
        SidebarView::SourceControl => "source_control",
        SidebarView::Tools => "tools",
        SidebarView::Settings => "settings_gear",
    }
}

/// Codicon glyph for a primary sidebar activity-bar view.
#[must_use]
pub fn sidebar_icon_char(view: SidebarView) -> Option<char> {
    codicon_char(sidebar_icon_name(view))
}

/// Codicon name for a bottom panel tab.
#[must_use]
pub const fn bottom_tab_icon_name(tab: BottomTab) -> &'static str {
    match tab {
        BottomTab::Terminal => "terminal",
        BottomTab::Problems => "warning",
        BottomTab::Output => "output",
        BottomTab::DebugConsole => "debug_console",
    }
}

/// Codicon glyph for a bottom panel tab.
#[must_use]
pub fn bottom_tab_icon_char(tab: BottomTab) -> Option<char> {
    codicon_char(bottom_tab_icon_name(tab))
}

/// One button of the activity bar (C# `DawnScene.SideBar.cs`): a vector icon, never letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityEntry {
    /// Stable id of the button (`"explorer"`, `"search"`, ...).
    pub id: &'static str,
    /// Codicon name of its icon.
    pub icon: &'static str,
    /// What the pointer resting on it says.
    pub tooltip: &'static str,
    /// The sidebar view it shows, `None` for the ones this build has no view for yet.
    pub view: Option<SidebarView>,
}

/// The eight activity icons in the order C# draws them, top to bottom: Explorer, Search, Source
/// Control, Agents, Structure, Run and Debug, Testing, Extensions.
pub const ACTIVITY_ENTRIES: [ActivityEntry; 8] = [
    ActivityEntry {
        id: "explorer",
        icon: "files",
        tooltip: "Explorer (Ctrl+Shift+E)",
        view: Some(SidebarView::Explorer),
    },
    ActivityEntry {
        id: "search",
        icon: "search",
        tooltip: "Search (Ctrl+Shift+F)",
        view: Some(SidebarView::Search),
    },
    ActivityEntry {
        id: "source_control",
        icon: "source_control",
        tooltip: "Source Control (Ctrl+Shift+G)",
        view: Some(SidebarView::SourceControl),
    },
    ActivityEntry {
        id: "agents",
        icon: "robot",
        tooltip: "Agents (Ctrl+Alt+A)",
        view: None,
    },
    ActivityEntry {
        id: "structure",
        icon: "list_tree",
        tooltip: "Outline (Ctrl+Shift+O)",
        view: None,
    },
    ActivityEntry {
        id: "run",
        icon: "debug_alt",
        tooltip: "Run & Debug (Ctrl+Shift+D)",
        view: Some(SidebarView::Tools),
    },
    ActivityEntry {
        id: "testing",
        icon: "beaker",
        tooltip: "Testing",
        view: None,
    },
    ActivityEntry {
        id: "extensions",
        icon: "extensions",
        tooltip: "Extensions (Ctrl+Shift+X)",
        view: None,
    },
];

/// The Settings gear at the bottom of the activity bar.
pub const ACTIVITY_SETTINGS_ICON: &str = "settings_gear";

/// Codicon glyph of an activity bar button, `None` for a name the icon font does not have.
#[must_use]
pub fn activity_icon_char(entry: &ActivityEntry) -> Option<char> {
    codicon_char(entry.icon)
}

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
