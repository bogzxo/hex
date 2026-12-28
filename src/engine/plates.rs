//! The two plates over the viewport: at the left what one works with, at the right how the scene is looked at.
//!
//! The viewports of 2D and 3D say what is on them, and here is how it looks and where it goes. In a narrow viewport the right plate
//! goes below the left one, and what doesn't fit then is in the menus and has its keys as before.

use horizon_ui::look::Icon;
use horizon_ui::look::parts;
use super::*;
use horizon_ui::look::parts::{Face, Variant};
use horizon_ui::look::{State, height, line, space};

/// Between the edge of the viewport and a plate, and between a plate and what opens below it.
const AWAY: f32 = space::GAP + space::HAIR;
/// Between the edge of a plate and its buttons.
const ROOM: f32 = space::HAIR + line::THIN;
const HIGH: f32 = height::BUTTON + ROOM * 2.0;

/// One thing on a plate.
pub(super) enum Item<'a> {
    Button { face: Face<'a>, is_on: bool, hit: Hit, hint: &'static str },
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

    fn width(&self, font: &Font) -> f32 {
        match self {
            Self::Button { face, .. } => parts::button_width(font, *face, Variant::Ghost),
            Self::Line => space::NEAR * 2.0 + line::THIN,
        }
    }
}

/// How many of the first items fit, without a line at the end.
fn fitting(items: &[Item<'_>], font: &Font, room: f32) -> usize {
    let mut used = ROOM * 2.0;
    let fits = items.iter().take_while(|item| { used += item.width(font); used <= room }).count();
    items[..fits].iter().rposition(|item| !matches!(item, Item::Line)).map_or(0, |last| last + 1)
}

fn width(items: &[Item<'_>], font: &Font) -> f32 {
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

impl EngineWorkspaceView {
    /// Draws both plates. What is below them in the viewport begins at the height that comes back.
    pub(super) fn paint_plates(&self, ctx: &mut Paint<'_>, view: Rect, left: &[Item<'_>], right: &[Item<'_>], hits: &mut Vec<Region>) -> f32 {
        let room = view.width - AWAY * 2.0;
        let cut = |items: &mut &[Item<'_>], font: &Font| *items = &items[..fitting(items, font, room)];
        let (mut left, mut right) = (left, right);
        cut(&mut left, ctx.font);
        cut(&mut right, ctx.font);
        let areas = places(view, width(left, ctx.font), width(right, ctx.font));
        let mut below = view.y + AWAY;
        for (items, area) in [left, right].into_iter().zip(areas) {
            // In a viewport of a few pixels nothing fits, and an empty plate says nothing.
            if items.is_empty() || area.bottom() > view.bottom() {
                continue;
            }
            self.paint_plate(ctx, area, items, hits);
            below = area.bottom() + space::INNER;
        }
        below
    }

    fn paint_plate(&self, ctx: &mut Paint<'_>, area: Rect, items: &[Item<'_>], hits: &mut Vec<Region>) {
        parts::plate(ctx.canvas, ctx.theme, area);
        // Between the buttons a click is not meant for the scene.
        hits.push(Region::new(area, Hit::Note, ""));
        let mut x = area.x + ROOM;
        for item in items {
            let place = Rect::new(x, area.y + ROOM, item.width(ctx.font), height::BUTTON);
            x = place.right();
            let Item::Button { face, is_on, hit, hint } = item else {
                let high = height::BUTTON - space::NEAR * 2.0;
                ctx.canvas.fill_rect(Rect::new(place.center().x.floor(), place.y + space::NEAR, line::THIN, high), ctx.theme.line());
                continue;
            };
            // What opened the menu that is on show stays lit as long as it is.
            let is_open = self.popup.as_ref().and_then(Popup::opened_by).as_ref() == Some(hit);
            let weight = if *is_on || is_open { Variant::Chosen } else { Variant::Ghost };
            let state = State::over(self.hover.is_some_and(|point| place.contains(point)));
            parts::button(ctx.canvas, ctx.font, ctx.theme, place, *face, weight, state);
            hits.push(Region::new(place, hit.clone(), *hint));
        }
    }

    /// The tools of a 2D viewport and what it shows.
    pub(super) fn paint_plates_2d(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) -> f32 {
        let mut left: Vec<Item<'_>> = Tool::ALL.into_iter().map(|(tool, ..)| tool_item(tool, self.viewport.tool, Works::Flat)).collect();
        let snap = self.viewport.snap.map(|step| format!("{step} px"));
        let face = Face::text(snap.as_deref().unwrap_or("No snap")).with_icon(Icon::SNAP);
        let hint = "Cycle pixel or grid snapping. Hold the primary modifier to invert.";
        left.extend([Item::Line, Item::Button { face, is_on: snap.is_some(), hit: Hit::Toolbar("snap"), hint }]);

        let preset = self.document.as_ref().and_then(pipeline::label);
        let zoom = format!("{:.0} %", self.viewport.zoom * 100.0);
        // Hidden is what somebody has to be told, or they look for what isn't drawn.
        let hides = self.overlays().iter().any(|(_, action, is_shown)| !is_shown && matches!(*action, "gizmos" | "drawings"));
        let right = [
            Item::menu(preset.unwrap_or("Rendering"), false, Hit::PipelineMenu, PIPELINE_HINT),
            Item::menu("Show", hides, Hit::Toolbar("overlays"), "Grid, colliders and what else is drawn over the scene"),
            Item::Line,
            Item::word(&zoom, false, Hit::Toolbar("zoom"), "Reset zoom to 100%"),
        ];
        self.paint_plates(ctx, view, &left, &right, hits)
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
            Hit::Toolbar(action) => self.overlays().iter().find(|(_, own, _)| own == action).map(|(.., is_shown)| *is_shown),
            Hit::Preset(word) => {
                let chosen = self.document.as_ref().and_then(pipeline::label);
                Some(pipeline::PRESETS.iter().any(|(name, own)| own == word && chosen == Some(*name)))
            }
            Hit::AssetCategory(category) => Some(self.dock.category == *category),
            Hit::AssetDeep => Some(self.dock.is_deep),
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
        Tool::Hand => (Icon::HAND, "Hand / Pan (Q)"),
        Tool::Move if is_flat => (Icon::MOVE, "Move (W)"),
        Tool::Move => (Icon::MOVE, "Move (W). Hold V for vertex snapping"),
        Tool::Rotate => (Icon::ROTATE, "Rotate (E)"),
        Tool::Scale => (Icon::SCALE, "Scale (R)"),
        Tool::Rect if is_flat => (Icon::FRAME, "Rect and pivot (T)"),
        Tool::Rect => {
            let icon = if works == Works::Painted { Icon::BRUSH } else { Icon::FRAME };
            (icon, "Paint a terrain or a plant field, or edit the faces of a block (T)")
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
