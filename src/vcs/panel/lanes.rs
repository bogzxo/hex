//! The lines of the history beside its commits: which branch a commit is on, where it began and where it was merged.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::Theme;
use horizon_ui::look::{Family, Ink, line, space};
use horizon_ui::theme::Tone;

use crate::vcs::graph::{GitGraphRow, max_lanes};

/// From one lane to the next.
const STEP: f32 = 14.0;
/// More lanes than this would leave the subjects no room. The others end at the edge.
const MOST: usize = 5;
const POINT: f32 = 4.0;
/// The commit that is checked out has a larger one.
const HEAD: f32 = 5.5;
const BEND_STEPS: usize = 14;

/// The color of a line. Neighbors are never alike.
pub(super) const fn ink(index: usize) -> Ink {
    const INKS: [Ink; 6] = [
        Ink::Tone(Tone::Info),
        Ink::Kind(Family::Script),
        Ink::Kind(Family::Motion),
        Ink::Kind(Family::Material),
        Ink::Kind(Family::Sound),
        Ink::Kind(Family::Scene),
    ];
    INKS[index % INKS.len()]
}

/// The room that the lines take at the left of the subjects.
pub(super) fn width(rows: &[GitGraphRow]) -> f32 {
    max_lanes(rows).clamp(1, MOST) as f32 * STEP + space::NEAR
}

fn x_of(place: Rect, lane: usize) -> f32 {
    place.x + space::INNER + space::NEAR + lane as f32 * STEP
}

/// Paints the lines of the commits in sight over their list. `places` are those commits with the places of their lines, from the
/// top down, and `ground` is what lies behind them.
pub(super) fn paint(canvas: &mut Canvas, theme: &Theme, rows: &[GitGraphRow], places: &[(usize, Rect)], ground: Color) {
    let Some(&(first, top)) = places.first() else { return };
    let area = Rect::new(top.x, top.y, space::INNER + width(rows), places.last().map_or(0.0, |(_, last)| last.bottom()) - top.y);
    canvas.clipped(area, |canvas| {
        // What comes from the commit above the first one ends in the first one.
        let above = first.checked_sub(1).map(|at| (at, top.translate(Vec2::new(0.0, -top.height))));
        for (at, place) in above.iter().chain(places).copied() {
            let Some(row) = rows.get(at) else { continue };
            let from = place.center().y;
            let to = from + place.height;
            for &(lane, color) in &row.pass_through_lanes {
                bend(canvas, x_of(place, lane), x_of(place, lane), [from, to], theme.ink_by(ink(color)));
            }
            for edge in &row.outgoing_edges {
                bend(canvas, x_of(place, edge.from_lane), x_of(place, edge.to_lane), [from, to], theme.ink_by(ink(edge.color_index)));
            }
        }
        for &(at, place) in places {
            let Some(row) = rows.get(at) else { continue };
            let color = theme.ink_by(ink(row.color_index));
            let center = Vec2::new(x_of(place, row.lane), place.center().y);
            let radius = if row.commit.is_head { HEAD } else { POINT };
            canvas.circle(center, radius, color);
            // A merge is a ring.
            if row.commit.parents.len() > 1 {
                canvas.circle(center, radius - line::MARK, ground);
            }
        }
    });
}

/// A line from the middle of a row to the middle of the next one, which leaves and arrives straight.
fn bend(canvas: &mut Canvas, from: f32, to: f32, [top, bottom]: [f32; 2], color: Color) {
    let (start, end) = (Vec2::new(from, top), Vec2::new(to, bottom));
    if from == to {
        canvas.line(start, end, line::MARK, color);
        return;
    }
    let bow = Vec2::new(0.0, (bottom - top) * 0.55);
    let points: Vec<Vec2> = (0..=BEND_STEPS)
        .map(|step| {
            let t = step as f32 / BEND_STEPS as f32;
            let u = 1.0 - t;
            u * u * u * start + 3.0 * u * u * t * (start + bow) + 3.0 * u * t * t * (end - bow) + t * t * t * end
        })
        .collect();
    canvas.polyline(&points, line::MARK, color);
}

#[cfg(test)]
mod tests {
    use horizon_ui::theme::contrast_ratio;

    use super::*;

    /// What a line needs to be seen, by the rules for what is drawn and not read.
    const SEEN: f32 = 3.0;

    #[test]
    fn the_lines_are_seen_in_every_theme() {
        for (key, _) in crate::theme::AVAILABLE_THEMES {
            let theme = crate::theme::Theme::by_name(key).expect("a shipped theme loads");
            let ui = theme.ui_theme();
            for index in 0..6 {
                let ratio = contrast_ratio(ui.ink_by(ink(index)).with_alpha(1.0), ui.panel().with_alpha(1.0));
                assert!(ratio >= SEEN, "{key}, line {index}: {ratio:.2}:1");
            }
        }
    }
}
