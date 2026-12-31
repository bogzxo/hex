//! The panel of a tool that makes many things at once, at the upper left of the viewport where the one of the brush is. A tool says
//! which lines it has, and hears which one was pressed. Somebody can move the panel away from what they work on, or fold it.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Rect;
use horizon_ui::Paint;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, height, icon, space, text, tool_rows};

use super::super::{Hit, Region};
use super::{Chip, paint_panel, plates};

/// A part of the panel. The first number is the one its tool has given the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Part {
    Slide(u8),
    Number(u8),
    /// One of the names beside each other.
    Pick(u8, u8),
    Press(u8),
    Row(u8, usize),
    RowMenu(u8, usize),
    List(u8),
    /// The line with the name, which the panel is moved by, and the arrow in it.
    Grip,
    Fold,
}

/// How far somebody has moved the panel from where it is at first, and whether it is folded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Stands {
    pub away: Vec2,
    pub is_folded: bool,
    scroll: f32,
    most_scroll: f32,
    panel: Option<Rect>,
}

impl Stands {
    pub(super) fn scroll_at(&mut self, point: Vec2, amount: f32) -> bool {
        if self.most_scroll <= 0.0 || self.panel.is_none_or(|panel| !panel.contains(point)) {
            return false;
        }
        self.scroll = (self.scroll - amount).clamp(0.0, self.most_scroll);
        true
    }
}

pub(super) enum Line {
    Title(&'static str),
    /// What it says and where it stands, from 0 to 1.
    Slide(u8, String, f32, &'static str),
    /// Two knobs with a number each, from the lower one to the higher one.
    Range([u8; 2], String, [f32; 2], &'static str),
    Pick(u8, &'static [&'static str], usize, &'static str),
    Swatches(u8, &'static [&'static str], &'static [u32], usize, &'static str),
    NamedPick(u8, &'static str, &'static [&'static str], usize, &'static str),
    Number(u8, &'static str, String, f32, &'static str),
    NumberAction { which: u8, name: &'static str, value: String, action: u8, label: &'static str },
    Section(&'static str),
    Switch(u8, &'static str, bool, &'static str),
    Choice(u8, usize, String, bool, &'static str),
    Choices { which: u8, first: usize, total: usize, rows: Vec<(String, bool)> },
    /// A name and what is chosen for it, which opens a list.
    Menu(u8, &'static str, String, &'static str),
    /// A model or prefab with a slider, and what it says at the end. Under the pointer that is a cross, which the second number is for.
    Thing { slide: u8, remove: u8, file: PathBuf, name: String, share: f32, says: String },
    /// Something that adds a line.
    Add(u8, &'static str, &'static str),
    /// What came of it. With a hint it can be pressed.
    Said(u8, String, &'static str),
    Readout(String, String),
    /// Something that isn't as somebody may expect it.
    Note(String),
    /// Beside each other. The last one is what the panel is there for.
    Buttons(Vec<(u8, String, &'static str)>),
    Actions(Vec<(u8, String, &'static str)>, Option<u8>),
    Progress(&'static str),
    Footer(Vec<(u8, String, &'static str)>, Option<u8>),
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
    let wide = if lines.iter().any(|line| {
        matches!(line, Line::NamedPick(..) | Line::Swatches(..))
            || matches!(line, Line::Footer(all, _) if all.len() >= 3)
    }) {
        292.0
    } else {
        WIDE
    };
    let wide = wide.min((below.width - plates::AWAY * 2.0).max(0.0));
    let lines = if stands.is_folded { &lines[..lines.len().min(1)] } else { lines };
    let inside = wide - EDGE * 2.0;
    if inside <= NAMED || below.height <= 0.0 {
        stands.panel = None;
        return Tracks::new();
    }
    let font = ctx.font;
    let notes = |said: &str| parts::wrap(font, said, text::SMALL, inside);
    let highs: Vec<f32> = lines
        .iter()
        .map(|line| match line {
            Line::Title(_) => height::HEAD,
            Line::Slide(..) | Line::Range(..) => 38.0,
            Line::Pick(..) | Line::Menu(..) => height::BUTTON + space::INNER,
            Line::Switch(..) | Line::Choice(..) | Line::NamedPick(..) | Line::Number(..) | Line::NumberAction { .. } => height::BUTTON,
            Line::Readout(..) => NOTE_LINE + space::INNER,
            Line::Choices { rows, .. } => rows.len() as f32 * height::BUTTON,
            Line::Swatches(..) => tool_rows::SWATCH_ROW,
            Line::Section("") => space::INNER,
            Line::Section(_) => height::BADGE + space::INNER,
            Line::Thing { .. } => 30.0,
            Line::Add(..) => 26.0,
            Line::Note(said) | Line::Said(_, said, _) => notes(said).len() as f32 * NOTE_LINE + space::INNER,
            Line::Buttons(_) => height::BUTTON + space::INNER * 2.0,
            Line::Actions(..) | Line::Footer(..) => height::BUTTON + space::INNER,
            Line::Progress(_) => height::BUTTON,
        })
        .collect();
    let total = highs.iter().sum::<f32>();
    let size = Vec2::new(wide, total.min(below.height));
    let first = Vec2::new(below.x + plates::AWAY, below.y);
    let last = (Vec2::new(below.right(), below.bottom()) - size - plates::AWAY).max(first);
    stands.away = (first + stands.away).clamp(first, last) - first;
    let panel = Rect::new(first.x + stands.away.x, first.y + stands.away.y, size.x, size.y);
    stands.panel = Some(panel);
    let title = highs.first().copied().filter(|_| matches!(lines.first(), Some(Line::Title(_)))).unwrap_or(0.0);
    let is_footer = |line: &Line| matches!(line, Line::Progress(_) | Line::Footer(..));
    let foot = lines.iter().zip(&highs).filter_map(|(line, high)| is_footer(line).then_some(*high)).sum::<f32>();
    let body_y = (panel.y + title).min(panel.bottom());
    let footer_y = (panel.bottom() - foot).max(body_y);
    let body = Rect::new(panel.x, body_y, panel.width, footer_y - body_y);
    let body_height = (total - title - foot).max(0.0);
    stands.most_scroll = (body_height - body.height).max(0.0);
    stands.scroll = stands.scroll.min(stands.most_scroll);
    let mut y = body.y - stands.scroll;
    let mut pinned = footer_y;
    let t = ctx.theme;
    paint_panel(ctx, panel, hits);
    let mut tracks = Tracks::new();
    for (line, high) in lines.iter().zip(highs) {
        let (top, clip) = if matches!(line, Line::Title(_)) {
            (panel.y, panel)
        } else if is_footer(line) {
            let top = pinned;
            pinned += high;
            (top, panel)
        } else {
            let top = y;
            y += high;
            (top, body)
        };
        let row = Rect::new(panel.x + EDGE, top, inside, high);
        if !row.intersects(clip) {
            continue;
        }
        let over = |area: Rect| {
            if busy { State::Off } else { State::over(pointer.is_some_and(|point| area.contains(point) && clip.contains(point))) }
        };
        let mut hit = |area: Rect, part: Part, says: &str| {
            if (!busy || matches!(part, Part::Grip | Part::Fold)) && let Some(area) = area.intersection(clip) {
                hits.push(Region::new(area, Hit::View3D(Chip::Tool(part)), says.to_owned()));
            }
        };
        tool_rows::clip_row(ctx, clip, |ctx| {
            match line {
                Line::Section(name) => tool_rows::section(ctx, row, name),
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
                Line::Number(which, name, value, share, says) => {
                    let (track, field) = tool_rows::number(ctx, row, NAMED, name, value, *share, over);
                    hit(track, Part::Slide(*which), says);
                    hit(field, Part::Number(*which), says);
                    tracks.push((*which, track));
                }
                Line::NumberAction { which, name, value, action, label } => {
                    let (field, button) = tool_rows::number_action(ctx, row, NAMED, name, value, label, over);
                    hit(field, Part::Number(*which), "Type the seed");
                    hit(button, Part::Press(*action), "Choose a new seed");
                }
                Line::Pick(which, names, chosen, says) | Line::NamedPick(which, _, names, chosen, says) => {
                    let label = match line { Line::NamedPick(_, name, ..) => Some((*name, NAMED)), _ => None };
                    let area = tool_rows::pick(ctx, row, label, names, *chosen, pointer.filter(|point| clip.contains(*point)));
                    let wide = area.width / names.len() as f32;
                    for at in 0..names.len() {
                        hit(Rect::new(area.x + at as f32 * wide, area.y, wide, area.height), Part::Pick(*which, at as u8), says);
                    }
                }
                Line::Swatches(which, names, colors, chosen, says) => {
                    let pointer = pointer.filter(|point| clip.contains(*point));
                    for (index, area) in tool_rows::swatches(ctx, row, names, colors, *chosen, pointer).into_iter().enumerate() {
                        hit(area, Part::Pick(*which, index as u8), says);
                    }
                }
                Line::Choice(which, index, label, chosen, says) => {
                    let area = Rect { height: row.height - space::HAIR, ..row };
                    let words = Rect::new(row.x + space::INNER, row.y, row.width - 2.0 * space::INNER, area.height);
                    chosen_in(ctx, area, words, label, *chosen, over(area));
                    hit(area, Part::Row(*which, *index), says);
                }
                Line::Choices { which, first, total, rows } => {
                    let scrolls = *total > rows.len();
                    let wide = row.width - if scrolls { space::INNER } else { 0.0 };
                    hit(row, Part::List(*which), "Saved cuts");
                    for (at, (label, chosen)) in rows.iter().enumerate() {
                        let high = height::BUTTON - space::HAIR;
                        let area = Rect::new(row.x, row.y + at as f32 * height::BUTTON, wide, high);
                        let more = Rect::new(area.right() - high, area.y, high, high);
                        let words = Rect::new(area.x + space::INNER, area.y, more.x - area.x - space::INNER, high);
                        chosen_in(ctx, area, words, label, *chosen, over(area));
                        tool_rows::more_button(ctx, more, over(more));
                        hit(Rect { width: more.x - area.x, ..area }, Part::Row(*which, first + at), label);
                        hit(more, Part::RowMenu(*which, first + at), "More Actions");
                    }
                    tool_rows::scroll_thumb(ctx, row, *total as f32 * height::BUTTON, *first as f32 * height::BUTTON);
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
                Line::Readout(label, value) => tool_rows::readout(ctx, row, label, value),
                Line::Progress(said) => tool_rows::progress_label(ctx, row, said),
                Line::Buttons(all) | Line::Actions(all, _) | Line::Footer(all, _) => {
                    let wide = (row.width - space::INNER * (all.len() - 1) as f32) / all.len() as f32;
                    for (at, (which, name, says)) in all.iter().enumerate() {
                        let inset = if matches!(line, Line::Buttons(_)) { space::INNER } else { space::INNER * 0.5 };
                        let area = Rect::new(row.x + at as f32 * (wide + space::INNER), row.y + inset, wide, height::BUTTON);
                        let primary = match line {
                            Line::Actions(_, primary) | Line::Footer(_, primary) => *primary == Some(*which),
                            _ => at + 1 == all.len(),
                        };
                        let variant = if primary { Variant::Primary } else { Variant::Secondary };
                        parts::button(ctx.canvas, ctx.font, t, area, Face::text(name), variant, over(area));
                        hit(area, Part::Press(*which), says);
                    }
                }
            }
        });
    }
    tool_rows::scroll_thumb(ctx, body, body_height, stands.scroll);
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
