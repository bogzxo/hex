//! The handles of a path in the 3D view: its points, new ones between them, and how wide it is at each where something along it
//! has a width. They are out with the tool that pulls the faces of blocks.

use glam::{Affine3, Vec2, Vec3};
use horizon::nature::{Cut, Line, Path3D, PathCorners3D};
use horizon::physics3d::{Filter, Physics3D};
use horizon::scene_view::CameraSight;
use horizon_core::Rect;
use horizon_ui::overlay::{Form, Handle, HandleForm, Handles, Knob, Shape, plane_meets, stepped};
use horizon_ui::{Cursor, Theme};

use super::EngineWorkspaceView;
use super::document::{self, Document};
use super::gizmos::Tool;
use super::viewport3d::{ABOVE_GROUND, Viewport3D};
use super::ways;

pub(super) const PATH: &str = "Path3D";
/// The components that are as wide as the path beside them.
const WIDE: &[&str] = &["River3D", ways::ROAD];
/// The components that are nothing without a path beside them.
const ALONG: &[&str] = &["River3D", ways::ROAD, ways::PATH_MESH, ways::TUBE, super::floor_plan::PLAN];

/// How far away the ground may be that a point is pulled over, in metres.
const FAR: f32 = 1_000.0;
/// How near a point has to be to its neighbour to become one with it, in logical pixels.
const NEAR: f32 = 9.0;
/// How large the handles are: a point, one between two of them, and a side.
const POINT: f32 = 5.0;
const BETWEEN: f32 = 3.0;
const SIDE: f32 = 4.0;
/// No screen shows more of a line than so many places, and so many of them later comes the next arrow.
const SHOWN: usize = 400;
const ARROWS: usize = 8;
/// Metres in whose steps the width goes while snapping.
const STEP: f32 = 0.1;
/// Nowhere is it narrower than this share of its `width`, as the engine has it.
const NARROWEST: f32 = 0.05;

/// A handle, by the number of its point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Held {
    Point(usize),
    /// A new point after this one.
    Between(usize),
    /// How wide it is at this one, by the side to the left (-1) or to the right (1).
    Side(usize, f32),
}

/// A path as the document has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Path {
    component: usize,
    place: Affine3,
    path: Path3D,
    /// Whether something along it is as wide as it says.
    wide: bool,
}

/// A drag under way.
pub(super) struct Bend {
    index: usize,
    pub held: Held,
    /// The path as it was when it began.
    from: Path,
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
    plan: bool,
    /// Up and down, or all of it wider and not only this place.
    other: bool,
}

/// What a component of the engine has to have beside it, by its name and its kind.
pub(super) fn beside(kind: &str) -> Vec<(String, String)> {
    if ALONG.contains(&kind) { vec![("path".to_owned(), PATH.to_owned())] } else { vec![] }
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

/// Lays the path of an entity on what is there, with all its points. `height` says how high it goes over a place. Without a
/// path nothing happens.
pub(super) fn lay(document: &mut Document, index: usize, height: impl Fn(Vec3) -> Option<f32>) -> Result<(), String> {
    let Some(old) = Path::of(document, index).filter(|path| path.place.matrix3.determinant().abs() > 1.0e-9) else { return Ok(()) };
    let (mut new, back) = (old.clone(), old.place.inverse());
    for point in &mut new.path.points {
        let at = old.place.transform_point3(*point);
        if let Some(height) = height(at) {
            *point = (back.transform_point3(at.with_y(height)) * 100.0).round() / 100.0;
        }
    }
    new.write(&old, document, index)
}

/// Makes the path of an entity as wide as this, and where it is narrower or wider by itself by the same share.
pub(super) fn widen(document: &mut Document, index: usize, width: f32) -> Result<(), String> {
    let Some(old) = Path::of(document, index) else { return Ok(()) };
    let mut new = old.clone();
    let more = width / old.path.width.max(1.0e-6);
    new.path.widths.iter_mut().for_each(|wide| *wide = (*wide * more * 100.0).round() / 100.0);
    new.path.width = width;
    new.write(&old, document, index)
}

impl Path {
    /// `None` without a path, and for one whose points can't be read.
    pub fn of(document: &Document, index: usize) -> Option<Self> {
        let node = document.entities.get(index)?;
        let component = node.components.iter().position(|component| component.kind == PATH)?;
        let value = |key: &str| document::field_value(&node.components[component].fields, &document.source, &[key]);
        let usual = Path3D::default();
        let points = match value("points") {
            Some(text) => entries(text)?.into_iter().map(document::vector3).collect::<Option<Vec<_>>>()?,
            None => usual.points,
        };
        let widths = match value("widths") {
            Some(text) => entries(text)?.into_iter().map(document::number).collect::<Option<Vec<_>>>()?,
            None => vec![],
        };
        let width = value("width").and_then(document::number).unwrap_or(usual.width);
        let closed = value("closed").is_some_and(|text| text.trim() == "true");
        let is_sharp = value("corners").is_some_and(|text| text.trim() == "sharp");
        let corners = if is_sharp { PathCorners3D::Sharp } else { PathCorners3D::Smooth };
        let wide = node.components.iter().any(|component| WIDE.contains(&&*component.kind));
        Some(Self { component, place: document.world3(index).into(), path: Path3D { points, widths, width, closed, corners }, wide })
    }

    pub fn width(&self) -> f32 {
        self.path.width
    }

    pub fn corners(&self) -> PathCorners3D {
        self.path.corners
    }

    /// Its points in the world.
    pub fn places(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.path.points.iter().map(|point| self.place.transform_point3(*point))
    }

    pub fn line(&self) -> Option<Line> {
        Line::of(&self.path, self.place)
    }

    /// Where it goes through its points. One that is as good as the one before it has none.
    fn stations(&self, line: &Line) -> Vec<(usize, Cut)> {
        let (cuts, mut from) = (line.cuts(), 0);
        let mut found = vec![];
        for (number, point) in self.path.points.iter().enumerate() {
            let point = self.place.transform_point3(*point);
            if let Some(next) = cuts[from..].iter().position(|cut| cut.at.distance_squared(point) < 1.0e-6) {
                found.push((number, cuts[from + next]));
                from = (from + next + 1).min(cuts.len() - 1);
            }
        }
        found
    }

    /// Where its handles are. Whoever is under others comes first.
    fn grips(&self, line: &Line) -> Vec<(Held, Vec3)> {
        let (cuts, stations) = (line.cuts(), self.stations(line));
        // A closed one goes on from its last point to where it began.
        let ends = stations.iter().skip(1).map(|(_, cut)| cut.gone).chain(line.is_closed().then(|| line.length()));
        let between = stations.iter().zip(ends).map(|((number, cut), end)| {
            let half = (cut.gone + end) * 0.5;
            (Held::Between(*number), cuts[cuts.partition_point(|cut| cut.gone < half).min(cuts.len() - 1)].at)
        });
        let sides = stations.iter().filter(|_| self.wide).flat_map(|(number, cut)| {
            let side = cut.along.perp() * cut.half;
            [-1.0, 1.0].map(|sign| (Held::Side(*number, sign), cut.at + Vec3::new(side.x, 0.0, side.y) * sign))
        });
        let points = stations.iter().map(|(number, cut)| (Held::Point(*number), cut.at));
        between.chain(sides).chain(points).collect()
    }

    /// The same path with its entity somewhere else.
    pub fn at(self, world: glam::Affine3A) -> Self {
        Self { place: world.into(), ..self }
    }

    pub fn on_plan_edge(mut self, height: f32) -> Self {
        self.place.translation = self.place.transform_point3(Vec3::Y * height);
        self.path.points.iter_mut().for_each(|point| point.y = 0.0);
        self.wide = false;
        self
    }

    /// Where the handles of its entity stand: in the middle of its way, and neither on a point nor halfway between two, because
    /// these have handles of their own.
    pub fn grip(&self) -> Option<Vec3> {
        let line = self.line()?;
        let (cuts, stations) = (line.cuts(), self.stations(&line));
        let first = stations.len().checked_sub(2)? / 2;
        let (from, to) = (stations[first].1.gone, stations[first + 1].1.gone);
        let wanted = from + (to - from) * 0.25;
        Some(cuts[cuts.partition_point(|cut| cut.gone < wanted).min(cuts.len() - 1)].at)
    }

    /// Its handles in the viewport, as things to pull at that a program knows by `id`.
    pub fn handles<Id: Copy + PartialEq>(&self, sight: &CameraSight, theme: &Theme, into: &mut Handles<Id>, id: impl Fn(Held) -> Id) {
        let Some(line) = self.line() else { return };
        let stations = self.stations(&line);
        for (held, at) in self.grips(&line) {
            let Some(at) = sight.on_screen(at) else { continue };
            let (name, knob, size, ink) = match held {
                Held::Point(number) => (format!("Point {}", number + 1), Knob::Round, POINT, theme.text),
                Held::Between(number) => (format!("New Point After {}", number + 1), Knob::Round, BETWEEN, theme.text.with_alpha(0.6)),
                Held::Side(number, _) => {
                    let width = stations.iter().find(|(index, _)| *index == number).map_or(self.width(), |(_, cut)| cut.half * 2.0);
                    (format!("Width at Point {}: {width:.2} m", number + 1), Knob::Diamond, SIDE, theme.accent)
                }
            };
            into.push(Handle { id: id(held), name: name.into(), form: HandleForm::Knob { at, knob, size }, ink, cursor: Cursor::Grab });
        }
    }

    /// The handle under a point of the window.
    pub fn pick(&self, sight: &CameraSight, point: Vec2) -> Option<Held> {
        let mut handles = Handles::default();
        self.handles(sight, &Theme::default(), &mut handles, |held| held);
        handles.at(point).map(|handle| handle.id)
    }

    /// The path after a handle was pulled, and what there is to say of it.
    fn pulled(&self, held: Held, how: How, sight: &CameraSight) -> Option<(Self, String)> {
        let grips = self.grips(&self.line()?);
        let from = grips.iter().find(|(other, _)| *other == held)?.1;
        let mut after = self.clone();
        let Path3D { points, widths, width, closed, .. } = &mut after.path;
        let (Held::Point(number) | Held::Between(number)) = held else {
            let Held::Side(number, _) = held else { return None };
            let cut = self.stations(&self.line()?).into_iter().find(|(other, _)| *other == number)?.1;
            let away = plane_meets(how.ray, from, Vec3::Y)? - cut.at;
            let half = Vec2::new(away.x, away.z).dot(cut.along.perp()).abs();
            // The scale of the entity makes it wider too.
            let wide = half * 2.0 / self.place.matrix3.x_axis.length().max(1.0e-6);
            let wide = stepped(wide, how.grid.map(|_| STEP));
            let whole = |metres: f32| (metres * 100.0).round() / 100.0;
            if how.other {
                let now = widths.get(number).copied().unwrap_or(*width).max(*width * NARROWEST).max(1.0e-6);
                let more = wide.max(STEP) / now;
                for one in widths.iter_mut().chain([&mut *width]) {
                    *one = whole(*one * more).max(0.01);
                }
            } else {
                if widths.len() <= number {
                    widths.resize(number + 1, *width);
                }
                widths[number] = whole(wide.max(*width * NARROWEST));
            }
            let stored = widths.get(number).copied().unwrap_or(*width);
            return Some((after, format!("{stored:.2} m wide")));
        };
        let to = if how.plan {
            let normal = self.place.matrix3.z_axis.cross(self.place.matrix3.x_axis).try_normalize()?;
            let at = self.place.inverse().transform_point3(plane_meets(how.ray, from, normal)?);
            self.place.transform_point3(Vec3::new(stepped(at.x, how.grid), 0.0, stepped(at.z, how.grid)))
        } else if how.other {
            // Along a line that stands upright on the point, as it is seen from here.
            let faces = (from - how.ray.0).with_y(0.0).try_normalize()?;
            from.with_y(stepped(plane_meets(how.ray, from, faces)?.y, how.grid))
        } else {
            let to = how.ground.map(|ground| ground + Vec3::Y * ABOVE_GROUND).or_else(|| plane_meets(how.ray, from, Vec3::Y))?;
            Vec3::new(stepped(to.x, how.grid), to.y, stepped(to.z, how.grid))
        };
        if to.distance(sight.camera().position) > FAR || self.place.matrix3.determinant().abs() < 1.0e-9 {
            return None;
        }
        let own = (self.place.inverse().transform_point3(to) * 100.0).round() / 100.0;
        let number = if let Held::Point(number) = held {
            points[number] = own;
            number
        } else {
            points.insert(number + 1, own);
            if widths.len() > number {
                // Behind the last point of a closed one comes the first.
                let next = if number + 2 == points.len() { 0 } else { number + 1 };
                let next = widths.get(next).copied().unwrap_or(*width);
                widths.insert(number + 1, ((widths[number] + next) * 50.0).round() / 100.0);
            }
            number + 1
        };
        // Pulled over one beside it, it is gone.
        let seen = |at: usize| sight.on_screen(self.place.transform_point3(points[at]));
        let (last, round) = (points.len() - 1, closed.then_some(points.len() - 1));
        let beside = [number.checked_sub(1).or(round), Some(number + 1).filter(|next| *next <= last).or(round.map(|_| 0))];
        let meets_one = beside.into_iter().flatten().any(|other| {
            seen(number).zip(seen(other)).is_some_and(|(own, other)| own.distance(other) < NEAR)
        });
        if meets_one && points.len() > if *closed { 3 } else { 2 } {
            points.remove(number);
            if number < widths.len() {
                widths.remove(number);
            }
            return Some((after, "Without this point".to_owned()));
        }
        Some((after, format!("{:.2}, {:.2}, {:.2} m", to.x, to.y, to.z)))
    }

    /// Writes what is another here than there.
    fn write(&self, old: &Self, document: &mut Document, index: usize) -> Result<(), String> {
        let list = |entries: Vec<String>| format!("[{}]", entries.join(", "));
        if self.path.points != old.path.points {
            let points = list(self.path.points.iter().map(|point| document::triple(*point)).collect());
            document.preview_field(index, Some(self.component), "points", points)?;
        }
        if self.path.widths != old.path.widths {
            let widths = list(self.path.widths.iter().map(f32::to_string).collect());
            document.preview_field(index, Some(self.component), "widths", widths)?;
        }
        if self.path.width != old.path.width {
            document.preview_field(index, Some(self.component), "width", self.path.width.to_string())?;
        }
        Ok(())
    }

    /// Its sides or its middle, and arrows that say where to.
    pub fn shapes(&self, theme: &Theme) -> Vec<Shape> {
        let Some(line) = self.line() else { return vec![] };
        let cuts = line.cuts();
        let shown: Vec<&Cut> = cuts.iter().step_by(cuts.len().div_ceil(SHOWN)).chain(cuts.last()).collect();
        let edges = if self.wide { &[-1.0, 1.0][..] } else { &[0.0] }.iter().map(|sign| {
            let edge = |cut: &&Cut| {
                let side = cut.along.perp() * cut.half * *sign;
                cut.at + Vec3::new(side.x, 0.0, side.y)
            };
            Shape::new(Form::Line { places: shown.iter().map(edge).collect(), is_closed: false }).lined(1.5, theme.accent)
        });
        let arrows = shown.iter().skip(2).step_by(ARROWS).map(|cut| {
            let long = if self.wide { cut.half * 0.5 } else { 0.4 };
            let along = Vec3::new(cut.along.x, 0.0, cut.along.y) * long;
            let side = Vec3::new(-along.z, 0.0, along.x) * 0.5;
            let places = vec![cut.at - side, cut.at + along, cut.at + side];
            Shape::new(Form::Line { places, is_closed: false }).lined(1.5, theme.accent.with_alpha(0.6))
        });
        edges.chain(arrows).collect()
    }
}

impl EngineWorkspaceView {
    /// The path that is chosen, while its handles are out.
    pub(super) fn chosen_path(&self) -> Option<(usize, Path)> {
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = document.entities.get(index)?;
        if node.locked(&document.source) {
            return None;
        }
        let is_way = node.component("River3D").is_none()
            && node.component("FloorPlan3D").is_none()
            && self.chosen().len() == 1
            && !self.running;
        if self.viewport.tool != Tool::Rect && !(is_way && self.viewport.tool == Tool::Move) {
            return None;
        }
        Some((index, Path::of(document, index)?))
    }

    /// Takes hold of a handle of the path that is chosen, if one is under the pointer.
    pub(super) fn grab_path(&mut self, point: Vec2, area: Rect) -> bool {
        let plan = self.view3d.get_mut().as_ref().and_then(|view| view.plan.as_ref()).map(|panel| panel.corner_height());
        let chosen = match plan {
            Some(Some(height)) => self.document.as_ref().zip(self.selected()).and_then(|(document, index)| {
                Some((index, Path::of(document, index)?.on_plan_edge(height)))
            }),
            Some(None) => None,
            None => self.chosen_path(),
        };
        let Some((index, path)) = chosen else { return false };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return false };
        let Some(held) = path.pick(&view.stage.sight(area), point) else { return false };
        let (before, revision) = (document.source.clone(), document.revision());
        view.bend = Some(Bend { index, held, from: path, before, revision, says: String::new() });
        if plan.is_some() {
            preview_plan_corner(view, index);
        }
        true
    }

    /// Goes on with the drag of a path. `false` when there is none. `free` leaves the grid out, and `other` goes up and down, or
    /// makes all of it wider.
    pub(super) fn bend_path(&mut self, point: Vec2, area: Rect, free: bool, other: bool) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let Some(bend) = &mut view.bend else { return false };
        if bend.revision != document.revision() {
            view.bend = None;
            horizon::components3d::end_building_preview(&mut view.scene.world);
            return true;
        }
        let sight = view.stage.sight(area);
        let ray = sight.ray(point);
        let floor_plan = document.entities[bend.index].component(super::floor_plan::PLAN).is_some();
        let ground = if floor_plan { None } else {
            view.scene.world.resources.get::<Physics3D>()
                .and_then(|physics| physics.raycast(ray.0, ray.1, FAR, Filter::default())).map(|hit| hit.point)
        };
        let how = How {
            ray, ground, grid: view.grid.filter(|_| !free), plan: floor_plan, other,
        };
        let Some((mut path, says)) = bend.from.pulled(bend.held, how, &sight) else { return true };
        if floor_plan {
            for point in &mut path.path.points { point.y = 0.0; }
        }
        // From the text it began with, so that a point that was gone for a moment is there again.
        document.cancel_edit(bend.before.clone());
        let result = path.write(&bend.from, document, bend.index).and_then(|_| {
            if floor_plan { remap_plan_openings(document, bend.index, bend, &path) } else { Ok(()) }
        });
        (bend.says, bend.revision) = (says, document.revision());
        let index = bend.index;
        if floor_plan && result.is_ok() {
            view.scene.read(document);
            preview_plan_corner(view, index);
        }
        self.hover = Some(point);
        self.result(result);
        true
    }

    /// Lets go of the path. The whole drag is one step of undo, or nothing if it is not kept. `false` when there was none.
    pub(super) fn end_bend(&mut self, keep: bool) -> bool {
        let Some(view) = self.view3d.get_mut().as_mut() else { return false };
        let Some(bend) = view.bend.take() else { return false };
        horizon::components3d::end_building_preview(&mut view.scene.world);
        if let Some(document) = self.document.as_mut().filter(|document| document.revision() == bend.revision) {
            if keep { document.finish_edit(bend.before) } else { document.cancel_edit(bend.before) }
        }
        true
    }
}

fn preview_plan_corner(view: &mut Viewport3D, index: usize) {
    if let Some(id) = view.scene.id_of(index)
        && let Some(plan) = horizon::components3d::floor_plan(&view.scene.world, id)
    {
        horizon::components3d::preview_plan(&mut view.scene.world, id, plan);
    }
}

fn remap_plan_openings(document: &mut Document, index: usize, old: &Bend, new: &Path) -> Result<(), String> {
    let before = &old.from.path.points;
    let after = &new.path.points;
    let count = before.len();
    let missing = super::floor_plan::MISSING_WALL;
    match old.held {
        Held::Point(at) if after.len() < count => {
            let previous = (at + count - 1) % count;
            super::floor_plan::remap_openings(document, index, missing as usize, |wall, distance| {
                let wall = wall as usize;
                if wall == at || wall == previous { (missing, distance) }
                else { ((wall - usize::from(wall > at)) as u32, distance) }
            })
        }
        Held::Between(at) if after.len() > count => {
            let edge = before[(at + 1) % count] - before[at];
            let split = (after[at + 1] - before[at]).dot(edge.normalize_or_zero()).clamp(0.0, edge.length());
            super::floor_plan::remap_openings(document, index, missing as usize, |wall, distance| {
                let wall = wall as usize;
                if wall == at && distance > split { ((at + 1) as u32, distance - split) }
                else { ((wall + usize::from(wall > at)) as u32, distance) }
            })
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use horizon::scene_view::ViewCamera;

    use super::*;

    const AREA: Rect = Rect::new(240.0, 60.0, 1280.0, 720.0);

    fn document(fields: &str) -> Document {
        let source = format!("scene 3d\nentity Brook {{\n    position: (10, 0, 0),\n    River3D river {{}},\n    Path3D path {{\n{fields}    }},\n}}\n");
        Document::parse("Test.scene.hor".into(), source).unwrap()
    }

    #[test]
    fn splitting_then_removing_a_plan_point_remaps_its_openings() {
        let source = "scene 3d\nentity House {\n    Path3D outline { points: [(0, 0, 0), (8, 0, 0), (8, 0, 5), (0, 0, 5)], closed: true, corners: sharp },\n    FloorPlan3D plan {},\n    entity Near { Opening3D door { wall: 0, along: 2 } },\n    entity Far { Opening3D door { wall: 0, along: 6 } },\n    entity Next { Opening3D door { wall: 1, along: 1 } },\n}\n";
        let mut document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let original = Path::of(&document, 0).unwrap();
        let mut split = original.clone();
        split.path.points.insert(1, Vec3::X * 4.0);
        let split_bend = Bend {
            index: 0,
            held: Held::Between(0),
            from: original.clone(),
            before: source.into(),
            revision: document.revision(),
            says: String::new(),
        };
        split.write(&original, &mut document, 0).unwrap();
        remap_plan_openings(&mut document, 0, &split_bend, &split).unwrap();
        document.finish_edit(split_bend.before);
        let placement = |doc: &Document, child: usize| {
            let values = &doc.entities[child].components[0].fields;
            let read = |name| super::super::document::field_value(values, &doc.source, &[name])
                .and_then(super::super::document::number).unwrap();
            (read("wall") as u32, read("along"))
        };
        assert_eq!(placement(&document, 1), (0, 2.0));
        assert_eq!(placement(&document, 2), (1, 2.0));
        assert_eq!(placement(&document, 3), (2, 1.0));

        let before = document.source.clone();
        let remove = Bend {
            index: 0,
            held: Held::Point(1),
            from: split.clone(),
            before: before.clone(),
            revision: document.revision(),
            says: String::new(),
        };
        original.write(&split, &mut document, 0).unwrap();
        remap_plan_openings(&mut document, 0, &remove, &original).unwrap();
        document.finish_edit(before.clone());
        assert!(placement(&document, 1).0 > 4);
        assert!(placement(&document, 2).0 > 4);
        assert_eq!(placement(&document, 3), (1, 1.0));
        document.undo();
        assert_eq!(document.source, before);
        document.undo();
        assert_eq!(document.source, source);
    }

    /// Pulls a handle from where it is to a place of the world.
    fn pull(document: &mut Document, held: Held, to: Vec3, other: bool, grid: Option<f32>) -> String {
        let eye = ViewCamera::towards(Vec3::new(10.0, 30.0, 25.0), Vec3::new(10.0, 0.0, 0.0)).sight(AREA);
        let path = Path::of(document, 0).expect("a path that can be read");
        let at = path.grips(&path.line().unwrap()).into_iter().find(|(own, _)| *own == held).expect("the handle").1;
        let on = eye.on_screen(at).expect("in sight");
        assert_eq!(path.pick(&eye, on + Vec2::new(3.0, 0.0)), Some(held));
        let ray = eye.ray(eye.on_screen(to).expect("in sight"));
        let how = How { ray, ground: None, grid, plan: false, other };
        let (after, says) = path.pulled(held, how, &eye).expect("it can be pulled there");
        after.write(&path, document, 0).unwrap();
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
        let at_point = pull(&mut river, Held::Side(1, 1.0), Vec3::new(10.0, 0.0, 3.02), false, Some(0.5));
        assert_eq!(at_point, "6.00 m wide");
        assert!(river.source.contains("widths: [4, 6]") && !river.source.contains("width: "), "{}", river.source);
        let all = pull(&mut river, Held::Side(0, -1.0), Vec3::new(2.0, 0.0, -5.02), true, Some(0.5));
        assert_eq!(all, "10.00 m wide");
        assert!(river.source.contains("width: 10") && river.source.contains("widths: [10, 15]"), "{}", river.source);
    }

    #[test]
    fn a_closed_path_goes_on_from_its_last_point_to_the_first() {
        let text = "        points: [(-8, 0, 0), (8, 0, 0), (0, 0, 9)],\n        widths: [2, 4, 6],\n        closed: true,\n";
        let mut round = document(text);
        let path = Path::of(&round, 0).unwrap();
        let handles = path.grips(&path.line().unwrap());
        assert_eq!(handles.iter().filter(|(held, _)| matches!(held, Held::Between(_))).count(), 3);
        // Three points are the fewest, so one that meets another stays.
        pull(&mut round, Held::Point(2), Vec3::new(2.0, 0.0, 0.0), false, Some(1.0));
        assert!(round.source.contains("points: [(-8, 0, 0), (8, 0, 0), (-8, 0, 0)]"), "{}", round.source);

        let mut round = document(text);
        pull(&mut round, Held::Between(2), Vec3::new(3.0, 0.0, 6.0), false, Some(1.0));
        assert!(round.source.contains("points: [(-8, 0, 0), (8, 0, 0), (0, 0, 9), (-7, 0, 6)]"), "{}", round.source);
        assert!(round.source.contains("widths: [2, 4, 6, 4]"), "{}", round.source);
        assert_eq!(pull(&mut round, Held::Point(3), Vec3::new(2.0, 0.0, 0.0), false, Some(1.0)), "Without this point");
        assert!(round.source.contains("points: [(-8, 0, 0), (8, 0, 0), (0, 0, 9)]") && round.source.contains("widths: [2, 4, 6]"));
    }

    #[test]
    fn only_what_is_along_it_gives_it_sides() {
        let source = "scene 3d\nentity Round {\n    Path3D path {},\n}\n";
        let path = Path::of(&Document::parse("Test.scene.hor".into(), source.into()).unwrap(), 0).unwrap();
        let handles = path.grips(&path.line().unwrap());
        assert!(handles.iter().all(|(held, _)| !matches!(held, Held::Side(..))) && handles.len() == 3);
    }

    #[test]
    fn the_handles_of_the_entity_are_on_its_way_and_beside_those_of_the_points() {
        let river = document("        points: [(40, 1, 0), (50, 1, 0), (60, 1, 0), (70, 1, 0)],\n");
        let path = Path::of(&river, 0).unwrap();
        let grip = path.grip().unwrap();
        // Its points are counted from the entity, which is 10 m along. So the middle of its way is between 60 and 70.
        assert!((grip - Vec3::new(62.5, 1.0, 0.0)).length() < 1.0, "{grip}");
        let nearest = path.grips(&path.line().unwrap()).into_iter().map(|(_, at)| at.distance(grip)).fold(f32::MAX, f32::min);
        assert!(nearest > 1.0, "one of the path's own handles is {nearest} m from it");
    }

    #[test]
    fn what_cannot_be_read_has_no_handles() {
        for text in ["        points: [(1, 2), (3, 4)],\n", "        points: course,\n", "        widths: [wide],\n"] {
            assert_eq!(Path::of(&document(text), 0), None, "{text}");
        }
        let usual = Path::of(&document(""), 0).unwrap();
        assert_eq!((usual.path.points.len(), usual.grips(&usual.line().unwrap()).len()), (2, 7));
        let still = Path::of(&document("        points: [(1, 0, 0)],\n"), 0).unwrap();
        assert!(still.line().is_none() && still.pick(&ViewCamera::default().sight(AREA), AREA.center()).is_none());
    }


    #[test]
    fn a_dragged_plan_corner_updates_the_door_while_the_preview_is_open() {
        use super::super::script_saved_tests::Shown;

        let root = tempfile::tempdir().unwrap();
        let source = "scene 3d\nentity House {\n    Path3D outline { points: [(0, 0, 0), (8, 0, 0), (8, 0, 5), (0, 0, 5)], closed: true, corners: sharp },\n    FloorPlan3D plan { roof: gable },\n    entity Door { Opening3D door { wall: 0, along: 2 } },\n}\n";
        let mut shown = Shown::new(source);
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        let view = shown.view_mut();
        view.follow_plan();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let eye = ViewCamera::towards(Vec3::new(-4.0, 14.0, -12.0), Vec3::new(3.0, 0.0, 2.0));
        let sight = eye.sight(AREA);
        viewport.stage.camera = eye;
        let ground = sight.on_screen(Vec3::ZERO).unwrap();
        assert!(!view.grab_path(ground, AREA));
        let top = Vec3::Y * 3.0;
        let from = sight.on_screen(top).unwrap();
        let to = sight.on_screen(top + Vec3::NEG_Z).unwrap();
        assert!(view.grab_path(from, AREA));
        assert!(view.bend_path(to, AREA, true, false));
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        horizon::components3d::show_buildings(&mut viewport.scene.world);
        let door = viewport.scene.id_of(1).unwrap();
        let position = viewport.scene.world.entity(door).unwrap().transform3d().unwrap().position;
        assert!((position.z + 0.75).abs() < 0.02, "{position}");
        assert!(view.end_bend(false));
        assert_eq!(view.document.as_ref().unwrap().source, source);
    }
}
