//! The lists that open from the buttons of a chat: the model, the effort, what it may do, and what can be done with the chat.

use horizon_ui::look::{Icon, height, icon, parts, space, text};

use super::{AgenticEvent, AgenticView, Hit, Paint, PermissionMode, Rect};
use crate::agentic::model::ProviderKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    /// Which agent, and which of its models.
    Model,
    Effort,
    Mode,
    Chat,
}

/// What a line of a menu does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Does {
    Says(AgenticEvent),
    /// Lets the person type another name.
    Rename,
}

/// One line of a menu.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MenuLine {
    pub name: String,
    /// Quiet, at its right end.
    pub says: String,
    pub is_chosen: bool,
    /// It has a line above it.
    pub begins: bool,
    pub does: Does,
}

impl MenuLine {
    fn new(name: impl Into<String>, event: AgenticEvent) -> Self {
        Self::of(name, Does::Says(event))
    }

    fn of(name: impl Into<String>, does: Does) -> Self {
        Self { name: name.into(), says: String::new(), is_chosen: false, begins: false, does }
    }

    fn saying(self, says: impl Into<String>) -> Self {
        Self { says: says.into(), ..self }
    }

    fn chosen(self, is_chosen: bool) -> Self {
        Self { is_chosen, ..self }
    }

    fn beginning(self) -> Self {
        Self { begins: true, ..self }
    }
}

impl AgenticView {
    pub(super) fn menu_lines(&self, menu: Menu) -> Vec<MenuLine> {
        let snap = &self.snap;
        match menu {
            Menu::Model => {
                let models = snap.model_options.iter().map(|(value, name)| MenuLine::new(name, AgenticEvent::PickModel(value.clone())).chosen(*value == snap.model_value));
                let mut lines: Vec<MenuLine> = models.collect();
                for (at, provider) in snap.providers.iter().enumerate() {
                    let is_it = provider.kind == snap.provider;
                    let says = match (provider.ready, is_it) {
                        (false, _) => provider.status.clone(),
                        (true, true) => "this chat".to_owned(),
                        (true, false) if snap.messages.is_empty() => String::new(),
                        (true, false) => "in a new chat".to_owned(),
                    };
                    let line = MenuLine::new(&provider.title, AgenticEvent::PickProvider(provider.kind)).saying(says).chosen(is_it);
                    lines.push(if at == 0 { line.beginning() } else { line });
                }
                if snap.provider == ProviderKind::Local {
                    lines.push(MenuLine::new("Set Up Local AI\u{2026}", AgenticEvent::ProviderDetail(ProviderKind::Local)).beginning());
                }
                lines
            }
            Menu::Effort => snap.effort_options.iter().enumerate().map(|(at, name)| MenuLine::new(name, AgenticEvent::PickEffort(at)).chosen(at == snap.effort_index)).collect(),
            Menu::Mode => PermissionMode::ALL.into_iter().filter(|mode| mode.is_for(snap.provider)).map(|mode| MenuLine::new(mode.label(), AgenticEvent::PickMode(mode)).saying(mode.says()).chosen(mode == snap.mode_value)).collect(),
            Menu::Chat => {
                let mut lines = Vec::new();
                if let Some(chat) = snap.selected_chat {
                    lines.push(MenuLine::of("Rename Chat\u{2026}", Does::Rename));
                    lines.push(MenuLine::new("Duplicate Chat", AgenticEvent::DuplicateChat(chat)));
                    if !snap.messages.is_empty() {
                        lines.push(MenuLine::new("Copy Transcript as Markdown", AgenticEvent::CopyTranscript(chat)));
                    }
                    if !snap.messages.is_empty() && !snap.running {
                        lines.push(MenuLine::new("Clear Chat Messages", AgenticEvent::ClearChat(chat)).beginning());
                    }
                    lines.push(MenuLine::new("Delete Chat", AgenticEvent::CloseChat(chat)));
                }
                lines.push(MenuLine::new(if snap.fleet_visible { "Hide the Chats" } else { "Show the Chats" }, AgenticEvent::ToggleFleet).beginning());
                lines.push(MenuLine::new("Agent Programs\u{2026}", AgenticEvent::AgentSystems));
                lines.push(MenuLine::new("Tools of Hex\u{2026}", AgenticEvent::HarnessCalls));
                lines.push(MenuLine::new("Open Agent Data\u{2026}", AgenticEvent::AgentData));
                lines.push(MenuLine::new("Settings", AgenticEvent::OpenSettings));
                lines
            }
        }
    }

    /// Does what a line of the open menu says.
    pub(super) fn take_from_menu(&mut self, at: usize) {
        let Some(line) = self.open_menu.and_then(|menu| self.menu_lines(menu).into_iter().nth(at)) else { return };
        self.open_menu = None;
        match line.does {
            Does::Says(event) => self.events.push(event),
            Does::Rename => {
                if let Some(chat) = self.snap.selected_chat {
                    self.begin_rename(chat, self.snap.title.clone());
                }
            }
        }
    }

    /// Paints the open menu beside the button it belongs to, above it where there is no room below.
    pub(super) fn paint_menu(&self, ctx: &mut Paint<'_>, button: Rect) {
        let Some(menu) = self.open_menu else { return };
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let lines = self.menu_lines(menu);
        let row = t.rows().line;
        let mark = icon::USUAL + space::INNER;
        let widest = lines.iter().map(|line| {
            let says = if line.says.is_empty() { 0.0 } else { font.measure(&line.says, text::SIDE).x + space::APART };
            font.measure(&line.name, text::NAME).x + says
        });
        let wide = (widest.fold(height::FOOT, f32::max) + mark + space::EDGE * 2.0).min(ctx.bounds.width - space::EDGE * 2.0);
        let high = lines.iter().map(|line| row + if line.begins { space::INNER } else { 0.0 }).sum::<f32>() + space::NEAR * 2.0;
        let x = button.x.min(ctx.bounds.right() - wide - space::INNER).max(ctx.bounds.x + space::INNER);
        let below = button.bottom() + space::TIGHT;
        let y = if below + high <= ctx.bounds.bottom() { below } else { (button.y - space::TIGHT - high).max(ctx.bounds.y) };
        let area = Rect::new(x, y, wide, high);
        parts::popup(ctx.canvas, &t, area);
        // A press between the lines doesn't go to what is behind the menu.
        self.push_hit(area, Hit::MenuGround);
        let mut top = area.y + space::NEAR;
        for (at, line) in lines.iter().enumerate() {
            if line.begins {
                parts::rule(ctx.canvas, &t, area.x, top + space::TIGHT, area.width);
                top += space::INNER;
            }
            let place = Rect::new(area.x + space::TIGHT, top, area.width - space::INNER, row);
            let hit = Hit::MenuLine(at);
            if self.hover == Some(hit) {
                parts::row(ctx.canvas, &t, place, false, 1.0);
            }
            let room = Rect::new(place.x + space::NEAR, place.y, place.width - space::NEAR * 2.0, place.height);
            if line.is_chosen {
                parts::sign(ctx.canvas, Rect::new(room.x, room.y, icon::USUAL, room.height), Icon::CHECK, icon::USUAL, t.ink());
            }
            let end = if line.says.is_empty() { room.right() } else { parts::word_at_end(ctx.canvas, &font, room, &line.says, text::SIDE, t.quiet()) - space::GAP };
            let from = room.x + mark;
            parts::word(ctx.canvas, &font, Rect::new(from, room.y, (end - from).max(0.0), room.height), &line.name, text::NAME, t.ink());
            self.push_hit(place, hit);
            top += row;
        }
    }
}
