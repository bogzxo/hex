//! Notices in the bottom right corner. What Hex says as an error comes up as a card, and goes by itself after some seconds. One
//! that asks something stays, and so does an error with buttons. Everything said, errors or not, is kept in a history that the bell
//! in the status bar (and Show Notifications in the command palette) opens.
//!
//! The source is the status message of the host ([`HexApp::set_status`]). A message that changes is a notice, an error one is also
//! a card. The card itself is [`NoticeCard`] of Horizon UI.

use glam::vec2;
use horizon_core::Origin;
use horizon_layout::Style;
use horizon_ui::look::{Icon, space, time};
use horizon_ui::notices::{NoticeCard, Pressed, Words};
use horizon_ui::theme::Tone;
use horizon_ui::{Action, WidgetId};

use super::super::HexApp;
use crate::bridge::AppAction;
use crate::palette::{CommandSource, PaletteCommand};
use crate::settings::keys_shown;

/// Width of a card, narrower where the window is.
const TOAST_W: f32 = 440.0;
/// Room between a card and the window's edge.
const MARGIN: f32 = space::EDGE;
/// Room between two cards.
const GAP: f32 = space::INNER;
/// How far beside its place a card comes in.
const ARRIVE_SLIDE: f32 = space::APART;
/// How many cards are up at once; the oldest give way. A question never does, that would answer it, and only one of them is seen.
const MAX_CARDS: usize = 4;
/// How many notices the history keeps.
const HISTORY_MAX: usize = 100;
/// In front of everything the main `Ui` holds, like the menus.
use crate::app::windows::TOAST_Z;

/// How serious a notice is, which gives its card the sign and the color of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::app) enum NoticeSeverity {
    #[default]
    Info,
    Warning,
    Error,
}

impl NoticeSeverity {
    /// The sign on the card, and its color. What only tells something went well.
    const fn sign(self, asks: bool) -> (Icon, Tone) {
        match self {
            Self::Info if asks => (Icon::INFO, Tone::Neutral),
            Self::Info => (Icon::CHECK, Tone::Success),
            Self::Warning => (Icon::WARNING, Tone::Warning),
            Self::Error => (Icon::ERROR, Tone::Danger),
        }
    }

    /// Codicon of its row in the history.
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
            Self::Info => 5.0,
            Self::Warning => 11.0,
            Self::Error => 14.0,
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
    /// The text as the card says it.
    pub words: Words,
    pub severity: NoticeSeverity,
    pub actions: Vec<NoticeAction>,
    /// Asks for an answer, so the card stays until there is one.
    pub asks: bool,
    /// What happens when the card of a question goes without one of its buttons.
    pub closed: Option<AppAction>,
    /// The button that changes nothing, for a question whose other answer runs foreign code or can't be taken back. The keyboard
    /// begins at it.
    pub careful: Option<usize>,
    pub at: f64,
}

impl Notice {
    fn new(severity: NoticeSeverity, text: String, actions: Vec<NoticeAction>) -> Self {
        Self { words: Words::of(&text), text, severity, actions, asks: false, closed: None, careful: None, at: 0.0 }
    }

    /// How long its card stays, in seconds. `None` for one that waits for somebody.
    fn stays_for(&self) -> Option<f64> {
        let waits = self.asks || (self.severity == NoticeSeverity::Error && !self.actions.is_empty());
        (!waits).then(|| self.severity.stays_for())
    }
}

/// A card on the screen.
struct Card {
    notice: Notice,
    panel: WidgetId,
    /// How far it has come, and how far it has gone, from 0 to 1.
    arrive: f32,
    leaving: bool,
    leave: f32,
    /// From when on the time counts that it stays, in seconds since the start.
    since: f64,
    /// Somebody points at it or the window isn't in front, so its time doesn't count.
    held: bool,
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
    /// When the cards last moved, in seconds since the start.
    moved: f64,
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
    /// When the next message or card goes, in milliseconds since the start. A window that rests has to wake for it.
    pub(in crate::app) fn shell_message_ends_ms(&self) -> Option<u64> {
        let toasts = &self.shell_state.toasts;
        let cards = toasts.cards.iter().filter(|card| !card.leaving && !card.held);
        let ends = cards.filter_map(|card| Some(card.since + card.notice.stays_for()?));
        ends.chain(toasts.message_ends).min_by(f64::total_cmp).map(|end| (end * 1000.0).ceil() as u64)
    }

    /// Seconds since the start.
    fn shell_now(&self) -> f64 {
        self.now_ms() as f64 / 1000.0
    }

    /// Says `text` as a notice of `severity` with optional buttons.
    /// It is in the history always; it is a card when it is a warning or an error, or has buttons.
    #[allow(dead_code)] // for the modules that report things: tests, tools, vcs, notebooks
    pub(in crate::app) fn shell_notify(
        &mut self,
        severity: NoticeSeverity,
        text: impl Into<String>,
        actions: Vec<NoticeAction>,
    ) {
        self.shell_say(Notice::new(severity, text.into(), actions));
    }

    /// Asks something on a card that stays until a button of it is pressed. `closed` happens when it goes without that.
    pub(in crate::app) fn shell_ask(
        &mut self,
        severity: NoticeSeverity,
        text: impl Into<String>,
        actions: Vec<NoticeAction>,
        closed: Option<AppAction>,
    ) {
        self.shell_say(Notice { asks: true, closed, ..Notice::new(severity, text.into(), actions) });
    }

    /// Asks whether something may run that can be anybody's. Neither answer stands out, `not_now` is the one that Enter gives, and
    /// the place it is in stands there in full.
    pub(in crate::app) fn shell_ask_for_trust(&mut self, words: Words, yes: NoticeAction, not_now: AppAction) {
        let actions = vec![yes, NoticeAction::new("Not Now", not_now.clone())];
        let question = Notice::new(NoticeSeverity::Warning, words.text(), actions);
        self.shell_say(Notice { words, asks: true, closed: Some(not_now), careful: Some(1), ..question });
    }

    /// Asks something where a yes needs thought. No answer stands out, `careful` is the one of `actions` that changes nothing and
    /// that Enter gives, and `closed` is what happens when the card goes without an answer.
    pub(in crate::app) fn shell_ask_carefully(&mut self, text: String, actions: Vec<NoticeAction>, careful: usize, closed: AppAction) {
        let question = Notice::new(NoticeSeverity::Warning, text, actions);
        self.shell_say(Notice { asks: true, closed: Some(closed), careful: Some(careful), ..question });
    }

    fn shell_say(&mut self, notice: Notice) {
        if notice.text.is_empty() {
            return;
        }
        let now = self.shell_now();
        let toasts = &mut self.shell_state.toasts;
        // Whoever waits for an answer gets one of its own, also when two ask the same.
        if notice.closed.is_none() {
            if toasts.pending.iter().any(|waits| waits.text == notice.text) {
                return;
            }
            // The same again is one card that stands longer.
            if let Some(card) = toasts.cards.iter_mut().find(|card| !card.leaving && card.notice.text == notice.text) {
                card.since = now;
                return;
            }
        }
        toasts.pending.push(notice);
    }

    /// What was `said` isn't true any more: its cards go, and the status line is empty if it still has it.
    pub(in crate::app) fn shell_take_back(&mut self, said: &[String]) {
        let toasts = &mut self.shell_state.toasts;
        toasts.pending.retain(|notice| !said.contains(&notice.text));
        for card in toasts.cards.iter_mut().filter(|card| said.contains(&card.notice.text)) {
            // It isn't the user who closes it.
            card.notice.closed = None;
            card.leaving = true;
        }
        if said.contains(&self.status.message) {
            self.set_status(String::new(), false);
        }
        self.ui.request_redraw();
    }

    /// The buttons of the cards that stay or come next.
    #[cfg(test)]
    pub(in crate::app) fn shell_open_cards_test(&self) -> Vec<Vec<String>> {
        let toasts = &self.shell_state.toasts;
        let there = toasts.cards.iter().filter(|card| !card.leaving).map(|card| &card.notice).chain(&toasts.pending);
        there.map(|notice| notice.actions.iter().map(|action| action.label.clone()).collect()).collect()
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

    /// The question that is seen.
    #[cfg(test)]
    pub(in crate::app) fn shell_asks(&self) -> Option<String> {
        let mut asks = self.shell_state.toasts.cards.iter().filter(|card| card.notice.asks && !card.leaving && self.ui.is_visible(card.panel));
        let seen = asks.next().map(|card| card.notice.text.clone());
        assert!(asks.next().is_none(), "two questions are seen at once");
        seen
    }

    /// Where the newest card is that is seen.
    /// How serious the newest card is.
    #[cfg(test)]
    pub(in crate::app) fn shell_card_severity(&self) -> NoticeSeverity {
        self.shell_state.toasts.cards.last().expect("a card").notice.severity
    }

    /// Where the newest card is.
    #[cfg(test)]
    pub(in crate::app) fn shell_card_bounds(&self) -> horizon_core::Rect {
        let card = &self.shell_state.toasts.cards[self.shell_front_card().expect("a card")];
        self.ui.bounds(card.panel).expect("a place")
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
    pub(super) fn shell_sync_toasts(&mut self, pointer: glam::Vec2) {
        let now = self.shell_now();
        self.shell_collect_notice(now);

        let pending = std::mem::take(&mut self.shell_state.toasts.pending);
        for notice in pending {
            self.shell_push_notice(Notice { at: now, ..notice });
        }

        let mut cards_to_remove = Vec::new();
        let mut animate = false;
        let toasts = &mut self.shell_state.toasts;
        // A rest before this frame is no part of a movement.
        let dt = (now - std::mem::replace(&mut toasts.moved, now)).clamp(0.0, 0.05) as f32;
        for card in &mut toasts.cards {
            if card.leaving {
                card.leave = (card.leave + dt / time::CALM).min(1.0);
                animate = true;
                if card.leave >= 1.0 {
                    cards_to_remove.push(card.panel);
                }
                continue;
            }
            if card.arrive < 1.0 {
                card.arrive = (card.arrive + dt / time::CALM).min(1.0);
                animate = true;
            }
            let pointed_at = self.ui.bounds(card.panel).is_some_and(|bounds| bounds.contains(pointer));
            let held = pointed_at || !self.window_focused;
            if held || card.held {
                card.since = now;
            }
            card.held = held;
            if card.notice.stays_for().is_some_and(|stays| now >= card.since + stays) {
                card.leaving = true;
                animate = true;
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
        self.shell_push_notice(Notice { at: now, ..Notice::new(severity, text, Vec::new()) });
    }

    /// Whether anything was told since the start.
    pub(super) fn shell_has_history(&self) -> bool {
        !self.shell_state.toasts.history.is_empty()
    }

    /// Keeps `notice` in the history and makes a card of it when it is a warning or an error, or
    /// has buttons. A plain info stays a status message.
    fn shell_push_notice(&mut self, notice: Notice) {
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
        let now = self.shell_now();
        let choices = notice.actions.iter().map(|action| action.label.clone()).collect();
        let (sign, tone) = notice.severity.sign(notice.asks);
        let mut card = NoticeCard::new(notice.words.clone(), sign, tone).with_choices(choices);
        if notice.asks {
            card = card.that_asks(notice.careful);
        }
        card.strength = 0.0;
        let panel = self.ui.add(card);
        self.ui.set_z(panel, TOAST_Z);

        let cards = &mut self.shell_state.toasts.cards;
        cards.push(Card { notice, panel, arrive: 0.0, leaving: false, leave: 0.0, since: now, held: false });
        let mut dropped = Vec::new();
        while cards.iter().filter(|card| !card.notice.asks).count() > MAX_CARDS {
            // One that waits for somebody gives way last.
            let goes = cards.iter().position(|card| card.notice.stays_for().is_some());
            let Some(oldest) = goes.or_else(|| cards.iter().position(|card| !card.notice.asks)) else { break };
            dropped.push(cards.remove(oldest));
        }
        self.shell_close_cards(dropped);
    }

    /// Takes cards away that nobody pressed a button of.
    fn shell_close_cards(&mut self, cards: Vec<Card>) {
        self.shell_state.toasts.placed_for = None;
        for card in cards {
            self.shell_remove_card(card.panel);
            if let Some(closed) = card.notice.closed {
                self.queue.push(closed);
            }
        }
    }

    /// The keyboard goes back to the text when it was on the card.
    fn shell_remove_card(&mut self, panel: WidgetId) {
        let had_keyboard = self.ui.focused() == Some(panel);
        self.ui.remove(panel);
        if had_keyboard {
            self.focus_center();
        }
    }

    /// The question that is seen, which is the oldest. A newer one waits behind it, so that no question changes under the pointer of
    /// whoever is about to answer it.
    fn shell_question(&self) -> Option<usize> {
        self.shell_state.toasts.cards.iter().position(|card| card.notice.asks && !card.leaving)
    }

    /// The newest card that is seen.
    #[cfg(test)]
    fn shell_front_card(&self) -> Option<usize> {
        let question = self.shell_question();
        self.shell_state.toasts.cards.iter().enumerate().rposition(|(at, card)| !card.leaving && (!card.notice.asks || Some(at) == question))
    }

    /// Stacks the cards up from the bottom right corner, above the status bar. Of several questions the oldest is there, and the
    /// next one comes when that is answered.
    fn shell_place_toasts(&mut self) {
        let viewport = self.ui.viewport();
        let font = self.ui.font.clone();
        let width = TOAST_W.min((viewport.width - MARGIN * 2.0).max(200.0));
        let mut from_bottom = self.chrome_float_floor() + MARGIN;
        let keys = self.keybindings.borrow().shortcut_of("notifications.accept").map(keys_shown);
        let hint = keys.map(|keys| format!("{keys} to answer")).unwrap_or_default();
        let less_motion = self.ui.appearance().reduce_motion;

        let question = self.shell_question();
        // The newest at the bottom, the older ones above it.
        let cards = std::mem::take(&mut self.shell_state.toasts.cards);
        // One that goes was the oldest until now.
        let goes = cards.iter().position(|card| card.notice.asks).filter(|at| cards[*at].leaving);
        let waiting = cards.iter().filter(|card| card.notice.asks && !card.leaving).count();
        for (at, card) in cards.iter().enumerate().rev() {
            let is_shown = !card.notice.asks || Some(at) == question || Some(at) == goes;
            self.ui.set_visible(card.panel, is_shown);
            if !is_shown {
                continue;
            }
            let ease = if less_motion { 1.0 } else { 1.0 - (1.0 - card.arrive.clamp(0.0, 1.0)).powi(3) };
            let has_keyboard = self.ui.focused() == Some(card.panel);
            let Some(shown) = self.ui.get_mut::<NoticeCard>(card.panel) else {
                continue;
            };
            shown.strength = if less_motion { 1.0 } else { ease * (1.0 - card.leave.clamp(0.0, 1.0)) };
            shown.queue = if card.notice.asks && waiting > 1 { format!("1 of {waiting}") } else { String::new() };
            shown.hint.clone_from(&hint);
            let height = shown.height(&font, width, has_keyboard);
            self.ui.set_style(
                card.panel,
                Style {
                    anchor: Origin::BottomRight,
                    pivot: Some(Origin::BottomRight),
                    position: vec2(-MARGIN + ARRIVE_SLIDE * (1.0 - ease), -from_bottom),
                    size: vec2(width, height),
                    ..Style::default()
                },
            );
            from_bottom += height + GAP;
        }
        self.shell_state.toasts.cards = cards;
        self.ui.request_redraw();
    }

    /// Does what a press on a card says. `true` when `widget` is a card.
    ///
    /// **Called by** [`HexApp::shell_route_menu_action`], so `drain_ui_actions` needs no new hook.
    pub(super) fn shell_route_toast_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let cards = &self.shell_state.toasts.cards;
        let Some(index) = cards.iter().position(|card| card.panel == widget) else {
            return false;
        };
        let Some(pressed) = Pressed::of(action) else {
            return true;
        };
        let does = match pressed {
            Pressed::Choice(choice) => cards[index].notice.actions.get(choice).map(|choice| choice.action.clone()),
            Pressed::Closed => None,
        };
        let card = self.shell_state.toasts.cards.remove(index);
        match does {
            // The card has said what it had to.
            Some(does) => {
                self.shell_remove_card(card.panel);
                self.shell_state.toasts.placed_for = None;
                self.queue.push(does);
            }
            None => self.shell_close_cards(vec![card]),
        }
        true
    }

    /// Presses the first button of the newest card that has one, for whoever has the hands on the keyboard. A question of trust gets
    /// the keyboard instead, at the answer that changes nothing.
    pub(super) fn shell_accept_notice(&mut self) {
        let question = self.shell_question();
        let cards = self.shell_state.toasts.cards.iter().enumerate().rev();
        let mut open = cards.filter(|(at, card)| !card.leaving && !card.notice.actions.is_empty() && (!card.notice.asks || Some(*at) == question));
        match open.next().map(|(_, card)| (card.panel, card.notice.careful.is_some())) {
            Some((card, true)) => {
                self.ui.set_focus(Some(card));
                self.shell_place_toasts();
            }
            Some((card, false)) => {
                self.shell_route_toast_action(card, &Pressed::Choice(0).action());
            }
            None => self.set_status("There is no notification with a button.", false),
        }
    }

    /// Closes all cards, as their × does.
    pub(super) fn shell_close_notices(&mut self) {
        let cards = std::mem::take(&mut self.shell_state.toasts.cards);
        self.shell_close_cards(cards);
        self.ui.request_redraw();
    }

    /// Presses the button `label` of the newest card that is seen, or its × without one.
    #[cfg(test)]
    pub(in crate::app) fn shell_press_card(&mut self, label: Option<&str>) {
        let card = &self.shell_state.toasts.cards[self.shell_front_card().expect("a card")];
        let button = |label: &str| card.notice.actions.iter().position(|action| action.label == label).expect("that button");
        let pressed = label.map_or(Pressed::Closed, |label| Pressed::Choice(button(label)));
        assert!(self.shell_route_toast_action(card.panel, &pressed.action()));
    }

    /// Opens the history of what was said, the newest first; a pick says it again (as the status message, not as a new
    /// notice). One with buttons is a card again.
    pub(super) fn shell_open_notification_history(&mut self) {
        let history = self.shell_state.toasts.history.clone();
        if history.is_empty() {
            self.set_status("There is nothing in the notification history yet.", false);
            return;
        }
        let now = self.shell_now();
        let mut rows = Vec::new();
        for (index, notice) in history.iter().enumerate().rev() {
            let id = format!("notifications.said:{index}");
            let mut row =
                PaletteCommand::new(id.clone(), notice.text.clone(), AppAction::RunCommand(id));
            row.detail = ago(now - notice.at);
            row.icon = notice.severity.icon().to_owned();
            rows.push(row);
        }
        self.dawn_pick_command("Notifications, the newest first", rows);
    }

    /// Says history entry `index` again as the status message, without making it a new notice.
    pub(super) fn shell_say_notice_again(&mut self, index: usize) {
        let Some(notice) = self.shell_state.toasts.history.get(index).cloned() else {
            return;
        };
        // The buttons of a question answer what was asked then, which may be over.
        if !notice.asks && !notice.actions.is_empty() {
            let stands = self.shell_state.toasts.cards.iter().any(|card| !card.leaving && card.notice.text == notice.text);
            if !stands {
                self.shell_add_card(notice);
            }
            return;
        }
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

#[cfg(test)]
mod message_tests {
    use super::message_leaves;

    #[test]
    fn a_message_goes_unless_it_is_an_error_or_work_goes_on() {
        assert!(message_leaves("Saved 'main.rs'", false));
        assert!(!message_leaves("Save failed", true));
        assert!(!message_leaves("Asking the server…", false));
        assert!(!message_leaves("Building...", false));
    }
}
