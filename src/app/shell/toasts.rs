//! Notice cards in the bottom right corner (C# `HexNotices`): what Hex says as an error comes up
//! as a card with an accent edge, an icon, the words and a × to dismiss it, and goes by itself
//! after a while. Everything said, errors or not, is kept in a history the status bar's
//! notifications item (and the command palette's Show Notifications) opens.
//!
//! The source is the status message of the host (`HexApp::set_status`): a message that changes
//! is a notice, an error one is also a card.

use glam::vec2;
use horizon_core::Origin;
use horizon_layout::Style;
use horizon_ui::controls::{Button, Label};
use horizon_ui::panels::Panel;
use horizon_ui::{Action, Elevation, Paint, Widget, WidgetId, paint_elevation};

use super::super::HexApp;
use crate::bridge::AppAction;
use crate::palette::{CommandSource, PaletteCommand};

/// Width of a card, narrower where the window is.
const TOAST_W: f32 = 380.0;
/// Room between a card and the window's edge.
const MARGIN: f32 = 12.0;
/// Room between two cards.
const GAP: f32 = 8.0;
/// Room inside a card around its words.
const PAD: f32 = 12.0;
/// Width of the `3px` semantic tone accent edge.
const EDGE: f32 = 3.0;
/// The side of the icon and of the × (a square).
const GLYPH: f32 = 24.0;
/// How long a card stays, in seconds.
const STAYS_FOR: f64 = 14.0;
/// Slide-in arrival duration and horizontal offset (C# `HexNotices`).
const ARRIVE_SECS: f32 = 0.24;
const ARRIVE_SLIDE: f32 = 36.0;
/// Fade-out duration when leaving.
const LEAVE_SECS: f32 = 0.40;
/// 2-beat attention ring duration on arrival.
const RING_SECS: f32 = 1.5;
/// Indeterminate `4px` progress sweep cycle.
const SWEEP_SECS: f32 = 1.4;
/// Rightward swipe-to-dismiss thresholds and leftward rubber-band resistance.
const SWIPE_START: f32 = 5.0;
const SWIPE_DISMISS: f32 = 88.0;
const SWIPE_LEFT_RESIST: f32 = 0.22;
/// How many cards are up at once; the oldest give way.
const MAX_CARDS: usize = 4;
/// How many notices the history keeps.
const HISTORY_MAX: usize = 100;
/// In front of everything the main `Ui` holds, like the menus.
use crate::app::windows::TOAST_Z;

/// The height of an action button and the room above the row of them.
const BUTTON_H: f32 = 26.0;
const BUTTON_GAP: f32 = 8.0;
/// Between two buttons, beside and below each other.
const BUTTON_APART: f32 = 6.0;

/// How serious a notice is (C# `HexNotices` `NoticeLevel`): the accent of its card and its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::app) enum NoticeSeverity {
    #[default]
    Info,
    Warning,
    Error,
}

impl NoticeSeverity {
    /// Codicon of the card.
    const fn icon(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    /// How long a card of this severity stays, in seconds (errors the longest).
    const fn stays_for(self) -> f64 {
        match self {
            Self::Info => 8.0,
            Self::Warning => 11.0,
            Self::Error => STAYS_FOR,
        }
    }
}

/// A button on a card: a label and what a press of it does.
#[derive(Debug, Clone)]
pub(in crate::app) struct NoticeAction {
    pub label: String,
    pub action: AppAction,
}

impl NoticeAction {
    /// A button `label` that runs `action`.
    pub(in crate::app) fn new(label: impl Into<String>, action: AppAction) -> Self {
        Self {
            label: label.into(),
            action,
        }
    }
}

/// One notice said: what, how serious, its buttons, and when (seconds since start).
#[derive(Debug, Clone)]
pub(super) struct Notice {
    pub text: String,
    pub severity: NoticeSeverity,
    pub actions: Vec<NoticeAction>,
    /// Asks for an answer: the card stays, and this happens when it goes without one of its buttons.
    pub closed: Option<AppAction>,
    pub at: f64,
}

/// Elevated toast card surface using Horizon.UI `Elevation::E3` (`radius 10.0`).
struct ToastSurface {
    alpha: f32,
}

impl Widget for ToastSurface {
    fn visual_outset(&self) -> f32 {
        Elevation::E3.outset()
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &horizon_graphics::Font, available: glam::Vec2) -> glam::Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let a = self.alpha.clamp(0.0, 1.0);
        if a <= 0.01 {
            return;
        }
        let fill = ctx.theme.elevated.with_alpha(a);
        paint_elevation(ctx.canvas, ctx.bounds, 10.0, fill, Elevation::E3, ctx.theme);
    }
}

/// The widgets of a card.
struct Card {
    notice: Notice,
    panel: WidgetId,
    edge: WidgetId,
    icon: WidgetId,
    label: WidgetId,
    close: WidgetId,
    /// Optional `4px` indeterminate progress bar along the bottom edge.
    sweep: WidgetId,
    /// The action buttons, with what each does.
    buttons: Vec<(WidgetId, AppAction)>,
    /// Arrival progress `0.0 -> 1.0` (`0.24s`).
    arrive: f32,
    /// Leave progress `0.0 -> 1.0` (`0.40s`).
    leaving: bool,
    leave: f32,
    /// Accumulated un-paused dwell seconds (freezes on hover).
    elapsed: f64,
    /// Attention ring elapsed seconds (`0.0 -> 1.5s`).
    ring_age: f32,
    /// Indeterminate progress sweep clock (`0.0 -> 1.4s`).
    sweep_phase: f32,
    /// Horizontal swipe offset (px) and active drag state.
    swipe_x: f32,
    dragging: bool,
    drag_start_x: f32,
}

/// Per-instance notice state held in [`super::ShellState`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct ToastState {
    cards: Vec<Card>,
    history: Vec<Notice>,
    /// The status message last looked at, so only a new one is a notice.
    seen_message: String,
    /// When that message has been there long enough, in seconds since the start. `None` for one that stays.
    message_ends: Option<f64>,
    /// What the cards were last placed for: the window and how many there were.
    placed_for: Option<(glam::Vec2, usize)>,
    /// Notices `notify` was asked for, turned into cards by the next frame.
    pending: Vec<Notice>,
}

/// How long the status bar keeps a message. The history of the bell has it from then on.
const MESSAGE_SECS: f64 = 10.0;

/// Whether a message goes by itself. An error waits until it is seen, and work that goes on is still going on.
fn message_leaves(text: &str, is_error: bool) -> bool {
    !(is_error || text.is_empty() || text.ends_with('…') || text.ends_with("..."))
}

impl HexApp {
    /// When the message in the status bar goes, in milliseconds since the start.
    pub(in crate::app) fn shell_message_ends_ms(&self) -> Option<u64> {
        self.shell_state.toasts.message_ends.map(|end| (end * 1000.0) as u64)
    }

    /// Says `text` as a notice of `severity` with optional inline `actions` (C# `HexNotices.Show`).
    /// It is in the history always; it is a card when it is a warning or an error, or has buttons.
    #[allow(dead_code)] // for the modules that report things: tests, tools, vcs, notebooks
    pub(in crate::app) fn shell_notify(
        &mut self,
        severity: NoticeSeverity,
        text: impl Into<String>,
        actions: Vec<NoticeAction>,
    ) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        let toasts = &mut self.shell_state.toasts;
        if toasts.pending.iter().any(|waits| waits.text == text) {
            return;
        }
        // The same again is one card that stands longer.
        if let Some(card) = toasts.cards.iter_mut().find(|card| !card.leaving && card.notice.text == text) {
            card.elapsed = 0.0;
            card.ring_age = 0.0;
            return;
        }
        toasts.pending.push(Notice { text, severity, actions, closed: None, at: 0.0 });
    }

    /// Asks something on a card that stays until a button of it is pressed. `closed` happens when it goes without that.
    pub(in crate::app) fn shell_ask(
        &mut self,
        severity: NoticeSeverity,
        text: String,
        actions: Vec<NoticeAction>,
        closed: AppAction,
    ) {
        let closed = Some(closed);
        self.shell_state.toasts.pending.push(Notice { text, severity, actions, closed, at: 0.0 });
    }

    /// What was `said` isn't true any more: its cards go, and the status line is empty if it still has it.
    pub(in crate::app) fn shell_take_back(&mut self, said: &[String]) {
        let toasts = &mut self.shell_state.toasts;
        toasts.pending.retain(|notice| !said.contains(&notice.text));
        for card in &mut toasts.cards {
            card.leaving |= said.contains(&card.notice.text);
        }
        if said.contains(&self.status.message) {
            self.set_status(String::new(), false);
        }
        self.ui.request_redraw();
    }

    #[cfg(test)]
    pub(in crate::app) fn shell_clear_cards_test(&mut self) {
        self.shell_state.toasts.cards.clear();
        self.shell_state.toasts.pending.clear();
    }

    /// What stands on the screen as a card.
    #[cfg(test)]
    pub(in crate::app) fn shell_cards(&self) -> Vec<String> {
        let cards = self.shell_state.toasts.cards.iter().filter(|card| !card.leaving);
        cards.map(|card| card.notice.text.clone()).collect()
    }

    /// Everything said as a notice so far.
    #[cfg(test)]
    pub(in crate::app) fn shell_said(&self) -> String {
        let toasts = &self.shell_state.toasts;
        let history = toasts.history.iter().map(|notice| notice.text.as_str());
        let pending = toasts.pending.iter().map(|notice| notice.text.as_str());
        history.chain(pending).collect::<Vec<_>>().join("\n")
    }

    /// Turns a new status message into a notice and a card, lets old cards go, and keeps the
    /// cards where the window's corner is. Called by [`HexApp::shell_frame`] every frame.
    pub(super) fn shell_sync_toasts(&mut self) {
        let now = self.started_at.elapsed().as_secs_f64();
        self.shell_collect_notice(now);

        let pending = std::mem::take(&mut self.shell_state.toasts.pending);
        for notice in pending {
            self.shell_push_notice(Notice { at: now, ..notice }, now);
        }

        let mut cards_to_remove = Vec::new();
        let mut animate = false;
        let mouse = glam::Vec2::new(-1.0, -1.0);
        let mouse_down = false;
        let dt = (1.0_f32 / 60.0).min(0.05);
        for card in &mut self.shell_state.toasts.cards {
            let rect = self
                .ui
                .bounds(card.panel)
                .unwrap_or(horizon_core::Rect::ZERO);
            let hovered = rect.contains(mouse);
            if !card.leaving {
                if card.arrive < 1.0 {
                    card.arrive = (card.arrive + dt / ARRIVE_SECS).min(1.0);
                    animate = true;
                }
                if card.ring_age < RING_SECS {
                    card.ring_age = (card.ring_age + dt).min(RING_SECS);
                    animate = true;
                }
                card.sweep_phase = (card.sweep_phase + dt) % SWEEP_SECS;
                if hovered && mouse_down {
                    if !card.dragging {
                        card.dragging = true;
                        card.drag_start_x = mouse.x;
                    }
                    let dx = mouse.x - card.drag_start_x;
                    if dx.abs() >= SWIPE_START || card.swipe_x.abs() > 0.5 {
                        card.swipe_x = if dx >= 0.0 {
                            dx
                        } else {
                            dx * SWIPE_LEFT_RESIST
                        };
                        animate = true;
                    }
                } else if card.dragging {
                    card.dragging = false;
                    if card.swipe_x >= SWIPE_DISMISS {
                        card.leaving = true;
                    }
                } else if card.swipe_x.abs() > 0.25 {
                    // Spring snap-back.
                    card.swipe_x *= 0.78;
                    if card.swipe_x.abs() <= 0.25 {
                        card.swipe_x = 0.0;
                    }
                    animate = true;
                }
                // Hover-pause timer hold.
                if !hovered && !card.dragging {
                    card.elapsed += dt as f64;
                    if card.notice.closed.is_none() && card.elapsed >= card.notice.severity.stays_for() {
                        card.leaving = true;
                    }
                }
            } else {
                card.leave = (card.leave + dt / LEAVE_SECS).min(1.0);
                animate = true;
                if card.leave >= 1.0 {
                    cards_to_remove.push(card.panel);
                }
            }
        }
        let before = self.shell_state.toasts.cards.len();
        if !cards_to_remove.is_empty() {
            let cards = &mut self.shell_state.toasts.cards;
            let (gone, stay) = std::mem::take(cards).into_iter().partition(|card| cards_to_remove.contains(&card.panel));
            *cards = stay;
            self.shell_close_cards(gone);
        }
        let viewport = self.ui.viewport();
        let key = (
            vec2(viewport.width, viewport.height),
            self.shell_state.toasts.cards.len(),
        );
        if animate || before != key.1 || self.shell_state.toasts.placed_for != Some(key) {
            self.shell_place_toasts();
            self.shell_state.toasts.placed_for = Some(key);
        }
    }

    /// The status message said again as a notice when it is a new one. The chord hint the shell
    /// itself writes (`Ctrl+K ...`) is not one.
    fn shell_collect_notice(&mut self, now: f64) {
        let toasts = &mut self.shell_state.toasts;
        if self.status.message == toasts.seen_message {
            if toasts.message_ends.is_some_and(|end| now >= end) && !self.status.message_is_error {
                toasts.message_ends = None;
                toasts.seen_message.clear();
                self.status.message.clear();
                self.ui.request_redraw();
            }
            return;
        }
        toasts.seen_message = self.status.message.clone();
        let text = self.status.message.clone();
        toasts.message_ends = message_leaves(&text, self.status.message_is_error).then_some(now + MESSAGE_SECS);
        if text.is_empty() || self.shell_state.shown_hint.as_deref() == Some(text.as_str()) {
            return;
        }
        let severity = if self.status.message_is_error {
            NoticeSeverity::Error
        } else {
            NoticeSeverity::Info
        };
        let notice = Notice {
            text,
            severity,
            actions: Vec::new(),
            closed: None,
            at: now,
        };
        self.shell_push_notice(notice, now);
    }

    /// Keeps `notice` in the history and makes a card of it when it is a warning or an error, or
    /// has buttons. A plain info stays a status message.
    fn shell_push_notice(&mut self, notice: Notice, _now: f64) {
        let history = &mut self.shell_state.toasts.history;
        history.push(notice.clone());
        if history.len() > HISTORY_MAX {
            history.remove(0);
        }
        if notice.severity != NoticeSeverity::Info || !notice.actions.is_empty() {
            self.shell_add_card(notice);
        }
    }

    fn shell_add_card(&mut self, notice: Notice) {
        let colors = self.theme.colors();
        let accent = match notice.severity {
            NoticeSeverity::Info => colors.info,
            NoticeSeverity::Warning => colors.warning,
            NoticeSeverity::Error => colors.error,
        };
        let panel = self.ui.add(ToastSurface { alpha: 0.0 });
        self.ui.set_z(panel, TOAST_Z);
        let edge = self
            .ui
            .add_child(panel, Panel::new().with_color(accent).with_radius(1.0));

        let mut icon = Button::new("");
        icon.set_flat(true);
        icon.set_animated(true);
        let _ = icon.set_icon(notice.severity.icon());
        icon.set_icon_color(Some(accent));
        let icon = self.ui.add_child(panel, icon);

        let mut text = Label::new(&notice.text);
        text.align = Origin::Left;
        text.wrap = true;
        text.color = Some(colors.text);
        let label = self.ui.add_child(panel, text);

        let mut close = Button::new("");
        close.set_flat(true);
        close.set_animated(true);
        let _ = close.set_icon("close");
        let close = self.ui.add_child(panel, close);
        self.ui.set_tooltip(close, Some("Dismiss"));

        let mut buttons = Vec::new();
        for action in &notice.actions {
            let mut button = Button::new(&action.label);
            button.set_animated(true);
            let id = self.ui.add_child(panel, button);
            buttons.push((id, action.action.clone()));
        }
        let sweep = self.ui.add_child(
            panel,
            Panel::new()
                .with_color(accent.with_alpha(0.85))
                .with_radius(2.0),
        );
        self.ui.set_visible(sweep, false);

        let cards = &mut self.shell_state.toasts.cards;
        cards.push(Card {
            notice,
            panel,
            edge,
            icon,
            label,
            close,
            sweep,
            buttons,
            arrive: 0.0,
            leaving: false,
            leave: 0.0,
            elapsed: 0.0,
            ring_age: 0.0,
            sweep_phase: 0.0,
            swipe_x: 0.0,
            dragging: false,
            drag_start_x: 0.0,
        });
        let mut dropped = Vec::new();
        while cards.len() > MAX_CARDS {
            // One that asks something gives way last.
            let oldest = cards.iter().position(|card| card.notice.closed.is_none()).unwrap_or(0);
            dropped.push(cards.remove(oldest));
        }
        self.shell_close_cards(dropped);
        self.shell_state.toasts.placed_for = None;
    }

    /// Takes cards away that nobody pressed a button of.
    fn shell_close_cards(&mut self, cards: Vec<Card>) {
        for card in cards {
            self.ui.remove(card.panel);
            if let Some(closed) = card.notice.closed {
                self.queue.push(closed);
            }
        }
    }

    /// Stacks the cards up from the bottom right corner, above the status bar.
    fn shell_place_toasts(&mut self) {
        let viewport = self.ui.viewport();
        let font = self.ui.font.clone();
        let px = self.theme.typography().body_px(&font);
        let width = TOAST_W.min((viewport.width - MARGIN * 2.0).max(200.0));
        let text_w = (width - EDGE - PAD * 2.0 - GLYPH * 2.0 - 8.0).max(80.0);
        let mut from_bottom = self.chrome_float_floor() + MARGIN;

        // The newest at the bottom, the older ones above it.
        type Placed = (
            WidgetId,
            WidgetId,
            WidgetId,
            WidgetId,
            WidgetId,
            WidgetId,
            Vec<(WidgetId, String)>,
            f32,
            f32,
            f32,
            f32,
            f32,
        );
        let cards: Vec<Placed> = self
            .shell_state
            .toasts
            .cards
            .iter()
            .rev()
            .map(|c| {
                let buttons = c
                    .buttons
                    .iter()
                    .zip(&c.notice.actions)
                    .map(|((id, _), action)| (*id, action.label.clone()))
                    .collect();
                (
                    c.panel,
                    c.edge,
                    c.icon,
                    c.label,
                    c.close,
                    c.sweep,
                    buttons,
                    c.arrive,
                    c.leave,
                    c.swipe_x,
                    c.ring_age,
                    c.sweep_phase,
                )
            })
            .collect();
        for (
            panel,
            edge,
            icon,
            label,
            close,
            sweep,
            buttons,
            arrive,
            leave,
            swipe_x,
            ring_age,
            sweep_phase,
        ) in cards
        {
            // The label says how tall its words are, because it wraps them with its own text size
            // and row pitch. Counting rows here cut the last one of a long notice in half.
            let text_h = self
                .ui
                .get::<Label>(label)
                .map_or(0.0, |l| l.measure(&font, vec2(text_w, f32::INFINITY)).y)
                .max(font.line_height(px))
                .ceil();
            let left = EDGE + PAD + GLYPH + 8.0;
            let widths: Vec<f32> =
                buttons.iter().map(|(_, caption)| (font.measure(caption, px).x + 28.0).ceil()).collect();
            let places = button_places(&widths, left, width - PAD);
            let button_room = match places.last() {
                Some(&(_, last, _)) => (last as f32 + 1.0) * (BUTTON_H + BUTTON_APART) - BUTTON_APART + BUTTON_GAP,
                None => 0.0,
            };
            let height = (text_h + PAD * 2.0 + button_room).max(56.0);
            let inv = 1.0 - arrive.clamp(0.0, 1.0);
            let ease = 1.0 - inv * inv * inv;
            let slide_x = ARRIVE_SLIDE * (1.0 - ease) + swipe_x;
            let alpha = (ease * (1.0 - leave.clamp(0.0, 1.0))).clamp(0.0, 1.0);
            if let Some(surface) = self.ui.get_mut::<ToastSurface>(panel) {
                surface.alpha = alpha;
            }
            let _ = ring_age;
            self.ui.set_style(
                panel,
                Style {
                    anchor: Origin::BottomRight,
                    pivot: Some(Origin::BottomRight),
                    position: vec2(-MARGIN + slide_x, -from_bottom),
                    size: vec2(width, height),
                    ..Style::default()
                },
            );
            let place = |ui: &mut horizon_ui::Ui, id: WidgetId, x: f32, y: f32, w: f32, h: f32| {
                ui.set_style(
                    id,
                    Style {
                        anchor: Origin::TopLeft,
                        pivot: Some(Origin::TopLeft),
                        position: vec2(x, y),
                        size: vec2(w, h),
                        ..Style::default()
                    },
                );
            };
            place(&mut self.ui, edge, 0.0, 0.0, EDGE, height);
            place(&mut self.ui, icon, EDGE + PAD, PAD - 2.0, GLYPH, GLYPH);
            place(
                &mut self.ui,
                label,
                EDGE + PAD + GLYPH + 8.0,
                PAD,
                text_w,
                height - PAD * 2.0 - button_room,
            );
            place(&mut self.ui, close, width - GLYPH - 6.0, 6.0, GLYPH, GLYPH);
            // Indeterminate 4px progress sweep bar along the bottom (1.4s cycle).
            let bar_w = (width * 0.28).max(48.0);
            let bar_x = (sweep_phase / SWEEP_SECS) * (width + bar_w) - bar_w;
            place(
                &mut self.ui,
                sweep,
                bar_x.max(0.0),
                height - 4.0,
                bar_w.min((width - bar_x.max(0.0)).max(0.0)),
                4.0,
            );
            let first_y = height - PAD - (button_room - BUTTON_GAP);
            for ((button, _), (x, row, button_w)) in buttons.into_iter().zip(places) {
                let y = first_y + row as f32 * (BUTTON_H + BUTTON_APART);
                place(&mut self.ui, button, x, y, button_w, BUTTON_H);
            }
            from_bottom += height + GAP;
        }
        self.ui.request_redraw();
    }

    /// Dismisses a card when its × is pressed. Returns `true` when `widget` belongs to a card
    /// (its action is consumed).
    ///
    /// **Called by** [`HexApp::shell_route_menu_action`], so `drain_ui_actions` needs no new hook.
    pub(super) fn shell_route_toast_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let cards = &self.shell_state.toasts.cards;
        let Some(index) = cards.iter().position(|c| {
            [c.panel, c.edge, c.icon, c.label, c.close].contains(&widget)
                || c.buttons.iter().any(|(id, _)| *id == widget)
        }) else {
            return false;
        };
        // An action button does its action, then the card has said what it had to.
        if matches!(action, Action::Pressed)
            && let Some((_, pressed)) = cards[index].buttons.iter().find(|(id, _)| *id == widget)
        {
            let pressed = pressed.clone();
            let card = self.shell_state.toasts.cards.remove(index);
            self.ui.remove(card.panel);
            self.shell_state.toasts.placed_for = None;
            self.queue.push(pressed);
            return true;
        }
        if matches!(action, Action::Pressed) && cards[index].close == widget {
            let card = self.shell_state.toasts.cards.remove(index);
            self.shell_close_cards(vec![card]);
            self.shell_state.toasts.placed_for = None;
        }
        true
    }

    /// Presses the button `label` of the newest card, or its × without one.
    #[cfg(test)]
    pub(in crate::app) fn shell_press_card(&mut self, label: Option<&str>) {
        let card = self.shell_state.toasts.cards.last().expect("a card");
        let button = |label: &str| card.notice.actions.iter().position(|action| action.label == label);
        let widget = label.map_or(card.close, |label| card.buttons[button(label).expect("that button")].0);
        assert!(self.shell_route_toast_action(widget, &Action::Pressed));
    }

    /// Opens the history of what was said, the newest first; a pick says it again
    /// (as the status message, not as a new notice).
    pub(super) fn shell_open_notification_history(&mut self) {
        let history = self.shell_state.toasts.history.clone();
        if history.is_empty() {
            self.set_status("There is nothing in the notification history yet.", false);
            return;
        }
        let now = self.started_at.elapsed().as_secs_f64();
        let mut rows = Vec::new();
        for (index, notice) in history.iter().enumerate().rev() {
            let id = format!("notifications.said:{index}");
            let mut row =
                PaletteCommand::new(id.clone(), notice.text.clone(), AppAction::RunCommand(id));
            row.detail = ago(now - notice.at);
            row.icon = notice.severity.icon().to_owned();
            rows.push(row);
        }
        self.shell_open_picker_rows("Notifications", "Notifications, newest first", rows);
    }

    /// Says history entry `index` again as the status message, without making it a new notice.
    pub(super) fn shell_say_notice_again(&mut self, index: usize) {
        let Some(notice) = self.shell_state.toasts.history.get(index).cloned() else {
            return;
        };
        self.shell_state.toasts.seen_message = notice.text.clone();
        self.set_status(notice.text, notice.severity == NoticeSeverity::Error);
    }

    /// Registers the notification commands with the command palette.
    pub(super) fn shell_register_notification_commands(&mut self) {
        let mut row = PaletteCommand::new(
            "notifications.show",
            "Show Notifications",
            AppAction::RunCommand("notifications.show".to_owned()),
        );
        row.category = "View".to_owned();
        row.icon = "bell".to_owned();
        row.source = CommandSource::Menu;
        self.shell_state.palette.register_command(row);
    }
}

/// `12 s ago`, `3 min ago`: how long since a notice, for its row.
fn ago(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    if seconds < 60.0 {
        format!("{seconds:.0} s ago")
    } else if seconds < 3600.0 {
        format!("{:.0} min ago", seconds / 60.0)
    } else {
        format!("{:.0} h ago", seconds / 3600.0)
    }
}

/// Where the buttons of a card go, as x, row and width. One that has no room beside the others starts a row.
fn button_places(widths: &[f32], left: f32, right: f32) -> Vec<(f32, usize, f32)> {
    let (mut x, mut row) = (left, 0);
    let mut places = Vec::with_capacity(widths.len());
    for &width in widths {
        let width = width.min(right - left);
        if x > left && x + width > right {
            (x, row) = (left, row + 1);
        }
        places.push((x, row, width));
        x += width + BUTTON_APART;
    }
    places
}

#[cfg(test)]
mod message_tests {
    use super::{BUTTON_APART, button_places, message_leaves};

    #[test]
    fn a_button_that_has_no_room_starts_a_row() {
        assert_eq!(button_places(&[100.0, 80.0], 40.0, 300.0), [(40.0, 0, 100.0), (140.0 + BUTTON_APART, 0, 80.0)]);
        assert_eq!(
            button_places(&[180.0, 160.0, 50.0], 40.0, 300.0),
            [(40.0, 0, 180.0), (40.0, 1, 160.0), (200.0 + BUTTON_APART, 1, 50.0)]
        );
        assert_eq!(button_places(&[900.0], 40.0, 300.0), [(40.0, 0, 260.0)]);
        assert!(button_places(&[], 40.0, 300.0).is_empty());
    }

    #[test]
    fn a_message_goes_unless_it_is_an_error_or_work_goes_on() {
        assert!(message_leaves("Saved 'main.rs'", false));
        assert!(!message_leaves("Save failed", true));
        assert!(!message_leaves("Asking the server…", false));
        assert!(!message_leaves("Building...", false));
    }
}
