//! The panel of a tool that makes many things at once, at the upper left of the viewport where the one of the brush is. A tool says
//! which lines it has, and hears which one was pressed.

use glam::Vec2;
use horizon_core::Rect;
use horizon_ui::Paint;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{State, height, space, text};

use super::super::{Hit, Region};
use super::{Chip, paint_panel, plates};

/// A part of the panel. The first number is the one its tool has given the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Part {
    Slide(u8),
    /// One of the names beside each other.
    Pick(u8, u8),
    Press(u8),
}

pub(super) enum Line {
    Title(&'static str),
    /// What it says and where it stands, from 0 to 1.
    Slide(u8, String, f32, &'static str),
    Pick(u8, &'static [&'static str], usize, &'static str),
    Switch(u8, &'static str, bool, &'static str),
    /// Something that isn't as somebody may expect it.
    Note(String),
    /// Beside each other. The last one is what the panel is there for.
    Buttons(Vec<(u8, String, &'static str)>),
}

const WIDE: f32 = 252.0;
const EDGE: f32 = 12.0;
const NOTE_LINE: f32 = 16.0;

/// Where the sliders were painted, by their numbers.
pub(super) type Tracks = Vec<(u8, Rect)>;

pub(super) fn paint(ctx: &mut Paint<'_>, below: Rect, lines: &[Line], pointer: Option<Vec2>, hits: &mut Vec<Region>) -> Tracks {
    let inside = WIDE - EDGE * 2.0;
    let notes = |said: &str| parts::wrap(ctx.font, said, text::SMALL, inside);
    let highs: Vec<f32> = lines
        .iter()
        .map(|line| match line {
            Line::Title(_) => height::HEAD,
            Line::Slide(..) => 40.0,
            Line::Pick(..) => height::BUTTON + space::INNER,
            Line::Switch(..) => height::BUTTON,
            Line::Note(said) => notes(said).len() as f32 * NOTE_LINE + space::INNER,
            Line::Buttons(_) => height::BUTTON + space::INNER * 2.0,
        })
        .collect();
    let panel = Rect::new(below.x + plates::AWAY, below.y, WIDE, highs.iter().sum::<f32>());
    let t = ctx.theme;
    paint_panel(ctx, panel, hits);
    let mut tracks = Tracks::new();
    let mut y = panel.y;
    for (line, high) in lines.iter().zip(highs) {
        let row = Rect::new(panel.x + EDGE, y, inside, high);
        y += high;
        let over = |area: Rect| State::over(pointer.is_some_and(|point| area.contains(point)));
        let mut hit = |area: Rect, part: Part, says: &str| hits.push(Region::new(area, Hit::View3D(Chip::Tool(part)), says.to_owned()));
        match line {
            Line::Title(name) => _ = parts::word(ctx.canvas, parts::bold(), row, name, text::NAME, t.ink()),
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
            Line::Switch(which, name, is_on, says) => {
                parts::word(ctx.canvas, ctx.font, row, name, text::SIDE, t.ink());
                parts::switch(ctx.canvas, t, row, Some(*is_on), over(row));
                hit(row, Part::Press(*which), says);
            }
            Line::Note(said) => {
                for (at, line) in parts::wrap(ctx.font, said, text::SMALL, inside).iter().enumerate() {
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
    tracks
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
