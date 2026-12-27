//! What changed in a scene, a prefab or a layout, by the properties and not by the lines.

use std::path::Path;

use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_ui::look::{Icon, corner, line, parts, space, text};
use horizon_ui::theme::Tone;
use horizon_ui::widget::Paint;

use crate::vcs::hidl_structural::{SemanticChange, color_of, is_meaning_path, semantic_changes};

const ROW_H: f32 = 28.0;
const SWATCH: f32 = 14.0;

/// A row, with its texts made once.
enum Row {
    Entity(String),
    Property {
        /// Which of the changes this is.
        change: usize,
        name: String,
        before: String,
        after: String,
        before_color: Option<Color>,
        after_color: Option<Color>,
    },
}

#[derive(Default)]
pub(super) struct Meaning {
    /// It is on screen in place of the lines, if there is anything to say.
    pub on: bool,
    pub changes: Vec<SemanticChange>,
    rows: Vec<Row>,
    scroll: f32,
}

impl Meaning {
    /// On screen as soon as there is anything to say.
    pub fn wanted() -> Self {
        Self { on: true, ..Self::default() }
    }

    pub fn shows(&self) -> bool {
        self.on && !self.changes.is_empty()
    }

    pub fn read(&mut self, path: &Path, before: &str, after: &str) {
        if is_meaning_path(path) {
            self.changes = semantic_changes(before, after);
            self.rows = rows(&self.changes);
        }
    }

    pub fn scroll_by(&mut self, pixels: f32, room: f32) {
        let most = (self.rows.len() as f32 * ROW_H - room).max(0.0);
        self.scroll = (self.scroll - pixels).clamp(0.0, most);
    }

    pub fn tooltip_at(&self, y: f32) -> Option<String> {
        match self.rows.get(((y + self.scroll) / ROW_H) as usize)? {
            Row::Property { change, .. } => {
                let path = self.changes.get(*change)?.sprite_path()?;
                Some(format!("Sprite: {path}"))
            }
            Row::Entity(_) => None,
        }
    }

    /// `Entity`, then `property  before → after` for each of its changes. Only the rows in view are drawn.
    pub fn paint(&self, ctx: &mut Paint<'_>, body: Rect) {
        let (theme, font) = (ctx.theme, Font::ui());
        ctx.canvas.fill_rect(body, theme.background);
        let first = (self.scroll / ROW_H) as usize;
        let shown = (body.height / ROW_H) as usize + 2;
        let name_w = (body.width * 0.28).clamp(120.0, 280.0);
        let arrow_w = 2.0 * space::APART;
        let value_w = ((body.width - name_w - space::EDGE * 3.0 - arrow_w) * 0.5).max(80.0);
        ctx.canvas.clipped(body, |canvas| {
            for (at, row) in self.rows.iter().enumerate().skip(first).take(shown) {
                let place = Rect::new(body.x + space::EDGE, body.y + at as f32 * ROW_H - self.scroll, body.width - 2.0 * space::EDGE, ROW_H);
                let (name, sides) = match row {
                    Row::Entity(name) => {
                        parts::word(canvas, &parts::bold(), place, name, text::NAME, theme.ink());
                        continue;
                    }
                    Row::Property { name, before, after, before_color, after_color, .. } => {
                        (name, [(before, before_color, theme.quiet()), (after, after_color, theme.ink_of(Tone::Warning))])
                    }
                };
                let mut x = place.x + space::EDGE;
                parts::word(canvas, &font, Rect::new(x, place.y, name_w, ROW_H), name, text::NAME, theme.ink());
                x += name_w;
                for (nth, (value, color, ink)) in sides.into_iter().enumerate() {
                    if nth == 1 {
                        parts::sign(canvas, Rect::new(x, place.y, arrow_w, ROW_H), Icon::ARROW_RIGHT, text::SMALL, theme.quiet());
                        x += arrow_w;
                    }
                    let mut cell = Rect::new(x, place.y, value_w, ROW_H);
                    if let Some(color) = color {
                        let swatch = Rect::new(x, place.y + (ROW_H - SWATCH) * 0.5, SWATCH, SWATCH);
                        canvas.rounded_rect(swatch, corner::FIELD, *color);
                        canvas.stroke_rect(swatch, corner::FIELD, line::THIN, theme.line());
                        cell = Rect::new(swatch.right() + space::NEAR, cell.y, (value_w - SWATCH - space::NEAR).max(0.0), ROW_H);
                    }
                    parts::word(canvas, &font, cell, value, text::NAME, ink);
                    x += value_w;
                }
            }
        });
    }
}

fn rows(changes: &[SemanticChange]) -> Vec<Row> {
    let mut rows = Vec::new();
    // Removed properties come after the rest, so group by entity in the order first met
    let mut entities: Vec<&str> = Vec::new();
    for change in changes {
        if !entities.contains(&change.entity.as_str()) {
            entities.push(&change.entity);
        }
    }
    for entity in entities {
        rows.push(Row::Entity(if entity.is_empty() { "File" } else { entity }.to_owned()));
        for (at, change) in changes.iter().enumerate().filter(|(_, change)| change.entity == entity) {
            let property = change.property.trim_end_matches('.');
            let swatch = |value: Option<&String>| {
                value.and_then(|value| color_of(property, value)).map(|[r, g, b, a]| Color::rgba8(r, g, b, a))
            };
            rows.push(Row::Property {
                change: at,
                name: if property.is_empty() { "line" } else { property }.to_owned(),
                before: change.before.clone().unwrap_or_else(|| "added".to_owned()),
                after: change.after.clone().unwrap_or_else(|| "removed".to_owned()),
                before_color: swatch(change.before.as_ref()),
                after_color: swatch(change.after.as_ref()),
            });
        }
    }
    rows
}
