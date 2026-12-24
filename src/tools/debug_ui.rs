//! The widgets of Hex's debugger that go beyond the sidebar ([`super::views::DebugPanel`]): the
//! floating debug toolbar, the time-travel scrubber, the debug console, and the HIDL values pane.
//!
//! Like the sidebar they are snapshot widgets over [`Tools`]: `sync_from_tools` copies what they
//! show, input becomes [`DebugViewAction`]s (or `AppAction`s for the host), and `apply_to_tools`
//! runs those against the tools. None of them starts a process or touches the network.
//!
//! Where each one belongs in the host:
//! - [`DebugToolbar`]: a floating overlay over the code area while a session runs; the host moves
//!   it by [`DebugToolbar::take_drag`].
//! - [`TimelineBar`]: a thin strip under the toolbar or at the top of the bottom panel, only worth
//!   showing while [`TimelineBar::is_relevant`].
//! - [`DebugConsolePanel`]: a tab of the bottom panel.
//! - [`HidlValuesPanel`]: a tab of the bottom panel or the sidebar.

use glam::Vec2;
use horizon::ui::controls::{ButtonFace, ButtonVariant};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Theme, Widget};

use crate::bridge::AppAction;
use crate::tools::Tools;
use crate::tools::debug::{DapState, DebugManager, WhyOutcome, is_unset};
use crate::tools::debug_console::{ConsoleEntry, ConsoleEntryKind, InputLine};
use crate::tools::hidl_values::ValueRow;
use crate::tools::ribbon::{MAX_PINS, Mark, MarkKind, SAMPLES};
use crate::tools::timeline::{MarkerKind, TimelineView};
use crate::tools::views::{DebugViewAction, apply_debug_actions};

const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const PAD_X: f32 = 12.0;
const LOG_ROW_H: f32 = 17.0;
const HEADER_H: f32 = 28.0;
const INPUT_H: f32 = 28.0;
const INDENT_W: f32 = 14.0;
const WARN: Color = Color {
    r: 0.95,
    g: 0.72,
    b: 0.25,
    a: 1.0,
};

/// Applies a key to an inline input. True when the key edited the line.
fn edit_key(input: &mut InputLine, key: Key) -> bool {
    match key {
        Key::Backspace => input.backspace(),
        Key::Delete => input.delete(),
        Key::Left => input.left(),
        Key::Right => input.right(),
        Key::Home => input.home(),
        Key::End => input.end(),
        _ => return false,
    }
    true
}

/// Paints an input line with its caret, clipped to `rect`.
fn paint_input(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    prompt: &str,
    input: &InputLine,
    focused: bool,
) {
    canvas.fill_rect(rect, theme.elevated);
    canvas.fill_rect(Rect::new(rect.x, rect.y, rect.width, 1.0), theme.border);
    let prompt_w = font.measure(prompt, FONT_PX).x;
    let text_x = rect.x + PAD_X + prompt_w + 4.0;
    canvas.text(
        font,
        prompt,
        Vec2::new(rect.x + PAD_X, rect.y + 6.0),
        FONT_PX,
        theme.accent,
    );
    let clip = Rect::new(
        text_x,
        rect.y,
        (rect.width - (text_x - rect.x) - PAD_X).max(0.0),
        rect.height,
    );
    canvas.clipped(clip, |c| {
        c.text(
            font,
            &input.text,
            Vec2::new(text_x, rect.y + 6.0),
            FONT_PX,
            theme.text,
        );
        if focused {
            let caret_x = text_x + font.measure(&input.text[..input.caret], FONT_PX).x;
            c.fill_rect(
                Rect::new(caret_x, rect.y + 5.0, 1.5, rect.height - 10.0),
                theme.accent,
            );
        }
    });
}

fn small_button(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    label: &str,
    enabled: bool,
    hovered: bool,
) {
    ButtonFace::new(label, ButtonVariant::Ghost)
        .hovered(hovered)
        .enabled(enabled)
        .px(SMALL_PX)
        .paint(canvas, font, theme, rect);
}

// ===========================================================================
// Floating debug toolbar
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Continue,
    Pause,
    Over,
    Into,
    Out,
    Back,
    Reverse,
    Restart,
    Stop,
    Heatmap,
    Fix,
}

#[derive(Debug, Clone, Copy)]
struct ToolbarButton {
    tool: Tool,
    label: &'static str,
    /// What the button says when the pointer rests on it, with its shortcut.
    tip: &'static str,
    enabled: bool,
}

/// The debug toolbar of VS Code and Visual Studio: continue/pause, the steps, back and reverse
/// continue for a session that records its history, restart and stop. Floats over the code area.
pub struct DebugToolbar {
    state: Option<DapState>,
    is_hidl: bool,
    can_step_back: bool,
    trapped: bool,
    sidebar: bool,
    needs_trust: bool,
    heatmap: bool,
    app_actions: Vec<AppAction>,
    icon_font: Option<Font>,
    hover: Option<usize>,
    hover_tip: Option<&'static str>,
    dragging: bool,
    last_pointer: Vec2,
    drag_delta: Vec2,
    view_actions: Vec<DebugViewAction>,
}

impl Default for DebugToolbar {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugToolbar {
    const HEIGHT: f32 = 30.0;
    const GRIP_W: f32 = 14.0;

    pub fn new() -> Self {
        Self {
            state: None,
            is_hidl: false,
            can_step_back: false,
            trapped: false,
            sidebar: false,
            needs_trust: false,
            heatmap: false,
            app_actions: Vec::new(),
            icon_font: None,
            hover: None,
            hover_tip: None,
            dragging: false,
            last_pointer: Vec2::ZERO,
            drag_delta: Vec2::ZERO,
            view_actions: Vec::new(),
        }
    }

    /// Attaches the Codicon font so toolbar actions render crisp icons.
    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    fn tool_icon(tool: Tool) -> &'static str {
        match tool {
            Tool::Continue => "debug-continue",
            Tool::Pause => "debug-pause",
            Tool::Over => "debug-step-over",
            Tool::Into => "debug-step-into",
            Tool::Out => "debug-step-out",
            Tool::Back => "debug-step-back",
            Tool::Reverse => "debug-reverse-continue",
            Tool::Restart => "debug-restart",
            Tool::Stop => "debug-stop",
            Tool::Heatmap => "flame",
            Tool::Fix => "sparkle",
        }
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        self.state = tools.debug.state();
        self.is_hidl = tools.debug.is_hidl();
        self.can_step_back = tools.debug.can_step_back();
        self.trapped = tools.debug.is_trapped();
    }

    pub(crate) fn sidebar(font: Font) -> Self {
        let mut bar = Self::new();
        bar.sidebar = true;
        bar.set_icon_font(font);
        bar
    }

    pub(crate) fn set_sidebar_state(&mut self, needs_trust: bool, heatmap: bool) {
        self.needs_trust = self.sidebar && needs_trust;
        self.heatmap = heatmap;
    }

    fn columns(width: f32) -> usize {
        (((width - 8.0) / 28.0).floor() as usize).clamp(1, 9)
    }

    pub(crate) fn sidebar_height(width: f32, needs_trust: bool) -> f32 {
        (9usize.div_ceil(Self::columns(width)) as f32 * 28.0)
            + 8.0
            + if needs_trust { 36.0 } else { 0.0 }
    }

    fn trust_rect(&self, bounds: Rect) -> Option<Rect> {
        self.needs_trust.then(|| {
            Rect::new(
                bounds.x + 6.0,
                bounds.bottom() - 33.0,
                (bounds.width - 12.0).min(122.0),
                28.0,
            )
        })
    }

    /// Whether the toolbar has anything to do: a session is starting, running or stopped.
    pub fn is_visible(&self) -> bool {
        matches!(
            self.state,
            Some(DapState::Starting | DapState::Running | DapState::Stopped)
        )
    }

    /// How far the user dragged the toolbar since the last call, for the host to move the overlay.
    pub fn take_drag(&mut self) -> Vec2 {
        std::mem::take(&mut self.drag_delta)
    }

    pub fn drain_actions(&mut self) -> Vec<DebugViewAction> {
        std::mem::take(&mut self.view_actions)
    }

    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        let mut out = std::mem::take(&mut self.app_actions);
        let actions = self.drain_actions();
        apply_debug_actions(tools, actions, &mut out);
        self.sync_from_tools(tools);
        out
    }

    fn is_stopped(&self) -> bool {
        self.state == Some(DapState::Stopped)
    }

    fn buttons(&self) -> Vec<ToolbarButton> {
        let debugging = self.is_visible();
        let stopped = self.is_stopped();
        let mut out = vec![if stopped {
            ToolbarButton {
                tool: Tool::Continue,
                label: "Continue",
                tip: "Continue  F5",
                enabled: true,
            }
        } else {
            ToolbarButton {
                tool: Tool::Pause,
                label: "Pause",
                tip: "Pause execution",
                enabled: self.state == Some(DapState::Running),
            }
        }];
        out.push(ToolbarButton {
            tool: Tool::Over,
            label: "Over",
            tip: "Step Over  F10",
            enabled: stopped,
        });
        out.push(ToolbarButton {
            tool: Tool::Into,
            label: "Into",
            tip: "Step Into  F11",
            enabled: stopped,
        });
        out.push(ToolbarButton {
            tool: Tool::Out,
            label: "Out",
            tip: "Step Out  Shift+F11",
            enabled: stopped,
        });
        out.push(ToolbarButton {
            tool: Tool::Back,
            label: "Back",
            tip: if stopped && !self.can_step_back {
                "Step Back (Alt+F10): not in this session"
            } else {
                "Step Back (Alt+F10)"
            },
            enabled: stopped && self.can_step_back,
        });
        out.push(ToolbarButton {
            tool: Tool::Reverse,
            label: "Rewind",
            tip: if stopped && !self.can_step_back {
                "Reverse Continue (Alt+F5): not in this session"
            } else {
                "Reverse Continue (Alt+F5)"
            },
            enabled: stopped && self.can_step_back,
        });
        out.push(ToolbarButton {
            tool: Tool::Restart,
            label: "Restart",
            tip: "Restart  Ctrl+Shift+F5",
            enabled: debugging,
        });
        out.push(ToolbarButton {
            tool: Tool::Stop,
            label: "Stop",
            tip: "Stop  Shift+F5",
            enabled: debugging,
        });
        out.push(ToolbarButton {
            tool: Tool::Heatmap,
            label: "Heatmap",
            tip: "Toggle Execution Heatmap (F7)",
            enabled: self.is_hidl || self.heatmap,
        });
        if self.trapped && !self.sidebar {
            out.push(ToolbarButton {
                tool: Tool::Fix,
                label: "Fix & resume",
                tip: "Swap the editor's text into the session and run again  Ctrl+S",
                enabled: true,
            });
        }
        out
    }

    fn button_width(&self, tool: Tool, label: &str) -> f32 {
        if tool == Tool::Fix {
            (label.chars().count() as f32 * 6.8 + 34.0).max(96.0)
        } else if self.icon_font.is_some() {
            28.0
        } else {
            (label.chars().count() as f32 * 6.8 + 18.0).max(28.0)
        }
    }

    fn total_width(&self) -> f32 {
        let buttons = self.buttons();
        Self::GRIP_W
            + 8.0
            + buttons
                .iter()
                .map(|b| self.button_width(b.tool, b.label) + 4.0)
                .sum::<f32>()
    }

    fn rects(&self, bounds: Rect) -> Vec<Rect> {
        if self.sidebar {
            let columns = Self::columns(bounds.width);
            return (0..9)
                .map(|slot| {
                    Rect::new(
                        bounds.x + 4.0 + (slot % columns) as f32 * 28.0,
                        bounds.y + 4.0 + (slot / columns) as f32 * 28.0,
                        28.0,
                        28.0,
                    )
                })
                .collect();
        }
        let mut x = bounds.x + Self::GRIP_W + 4.0;
        self.buttons()
            .iter()
            .map(|b| {
                let w = self.button_width(b.tool, b.label);
                let h = (bounds.height - 6.0).min(28.0);
                let y = bounds.y + (bounds.height - h) * 0.5;
                let rect = Rect::new(x, y, w, h);
                x += w + 4.0;
                rect
            })
            .collect()
    }

    fn press_hex_locals(&mut self) {
        self.view_actions.push(DebugViewAction::ToggleHexLocals);
    }

    fn press(&mut self, tool: Tool) {
        let action = match tool {
            Tool::Continue | Tool::Pause => DebugViewAction::ContinueOrPause,
            Tool::Over => DebugViewAction::StepOver,
            Tool::Into => DebugViewAction::StepIn,
            Tool::Out => DebugViewAction::StepOut,
            Tool::Back => DebugViewAction::StepBack,
            Tool::Reverse => DebugViewAction::ReverseContinue,
            Tool::Restart => DebugViewAction::Restart,
            Tool::Stop => DebugViewAction::Stop,
            Tool::Heatmap => {
                self.app_actions
                    .push(AppAction::RunCommand("hidl.toggle_heatmap".into()));
                return;
            }
            Tool::Fix => DebugViewAction::FixAndResume,
        };
        self.view_actions.push(action);
    }
}

impl Widget for DebugToolbar {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        if self.sidebar {
            Vec2::new(
                available.x,
                Self::sidebar_height(available.x, self.needs_trust),
            )
        } else {
            Vec2::new(self.total_width(), Self::HEIGHT)
        }
    }

    fn leaves_focus(&self) -> bool {
        true
    }

    fn visual_outset(&self) -> f32 {
        horizon_ui::theme::Elevation::E2.outset()
    }

    fn tooltip(&self) -> Option<&str> {
        self.hover_tip
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if self
            .trust_rect(bounds)
            .is_some_and(|rect| rect.contains(point))
        {
            return Some("Trust the workspace and start debugging (F5)".into());
        }
        self.rects(bounds)
            .iter()
            .position(|rect| rect.contains(point))
            .and_then(|index| {
                self.buttons()
                    .get(index)
                    .map(|button| crate::settings::keys_shown(button.tip))
            })
    }

    fn context_menu_at(&self, _bounds: Rect, _point: Vec2) -> Vec<horizon_ui::ContextMenuEntry> {
        use horizon_ui::ContextMenuEntry;
        if !self.sidebar {
            return Vec::new();
        }
        vec![
            ContextMenuEntry::new("copy-stack", "Copy Call Stack")
                .with_icon("copy")
                .with_enabled(self.is_stopped()),
            ContextMenuEntry::new("hex-locals", "Toggle Hex Locals").with_icon("symbol-variable"),
        ]
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        match id {
            "copy-stack" => self
                .app_actions
                .push(AppAction::RunCommand("debug.copy_call_stack".into())),
            "hex-locals" => self.press_hex_locals(),
            _ => return false,
        }
        ctx.redraw();
        true
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.hover.is_some()
            || self
                .trust_rect(bounds)
                .is_some_and(|rect| rect.contains(point))
        {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        if self.sidebar {
            ctx.canvas.fill_rect(bounds, ctx.theme.surface);
            ctx.canvas.fill_rect(
                Rect::new(bounds.x, bounds.bottom() - 1.0, bounds.width, 1.0),
                ctx.theme.hairline_strong(),
            );
        } else {
            horizon_ui::theme::paint_elevation(
                ctx.canvas,
                bounds,
                10.0,
                ctx.theme.elevated,
                horizon_ui::theme::Elevation::E2,
                ctx.theme,
            );
            // the grip: two columns of dots
            for col in 0..2 {
                for row in 0..3 {
                    ctx.canvas.rounded_rect(
                        Rect::new(
                            bounds.x + 4.0 + col as f32 * 4.0,
                            bounds.y + bounds.height * 0.5 - 7.0 + row as f32 * 5.0,
                            2.0,
                            2.0,
                        ),
                        1.0,
                        ctx.theme.muted.with_alpha(0.6),
                    );
                }
            }
        }
        for (i, (button, rect)) in self.buttons().iter().zip(self.rects(bounds)).enumerate() {
            let hovered = self.hover == Some(i) && button.enabled;
            if hovered || (button.tool == Tool::Heatmap && self.heatmap) {
                ctx.canvas
                    .rounded_rect(rect, 4.0, ctx.theme.accent.with_alpha(0.22));
            }
            let fg = if !button.enabled {
                ctx.theme.muted.with_alpha(0.45)
            } else {
                match button.tool {
                    Tool::Continue => ctx.theme.success,
                    Tool::Pause => WARN,
                    Tool::Stop => ctx.theme.danger,
                    Tool::Fix => ctx.theme.accent,
                    Tool::Restart => ctx.theme.success,
                    _ => ctx.theme.text,
                }
            };
            let icon_px = 15.0;
            let icon_only = button.tool != Tool::Fix && self.icon_font.is_some();
            let icon_entry = self
                .icon_font
                .as_ref()
                .zip(crate::theme::Theme::codicon(Self::tool_icon(button.tool)));
            if icon_only && let Some((font, ch)) = icon_entry {
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                let icon_w = font.measure(s, icon_px).x;
                ctx.canvas.text(
                    font,
                    s,
                    Vec2::new(
                        (rect.x + (rect.width - icon_w) * 0.5).round(),
                        (rect.y + (rect.height - font.line_height(icon_px)) * 0.5).round(),
                    ),
                    icon_px,
                    fg,
                );
            } else {
                let icon_gap = 5.0;
                let text_sz = ctx.font.measure(button.label, SMALL_PX);
                if let Some((font, ch)) = icon_entry {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    let icon_w = font.measure(s, 14.0).x;
                    let total_w = icon_w + icon_gap + text_sz.x;
                    let sx = (rect.x + (rect.width - total_w) * 0.5).round();
                    ctx.canvas.text(
                        font,
                        s,
                        Vec2::new(
                            sx,
                            (rect.y + (rect.height - font.line_height(14.0)) * 0.5).round(),
                        ),
                        14.0,
                        fg,
                    );
                    ctx.canvas.text(
                        ctx.font,
                        button.label,
                        Vec2::new(
                            (sx + icon_w + icon_gap).round(),
                            (rect.y + (rect.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
                        ),
                        SMALL_PX,
                        fg,
                    );
                } else {
                    ctx.canvas.text(
                        ctx.font,
                        button.label,
                        Vec2::new(
                            (rect.x + (rect.width - text_sz.x) * 0.5).round(),
                            (rect.y + (rect.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
                        ),
                        SMALL_PX,
                        fg,
                    );
                }
            }
        }
        if let Some(rect) = self.trust_rect(bounds) {
            ctx.canvas
                .rounded_rect(rect, ctx.theme.radius(5.0), ctx.theme.accent);
            let caption = "Trust & Run";
            let size = ctx.font.measure(caption, FONT_PX);
            ctx.canvas.text(
                ctx.font,
                caption,
                rect.center() - size * 0.5,
                FONT_PX,
                ctx.theme.on_accent_for(),
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let rects = self.rects(ctx.bounds);
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                if self.dragging {
                    self.drag_delta += *pos - self.last_pointer;
                    self.last_pointer = *pos;
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                let hover = rects.iter().position(|r| r.contains(*pos));
                if hover != self.hover {
                    self.hover = hover;
                    self.hover_tip = hover.and_then(|i| self.buttons().get(i).map(|b| b.tip));
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr) if ptr.button == MouseButton::Left => match ptr.phase {
                Phase::Down if ctx.bounds.contains(ptr.position) => {
                    ctx.consume();
                    if self
                        .trust_rect(ctx.bounds)
                        .is_some_and(|rect| rect.contains(ptr.position))
                    {
                        self.app_actions.push(AppAction::RunCommand(
                            "debug.trust_workspace_and_run".into(),
                        ));
                        ctx.redraw();
                    } else if let Some(i) = rects.iter().position(|r| r.contains(ptr.position)) {
                        if let Some(button) = self.buttons().get(i).copied()
                            && button.enabled
                        {
                            self.press(button.tool);
                            ctx.redraw();
                        }
                    } else if !self.sidebar && ptr.position.x <= ctx.bounds.x + Self::GRIP_W + 2.0 {
                        self.dragging = true;
                        self.last_pointer = ptr.position;
                        ctx.capture();
                    }
                }
                Phase::Up | Phase::Cancel if self.dragging => {
                    self.dragging = false;
                    ctx.release();
                    ctx.consume();
                }
                _ => {}
            },
            _ => {}
        }
    }
}

// ===========================================================================
// Time-travel scrubber
// ===========================================================================

/// The time ribbon: the retained ticks (or steps) along a track, the current one, marks for what
/// happened (prints, breakpoints, reloads, faults, key presses), and drag-to-jump
/// (`hidl/jumpToTick`). The same drag is offered to a running game as a tick to rewind to
/// ([`TimelineBar::take_engine_target`] or [`crate::tools::ribbon::TimeRibbon::take_engine_target`]).
pub struct TimelineBar {
    view: TimelineView,
    total_steps: Option<u64>,
    requested_step: Option<u64>,
    is_hidl: bool,
    stopped: bool,
    trapped: bool,
    scrub: Option<u64>,
    hover_marker: Option<String>,
    view_actions: Vec<DebugViewAction>,
    /// The ribbon's marks, copied when they change.
    marks: Vec<Mark>,
    marks_revision: u64,
    /// The ribbon shows a running game's history and no debugger's.
    engine: bool,
    engine_target: Option<u64>,
}

impl Default for TimelineBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TimelineBar {
    const HEIGHT: f32 = 40.0;

    pub fn new() -> Self {
        Self {
            view: TimelineView::default(),
            total_steps: None,
            requested_step: None,
            is_hidl: false,
            stopped: false,
            trapped: false,
            scrub: None,
            hover_marker: None,
            view_actions: Vec::new(),
            marks: Vec::new(),
            marks_revision: 0,
            engine: false,
            engine_target: None,
        }
    }

    /// Shows the history of a running game that has no debug session: the retained ticks from
    /// `oldest` to `newest`, at `current`. `None` hands the bar back to the debugger.
    pub fn show_engine(&mut self, range: Option<(u64, u64, u64)>) {
        let Some((oldest, newest, current)) = range else {
            if std::mem::take(&mut self.engine) {
                self.view = TimelineView::default();
            }
            return;
        };
        self.engine = true;
        self.total_steps = None;
        self.view.oldest = oldest;
        self.view.newest = newest.max(oldest);
        self.view.current = current;
        self.view.reverse_available = true;
    }

    /// The tick a drag asked a running game to go to since the last call.
    pub fn take_engine_target(&mut self) -> Option<u64> {
        self.engine_target.take()
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        let ribbon = tools.debug.ribbon();
        if ribbon.revision() != self.marks_revision {
            self.marks_revision = ribbon.revision();
            self.marks.clear();
            self.marks.extend(ribbon.marks().copied());
        }
        if self.engine && !tools.debug.is_debugging() {
            return;
        }
        self.engine = false;
        if self.view != *tools.debug.timeline_view() {
            self.view = tools.debug.timeline_view().clone();
        }
        self.total_steps = tools.debug.timeline_total_steps();
        self.is_hidl = tools.debug.is_hidl();
        self.stopped = tools.debug.is_stopped();
        self.trapped = tools.debug.is_trapped();
    }

    /// Whether the bar is worth showing: a HIDL session that is stopped, or a game's history.
    pub fn is_relevant(&self) -> bool {
        self.engine || (self.is_hidl && self.stopped)
    }

    pub fn drain_actions(&mut self) -> Vec<DebugViewAction> {
        std::mem::take(&mut self.view_actions)
    }

    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        if let Some(tick) = self.engine_target.take() {
            tools.debug.ribbon_mut().aim_engine(tick);
        }
        if let Some(step) = self.requested_step.take() {
            tools.debug.jump_to_step(step);
        }
        let mut out = Vec::new();
        let actions = self.drain_actions();
        apply_debug_actions(tools, actions, &mut out);
        self.sync_from_tools(tools);
        out
    }

    fn track(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x + PAD_X,
            bounds.y + bounds.height - 16.0,
            (bounds.width - 2.0 * PAD_X).max(1.0),
            6.0,
        )
    }

    /// The area that takes the pointer for scrubbing: the track with room above and below.
    fn grab(bounds: Rect) -> Rect {
        let track = Self::track(bounds);
        Rect::new(
            track.x - 4.0,
            track.y - 10.0,
            track.width + 8.0,
            track.height + 18.0,
        )
    }

    fn position_at(&self, bounds: Rect, x: f32) -> u64 {
        let track = Self::track(bounds);
        let fraction = ((x - track.x) / track.width).clamp(0.0, 1.0);
        if let Some(total) = self.total_steps {
            (fraction * total as f32).round() as u64
        } else {
            self.view.tick_at_fraction(fraction)
        }
    }

    fn current_position(&self) -> u64 {
        if self.total_steps.is_some() {
            self.view.step
        } else {
            self.view.current
        }
    }

    fn can_scrub(&self) -> bool {
        if self.engine {
            return self.view.newest > self.view.oldest;
        }
        self.stopped
            && self.total_steps.map_or_else(
                || self.view.is_scrubbable(),
                |total| total > 0 && self.view.reverse_available,
            )
    }

    /// Where a position sits along the track, 0 to 1.
    fn fraction(&self, position: u64) -> f32 {
        self.total_steps.map_or_else(
            || self.view.fraction_of(position),
            |total| (position as f32 / total.max(1) as f32).clamp(0.0, 1.0),
        )
    }

    fn request_position(&mut self, position: u64) {
        if self.total_steps.is_none() {
            // A running game follows the same drag
            self.engine_target = Some(position);
        }
        if self.engine {
            self.view.current = position;
        } else if self.total_steps.is_some() {
            self.requested_step = Some(position);
        } else {
            self.view_actions
                .push(DebugViewAction::JumpToTick(position));
        }
    }

    fn step_buttons(bounds: Rect) -> [Rect; 2] {
        let y = bounds.y + 2.0;
        [
            Rect::new(bounds.right() - 60.0, y, 24.0, 20.0),
            Rect::new(bounds.right() - 34.0, y, 24.0, 20.0),
        ]
    }

    fn adjacent_tick(&self, forward: bool) -> Option<u64> {
        if !self.can_scrub() {
            return None;
        }
        let current = self.scrub.unwrap_or_else(|| self.current_position());
        if let Some(total) = self.total_steps {
            return if forward {
                (current < total).then_some(current.saturating_add(1))
            } else {
                current.checked_sub(1)
            };
        }
        if self.engine {
            return if forward {
                (current < self.view.newest).then(|| current + 1)
            } else {
                (current > self.view.oldest).then(|| current - 1)
            };
        }
        let ticks = self.view.ticks.iter().copied();
        if forward {
            ticks
                .filter(|&tick| tick > current)
                .min()
                .or_else(|| (self.view.newest > current).then_some(self.view.newest))
        } else {
            ticks
                .filter(|&tick| tick < current)
                .max()
                .or_else(|| (self.view.oldest < current).then_some(self.view.oldest))
        }
    }

    fn fault_buttons(bounds: Rect) -> [(Rect, &'static str, DebugViewAction); 3] {
        let h = 20.0;
        let y = bounds.y + 3.0;
        let stop_r = Rect::new(bounds.right() - PAD_X - 48.0, y, 48.0, h);
        let fix_r = Rect::new(stop_r.x - 6.0 - 94.0, y, 94.0, h);
        let back_r = Rect::new(fix_r.x - 6.0 - 78.0, y, 78.0, h);
        [
            (back_r, "Step Back", DebugViewAction::StepBack),
            (fix_r, "Fix & Resume", DebugViewAction::FixAndResume),
            (stop_r, "Stop", DebugViewAction::Stop),
        ]
    }

    /// The mark under `x` on the track, and what to call it.
    fn mark_at(&self, track: Rect, x: f32) -> Option<String> {
        self.marks
            .iter()
            .rev()
            .find(|mark| (track.x + self.fraction(mark.position) * track.width - x).abs() <= 4.0)
            .map(|mark| {
                let unit = if self.total_steps.is_some() {
                    "step"
                } else {
                    "tick"
                };
                format!("{unit} {}: {}", mark.position, mark.kind.label())
            })
    }

    fn mark_color(kind: MarkKind, theme: &Theme) -> Color {
        match kind {
            MarkKind::Key => theme.muted,
            MarkKind::Print => theme.text_dim(),
            MarkKind::Reload => theme.accent,
            MarkKind::Breakpoint => WARN,
            MarkKind::Crash => theme.danger,
        }
    }

    fn marker_color(kind: MarkerKind, theme: &Theme) -> Color {
        match kind {
            MarkerKind::Reload => theme.accent,
            MarkerKind::Diverged => WARN,
            MarkerKind::Other => theme.muted,
        }
    }
}

impl Widget for TimelineBar {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(200.0), Self::HEIGHT)
    }

    fn leaves_focus(&self) -> bool {
        true
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let tip = if self.trapped && bounds.width >= 440.0 {
            Self::fault_buttons(bounds)
                .into_iter()
                .find_map(|(rect, text, action)| {
                    rect.contains(point).then_some(match action {
                        DebugViewAction::StepBack => "Step Back (Alt+F10)",
                        DebugViewAction::Stop => "Stop (Shift+F5)",
                        _ => text,
                    })
                })
        } else {
            Self::step_buttons(bounds)
                .iter()
                .position(|rect| rect.contains(point))
                .map(|index| {
                    if index == 0 {
                        if self.total_steps.is_some() {
                            "Previous step"
                        } else {
                            "Previous retained tick"
                        }
                    } else {
                        if self.total_steps.is_some() {
                            "Next step"
                        } else {
                            "Next retained tick"
                        }
                    }
                })
        };
        tip.map(str::to_owned).or_else(|| {
            Self::grab(bounds).contains(point).then(|| {
                self.hover_marker
                    .clone()
                    .unwrap_or_else(|| "Drag to jump to a retained tick".into())
            })
        })
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.trapped
            && bounds.width >= 440.0
            && Self::fault_buttons(bounds)
                .iter()
                .any(|(r, _, _)| r.contains(point))
        {
            return Some(Cursor::Pointer);
        }
        ((self.stopped || self.engine)
            && self.can_scrub()
            && (Self::grab(bounds).contains(point)
                || Self::step_buttons(bounds)
                    .iter()
                    .any(|rect| rect.contains(point))))
        .then_some(Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        let rewound = !self.trapped
            && self
                .total_steps
                .map_or_else(|| self.view.is_rewound(), |total| self.view.step < total);
        let tint_bg = if self.trapped {
            ctx.theme.danger.with_alpha(0.10)
        } else if rewound {
            ctx.theme.info().with_alpha(0.10)
        } else {
            ctx.theme.surface
        };
        ctx.canvas.fill_rect(bounds, ctx.theme.surface);
        if self.trapped || rewound {
            ctx.canvas.fill_rect(bounds, tint_bg);
        }
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + bounds.height - 1.0, bounds.width, 1.0),
            if self.trapped {
                ctx.theme.danger.with_alpha(0.55)
            } else if rewound {
                ctx.theme.info().with_alpha(0.50)
            } else {
                ctx.theme.border
            },
        );

        let current = self.scrub.unwrap_or_else(|| self.current_position());
        let past = if rewound { "  \u{b7}  in the past" } else { "" };
        let headline = if let Some(total) = self.total_steps {
            format!("Step {current} / {total}{past}")
        } else if self.engine || self.view.is_scrubbable() {
            format!("Tick {current} / {}{past}", self.view.newest)
        } else {
            self.view.badge_label()
        };
        let headline_color = if self.trapped {
            ctx.theme.danger
        } else if rewound || self.scrub.is_some() {
            ctx.theme.info()
        } else {
            ctx.theme.text
        };
        let hfont = if self.trapped || rewound {
            ctx.font.semibold()
        } else {
            ctx.font.clone()
        };
        ctx.canvas.text(
            &hfont,
            &headline,
            Vec2::new(bounds.x + PAD_X, bounds.y + 4.0),
            SMALL_PX,
            headline_color,
        );

        if self.trapped && bounds.width >= 440.0 {
            for (rect, label, act) in Self::fault_buttons(bounds) {
                let (bg, fg) = match act {
                    DebugViewAction::FixAndResume => (ctx.theme.accent, ctx.theme.on_accent),
                    DebugViewAction::Stop => (ctx.theme.danger.with_alpha(0.22), ctx.theme.danger),
                    _ => (ctx.theme.elevated, ctx.theme.text),
                };
                ctx.canvas.rounded_rect(rect, 5.0, bg);
                let tw = ctx.font.measure(label, SMALL_PX).x;
                ctx.canvas.text(
                    ctx.font,
                    label,
                    Vec2::new(
                        (rect.x + (rect.width - tw) * 0.5).round(),
                        (rect.y + (rect.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
                    ),
                    SMALL_PX,
                    fg,
                );
            }
        } else {
            for (index, rect) in Self::step_buttons(bounds).into_iter().enumerate() {
                let enabled = self.adjacent_tick(index == 1).is_some();
                small_button(
                    ctx.canvas,
                    ctx.font,
                    ctx.theme,
                    rect,
                    if index == 0 { "<" } else { ">" },
                    enabled,
                    false,
                );
            }
        }

        let track = Self::track(bounds);
        ctx.canvas.rounded_rect(track, 3.0, ctx.theme.border);
        if !self.can_scrub() {
            return;
        }

        let progress = self.fraction(current);
        let now_x = track.x + progress * track.width;
        ctx.canvas.rounded_rect(
            Rect::new(track.x, track.y, (now_x - track.x).max(0.0), track.height),
            3.0,
            ctx.theme.accent.with_alpha(0.45),
        );
        // retained ticks
        for tick in &self.view.ticks {
            let x = track.x + self.view.fraction_of(*tick) * track.width;
            ctx.canvas.fill_rect(
                Rect::new(x, track.y + track.height, 1.0, 3.0),
                ctx.theme.muted.with_alpha(0.55),
            );
        }
        // markers
        for marker in &self.view.markers {
            let x = track.x + marker.fraction * track.width;
            ctx.canvas.rounded_rect(
                Rect::new(x - 2.0, track.y - 5.0, 4.0, track.height + 10.0),
                1.5,
                Self::marker_color(marker.kind, ctx.theme),
            );
        }
        // what happened: a fault stands taller than the rest, a key press sits under the track
        for mark in &self.marks {
            let x = track.x + self.fraction(mark.position) * track.width;
            let rect = match mark.kind {
                MarkKind::Crash => Rect::new(x - 1.5, track.y - 8.0, 3.0, track.height + 16.0),
                MarkKind::Key => Rect::new(x - 1.0, track.y + track.height + 2.0, 2.0, 4.0),
                MarkKind::Print => Rect::new(x - 1.0, track.y - 5.0, 2.0, 4.0),
                MarkKind::Reload | MarkKind::Breakpoint => {
                    Rect::new(x - 2.5, track.y - 6.0, 5.0, 5.0)
                }
            };
            let radius = if mark.kind == MarkKind::Breakpoint {
                2.5
            } else {
                1.0
            };
            ctx.canvas
                .rounded_rect(rect, radius, Self::mark_color(mark.kind, ctx.theme));
        }
        ctx.canvas.rounded_rect(
            Rect::new(now_x - 5.0, track.center().y - 5.0, 10.0, 10.0),
            5.0,
            ctx.theme.accent,
        );
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                if let Some(prev) = self.scrub {
                    let next = self.position_at(bounds, pos.x);
                    if next != prev {
                        self.scrub = Some(next);
                        // Live scrub: jump as the user drags so variables & editor update immediately.
                        self.request_position(next);
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                let track = Self::track(bounds);
                let hovered = if Self::grab(bounds).contains(*pos) {
                    self.view
                        .markers
                        .iter()
                        .find(|m| (track.x + m.fraction * track.width - pos.x).abs() <= 4.0)
                        .map(|m| m.describe())
                        .or_else(|| self.mark_at(track, pos.x))
                } else {
                    None
                };
                if hovered != self.hover_marker {
                    self.hover_marker = hovered;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr) if ptr.button == MouseButton::Left => match ptr.phase {
                Phase::Down
                    if self.trapped
                        && bounds.width >= 440.0
                        && Self::fault_buttons(bounds)
                            .iter()
                            .any(|(r, _, _)| r.contains(ptr.position)) =>
                {
                    if let Some((_, _, act)) = Self::fault_buttons(bounds)
                        .into_iter()
                        .find(|(r, _, _)| r.contains(ptr.position))
                    {
                        self.view_actions.push(act);
                    }
                    ctx.consume();
                    ctx.redraw();
                }
                Phase::Down
                    if !(self.trapped && bounds.width >= 440.0)
                        && let Some(index) = Self::step_buttons(bounds)
                            .iter()
                            .position(|rect| rect.contains(ptr.position)) =>
                {
                    if let Some(tick) = self.adjacent_tick(index == 1) {
                        self.request_position(tick);
                    }
                    ctx.consume();
                    ctx.redraw();
                }
                Phase::Down
                    if Self::grab(bounds).contains(ptr.position)
                        && (self.stopped || self.engine)
                        && self.can_scrub() =>
                {
                    let tick = self.position_at(bounds, ptr.position.x);
                    self.scrub = Some(tick);
                    if tick != self.current_position() {
                        self.request_position(tick);
                    }
                    ctx.capture();
                    ctx.consume();
                    ctx.redraw();
                }
                Phase::Down
                    if bounds.contains(ptr.position) && ptr.position.y < Self::grab(bounds).y =>
                {
                    // the headline asks the adapter again
                    self.view_actions.push(DebugViewAction::RefreshTimeline);
                    ctx.consume();
                }
                Phase::Up | Phase::Cancel if self.scrub.is_some() => {
                    let previous = self.scrub.take();
                    if ptr.phase == Phase::Up {
                        let tick = self.position_at(bounds, ptr.position.x);
                        if previous != Some(tick) {
                            self.request_position(tick);
                        }
                    }
                    ctx.release();
                    ctx.consume();
                    ctx.redraw();
                }
                _ => {}
            },
            _ => {}
        }
    }
}

// ===========================================================================
// Debug console (REPL)
// ===========================================================================

/// The debug console: the log of what was evaluated and what the program and the adapter wrote,
/// with a prompt. A line is an expression for the selected frame; a line that starts with a colon
/// is a console command (`:help`, `:back`, `:jump 12`, `:fix`, `:patch n + 1`, `:abandon`).
pub struct DebugConsolePanel {
    entries: Vec<ConsoleEntry>,
    history: Vec<String>,
    text: String,
    revision: u64,
    stopped: bool,
    input: InputLine,
    hist_cursor: Option<usize>,
    draft: String,
    scroll_y: f32,
    follow: bool,
    hover_btn: Option<usize>,
    view_actions: Vec<DebugViewAction>,
}

impl Default for DebugConsolePanel {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugConsolePanel {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            history: Vec::new(),
            text: String::new(),
            revision: u64::MAX,
            stopped: false,
            input: InputLine::default(),
            hist_cursor: None,
            draft: String::new(),
            scroll_y: 0.0,
            follow: true,
            hover_btn: None,
            view_actions: Vec::new(),
        }
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        let console = tools.debug.console();
        self.stopped = tools.debug.is_stopped();
        super::views::copy_if_changed(&mut self.history, console.history());
        if console.revision() != self.revision {
            self.revision = console.revision();
            let mut expanded = Vec::new();
            for entry in console.entries() {
                let normalized = entry.text.replace("\r\n", "\n").replace('\r', "\n");
                for part in normalized.split('\n') {
                    let clean: String = part
                        .chars()
                        .flat_map(|c| match c {
                            '\t' => vec![' ', ' ', ' ', ' '],
                            c if c.is_control() => vec![],
                            c => vec![c],
                        })
                        .collect();
                    let mut cloned = entry.clone();
                    cloned.text = clean;
                    expanded.push(cloned);
                }
            }
            self.entries = expanded;
            self.text = console.text();
            if self.follow {
                self.scroll_y = f32::MAX;
            }
        }
    }

    pub fn drain_actions(&mut self) -> Vec<DebugViewAction> {
        std::mem::take(&mut self.view_actions)
    }

    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        let mut out = Vec::new();
        let actions = self.drain_actions();
        apply_debug_actions(tools, actions, &mut out);
        self.sync_from_tools(tools);
        out
    }

    fn log_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + HEADER_H,
            bounds.width,
            (bounds.height - HEADER_H - INPUT_H).max(0.0),
        )
    }

    fn input_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + bounds.height - INPUT_H,
            bounds.width,
            INPUT_H,
        )
    }

    fn button_rects(bounds: Rect) -> [Rect; 2] {
        let w = 44.0;
        let y = bounds.y + 3.0;
        let h = HEADER_H - 6.0;
        [
            Rect::new(bounds.x + bounds.width - 2.0 * w - 16.0, y, w, h),
            Rect::new(bounds.x + bounds.width - w - 10.0, y, w, h),
        ]
    }

    fn max_scroll(&self, log: Rect) -> f32 {
        (self.entries.len() as f32 * LOG_ROW_H - log.height).max(0.0)
    }

    fn submit(&mut self) {
        let line = self.input.take();
        self.hist_cursor = None;
        self.draft.clear();
        if line.trim().is_empty() {
            return;
        }
        self.follow = true;
        self.scroll_y = f32::MAX;
        self.view_actions.push(DebugViewAction::SubmitConsole(line));
    }

    fn history_up(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.hist_cursor {
            None => {
                self.draft = self.input.text.clone();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(at) => at - 1,
        };
        self.hist_cursor = Some(next);
        if let Some(line) = self.history.get(next) {
            self.input.set(line.clone());
        }
    }

    fn history_down(&mut self) {
        let Some(at) = self.hist_cursor else {
            return;
        };
        if at + 1 < self.history.len() {
            self.hist_cursor = Some(at + 1);
            if let Some(line) = self.history.get(at + 1) {
                self.input.set(line.clone());
            }
        } else {
            self.hist_cursor = None;
            let draft = std::mem::take(&mut self.draft);
            self.input.set(draft);
        }
    }

    fn entry_color(kind: ConsoleEntryKind, theme: &Theme) -> Color {
        match kind {
            ConsoleEntryKind::Input => theme.accent,
            ConsoleEntryKind::Result => theme.text,
            ConsoleEntryKind::Error => theme.danger,
            ConsoleEntryKind::Info => theme.muted,
            ConsoleEntryKind::Output => theme.text.with_alpha(0.85),
        }
    }
}

impl Widget for DebugConsolePanel {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(240.0), available.y.max(120.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if Self::input_rect(bounds).contains(point) {
            Some(Cursor::Text)
        } else if Self::button_rects(bounds).iter().any(|r| r.contains(point)) {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);

        // header
        let header = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        ctx.canvas.fill_rect(header, ctx.theme.surface);
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + HEADER_H - 1.0, bounds.width, 1.0),
            ctx.theme.border,
        );
        let title = if self.stopped {
            "DEBUG CONSOLE"
        } else {
            "DEBUG CONSOLE  (the program is not stopped: expressions wait)"
        };
        ctx.canvas.text(
            &ctx.font.semibold(),
            title,
            Vec2::new(bounds.x + PAD_X, bounds.y + 7.0),
            SMALL_PX,
            ctx.theme.muted,
        );
        for (i, (rect, label)) in Self::button_rects(bounds)
            .iter()
            .zip(["Copy", "Clear"])
            .enumerate()
        {
            small_button(
                ctx.canvas,
                ctx.font,
                ctx.theme,
                *rect,
                label,
                true,
                self.hover_btn == Some(i),
            );
        }

        // log
        let log = Self::log_rect(bounds);
        let scroll = self.scroll_y.clamp(0.0, self.max_scroll(log));
        ctx.canvas.clipped(log, |c| {
            if self.entries.is_empty() {
                c.text(
                    ctx.font,
                    "Type an expression, or :help",
                    Vec2::new(log.x + PAD_X, log.y + 4.0),
                    SMALL_PX,
                    ctx.theme.muted,
                );
            }
            let mut y = log.y - scroll;
            for entry in &self.entries {
                let row_y = y;
                y += LOG_ROW_H;
                if row_y + LOG_ROW_H < log.y || row_y > log.y + log.height {
                    continue;
                }
                let prefix = match entry.kind {
                    ConsoleEntryKind::Input => "> ",
                    ConsoleEntryKind::Result => "< ",
                    _ => "  ",
                };
                c.text(
                    ctx.font,
                    &format!("{prefix}{}", entry.text),
                    Vec2::new(log.x + PAD_X, row_y + 2.0),
                    FONT_PX,
                    Self::entry_color(entry.kind, ctx.theme),
                );
            }
        });

        paint_input(
            ctx.canvas,
            ctx.font,
            ctx.theme,
            Self::input_rect(bounds),
            ">",
            &self.input,
            ctx.focused,
        );
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        let log = Self::log_rect(bounds);
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let hover = Self::button_rects(bounds)
                    .iter()
                    .position(|r| r.contains(*pos));
                if hover != self.hover_btn {
                    self.hover_btn = hover;
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if bounds.contains(event.mouse) => {
                let max = self.max_scroll(log);
                let delta = scroll.pixels(Vec2::new(log.width, log.height)).y;
                self.scroll_y = (self.scroll_y.min(max) - delta).clamp(0.0, max);
                self.follow = self.scroll_y >= max - 1.0;
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                if !bounds.contains(ptr.position) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                match Self::button_rects(bounds)
                    .iter()
                    .position(|r| r.contains(ptr.position))
                {
                    Some(0) => ctx.copy_text(self.text.clone()),
                    Some(1) => self.view_actions.push(DebugViewAction::ClearConsole),
                    _ => {}
                }
                ctx.redraw();
            }
            InputEvent::Key {
                key, down: true, ..
            } => {
                match *key {
                    Key::Enter | Key::KeypadEnter => self.submit(),
                    Key::Escape if self.input.text.is_empty() => return,
                    Key::Escape => {
                        self.input.take();
                        self.hist_cursor = None;
                    }
                    Key::Up => self.history_up(),
                    Key::Down => self.history_down(),
                    Key::PageUp => {
                        let max = self.max_scroll(log);
                        self.scroll_y = (self.scroll_y.min(max) - log.height).max(0.0);
                        self.follow = false;
                    }
                    Key::PageDown => {
                        let max = self.max_scroll(log);
                        self.scroll_y = (self.scroll_y.min(max) + log.height).min(max);
                        self.follow = self.scroll_y >= max - 1.0;
                    }
                    other => {
                        if !edit_key(&mut self.input, other) {
                            return;
                        }
                    }
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                self.input.insert(text.lines().next().unwrap_or(""));
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

// ===========================================================================
// HIDL values pane
// ===========================================================================

/// What the values pane asks of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValuesViewAction {
    /// Open or close a node; opening asks the debugger for its children.
    Toggle(i32),
    /// Ask again (the variables of the stopped frame, and `hidl/liveValues`).
    Refresh,
    /// Ask which statement last wrote this value.
    Why(String),
}

/// The HIDL Values inspector of C# Hex: the values of the running (or stopped) HIDL program as a
/// tree, the ones that changed since the last stop marked. It shows the stopped session's
/// variables, and `hidl/liveValues` as soon as the server has a session to answer from.
pub struct HidlValuesPanel {
    rows: Vec<ValueRow>,
    icon_font: Option<Font>,
    status: String,
    text: String,
    revision: u64,
    scroll_y: f32,
    hover_row: Option<usize>,
    hover_btn: Option<usize>,
    value_actions: Vec<ValuesViewAction>,
}

impl Default for HidlValuesPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl HidlValuesPanel {
    const ROW_H: f32 = 20.0;

    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            icon_font: None,
            status: String::new(),
            text: String::new(),
            revision: u64::MAX,
            scroll_y: 0.0,
            hover_row: None,
            hover_btn: None,
            value_actions: Vec::new(),
        }
    }

    pub(crate) fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    pub fn sync_from_tools(&mut self, tools: &Tools) {
        let values = &tools.hidl_values;
        self.status = values.status();
        if values.revision() != self.revision {
            self.revision = values.revision();
            self.rows = values.rows().to_vec();
            self.text = values.text();
        }
    }

    pub fn drain_actions(&mut self) -> Vec<ValuesViewAction> {
        std::mem::take(&mut self.value_actions)
    }

    /// Runs what was asked; returns what the host has to do (a refresh is the command
    /// `hidl.live_values`).
    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        let mut out = Vec::new();
        for action in self.drain_actions() {
            match action {
                ValuesViewAction::Toggle(reference) => {
                    if tools.hidl_values.toggle(reference) {
                        let _ = tools.debug.request_variables(reference);
                    }
                    tools.refresh_hidl_values();
                }
                ValuesViewAction::Refresh => {
                    tools.refresh_hidl_values();
                    out.push(AppAction::RunCommand("hidl.live_values".to_owned()));
                }
                ValuesViewAction::Why(name) => {
                    if let Err(err) = tools.debug.ask_why(&name) {
                        out.push(AppAction::StatusMessage {
                            text: err,
                            is_error: false,
                        });
                    }
                }
            }
        }
        self.sync_from_tools(tools);
        out
    }

    fn list_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + HEADER_H,
            bounds.width,
            (bounds.height - HEADER_H).max(0.0),
        )
    }

    fn button_rects(bounds: Rect) -> [Rect; 2] {
        let w = 52.0;
        let y = bounds.y + 3.0;
        let h = HEADER_H - 6.0;
        [
            Rect::new(bounds.x + bounds.width - 2.0 * w - 16.0, y, w, h),
            Rect::new(bounds.x + bounds.width - w - 10.0, y, w, h),
        ]
    }

    fn max_scroll(&self, list: Rect) -> f32 {
        (self.rows.len() as f32 * Self::ROW_H - list.height).max(0.0)
    }
}

impl Widget for HidlValuesPanel {
    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(120.0))
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        (self.hover_row.is_some() || self.hover_btn.is_some()).then_some(Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);
        let header = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        ctx.canvas.fill_rect(header, ctx.theme.surface);
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y + HEADER_H - 1.0, bounds.width, 1.0),
            ctx.theme.border,
        );
        ctx.canvas.text(
            &ctx.font.semibold(),
            &format!("HIDL VALUES  {}", self.status),
            Vec2::new(bounds.x + PAD_X, bounds.y + 7.0),
            SMALL_PX,
            ctx.theme.muted,
        );
        for (i, (rect, label)) in Self::button_rects(bounds)
            .iter()
            .zip(["Refresh", "Copy"])
            .enumerate()
        {
            small_button(
                ctx.canvas,
                ctx.font,
                ctx.theme,
                *rect,
                label,
                true,
                self.hover_btn == Some(i),
            );
        }

        let list = Self::list_rect(bounds);
        let scroll = self.scroll_y.clamp(0.0, self.max_scroll(list));
        ctx.canvas.clipped(list, |c| {
            if self.rows.is_empty() {
                c.text(
                    ctx.font,
                    "No values yet. Stop the program, or run it with a HIDL server attached.",
                    Vec2::new(list.x + PAD_X, list.y + 4.0),
                    SMALL_PX,
                    ctx.theme.muted,
                );
            }
            let mut y = list.y - scroll;
            for (idx, row) in self.rows.iter().enumerate() {
                let row_rect = Rect::new(list.x, y, list.width, Self::ROW_H);
                y += Self::ROW_H;
                if row_rect.y + row_rect.height < list.y || row_rect.y > list.y + list.height {
                    continue;
                }
                if self.hover_row == Some(idx) {
                    c.rounded_rect(
                        row_rect,
                        ctx.theme.radius(4.0),
                        ctx.theme.accent.with_alpha(0.22),
                    );
                }
                if row.changed {
                    c.fill_rect(
                        Rect::new(row_rect.x, row_rect.y + 2.0, 2.5, Self::ROW_H - 4.0),
                        WARN,
                    );
                }
                let x = row_rect.x + 14.0 + row.depth as f32 * INDENT_W;
                let chevron = if row.expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                };
                if row.reference > 0
                    && let Some(font) = &self.icon_font
                    && let Some(icon) = crate::theme::Theme::codicon(chevron)
                {
                    let mut bytes = [0; 4];
                    c.text(
                        font,
                        icon.encode_utf8(&mut bytes),
                        Vec2::new(
                            x - 12.0,
                            row_rect.y + (Self::ROW_H - font.line_height(SMALL_PX)) * 0.5,
                        ),
                        SMALL_PX,
                        ctx.theme.text,
                    );
                }
                let line = row.line();
                c.text(
                    ctx.font,
                    &line,
                    Vec2::new(x, row_rect.y + 3.0),
                    FONT_PX,
                    if is_unset(&row.value, row.type_name.as_deref()) {
                        ctx.theme.muted
                    } else {
                        ctx.theme.text
                    },
                );
                if let Some(ty) = row.type_name.as_deref().filter(|t| !t.is_empty()) {
                    let tw = ctx.font.measure(&line, FONT_PX).x;
                    c.text(
                        ctx.font,
                        ty,
                        Vec2::new(x + tw + 8.0, row_rect.y + 4.0),
                        SMALL_PX,
                        ctx.theme.muted,
                    );
                }
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        let list = Self::list_rect(bounds);
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let btn = Self::button_rects(bounds)
                    .iter()
                    .position(|r| r.contains(*pos));
                let row = if list.contains(*pos) {
                    let idx = ((pos.y - list.y + self.scroll_y) / Self::ROW_H).floor() as isize;
                    (idx >= 0 && (idx as usize) < self.rows.len()).then_some(idx as usize)
                } else {
                    None
                };
                if btn != self.hover_btn || row != self.hover_row {
                    self.hover_btn = btn;
                    self.hover_row = row;
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if list.contains(event.mouse) => {
                let max = self.max_scroll(list);
                let delta = scroll.pixels(Vec2::new(list.width, list.height)).y;
                self.scroll_y = (self.scroll_y - delta).clamp(0.0, max);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                if !bounds.contains(ptr.position) {
                    return;
                }
                ctx.consume();
                match Self::button_rects(bounds)
                    .iter()
                    .position(|r| r.contains(ptr.position))
                {
                    Some(0) => self.value_actions.push(ValuesViewAction::Refresh),
                    Some(1) => ctx.copy_text(self.text.clone()),
                    _ => {
                        if list.contains(ptr.position) {
                            let idx = ((ptr.position.y - list.y + self.scroll_y) / Self::ROW_H)
                                .floor() as isize;
                            if idx >= 0
                                && let Some(row) = self.rows.get(idx as usize)
                            {
                                self.value_actions.push(if row.reference > 0 {
                                    ValuesViewAction::Toggle(row.reference)
                                } else {
                                    // The path starts with the scope, which is no part of the name
                                    let name = row.path.split_once('/').map_or_else(
                                        || row.path.clone(),
                                        |(_, rest)| rest.to_owned(),
                                    );
                                    ValuesViewAction::Why(name.replace('/', ".").replace(".[", "["))
                                });
                            }
                        }
                    }
                }
                ctx.redraw();
            }
            _ => {}
        }
    }
}

// ===========================================================================
// Floating expandable DataTip hover inspector
// ===========================================================================

const GLASS_BG: Color = Color {
    r: 0.11,
    g: 0.125,
    b: 0.155,
    a: 0.97,
};
const HAIRLINE: Color = Color {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 0.10,
};
const SHADOW: Color = Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.42,
};

/// One row inside [`DataTipCard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataTipRow {
    pub name: String,
    pub value: String,
    pub type_name: String,
    pub variables_reference: i32,
    pub depth: usize,
    pub expanded: bool,
}

/// Actions emitted by [`DataTipCard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataTipAction {
    Close,
    Expand(i32),
    PinWatch(String),
    /// Jumps back toward the step/line that last changed this expression (`history` button).
    WhyDidChange(String),
    SetValue {
        name: String,
        value: String,
        variables_reference: i32,
    },
}

/// Floating expandable debug hover inspector anchored near the hovered symbol.
pub struct DataTipCard {
    expression: String,
    root_value: String,
    type_name: String,
    root_ref: i32,
    rows: Vec<DataTipRow>,
    anchor: Vec2,
    icon_font: Option<Font>,
    editing_row: Option<usize>,
    edit_input: InputLine,
    hover_row: Option<usize>,
    hover_pin: bool,
    hover_close: bool,
    actions: Vec<DataTipAction>,
}

impl Default for DataTipCard {
    fn default() -> Self {
        Self::new()
    }
}

impl DataTipCard {
    const WIDTH: f32 = 340.0;
    const HEADER_H: f32 = 30.0;
    const ROW_H: f32 = 24.0;
    const MAX_ROWS: usize = 10;

    pub fn new() -> Self {
        Self {
            expression: String::new(),
            root_value: String::new(),
            type_name: String::new(),
            root_ref: 0,
            rows: Vec::new(),
            anchor: Vec2::ZERO,
            icon_font: None,
            editing_row: None,
            edit_input: InputLine::default(),
            hover_row: None,
            hover_pin: false,
            hover_close: false,
            actions: Vec::new(),
        }
    }

    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    pub fn show(
        &mut self,
        expression: impl Into<String>,
        value: impl Into<String>,
        type_name: impl Into<String>,
        variables_reference: i32,
        anchor: Vec2,
    ) {
        self.expression = expression.into();
        self.root_value = value.into();
        self.type_name = type_name.into();
        self.root_ref = variables_reference;
        self.anchor = anchor;
        self.editing_row = None;
    }

    pub fn set_rows(&mut self, rows: Vec<DataTipRow>) {
        self.rows = rows;
    }

    pub fn drain_actions(&mut self) -> Vec<DataTipAction> {
        std::mem::take(&mut self.actions)
    }

    fn card_rect(&self, viewport: Rect) -> Rect {
        let shown = self.rows.len().min(Self::MAX_ROWS);
        let h = Self::HEADER_H + 8.0 + (shown as f32) * Self::ROW_H + 6.0;
        let w = Self::WIDTH.min((viewport.width - 16.0).max(180.0));
        let x = self.anchor.x.clamp(
            viewport.x + 8.0,
            (viewport.x + viewport.width - w - 8.0).max(viewport.x + 8.0),
        );
        let y = if self.anchor.y + 22.0 + h <= viewport.y + viewport.height - 8.0 {
            self.anchor.y + 22.0
        } else {
            (self.anchor.y - h - 6.0).max(viewport.y + 8.0)
        };
        Rect::new(x, y, w, h)
    }

    fn draw_icon(&self, ctx: &mut Paint<'_>, name: &str, pos: Vec2, px: f32, color: Color) {
        if let (Some(font), Some(ch)) =
            (self.icon_font.as_ref(), crate::theme::Theme::codicon(name))
        {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            ctx.canvas.text(font, s, pos, px, color);
        }
    }
}

impl Widget for DataTipCard {
    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.expression.is_empty() {
            return None;
        }
        let card = self.card_rect(bounds);
        if !card.contains(point) {
            return None;
        }
        let why_r = Rect::new(card.x + card.width - 80.0, card.y + 4.0, 22.0, 22.0);
        let pin_r = Rect::new(card.x + card.width - 54.0, card.y + 4.0, 22.0, 22.0);
        let close_r = Rect::new(card.x + card.width - 28.0, card.y + 4.0, 22.0, 22.0);
        if why_r.contains(point) || pin_r.contains(point) || close_r.contains(point) {
            return Some(Cursor::Pointer);
        }
        if point.y > card.y + Self::HEADER_H + 5.0 {
            // a row expands (a structure) or edits (a value): both are clicks
            let idx = ((point.y - (card.y + Self::HEADER_H + 5.0)) / Self::ROW_H).floor() as isize;
            if idx >= 0 && (idx as usize) < self.rows.len().min(Self::MAX_ROWS) {
                return Some(Cursor::Pointer);
            }
        } else if self.root_ref > 0 {
            return Some(Cursor::Pointer);
        }
        None
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn visual_outset(&self) -> f32 {
        horizon_ui::theme::Elevation::E2.outset()
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        if self.expression.is_empty() {
            return;
        }
        let card = self.card_rect(ctx.viewport);
        horizon_ui::theme::paint_elevation(
            ctx.canvas,
            card,
            10.0,
            ctx.theme.floating(),
            horizon_ui::theme::Elevation::E2,
            ctx.theme,
        );

        // Header: expression = value + type + history ("Why did this change?") + pin + close
        let why_r = Rect::new(card.x + card.width - 80.0, card.y + 4.0, 22.0, 22.0);
        let pin_r = Rect::new(card.x + card.width - 54.0, card.y + 4.0, 22.0, 22.0);
        let close_r = Rect::new(card.x + card.width - 28.0, card.y + 4.0, 22.0, 22.0);
        if self.hover_pin {
            ctx.canvas.rounded_rect(pin_r, 4.0, ctx.theme.hover);
        }
        if self.hover_close {
            ctx.canvas.rounded_rect(close_r, 4.0, ctx.theme.hover);
        }
        let icon_pos = |name: &str, r: Rect, px: f32| -> Vec2 {
            if let (Some(font), Some(ch)) =
                (self.icon_font.as_ref(), crate::theme::Theme::codicon(name))
            {
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                let mw = font.measure(s, px).x;
                Vec2::new(
                    (r.x + (r.width - mw) * 0.5).round(),
                    (r.y + (r.height - font.line_height(px)) * 0.5).round(),
                )
            } else {
                Vec2::new(r.x + 4.0, r.y + 4.0)
            }
        };
        self.draw_icon(
            ctx,
            "history",
            icon_pos("history", why_r, 13.0),
            13.0,
            ctx.theme.info(),
        );
        self.draw_icon(
            ctx,
            "pin",
            icon_pos("pin", pin_r, 13.0),
            13.0,
            if self.hover_pin {
                ctx.theme.accent
            } else {
                ctx.theme.muted
            },
        );
        self.draw_icon(
            ctx,
            "close",
            icon_pos("close", close_r, 13.0),
            13.0,
            if self.hover_close {
                ctx.theme.text
            } else {
                ctx.theme.muted
            },
        );
        ctx.canvas.fill_rect(
            Rect::new(card.x, card.y + Self::HEADER_H, card.width, 1.0),
            HAIRLINE,
        );

        let title = if self.type_name.is_empty() {
            format!("{} = {}", self.expression, self.root_value)
        } else {
            format!(
                "{} = {}  ({})",
                self.expression, self.root_value, self.type_name
            )
        };
        let clip = Rect::new(
            card.x + 14.0,
            card.y,
            (card.width - 100.0).max(40.0),
            Self::HEADER_H,
        );
        ctx.canvas.clipped(clip, |c| {
            c.text(
                ctx.font,
                &title,
                Vec2::new(card.x + 14.0, card.y + 8.0),
                FONT_PX,
                ctx.theme.text,
            );
        });

        // Child rows
        for (i, row) in self.rows.iter().take(Self::MAX_ROWS).enumerate() {
            let ry = card.y + Self::HEADER_H + 5.0 + i as f32 * Self::ROW_H;
            let row_r = Rect::new(card.x + 4.0, ry, card.width - 8.0, Self::ROW_H);
            if self.hover_row == Some(i) {
                ctx.canvas.rounded_rect(row_r, 4.0, ctx.theme.hover);
            }
            let x = row_r.x + 12.0 + row.depth as f32 * INDENT_W;
            if row.variables_reference > 0 {
                let icon = if row.expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                };
                self.draw_icon(
                    ctx,
                    icon,
                    Vec2::new(x - 2.0, ry + 5.0),
                    12.0,
                    ctx.theme.muted,
                );
            }
            let text_x = x + 16.0;
            if self.editing_row == Some(i) {
                paint_input(
                    ctx.canvas,
                    ctx.font,
                    ctx.theme,
                    Rect::new(
                        text_x,
                        ry,
                        (row_r.right() - text_x - 4.0).max(60.0),
                        Self::ROW_H,
                    ),
                    &format!("{} =", row.name),
                    &self.edit_input,
                    true,
                );
            } else {
                let line = format!("{} = {}", row.name, row.value);
                ctx.canvas.text(
                    ctx.font,
                    &line,
                    Vec2::new(text_x, ry + 5.0),
                    SMALL_PX,
                    ctx.theme.text,
                );
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if self.expression.is_empty() {
            return;
        }
        let card = self.card_rect(ctx.viewport);
        let why_r = Rect::new(card.x + card.width - 80.0, card.y + 4.0, 22.0, 22.0);
        let pin_r = Rect::new(card.x + card.width - 54.0, card.y + 4.0, 22.0, 22.0);
        let close_r = Rect::new(card.x + card.width - 28.0, card.y + 4.0, 22.0, 22.0);
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let next_pin = pin_r.contains(*pos);
                let next_close = close_r.contains(*pos);
                let row = if card.contains(*pos) && pos.y > card.y + Self::HEADER_H + 5.0 {
                    let idx =
                        ((pos.y - (card.y + Self::HEADER_H + 5.0)) / Self::ROW_H).floor() as isize;
                    (idx >= 0 && (idx as usize) < self.rows.len().min(Self::MAX_ROWS))
                        .then_some(idx as usize)
                } else {
                    None
                };
                if next_pin != self.hover_pin
                    || next_close != self.hover_close
                    || row != self.hover_row
                {
                    self.hover_pin = next_pin;
                    self.hover_close = next_close;
                    self.hover_row = row;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                if !card.contains(ptr.position) {
                    return;
                }
                ctx.consume();
                if why_r.contains(ptr.position) {
                    self.actions
                        .push(DataTipAction::WhyDidChange(self.expression.clone()));
                } else if pin_r.contains(ptr.position) {
                    self.actions
                        .push(DataTipAction::PinWatch(self.expression.clone()));
                } else if close_r.contains(ptr.position) {
                    self.actions.push(DataTipAction::Close);
                } else if let Some(i) = self.hover_row
                    && let Some(row) = self.rows.get(i)
                {
                    if row.variables_reference > 0 {
                        self.actions
                            .push(DataTipAction::Expand(row.variables_reference));
                    } else {
                        self.editing_row = Some(i);
                        self.edit_input = InputLine::default();
                        self.edit_input.insert(&row.value);
                    }
                } else if self.root_ref > 0 {
                    self.actions.push(DataTipAction::Expand(self.root_ref));
                }
                ctx.redraw();
            }
            InputEvent::Key { key, .. } if self.editing_row.is_some() => {
                if *key == Key::Escape {
                    self.editing_row = None;
                    ctx.consume();
                    ctx.redraw();
                } else if *key == Key::Enter {
                    if let Some(i) = self.editing_row.take()
                        && let Some(row) = self.rows.get(i)
                    {
                        self.actions.push(DataTipAction::SetValue {
                            name: row.name.clone(),
                            value: self.edit_input.text.clone(),
                            variables_reference: row.variables_reference,
                        });
                    }
                    ctx.consume();
                    ctx.redraw();
                } else if edit_key(&mut self.edit_input, *key) {
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key {
                key: Key::Escape, ..
            } => {
                self.actions.push(DataTipAction::Close);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

// ===========================================================================
// Floating Alt+F12 Peek Definition / References card (640×240)
// ===========================================================================

/// One target location inside [`PeekCard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekLocation {
    pub path: String,
    pub label: String,
    pub line: usize,
    pub column: usize,
    pub snippet: Vec<String>,
    pub snippet_start_line: usize,
}

/// Actions emitted by [`PeekCard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeekAction {
    Close,
    Open(PeekLocation),
}

/// Floating `640×240` inline `Peek Definition / References` preview card anchored below the caret.
pub struct PeekCard {
    title: String,
    locations: Vec<PeekLocation>,
    selected: usize,
    anchor: Vec2,
    icon_font: Option<Font>,
    hover_hit: Option<usize>,
    hover_close: bool,
    actions: Vec<PeekAction>,
}

impl Default for PeekCard {
    fn default() -> Self {
        Self::new()
    }
}

impl PeekCard {
    pub const WIDTH: f32 = 640.0;
    pub const HEIGHT: f32 = 240.0;
    const HEADER_H: f32 = 30.0;
    const HIT_LIST_W: f32 = 210.0;
    const LINE_H: f32 = 16.0;

    pub fn new() -> Self {
        Self {
            title: String::new(),
            locations: Vec::new(),
            selected: 0,
            anchor: Vec2::ZERO,
            icon_font: None,
            hover_hit: None,
            hover_close: false,
            actions: Vec::new(),
        }
    }

    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    pub fn show(&mut self, title: impl Into<String>, locations: Vec<PeekLocation>, anchor: Vec2) {
        self.title = title.into();
        self.locations = locations;
        self.selected = 0;
        self.anchor = anchor;
    }

    pub fn clear(&mut self) {
        self.locations.clear();
        self.title.clear();
    }

    pub fn is_open(&self) -> bool {
        !self.locations.is_empty()
    }

    pub fn drain_actions(&mut self) -> Vec<PeekAction> {
        std::mem::take(&mut self.actions)
    }

    fn card_rect(&self, viewport: Rect) -> Rect {
        let w = Self::WIDTH.min((viewport.width - 24.0).max(320.0));
        let h = Self::HEIGHT.min((viewport.height - 48.0).max(160.0));
        let x = self.anchor.x.clamp(
            viewport.x + 12.0,
            (viewport.x + viewport.width - w - 12.0).max(viewport.x + 12.0),
        );
        let y = if self.anchor.y + 24.0 + h <= viewport.y + viewport.height - 12.0 {
            self.anchor.y + 24.0
        } else {
            (self.anchor.y - h - 8.0).max(viewport.y + 12.0)
        };
        Rect::new(x, y, w, h)
    }
}

impl Widget for PeekCard {
    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.locations.is_empty() {
            return None;
        }
        let card = self.card_rect(bounds);
        if !card.contains(point) {
            return None;
        }
        let close_r = Rect::new(card.x + card.width - 28.0, card.y + 4.0, 22.0, 22.0);
        let hx = card.x + (card.width - Self::HIT_LIST_W).max(180.0);
        if close_r.contains(point) {
            return Some(Cursor::Pointer);
        }
        if self.locations.len() > 1 && point.x >= hx && point.y >= card.y + Self::HEADER_H + 6.0 {
            let idx = ((point.y - (card.y + Self::HEADER_H + 6.0)) / 22.0).floor() as isize;
            if idx >= 0 && (idx as usize) < self.locations.len().min(9) {
                return Some(Cursor::Pointer);
            }
        }
        // a click on the code itself opens the location
        (point.y > card.y + Self::HEADER_H).then_some(Cursor::Pointer)
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn visual_outset(&self) -> f32 {
        horizon_ui::theme::Elevation::E2.outset()
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let Some(active) = self.locations.get(self.selected) else {
            return;
        };
        let card = self.card_rect(ctx.viewport);
        horizon_ui::theme::paint_elevation(
            ctx.canvas,
            card,
            10.0,
            ctx.theme.floating(),
            horizon_ui::theme::Elevation::E2,
            ctx.theme,
        );
        ctx.canvas
            .stroke_rect(card, 10.0, 1.0, ctx.theme.accent.with_alpha(0.55));

        // Header
        ctx.canvas.fill_rect(
            Rect::new(card.x, card.y + Self::HEADER_H, card.width, 1.0),
            HAIRLINE,
        );
        let heading = format!(
            "{}  ·  {}:{}  ({} match{})",
            self.title,
            active.path,
            active.line + 1,
            self.locations.len(),
            if self.locations.len() == 1 { "" } else { "es" }
        );
        ctx.canvas.text(
            &ctx.font.semibold(),
            &heading,
            Vec2::new(card.x + 12.0, card.y + 8.0),
            SMALL_PX,
            ctx.theme.text,
        );
        let close_r = Rect::new(card.x + card.width - 28.0, card.y + 4.0, 22.0, 22.0);
        if self.hover_close {
            ctx.canvas.rounded_rect(close_r, 4.0, ctx.theme.hover);
        }
        if let (Some(font), Some(ch)) = (
            self.icon_font.as_ref(),
            crate::theme::Theme::codicon("close"),
        ) {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let mw = font.measure(s, 13.0).x;
            ctx.canvas.text(
                font,
                s,
                Vec2::new(
                    (close_r.x + (close_r.width - mw) * 0.5).round(),
                    (close_r.y + (close_r.height - font.line_height(13.0)) * 0.5).round(),
                ),
                13.0,
                if self.hover_close {
                    ctx.theme.text
                } else {
                    ctx.theme.muted
                },
            );
        } else {
            let mw = ctx.font.measure("×", 14.0).x;
            ctx.canvas.text(
                ctx.font,
                "×",
                Vec2::new(
                    (close_r.x + (close_r.width - mw) * 0.5).round(),
                    (close_r.y + (close_r.height - ctx.font.line_height(14.0)) * 0.5).round(),
                ),
                14.0,
                if self.hover_close {
                    ctx.theme.text
                } else {
                    ctx.theme.muted
                },
            );
        }

        // Split: snippet pane + optional right hit list
        let show_hits = self.locations.len() > 1;
        let code_w = if show_hits {
            (card.width - Self::HIT_LIST_W).max(180.0)
        } else {
            card.width
        };
        let code_r = Rect::new(
            card.x + 1.0,
            card.y + Self::HEADER_H + 1.0,
            code_w - 2.0,
            card.height - Self::HEADER_H - 2.0,
        );
        ctx.canvas.clipped(code_r, |c| {
            for (i, line) in active.snippet.iter().take(12).enumerate() {
                let lineno = active.snippet_start_line + i;
                let ly = code_r.y + 6.0 + i as f32 * Self::LINE_H;
                if lineno == active.line {
                    c.fill_rect(
                        Rect::new(code_r.x, ly - 1.0, code_r.width, Self::LINE_H),
                        ctx.theme.accent.with_alpha(0.18),
                    );
                }
                let gutter = format!("{:>4}", lineno + 1);
                c.text(
                    ctx.font,
                    &gutter,
                    Vec2::new(code_r.x + 8.0, ly),
                    SMALL_PX,
                    ctx.theme.muted.with_alpha(0.75),
                );
                c.text(
                    ctx.font,
                    line,
                    Vec2::new(code_r.x + 46.0, ly),
                    SMALL_PX,
                    ctx.theme.text,
                );
            }
        });

        if show_hits {
            let hx = card.x + code_w;
            ctx.canvas.fill_rect(
                Rect::new(
                    hx,
                    card.y + Self::HEADER_H,
                    1.0,
                    card.height - Self::HEADER_H,
                ),
                HAIRLINE,
            );
            for (i, loc) in self.locations.iter().take(9).enumerate() {
                let ry = card.y + Self::HEADER_H + 6.0 + i as f32 * 22.0;
                let rr = Rect::new(hx + 6.0, ry, Self::HIT_LIST_W - 12.0, 20.0);
                if i == self.selected {
                    ctx.canvas
                        .rounded_rect(rr, 4.0, ctx.theme.accent.with_alpha(0.24));
                } else if self.hover_hit == Some(i) {
                    ctx.canvas.rounded_rect(rr, 4.0, ctx.theme.hover);
                }
                ctx.canvas.text(
                    ctx.font,
                    &format!("{}:{}", loc.label, loc.line + 1),
                    Vec2::new(rr.x + 8.0, rr.y + 3.0),
                    SMALL_PX,
                    ctx.theme.text,
                );
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !self.is_open() {
            return;
        }
        let card = self.card_rect(ctx.viewport);
        let close_r = Rect::new(card.x + card.width - 28.0, card.y + 4.0, 22.0, 22.0);
        let show_hits = self.locations.len() > 1;
        let hx = card.x + (card.width - Self::HIT_LIST_W).max(180.0);
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let next_close = close_r.contains(*pos);
                let hit = if show_hits && pos.x >= hx && pos.y >= card.y + Self::HEADER_H + 6.0 {
                    let idx = ((pos.y - (card.y + Self::HEADER_H + 6.0)) / 22.0).floor() as isize;
                    (idx >= 0 && (idx as usize) < self.locations.len().min(9))
                        .then_some(idx as usize)
                } else {
                    None
                };
                if next_close != self.hover_close || hit != self.hover_hit {
                    self.hover_close = next_close;
                    self.hover_hit = hit;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                if !card.contains(ptr.position) {
                    return;
                }
                ctx.consume();
                if close_r.contains(ptr.position) {
                    self.actions.push(PeekAction::Close);
                } else if let Some(i) = self.hover_hit {
                    let already = self.selected == i;
                    self.selected = i;
                    if already && let Some(loc) = self.locations.get(i).cloned() {
                        self.actions.push(PeekAction::Open(loc));
                    }
                } else if let Some(loc) = self.locations.get(self.selected).cloned() {
                    self.actions.push(PeekAction::Open(loc));
                }
                ctx.redraw();
            }
            InputEvent::Key { key, .. } => match key {
                Key::Escape => {
                    self.actions.push(PeekAction::Close);
                    ctx.consume();
                    ctx.redraw();
                }
                Key::Enter => {
                    if let Some(loc) = self.locations.get(self.selected).cloned() {
                        self.actions.push(PeekAction::Open(loc));
                    }
                    ctx.consume();
                    ctx.redraw();
                }
                Key::Down if !self.locations.is_empty() => {
                    self.selected = (self.selected + 1) % self.locations.len();
                    ctx.consume();
                    ctx.redraw();
                }
                Key::Up if !self.locations.is_empty() => {
                    self.selected =
                        (self.selected + self.locations.len() - 1) % self.locations.len();
                    ctx.consume();
                    ctx.redraw();
                }
                _ => {}
            },
            _ => {}
        }
    }
}

// ===========================================================================
// Why-card, pinned values and the press targets of the values beside the code
// ===========================================================================

/// Where a value is written beside the code, in the coordinates of the editor's area.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueZone {
    pub rect: Rect,
    pub name: String,
}

/// The mark of a test that ran, in the margin beside its header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestDot {
    /// The middle of the mark, in the coordinates of the editor's area.
    pub at: Vec2,
    pub passed: bool,
}

/// What the [`CausalLayer`] asks of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CausalAction {
    Ask(String),
    /// The write before the one shown.
    Earlier,
    /// Go back to the statement that is shown.
    Jump,
    Close,
    Pin(String),
    Unpin(String),
    /// Go to a place in history picked on a graph.
    GoTo(u64),
}

/// The card's lines, laid out once when the answer changes.
#[derive(Debug, Clone, Default)]
struct WhyCard {
    name: String,
    headline: String,
    detail: String,
    found: bool,
}

/// One pinned value as it is drawn.
#[derive(Debug, Clone, Default)]
struct PinRow {
    name: String,
    value: String,
    /// The samples scaled to 0..1, `NaN` where there is none.
    points: Vec<f32>,
    low: f32,
    high: f32,
}

/// A clear layer over the code. The pointer goes through it everywhere except on the values beside
/// the code, the card that says why a value holds what it holds, and the graphs of pinned values.
#[derive(Debug, Default)]
pub struct CausalLayer {
    zones: Vec<ValueZone>,
    dots: Vec<TestDot>,
    card: Option<WhyCard>,
    anchor: Vec2,
    pins: Vec<PinRow>,
    positions: Vec<u64>,
    /// The pin row and sample under the pointer, with what it reads there.
    hover: Option<(usize, usize)>,
    readout: String,
    actions: Vec<CausalAction>,
}

impl CausalLayer {
    const CARD_W: f32 = 380.0;
    const CARD_H: f32 = 92.0;
    const PIN_W: f32 = 300.0;
    const PIN_H: f32 = 22.0;
    const SPARK_W: f32 = 128.0;
    /// The room left for the toolbar above the pins and for the minimap beside them.
    const PIN_TOP: f32 = 112.0;
    const PIN_RIGHT: f32 = 88.0;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_card(&self) -> bool {
        self.card.is_some()
    }

    /// Whether there is anything to draw or to press.
    pub fn is_empty(&self) -> bool {
        self.zones.is_empty() && self.dots.is_empty() && self.card.is_none() && self.pins.is_empty()
    }

    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    /// Takes over the places of the test marks in the margin.
    pub fn set_dots(&mut self, dots: Vec<TestDot>) {
        self.dots = dots;
    }

    pub fn drain_actions(&mut self) -> Vec<CausalAction> {
        std::mem::take(&mut self.actions)
    }

    /// Takes over the places of the values beside the code.
    pub fn set_zones(&mut self, zones: Vec<ValueZone>) {
        self.zones = zones;
    }

    pub fn zones(&self) -> &[ValueZone] {
        &self.zones
    }

    /// Copies the open question and the pinned values. Call when either changed.
    pub fn sync(&mut self, debug: &DebugManager) {
        self.card = debug.why().map(|why| {
            let (headline, detail, found) = match &why.outcome {
                WhyOutcome::Asking => (
                    format!("Why is {} like this?", why.name),
                    "Looking back\u{2026}".to_owned(),
                    false,
                ),
                WhyOutcome::NotFound(reason) => (
                    format!("{}: no write found", why.name),
                    reason.clone(),
                    false,
                ),
                WhyOutcome::Found(write) => {
                    let file = write
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let tick = write
                        .tick
                        .map_or_else(String::new, |tick| format!(" \u{b7} tick {tick}"));
                    let statement = if write.statement.is_empty() {
                        &why.name
                    } else {
                        &write.statement
                    };
                    (
                        format!(
                            "{statement}  \u{b7}  {} \u{2192} {}",
                            write.old_value, write.new_value
                        ),
                        format!("{file}:{}{tick} \u{b7} step {}", write.line + 1, write.step),
                        true,
                    )
                }
            };
            WhyCard {
                name: why.name.clone(),
                headline,
                detail,
                found,
            }
        });

        let pins = debug.pins();
        self.positions.clear();
        self.positions
            .extend((0..pins.len()).filter_map(|index| pins.position(index)));
        self.pins.truncate(pins.rows().len().min(MAX_PINS));
        self.pins
            .resize_with(pins.rows().len().min(MAX_PINS), PinRow::default);
        for (row, pin) in self.pins.iter_mut().zip(pins.rows()) {
            row.name.clear();
            row.name.push_str(pin.name());
            row.value.clear();
            row.value.extend(pin.text().chars().take(18));
            let (low, high) = pins.range(pin).unwrap_or((0.0, 0.0));
            let span = high - low;
            row.low = low;
            row.high = high;
            row.points.clear();
            row.points.reserve(SAMPLES);
            row.points.extend((0..pins.len()).map(|index| {
                pins.sample(pin, index).map_or(f32::NAN, |value| {
                    if span > 0.0 {
                        (value - low) / span
                    } else {
                        0.5
                    }
                })
            }));
        }
        self.hover = None;
    }

    /// Where the card opens: by the value that was pressed.
    pub fn set_anchor(&mut self, anchor: Vec2) {
        self.anchor = anchor;
    }

    pub fn anchor(&self) -> Vec2 {
        self.anchor
    }

    fn card_rect(&self, bounds: Rect) -> Option<Rect> {
        self.card.as_ref()?;
        let width = Self::CARD_W.min((bounds.width - 16.0).max(200.0));
        let x = (self.anchor.x - 40.0).clamp(
            bounds.x + 8.0,
            (bounds.right() - width - 8.0).max(bounds.x + 8.0),
        );
        let below = self.anchor.y + 6.0;
        let y = if below + Self::CARD_H <= bounds.bottom() - 8.0 {
            below.max(bounds.y + 8.0)
        } else {
            (self.anchor.y - Self::CARD_H - 24.0).max(bounds.y + 8.0)
        };
        Some(Rect::new(x, y, width, Self::CARD_H))
    }

    /// Jump, Earlier, Pin graph and close.
    fn card_buttons(card: Rect) -> [Rect; 4] {
        let y = card.bottom() - 28.0;
        [
            Rect::new(card.x + 10.0, y, 96.0, 22.0),
            Rect::new(card.x + 112.0, y, 84.0, 22.0),
            Rect::new(card.x + 202.0, y, 84.0, 22.0),
            Rect::new(card.right() - 30.0, card.y + 6.0, 22.0, 22.0),
        ]
    }

    fn pin_rect(&self, bounds: Rect) -> Option<Rect> {
        if self.pins.is_empty() {
            return None;
        }
        let height = (self.pins.len() as f32 * Self::PIN_H + 8.0)
            .min((bounds.height - Self::PIN_TOP - 48.0).max(Self::PIN_H + 8.0));
        Some(Rect::new(
            (bounds.right() - Self::PIN_W - Self::PIN_RIGHT).max(bounds.x + 8.0),
            bounds.y + Self::PIN_TOP,
            Self::PIN_W,
            height,
        ))
    }

    fn spark_rect(row: Rect) -> Rect {
        Rect::new(
            row.right() - Self::SPARK_W - 24.0,
            row.y + 3.0,
            Self::SPARK_W,
            row.height - 6.0,
        )
    }

    fn pin_row_rect(panel: Rect, index: usize) -> Rect {
        Rect::new(
            panel.x + 4.0,
            panel.y + 4.0 + index as f32 * Self::PIN_H,
            panel.width - 8.0,
            Self::PIN_H,
        )
    }

    /// The pin row and sample at a point on a graph.
    fn sample_at(&self, bounds: Rect, point: Vec2) -> Option<(usize, usize)> {
        let panel = self.pin_rect(bounds).filter(|p| p.contains(point))?;
        let row = ((point.y - panel.y - 4.0) / Self::PIN_H).floor();
        if row < 0.0 || row as usize >= self.pins.len() || self.positions.is_empty() {
            return None;
        }
        let spark = Self::spark_rect(Self::pin_row_rect(panel, row as usize));
        if !spark.contains(point) {
            return None;
        }
        let fraction = ((point.x - spark.x) / spark.width).clamp(0.0, 1.0);
        let index = (fraction * (self.positions.len() - 1) as f32).round() as usize;
        Some((row as usize, index))
    }

    fn paint_card(&self, ctx: &mut Paint<'_>, card: Rect) {
        let Some(why) = &self.card else {
            return;
        };
        horizon_ui::theme::paint_elevation(
            ctx.canvas,
            card,
            10.0,
            ctx.theme.floating(),
            horizon_ui::theme::Elevation::E2,
            ctx.theme,
        );
        ctx.canvas.clipped(
            Rect::new(card.x + 12.0, card.y, card.width - 46.0, card.height),
            |c| {
                c.text(
                    ctx.font,
                    &why.headline,
                    Vec2::new(card.x + 12.0, card.y + 10.0),
                    FONT_PX,
                    ctx.theme.text,
                );
                c.text(
                    ctx.font,
                    &why.detail,
                    Vec2::new(card.x + 12.0, card.y + 34.0),
                    SMALL_PX,
                    ctx.theme.muted,
                );
            },
        );
        let [jump, earlier, pin, close] = Self::card_buttons(card);
        for (rect, label) in [
            (jump, "Jump  Enter"),
            (earlier, "Earlier  \u{2190}"),
            (pin, "Pin graph"),
        ] {
            let enabled = why.found || label == "Pin graph";
            small_button(ctx.canvas, ctx.font, ctx.theme, rect, label, enabled, false);
        }
        small_button(
            ctx.canvas, ctx.font, ctx.theme, close, "\u{d7}", true, false,
        );
    }

    fn paint_pins(&self, ctx: &mut Paint<'_>, panel: Rect) {
        horizon_ui::theme::paint_elevation(
            ctx.canvas,
            panel,
            8.0,
            ctx.theme.floating(),
            horizon_ui::theme::Elevation::E2,
            ctx.theme,
        );
        ctx.canvas.clipped(panel, |c| {
            for (index, pin) in self.pins.iter().enumerate() {
                let row = Self::pin_row_rect(panel, index);
                let spark = Self::spark_rect(row);
                let hovered = self.hover.filter(|(at, _)| *at == index);
                let text_clip =
                    Rect::new(row.x, row.y, (spark.x - row.x - 6.0).max(0.0), row.height);
                c.clipped(text_clip, |c| {
                    let name_w = ctx.font.measure(&pin.name, SMALL_PX).x;
                    c.text(
                        ctx.font,
                        &pin.name,
                        Vec2::new(row.x + 6.0, row.y + 5.0),
                        SMALL_PX,
                        ctx.theme.muted,
                    );
                    c.text(
                        ctx.font,
                        if hovered.is_some() {
                            &self.readout
                        } else {
                            &pin.value
                        },
                        Vec2::new(row.x + 14.0 + name_w, row.y + 5.0),
                        SMALL_PX,
                        ctx.theme.text,
                    );
                });
                let step = spark.width / pin.points.len().saturating_sub(1).max(1) as f32;
                let mut before: Option<f32> = None;
                for (at, point) in pin.points.iter().enumerate() {
                    if !point.is_finite() {
                        before = None;
                        continue;
                    }
                    let y = spark.bottom() - 1.5 - point * (spark.height - 1.5);
                    let top = before.map_or(y, |b| b.min(y));
                    let bottom = before.map_or(y, |b| b.max(y));
                    c.fill_rect(
                        Rect::new(
                            spark.x + at as f32 * step,
                            top,
                            step.max(1.5),
                            bottom - top + 1.5,
                        ),
                        ctx.theme.accent,
                    );
                    before = Some(y);
                }
                if let Some((_, at)) = hovered {
                    c.fill_rect(
                        Rect::new(
                            spark.x + at as f32 * step,
                            row.y + 2.0,
                            1.0,
                            row.height - 4.0,
                        ),
                        ctx.theme.text,
                    );
                }
                c.text(
                    ctx.font,
                    "\u{d7}",
                    Vec2::new(row.right() - 16.0, row.y + 4.0),
                    SMALL_PX,
                    ctx.theme.muted,
                );
            }
        });
    }
}

impl Widget for CausalLayer {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn visual_outset(&self) -> f32 {
        horizon_ui::theme::Elevation::E2.outset()
    }

    fn focusable(&self) -> bool {
        self.card.is_some()
    }

    fn contains_hit_point(&self, bounds: Rect, _font: &Font, point: Vec2) -> bool {
        self.zones.iter().any(|zone| zone.rect.contains(point))
            || self.card_rect(bounds).is_some_and(|r| r.contains(point))
            || self.pin_rect(bounds).is_some_and(|r| r.contains(point))
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let pressable = self.zones.iter().any(|zone| zone.rect.contains(point))
            || self.sample_at(bounds, point).is_some()
            || self
                .card_rect(bounds)
                .is_some_and(|card| Self::card_buttons(card).iter().any(|r| r.contains(point)));
        pressable.then_some(Cursor::Pointer)
    }

    fn tooltip_at(&self, _bounds: Rect, point: Vec2) -> Option<String> {
        self.zones
            .iter()
            .find(|zone| zone.rect.contains(point))
            .map(|zone| format!("Why is {} like this?", zone.name))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        // A shape as well as a color, for those who do not tell green from red
        for dot in &self.dots {
            let (glyph, color) = if dot.passed {
                ("\u{2713}", ctx.theme.success)
            } else {
                ("\u{2717}", ctx.theme.danger)
            };
            let size = ctx.font.measure(glyph, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                glyph,
                Vec2::new(dot.at.x - size.x * 0.5, dot.at.y - size.y * 0.5),
                SMALL_PX,
                color,
            );
        }
        if let Some(panel) = self.pin_rect(ctx.bounds) {
            self.paint_pins(ctx, panel);
        }
        if let Some(card) = self.card_rect(ctx.bounds) {
            self.paint_card(ctx, card);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let hover = self.sample_at(bounds, *pos);
                if hover != self.hover {
                    self.hover = hover;
                    self.readout.clear();
                    if let Some((row, at)) = hover
                        && let (Some(pin), Some(position)) =
                            (self.pins.get(row), self.positions.get(at))
                    {
                        use std::fmt::Write as _;
                        let value = pin
                            .points
                            .get(at)
                            .filter(|point| point.is_finite())
                            .map(|point| pin.low + point * (pin.high - pin.low));
                        let _ = match value {
                            Some(value) => write!(self.readout, "{value} at {position}"),
                            None => write!(self.readout, "no value at {position}"),
                        };
                    }
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                let at = ptr.position;
                if let Some(card) = self.card_rect(bounds).filter(|card| card.contains(at)) {
                    let found = self.card.as_ref().is_some_and(|c| c.found);
                    let [jump, earlier, pin, close] = Self::card_buttons(card);
                    if jump.contains(at) && found {
                        self.actions.push(CausalAction::Jump);
                    } else if earlier.contains(at) && found {
                        self.actions.push(CausalAction::Earlier);
                    } else if pin.contains(at) {
                        if let Some(card) = &self.card {
                            self.actions.push(CausalAction::Pin(card.name.clone()));
                        }
                    } else if close.contains(at) {
                        self.actions.push(CausalAction::Close);
                    }
                    ctx.focus();
                } else if let Some(zone) = self.zones.iter().find(|zone| zone.rect.contains(at)) {
                    // Pressing the value that is shown goes one write further back
                    let again = self
                        .card
                        .as_ref()
                        .is_some_and(|card| card.found && card.name == zone.name);
                    self.actions.push(if again {
                        CausalAction::Earlier
                    } else {
                        self.anchor = Vec2::new(zone.rect.x, zone.rect.bottom());
                        CausalAction::Ask(zone.name.clone())
                    });
                    ctx.focus();
                } else if let Some(panel) = self.pin_rect(bounds).filter(|p| p.contains(at)) {
                    let row = ((at.y - panel.y - 4.0) / Self::PIN_H).floor().max(0.0) as usize;
                    if let Some((_, sample)) = self.sample_at(bounds, at)
                        && let Some(position) = self.positions.get(sample)
                    {
                        self.actions.push(CausalAction::GoTo(*position));
                    } else if at.x >= panel.right() - 24.0
                        && let Some(pin) = self.pins.get(row)
                    {
                        self.actions.push(CausalAction::Unpin(pin.name.clone()));
                    }
                } else {
                    return;
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key { key, .. } if self.card.is_some() => {
                let found = self.card.as_ref().is_some_and(|c| c.found);
                let action = match key {
                    Key::Enter if found => CausalAction::Jump,
                    Key::Left if found => CausalAction::Earlier,
                    Key::Escape => CausalAction::Close,
                    _ => return,
                };
                if action == CausalAction::Close {
                    ctx.blur();
                }
                self.actions.push(action);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
