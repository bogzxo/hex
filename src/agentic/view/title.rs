//! The line above a chat: its title, when it began and what it has taken, Stop, and a menu with everything else.

use horizon_ui::look::{Icon, height, line, parts, space, text};

use super::{AgenticView, Frame, Hit, Menu, Paint, Rect};

/// The line and the rule below it.
pub(super) const TITLE: f32 = height::BAR + space::TIGHT;

impl AgenticView {
    /// The buttons at both ends of the line. Those of the panes are there while their pane isn't.
    pub(super) fn title_buttons(&self, font: &horizon_graphics::Font, title: Rect, has_side: bool) -> Vec<(Rect, Hit)> {
        let side = height::BUTTON;
        let y = title.y + (title.height - side) * 0.5;
        let mut buttons = Vec::with_capacity(4);
        if !self.snap.fleet_visible {
            buttons.push((Rect::new(title.x + space::INNER, y, side, side), Hit::FleetToggle));
        }
        let mut right = title.right() - space::EDGE;
        let mut put = |wide: f32, hit: Hit| {
            right -= wide;
            buttons.push((Rect::new(right, y, wide, side), hit));
            right -= space::NEAR;
        };
        put(side, Hit::Menu(Menu::Chat));
        if !has_side {
            put(side, Hit::SideToggle);
        }
        if self.snap.running {
            put(parts::button_width(font, parts::Face::text("Stop"), parts::Variant::Secondary), Hit::Stop);
        }
        buttons
    }

    pub(super) fn paint_title(&self, ctx: &mut Paint<'_>, frame: &Frame) {
        let (t, title) = (*ctx.theme, frame.title);
        ctx.canvas.fill_rect(title, t.background);
        parts::rule(ctx.canvas, &t, title.x, title.bottom() - line::THIN, title.width);
        let mut room = Rect::new(title.x + space::EDGE + space::INNER, title.y, 0.0, title.height);
        let mut right = title.right();
        for &(place, hit) in &frame.title_buttons {
            let (face, variant) = match hit {
                Hit::Stop => (parts::Face::text("Stop"), parts::Variant::Secondary),
                Hit::FleetToggle => (parts::Face::icon(Icon::LIST), parts::Variant::Ghost),
                Hit::SideToggle => (parts::Face::icon(Icon::SPLIT), if self.side_open { parts::Variant::Lit } else { parts::Variant::Ghost }),
                _ => (parts::Face::icon(Icon::MORE), parts::Variant::Ghost),
            };
            parts::button(ctx.canvas, ctx.font, &t, place, face, variant, self.state(hit));
            if hit == Hit::FleetToggle {
                room.x = place.right() + space::INNER;
            } else {
                right = right.min(place.x);
            }
        }
        room.width = (right - space::GAP - room.x).max(0.0);
        let name = if self.snap.title.is_empty() { "New chat" } else { &self.snap.title };
        let end = parts::word(ctx.canvas, parts::bold(), room, name, text::NAME, t.ink());
        let rest = Rect::new(end + space::GAP, room.y, (room.right() - end - space::GAP).max(0.0), room.height);
        let (says, ink) = match &self.snap.trouble {
            Some(trouble) => (trouble, t.warning()),
            None => (&self.snap.about, t.quiet()),
        };
        // A few letters of it say nothing.
        if rest.width > height::FOOT {
            parts::word(ctx.canvas, ctx.font, rest, says, text::SIDE, ink);
        }
    }
}
