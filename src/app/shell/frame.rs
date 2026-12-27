//! The decorated Aero window frame of [`HexApp`] (C# `HexFrame.DressFrameDecoration` and
//! `DressCommandStrip`): the glass or solid caption look on the title bar, the frame backing under
//! everything, the menu in its own command strip and the border showing round the workbench.
//!
//! The frame is only dressed for the Aero theme (C# `Appearance.BackdropLook`); every other theme
//! keeps the plain title bar and the menu bar under it, as before.

use glam::vec2;
use horizon_core::{Color, Insets};
use horizon_layout::{Fill, Style};
use horizon_ui::panels::TitleBar;
use horizon_ui::WidgetId;

use super::super::{HexApp, TITLE_BAR_H};
use crate::settings::AERO_THEME;
use crate::theme::{
    COMMAND_STRIP_H, COMMAND_STRIP_PAD, FRAME_RAIL, FRAME_REVEAL, FrameDecoration, FrameLook,
    caption_look,
};

/// What the frame is dressed in, to dress it again only when that changes.
#[derive(Debug, Clone, PartialEq)]
struct Dressed {
    decorated: bool,
    look: FrameLook,
}

/// Per-instance frame state held in [`super::ShellState`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct FrameState {
    decoration: Option<WidgetId>,
    dressed: Option<Dressed>,
    insets: Option<FrameInsets>,
}

/// The room the frame takes round the workbench, in the UI's units: what `fit_layout` leaves free
/// at the top for the title bar and the menu, and the border showing at the sides and the bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct FrameInsets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl FrameInsets {
    /// The plain frame: one top bar, the menus on the title bar (C# `DawnScene.CompactTitleBar`),
    /// nothing at the sides.
    pub const PLAIN: Self = Self {
        left: 0.0,
        top: TITLE_BAR_H,
        right: 0.0,
        bottom: 0.0,
    };
}

impl HexApp {
    /// Whether the frame is the decorated Aero one (menu in its own command strip) and not the
    /// plain one with the menus on the title bar.
    pub(crate) fn shell_frame_decorated(&self) -> bool {
        self.shell_state
            .frame
            .dressed
            .as_ref()
            .is_some_and(|dressed| dressed.decorated)
    }

    /// How much room the frame takes round the workbench, as last dressed.
    ///
    /// **Replaces** in `fit_layout`: `let top_y = TITLE_BAR_H + MENU_BAR_H;` with
    /// `let frame = self.shell_frame_insets(); let top_y = frame.top;`; the activity bar and the
    /// workbench host start at `frame.left` (`x = frame.left`, `x = frame.left + ACTIVITY_BAR_W`),
    /// the workbench host is `size.x - frame.left - frame.right - ACTIVITY_BAR_W` wide, and
    /// `body_h` takes `frame.bottom` off along with the status bar.
    pub(in crate::app) fn shell_frame_insets(&self) -> FrameInsets {
        self.shell_state.frame.insets.unwrap_or(FrameInsets::PLAIN)
    }

    /// Dresses the window frame for the theme and the window's state. Cheap while nothing changed;
    /// asks for a layout when the bars moved. Called by [`HexApp::shell_frame`] every frame.
    pub(super) fn shell_dress_frame(&mut self) {
        let decorated = self.theme.family() == AERO_THEME || self.theme.key() == AERO_THEME;
        let maximized = self
            .title_bar
            .and_then(|id| self.ui.get::<TitleBar>(id))
            .is_some_and(TitleBar::is_maximized);
        let swatch = self.theme.aero_swatch();
        // The caption rail is as tall as the look says, in the title bar's own units.
        let rail = self
            .title_bar
            .and_then(|id| self.ui.get::<TitleBar>(id))
            .map_or(FRAME_RAIL, |bar| FRAME_RAIL * bar.unit());
        let look = FrameLook {
            rail,
            ..FrameLook::aero(
                swatch.color(),
                self.theme.aero_intensity(),
                self.theme.is_glassy(),
                !self.window_focused,
                maximized,
            )
        };
        let dressed = Dressed { decorated, look };
        if self.shell_state.frame.dressed.as_ref() == Some(&dressed) {
            return;
        }
        let before = self.shell_state.frame.dressed.clone();
        // The caption look on the title bar.
        if let Some(bar) = self
            .title_bar
            .and_then(|id| self.ui.get_mut::<TitleBar>(id))
        {
            if decorated {
                bar.caption_look = Some(caption_look(look.glass));
                bar.caption_inactive = look.inactive;
                bar.color = Some(Color::TRANSPARENT);
            } else {
                bar.caption_look = None;
                bar.caption_inactive = false;
                bar.color = None;
            }
        }
        let moved = before.as_ref().is_none_or(|b| {
            b.decorated != decorated
                || b.look.maximized != look.maximized
                || b.look.rail != look.rail
        });
        // The backing under everything while decorated, gone with the frame.
        match (decorated, self.shell_state.frame.decoration) {
            (true, None) => {
                let id = self.ui.add(FrameDecoration::new(look));
                self.ui.set_z(id, -100);
                self.ui.set_style(
                    id,
                    Style {
                        fill: Fill::Both,
                        ..Style::default()
                    },
                );
                self.shell_state.frame.decoration = Some(id);
            }
            (true, Some(id)) => {
                if let Some(frame) = self.ui.get_mut::<FrameDecoration>(id) {
                    frame.set_look(look);
                }
            }
            (false, Some(id)) => {
                self.ui.remove(id);
                self.shell_state.frame.decoration = None;
            }
            (false, None) => {}
        }

        if moved {
            self.shell_place_bars(decorated, look);
        }
        self.shell_state.frame.dressed = Some(dressed);
        self.ui.request_redraw();
    }

    /// Puts the title bar, the menu bar and the status bar where the frame wants them: the menu in
    /// its command strip under the caption rail and the bars kept in from the border.
    fn shell_place_bars(&mut self, decorated: bool, look: FrameLook) {
        let reveal = if decorated && !look.maximized {
            FRAME_REVEAL
        } else {
            0.0
        };
        // The plain frame has the menus on the title bar (`shell_place_menu_in_title_bar`), so the
        // strip under it is no room at all.
        let (title_h, menu_h, menu_margin) = if decorated {
            (look.rail, COMMAND_STRIP_H, COMMAND_STRIP_PAD)
        } else {
            (TITLE_BAR_H, 0.0, 0.0)
        };
        if let Some(style) = self.title_bar.and_then(|id| self.ui.style_mut(id)) {
            style.size = vec2(0.0, title_h);
            style.margin = Insets::new(reveal, 0.0, reveal, 0.0);
        }
        if decorated && let Some(style) = self.menu_bar.and_then(|id| self.ui.style_mut(id)) {
            style.position = vec2(0.0, title_h);
            style.size = vec2(0.0, menu_h);
            style.fill = Fill::Horizontal;
            style.margin = Insets::new(reveal + menu_margin, 0.0, reveal + menu_margin, 0.0);
        }
        // The plain frame's menu is placed on the title bar by `shell_place_menu_in_title_bar`.
        self.shell_state.modes.menu_placed_for = None;
        if let Some(style) = self.status_bar.and_then(|id| self.ui.style_mut(id)) {
            style.margin = Insets::new(reveal, 0.0, reveal, reveal);
        }
        self.shell_state.frame.insets = Some(FrameInsets {
            left: reveal,
            top: title_h + menu_h,
            right: reveal,
            bottom: reveal,
        });
        self.layout_dirty = true;
    }
}
