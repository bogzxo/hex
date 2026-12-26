//! The handles of a river in the 3D view: its points, new ones between them, and how wide it is at each. They are out with the
//! tool that pulls the faces of blocks.

use glam::{Affine3, Vec2, Vec3};
use horizon::nature::{Course, Cut, River3D};
use horizon::physics3d::{Filter, Physics3D};
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_ui::Theme;

use super::EngineWorkspaceView;
use super::camera3d::Eye;
use super::document::{self, Document};
use super::gizmos::Tool;
use super::gizmos3d::{meets, snapped};
use super::viewport3d::ABOVE_GROUND;

pub(super) const RIVER: &str = "River3D";

/// How far away the ground may be that a point is pulled over, in metres.
const FAR: f32 = 1_000.0;
/// How near the pointer has to be to a handle, and a point to its neighbour to become one with it, in logical pixels.
const NEAR: f32 = 9.0;
/// Metres in whose steps the width goes while snapping.
const STEP: f32 = 0.1;
/// Nowhere is it narrower than this share of its width, as the engine has it.
const NARROWEST: f32 = 0.05;

/// A handle, by the number of its point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Held {
    Point(usize),
    /// A new point after this one.
    Between(usize),
    /// How wide it is at this one, by the bank to the left (-1) or to the right (1).
    Bank(usize, f32),
}

/// A river as the document has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    component: usize,
    place: Affine3,
    river: River3D,
}

/// A drag under way.
pub(super) struct Bend {
    index: usize,
    pub held: Held,
    /// The river as it was when it began.
    from: Line,
    before: String,
    revision: u64,
    pub says: String,
}

/// How a handle is pulled.
#[derive(Clone, Copy)]
struct How {
    ray: (Vec3, Vec3),
    ground: Option<Vec3>,
    grid: Option<f32>,
    /// Up and down, or the whole river wider and not only this place.
    other: bool,
}

/// The entries of a list as the text has them. `None` for what is no list.
fn entries(text: &str) -> Option<Vec<&str>> {
    let inside = text.trim().strip_prefix('[')?.strip_suffix(']')?;
    let (mut deep, mut from, mut all) = (0, 0, vec![]);
    for (at, sign) in inside.char_indices() {
        match sign {
            '(' | '[' => deep += 1,
            ')' | ']' => deep -= 1,
            ',' if deep == 0 => {
                all.push(&inside[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    all.push(&inside[from..]);
    all.retain(|entry| !entry.trim().is_empty());
    Some(all)
}

impl Line {
    /// `None` without a river, and for one whose points can't be read.
    pub fn of(document: &Document, index: usize) -> Option<Self> {
        let node = document.entities.get(index)?;
        let component = node.components.iter().position(|component| component.kind == RIVER)?;
        let value = |key: &str| document::field_value(&node.components[component].fields, &document.source, &[key]);
        let usual = River3D::default();
        let points = match value("points") {
            Some(text) => entries(text)?.into_iter().map(document::vector3).collect::<Option<Vec<_>>>()?,
            None => usual.points.clone(),
        };
        let widths = match value("widths") {
            Some(text) => entries(text)?.into_iter().map(document::number).collect::<Option<Vec<_>>>()?,
            None => vec![],
        };
        let width = value("width").and_then(document::number).unwrap_or(usual.width);
        Some(Self { component, place: document.world3(index).into(), river: River3D { points, widths, width, ..usual } })
    }

    pub fn course(&self) -> Option<Course> {
        Course::of(&self.river, self.place)
    }

    /// Where it goes through its points. One that is as good as the one before it has none.
    fn stations(&self, course: &Course) -> Vec<(usize, Cut)> {
        let (cuts, mut from) = (course.cuts(), 0);
        let mut found = vec![];
        for (number, point) in self.river.points.iter().enumerate() {
            let point = self.place.transform_point3(*point);
            if let Some(next) = cuts[from..].iter().position(|cut| cut.at.distance_squared(point) < 1.0e-6) {
                found.push((number, cuts[from + next]));
                from = (from + next + 1).min(cuts.len() - 1);
            }
        }
        found
    }

    /// Whoever is under others comes first.
    fn handles(&self, course: &Course) -> Vec<(Held, Vec3)> {
        let (cuts, stations) = (course.cuts(), self.stations(course));
        let between = stations.windows(2).map(|pair| {
            let half = (pair[0].1.gone + pair[1].1.gone) * 0.5;
            (Held::Between(pair[0].0), cuts[cuts.partition_point(|cut| cut.gone < half).min(cuts.len() - 1)].at)
        });
        let banks = stations.iter().flat_map(|(number, cut)| {
            let side = cut.along.perp() * cut.half;
            [-1.0, 1.0].map(|sign| (Held::Bank(*number, sign), cut.at + Vec3::new(side.x, 0.0, side.y) * sign))
        });
        let points = stations.iter().map(|(number, cut)| (Held::Point(*number), cut.at));
        between.chain(banks).chain(points).collect()
    }

    pub fn pick(&self, eye: &Eye, size: Vec2, point: Vec2) -> Option<Held> {
        let handles = self.handles(&self.course()?);
        let near = |(held, at): (Held, Vec3)| (eye.on_screen(at, size)?.distance(point) < NEAR).then_some(held);
        handles.into_iter().rev().find_map(near)
    }

    /// The river after a handle was pulled, and what there is to say of it.
    fn pulled(&self, held: Held, how: How, eye: &Eye, size: Vec2) -> Option<(Self, String)> {
        let handles = self.handles(&self.course()?);
        let from = handles.iter().find(|(other, _)| *other == held)?.1;
        let mut line = self.clone();
        let River3D { points, widths, width, .. } = &mut line.river;
        let (Held::Point(number) | Held::Between(number)) = held else {
            let Held::Bank(number, _) = held else { return None };
            let cut = self.stations(&self.course()?).into_iter().find(|(other, _)| *other == number)?.1;
            let away = meets(how.ray, from, Vec3::Y)? - cut.at;
            let half = Vec2::new(away.x, away.z).dot(cut.along.perp()).abs();
            // The scale of the entity makes it wider too.
            let wide = half * 2.0 / self.place.matrix3.x_axis.length().max(1.0e-6);
            let wide = snapped(wide, how.grid.map(|_| STEP));
            let whole = |metres: f32| (metres * 100.0).round() / 100.0;
            if how.other {
                let now = widths.get(number).copied().unwrap_or(*width).max(*width * NARROWEST).max(1.0e-6);
                let more = wide.max(STEP) / now;
                for one in widths.iter_mut().chain([width]) {
                    *one = whole(*one * more).max(0.01);
                }
            } else {
                if widths.len() <= number {
                    widths.resize(number + 1, *width);
                }
                widths[number] = whole(wide.max(*width * NARROWEST));
            }
            let wide = half * 2.0;
            return Some((line, format!("{wide:.2} m wide")));
        };
        let to = if how.other {
            // Along a line that stands upright on the point, as it is seen from here.
            let faces = (from - how.ray.0).with_y(0.0).try_normalize()?;
            from.with_y(snapped(meets(how.ray, from, faces)?.y, how.grid))
        } else {
            let to = how.ground.map(|ground| ground + Vec3::Y * ABOVE_GROUND).or_else(|| meets(how.ray, from, Vec3::Y))?;
            Vec3::new(snapped(to.x, how.grid), to.y, snapped(to.z, how.grid))
        };
        if to.distance(eye.at) > FAR || self.place.matrix3.determinant().abs() < 1.0e-9 {
            return None;
        }
        let own = (self.place.inverse().transform_point3(to) * 100.0).round() / 100.0;
        let number = if let Held::Point(number) = held {
            points[number] = own;
            number
        } else {
            points.insert(number + 1, own);
            if widths.len() > number {
                let next = widths.get(number + 1).copied().unwrap_or(*width);
                widths.insert(number + 1, ((widths[number] + next) * 50.0).round() / 100.0);
            }
            number + 1
        };
        // Pulled over one beside it, it is gone.
        let seen = |at: usize| eye.on_screen(self.place.transform_point3(points[at]), size);
        let beside = [number.checked_sub(1), Some(number + 1).filter(|next| *next < points.len())];
        let meets_one = beside.into_iter().flatten().any(|other| {
            seen(number).zip(seen(other)).is_some_and(|(own, other)| own.distance(other) < NEAR)
        });
        if meets_one && points.len() > 2 {
            points.remove(number);
            if number < widths.len() {
                widths.remove(number);
            }
            return Some((line, "Without this point".to_owned()));
        }
        Some((line, format!("{:.2}, {:.2}, {:.2} m", to.x, to.y, to.z)))
    }

    /// Writes what is another here than there.
    fn write(&self, old: &Self, document: &mut Document, index: usize) -> Result<(), String> {
        let list = |entries: Vec<String>| format!("[{}]", entries.join(", "));
        if self.river.points != old.river.points {
            let points = list(self.river.points.iter().map(|point| document::triple(*point)).collect());
            document.preview_field(index, Some(self.component), "points", points)?;
        }
        if self.river.widths != old.river.widths {
            let widths = list(self.river.widths.iter().map(f32::to_string).collect());
            document.preview_field(index, Some(self.component), "widths", widths)?;
        }
        if self.river.width != old.river.width {
            document.preview_field(index, Some(self.component), "width", self.river.width.to_string())?;
        }
        Ok(())
    }

    /// Its banks, where it flows, and the handles.
    pub fn paint(&self, canvas: &mut Canvas, theme: &Theme, eye: &Eye, area: Rect, hot: Option<Held>) {
        let Some(course) = self.course() else { return };
        let cuts = course.cuts();
        let seen = |at: Vec3| eye.on_screen(at, area.size()).map(|at| area.min() + at);
        // No screen shows more of a line than that.
        let step = cuts.len().div_ceil(400);
        let shown: Vec<&Cut> = cuts.iter().step_by(step).chain(cuts.last()).collect();
        for sign in [-1.0, 1.0] {
            let bank = |cut: &Cut| {
                let side = cut.along.perp() * cut.half * sign;
                seen(cut.at + Vec3::new(side.x, 0.0, side.y))
            };
            for pair in shown.windows(2) {
                if let (Some(from), Some(to)) = (bank(pair[0]), bank(pair[1])) {
                    canvas.line(from, to, 1.5, theme.accent);
                }
            }
        }
        // Arrows say where to.
        for cut in shown.iter().skip(2).step_by(8) {
            let along = Vec3::new(cut.along.x, 0.0, cut.along.y) * cut.half * 0.5;
            let side = Vec3::new(-along.z, 0.0, along.x) * 0.5;
            if let [Some(tip), Some(left), Some(right)] = [cut.at + along, cut.at - side, cut.at + side].map(seen) {
                canvas.line(left, tip, 1.5, theme.accent.with_alpha(0.6));
                canvas.line(right, tip, 1.5, theme.accent.with_alpha(0.6));
            }
        }
        for (held, at) in self.handles(&course) {
            let (Some(at), on) = (seen(at), hot == Some(held)) else { continue };
            match held {
                Held::Point(_) => canvas.circle(at, if on { 7.0 } else { 5.0 }, theme.text),
                Held::Between(_) => canvas.circle(at, if on { 5.0 } else { 3.0 }, theme.text.with_alpha(if on { 1.0 } else { 0.6 })),
                Held::Bank(..) => {
                    let size = if on { 6.0 } else { 4.0 };
                    let corners = [(-size, 0.0), (0.0, -size), (size, 0.0), (0.0, size)].map(|(x, y)| at + Vec2::new(x, y));
                    canvas.fill_polygon(&corners, if on { theme.text } else { theme.accent });
                }
            }
        }
    }
}

impl EngineWorkspaceView {
    /// The river that is chosen, while its handles are out.
    pub(super) fn chosen_river(&self) -> Option<(usize, Line)> {
        if self.viewport.tool != Tool::Rect {
            return None;
        }
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        if document.entities[index].locked(&document.source) {
            return None;
        }
        Some((index, Line::of(document, index)?))
    }

    /// Takes hold of a handle of the river that is chosen, if one is under the pointer.
    pub(super) fn grab_river(&mut self, point: Vec2, area: Rect) -> bool {
        let Some((index, line)) = self.chosen_river() else { return false };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return false };
        let Some(held) = line.pick(&view.stage.eye, area.size(), point - area.min()) else { return false };
        let (before, revision) = (document.source.clone(), document.revision());
        view.bend = Some(Bend { index, held, from: line, before, revision, says: String::new() });
        true
    }

    /// Goes on with the drag of a river. `false` when there is none. `free` leaves the grid out, and `other` goes up and down, or
    /// makes all of it wider.
    pub(super) fn bend_river(&mut self, point: Vec2, area: Rect, free: bool, other: bool) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let Some(bend) = &mut view.bend else { return false };
        if bend.revision != document.revision() {
            view.bend = None;
            return true;
        }
        let ray = view.stage.eye.ray(point - area.min(), area.size());
        let physics = view.scene.world.resources.get::<Physics3D>();
        let ground = physics.and_then(|physics| physics.raycast(ray.0, ray.1, FAR, Filter::default())).map(|hit| hit.point);
        let how = How { ray, ground, grid: view.grid.filter(|_| !free), other };
        let Some((line, says)) = bend.from.pulled(bend.held, how, &view.stage.eye, area.size()) else { return true };
        // From the text it began with, so that a point that was gone for a moment is there again.
        document.cancel_edit(bend.before.clone());
        let result = line.write(&bend.from, document, bend.index);
        (bend.says, bend.revision) = (says, document.revision());
        self.hover = Some(point);
        self.result(result);
        true
    }

    /// Lets go of the river. The whole drag is one step of undo, or nothing if it is not kept. `false` when there was none.
    pub(super) fn end_bend(&mut self, keep: bool) -> bool {
        let Some(bend) = self.view3d.get_mut().as_mut().and_then(|view| view.bend.take()) else { return false };
        if let Some(document) = self.document.as_mut().filter(|document| document.revision() == bend.revision) {
            if keep { document.finish_edit(bend.before) } else { document.cancel_edit(bend.before) }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

    fn document(fields: &str) -> Document {
        let source = format!("scene 3d\nentity Brook {{\n    at: (10, 0, 0),\n    River3D river {{\n{fields}    }},\n}}\n");
        Document::parse("Test.scene.hor".into(), source).unwrap()
    }

    /// Pulls a handle from where it is to a place of the world.
    fn pull(document: &mut Document, held: Held, to: Vec3, other: bool, grid: Option<f32>) -> String {
        let eye = Eye::towards(Vec3::new(10.0, 30.0, 25.0), Vec3::new(10.0, 0.0, 0.0));
        let line = Line::of(document, 0).expect("a river that can be read");
        let at = line.handles(&line.course().unwrap()).into_iter().find(|(own, _)| *own == held).expect("the handle").1;
        let on = eye.on_screen(at, SIZE).expect("in sight");
        assert_eq!(line.pick(&eye, SIZE, on + Vec2::new(3.0, 0.0)), Some(held));
        let ray = eye.ray(eye.on_screen(to, SIZE).expect("in sight"), SIZE);
        let how = How { ray, ground: None, grid, other };
        let (after, says) = line.pulled(held, how, &eye, SIZE).expect("it can be pulled there");
        after.write(&line, document, 0).unwrap();
        says
    }

    #[test]
    fn a_point_is_pulled_made_and_taken_away() {
        let text = "        // Down to the lake.\n        points: [(-8, 0, 0), (0, 0, 2), (8, 0, 0)],\n        widths: [3, 1.5],\n        width: 3,\n";
        let mut river = document(text);
        pull(&mut river, Held::Point(1), Vec3::new(11.1, 0.0, 4.9), false, Some(0.5));
        assert!(river.source.contains("points: [(-8, 0, 0), (1, 0, 5), (8, 0, 0)]"), "{}", river.source);
        assert!(river.source.contains("// Down to the lake.") && river.source.contains("widths: [3, 1.5]"));
        // Up, with nothing beside.
        pull(&mut river, Held::Point(1), Vec3::new(11.0, 1.5, 5.0), true, Some(0.5));
        assert!(river.source.contains("(1, 1.5, 5)"), "{}", river.source);

        let mut river = document(text);
        pull(&mut river, Held::Between(0), Vec3::new(6.0, 0.0, -3.0), false, Some(1.0));
        assert!(river.source.contains("points: [(-8, 0, 0), (-4, 0, -3), (0, 0, 2), (8, 0, 0)]"), "{}", river.source);
        assert!(river.source.contains("widths: [3, 2.25, 1.5]"), "{}", river.source);
        assert_eq!(pull(&mut river, Held::Point(1), Vec3::new(10.0, 0.0, 2.0), false, Some(1.0)), "Without this point");
        assert!(river.source.contains("points: [(-8, 0, 0), (0, 0, 2), (8, 0, 0)]") && river.source.contains("widths: [3, 1.5]"));
    }

    #[test]
    fn it_is_made_wider_at_one_place_or_everywhere() {
        let mut river = document("        points: [(-8, 0, 0), (0, 0, 0), (8, 0, 0)],\n");
        // It is 4 wide without being told.
        pull(&mut river, Held::Bank(1, 1.0), Vec3::new(10.0, 0.0, 3.02), false, Some(0.5));
        assert!(river.source.contains("widths: [4, 6]") && !river.source.contains("width: "), "{}", river.source);
        pull(&mut river, Held::Bank(0, -1.0), Vec3::new(2.0, 0.0, -5.0), true, Some(0.5));
        assert!(river.source.contains("width: 10") && river.source.contains("widths: [10, 15]"), "{}", river.source);
    }

    #[test]
    fn what_cannot_be_read_has_no_handles() {
        for text in ["        points: [(1, 2), (3, 4)],\n", "        points: course,\n", "        widths: [wide],\n"] {
            assert_eq!(Line::of(&document(text), 0), None, "{text}");
        }
        let usual = Line::of(&document(""), 0).unwrap();
        assert_eq!((usual.river.points.len(), usual.handles(&usual.course().unwrap()).len()), (2, 7));
        let still = Line::of(&document("        points: [(1, 0, 0)],\n"), 0).unwrap();
        assert!(still.course().is_none() && still.pick(&Eye::default(), SIZE, SIZE * 0.5).is_none());
    }
}
