//! The `pos` and the `size` that put a component where somebody dragged it.
//!
//! A place is in units of the layout on a screen with y down. Only the `pos` of a layout has y up.

use horizon_core::Rect;

/// A value on tenths of a unit, so the code doesn't read 318.39996 for where the pointer happened to be.
pub fn tenths(value: f32) -> f32 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Where a component sits in the one it is inside of, for writing `pos` and `size` back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// As a share of the parent's content, across and down. `(0.5, 0.5)` is the middle.
    pub anchor: (f32, f32),
    pub pivot: (f32, f32),
    /// The parent's content: its rectangle inside of its padding.
    pub content: Rect,
    /// A stack, a grid or a scroll puts what is in it where it goes: `pos` is not written.
    pub ordered: bool,
}

/// The `pos` (y up, as the layout writes it) and the `size` that put a component on `rect`. `pos` is `None` when the
/// parent places it.
pub fn pos_size_for(rect: Rect, placement: &Placement) -> (Option<(f32, f32)>, (f32, f32)) {
    let size = (tenths(rect.width), tenths(rect.height));
    if placement.ordered {
        return (None, size);
    }
    let content = placement.content;
    let x = rect.x - content.x - placement.anchor.0 * content.width + placement.pivot.0 * rect.width;
    let y = rect.y - content.y - placement.anchor.1 * content.height + placement.pivot.1 * rect.height;
    (Some((tenths(x), tenths(-y))), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_back_through_anchor_and_pivot() {
        let placement = Placement { anchor: (0.5, 0.5), pivot: (0.5, 0.5), content: Rect::new(0.0, 0.0, 1600.0, 900.0), ordered: false };
        // A 200 x 100 component whose middle is 10 right and 20 above the middle of the screen
        let on = Rect::new(800.0 + 10.0 - 100.0, 450.0 - 20.0 - 50.0, 200.0, 100.0);
        let (pos, size) = pos_size_for(on, &placement);
        assert_eq!(pos, Some((10.0, 20.0)));
        assert_eq!(size, (200.0, 100.0));
        let ordered = Placement { ordered: true, ..placement };
        assert_eq!(pos_size_for(on, &ordered).0, None);
    }
}
