//! The tab Console: what the game and the editor say, the newest at the bottom, with a choice of how serious it is.

use horizon_core::Rect;
use horizon_ui::Paint;

use super::super::{Hit, Region};
use super::{Around, AssetsDock, Severity, location};
use crate::look::parts::{self, Face, Weight};
use crate::look::{Icon, Look, Rows, State, height, icon, space, text};

/// What the choice of a kind of line says, and how wide each of them is.
const KINDS: [(Option<Severity>, &str); 4] =
    [(None, "All"), (Some(Severity::Info), "Info"), (Some(Severity::Warn), "Warnings"), (Some(Severity::Error), "Errors")];
const KIND: f32 = 96.0;

/// A line of the console is as high as a field, closer together than what is pressed.
const fn line_height(rows: Rows) -> f32 {
    rows.field
}

impl AssetsDock {
    pub(super) fn console_overflow(&self, rows: Rows, body: f32) -> f32 {
        let count = self.console.iter().filter(|line| self.severity.is_none_or(|kind| kind == line.severity)).count();
        (count as f32 * line_height(rows) - body).max(0.0)
    }

    pub(in crate::engine) fn clear_console(&mut self) {
        // The game may be in the middle of a line, and goes on with a new one.
        self.gone += self.console.len();
        self.console.clear();
        self.offset = 0.0;
    }

    pub(super) fn paint_console_tools(&self, ctx: &mut Paint<'_>, area: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let clear = Face::text("Clear").with_icon(Icon::Trash);
        let wide = parts::button_width(font, clear, Weight::Plain);
        let button = Rect::new(area.right() - wide, area.center().y - height::BUTTON * 0.5, wide, height::BUTTON);
        let state = State::over(around.is_over(button)).unless_off(self.console.is_empty());
        parts::button(ctx.canvas, font, t, button, clear, Weight::Plain, state);
        hits.push(Region::new(button, Hit::ClearConsole, "Take away every line"));

        let one = KIND.min((button.x - space::GAP - area.x).max(0.0) / KINDS.len() as f32);
        let all = Rect::new(button.x - space::GAP - one * KINDS.len() as f32, button.y, one * KINDS.len() as f32, height::BUTTON);
        let count = |kind: Severity| self.console.iter().filter(|line| line.severity == kind).count();
        let names = KINDS.map(|(kind, name)| match kind.filter(|kind| *kind != Severity::Info).map(count) {
            None | Some(0) => name.to_owned(),
            Some(count) => format!("{name} {count}"),
        });
        let names = names.each_ref().map(String::as_str);
        let at = KINDS.iter().position(|(kind, _)| *kind == self.severity).map(|at| at as f32);
        parts::segments(ctx.canvas, font, t, all, &names, at, around.pointer);
        for (at, (kind, name)) in KINDS.into_iter().enumerate() {
            hits.push(Region::new(Rect::new(all.x + at as f32 * one, all.y, one, all.height), Hit::Severity(kind), name));
        }
    }

    pub(super) fn paint_console(&self, ctx: &mut Paint<'_>, body: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let high = line_height(t.rows());
        let lines: Vec<_> =
            self.console.iter().enumerate().filter(|(_, line)| self.severity.is_none_or(|kind| line.severity == kind)).collect();
        if lines.is_empty() {
            let said = if self.console.is_empty() { "What the game prints is shown here, and what goes wrong" } else { "There is no line of that kind" };
            parts::word(ctx.canvas, font, Rect::new(body.x, body.y, body.width, height::BUTTON), said, text::NAME, t.quiet());
            return;
        }
        // It counts from the newest line up, so that a new one doesn't move what somebody reads.
        let over = (lines.len() as f32 * high - body.height).max(0.0);
        let top = body.y - over + self.offset.min(over);
        ctx.canvas.clipped(body, |canvas| {
            for (at, (index, line)) in lines.into_iter().enumerate() {
                let row = Rect::new(body.x, top + at as f32 * high, body.width, high);
                let Some(visible) = row.intersection(body) else { continue };
                let place = location(&line.text);
                parts::row(canvas, t, row, false, if place.is_some() && around.is_over(visible) { 1.0 } else { 0.0 });
                let (sign, ink) = match line.severity {
                    Severity::Info => (None, t.ink()),
                    Severity::Warn => (Some(Icon::Warning), t.held()),
                    Severity::Error => (Some(Icon::Error), t.wrong()),
                };
                if let Some(sign) = sign {
                    parts::sign(canvas, Rect::new(row.x + space::TIGHT, row.y, icon::USUAL, row.height), sign, icon::USUAL, ink);
                }
                let from = row.x + space::TIGHT + icon::USUAL + space::INNER;
                let words = Rect::new(from, row.y, (row.right() - space::TIGHT - from).max(0.0), row.height);
                parts::word(canvas, font, words, &line.text, text::SIDE, ink);
                if let Some((file, line, _)) = place {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    hits.push(Region::new(visible, Hit::ConsoleLocation(index), format!("Open {name} at line {line}")));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_console_that_was_cleared_goes_on_with_a_new_line() {
        let mut dock = AssetsDock::default();
        dock.push("one".into(), false);
        dock.grow("half of ", false, false);
        dock.clear_console();
        dock.grow("a line", false, false);
        dock.grow(" and its end", false, true);
        let lines: Vec<_> = dock.console.iter().map(|line| &*line.text).collect();
        assert_eq!(lines, ["a line and its end"]);
    }
}
