//! How the panel is drawn.

use horizon_core::Rect;
use horizon_ui::look::parts::{self, Face, Joins, Variant};
use horizon_ui::look::{Icon, State, corner, space, text};
use horizon_ui::theme::Tone;
use horizon_ui::{Paint, Widget};

use super::column::{COMMIT_KEYS, Places, WORDS, branch_parts, rows};
use super::entries::{Entry, active};
use super::{NO_MESSAGE, SourceControlView, Spot, lanes};
use crate::settings::keys_shown;

/// The words behind the name of the branch are left out where there is less room than this.
const LEAST: f32 = 60.0;

/// The same paint for a part of the panel.
fn within<'a>(ctx: &'a mut Paint<'_>, bounds: Rect, holds: bool) -> Paint<'a> {
    Paint { canvas: &mut *ctx.canvas, font: &WORDS, bounds, focused: ctx.focused && holds, ..*ctx }
}

impl SourceControlView {
    /// How a button is drawn, by the pointer and by what is held.
    fn state(&self, ctx: &Paint<'_>, spot: Spot, is_off: bool) -> State {
        let is_over = ctx.hovered && self.over == Some(spot);
        match self.held {
            _ if is_off => State::Off,
            Some(held) if held == spot && is_over => State::Pressed,
            Some(_) => State::Rest,
            None => State::over(is_over),
        }
    }

    pub(super) fn draw(&self, ctx: &mut Paint<'_>, fraction: f32) {
        if ctx.bounds.is_empty() {
            return;
        }
        let places = self.places(ctx.bounds);
        let t = ctx.theme;
        ctx.canvas.fill_rect(ctx.bounds, t.panel());
        parts::head(ctx.canvas, t, places.head, "Source Control", places.tools.x - space::NEAR);
        self.tools.paint(&mut within(ctx, places.tools, self.at == Spot::Tools));
        self.draw_branch(ctx, places.branch);
        for (area, line) in &places.notes {
            parts::word(ctx.canvas, &WORDS, *area, line, text::SIDE, t.quiet());
        }
        for &(offer, area) in &places.offers {
            let state = self.state(ctx, Spot::Offer(offer), false);
            parts::button(ctx.canvas, &WORDS, t, area, Face::text(offer.text()), Variant::Secondary, state);
        }
        if let Some(hint) = &self.column.message {
            let holds = self.at == Spot::Message;
            self.message.paint(places.message, &mut within(ctx, ctx.bounds, holds), holds, hint, fraction);
            let too_long = self.message.too_long(self.controller.borrow().message_lengths());
            let note = if self.wants_message { Some(NO_MESSAGE.to_owned()) } else { too_long };
            if let Some(note) = note {
                parts::word(ctx.canvas, &WORDS, places.message_note, &note, text::SIDE, t.held());
            }
        }
        self.draw_buttons(ctx, &places);
        if let Some(y) = places.rule {
            parts::rule(ctx.canvas, t, ctx.bounds.x, y, ctx.bounds.width);
        }
        if let Some(search) = &self.search {
            search.paint(&mut within(ctx, places.search, self.at == Spot::Search));
        }
        self.list.paint(&mut within(ctx, places.list, self.at == Spot::List));
        self.draw_lanes(ctx, places.list);
        if let Some((_, card)) = &self.card {
            card.paint(&mut within(ctx, places.card, self.at == Spot::Card));
        }
        let ringed = [
            (Spot::Branch, places.branch),
            (Spot::Commit, places.commit),
            (Spot::Ways, places.ways),
            (Spot::Abort, places.abort),
        ];
        let offered = places.offers.iter().map(|&(offer, area)| (Spot::Offer(offer), area));
        let has_keyboard = ctx.focus_visible();
        if let Some((_, area)) = ringed.into_iter().chain(offered).find(|(spot, _)| has_keyboard && *spot == self.at) {
            parts::ring(ctx.canvas, t, area, t.radius(corner::BUTTON));
        }
    }

    fn draw_branch(&self, ctx: &mut Paint<'_>, area: Rect) {
        let t = ctx.theme;
        let (says, tone) = &self.column.says;
        let is_at_it = self.column.aborts.is_some();
        let [sign, mut room] = if is_at_it {
            let [first, second] = rows(area);
            parts::word(ctx.canvas, &WORDS, second, says, text::NAME, t.ink_of(*tone));
            [Rect::ZERO, first]
        } else {
            branch_parts(area)
        };
        if self.column.branch.is_empty() {
            return;
        }
        if self.column.can_switch
            && let Some(fill) = Variant::Ghost.colors(t, self.state(ctx, Spot::Branch, false)).0
        {
            ctx.canvas.rounded_rect(area, t.radius(corner::BUTTON), fill);
        }
        if !is_at_it {
            parts::sign(ctx.canvas, sign, Icon::BRANCH, sign.width, t.quiet());
        }
        let end = room.right();
        for (said, ink) in &self.column.branch {
            let x = parts::word(ctx.canvas, &WORDS, room, said, text::NAME, t.ink_by(*ink));
            room = Rect::new(x, room.y, (end - x).max(0.0), room.height);
        }
        let behind = Rect::new(room.x + space::INNER, room.y, room.width - space::INNER, room.height);
        if !is_at_it && behind.width >= LEAST {
            let ink = if *tone == Tone::Neutral { t.quiet() } else { t.ink_of(*tone) };
            let in_short = &self.column.says_in_short;
            let is_cut = !in_short.is_empty() && WORDS.measure(says, text::SIDE).x > behind.width;
            parts::word(ctx.canvas, &WORDS, behind, if is_cut { in_short } else { says }, text::SIDE, ink);
        }
    }

    fn draw_buttons(&self, ctx: &mut Paint<'_>, places: &Places) {
        let Some(commit) = &self.column.commit else { return };
        let t = ctx.theme;
        let keys = keys_shown(COMMIT_KEYS);
        let joins = if commit.has_ways { Joins::Right } else { Joins::Nothing };
        let whole = Face::text(&commit.text).with_keys(&keys).joined(joins);
        // The keys are the first to go where there is little room.
        let has_room = parts::button_width(&WORDS, whole, Variant::Primary) <= places.commit.width;
        let face = if has_room && !commit.is_off { whole } else { Face::text(&commit.text).joined(joins) };
        let state = self.state(ctx, Spot::Commit, commit.is_off);
        parts::button(ctx.canvas, &WORDS, t, places.commit, face, Variant::Primary, state);
        if commit.has_ways {
            let state = self.state(ctx, Spot::Ways, false);
            let face = Face::text("").that_opens().joined(Joins::Left);
            // With nothing to commit there still are ways to mend the last one, but none of them is the main thing here.
            let variant = if commit.is_off { Variant::Secondary } else { Variant::Primary };
            parts::button(ctx.canvas, &WORDS, t, places.ways, face, variant, state);
        }
        if self.column.aborts.is_some() {
            let state = self.state(ctx, Spot::Abort, false);
            parts::button(ctx.canvas, &WORDS, t, places.abort, Face::text("Abort"), Variant::Secondary, state);
        }
    }

    /// The lines of the history, over the room that its commits leave for them.
    fn draw_lanes(&self, ctx: &mut Paint<'_>, list: Rect) {
        let vcs = self.controller.borrow();
        let is_whole = vcs.filter().trim().is_empty();
        let Some(first) = self.made.iter().position(|made| matches!(made.entry, Entry::Commit(_))).filter(|_| is_whole) else { return };
        if active(&vcs).is_none() {
            return;
        }
        let rows = &vcs.graph().rows;
        let places: Vec<(usize, Rect)> = self
            .list
            .in_sight(list)
            .filter(|(at, _)| *at >= first && matches!(self.made[*at].entry, Entry::Commit(_)))
            .map(|(at, place)| (at - first, place))
            .collect();
        let t = ctx.theme;
        ctx.canvas.clipped(list, |canvas| lanes::paint(canvas, t, rows, &places, t.panel()));
    }
}
