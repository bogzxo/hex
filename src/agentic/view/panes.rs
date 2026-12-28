//! The parts of the workspace that Horizon UI has: the list of chats, the line above a chat and the cards of its agents. Hex
//! fills them and does what they say.

use horizon_ui::chat::{ChatCards, ChatGroup, ChatListEvent, ChatRow, ChatTitleEvent, ChatWorkEvent};
use horizon_ui::controls::Tool;
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Variant;
use horizon_ui::theme::Tone;
use horizon_ui::{Action, Paint};

use super::{AgenticEvent, AgenticView, Event, EventCtx, Focus, Frame, Hit, InputEvent, Key, MouseButton, Phase, Rect, Vec2, ViewSnapshot, Widget};
use crate::agentic::model::Side;
use crate::agentic::rows::Part;

/// The ids of the buttons above a chat, and of the one above the cards.
const CHATS: &str = "chats";
const STOP: &str = "stop";
const SIDE: &str = "side";
pub(super) const MORE: &str = "more";
const STOP_ALL: &str = "stop-all";

/// A chat or an agent as the list shows it, and what can be done with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewChat {
    pub row: ChatRow,
    pub running: bool,
    pub has_messages: bool,
    /// It is over and has said something.
    pub has_answer: bool,
    /// It or somebody who works for it has changed files that nobody has accepted yet.
    pub has_changes: bool,
}

/// What the agents of the chat do, for the tab about them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewWork {
    /// How many agents the chat has.
    pub many: usize,
    /// What all of them took.
    pub says: String,
    pub can_stop: bool,
    pub cards: Vec<ChatCards>,
    pub foot: String,
}

/// One of the parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    List,
    Title,
    Work,
}

impl Pane {
    const ALL: [Self; 3] = [Self::List, Self::Title, Self::Work];
}

/// Where they were painted last. One that isn't shown has no place.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Panes {
    pub(super) list: Rect,
    title: Rect,
    pub(super) work: Rect,
}

/// What the buttons above a chat depend on: whether the list, the column at the right and that in place of the chat are shown,
/// and whether something can be stopped.
pub(super) type TitleKey = [bool; 4];

/// The groups of the list in their order.
pub(super) fn groups() -> Vec<ChatGroup> {
    // The old ones are many, and seldom what somebody looks for.
    let group = |part: Part| ChatGroup { name: part.name().to_owned(), tone: if part == Part::NeedsYou { Tone::Warning } else { Tone::Neutral }, starts_closed: part == Part::Before };
    Part::ALL.map(group).to_vec()
}

/// Runs a part as if it were a widget of its own, and says whether it took the event.
fn host<W: Widget>(part: &mut W, area: Rect, holds: bool, ctx: &mut EventCtx, run: impl FnOnce(&mut W, &mut EventCtx)) -> bool {
    let mut child = ctx.nested(area);
    child.focused = ctx.focused && holds;
    run(part, &mut child);
    // What it wants is asked of it afterwards.
    let _: Vec<Action> = child.take_actions();
    ctx.absorb(child)
}

impl AgenticView {
    /// Hands the parts over what they show.
    pub(super) fn fill_panes(&mut self, snap: &ViewSnapshot) {
        let rows = snap.chats.iter().map(|chat| chat.row.clone()).collect();
        self.list.set_rows(rows, snap.selected_chat, snap.filter_active);
        let name = if snap.title.is_empty() { "New chat" } else { &snap.title };
        match &snap.trouble {
            Some(trouble) => self.title.set(&snap.above, name, trouble, Tone::Warning),
            None => self.title.set(&snap.above, name, &snap.about, Tone::Neutral),
        }
        let stop = Tool::new(STOP_ALL, "Stop All").with_variant(Variant::Secondary).with_tip("Stop all agents of this chat");
        self.work.set_head(&snap.work.says, if snap.work.can_stop { vec![stop] } else { Vec::new() });
        self.work.set(snap.work.cards.clone(), snap.selected_chat.filter(|_| snap.agent.is_some()), &snap.work.foot);
    }

    /// The buttons above the chat. Those of the panes are there while their pane isn't.
    pub(super) fn lay_title(&mut self, has_side: bool) {
        let key = [self.snap.fleet_visible, has_side, self.side_open, self.snap.can_stop];
        if self.title_key == Some(key) {
            return;
        }
        self.title_key = Some(key);
        let button = |id: &str, icon: Icon, tip: &str| Tool::new(id, "").with_icon(Some(icon)).with_tip(tip);
        let before = if self.snap.fleet_visible { Vec::new() } else { vec![button(CHATS, Icon::LIST, "Show the Chats")] };
        let mut behind = Vec::new();
        if self.snap.can_stop {
            behind.push(Tool::new(STOP, "Stop").with_variant(Variant::Secondary).with_tip("Stop the agent (Esc)"));
        }
        if !has_side {
            behind.push(button(SIDE, Icon::SPLIT, "Changes, plan and other agents").chosen(self.side_open));
        }
        behind.push(button(MORE, Icon::MORE, "More"));
        self.title.set_tools(before, behind);
    }

    /// Where the parts are in a frame.
    pub(super) fn panes_of(&self, frame: &Frame) -> Panes {
        let is_open = frame.fleet.width >= super::FLEET[0] * 0.5;
        let shows_agents = self.snap.side == Side::Agents && !frame.side.is_empty();
        Panes {
            list: if is_open { frame.fleet } else { Rect::ZERO },
            title: frame.title,
            work: if shows_agents { Self::side_body(frame.side) } else { Rect::ZERO },
        }
    }

    fn place_of_pane(&self, pane: Pane) -> Rect {
        let panes = self.panes.get();
        match pane {
            Pane::List => panes.list,
            Pane::Title => panes.title,
            Pane::Work => panes.work,
        }
    }

    /// Which part is at `point`. The lines between the panes, over which one drags them wider, come before it.
    pub(super) fn pane_at(&self, point: Vec2) -> Option<Pane> {
        if matches!(self.hit_at(point), Some(Hit::FleetGrip | Hit::SideGrip)) {
            return None;
        }
        Pane::ALL.into_iter().find(|pane| self.place_of_pane(*pane).contains(point))
    }

    fn holds(&self, pane: Pane) -> bool {
        self.focus == Some(match pane {
            Pane::List => Focus::List,
            Pane::Title => Focus::Title,
            Pane::Work => Focus::Work,
        })
    }

    /// Gives an event to a part and does what it says then. `true` when the part took it.
    fn send_to_pane(&mut self, pane: Pane, ctx: &mut EventCtx, event: &Event) -> bool {
        let (area, holds) = (self.place_of_pane(pane), self.holds(pane));
        let is_key = matches!(event.event, InputEvent::Key { .. });
        let is_taken = match pane {
            Pane::List => host(&mut self.list, area, holds, ctx, |list, ctx| list.event(ctx, event)),
            Pane::Title => host(&mut self.title, area, holds, ctx, |title, ctx| title.event(ctx, event)),
            Pane::Work => host(&mut self.work, area, holds, ctx, |work, ctx| work.event(ctx, event)),
        };
        self.hear_panes(ctx, is_key);
        is_taken
    }

    /// Does what the person wants in the parts. With the keyboard, whoever opens a chat goes on to write in it.
    fn hear_panes(&mut self, ctx: &mut EventCtx, by_key: bool) {
        for event in self.list.take_events() {
            match event {
                ChatListEvent::New => {
                    self.events.push(AgenticEvent::NewChat);
                    self.focus_composer();
                }
                ChatListEvent::Open(id) => {
                    self.events.push(AgenticEvent::SelectChat(id));
                    if by_key {
                        self.focus_composer();
                    }
                }
                ChatListEvent::Close(id) => self.events.push(AgenticEvent::CloseChats(vec![id])),
                ChatListEvent::Search(text) => self.events.push(AgenticEvent::Filter(text)),
                ChatListEvent::Rename(id, name) => self.events.push(AgenticEvent::RenameChat(id, name)),
                ChatListEvent::Menu(chats, at) => self.open_chats_menu(&chats, Rect::new(at.x, at.y, 0.0, 0.0)),
            }
        }
        for event in self.title.take_events() {
            match event {
                ChatTitleEvent::Above(id) => self.events.push(AgenticEvent::SelectChat(id)),
                ChatTitleEvent::Tool(id) => match id.as_str() {
                    CHATS => self.events.push(AgenticEvent::ToggleFleet),
                    STOP => self.events.push(AgenticEvent::Stop),
                    SIDE => self.side_open = !self.side_open,
                    _ => {
                        let place = self.title.tool_place(&ctx.font, self.place_of_pane(Pane::Title), MORE);
                        self.open_more_menu(place.unwrap_or_default());
                    }
                },
            }
        }
        for event in self.work.take_events() {
            match event {
                ChatWorkEvent::Open(id) => self.events.push(AgenticEvent::SelectChat(id)),
                ChatWorkEvent::Tool(_) => self.events.extend(self.snap.selected_chat.map(AgenticEvent::StopAgents)),
                ChatWorkEvent::Menu(id, at) => self.open_chats_menu(&[id], Rect::new(at.x, at.y, 0.0, 0.0)),
            }
        }
    }

    /// Gives the parts what is for them. `true` when nothing else is to be done with the event.
    pub(super) fn panes_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        match &event.event {
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down => {
                let Some(pane) = self.pane_at(pointer.position) else { return false };
                match pane {
                    Pane::List if pointer.button != MouseButton::Middle => self.focus = Some(Focus::List),
                    Pane::Work if pointer.button != MouseButton::Middle => self.focus = Some(Focus::Work),
                    _ => {}
                }
                ctx.focus();
                let is_taken = self.send_to_pane(pane, ctx, event);
                ctx.redraw();
                // The middle button scrolls where it does nothing else.
                pointer.button != MouseButton::Middle || is_taken
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => {
                Pane::ALL.into_iter().for_each(|pane| _ = self.send_to_pane(pane, ctx, event));
                false
            }
            InputEvent::MouseMotion(_) => {
                Pane::ALL.into_iter().for_each(|pane| _ = self.send_to_pane(pane, ctx, event));
                false
            }
            InputEvent::Pointer(_) => {
                let taken = Pane::ALL.map(|pane| self.send_to_pane(pane, ctx, event));
                taken.contains(&true)
            }
            InputEvent::Scroll(_) => match self.pane_at(event.mouse) {
                Some(pane @ (Pane::List | Pane::Work)) => {
                    self.send_to_pane(pane, ctx, event);
                    true
                }
                _ => false,
            },
            InputEvent::Focus(_) => {
                Pane::ALL.into_iter().for_each(|pane| _ = self.send_to_pane(pane, ctx, event));
                false
            }
            InputEvent::Key { key, down: true, .. } => {
                let Some(pane) = Pane::ALL.into_iter().find(|pane| self.holds(*pane)) else { return false };
                if self.place_of_pane(pane).width <= 0.0 {
                    // It was put away, and with it the keyboard goes back to where one writes.
                    self.focus_composer();
                    return false;
                }
                if self.send_to_pane(pane, ctx, event) {
                    return true;
                }
                // From the parts the keyboard goes back to where one writes.
                let goes_back = *key == Key::Escape || matches!(key, Key::Enter | Key::KeypadEnter) && pane == Pane::List;
                if goes_back {
                    self.focus_composer();
                    ctx.consume();
                    ctx.redraw();
                }
                goes_back
            }
            InputEvent::Text(_) | InputEvent::Paste(_) | InputEvent::Composition { .. } if self.focus == Some(Focus::List) && self.list.is_typing() => {
                self.send_to_pane(Pane::List, ctx, event);
                true
            }
            _ => false,
        }
    }

    pub(super) fn tick_panes(&mut self, ctx: &mut EventCtx, dt: f32) {
        let has_side = self.side_beside(ctx.bounds).is_some();
        self.lay_title(has_side);
        for pane in [Pane::List, Pane::Work] {
            let (area, holds) = (self.place_of_pane(pane), self.holds(pane));
            if area.width > 0.0 {
                match pane {
                    Pane::Work => host(&mut self.work, area, holds, ctx, |work, ctx| work.tick(ctx, dt)),
                    _ => host(&mut self.list, area, holds, ctx, |list, ctx| list.tick(ctx, dt)),
                };
            }
        }
    }

    pub(super) fn paint_pane(&self, ctx: &mut Paint<'_>, pane: Pane) {
        let area = self.place_of_pane(pane);
        if area.width <= 0.0 {
            return;
        }
        let part: &dyn Widget = match pane {
            Pane::List => &self.list,
            Pane::Title => &self.title,
            Pane::Work => &self.work,
        };
        let is_free = self.menu.is_none() && self.snap.diagnostics.is_none() && self.drag.is_none();
        let (focused, hovered) = (ctx.focused && self.holds(pane), ctx.hovered && is_free);
        part.paint(&mut Paint { canvas: &mut *ctx.canvas, bounds: area, focused, hovered, ..*ctx });
    }

    pub(super) fn pane_cursor(&self, point: Vec2) -> Option<horizon_ui::Cursor> {
        let pane = self.pane_at(point)?;
        let area = self.place_of_pane(pane);
        match pane {
            Pane::List => self.list.cursor(area, point),
            Pane::Title => self.title.cursor(area, point),
            Pane::Work => self.work.cursor(area, point),
        }
    }

    pub(super) fn pane_tooltip(&self, point: Vec2) -> Option<String> {
        let pane = self.pane_at(point)?;
        let area = self.place_of_pane(pane);
        match pane {
            Pane::List => self.list.tooltip_at(area, point),
            Pane::Title => self.title.tooltip_at(area, point),
            Pane::Work => self.work.tooltip_at(area, point),
        }
    }

    /// The keyboard goes to the list of chats, which comes back if it was put away.
    pub fn go_to_chats(&mut self) {
        self.show_chats();
        self.focus = Some(Focus::List);
        self.list.go_to_list();
    }

    fn show_chats(&mut self) {
        if !self.snap.fleet_visible {
            self.events.push(AgenticEvent::ToggleFleet);
        }
    }

    /// Lets the person type another name for a chat, over the one it has in the list.
    pub(super) fn begin_rename(&mut self, id: u64) {
        self.show_chats();
        self.focus = Some(Focus::List);
        self.list.rename(id);
    }
}
