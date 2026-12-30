//! The two plates over the viewport: at the left what one works with, at the right how the scene is looked at.
//!
//! The viewports of 2D and 3D say what is on them, and here is how it looks and where it goes. In a narrow viewport the right plate
//! goes below the left one, and what doesn't fit then is in the menus and has its keys as before.

use horizon_ui::accessibility::{AccessNode, Role};
use horizon_ui::look::Icon;
use horizon_ui::look::parts;
use super::*;
use horizon_ui::look::parts::{Face, Variant};
use horizon_ui::look::{State, height, line, space, text};

/// Between the edge of the viewport and a plate.
pub(super) const AWAY: f32 = space::GAP + space::HAIR;
/// Between two plates, one below the other.
pub(super) const APART: f32 = space::NEAR;
/// Between the edge of a plate and its buttons.
const ROOM: f32 = space::HAIR + line::THIN;
const HIGH: f32 = height::BUTTON + ROOM * 2.0;
/// Where what is below the plates begins in a viewport that wasn't drawn yet.
pub(super) const BELOW: f32 = AWAY + HIGH + space::INNER;
/// The height of a line of words on a plate, and what is over the first and below the last.
const LINE: f32 = height::BADGE;

/// One thing on a plate.
pub(super) enum Item<'a> {
    Button { face: Face<'a>, is_on: bool, hit: Hit, hint: &'static str },
    Label(Face<'a>),
    /// Between two groups of them.
    Line,
}

impl<'a> Item<'a> {
    pub(super) const fn sign(icon: Icon, is_on: bool, hit: Hit, hint: &'static str) -> Self {
        Self::Button { face: Face::icon(icon), is_on, hit, hint }
    }

    pub(super) const fn word(said: &'a str, is_on: bool, hit: Hit, hint: &'static str) -> Self {
        Self::Button { face: Face::text(said), is_on, hit, hint }
    }

    /// A word with an arrow, which opens a menu.
    pub(super) const fn menu(said: &'a str, is_on: bool, hit: Hit, hint: &'static str) -> Self {
        Self::Button { face: Face::text(said).that_opens(), is_on, hit, hint }
    }

    pub(super) fn width(&self, font: &Font) -> f32 {
        match self {
            Self::Button { face, .. } | Self::Label(face) => parts::button_width(font, *face, Variant::Ghost),
            Self::Line => space::NEAR * 2.0 + line::THIN,
        }
    }
}

/// How many of the first items fit, without a line at the end.
pub(super) fn fitting(items: &[Item<'_>], font: &Font, room: f32) -> usize {
    let mut used = ROOM * 2.0;
    let fits = items.iter().take_while(|item| { used += item.width(font); used <= room }).count();
    items[..fits].iter().rposition(|item| !matches!(item, Item::Line)).map_or(0, |last| last + 1)
}

pub(super) fn width(items: &[Item<'_>], font: &Font) -> f32 {
    ROOM * 2.0 + items.iter().map(|item| item.width(font)).sum::<f32>()
}

/// Where the two plates are in a viewport, which has room for both in a row or takes two for them.
fn places(view: Rect, left: f32, right: f32) -> [Rect; 2] {
    let is_one_row = left + right + AWAY * 3.0 <= view.width;
    let first = Rect::new(view.x + AWAY, view.y + AWAY, left, HIGH);
    let second = if is_one_row {
        Rect::new(view.right() - AWAY - right, first.y, right, HIGH)
    } else {
        Rect::new(first.x, first.bottom() + space::NEAR, right, HIGH)
    };
    [first, second]
}

/// The two plates of a viewport with their places.
pub(super) struct Plates<'a> {
    both: [(Rect, &'a [Item<'a>]); 2],
    /// Where what is below them begins.
    pub below: f32,
}

impl<'a> Plates<'a> {
    pub(super) fn new(font: &Font, view: Rect, left: &'a [Item<'a>], right: &'a [Item<'a>]) -> Self {
        let room = view.width - AWAY * 2.0;
        let [left, right] = [left, right].map(|items| &items[..fitting(items, font, room)]);
        let [first, second] = places(view, width(left, font), width(right, font));
        let both = [(first, left), (second, right)];
        // In a viewport of a few pixels nothing fits, and an empty plate says nothing.
        let both = both.map(|(area, items)| if area.bottom() > view.bottom() { (area, &items[..0]) } else { (area, items) });
        let mut plates = Self { both, below: view.y + AWAY };
        plates.below = plates.shown().map(|(area, _)| area.bottom() + space::INNER).fold(plates.below, f32::max);
        plates
    }

    fn shown(&self) -> impl Iterator<Item = (Rect, &'a [Item<'a>])> {
        self.both.into_iter().filter(|(_, items)| !items.is_empty())
    }

    /// Keeps a click on the plates from the scene. What asks whether something covers a point has to know it before they are drawn.
    pub(super) fn cover(&self, hits: &mut Vec<Region>) {
        hits.extend(self.shown().map(|(area, _)| Region::new(area, Hit::Note, "")));
    }

    pub(super) fn underneath(&self, view: Rect, font: &Font, items: &[Item<'_>]) -> Rect {
        let wide = width(items, font).min((view.width - AWAY * 2.0).max(0.0));
        Rect::new(view.x + AWAY, self.below, wide, HIGH)
    }
}

/// What a button is called for a screen reader: what is on it, or the first words of its hint, whose keys stand in brackets.
fn node_of(face: &Face<'_>, hint: &str, place: Rect) -> AccessNode {
    let (first, rest) = hint.split_once('(').unwrap_or((hint, ""));
    let keys = rest.split_once(')').map_or("", |(keys, _)| keys);
    let name = if face.text.is_empty() { first.split([':', '.']).next().unwrap_or_default().trim() } else { face.text };
    AccessNode::new(Role::Button, name, place).describing(hint).with_keys(keys)
}

/// How large a plate with these lines is.
pub(super) fn size_of_words(font: &Font, lines: &[impl AsRef<str>]) -> Vec2 {
    let wide = lines.iter().map(|line| font.measure(line.as_ref(), text::SIDE).x).fold(0.0, f32::max);
    Vec2::new((wide + space::GAP * 2.0).ceil(), lines.len() as f32 * LINE + space::INNER)
}

/// Lines of words on a plate, for what is said over the scene.
pub(super) fn paint_words(ctx: &mut Paint<'_>, at: Vec2, lines: &[impl AsRef<str>]) {
    let area = Rect::from_min_size(at, size_of_words(ctx.font, lines));
    parts::plate(ctx.canvas, ctx.theme, area);
    for (row, line) in lines.iter().enumerate() {
        let place = Rect::new(at.x + space::GAP, at.y + space::TIGHT + row as f32 * LINE, area.width - space::GAP, LINE);
        parts::word(ctx.canvas, ctx.font, place, line.as_ref(), text::SIDE, ctx.theme.ink());
    }
}

impl EngineWorkspaceView {
    /// Draws both plates, over what they cover.
    pub(super) fn paint_plates(&self, ctx: &mut Paint<'_>, plates: &Plates<'_>, hits: &mut Vec<Region>) {
        plates.cover(hits);
        for ((area, items), name) in plates.shown().zip(["Tools", "View"]) {
            let node = AccessNode::new(Role::Toolbar, name, area).with_children(self.paint_plate(ctx, area, items, hits));
            self.toolbars.borrow_mut().push(node);
        }
    }

    pub(super) fn paint_status_plate(&self, ctx: &mut Paint<'_>, name: &str, area: Rect, items: &[Item<'_>], hits: &mut Vec<Region>) {
        let node = AccessNode::new(Role::Group, name, area).with_children(self.paint_plate(ctx, area, items, hits));
        self.toolbars.borrow_mut().push(node);
    }

    fn paint_plate(&self, ctx: &mut Paint<'_>, area: Rect, items: &[Item<'_>], hits: &mut Vec<Region>) -> Vec<AccessNode> {
        parts::plate(ctx.canvas, ctx.theme, area);
        let mut nodes = vec![];
        let mut x = area.x + ROOM;
        for (index, item) in items.iter().enumerate() {
            let wide = item.width(ctx.font);
            let wide = if matches!(item, Item::Label(_)) {
                let after: f32 = items[index + 1..].iter().map(|other| other.width(ctx.font)).sum();
                wide.min((area.right() - ROOM - x - after).max(0.0))
            } else {
                wide.min((area.right() - ROOM - x).max(0.0))
            };
            let place = Rect::new(x, area.y + ROOM, wide, height::BUTTON);
            x = place.right();
            let (face, is_on, action) = match item {
                Item::Line => {
                    let high = height::BUTTON - space::NEAR * 2.0;
                    ctx.canvas.fill_rect(Rect::new(place.center().x.floor(), place.y + space::NEAR, line::THIN, high), ctx.theme.line());
                    continue;
                }
                Item::Button { face, is_on, hit, hint } => (face, *is_on, Some((hit, *hint))),
                Item::Label(face) => (face, false, None),
            };
            // What opened the menu that is on show stays lit as long as it is.
            let is_open = action.is_some_and(|(hit, _)| self.popup.as_ref().and_then(Popup::opened_by).as_ref() == Some(hit));
            let weight = if is_on || is_open { Variant::Chosen } else { Variant::Ghost };
            let state = State::over(action.is_some() && self.hover.is_some_and(|point| place.contains(point)));
            parts::button(ctx.canvas, ctx.font, ctx.theme, place, *face, weight, state);
            if let Some((hit, hint)) = action {
                hits.push(Region::new(place, hit.clone(), hint));
                let node = node_of(face, hint, place);
                nodes.push(if face.opens { node.expanded(Some(is_open)) } else { node.checked(is_on) });
            } else {
                nodes.push(AccessNode::new(Role::Label, face.text, place));
            }
        }
        nodes
    }

    /// The tools of a 2D viewport and what it shows.
    pub(super) fn paint_plates_2d(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) {
        let mut left: Vec<Item<'_>> = Tool::ALL.into_iter().map(|(tool, ..)| tool_item(tool, self.viewport.tool, Works::Flat)).collect();
        let snap = self.viewport.snap.map(|step| format!("{step} px"));
        let face = Face::text(snap.as_deref().unwrap_or("No snap")).with_icon(Icon::SNAP);
        let hint = "Pixel or grid snapping. Hold the primary modifier to invert.";
        left.extend([Item::Line, Item::Button { face, is_on: snap.is_some(), hit: Hit::Toolbar("snap"), hint }]);

        let preset = self.document.as_ref().and_then(pipeline::label);
        let zoom = format!("{:.0} %", self.viewport.zoom * 100.0);
        // Hidden is what somebody has to be told, or they look for what isn't drawn.
        let hides = self.overlays().iter().any(|(_, action, is_shown)| !is_shown && matches!(*action, "gizmos" | "drawings"));
        let right = [
            Item::menu(preset.unwrap_or("Rendering"), false, Hit::PipelineMenu, PIPELINE_HINT),
            Item::menu("Show", hides, Hit::Toolbar("overlays"), "Overlays: grid, colliders, gizmos"),
            Item::Line,
            Item::word(&zoom, false, Hit::Toolbar("zoom"), "Reset Zoom to 100%"),
        ];
        self.paint_plates(ctx, &Plates::new(ctx.font, view, &left, &right), hits);
    }

    /// What can be drawn over a 2D scene: its name, the action that turns it on and off, and whether it is on.
    pub(super) fn overlays(&self) -> [(&'static str, &'static str, bool); 6] {
        let shown = &self.viewport;
        [
            ("Grid", "grid", shown.grid),
            ("Colliders", "colliders", shown.colliders),
            ("Hitboxes and Hurtboxes", "hitboxes", shown.hitboxes),
            ("Cameras", "cameras", shown.cameras),
            ("Gizmos", "gizmos", shown.gizmos),
            ("Script Drawings", "drawings", shown.drawings),
        ]
    }

    /// Whether an entry of a menu has a check, and room for one if it can have it.
    pub(super) fn is_ticked(&self, hit: &Hit) -> Option<bool> {
        match hit {
            Hit::Tool(tool) => Some(self.viewport.tool == *tool),
            Hit::Toolbar(action) => self.overlays().iter().find(|(_, own, _)| own == action).map(|(.., is_shown)| *is_shown),
            Hit::Preset(word) => {
                let chosen = self.document.as_ref().and_then(pipeline::label);
                Some(pipeline::PRESETS.iter().any(|(name, own)| own == word && chosen == Some(*name)))
            }
            Hit::View3D(chip) => self.is_ticked_3d(*chip),
            _ => None,
        }
    }
}

/// What the tools work on, since some do another thing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Works {
    /// A 2D scene.
    Flat,
    /// A 3D scene.
    Solid,
    /// A 3D scene in which something is selected that a brush paints on.
    Painted,
}

pub(super) fn tool_item(tool: Tool, chosen: Tool, works: Works) -> Item<'static> {
    let is_flat = works == Works::Flat;
    let (icon, hint) = match tool {
        Tool::Hand => (Icon::HAND, "Pan (Q)"),
        Tool::Move if is_flat => (Icon::MOVE, "Move (W)"),
        Tool::Move => (Icon::MOVE, "Move (W). Hold V for vertex snapping."),
        Tool::Rotate => (Icon::ROTATE, "Rotate (E)"),
        Tool::Scale => (Icon::SCALE, "Scale (R)"),
        Tool::Rect if is_flat => (Icon::FRAME, "Rect and Pivot (T)"),
        Tool::Rect => {
            let icon = if works == Works::Painted { Icon::BRUSH } else { Icon::FRAME };
            (icon, "Paint terrain or plants, edit block faces (T)")
        }
        Tool::Transform if is_flat => (Icon::TRANSFORM, "Transform (Y)"),
        Tool::Transform => (Icon::TRANSFORM, "Move and rotate (Y)"),
    };
    Item::sign(icon, tool == chosen, Hit::Tool(tool), hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item<'static>> {
        let sign = |icon| Item::sign(icon, false, Hit::Note, "");
        vec![sign(Icon::HAND), sign(Icon::MOVE), Item::Line, sign(Icon::SNAP)]
    }

    #[test]
    fn a_plate_never_ends_with_a_line() {
        let (font, items) = (Font::ui(), items());
        let all = width(&items, &font);
        assert_eq!(fitting(&items, &font, all), 4);
        // One pixel less, and the last button goes with the line before it.
        assert_eq!(fitting(&items, &font, all - 1.0), 2);
        assert_eq!(fitting(&items, &font, 10.0), 0);
    }

    #[test]
    fn a_screen_reader_hears_the_name_and_the_keys() {
        let node = |face, hint| node_of(&face, hint, Rect::ZERO);
        let tool = node(Face::icon(Icon::MOVE), "Move (W). Hold V for vertex snapping.");
        assert_eq!((tool.name.as_str(), tool.keys.as_str()), ("Move", "W"));
        assert_eq!(node(Face::icon(Icon::CHART), "Rendering statistics").name, "Rendering statistics");
        assert_eq!(node(Face::icon(Icon::MARKER), "Put it down. M again").name, "Put it down");
        assert_eq!(node(Face::text("0.25 m"), "Grid snapping (G)").name, "0.25 m");
    }

    #[test]
    fn two_plates_never_lie_over_each_other() {
        for wide in [200.0, 420.0, 430.0, 440.0, 900.0] {
            let view = Rect::new(250.0, 90.0, wide, 500.0);
            let [left, right] = places(view, 260.0, 140.0);
            let apart = right.x >= left.right() + AWAY || right.y > left.bottom();
            assert!(apart, "{wide}: {left:?} {right:?}");
            assert_eq!(right.y == left.y, wide >= 260.0 + 140.0 + AWAY * 3.0, "{wide}");
        }
    }
}
