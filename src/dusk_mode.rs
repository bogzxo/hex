//! Dusk, the terminal workspace face of Hex (C# `Hex.Dusk`, `DuskScene.Modes.cs`,
//! `DuskScene.Chrome.cs`, `HexModes`): the one window swaps from Dawn's editor workbench to a
//! full-window terminal, and back, with nothing lost, the shells keep running, the tabs, splits
//! and scrollback are as they were left.
//!
//! This module is the pure part: the faces and pages, what Dawn looked like when it was left,
//! the words of the top bar, the title, the status bar and the three menus. `src/app/dusk_mode.rs`
//! applies them to `HexApp`.
//!
//! What C# Dusk shows (the ground truth screenshot `cs_dusk.png`):
//! - the top bar: the Hex mark and `Terminal  View  Help` on the left, `folder  - Dusk` centred,
//!   `[</> Dawn] [Engine] [Agentic] [>_ Dusk]` (the active one with a purple border) and the
//!   window buttons on the right;
//! - the tab row under it, `[>_ tab x]` pills, `+` and `v` at the right end (the terminal
//!   widget's own tab bar);
//! - an edge-to-edge terminal, no activity rail and no side panes;
//! - the status bar, right-aligned: `Solstice Dusk   175 x 51   folder`.

pub mod menu;
pub mod status;

use crate::bridge::{BottomTab, SidebarView};

pub use menu::{DuskMenu, DuskMenuEntry, menus};
pub use status::{DuskStatus, size_text, theme_title};

/// Switches Dawn and Dusk in the one window (`Ctrl+Alt+Shift+D`, C# `dawn_mode`).
pub const MODE_SHORTCUT: &str = "Ctrl+Alt+Shift+D";
/// Swaps the page the window shows while in Dusk.
pub const PAGE_SHORTCUT: &str = "F6";
/// The command ids of the host's Dusk commands.
pub mod command {
    pub const TOGGLE: &str = "dusk.toggle";
    pub const ENTER: &str = "dusk.enter";
    pub const LEAVE: &str = "dusk.leave";
    pub const PAGE: &str = "dusk.page";
    pub const QUAKE: &str = "dusk.toggle_quake";
}

/// The faces of the mode pills on the top bar, left to right (C# `HexFace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DuskFace {
    /// The code workspace.
    #[default]
    Dawn,
    /// The game engine workspace.
    Engine,
    /// The agents' workspace.
    Agentic,
    /// The terminal workspace.
    Dusk,
}

impl DuskFace {
    pub const ALL: [Self; 4] = [Self::Dawn, Self::Engine, Self::Agentic, Self::Dusk];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dawn => "Code",
            Self::Engine => "Engine",
            Self::Agentic => "Agentic",
            Self::Dusk => "Terminal",
        }
    }

    /// Codicon of the pill (`</>` and `>_` are Codicons too).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Dawn => "code",
            Self::Engine => "game",
            Self::Agentic => "robot",
            Self::Dusk => "terminal",
        }
    }

    /// The value of `--face` that starts Hex in the face (C# `FaceArgumentValue`).
    #[must_use]
    pub const fn argument(self) -> &'static str {
        match self {
            Self::Dawn => "code",
            Self::Engine => "engine",
            Self::Agentic => "agentic",
            Self::Dusk => "terminal",
        }
    }

    /// The face a `--face` value names.
    #[must_use]
    pub fn from_argument(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "code" => Some(Self::Dawn),
            "engine" => Some(Self::Engine),
            "agentic" => Some(Self::Agentic),
            "terminal" => Some(Self::Dusk),
            _ => None,
        }
    }
}

/// What Hex asked to start in: `--face=terminal` (or `--face terminal`).
#[must_use]
pub fn wants_dusk(face: Option<&str>) -> bool {
    face.and_then(DuskFace::from_argument) == Some(DuskFace::Dusk)
}

/// The two pages of the Dusk window, swapped with [`PAGE_SHORTCUT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DuskPage {
    /// The terminals.
    #[default]
    Terminal,
    /// What tasks and tests printed (the Output channel), full window.
    Output,
}

impl DuskPage {
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Terminal => Self::Output,
            Self::Output => Self::Terminal,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Output => "Output",
        }
    }

    /// The bottom tab that is the page.
    #[must_use]
    pub const fn bottom_tab(self) -> BottomTab {
        match self {
            Self::Terminal => BottomTab::Terminal,
            Self::Output => BottomTab::Output,
        }
    }
}

/// How Dawn looked when it was left, put back as it was when it comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DawnLayout {
    pub sidebar_visible: bool,
    pub sidebar_view: SidebarView,
    pub bottom_visible: bool,
    pub bottom_tab: BottomTab,
    pub bottom_maximized: bool,
}

impl Default for DawnLayout {
    fn default() -> Self {
        Self {
            sidebar_visible: false,
            sidebar_view: SidebarView::Explorer,
            bottom_visible: false,
            bottom_tab: BottomTab::Terminal,
            bottom_maximized: false,
        }
    }
}

/// The title bar's words in Dusk: the folder (or `Terminal` with none) and the quiet `- Terminal` after it.
#[must_use]
pub fn title_for(folder: Option<&str>, tab: Option<&str>) -> (String, String) {
    match folder.filter(|f| !f.is_empty()) {
        Some(folder) => (folder.to_owned(), "\u{b7} Terminal".to_owned()),
        None => (
            tab.filter(|t| !t.is_empty()).unwrap_or("Terminal").to_owned(),
            "\u{b7} Terminal".to_owned(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_round_trip_their_arguments() {
        for face in DuskFace::ALL {
            assert_eq!(DuskFace::from_argument(face.argument()), Some(face));
        }
        assert!(wants_dusk(Some("TERMINAL")));
        assert!(!wants_dusk(Some("code")));
        assert!(!wants_dusk(None));
    }

    #[test]
    fn pages_toggle() {
        assert_eq!(DuskPage::Terminal.toggled(), DuskPage::Output);
        assert_eq!(DuskPage::Output.toggled().bottom_tab(), BottomTab::Terminal);
    }

    #[test]
    fn title_names_the_folder() {
        assert_eq!(title_for(Some("horizon"), None).0, "horizon");
        assert_eq!(title_for(None, None).0, "Terminal");
    }
}
