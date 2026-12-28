//! Where the person writes: the text, the model, the effort and what the agent may do below it, and what waits for its turn.

use std::ops::Range;

use horizon_graphics::Font;
use horizon_ui::look::{Icon, corner, height, icon, line, parts, space, text};

use super::{AgenticEvent, AgenticView, Drag, EventCtx, Focus, Frame, Hit, LINE, Menu, Paint, Rect, Vec2};
use crate::agentic::model::{PermissionMode, ProviderKind};

/// With one line of text, and as high as it grows by itself or by hand.
pub(super) const HIGH: [f32; 2] = [88.0, 340.0];
/// The line at its foot.
const FOOT: f32 = height::BUTTON + space::GAP;
/// A message that waits.
const WAITS: f32 = height::BUTTON + space::TIGHT;

/// Where everything of it is.
pub(super) struct ComposerFrame {
    pub area: Rect,
    pub input: Rect,
    pub lines: Vec<Range<usize>>,
    /// The buttons at its foot.
    pub buttons: Vec<(Rect, Hit)>,
    /// What waits for the end of the turn, above it.
    pub waits: Vec<Rect>,
}

impl ComposerFrame {
    /// Where it begins, with what waits above it.
    pub(super) fn top(&self) -> f32 {
        self.waits.first().map_or(self.area.y, |first| first.y)
    }
}

impl AgenticView {
    fn composer_lines(&self, font: &Font, width: f32) -> Vec<Range<usize>> {
        let mut offset = 0;
        let mut lines = Vec::new();
        for logical in self.composer.text.split('\n') {
            if logical.is_empty() {
                lines.push(offset..offset);
            } else {
                lines.extend(font.wrap(logical, text::NAME, width.max(1.0)).into_iter().map(|line| offset + line.start..offset + line.end));
            }
            offset += logical.len() + 1;
        }
        lines
    }

    /// The words on the three buttons at the left.
    pub(super) fn choices(&self) -> [(Menu, String); 3] {
        let snap = &self.snap;
        // Without a chosen model it says at least whose it is.
        let model = if snap.model_value.is_empty() && snap.provider != ProviderKind::Local { format!("{}, default model", snap.provider.title()) } else { snap.model_label.clone() };
        [
            (Menu::Model, model),
            (Menu::Effort, if snap.effort_index == 0 { "Default effort".to_owned() } else { format!("{} effort", snap.effort_label) }),
            (Menu::Mode, snap.mode_value.label().to_owned()),
        ]
    }

    pub(super) fn composer_frame(&self, font: &Font, column: Rect) -> ComposerFrame {
        let lines = self.composer_lines(font, column.width - space::EDGE * 2.0 - line::MARK);
        let natural = HIGH[0] + lines.len().saturating_sub(1) as f32 * LINE;
        let high = self.composer_height.unwrap_or(natural).clamp(HIGH[0], HIGH[1]).min((column.height * 0.6).max(HIGH[0]));
        let area = Rect::new(column.x, column.bottom() - high - space::EDGE, column.width, high);
        let foot = Rect::new(area.x + space::INNER, area.bottom() - FOOT, area.width - space::INNER * 2.0, height::BUTTON);
        let input = Rect::new(area.x + space::EDGE, area.y + space::EDGE, (area.width - space::EDGE * 2.0).max(0.0), (foot.y - area.y - space::EDGE - space::TIGHT).max(0.0));

        // What sends is at the right, from the last one to the first.
        let mut buttons = Vec::with_capacity(5);
        let mut right = foot.right();
        // A message to an agent goes to it or to its chat, and none of them waits for the end of a turn.
        let sends: &[(Hit, &str, parts::Variant)] = if self.snap.running && self.snap.agent.is_none() {
            &[(Hit::Send, "Send Now", parts::Variant::Primary), (Hit::SendLater, "After This Turn", parts::Variant::Secondary)]
        } else {
            &[(Hit::Send, "Send", parts::Variant::Primary)]
        };
        for &(hit, said, variant) in sends {
            let wide = parts::button_width(font, parts::Face::text(said), variant);
            right -= wide;
            buttons.push((Rect::new(right, foot.y, wide, foot.height), hit));
            right -= space::NEAR;
        }
        if self.snap.agent.is_some() {
            // What an agent may do and what does its work is up to its chat.
            let waits = self.waits_above(area);
            return ComposerFrame { area, input, lines, buttons, waits };
        }
        // The choices share the rest. The longest gives way first.
        let mut widths = self.choices().map(|(_, said)| parts::button_width(font, parts::Face::text(&said).that_opens(), parts::Variant::Lit));
        let room = (right - foot.x - space::TIGHT * 2.0).max(0.0);
        let mut over = widths.iter().sum::<f32>() - room;
        while over > 0.5 {
            let most = widths.iter().copied().fold(0.0, f32::max);
            let next = widths.iter().copied().filter(|wide| *wide < most - 0.5).fold(0.0, f32::max);
            let many = widths.iter().filter(|wide| **wide >= most - 0.5).count() as f32;
            let less = (over / many).min(most - next).max(0.5);
            widths.iter_mut().filter(|wide| **wide >= most - 0.5).for_each(|wide| *wide = (*wide - less).max(0.0));
            over = widths.iter().sum::<f32>() - room;
        }
        let mut x = foot.x;
        for ((menu, _), wide) in self.choices().into_iter().zip(widths) {
            buttons.push((Rect::new(x, foot.y, wide, foot.height), Hit::Menu(menu)));
            x += wide + space::TIGHT;
        }
        ComposerFrame { area, input, lines, buttons, waits: self.waits_above(area) }
    }

    /// Where the messages are that wait for the end of the turn.
    fn waits_above(&self, area: Rect) -> Vec<Rect> {
        let first = area.y - space::NEAR - self.snap.queued.len() as f32 * WAITS;
        (0..self.snap.queued.len()).map(|at| Rect::new(area.x, first + at as f32 * WAITS, area.width, WAITS - space::TIGHT)).collect()
    }

    pub(super) fn composer_hits(&self, composer: &ComposerFrame, hits: &mut Vec<(Rect, Hit)>) {
        // A press anywhere on it begins to write.
        hits.push((composer.area, Hit::Composer));
        hits.push((Rect::new(composer.area.x + space::INNER, composer.area.y - space::TIGHT, (composer.area.width - space::INNER * 2.0).max(0.0), space::INNER), Hit::ComposerGrip));
        hits.extend(composer.buttons.iter().copied());
        for (at, place) in composer.waits.iter().enumerate() {
            hits.push((Rect::new(place.right() - place.height, place.y, place.height, place.height), Hit::TakeBack(at)));
        }
    }

    /// The first line that is shown, the one after the last, and the one with the caret.
    fn composer_visible_lines(&self, composer: &ComposerFrame) -> (usize, usize, usize) {
        let caret_line = composer.lines.iter().rposition(|line| line.start <= self.composer.caret).unwrap_or(0);
        let visible = (composer.input.height / LINE).floor().max(1.0) as usize;
        let first = caret_line.saturating_sub(visible - 1);
        (first, (first + visible).min(composer.lines.len()), caret_line)
    }

    pub(super) fn composer_caret_at(&self, composer: &ComposerFrame, font: &Font, point: Vec2) -> usize {
        let (first, end, _) = self.composer_visible_lines(composer);
        let row = ((point.y - composer.input.y) / LINE).floor().max(0.0) as usize;
        let line = &composer.lines[(first + row).min(end - 1)];
        line.start + font.index_at_x(&self.composer.text[line.clone()], point.x - composer.input.x, text::NAME)
    }

    /// Moves the caret a line up or down. `false` when there is none.
    pub(super) fn composer_step_line(&mut self, composer: &ComposerFrame, font: &Font, up: bool, extend: bool) -> bool {
        let (_, _, row) = self.composer_visible_lines(composer);
        let next = if up { row.saturating_sub(1) } else { (row + 1).min(composer.lines.len() - 1) };
        if next == row {
            return false;
        }
        let line = &composer.lines[row];
        let x = font.offset_of(&self.composer.text[line.clone()], self.composer.caret.min(line.end) - line.start, text::NAME);
        let to = &composer.lines[next];
        let caret = to.start + font.index_at_x(&self.composer.text[to.clone()], x, text::NAME);
        self.composer.set_caret(caret, extend);
        true
    }

    /// Sends what is written, now or when the turn is over.
    pub(super) fn send(&mut self, later: bool) {
        let text = self.composer.take().trim().to_owned();
        self.composer_height = None;
        self.follow_word();
        if text.is_empty() {
            return;
        }
        self.events.push(if later && self.snap.running && self.snap.agent.is_none() { AgenticEvent::SendLater(text) } else { AgenticEvent::Send(text) });
        self.stick = true;
        self.scroll.set(f32::MAX);
    }

    pub(super) fn paint_composer(&self, ctx: &mut Paint<'_>, frame: &Frame) {
        let (t, font, composer) = (*ctx.theme, ctx.font.clone(), &frame.composer);
        for (at, (place, said)) in composer.waits.iter().zip(&self.snap.queued).enumerate() {
            parts::lifted(ctx.canvas, &t, *place, t.radius(corner::BUTTON), t.card(), horizon_ui::theme::Elevation::Flat);
            let close = Rect::new(place.right() - place.height, place.y, place.height, place.height);
            let room = Rect::new(place.x + space::EDGE, place.y, (close.x - place.x - space::EDGE - space::GAP).max(0.0), place.height);
            let end = parts::word(ctx.canvas, &font, room, "After this turn", text::SIDE, t.quiet()) + space::GAP;
            parts::word(ctx.canvas, &font, Rect::new(end, room.y, (room.right() - end).max(0.0), room.height), said.lines().next().unwrap_or_default(), text::NAME, t.ink());
            parts::button(ctx.canvas, &font, &t, close, parts::Face::icon(Icon::CLOSE), parts::Variant::Ghost, self.state(Hit::TakeBack(at)));
        }

        let types = ctx.focused && self.focus == Some(Focus::Composer);
        parts::lifted(ctx.canvas, &t, composer.area, t.popup_radius(corner::FLOAT), t.panel(), horizon_ui::theme::Elevation::E1);
        if types {
            parts::ring(ctx.canvas, &t, composer.area.expand(-line::MARK), t.popup_radius(corner::FLOAT));
        }
        if self.hover == Some(Hit::ComposerGrip) || matches!(self.drag, Some(Drag::ComposerHeight { .. })) {
            let middle = composer.area.center().x;
            ctx.canvas.fill_rect(Rect::new(middle - icon::USUAL, composer.area.y - line::THIN, icon::USUAL * 2.0, line::MARK), t.accent);
        }
        self.paint_composer_text(ctx, composer, types);

        let is_empty = self.composer.text.trim().is_empty();
        let choices = self.choices();
        for &(place, hit) in &composer.buttons {
            let (face, variant, is_off) = match hit {
                Hit::Menu(menu) => {
                    let said = choices.iter().find(|(other, _)| *other == menu).map_or("", |(_, said)| said);
                    let variant = if self.menu_of == Some(menu) { parts::Variant::Secondary } else { parts::Variant::Lit };
                    (parts::Face::text(said).that_opens(), variant, false)
                }
                Hit::SendLater => (parts::Face::text("After This Turn"), parts::Variant::Secondary, is_empty),
                _ => (parts::Face::text(if self.snap.running && self.snap.agent.is_none() { "Send Now" } else { "Send" }), parts::Variant::Primary, is_empty),
            };
            parts::button(ctx.canvas, &font, &t, place, face, variant, self.state(hit).unless_off(is_off));
        }
        if self.snap.agent.is_some() {
            let right = composer.buttons.iter().map(|(place, _)| place.x).fold(composer.input.right(), f32::min);
            let foot = Rect::new(composer.input.x, composer.area.bottom() - FOOT, (right - composer.input.x - space::GAP).max(0.0), height::BUTTON);
            parts::word(ctx.canvas, &font, foot, self.agent_may(), text::SIDE, t.quiet());
        }
    }

    /// What an agent may do, which is never more than its chat.
    const fn agent_may(&self) -> &'static str {
        match self.snap.mode_value {
            PermissionMode::Auto => "It may do what its chat may, and asks before it changes or runs something",
            PermissionMode::AcceptEdits => "It may do what its chat may, and asks before commands",
            PermissionMode::Judged => "It may do what its chat may. A model decides about its commands for you, and it can be wrong",
            PermissionMode::Plan => "It may do what its chat may, which is to read",
            PermissionMode::Bypass => "It may do what its chat may, and asks nobody",
        }
    }

    fn paint_composer_text(&self, ctx: &mut Paint<'_>, composer: &ComposerFrame, types: bool) {
        let (t, font, input) = (*ctx.theme, ctx.font.clone(), composer.input);
        let (first, end, caret_row) = self.composer_visible_lines(composer);
        ctx.canvas.clipped(input, |canvas| {
            if self.composer.text.is_empty() {
                let hint = match self.snap.agent {
                    Some(_) => "Write to this agent".to_owned(),
                    None => ["Write a message, @ for a file, a symbol or an entity", if self.snap.has_commands { ", / for a command" } else { "" }].concat(),
                };
                let hint = parts::fit(&font, &hint, text::NAME, input.width);
                canvas.text(&font, &hint, input.min(), text::NAME, t.quiet());
            }
            let selection = self.composer.selection();
            for row in first..end {
                let line_at = &composer.lines[row];
                let text = &self.composer.text[line_at.clone()];
                let y = input.y + (row - first) as f32 * LINE;
                let [from, to] = [selection.start, selection.end].map(|at| at.max(line_at.start).min(line_at.end) - line_at.start);
                if types && from < to {
                    let [left, right] = [from, to].map(|at| font.offset_of(text, at, text::NAME));
                    canvas.fill_rect(Rect::new(input.x + left.min(right), y, (right - left).abs(), LINE), t.selection);
                }
                canvas.text(&font, text, Vec2::new(input.x, y), text::NAME, t.ink());
                if types && row == caret_row {
                    let x = input.x + font.offset_of(text, self.composer.caret.min(line_at.end) - line_at.start, text::NAME);
                    canvas.fill_rect(Rect::new(x, y, line::CARET, LINE - line::MARK), t.accent);
                }
            }
        });
    }

    /// The text of the selected mode, for the tooltip.
    pub(super) fn mode_says(&self) -> String {
        let mode: PermissionMode = self.snap.mode_value;
        format!("{}, {}", mode.label(), mode.says())
    }

    /// Puts what is typed or pasted where the caret is.
    pub fn paste_composer(&mut self, text: &str) {
        self.composer.insert(text, true);
        self.written = true;
        self.composer_height = None;
        self.focus_composer();
        self.follow_word();
    }

    pub(super) fn drag_composer(&mut self, ctx: &mut EventCtx, start: f32, high: f32, y: f32) {
        self.composer_height = Some((high + start - y).clamp(HIGH[0], HIGH[1]));
        ctx.redraw();
    }
}
