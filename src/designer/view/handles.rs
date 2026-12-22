//! Moving and resizing on the design surface: the eight handles of the selected component, the smart guides and the
//! grid it snaps to, the live size read-out, and the marquee that selects what it covers.
//!
//! A drag shows where the component would be (the preview itself is not rebuilt for each step) and writes `pos` and
//! `size` once, when the pointer is let go, as one change: through the HIDL server when it can take it, by the local
//! rewrite when it can't. A `pos` or `size` that is code is never overwritten: the drag doesn't start and the status
//! line says why.

use super::*;
use crate::designer::arrange::{self, Align, Spread};
use crate::designer::resize::{self, Axis, Grip, Guide, Placement};

/// How near, on the screen, a line has to be for the drag to take hold of it.
const SNAP_PX: f32 = 3.0;
/// The grid a click of the grid button turns on, in layout units.
pub(super) const DEFAULT_GRID: f32 = 8.0;

const GUIDE: Color = Color {
    r: 1.0,
    g: 0.25,
    b: 0.62,
    a: 0.95,
};

/// One drag of a component: a move (`grip` is [`Grip::NONE`]) or a resize.
#[derive(Clone, Debug)]
pub(super) struct FrameDrag {
    pub name: String,
    pub grip: Grip,
    /// Where the component was, in layout units on the screen, y down.
    pub start: Rect,
    /// Its `pos` as the layout writes it (y up) when the drag started.
    pub start_pos: (f32, f32),
    /// Where its parent places it, to write `pos` back from a resize.
    pub placement: Placement,
    /// What the guides are of: the parent's rectangle and the siblings'.
    pub parent: Option<Rect>,
    pub siblings: Vec<Rect>,
    /// Where the pointer was on the surface when it went down.
    pub from: Vec2,
    pub started: bool,
    /// Where the component is now.
    pub now: Rect,
    pub guides: Vec<Guide>,
}

/// A drag over empty space that selects what it covers.
#[derive(Clone, Copy, Debug)]
pub(super) struct Marquee {
    pub from: Vec2,
    pub now: Vec2,
    pub additive: bool,
    pub started: bool,
}

impl FrameDrag {
    /// The read-out a drag shows: the size, and for a move where it is.
    pub(super) fn readout(&self) -> String {
        let size = resize::readout(self.now);
        if self.grip.is_none() {
            let (x, y) = self.position();
            format!("{size}   at {}, {}", resize::tenths(x), resize::tenths(y))
        } else {
            size
        }
    }

    /// The `pos` the layout would write for a move: where it started, moved by how far the rectangle went (y up).
    fn position(&self) -> (f32, f32) {
        (
            self.start_pos.0 + (self.now.x - self.start.x),
            self.start_pos.1 - (self.now.y - self.start.y),
        )
    }
}

/// A pair of numbers written the way the property writes its pair already: whole numbers stay whole.
pub(super) fn pair_value(
    existing: Option<&WireValue>,
    a: f32,
    b: f32,
    prefer_size: bool,
) -> WireValue {
    let (a, b) = (f64::from(resize::tenths(a)), f64::from(resize::tenths(b)));
    if a.fract() == 0.0 && b.fract() == 0.0 {
        inspector::pair_like(existing, (a, b), prefer_size)
    } else {
        WireValue::Tuple(vec![WireValue::Float(a), WireValue::Float(b)])
    }
}

impl DesignerView {
    pub fn set_grid(&mut self, grid: Option<f32>) {
        self.grid = grid.filter(|grid| grid.is_finite() && *grid >= 1.0);
    }

    pub fn grid(&self) -> Option<f32> {
        self.grid
    }

    pub fn toggle_grid(&mut self) {
        self.grid = if self.grid.is_some() {
            None
        } else {
            Some(DEFAULT_GRID)
        };
    }

    pub fn set_smart_guides(&mut self, on: bool) {
        self.smart_guides = on;
    }

    pub fn smart_guides(&self) -> bool {
        self.smart_guides
    }

    pub fn toggle_smart_guides(&mut self) {
        self.smart_guides = !self.smart_guides;
    }

    /// The component whose handles are shown: the only one selected.
    pub(super) fn handled(&self) -> Option<String> {
        match self.session.selection() {
            [only] if self.session.is_layout() && self.session.shape().find(only).is_some() => {
                Some(only.clone())
            }
            _ => None,
        }
    }

    /// The handle under a point of the surface, for the one component that has handles.
    pub(super) fn grip_under(&self, surface: Rect, point: Vec2) -> Grip {
        let Some(name) = self.handled() else {
            return Grip::NONE;
        };
        let Some(rect) = self.rect_of(&name) else {
            return Grip::NONE;
        };
        let design = self.cache.borrow().design;
        let (origin, zoom) = self.transform(surface, design);
        resize::grip_at(to_screen(rect, origin, zoom), point)
    }

    fn literal_is_code(&self, name: &str, key: &str) -> bool {
        self.session
            .literal(name, key)
            .is_some_and(|literal| literal.is_code())
    }

    /// Starts moving or resizing a component, or says why not.
    pub(super) fn begin_frame(&mut self, name: &str, grip: Grip, from: Vec2) -> bool {
        let Some(start) = self.rect_of(name) else {
            return false;
        };
        let design = {
            let design = self.cache.borrow().design;
            if design.0 >= 1.0 {
                design
            } else {
                USUAL_DESIGN
            }
        };
        let parent_name = self
            .session
            .shape()
            .find(name)
            .and_then(|part| part.parent().map(str::to_owned));
        let parent_rect = parent_name
            .as_deref()
            .and_then(|parent| self.rect_of(parent));
        let Some(placement) =
            preview::placement_of(self.session.shape(), name, parent_rect, design)
        else {
            return false;
        };

        if grip.is_none() {
            if self.literal_is_code(name, "pos") {
                self.say(
                    &format!("{name}'s pos is code. Change it in the code to move it."),
                    false,
                );
                return false;
            }
            if placement.ordered {
                self.say(&format!("{name} is placed by what it is inside of. Drag it in the hierarchy to put it elsewhere."), false);
                return false;
            }
        } else {
            // A resize writes the place too, unless the parent decides it
            let written: &[&str] = if placement.ordered {
                &["size"]
            } else {
                &["size", "pos", "anchor", "pivot"]
            };
            for key in written.iter().copied().chain(
                ["anchor", "pivot"]
                    .into_iter()
                    .filter(|_| placement.ordered),
            ) {
                if self.literal_is_code(name, key) {
                    self.say(
                        &format!("{name}'s {key} is code. Change it in the code to resize it."),
                        false,
                    );
                    return false;
                }
            }
            if !self
                .session
                .shape()
                .find(name)
                .is_some_and(|part| crate::designer::catalog::accepts(&part.kind, "size"))
            {
                self.say(&format!("{name} has no size to change."), false);
                return false;
            }
        }
        // A resize of something a stack places has no `pos` to speak of
        let start_pos = self.position_of(name).unwrap_or((0.0, 0.0));

        let shape = self.session.shape();
        let siblings: Vec<Rect> = shape
            .children_of(parent_name.as_deref())
            .filter(|part| part.name != name)
            .filter_map(|part| self.rect_of(&part.name))
            .collect();
        let screen = Rect::new(0.0, 0.0, design.0, design.1);
        let guide_parent = parent_rect.or(Some(screen));
        self.drag = Some(Drag::Frame(Box::new(FrameDrag {
            name: name.to_owned(),
            grip,
            start,
            start_pos,
            placement,
            parent: guide_parent,
            siblings,
            from,
            started: false,
            now: start,
            guides: Vec::new(),
        })));
        true
    }

    /// Follows the pointer: where the rectangle is now, snapped.
    pub(super) fn drag_frame(
        &mut self,
        mut drag: FrameDrag,
        point: Vec2,
        surface: Rect,
        held: Held,
    ) {
        if !drag.started {
            if (point - drag.from).length() < DRAG_START {
                self.drag = Some(Drag::Frame(Box::new(drag)));
                return;
            }
            drag.started = true;
        }
        let design = {
            let design = self.cache.borrow().design;
            if design.0 >= 1.0 {
                design
            } else {
                USUAL_DESIGN
            }
        };
        let zoom = self.effective_zoom(surface, design);
        let mut delta = (point - drag.from) / zoom;
        let mut rect;
        if drag.grip.is_none() {
            if held.shift {
                // Shift keeps to one axis
                if delta.x.abs() >= delta.y.abs() {
                    delta.y = 0.0;
                } else {
                    delta.x = 0.0;
                }
            }
            rect = Rect::new(
                drag.start.x + delta.x,
                drag.start.y + delta.y,
                drag.start.width,
                drag.start.height,
            );
        } else {
            rect = resize::resize_rect(
                drag.start,
                drag.grip,
                delta,
                resize::Modifiers {
                    lock_aspect: held.shift,
                    from_center: held.alt,
                },
            );
        }

        let mut guides = Vec::new();
        let mut snapped = (false, false);
        // Control lets go of every snap
        if self.smart_guides && !held.control {
            let snap =
                resize::smart_snap(rect, drag.grip, drag.parent, &drag.siblings, SNAP_PX / zoom);
            rect = resize::apply_snap(rect, drag.grip, &snap);
            snapped = (snap.snapped_x, snap.snapped_y);
            guides = snap.guides;
        }
        if let Some(grid) = self.grid.filter(|_| !held.control) {
            if drag.grip.is_none() {
                if !snapped.0 {
                    rect.x = drag.start.x + resize::on_grid(rect.x - drag.start.x, grid);
                }
                if !snapped.1 {
                    rect.y = drag.start.y + resize::on_grid(rect.y - drag.start.y, grid);
                }
            } else {
                rect = resize::snap_size_to_grid(drag.start, rect, drag.grip, grid, held.alt);
            }
        }
        drag.now = resize::tenths_rect(rect);
        drag.guides = guides;
        self.drag = Some(Drag::Frame(Box::new(drag)));
    }

    /// Writes where the component was left, as one change.
    pub(super) fn finish_frame(&mut self, drag: FrameDrag) {
        if !drag.started || drag.now == drag.start {
            return;
        }
        // A move of one of several selected components moves them all by the same step, as one change
        if drag.grip.is_none() {
            let selected = self.session.selection().to_vec();
            if selected.len() > 1 && selected.contains(&drag.name) {
                let outer: Vec<String> = selected
                    .iter()
                    .filter(|name| {
                        !selected.iter().any(|other| {
                            other != *name && self.session.shape().is_inside(name, other)
                        })
                    })
                    .cloned()
                    .collect();
                let step = Vec2::new(drag.now.x - drag.start.x, drag.now.y - drag.start.y);
                let steps = vec![step; outer.len()];
                self.move_each(&outer, &steps, "move selection");
                return;
            }
        }
        let name = drag.name.clone();
        let typed = |key: &str| self.current_typed(&name, key).cloned();
        let mut values: Vec<(String, WireValue)> = Vec::new();
        let label;
        if drag.grip.is_none() {
            let (x, y) = drag.position();
            values.push((
                "pos".to_owned(),
                pair_value(typed("pos").as_ref(), x, y, false),
            ));
            label = format!("move {name}");
        } else {
            let (pos, size) = resize::pos_size_for(drag.now, &drag.placement);
            if (size.0, size.1)
                != (
                    resize::tenths(drag.start.width),
                    resize::tenths(drag.start.height),
                )
            {
                values.push((
                    "size".to_owned(),
                    pair_value(typed("size").as_ref(), size.0, size.1, true),
                ));
            }
            if let Some((x, y)) = pos {
                if (x, y) != (drag.start_pos.0, drag.start_pos.1) {
                    values.push((
                        "pos".to_owned(),
                        pair_value(typed("pos").as_ref(), x, y, false),
                    ));
                }
            }
            label = format!("resize {name}");
        }
        if values.is_empty() {
            return;
        }
        self.change(Change::SetMany {
            owner: name,
            values,
            label,
        });
    }

    /// The rectangle a component is shown at: where a drag has it while it is being dragged.
    pub(super) fn dragged_rect(&self, name: &str) -> Option<Rect> {
        match &self.drag {
            Some(Drag::Frame(drag)) if drag.started && drag.name == name => Some(drag.now),
            _ => None,
        }
    }

    /// How far a drag has moved a component's top left, so what is inside of it moves too.
    pub(super) fn dragged_offset(&self, name: &str) -> Option<Vec2> {
        match &self.drag {
            Some(Drag::Frame(drag)) if drag.started && drag.start != drag.now => {
                let inside = drag.name != name && self.session.shape().is_inside(name, &drag.name);
                // The rest of a selection moves with the one dragged
                let along = drag.grip.is_none()
                    && drag.name != name
                    && self.session.is_selected(name)
                    && self.session.is_selected(&drag.name);
                (inside || along)
                    .then(|| Vec2::new(drag.now.x - drag.start.x, drag.now.y - drag.start.y))
            }
            _ => None,
        }
    }

    /* Arranging a selection */

    /// Lines up the selected components on an edge or a middle.
    pub fn align_selection(&mut self, how: Align) {
        let Some((names, rects)) = self.arrangeable(2) else {
            return;
        };
        let moves = arrange::align(&rects, how);
        self.move_each(&names, &moves, how.label());
    }

    /// Makes the gaps between the selected components equal.
    pub fn distribute_selection(&mut self, how: Spread) {
        let Some((names, rects)) = self.arrangeable(3) else {
            return;
        };
        let moves = arrange::distribute(&rects, how);
        self.move_each(&names, &moves, how.label());
    }

    /// The selected components and where they are, when there are enough of them to arrange.
    fn arrangeable(&mut self, least: usize) -> Option<(Vec<String>, Vec<Rect>)> {
        let mut names = Vec::new();
        let mut rects = Vec::new();
        for name in self.session.selection() {
            if let Some(rect) = self.rect_of(name) {
                names.push(name.clone());
                rects.push(rect);
            }
        }
        if names.len() < least {
            self.say(
                &format!("Select at least {least} components to arrange them."),
                false,
            );
            return None;
        }
        Some((names, rects))
    }

    /// Moves each component by its own step, as one change. A component whose `pos` is code, or that its container
    /// places, stays where it is, and the status line says so.
    fn move_each(&mut self, names: &[String], moves: &[Vec2], label: &str) {
        let design = {
            let design = self.cache.borrow().design;
            if design.0 >= 1.0 {
                design
            } else {
                USUAL_DESIGN
            }
        };
        let mut edits = Vec::new();
        let mut refused = Vec::new();
        for (name, delta) in names.iter().zip(moves) {
            if *delta == Vec2::ZERO {
                continue;
            }
            let parent_rect = self
                .session
                .shape()
                .find(name)
                .and_then(|part| part.parent().and_then(|parent| self.rect_of(parent)));
            let placed_by_parent =
                preview::placement_of(self.session.shape(), name, parent_rect, design)
                    .is_none_or(|placement| placement.ordered);
            if placed_by_parent || self.literal_is_code(name, "pos") {
                refused.push(name.clone());
                continue;
            }
            let (x, y) = self.position_of(name).unwrap_or((0.0, 0.0));
            let value = pair_value(
                self.current_typed(name, "pos"),
                x + delta.x,
                y - delta.y,
                false,
            );
            edits.push((name.clone(), vec![("pos".to_owned(), value)]));
        }
        if !refused.is_empty() {
            self.say(&format!("{} stays where it is: its position is code, or what it is inside of places it.", refused.join(", ")), false);
        }
        if !edits.is_empty() {
            self.change(Change::SetEach {
                edits,
                label: label.to_owned(),
            });
        }
    }

    /// The change that sets the anchor of a component to a word and moves its `pos` so the component stays where it is
    /// on the screen (and pins its pivot where it was, so that doesn't move with the anchor). `None` when that can't be
    /// worked out: the anchor is only a word to write, then.
    pub(super) fn rebased_anchor(&self, owner: &str, word: &str) -> Option<Change> {
        let design = {
            let design = self.cache.borrow().design;
            if design.0 >= 1.0 {
                design
            } else {
                USUAL_DESIGN
            }
        };
        let part = self.session.shape().find(owner)?;
        let rect = self.rect_of(owner)?;
        let parent_rect = part.parent().and_then(|parent| self.rect_of(parent));
        let placement = preview::placement_of(self.session.shape(), owner, parent_rect, design)?;
        if placement.ordered
            || ["pos", "anchor", "pivot", "size"]
                .iter()
                .any(|key| self.literal_is_code(owner, key))
        {
            return None;
        }
        let moved = Placement {
            anchor: preview::origin_factor(word),
            ..placement
        };
        let (pos, _) = resize::pos_size_for(rect, &moved);
        let (x, y) = pos?;
        let mut values = vec![("anchor".to_owned(), WireValue::Word(word.to_owned()))];
        if part.value("pivot").is_none() {
            // The pivot follows the anchor until it is written: write where it was
            let was = self
                .session
                .literal(owner, "anchor")
                .and_then(|literal| {
                    literal
                        .as_text()
                        .or_else(|| literal.as_name())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| "center".to_owned());
            values.push(("pivot".to_owned(), WireValue::Word(was)));
        }
        values.push((
            "pos".to_owned(),
            pair_value(self.current_typed(owner, "pos"), x, y, false),
        ));
        Some(Change::SetMany {
            owner: owner.to_owned(),
            values,
            label: format!("anchor of {owner}"),
        })
    }

    /* The marquee */

    pub(super) fn update_marquee(&mut self, mut marquee: Marquee, point: Vec2) {
        if !marquee.started && (point - marquee.from).length() >= DRAG_START {
            marquee.started = true;
        }
        marquee.now = point;
        self.drag = Some(Drag::Marquee(marquee));
    }

    /// Selects what a marquee covers (in layout units).
    pub(super) fn finish_marquee(&mut self, marquee: Marquee, surface: Rect) {
        if !marquee.started {
            if !marquee.additive {
                self.session.clear_selection();
            }
            return;
        }
        let design = {
            let design = self.cache.borrow().design;
            if design.0 >= 1.0 {
                design
            } else {
                USUAL_DESIGN
            }
        };
        let (origin, zoom) = self.transform(surface, design);
        let a = (marquee.from - origin) / zoom;
        let b = (marquee.now - origin) / zoom;
        let covered = Rect::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        );
        let hit: Vec<String> = {
            let cache = self.cache.borrow();
            cache
                .stat
                .nodes
                .iter()
                .filter(|node| !node.hidden && intersects(node.rect, covered))
                .map(|node| node.name.clone())
                .collect()
        };
        if !marquee.additive {
            self.session.clear_selection();
        }
        for name in hit {
            if !self.session.is_selected(&name) {
                self.session.toggle_selected(&name);
            }
        }
    }

    /* Painting */

    /// The handles of the selected component, the guides of a drag and its read-out.
    pub(super) fn paint_frame(
        &self,
        c: &mut Canvas,
        font: &Font,
        theme: &Theme,
        area: Rect,
        origin: Vec2,
        zoom: f32,
    ) {
        if let Some(Drag::Marquee(marquee)) = &self.drag {
            if marquee.started {
                let rect = Rect::new(
                    marquee.from.x.min(marquee.now.x),
                    marquee.from.y.min(marquee.now.y),
                    (marquee.from.x - marquee.now.x).abs(),
                    (marquee.from.y - marquee.now.y).abs(),
                );
                c.fill_rect(rect, theme.accent.with_alpha(0.10));
                c.stroke_rect(rect, 0.0, 1.0, theme.accent.with_alpha(0.8));
            }
        }

        let Some(name) = self.handled() else {
            return;
        };
        let Some(rect) = self.rect_of(&name) else {
            return;
        };
        let screen = to_screen(rect, origin, zoom);

        // Alt held: the distances to what is beside the component and to what it is inside of
        if self.held.get().alt && self.drag.is_none() {
            self.paint_redlines(c, font, &name, rect, origin, zoom);
        }

        // The grid, while a component is dragged over it
        if let (Some(grid), Some(Drag::Frame(drag))) = (self.grid, &self.drag) {
            if drag.started {
                paint_grid(c, theme, area, origin, zoom, grid);
            }
        }

        for (grip, handle) in resize::handle_rects(screen) {
            let lit = self.hover_grip == Some(grip)
                || matches!(&self.drag, Some(Drag::Frame(drag)) if drag.grip == grip && !grip.is_none());
            c.rounded_rect(handle, 1.5, if lit { theme.accent } else { theme.elevated });
            c.stroke_rect(handle, 1.5, 1.0, theme.accent);
        }

        if let Some(Drag::Frame(drag)) = &self.drag {
            if !drag.started {
                return;
            }
            for guide in &drag.guides {
                let (from, to) = match guide.axis {
                    Axis::X => (
                        origin + Vec2::new(guide.at, guide.from) * zoom,
                        origin + Vec2::new(guide.at, guide.to) * zoom,
                    ),
                    Axis::Y => (
                        origin + Vec2::new(guide.from, guide.at) * zoom,
                        origin + Vec2::new(guide.to, guide.at) * zoom,
                    ),
                };
                c.line(from, to, 1.0, GUIDE);
            }
            let text = drag.readout();
            let width = font.measure(&text, SMALL_PX).x + 12.0;
            let tag = Rect::new(
                (screen.x + screen.width * 0.5 - width * 0.5)
                    .clamp(area.x, (area.x + area.width - width).max(area.x)),
                (screen.y + screen.height + 6.0).min(area.y + area.height - 20.0),
                width,
                17.0,
            );
            c.rounded_rect(tag, 3.0, theme.accent);
            centered(c, font, &text, tag, SMALL_PX, theme.on_accent);
        }
    }
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// The cursor for a handle.
pub(super) fn cursor_for(grip: Grip) -> Option<Cursor> {
    if grip.is_none() {
        return None;
    }
    Some(if grip.is_corner() {
        if grip.is_main_diagonal() {
            Cursor::ResizeNwSe
        } else {
            Cursor::ResizeNeSw
        }
    } else if grip.horizontal() {
        Cursor::ResizeHorizontal
    } else {
        Cursor::ResizeVertical
    })
}

fn paint_grid(c: &mut Canvas, theme: &Theme, area: Rect, origin: Vec2, zoom: f32, grid: f32) {
    let step = grid * zoom;
    // Lines that close would only be a haze
    if step < 6.0 {
        return;
    }
    let color = theme.border.with_alpha(0.28);
    let mut x = origin.x + (((area.x - origin.x) / step).floor() * step);
    while x < area.x + area.width {
        if x >= area.x {
            c.fill_rect(Rect::new(x, area.y, 1.0, area.height), color);
        }
        x += step;
    }
    let mut y = origin.y + (((area.y - origin.y) / step).floor() * step);
    while y < area.y + area.height {
        if y >= area.y {
            c.fill_rect(Rect::new(area.x, y, area.width, 1.0), color);
        }
        y += step;
    }
}
