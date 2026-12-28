//! Arranging components: aligning and distributing a selection, the screens a layout is designed for, the nearest
//! of the nine anchors to a point, and the contrast of a text colour on its background (WCAG).
//!
//! Everything here is a function of numbers, so the view and its tests use the same ones. Rectangles are in layout
//! units on the screen, y down, as the preview has them.

use glam::Vec2;
use horizon_core::Rect;

/// Which side or middle the components of a selection line up on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Top,
    Bottom,
    /// Their middles on one vertical line.
    CenterAcross,
    /// Their middles on one horizontal line.
    CenterDown,
}

/// Along which way the gaps between the components of a selection are made equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spread {
    Across,
    Down,
}

impl Align {
    /// Its name in a menu.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::CenterAcross => "Horizontal Centers",
            Self::CenterDown => "Vertical Centers",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "align left",
            Self::Right => "align right",
            Self::Top => "align top",
            Self::Bottom => "align bottom",
            Self::CenterAcross => "align horizontal centers",
            Self::CenterDown => "align vertical centers",
        }
    }
}

impl Spread {
    /// Its name in a menu.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Across => "Distribute Horizontally",
            Self::Down => "Distribute Vertically",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Across => "distribute horizontally",
            Self::Down => "distribute vertically",
        }
    }
}

/// The smallest rectangle that holds all of them.
pub fn bounds(rects: &[Rect]) -> Option<Rect> {
    let first = rects.first()?;
    let (mut left, mut top, mut right, mut bottom) = (first.x, first.y, first.x + first.width, first.y + first.height);
    for rect in &rects[1..] {
        left = left.min(rect.x);
        top = top.min(rect.y);
        right = right.max(rect.x + rect.width);
        bottom = bottom.max(rect.y + rect.height);
    }
    Some(Rect::new(left, top, right - left, bottom - top))
}

/// How far each rectangle moves to line up with the edge or middle of all of them together. One for each, in order.
pub fn align(rects: &[Rect], how: Align) -> Vec<Vec2> {
    let Some(all) = bounds(rects) else {
        return Vec::new();
    };
    rects
        .iter()
        .map(|rect| match how {
            Align::Left => Vec2::new(all.x - rect.x, 0.0),
            Align::Right => Vec2::new(all.x + all.width - (rect.x + rect.width), 0.0),
            Align::Top => Vec2::new(0.0, all.y - rect.y),
            Align::Bottom => Vec2::new(0.0, all.y + all.height - (rect.y + rect.height)),
            Align::CenterAcross => Vec2::new(all.x + all.width * 0.5 - (rect.x + rect.width * 0.5), 0.0),
            Align::CenterDown => Vec2::new(0.0, all.y + all.height * 0.5 - (rect.y + rect.height * 0.5)),
        })
        .collect()
}

/// How far each rectangle moves to make the gaps between them equal, the first and the last staying where they are.
/// Takes three or more; with fewer there is nothing to spread and nothing moves.
pub fn distribute(rects: &[Rect], how: Spread) -> Vec<Vec2> {
    let mut moves = vec![Vec2::ZERO; rects.len()];
    if rects.len() < 3 {
        return moves;
    }
    let start = |rect: &Rect| match how {
        Spread::Across => rect.x,
        Spread::Down => rect.y,
    };
    let size = |rect: &Rect| match how {
        Spread::Across => rect.width,
        Spread::Down => rect.height,
    };
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by(|a, b| start(&rects[*a]).total_cmp(&start(&rects[*b])));
    let first = &rects[order[0]];
    let last = &rects[order[order.len() - 1]];
    let span = start(last) + size(last) - start(first);
    let sizes: f32 = order.iter().map(|index| size(&rects[*index])).sum();
    let gap = (span - sizes) / (order.len() - 1) as f32;
    let mut at = start(first) + size(first) + gap;
    for index in &order[1..order.len() - 1] {
        let rect = &rects[*index];
        let delta = at - start(rect);
        moves[*index] = match how {
            Spread::Across => Vec2::new(delta, 0.0),
            Spread::Down => Vec2::new(0.0, delta),
        };
        at += size(rect) + gap;
    }
    moves
}

/// The screens a layout is commonly designed for: a name and the size in layout units.
pub const SCREEN_PRESETS: &[(&str, (f32, f32))] = &[
    ("Desktop 1280 \u{00d7} 720", (1280.0, 720.0)),
    ("Desktop 1920 \u{00d7} 1080", (1920.0, 1080.0)),
    ("Desktop 2560 \u{00d7} 1440", (2560.0, 1440.0)),
    ("Laptop 1366 \u{00d7} 768", (1366.0, 768.0)),
    ("Small 800 \u{00d7} 600", (800.0, 600.0)),
    ("Tablet 820 \u{00d7} 1180", (820.0, 1180.0)),
    ("Tablet landscape 1180 \u{00d7} 820", (1180.0, 820.0)),
    ("Phone 390 \u{00d7} 844", (390.0, 844.0)),
    ("Phone landscape 844 \u{00d7} 390", (844.0, 390.0)),
];

/// The name of the preset a size is, if it is one.
pub fn preset_named(size: (f32, f32)) -> Option<&'static str> {
    SCREEN_PRESETS.iter().find(|(_, preset)| *preset == size).map(|(name, _)| *name)
}

/// The anchor word of the nine whose point is nearest to a place of a rectangle, as a share of it across and down.
pub fn nearest_ninth(across: f32, down: f32) -> &'static str {
    let column = if across < 1.0 / 3.0 { 0 } else if across > 2.0 / 3.0 { 2 } else { 1 };
    let row = if down < 1.0 / 3.0 { 0 } else if down > 2.0 / 3.0 { 2 } else { 1 };
    match (column, row) {
        (0, 0) => "top_left",
        (1, 0) => "top",
        (2, 0) => "top_right",
        (0, 1) => "left",
        (1, 1) => "center",
        (2, 1) => "right",
        (0, 2) => "bottom_left",
        (1, 2) => "bottom",
        _ => "bottom_right",
    }
}

/* Contrast */

fn linear(component: f32) -> f32 {
    let c = component.clamp(0.0, 1.0);
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// The relative luminance of a colour (components 0 to 1), as WCAG defines it.
pub fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
}

/// A colour with alpha over an opaque one.
pub fn over(top: [f32; 4], below: [f32; 3]) -> [f32; 3] {
    let a = top[3].clamp(0.0, 1.0);
    [
        top[0] * a + below[0] * (1.0 - a),
        top[1] * a + below[1] * (1.0 - a),
        top[2] * a + below[2] * (1.0 - a),
    ]
}

/// The contrast ratio of a text colour on a background, 1 to 21. A text colour with alpha is taken over the background.
pub fn contrast_ratio(text: [f32; 4], background: [f32; 3]) -> f32 {
    let text = over(text, background);
    let (a, b) = (luminance(text), luminance(background));
    let (light, dark) = if a > b { (a, b) } else { (b, a) };
    (light + 0.05) / (dark + 0.05)
}

/// How a contrast ratio does against WCAG 2.2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wcag {
    Fails,
    Aa,
    Aaa,
}

/// Grades a ratio. Large text (18 points, or 14 bold) needs less.
pub fn wcag(ratio: f32, large_text: bool) -> Wcag {
    let (aa, aaa) = if large_text { (3.0, 4.5) } else { (4.5, 7.0) };
    if ratio >= aaa {
        Wcag::Aaa
    } else if ratio >= aa {
        Wcag::Aa
    } else {
        Wcag::Fails
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn aligning_left_lines_up_on_the_leftmost() {
        let rects = [rect(10.0, 0.0, 20.0, 10.0), rect(50.0, 5.0, 10.0, 10.0)];
        assert_eq!(align(&rects, Align::Left), vec![Vec2::ZERO, Vec2::new(-40.0, 0.0)]);
        assert_eq!(align(&rects, Align::Right), vec![Vec2::new(30.0, 0.0), Vec2::ZERO]);
    }

    #[test]
    fn centers_line_up_on_the_middle_of_all_of_them() {
        let rects = [rect(0.0, 0.0, 10.0, 10.0), rect(30.0, 0.0, 10.0, 10.0)];
        // The middle of both is x 20
        assert_eq!(align(&rects, Align::CenterAcross), vec![Vec2::new(15.0, 0.0), Vec2::new(-15.0, 0.0)]);
    }

    #[test]
    fn distributing_makes_the_gaps_equal_and_keeps_the_ends() {
        let rects = [rect(0.0, 0.0, 10.0, 10.0), rect(12.0, 0.0, 10.0, 10.0), rect(90.0, 0.0, 10.0, 10.0)];
        // 100 across, 30 of it components: two gaps of 35
        let moves = distribute(&rects, Spread::Across);
        assert_eq!(moves[0], Vec2::ZERO);
        assert_eq!(moves[2], Vec2::ZERO);
        assert_eq!(moves[1], Vec2::new(33.0, 0.0));
    }

    #[test]
    fn two_components_are_not_spread() {
        let rects = [rect(0.0, 0.0, 10.0, 10.0), rect(50.0, 0.0, 10.0, 10.0)];
        assert_eq!(distribute(&rects, Spread::Across), vec![Vec2::ZERO; 2]);
    }

    #[test]
    fn the_ninth_is_by_thirds() {
        assert_eq!(nearest_ninth(0.1, 0.1), "top_left");
        assert_eq!(nearest_ninth(0.5, 0.5), "center");
        assert_eq!(nearest_ninth(0.9, 0.5), "right");
        assert_eq!(nearest_ninth(0.5, 0.95), "bottom");
    }

    #[test]
    fn black_on_white_is_21() {
        let ratio = contrast_ratio([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0]);
        assert!((ratio - 21.0).abs() < 0.01);
        assert_eq!(wcag(ratio, false), Wcag::Aaa);
        assert_eq!(wcag(3.2, false), Wcag::Fails);
        assert_eq!(wcag(3.2, true), Wcag::Aa);
    }

    #[test]
    fn a_transparent_text_colour_is_taken_over_the_background() {
        let ratio = contrast_ratio([0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        assert!((ratio - 1.0).abs() < 0.001);
    }

    #[test]
    fn presets_are_found_by_size() {
        assert_eq!(preset_named((1280.0, 720.0)), Some("Desktop 1280 \u{00d7} 720"));
        assert_eq!(preset_named((3.0, 4.0)), None);
    }
}
