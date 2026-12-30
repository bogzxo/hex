//! The panel of a tool that makes many things at once, at the upper left of the viewport where the one of the brush is. A tool says
//! which lines it has, and hears which one was pressed. Somebody can move the panel away from what they work on, or fold it.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Rect;
use horizon_ui::Paint;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, height, icon, space, text};

use super::super::{Hit, Region};
use super::{Chip, paint_panel, plates};

/// A part of the panel. The first number is the one its tool has given the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Part {
    Slide(u8),
    /// One of the names beside each other.
    Pick(u8, u8),
    Press(u8),
    Row(u8, usize),
    /// The line with the name, which the panel is moved by, and the arrow in it.
    Grip,
    Fold,
}

/// How far somebody has moved the panel from where it is at first, and whether it is folded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Stands {
    pub away: Vec2,
    pub is_folded: bool,
}

pub(super) enum Line {
    Title(&'static str),
    /// What it says and where it stands, from 0 to 1.
    Slide(u8, String, f32, &'static str),
    /// Two knobs with a number each, from the lower one to the higher one.
    Range([u8; 2], String, [f32; 2], &'static str),
    Pick(u8, &'static [&'static str], usize, &'static str),
    Switch(u8, &'static str, bool, &'static str),
    Choice(u8, usize, String, bool, &'static str),
    /// A name and what is chosen for it, which opens a list.
    Menu(u8, &'static str, String, &'static str),
    /// A model or prefab with a slider, and what it says at the end. Under the pointer that is a cross, which the second number is for.
    Thing { slide: u8, remove: u8, file: PathBuf, name: String, share: f32, says: String },
    /// Something that adds a line.
    Add(u8, &'static str, &'static str),
    /// What came of it. With a hint it can be pressed.
    Said(u8, String, &'static str),
    /// Something that isn't as somebody may expect it.
    Note(String),
    /// Beside each other. The last one is what the panel is there for.
    Buttons(Vec<(u8, String, &'static str)>),
}

const WIDE: f32 = 252.0;
const EDGE: f32 = 12.0;
const NOTE_LINE: f32 = 16.0;
/// What a line with a name leaves for it.
const NAMED: f32 = 84.0;
/// The end of the line of a model, for its share or its cross.
const SHARE: f32 = 36.0;

/// Where the sliders were painted, by their numbers.
pub(super) type Tracks = Vec<(u8, Rect)>;

/// Paints the panel into `below`, the viewport below its plates. `picture` paints the thumbnail of a file. A place outside of it is
/// brought back.
pub(super) fn paint(
    ctx: &mut Paint<'_>,
    below: Rect,
    lines: &[Line],
    stands: &mut Stands,
    pointer: Option<Vec2>,
    busy: bool,
    picture: &dyn Fn(&mut Paint<'_>, Rect, &Path),
    hits: &mut Vec<Region>,
) -> Tracks {
    let pointer = pointer.filter(|_| !busy);
    let inside = WIDE - EDGE * 2.0;
    let lines = if stands.is_folded { &lines[..lines.len().min(1)] } else { lines };
    let font = ctx.font;
    let notes = |said: &str| parts::wrap(font, said, text::SMALL, inside);
    let highs: Vec<f32> = lines
        .iter()
        .map(|line| match line {
            Line::Title(_) => height::HEAD,
            Line::Slide(..) | Line::Range(..) => 38.0,
            Line::Pick(..) | Line::Menu(..) => height::BUTTON + space::INNER,
            Line::Switch(..) | Line::Choice(..) => height::BUTTON,
            Line::Thing { .. } => 30.0,
            Line::Add(..) => 26.0,
            Line::Note(said) | Line::Said(_, said, _) => notes(said).len() as f32 * NOTE_LINE + space::INNER,
            Line::Buttons(_) => height::BUTTON + space::INNER * 2.0,
        })
        .collect();
    let size = Vec2::new(WIDE, highs.iter().sum::<f32>());
    let first = Vec2::new(below.x + plates::AWAY, below.y);
    let last = (Vec2::new(below.right(), below.bottom()) - size - plates::AWAY).max(first);
    stands.away = (first + stands.away).clamp(first, last) - first;
    let panel = Rect::new(first.x + stands.away.x, first.y + stands.away.y, size.x, size.y);
    let t = ctx.theme;
    paint_panel(ctx, panel, hits);
    let mut tracks = Tracks::new();
    let mut y = panel.y;
    for (line, high) in lines.iter().zip(highs) {
        let row = Rect::new(panel.x + EDGE, y, inside, high);
        y += high;
        let over = |area: Rect| {
            if busy { State::Off } else { State::over(pointer.is_some_and(|point| area.contains(point))) }
        };
        let mut hit = |area: Rect, part: Part, says: &str| {
            if !busy || matches!(part, Part::Grip | Part::Fold) {
                hits.push(Region::new(area, Hit::View3D(Chip::Tool(part)), says.to_owned()));
            }
        };
        match line {
            Line::Title(name) => {
                let head = Rect::new(panel.x, row.y, panel.width, high);
                hit(head, Part::Grip, "Drag to move the panel");
                parts::word(ctx.canvas, parts::bold(), row, name, text::NAME, t.ink());
                let arrow = Rect::new(head.right() - high, head.y, high, high);
                parts::fold(ctx.canvas, t, arrow, !stands.is_folded);
                hit(arrow, Part::Fold, if stands.is_folded { "Expand" } else { "Collapse" });
            }
            Line::Range(which, said, shares, says) => {
                parts::word(ctx.canvas, ctx.font, Rect { height: 20.0, ..row }, said, text::SIDE, t.ink());
                let track = Rect::new(row.x, row.y + 18.0, row.width, 18.0);
                parts::range(ctx.canvas, t, track, *shares, over(track));
                // Each knob has the half of the way to the other one.
                let middle = parts::slider_x(track, (shares[0] + shares[1]) * 0.5);
                let (low, high) = (Rect { width: middle - track.x, ..track }, Rect::new(middle, track.y, track.right() - middle, track.height));
                for (which, area) in which.iter().zip([low, high]) {
                    hit(area, Part::Slide(*which), says);
                    tracks.push((*which, track));
                }
            }
            Line::Menu(which, name, chosen, says) => {
                parts::word(ctx.canvas, ctx.font, Rect { height: height::BUTTON, ..row }, name, text::SIDE, t.quiet());
                let area = Rect::new(row.x + NAMED, row.y, row.width - NAMED, height::BUTTON);
                let state = over(area);
                let arrow = Rect::new(area.right() - height::BUTTON, area.y, height::BUTTON, height::BUTTON);
                let place = Rect::new(area.x + space::INNER, area.y, arrow.x - area.x - space::INNER, area.height);
                chosen_in(ctx, area, place, chosen, false, state);
                parts::sign(ctx.canvas, arrow, Icon::DOWN, icon::ARROW, t.quiet());
                hit(area, Part::Press(*which), says);
            }
            Line::Thing { slide, remove, file, name, share, says } => {
                let side = high - space::HAIR;
                let place = Rect::new(row.x, row.y, side, side);
                let end = Rect::new(row.right() - SHARE, row.y, SHARE, side);
                let track = Rect::new(row.center().x + space::INNER, row.y, end.x - row.center().x - space::INNER * 2.0, side);
                let word = Rect::new(place.right() + space::INNER, row.y, track.x - place.right() - space::INNER * 2.0, side);
                let shown = parts::fit(ctx.font, name, text::SIDE, word.width);
                parts::word(ctx.canvas, ctx.font, word, &shown, text::SIDE, t.ink());
                parts::slider(ctx.canvas, t, track, Some(share.clamp(0.0, 1.0)), over(track));
                hit(Rect::new(row.x, row.y, track.x - row.x, side), Part::Grip, name);
                hit(track, Part::Slide(*slide), "How often it is placed compared to the others");
                tracks.push((*slide, track));
                hit(end, Part::Press(*remove), "Remove");
                if over(row) == State::Over {
                    let ink = if over(end) == State::Over { t.ink() } else { t.quiet() };
                    parts::sign(ctx.canvas, end, Icon::CLOSE, icon::ARROW, ink);
                } else {
                    parts::word_at_end(ctx.canvas, ctx.font, end, says, text::SMALL, t.quiet());
                }
                picture(ctx, place, file);
            }
            Line::Add(which, name, says) => {
                let state = over(row);
                let ink = if state == State::Over { t.ink() } else { t.quiet() };
                let sign = Rect::new(row.x, row.y, icon::USUAL, row.height);
                parts::sign(ctx.canvas, sign, Icon::ADD, icon::ARROW, ink);
                parts::word(ctx.canvas, ctx.font, Rect::new(sign.right() + space::TIGHT, row.y, row.width, row.height), name, text::SIDE, ink);
                hit(row, Part::Press(*which), says);
            }
            Line::Said(which, said, says) => {
                let ink = if !says.is_empty() && over(row) == State::Over { t.ink() } else { t.quiet() };
                for (at, line) in notes(said).iter().enumerate() {
                    let area = Rect::new(row.x, row.y + at as f32 * NOTE_LINE, row.width, NOTE_LINE);
                    parts::word(ctx.canvas, ctx.font, area, line, text::SMALL, ink);
                }
                if !says.is_empty() {
                    hit(row, Part::Press(*which), says);
                }
            }
            Line::Slide(which, said, share, says) => {
                parts::word(ctx.canvas, ctx.font, Rect { height: 20.0, ..row }, said, text::SIDE, t.ink());
                let track = Rect::new(row.x, row.y + 18.0, row.width, 18.0);
                parts::slider(ctx.canvas, t, track, Some(share.clamp(0.0, 1.0)), over(track));
                hit(track.expand(2.0), Part::Slide(*which), says);
                tracks.push((*which, track));
            }
            Line::Pick(which, names, chosen, says) => {
                let area = Rect::new(row.x, row.y, row.width, height::BUTTON);
                parts::segments(ctx.canvas, ctx.font, t, area, names, Some(*chosen), pointer);
                let wide = area.width / names.len() as f32;
                for at in 0..names.len() {
                    hit(Rect::new(area.x + at as f32 * wide, area.y, wide, area.height), Part::Pick(*which, at as u8), says);
                }
            }
            Line::Choice(which, index, label, chosen, says) => {
                let area = Rect { height: row.height - space::HAIR, ..row };
                let words = Rect::new(row.x + space::INNER, row.y, row.width - 2.0 * space::INNER, area.height);
                chosen_in(ctx, area, words, label, *chosen, over(area));
                hit(area, Part::Row(*which, *index), says);
            }
            Line::Switch(which, name, is_on, says) => {
                parts::word(ctx.canvas, ctx.font, row, name, text::SIDE, t.ink());
                parts::switch(ctx.canvas, t, row, Some(*is_on), over(row));
                hit(row, Part::Press(*which), says);
            }
            Line::Note(said) => {
                for (at, line) in notes(said).iter().enumerate() {
                    let area = Rect::new(row.x, row.y + at as f32 * NOTE_LINE, row.width, NOTE_LINE);
                    parts::word(ctx.canvas, ctx.font, area, line, text::SMALL, t.warning());
                }
            }
            Line::Buttons(all) => {
                let wide = (row.width - space::INNER * (all.len() - 1) as f32) / all.len() as f32;
                for (at, (which, name, says)) in all.iter().enumerate() {
                    let area = Rect::new(row.x + at as f32 * (wide + space::INNER), row.y + space::INNER, wide, height::BUTTON);
                    let variant = if at + 1 == all.len() { Variant::Primary } else { Variant::Secondary };
                    parts::button(ctx.canvas, ctx.font, t, area, Face::text(name), variant, over(area));
                    hit(area, Part::Press(*which), says);
                }
            }
        }
    }
    if busy { Tracks::new() } else { tracks }
}

/// Draws a field and its selected value.
fn chosen_in(ctx: &mut Paint<'_>, area: Rect, words: Rect, said: &str, is_set: bool, state: State) {
    let theme = ctx.theme;
    parts::field(ctx.canvas, theme, area, is_set, state);
    let shown = parts::fit(ctx.font, said, text::SIDE, words.width);
    parts::word(ctx.canvas, ctx.font, words, &shown, text::SIDE, theme.ink());
}

/// A share of a slider as a value that grows by the same part everywhere, and back.
pub(super) fn grown((low, high): (f32, f32), share: f32) -> f32 {
    low * (high / low).powf(share.clamp(0.0, 1.0))
}

pub(super) fn share_of((low, high): (f32, f32), value: f32) -> f32 {
    ((value / low).ln() / (high / low).ln()).clamp(0.0, 1.0)
}

/// Fine for what is small and coarse for what is large, so that the numbers in the text stay short.
pub(super) fn stepped(value: f32) -> f32 {
    let step = match value.abs() {
        ..2.0 => 0.05,
        2.0..10.0 => 0.25,
        10.0..50.0 => 1.0,
        _ => 5.0,
    };
    (value / step).round() * step
}
