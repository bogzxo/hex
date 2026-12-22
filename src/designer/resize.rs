//! Dragging a component bigger by its edges, and what snaps on the way: the pure geometry of the designer's canvas
//! handles. Translates the C# designer's `UpdateCanvasHandles`, `ProjectResizedBounds`, `ComputeSnappedResizePoint`
//! and the smart-guide snap.
//!
//! Everything here is in layout units on a screen that has y going down (the preview's rectangles). The one place
//! where layout y goes up is `pos`, which [`pos_size_for`] writes.

use glam::Vec2;
use horizon_core::Rect;

/// How near an edge, in screen pixels, the pointer has hold of it: inside and out.
pub const GRIP_INSIDE: f32 = 7.0;
pub const GRIP_OUTSIDE: f32 = 5.0;
/// Side of the square handle that is drawn, in screen pixels.
pub const HANDLE_PX: f32 = 8.0;
/// Smallest a component is dragged down to.
pub const MIN_SIZE: f32 = 1.0;

/// Which edges a drag has hold of: the eight handles are the four edges and the four corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Grip {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Grip {
    pub const NONE: Self = Self { left: false, right: false, top: false, bottom: false };
    pub const LEFT: Self = Self { left: true, ..Self::NONE };
    pub const RIGHT: Self = Self { right: true, ..Self::NONE };
    pub const TOP: Self = Self { top: true, ..Self::NONE };
    pub const BOTTOM: Self = Self { bottom: true, ..Self::NONE };
    pub const TOP_LEFT: Self = Self { left: true, top: true, ..Self::NONE };
    pub const TOP_RIGHT: Self = Self { right: true, top: true, ..Self::NONE };
    pub const BOTTOM_LEFT: Self = Self { left: true, bottom: true, ..Self::NONE };
    pub const BOTTOM_RIGHT: Self = Self { right: true, bottom: true, ..Self::NONE };

    /// All eight, corners first so they win where they meet an edge.
    pub const ALL: [Self; 8] = [
        Self::TOP_LEFT,
        Self::TOP_RIGHT,
        Self::BOTTOM_LEFT,
        Self::BOTTOM_RIGHT,
        Self::TOP,
        Self::BOTTOM,
        Self::LEFT,
        Self::RIGHT,
    ];

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }

    pub fn horizontal(self) -> bool {
        self.left || self.right
    }

    pub fn vertical(self) -> bool {
        self.top || self.bottom
    }

    pub fn is_corner(self) -> bool {
        self.horizontal() && self.vertical()
    }

    /// Where its handle sits on a rectangle.
    pub fn point_on(self, rect: Rect) -> Vec2 {
        let x = if self.left {
            rect.x
        } else if self.right {
            rect.x + rect.width
        } else {
            rect.x + rect.width * 0.5
        };
        let y = if self.top {
            rect.y
        } else if self.bottom {
            rect.y + rect.height
        } else {
            rect.y + rect.height * 0.5
        };
        Vec2::new(x, y)
    }

    /// The same handle on the other side of the rectangle.
    pub fn opposite(self) -> Self {
        Self { left: self.right, right: self.left, top: self.bottom, bottom: self.top }
    }

    /// Whether the resize cursor of this handle points along a diagonal that runs from top left to bottom right.
    pub fn is_main_diagonal(self) -> bool {
        (self.left && self.top) || (self.right && self.bottom)
    }
}

/// The square handles of a rectangle on the screen.
pub fn handle_rects(rect: Rect) -> [(Grip, Rect); 8] {
    Grip::ALL.map(|grip| {
        let at = grip.point_on(rect);
        (grip, Rect::new(at.x - HANDLE_PX * 0.5, at.y - HANDLE_PX * 0.5, HANDLE_PX, HANDLE_PX))
    })
}

/// The handle the pointer has hold of: within [`GRIP_INSIDE`] inside and [`GRIP_OUTSIDE`] outside of an edge of the
/// rectangle (screen pixels), a corner where two edges are both near.
pub fn grip_at(rect: Rect, point: Vec2) -> Grip {
    let near = |value: f32, edge: f32, inward: f32| -> bool {
        // `inward` is +1 when inside is towards larger values
        let offset = (value - edge) * inward;
        offset >= -GRIP_OUTSIDE && offset <= GRIP_INSIDE
    };
    let within_x = point.x >= rect.x - GRIP_OUTSIDE && point.x <= rect.x + rect.width + GRIP_OUTSIDE;
    let within_y = point.y >= rect.y - GRIP_OUTSIDE && point.y <= rect.y + rect.height + GRIP_OUTSIDE;
    if !within_x || !within_y {
        return Grip::NONE;
    }
    // A rectangle too small for both its edges to be told apart is moved, not resized, from its middle
    let thin_x = rect.width < GRIP_INSIDE * 2.0;
    let thin_y = rect.height < GRIP_INSIDE * 2.0;
    let left = near(point.x, rect.x, 1.0) && !(thin_x && point.x > rect.x + rect.width * 0.5);
    let right = near(point.x, rect.x + rect.width, -1.0) && !left;
    let top = near(point.y, rect.y, 1.0) && !(thin_y && point.y > rect.y + rect.height * 0.5);
    let bottom = near(point.y, rect.y + rect.height, -1.0) && !top;
    Grip { left, right, top, bottom }
}

/// How a drag changes the size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Shift: keep the proportions.
    pub lock_aspect: bool,
    /// Alt: grow from the middle.
    pub from_center: bool,
}

/// The rectangle `start` becomes when `grip` is dragged by `delta` (layout units, y down).
pub fn resize_rect(start: Rect, grip: Grip, delta: Vec2, modifiers: Modifiers) -> Rect {
    if grip.is_none() {
        return start;
    }
    let mult = if modifiers.from_center { 2.0 } else { 1.0 };
    let mut width = start.width;
    let mut height = start.height;
    if grip.right {
        width += delta.x * mult;
    } else if grip.left {
        width -= delta.x * mult;
    }
    if grip.bottom {
        height += delta.y * mult;
    } else if grip.top {
        height -= delta.y * mult;
    }
    width = width.max(MIN_SIZE);
    height = height.max(MIN_SIZE);

    if modifiers.lock_aspect && start.width > 0.0 && start.height > 0.0 {
        let ratio = start.width / start.height;
        if grip.is_corner() {
            // The one the pointer pulled further wins
            let by_width = (width / start.width - 1.0).abs() >= (height / start.height - 1.0).abs();
            if by_width {
                height = (width / ratio).max(MIN_SIZE);
            } else {
                width = (height * ratio).max(MIN_SIZE);
            }
        } else if grip.horizontal() {
            height = (width / ratio).max(MIN_SIZE);
        } else {
            width = (height * ratio).max(MIN_SIZE);
        }
    }

    let center = Vec2::new(start.x + start.width * 0.5, start.y + start.height * 0.5);
    let x = if modifiers.from_center {
        center.x - width * 0.5
    } else if grip.left {
        start.x + start.width - width
    } else if grip.right {
        start.x
    } else {
        // Only the height was dragged: a locked aspect widens it around the middle
        center.x - width * 0.5
    };
    let y = if modifiers.from_center {
        center.y - height * 0.5
    } else if grip.top {
        start.y + start.height - height
    } else if grip.bottom {
        start.y
    } else {
        center.y - height * 0.5
    };
    Rect::new(x, y, width, height)
}

/// A value on tenths of a unit, so the code doesn't read 318.39996 for where the pointer happened to be.
pub fn tenths(value: f32) -> f32 {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

pub fn tenths_rect(rect: Rect) -> Rect {
    Rect::new(tenths(rect.x), tenths(rect.y), tenths(rect.width), tenths(rect.height))
}

/// A value on a grid: [`tenths`] when there is none.
pub fn on_grid(value: f32, grid: f32) -> f32 {
    if grid > 0.0 { (value / grid).round() * grid } else { tenths(value) }
}

/// A rectangle whose size lands on the grid, the edges that are not dragged staying where they are.
pub fn snap_size_to_grid(start: Rect, rect: Rect, grip: Grip, grid: f32, from_center: bool) -> Rect {
    if grid <= 0.0 {
        return rect;
    }
    let mut width = rect.width;
    let mut height = rect.height;
    if grip.horizontal() {
        width = (width / grid).round().max(1.0) * grid;
    }
    if grip.vertical() {
        height = (height / grid).round().max(1.0) * grid;
    }
    if width == rect.width && height == rect.height {
        return rect;
    }
    let center = Vec2::new(start.x + start.width * 0.5, start.y + start.height * 0.5);
    let x = if from_center || !grip.horizontal() {
        if from_center { center.x - width * 0.5 } else { rect.x }
    } else if grip.left {
        start.x + start.width - width
    } else {
        start.x
    };
    let y = if from_center || !grip.vertical() {
        if from_center { center.y - height * 0.5 } else { rect.y }
    } else if grip.top {
        start.y + start.height - height
    } else {
        start.y
    };
    Rect::new(x, y, width, height)
}

/* Smart guides */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// A vertical line, at an x.
    X,
    /// A horizontal line, at a y.
    Y,
}

/// A line the edge being dragged is snapped to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub axis: Axis,
    /// The x of a vertical guide, the y of a horizontal one.
    pub at: f32,
    /// Where along the line it is drawn, from and to.
    pub from: f32,
    pub to: f32,
}

/// What a snap came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    /// How far to move to land on the guide, per axis. Zero where nothing was near.
    pub delta: Vec2,
    pub snapped_x: bool,
    pub snapped_y: bool,
    pub guides: Vec<Guide>,
}

fn lines_x(rect: Rect) -> [f32; 3] {
    [rect.x, rect.x + rect.width * 0.5, rect.x + rect.width]
}

fn lines_y(rect: Rect) -> [f32; 3] {
    [rect.y, rect.y + rect.height * 0.5, rect.y + rect.height]
}

/// The smart-guide snap of the C# designer: which of the rectangle's edges (all three lines of a move; only the
/// dragged edges of a resize) are within `tolerance` of a line of the parent or of a sibling, and the nearest one on
/// each axis. A tie keeps the first.
pub fn smart_snap(rect: Rect, grip: Grip, parent: Option<Rect>, siblings: &[Rect], tolerance: f32) -> Snap {
    let moving = grip.is_none();
    // Which of the rectangle's lines take part: (index into lines_x / lines_y)
    let xs: Vec<usize> = if moving {
        vec![0, 1, 2]
    } else {
        let mut v = Vec::new();
        if grip.left {
            v.push(0);
        }
        if grip.right {
            v.push(2);
        }
        v
    };
    let ys: Vec<usize> = if moving {
        vec![0, 1, 2]
    } else {
        let mut v = Vec::new();
        if grip.top {
            v.push(0);
        }
        if grip.bottom {
            v.push(2);
        }
        v
    };

    let mut targets: Vec<Rect> = Vec::new();
    if let Some(parent) = parent {
        targets.push(parent);
    }
    targets.extend(siblings.iter().copied().filter(|sibling| sibling.width > 0.0 && sibling.height > 0.0));

    let mut best_x: Option<(f32, f32, Rect)> = None;
    let mut best_y: Option<(f32, f32, Rect)> = None;
    let mine_x = lines_x(rect);
    let mine_y = lines_y(rect);

    for (index, target) in targets.iter().enumerate() {
        let is_parent = index == 0 && parent.is_some();
        let target_x = lines_x(*target);
        let target_y = lines_y(*target);
        for &mine in &xs {
            for (other, &line) in target_x.iter().enumerate() {
                // A parent offers its edges and middle; a sibling its edges and middle too, edge to edge as well
                if is_parent && other == 1 && mine != 1 && !moving {
                    continue;
                }
                let d = line - mine_x[mine];
                if d.abs() <= tolerance && best_x.is_none_or(|(best, _, _)| d.abs() < best.abs()) {
                    best_x = Some((d, line, *target));
                }
            }
        }
        for &mine in &ys {
            for (other, &line) in target_y.iter().enumerate() {
                if is_parent && other == 1 && mine != 1 && !moving {
                    continue;
                }
                let d = line - mine_y[mine];
                if d.abs() <= tolerance && best_y.is_none_or(|(best, _, _)| d.abs() < best.abs()) {
                    best_y = Some((d, line, *target));
                }
            }
        }
    }

    let mut snap = Snap::default();
    if let Some((d, line, target)) = best_x {
        snap.delta.x = d;
        snap.snapped_x = true;
        let moved = Rect::new(rect.x + d, rect.y, rect.width, rect.height);
        snap.guides.push(Guide {
            axis: Axis::X,
            at: line,
            from: moved.y.min(target.y),
            to: (moved.y + moved.height).max(target.y + target.height),
        });
    }
    if let Some((d, line, target)) = best_y {
        snap.delta.y = d;
        snap.snapped_y = true;
        let moved = Rect::new(rect.x, rect.y + d, rect.width, rect.height);
        snap.guides.push(Guide {
            axis: Axis::Y,
            at: line,
            from: moved.x.min(target.x),
            to: (moved.x + moved.width).max(target.x + target.width),
        });
    }
    snap
}

/// The rectangle with the snap applied to the edges that were dragged.
pub fn apply_snap(rect: Rect, grip: Grip, snap: &Snap) -> Rect {
    if grip.is_none() {
        return Rect::new(rect.x + snap.delta.x, rect.y + snap.delta.y, rect.width, rect.height);
    }
    let mut left = rect.x;
    let mut right = rect.x + rect.width;
    let mut top = rect.y;
    let mut bottom = rect.y + rect.height;
    if snap.snapped_x {
        if grip.left {
            left += snap.delta.x;
        }
        if grip.right {
            right += snap.delta.x;
        }
    }
    if snap.snapped_y {
        if grip.top {
            top += snap.delta.y;
        }
        if grip.bottom {
            bottom += snap.delta.y;
        }
    }
    Rect::new(left, top, (right - left).max(MIN_SIZE), (bottom - top).max(MIN_SIZE))
}

/* What the numbers of a component become */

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

/// The size a drag reads out as in the inspector: `W × H`, and how far it moved.
pub fn readout(rect: Rect) -> String {
    format!("{} \u{00d7} {}", trim(rect.width), trim(rect.height))
}

fn trim(value: f32) -> String {
    let written = format!("{:.1}", tenths(value));
    written.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn corners_win_over_edges() {
        let r = rect(100.0, 100.0, 200.0, 100.0);
        assert_eq!(grip_at(r, Vec2::new(101.0, 101.0)), Grip::TOP_LEFT);
        assert_eq!(grip_at(r, Vec2::new(300.0, 200.0)), Grip::BOTTOM_RIGHT);
        assert_eq!(grip_at(r, Vec2::new(200.0, 98.0)), Grip::TOP);
        assert_eq!(grip_at(r, Vec2::new(200.0, 150.0)), Grip::NONE);
        assert_eq!(grip_at(r, Vec2::new(10.0, 10.0)), Grip::NONE);
    }

    #[test]
    fn dragging_the_right_edge_keeps_the_left_where_it_is() {
        let start = rect(10.0, 10.0, 100.0, 50.0);
        let out = resize_rect(start, Grip::RIGHT, Vec2::new(20.0, 99.0), Modifiers::default());
        assert_eq!(out, rect(10.0, 10.0, 120.0, 50.0));
        let out = resize_rect(start, Grip::TOP_LEFT, Vec2::new(-10.0, -10.0), Modifiers::default());
        assert_eq!(out, rect(0.0, 0.0, 110.0, 60.0));
    }

    #[test]
    fn from_center_grows_both_ways_and_aspect_holds() {
        let start = rect(0.0, 0.0, 100.0, 50.0);
        let out = resize_rect(start, Grip::RIGHT, Vec2::new(10.0, 0.0), Modifiers { from_center: true, lock_aspect: false });
        assert_eq!(out, rect(-10.0, 0.0, 120.0, 50.0));
        let out = resize_rect(start, Grip::RIGHT, Vec2::new(100.0, 0.0), Modifiers { from_center: false, lock_aspect: true });
        assert_eq!((out.width, out.height), (200.0, 100.0));
        assert_eq!(out.y, -25.0);
    }

    #[test]
    fn never_smaller_than_one() {
        let out = resize_rect(rect(0.0, 0.0, 10.0, 10.0), Grip::RIGHT, Vec2::new(-50.0, 0.0), Modifiers::default());
        assert_eq!(out.width, MIN_SIZE);
    }

    #[test]
    fn edges_snap_to_a_sibling_within_tolerance() {
        let dragged = rect(0.0, 0.0, 99.0, 50.0);
        let sibling = rect(200.0, 0.0, 100.0, 50.0);
        let near = rect(0.0, 0.0, 198.5, 50.0);
        let snap = smart_snap(near, Grip::RIGHT, None, &[sibling], 3.0);
        assert!(snap.snapped_x);
        assert!((snap.delta.x - 1.5).abs() < 0.001);
        assert_eq!(snap.guides.len(), 1);
        let snapped = apply_snap(near, Grip::RIGHT, &snap);
        assert!((snapped.width - 200.0).abs() < 0.001);
        let far = smart_snap(dragged, Grip::RIGHT, None, &[sibling], 3.0);
        assert!(!far.snapped_x);
    }

    #[test]
    fn a_move_snaps_its_middle_to_the_parent_middle() {
        let parent = rect(0.0, 0.0, 400.0, 300.0);
        let moving = rect(148.0, 100.0, 100.0, 50.0);
        let snap = smart_snap(moving, Grip::NONE, Some(parent), &[], 3.0);
        assert!(snap.snapped_x);
        assert_eq!(snap.delta.x, 2.0);
    }

    #[test]
    fn numbers_go_back_through_anchor_and_pivot() {
        let placement = Placement { anchor: (0.5, 0.5), pivot: (0.5, 0.5), content: rect(0.0, 0.0, 1600.0, 900.0), ordered: false };
        // A 200 x 100 component whose middle is 10 right and 20 above the middle of the screen
        let on = rect(800.0 + 10.0 - 100.0, 450.0 - 20.0 - 50.0, 200.0, 100.0);
        let (pos, size) = pos_size_for(on, &placement);
        assert_eq!(pos, Some((10.0, 20.0)));
        assert_eq!(size, (200.0, 100.0));
        let ordered = Placement { ordered: true, ..placement };
        assert_eq!(pos_size_for(on, &ordered).0, None);
    }

    #[test]
    fn readout_trims_zeros() {
        assert_eq!(readout(rect(0.0, 0.0, 120.0, 40.5)), "120 \u{00d7} 40.5");
    }
}
