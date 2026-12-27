//! What stands in a chat in which nobody has said anything yet, and the dialogs over the view: another name for a chat, and what
//! is told about the programs.

use horizon_ui::look::{Icon, corner, height, icon, line, parts, space, text};
use horizon_ui::theme::Elevation;

use super::{AgenticView, Hit, Paint, Rect, Starter, wrap};

/// How wide a starter and a small dialog are at most.
const CARD: f32 = 520.0;
/// A line of text that is read.
const SAID: f32 = 20.0;

impl AgenticView {
    pub(super) fn paint_welcome(&self, ctx: &mut Paint<'_>, content: Rect) {
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let wide = (content.width - space::APART * 2.0).clamp(0.0, CARD);
        let hint = wrap(&font, "Say what you want done. The agent reads and changes the project, and you see every step here.", text::NAME, wide);
        let high = height::HEAD + hint.len() as f32 * SAID + space::APART + Starter::ALL.len() as f32 * (height::HEAD + space::INNER);
        let mut row = Rect::new((content.center().x - wide * 0.5).round(), (content.y + ((content.height - high) * 0.4).max(space::EDGE)).round(), wide, height::HEAD);
        let title = Rect { y: row.y - space::INNER, ..row };
        parts::word_in_middle(ctx.canvas, parts::bold(), title, "Ask the agent", text::PAGE, t.ink());
        row.y += row.height;
        for said in &hint {
            parts::word_in_middle(ctx.canvas, &font, Rect { height: SAID, ..row }, said, text::NAME, t.quiet());
            row.y += SAID;
        }
        row.y += space::APART;
        for starter in Starter::ALL {
            // A window that is too low shows as many as there is room for.
            if row.bottom() > content.bottom() {
                break;
            }
            let hit = Hit::Starter(starter);
            let ground = if self.hover == Some(hit) { t.filled() } else { t.card() };
            parts::lifted(ctx.canvas, &t, row, t.radius(corner::BUTTON), ground, Elevation::Flat);
            let sign = Rect::new(row.x + space::EDGE, row.y, icon::USUAL, row.height);
            parts::sign(ctx.canvas, sign, starter.icon(), icon::USUAL, t.quiet());
            let x = sign.right() + space::GAP;
            parts::word(ctx.canvas, &font, Rect::new(x, row.y, (row.right() - x - space::EDGE).max(0.0), row.height), starter.label(), text::NAME, t.ink());
            self.push_hit(row, hit);
            row.y += row.height + space::INNER;
        }
    }

    /// The ground of a dialog with its title, in the middle of the view. Answers with the room below the title.
    fn paint_dialog(&self, ctx: &mut Paint<'_>, title: &str, room_high: f32) -> (Rect, Rect) {
        let t = *ctx.theme;
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, t.shade().with_alpha(horizon_ui::look::OFF));
        let wide = (bounds.width - space::APART * 2.0).clamp(0.0, CARD);
        let high = (height::BAR + room_high + height::FOOT).min(bounds.height - space::APART);
        let card = Rect::new((bounds.center().x - wide * 0.5).round(), (bounds.center().y - high * 0.5).round(), wide, high);
        // Nothing behind it can be pressed.
        self.hits.borrow_mut().clear();
        parts::popup(ctx.canvas, &t, card);
        let inner = Rect::new(card.x + space::EDGE, card.y, (card.width - space::EDGE * 2.0).max(0.0), height::BAR);
        parts::word(ctx.canvas, parts::bold(), inner, title, text::HEAD, t.ink());
        parts::rule(ctx.canvas, &t, card.x, card.bottom() - height::FOOT, card.width);
        let room = Rect::new(inner.x, inner.bottom(), inner.width, (card.height - height::BAR - height::FOOT).max(0.0));
        (card, room)
    }

    /// The buttons at the foot of a dialog, from the right.
    fn paint_foot(&self, ctx: &mut Paint<'_>, card: Rect, buttons: &[(&str, Hit, parts::Variant, bool)]) {
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let mut foot = Rect::new(card.x + space::EDGE, card.bottom() - height::FOOT, (card.width - space::EDGE * 2.0).max(0.0), height::FOOT);
        for &(said, hit, variant, is_off) in buttons {
            let face = parts::Face::text(said);
            let place = parts::at_end(&mut foot, parts::button_width(&font, face, variant));
            parts::button(ctx.canvas, &font, &t, place, face, variant, self.state(hit).unless_off(is_off));
            self.push_hit(place, hit);
        }
    }

    /// What is told about the programs and the tools of Hex.
    pub(super) fn paint_diagnostics(&self, ctx: &mut Paint<'_>) {
        let Some((title, lines)) = &self.snap.diagnostics else { return };
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let wide = (ctx.bounds.width - space::APART * 2.0).clamp(0.0, CARD) - space::EDGE * 2.0;
        let said: Vec<Vec<String>> = lines.iter().map(|said| wrap(&font, said, text::NAME, wide)).collect();
        let high = said.iter().map(|lines| lines.len() as f32 * SAID + space::INNER).sum::<f32>();
        let (card, room) = self.paint_dialog(ctx, title, high);
        ctx.canvas.clipped(room, |canvas| {
            let mut y = room.y;
            for line in said.iter().flat_map(|lines| lines.iter().map(Some).chain([None])) {
                let Some(line) = line else {
                    y += space::INNER;
                    continue;
                };
                parts::word(canvas, &font, Rect::new(room.x, y, room.width + line::THIN, SAID), line, text::NAME, t.quiet());
                y += SAID;
            }
        });
        self.paint_foot(ctx, card, &[("Close", Hit::DismissDiagnostics, parts::Variant::Secondary, false)]);
    }

    pub(super) fn paint_rename(&self, ctx: &mut Paint<'_>) {
        let Some(rename) = &self.rename else { return };
        let t = *ctx.theme;
        let (card, room) = self.paint_dialog(ctx, "Rename Chat", height::BUTTON + space::EDGE);
        let field = Rect { height: height::BUTTON, ..room };
        parts::field(ctx.canvas, &t, field, true, horizon_ui::look::State::Pressed);
        let inner = Rect::new(field.x + space::INNER, field.y, (field.width - space::INNER * 2.0).max(0.0), field.height);
        self.paint_line_of(ctx, &rename.field, inner, ctx.focused);
        self.push_hit(field, Hit::RenameInput);
        let is_empty = rename.field.text.trim().is_empty();
        self.paint_foot(ctx, card, &[("Rename", Hit::RenameSave, parts::Variant::Primary, is_empty), ("Cancel", Hit::RenameCancel, parts::Variant::Secondary, false)]);
    }
}

impl Starter {
    const fn icon(self) -> Icon {
        match self {
            Self::MapWorkspace => Icon::OUTLINE,
            Self::ExplainFile => Icon::CODE,
            Self::RunTests => Icon::TESTS,
        }
    }
}
