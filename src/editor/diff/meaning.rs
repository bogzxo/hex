//! What changed in a scene, a prefab or a layout, by the properties and not by the lines.

use std::path::Path;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_ui::widget::Paint;

use super::LABEL_PX;
use crate::vcs::hidl_structural::{SemanticChange, color_of, is_meaning_path, semantic_changes};

const ROW_H: f32 = 22.0;
const PAD: f32 = 12.0;
const SWATCH: f32 = 12.0;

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
        ctx.canvas.fill_rect(body, ctx.theme.surface);
        let font = Font::ui();
        let semi = font.semibold();
        let first = (self.scroll / ROW_H) as usize;
        let shown = (body.height / ROW_H) as usize + 2;
        let text_h = font.line_height(LABEL_PX);
        let name_w = (body.width * 0.28).clamp(120.0, 280.0);
        let value_w = ((body.width - name_w - PAD * 4.0 - 20.0) * 0.5).max(80.0);
        ctx.canvas.clipped(body, |canvas| {
            for (at, row) in self.rows.iter().enumerate().skip(first).take(shown) {
                let y = body.y + at as f32 * ROW_H - self.scroll;
                let ty = (y + (ROW_H - text_h) * 0.5).round();
                let (name, before, after, before_color, after_color) = match row {
                    Row::Entity(name) => {
                        canvas.text(&semi, name, Vec2::new(body.x + PAD, ty), LABEL_PX, ctx.theme.text);
                        continue;
                    }
                    Row::Property { name, before, after, before_color, after_color, .. } => {
                        (name, before, after, before_color, after_color)
                    }
                };
                let name_x = body.x + PAD * 2.0;
                canvas.clipped(Rect::new(name_x, y, name_w, ROW_H), |canvas| {
                    canvas.text(&font, name, Vec2::new(name_x, ty), LABEL_PX, ctx.theme.muted);
                });
                let before_x = name_x + name_w + PAD;
                let after_x = before_x + value_w + 20.0;
                for (mut x, value, color, ink) in [
                    (before_x, before, before_color, ctx.theme.muted),
                    (after_x, after, after_color, ctx.theme.text),
                ] {
                    let cell = Rect::new(x, y, value_w, ROW_H);
                    if let Some(color) = color {
                        let swatch = Rect::new(x, y + 5.0, SWATCH, SWATCH);
                        canvas.rounded_rect(swatch, 3.0, *color);
                        canvas.stroke_rect(swatch, 3.0, 1.0, ctx.theme.hairline_strong());
                        x += SWATCH + 5.0;
                    }
                    canvas.clipped(cell, |canvas| {
                        canvas.text(&font, value, Vec2::new(x, ty), LABEL_PX, ink);
                    });
                }
                canvas.text(&font, "\u{2192}", Vec2::new(after_x - 16.0, ty), LABEL_PX, ctx.theme.muted);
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
