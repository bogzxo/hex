//! The decorated Aero window frame of [`HexApp`] (C# `HexFrame.DressFrameDecoration` and
//! `DressCommandStrip`): the glass or solid caption look on the title bar, the frame backing under
//! everything, the menu in its own command strip and the border showing round the workbench.
//!
//! The frame is only dressed for the Aero theme (C# `Appearance.BackdropLook`); every other theme
//! keeps the plain title bar and the menu bar under it, as before.

use glam::{Vec2, vec2};
use horizon_core::{Color, Insets, Rect};
use horizon_graphics::Font;
use horizon_layout::{Fill, Style};
use horizon_ui::panels::TitleBar;
use horizon_ui::{Paint, Widget, WidgetId};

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

/// The height of the line under the title bar.
const STATE_LINE_H: f32 = 2.0;
/// The height of the tab that names the state, hanging from the line.
const STATE_WORD_H: f32 = 14.0;
const STATE_WORD_PX: f32 = 10.0;

/// What the program being debugged is doing. Nothing is shown when there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExecutionState {
    Running,
    Paused,
    /// Stopped on an earlier moment of the recording.
    Past,
    Fault,
}

impl ExecutionState {
    /// Of a game that stands at no breakpoint.
    const fn of_game(is_in_past: bool, is_paused: bool) -> Self {
        match (is_in_past, is_paused) {
            (true, _) => Self::Past,
            (false, true) => Self::Paused,
            (false, false) => Self::Running,
        }
    }

    /// The word that says the same as the color, for those who do not tell the colors apart.
    const fn word(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Past => "In the past",
            Self::Fault => "Error",
        }
    }
}

/// A 2 px line in the color of the execution state, with the state's name under its middle.
/// It stands still and lets the pointer through.
struct StateLine {
    state: ExecutionState,
}

impl Widget for StateLine {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        vec2(available.x, STATE_LINE_H + STATE_WORD_H)
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let color = match self.state {
            ExecutionState::Running => ctx.theme.success,
            ExecutionState::Paused => Color::rgb8(232, 163, 23),
            ExecutionState::Past => Color::rgb8(66, 135, 245),
            ExecutionState::Fault => ctx.theme.danger,
        };
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y, bounds.width, STATE_LINE_H),
            color,
        );
        let word = self.state.word();
        let width = ctx.font.measure(word, STATE_WORD_PX).x + 16.0;
        let tab = Rect::new(
            bounds.x + (bounds.width - width) * 0.5,
            bounds.y + STATE_LINE_H,
            width,
            STATE_WORD_H,
        );
        ctx.canvas.fill_rect(tab, ctx.theme.elevated);
        ctx.canvas
            .fill_rect(Rect::new(tab.x, tab.y, 3.0, tab.height), color);
        ctx.canvas.text(
            ctx.font,
            word,
            vec2(tab.x + 9.0, tab.y + 1.0),
            STATE_WORD_PX,
            ctx.theme.text,
        );
    }
}

/// Per-instance frame state held in [`super::ShellState`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct FrameState {
    decoration: Option<WidgetId>,
    dressed: Option<Dressed>,
    insets: Option<FrameInsets>,
    state_line: Option<WidgetId>,
    /// The state the line shows and how far down it is.
    state_shown: Option<(ExecutionState, f32)>,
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
        self.shell_show_execution_state();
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

    /// Keeps the line under the title bar in step with the debugger. Touches the UI only when
    /// the state or the height of the title bar changed.
    fn shell_show_execution_state(&mut self) {
        let game_in_past = self.engine_viewing_past();
        let debug = &self.tools.debug;
        let state = if debug.is_running() && debug.is_game() {
            // Its debugger knows neither of Pause nor, until the link is closed, that the game has ended.
            let game = self.engine_child_id().is_some();
            game.then(|| ExecutionState::of_game(game_in_past, self.engine_is_paused()))
        } else if debug.is_running() {
            Some(ExecutionState::Running)
        } else if !debug.is_stopped() {
            game_in_past.then_some(ExecutionState::Past)
        } else if debug.is_rewound() {
            Some(ExecutionState::Past)
        } else if debug.is_trapped() {
            Some(ExecutionState::Fault)
        } else {
            Some(ExecutionState::Paused)
        };
        let top = self.shell_frame_insets().top;
        let shown = state.map(|state| (state, top));
        if self.shell_state.frame.state_shown == shown {
            return;
        }
        self.shell_state.frame.state_shown = shown;
        let Some((state, top)) = shown else {
            if let Some(id) = self.shell_state.frame.state_line {
                self.ui.set_visible(id, false);
                self.ui.request_redraw();
            }
            return;
        };
        let id = match self.shell_state.frame.state_line {
            Some(id) => id,
            None => {
                let id = self.ui.add(StateLine { state });
                self.ui.set_z(id, 5);
                self.shell_state.frame.state_line = Some(id);
                id
            }
        };
        if let Some(line) = self.ui.get_mut::<StateLine>(id) {
            line.state = state;
        }
        self.ui.set_style(
            id,
            Style {
                anchor: horizon_core::Origin::TopLeft,
                pivot: Some(horizon_core::Origin::TopLeft),
                position: vec2(0.0, top),
                size: vec2(0.0, STATE_LINE_H + STATE_WORD_H),
                fill: Fill::Horizontal,
                ..Style::default()
            },
        );
        self.ui.set_visible(id, true);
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
