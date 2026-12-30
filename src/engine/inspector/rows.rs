//! How the lines of the Inspector and of the tab Environment look.
//!
//! A value that nobody has set is quiet and its field only a thin line. One that somebody has set has a dot before its name, so
//! what makes this entity what it is can be seen at a glance.

use std::borrow::Cow;
use std::path::Path;
use std::rc::Rc;

use glam::Vec2;
use horizon::components3d::PlantPaint;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::lists::middle_cut;
use horizon_ui::{Paint, Theme};

use super::super::color_value::byte;
use super::super::curve_popover::{curve_points, paint_curve};
use super::super::document::{measure, unquote};
use super::super::tags::TAGS;
use super::super::thumbs::{self, ThumbCache};
use super::super::{Hit, Region, prefabs, tags};
use super::{Item, Kind, Missing, PAINTED, Property, last, parts as numbers_of};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, Rows, State, control, corner, height, icon, line, space, text};
use crate::words::counted;

/// The field with the number beside a slider.
const NUMBER: f32 = 62.0;
/// What stands in a field for values that differ.
const DIFFERENT: &str = "\u{2013}";
/// The icon or the thumbnail at the head of the Inspector.
const TILE: f32 = 30.0;

/// Which part of the head shows a field of the entity itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Line,
    Name,
    Enabled,
    Layer,
    Tags,
}

fn spot(property: &Property) -> Spot {
    match &*property.key {
        _ if property.component.is_some() || property.entity.is_some() => Spot::Line,
        "name" => Spot::Name,
        "enabled" => Spot::Enabled,
        "layer" => Spot::Layer,
        TAGS => Spot::Tags,
        _ => Spot::Line,
    }
}

impl Item {
    /// From its top to that of the next one, below `before`.
    pub(super) fn height(&self, before: Option<&Self>, rows: Rows) -> f32 {
        match self {
            Self::Head { .. } => space::EDGE + TILE + space::GAP,
            Self::Field { property, .. } => match spot(property) {
                Spot::Line => rows.line,
                Spot::Tags => height::CHIP + space::EDGE,
                // They stand in the line above or below.
                Spot::Name | Spot::Enabled | Spot::Layer => 0.0,
            },
            Self::Buttons { .. } | Self::Rig(_) | Self::Area(_) | Self::Unpack(_) | Self::Arrange(..) => height::BUTTON + space::GAP,
            Self::Section { is_open, .. } => {
                let end = if before.is_some_and(Self::is_line) { space::INNER } else { 0.0 };
                end + rows.part + if *is_open { space::TIGHT } else { space::INNER }
            }
            Self::Note { .. } | Self::Group { .. } | Self::Loads(_) | Self::Room { .. } => rows.line,
            Self::Control(control) => control.height(),
        }
    }

    /// Whether it is in a part, which ends with some room below it.
    fn is_line(&self) -> bool {
        match self {
            Self::Field { property, .. } => spot(property) == Spot::Line,
            Self::Note { .. } | Self::Group { .. } | Self::Rig(_) | Self::Area(_) | Self::Unpack(_) | Self::Arrange(..) | Self::Loads(_) | Self::Room { .. } => true,
            Self::Head { .. } | Self::Buttons { .. } | Self::Section { .. } | Self::Control(_) => false,
        }
    }
}

/// How high lines are together.
pub(super) fn height_of(items: &[Item], rows: Rows) -> f32 {
    let before = std::iter::once(None).chain(items.iter().map(Some));
    items.iter().zip(before).map(|(item, before)| item.height(before, rows)).sum()
}

/// The slider of a bounded field, left of its number.
pub(in super::super) fn slider(field: Rect) -> Rect {
    Rect::new(field.x, field.y, (field.width - NUMBER - space::GAP).max(control::KNOB * 4.0), field.height)
}

/// How wide the labels of these lines are in a row of this width. The longest one fits, and what stands beside it keeps more than
/// half of the row.
pub(super) fn label_column(font: &Font, items: &[Item], row: f32) -> f32 {
    let labels = items.iter().filter_map(|item| match item {
        Item::Field { label, property, .. } if spot(property) == Spot::Line => Some(font.measure(label, text::NAME).x),
        _ => None,
    });
    (labels.fold(0.0, f32::max) + space::GAP).ceil().clamp((row * 0.4).min(128.0), row * 0.46)
}

/// What a number counts, as it stands behind it.
fn unit<'a>(property: &Property, written: &'a str) -> &'a str {
    match written {
        "deg" => "\u{b0}",
        "" if !property.unit.name.is_empty() => property.unit.name,
        "" if last(&property.key) == "rotation" => "\u{b0}",
        "" if property.component.is_none() && property.kind == Kind::Triple && &*property.key == "position" => "m",
        written => written,
    }
}

/// A number of a document as it is shown, and its unit.
fn number_and_unit<'a>(property: &Property, raw: &'a str) -> (Cow<'a, str>, &'a str) {
    let written = measure(raw).map_or("", |(_, unit)| unit);
    let number = raw.strip_suffix(written).unwrap_or(raw);
    let shown = property.unit.show(number).map_or(Cow::Borrowed(number), Cow::Owned);
    (shown, unit(property, written))
}

/// What a part says while it is folded: the file it is about, or else the first things that somebody has set in it.
pub(in super::super) fn summary(lines: &[Item]) -> String {
    let file = lines.iter().find_map(|item| match item {
        Item::Field { property, raw, mixed: 0, .. } if property.kind == Kind::Reference => {
            Some(name_of_file(raw)).filter(|name| !name.is_empty())
        }
        _ => None,
    });
    if let Some(file) = file {
        return file.to_owned();
    }
    let said = lines.iter().filter_map(|item| {
        let Item::Field { property, label, raw, is_set: true, missing: None, mixed: 0, .. } = item else { return None };
        match property.kind {
            Kind::Toggle => (&**raw == "true").then(|| label.to_string()),
            Kind::Number | Kind::Bounded => {
                let (number, unit) = number_and_unit(property, raw);
                let apart = if matches!(unit, "" | "\u{b0}") { "" } else { " " };
                Some(format!("{label} {number}{apart}{unit}"))
            }
            Kind::Pair | Kind::Triple | Kind::Rect => Some(numbers_of(raw).collect::<Vec<_>>().join(", ")),
            Kind::Choice => Some(unquote(raw)),
            _ => None,
        }
    });
    let said: Vec<_> = said.take(2).collect();
    if said.is_empty() { "Default".to_owned() } else { said.join(", ") }
}

/// What a list says that is too long to be read in a field, such as the 14 points of a path. `key` is what the field is called.
fn many(key: &str, raw: &str) -> Option<String> {
    let inside = raw.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    if inside.len() < 16 {
        return None;
    }
    let mut depth = 0;
    let commas = inside.trim_end_matches(',').chars().filter(|c| {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        *c == ',' && depth == 0
    });
    let one = key.rsplit('_').next().and_then(|word| word.strip_suffix('s')).unwrap_or("value");
    Some(counted(commas.count() + 1, one))
}

/// The name of a file without its folders and its ending.
fn name_of_file(raw: &str) -> &str {
    let file = raw.trim_matches('"').rsplit(['/', '\\']).next().unwrap_or_default();
    file.strip_suffix(".hor").unwrap_or(file).rsplit_once('.').map_or(file, |(name, _)| name)
}

/// What every line is drawn with.
struct Brush<'a, 'c> {
    canvas: &'a mut Canvas,
    font: &'c Font,
    t: &'c Theme,
    /// Nothing is pressed outside of it.
    clip: Rect,
    pointer: Option<Vec2>,
    thumbs: &'c ThumbCache,
    hits: &'a mut Vec<Region>,
}

impl Brush<'_, '_> {
    fn over(&self, area: Rect) -> State {
        State::over(self.pointer.is_some_and(|point| area.contains(point) && self.clip.contains(point)))
    }

    fn hit(&mut self, area: Rect, hit: Hit, hint: impl Into<super::super::Hint>) {
        if let Some(area) = area.intersection(self.clip) {
            self.hits.push(Region::new(area, hit, hint));
        }
    }

    fn word(&mut self, area: Rect, said: &str, px: f32, is_quiet: bool) -> f32 {
        let ink = if is_quiet { self.t.quiet() } else { self.t.ink() };
        parts::word(self.canvas, self.font, area, said, px, ink)
    }

    /// A field with a text in it, and an arrow when it opens a list.
    fn box_with(&mut self, area: Rect, said: &str, is_set: bool, opens: bool, from: f32) {
        let mut room = Rect::new(from, area.y, (area.right() - space::NEAR - from).max(0.0), area.height);
        if opens {
            let arrow = Rect::new(room.right() - icon::ARROW, area.y, icon::ARROW, area.height);
            parts::sign(self.canvas, arrow, Icon::DOWN, icon::ARROW, self.t.quiet());
            room.width = (room.width - icon::ARROW - space::TIGHT).max(0.0);
        }
        self.word(room, said, text::NAME, !is_set);
    }

    fn number(&mut self, area: Rect, value: &str, unit: &str, is_set: bool) {
        parts::field(self.canvas, self.t, area, is_set, self.over(area));
        let room = Rect::new(area.x + space::NEAR, area.y, (area.width - space::NEAR * 2.0).max(0.0), area.height);
        let ink = if is_set { self.t.ink() } else { self.t.quiet() };
        parts::number(self.canvas, self.font, self.t, room, value, unit, ink);
    }

    fn value(&mut self, area: Rect, field: &Shown<'_>) {
        let Shown { property, raw, is_set, mixed, picture, missing } = *field;
        let opens = matches!(property.kind, Kind::Choice | Kind::Reference | Kind::Color)
            // The clips and bones of a model come as a list too.
            || property.component.is_some() && matches!(&*property.key, "clip" | "blend" | "bone" | "left" | "right" | PAINTED);
        if let Some(missing) = missing {
            parts::field(self.canvas, self.t, area, missing.is_wrong, self.over(area));
            let room = Rect::new(area.x + space::INNER, area.y, (area.width - space::INNER * 2.0).max(0.0), area.height);
            let ink = if missing.is_wrong { self.t.held() } else { self.t.quiet() };
            parts::word(self.canvas, self.font, room, missing.text, text::NAME, ink);
            return;
        }
        match property.kind {
            Kind::Toggle => {
                let on = if mixed == 0 { Some(raw == "true") } else { None };
                parts::switch(self.canvas, self.t, area, on, self.over(area));
            }
            Kind::Pair | Kind::Triple | Kind::Rect => {
                let count = property.kind.axes().unwrap_or(2);
                let wide = (area.width - space::TIGHT * (count - 1) as f32) / count as f32;
                let mut values = numbers_of(raw);
                for axis in 0..count {
                    let cell = Rect::new(area.x + axis as f32 * (wide + space::TIGHT), area.y, wide, area.height);
                    let (value, unit) = number_and_unit(property, values.next().unwrap_or("0"));
                    let value = if mixed & 1 << axis == 0 { &*value } else { DIFFERENT };
                    self.number(cell, value, unit, is_set);
                    // The colors of the handles in the view. The width and the height of a rectangle have none.
                    let ink = if property.kind == Kind::Rect && axis > 1 { self.t.quiet() } else { self.t.axis(axis) };
                    self.canvas.fill_rect(Rect::new(cell.x, cell.y, line::MARK, cell.height), ink);
                }
            }
            Kind::Bounded if let Some((low, high)) = property.range => {
                let value = measure(raw).map_or(low, |(value, _)| value);
                // A slider has one place for all, so there is none while they differ.
                let share = (mixed == 0).then(|| (value - low) / (high - low));
                let bar = slider(area);
                parts::slider(self.canvas, self.t, bar, share, self.over(bar));
                let (value, unit) = if mixed == 0 { number_and_unit(property, raw) } else { (DIFFERENT.into(), "") };
                let left = bar.right() + space::GAP;
                self.number(Rect::new(left, area.y, (area.right() - left).max(0.0), area.height), &value, unit, is_set);
            }
            Kind::Number | Kind::Bounded => {
                let (value, unit) = if mixed == 0 { number_and_unit(property, raw) } else { (DIFFERENT.into(), "") };
                self.number(area, &value, unit, is_set);
            }
            _ => {
                parts::field(self.canvas, self.t, area, is_set, self.over(area));
                let mut x = area.x + space::INNER;
                let place = |x: f32, wide: f32| Rect::new(x, area.center().y - control::SWATCH * 0.5, wide, control::SWATCH);
                if property.kind == Kind::Curve && mixed == 0 {
                    let plot = place(x, control::SWATCH * 2.0);
                    paint_curve(self.canvas, plot.expand(-space::HAIR), curve_points(raw), self.t.accent);
                    x = plot.right() + space::INNER;
                }
                if property.kind == Kind::Color && mixed == 0 {
                    let color = prefabs::parse_tint(raw).unwrap_or(self.t.accent);
                    let swatch = place(x, control::SWATCH);
                    if color.a < 1.0 {
                        thumbs::checkerboard(self.canvas, self.t, swatch);
                    }
                    self.canvas.rounded_rect(swatch, corner::FIELD, color);
                    self.canvas.stroke_rect(swatch, corner::FIELD, line::THIN, self.t.line());
                    x = swatch.right() + space::INNER;
                }
                if let Some(path) = picture {
                    let thumb = place(x, control::SWATCH);
                    thumbs::paint(self.canvas, self.t, thumb, &self.thumbs.get(path), path, true, 1.0);
                    x = thumb.right() + space::INNER;
                }
                let said;
                let text = match raw.trim_matches('"') {
                    _ if mixed != 0 => DIFFERENT,
                    text if property.component.is_some() && &*property.key == PAINTED => {
                        said = match PlantPaint::read(text).map(|paint| paint.touched()) {
                            _ if text.is_empty() => "No painted cells".to_owned(),
                            Some(1) => "1 cell painted".to_owned(),
                            Some(count) => format!("{count} cells painted"),
                            None => "Unreadable".to_owned(),
                        };
                        &said
                    }
                    "" if property.kind == Kind::Reference => "None",
                    text if property.kind == Kind::Reference => name_of_file(text),
                    text if property.kind == Kind::Color => {
                        let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix('#'));
                        said = match (digits, prefabs::parse_tint(text)) {
                            (Some(digits), _) => format!("#{}", digits.to_uppercase()),
                            // Three numbers in the file say little, and next to another color nothing at all.
                            (None, Some(color)) => format!("#{:02X}{:02X}{:02X}", byte(color.r), byte(color.g), byte(color.b)),
                            (None, None) => text.to_owned(),
                        };
                        &said
                    }
                    text => match many(last(&property.key), text) {
                        Some(count) => {
                            said = count;
                            &said
                        }
                        None => text,
                    },
                };
                self.box_with(area, text, is_set, opens, x);
            }
        }
    }
}

/// What a field shows.
#[derive(Clone, Copy)]
struct Shown<'a> {
    property: &'a Property,
    raw: &'a str,
    is_set: bool,
    mixed: u8,
    picture: Option<&'a Path>,
    missing: Option<Missing>,
}

/// Paints lines below each other in `clip`, `scroll` further up. Answers with where the last one ends.
pub(in super::super) fn paint_items(
    ctx: &mut Paint<'_>,
    clip: Rect,
    scroll: f32,
    items: &[Item],
    thumbs: &ThumbCache,
    (pointer, isolated): (Option<Vec2>, bool),
    hits: &mut Vec<Region>,
) -> f32 {
    let (t, font, rows) = (ctx.theme, ctx.font, ctx.theme.rows());
    let row = Rect::new(clip.x + space::EDGE, clip.y, (clip.width - space::EDGE * 2.0).max(0.0), rows.line);
    let labels = label_column(font, items, row.width);
    let mut end = clip.y - scroll;
    ctx.canvas.clipped(clip, |canvas| {
        let mut brush = Brush { canvas, font, t, clip, pointer, thumbs, hits };
        let (mut before, mut head, mut tags_end) = (None, row, row.right());
        for item in items {
            let y = end;
            end += item.height(before, rows);
            let is_part_end = before.is_some_and(Item::is_line);
            before = Some(item);
            // The parts of the head have no height, and what is out of sight takes no time.
            if end + rows.line < clip.y || y > clip.bottom() {
                if matches!(item, Item::Head { .. }) {
                    head = Rect::new(row.x, y + space::EDGE, row.width, TILE);
                }
                continue;
            }
            match item {
                Item::Head { icon, picture, title, says, more } => {
                    head = Rect::new(row.x, y + space::EDGE, row.width, TILE);
                    let tile = Rect::new(head.x, head.y, TILE, TILE);
                    if let Some(path) = picture {
                        thumbs::paint(brush.canvas, t, tile, &thumbs.get(path), path, true, 1.0);
                    } else {
                        brush.canvas.rounded_rect(tile, corner::BUTTON, t.chosen());
                        parts::sign(brush.canvas, tile, *icon, icon::USUAL, t.chosen_ink());
                    }
                    let [first, second] = words_of(head);
                    if let Some(title) = title {
                        parts::word(brush.canvas, parts::bold(), first, title, text::NAME, t.ink());
                        brush.hit(head, Hit::Note, Rc::clone(more));
                    }
                    brush.word(second, says, text::SIDE, true);
                }
                Item::Buttons { base, several } => {
                    // Several can't all be opened or be what their prefab becomes.
                    let skipped = if *several { 2 } else { 0 };
                    let all = [
                        (Hit::OpenPrefab, "Open", "Open the prefab"),
                        (Hit::ApplyPrefab, "Apply", "Apply overrides to the prefab"),
                        (Hit::RevertPrefab, "Revert", "Revert to the prefab values"),
                    ];
                    let wide = (row.width - space::NEAR * 2.0) / 3.0;
                    for (at, (hit, name, hint)) in all.into_iter().skip(skipped).enumerate() {
                        let area = Rect::new(row.x + at as f32 * (wide + space::NEAR), y, wide, height::BUTTON);
                        parts::button(brush.canvas, font, t, area, Face::text(name), Variant::Secondary, brush.over(area));
                        brush.hit(area, hit, format!("{hint}\n{base}"));
                    }
                }
                Item::Rig(_) | Item::Area(_) | Item::Unpack(_) | Item::Arrange(_) => {
                    let area = Rect::new(row.x, y + space::TIGHT, row.width, height::BUTTON);
                    let mut draw = |area, face, hit, hint| {
                        let state = brush.over(area);
                        parts::button(brush.canvas, font, t, area, face, Variant::Secondary, state);
                        brush.hit(area, hit, hint);
                    };
                    let (face, hit, hint) = match item {
                        Item::Rig(path) => {
                            let hint = "Bones, ragdoll and outfit of the model";
                            (Face::text("Edit Character").with_icon(Icon::JOINT), Hit::EditRig(path.to_string()), hint)
                        }
                        Item::Area(path) => (Face::text("Open Area"), Hit::OpenArea(path.to_string()), "Open the scene file of this area"),
                        Item::Unpack(index) => (Face::text("Unpack"), Hit::RemoveComponent(*index), "Keeps the objects and removes the Scatter3D"),
                        Item::Arrange(actions) => {
                            let wide = ((area.width - space::NEAR) * 0.5).max(0.0);
                            for (column, &(action, name, icon)) in actions.iter().enumerate() {
                                let area = Rect { x: area.x + column as f32 * (wide + space::NEAR), width: wide, ..area };
                                let name = if isolated && action == super::Arrange::Isolate { "Exit Isolate" } else { name };
                                draw(area, Face::text(name).with_icon(icon), Hit::Arrange(action), name);
                            }
                            continue;
                        }
                        _ => continue,
                    };
                    draw(area, face, hit, hint);
                }
                Item::Control(control) => {
                    let area = Rect::new(row.x, y, row.width, control.height());
                    if area.intersects(clip) {
                        control.paint((brush.canvas, font, t), area, clip, pointer, brush.hits);
                    }
                }
                Item::Section { fold, title, says, more, is_open, remove } => {
                    let top = y + if is_part_end { space::INNER } else { 0.0 };
                    parts::rule(brush.canvas, t, clip.x, top, clip.width);
                    let part = Rect::new(row.x, top + space::TIGHT, row.width, rows.part);
                    let whole = Rect::new(clip.x, part.y, clip.width, part.height);
                    let is_over = brush.over(whole) == State::Over;
                    let cross = Rect::new(part.right() - icon::USUAL, part.y, icon::USUAL, part.height);
                    let has_cross = remove.is_some() && is_over;
                    let line = Rect { width: part.width - if has_cross { icon::USUAL + space::INNER } else { 0.0 }, ..part };
                    parts::part(brush.canvas, font, t, line, title, says, *is_open);
                    brush.hit(whole, Hit::FoldComponent(*fold), Rc::clone(more));
                    if let Some(index) = *remove {
                        let area = cross.expand(space::TIGHT);
                        if has_cross {
                            let ink = if brush.over(area) == State::Over { t.ink() } else { t.quiet() };
                            parts::sign(brush.canvas, cross, Icon::TRASH, icon::USUAL, ink);
                        }
                        brush.hit(area, Hit::RemoveComponent(index), "Remove component");
                    }
                }
                Item::Note { text: said, more } => {
                    let area = Rect::new(row.x, y, row.width, rows.line);
                    parts::sign(brush.canvas, Rect::new(row.x, y, icon::USUAL, rows.line), Icon::WARNING, icon::USUAL, t.held());
                    let from = row.x + icon::USUAL + space::INNER;
                    parts::word(brush.canvas, font, Rect::new(from, y, row.right() - from, rows.line), said, text::NAME, t.held());
                    brush.hit(area, Hit::Note, *more);
                }
                Item::Room { name, area } => {
                    let left = row.x + icon::ARROW + space::NEAR;
                    let value = row.x + row.width * 0.68;
                    brush.word(Rect::new(left, y, (value - left).max(0.0), rows.line), name, text::SIDE, false);
                    brush.word(Rect::new(value, y, row.right() - value, rows.line), area, text::SIDE, true);
                }
                Item::Loads(reason) => {
                    // Below the value that it explains.
                    let from = row.x + labels + space::INNER;
                    let area = Rect::new(from, y, (row.right() - from).max(0.0), rows.line);
                    let is_link = reason.at.is_some() && brush.over(area) == State::Over;
                    brush.word(area, &reason.says, text::SIDE, !is_link);
                    let hit = reason.at.as_ref().map_or(Hit::Note, |spot| Hit::Source(spot.file.clone(), spot.line));
                    brush.hit(area, hit, reason.more.clone());
                }
                Item::Group { key, name, says, is_open } => {
                    // Nearer to what it is about than to what is above it.
                    let area = Rect::new(row.x, y + space::TIGHT, row.width, rows.line - space::TIGHT);
                    parts::fold(brush.canvas, t, Rect { width: icon::ARROW, ..area }, *is_open);
                    let from = area.x + icon::ARROW + space::NEAR;
                    let named = Rect::new(from, area.y, (area.right() - from).max(0.0), area.height);
                    let after = brush.word(named, name, text::SIDE, brush.over(area) != State::Over) + space::INNER;
                    let rest = Rect::new(after, area.y, (row.right() - after).max(0.0), area.height);
                    let mut end = row.right();
                    if !says.is_empty() {
                        end = parts::word_at_end(brush.canvas, font, rest, says, text::SIDE, t.quiet()) - space::INNER;
                    }
                    if after < end {
                        brush.canvas.fill_rect(Rect::new(after, area.center().y, end - after, line::THIN), t.faint_line());
                    }
                    brush.hit(area, Hit::FoldGroup(Rc::clone(key)), if *is_open { "Collapse group" } else { "Expand group" });
                }
                Item::Field { property, label, raw, hint, is_set, overridden, picture, missing, mixed, when: _ } => {
                    let shown = Shown { property, raw, is_set: *is_set, mixed: *mixed, picture: picture.as_deref(), missing: *missing };
                    let hit = Hit::Property(property.clone());
                    match spot(property) {
                        Spot::Name => {
                            let [first, _] = words_of(head);
                            if brush.over(first) == State::Over {
                                brush.canvas.rounded_rect(first.expand(space::HAIR), corner::FIELD, t.card());
                            }
                            parts::word(brush.canvas, parts::bold(), first, raw.trim_matches('"'), text::NAME, t.ink());
                            brush.hit(first, hit, Rc::clone(hint));
                        }
                        Spot::Enabled => {
                            let area = Rect::new(head.right() - control::SWITCH[0], head.y, control::SWITCH[0], TILE);
                            brush.value(area, &shown);
                            brush.hit(area, hit, Rc::clone(hint));
                        }
                        Spot::Layer => {
                            let line = Rect::new(row.x, y, row.width, height::CHIP);
                            let said = if *mixed == 0 { raw.trim_matches('"') } else { DIFFERENT };
                            let x = parts::word_at_end(brush.canvas, font, line, &format!("Layer: {said}"), text::SIDE, t.quiet());
                            brush.hit(Rect::new(x, line.y, line.right() - x, line.height), hit, Rc::clone(hint));
                            tags_end = x - space::GAP;
                        }
                        Spot::Tags => {
                            let area = Rect::new(row.x, y, (tags_end - row.x).max(0.0), height::CHIP);
                            brush.hit(area, hit.clone(), Rc::clone(hint));
                            let (add, chips) = tags::paint(brush.canvas, font, t, area, raw, pointer);
                            brush.hit(add, hit, "Add or remove a tag");
                            for (cross, tag) in chips {
                                brush.hit(cross, Hit::TakeTag(tag.clone()), format!("Remove tag {tag}"));
                            }
                        }
                        Spot::Line => {
                            let name = Rect::new(row.x, y, labels - space::NEAR, rows.line);
                            let cut = middle_cut(font, label, text::NAME, name.width);
                            brush.word(name, &cut, text::NAME, !*is_set);
                            if *overridden || *is_set && property.component.is_some() {
                                parts::dot(brush.canvas, t, Vec2::new(row.x - space::EDGE * 0.5, name.center().y));
                            }
                            let above = (rows.line - rows.field) * 0.5;
                            let field = Rect::new(row.x + labels, y + above, (row.width - labels).max(0.0), rows.field);
                            brush.value(field, &shown);
                            brush.hit(name, Hit::Note, Rc::clone(hint));
                            brush.hit(field, hit, Rc::clone(hint));
                        }
                    }
                }
            }
        }
    });
    end
}

/// The two lines beside the tile of the head, left of the switch.
fn words_of(head: Rect) -> [Rect; 2] {
    let x = head.x + TILE + space::GAP;
    let wide = (head.right() - control::SWITCH[0] - space::GAP - x).max(0.0);
    let half = head.height * 0.5;
    [Rect::new(x, head.y - space::HAIR, wide, half + space::HAIR), Rect::new(x, head.y + half, wide, half + space::HAIR)]
}
