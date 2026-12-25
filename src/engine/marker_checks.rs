//! What is wrong with the markers of a scene: one that stands in a wall, below the ground or in the air, two in the same
//! place, a trigger that nobody listens to, and a value that `@needs` asks for and no marker has.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use hidl_compiler::markers::Shape;
use horizon::scene::EntityId;

use super::EngineWorkspaceView;
use super::markers3d::{Mark, Marks};
use super::viewport3d::{Viewport3D, shifted};

/// Two of a kind that are closer than this stand in the same place.
const TOGETHER: f32 = 0.3;
/// A figure may stand so far above or in the ground.
const STEP: f32 = 0.3;
/// Where the body of a figure must not be in something.
const BODY: [f32; 3] = [0.5, 1.0, 1.6];
/// How long the scene has to be left alone before it is looked through.
const RESTS: Duration = Duration::from_millis(300);
/// How long one turn may take, so that the view goes on.
const TURN: Duration = Duration::from_millis(3);
/// How far around a marker is looked for a free place, in metres.
const RINGS: [f32; 7] = [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0];
const WAYS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Fault {
    InWall,
    BelowGround,
    /// So many metres over what is below it. Infinite over nothing.
    InAir(f32),
    /// It stands where another one of its kind does.
    Twice(String),
    NobodyListens,
}

impl Fault {
    /// In a word or two, for the list.
    pub fn short(&self) -> String {
        match self {
            Self::InWall => "In a wall".into(),
            Self::BelowGround => "Below the ground".into(),
            Self::InAir(high) if high.is_finite() => format!("{high:.1} m in the air"),
            Self::InAir(_) => "Over nothing".into(),
            Self::Twice(other) => format!("Same place as {other}"),
            Self::NobodyListens => "Nobody listens".into(),
        }
    }

    pub fn says(&self) -> String {
        let why = match self {
            Self::InWall => "Somebody who starts here is inside something solid".into(),
            Self::BelowGround => "Nothing is below it, and the ground is above it".into(),
            Self::InAir(high) if high.is_finite() => format!("Somebody who starts here falls {high:.1} m"),
            Self::InAir(_) => "Somebody who starts here falls and never lands".into(),
            Self::Twice(other) => format!("It stands where {other} does"),
            Self::NobodyListens => {
                "It has no behaviour, and no script asks for its kind, so nothing happens when somebody comes".into()
            }
        };
        self.fix().map_or(why.clone(), |fix| format!("{why}. Click to {fix}"))
    }

    /// What a click does about it.
    pub fn fix(&self) -> Option<&'static str> {
        match self {
            Self::InWall => Some("move it out"),
            Self::BelowGround | Self::InAir(0.0..f32::INFINITY) => Some("set it on the ground"),
            Self::InAir(_) => Some("move it over the ground"),
            Self::Twice(_) => Some("move it aside"),
            Self::NobodyListens => None,
        }
    }
}

/// Where a vertical line goes through the surface of something.
#[derive(Clone, Copy, Debug)]
struct Cross {
    y: f32,
    /// Whether the surface looks up there.
    up: bool,
    solid: u32,
}

/// Goes through everything solid of a scene for the columns above and below a number of points.
struct Work {
    points: Vec<Vec3>,
    /// The points in each square of a metre.
    cells: HashMap<(i32, i32), Vec<u32>>,
    columns: Vec<Vec<Cross>>,
    left: Vec<EntityId>,
    /// Whether each of what was gone through is wider than it is high, as a ground is.
    flat: Vec<bool>,
}

fn cell(at: Vec3) -> (i32, i32) {
    (at.x.floor() as i32, at.z.floor() as i32)
}

impl Work {
    fn new(points: Vec<Vec3>, solids: Vec<EntityId>) -> Self {
        let mut cells: HashMap<_, Vec<u32>> = HashMap::new();
        for (number, at) in points.iter().enumerate() {
            cells.entry(cell(*at)).or_default().push(number as u32);
        }
        Self { columns: vec![vec![]; points.len()], points, cells, left: solids, flat: vec![] }
    }

    /// The points that a box has below or above it.
    fn over(&self, low: Vec3, high: Vec3) -> Vec<u32> {
        let (from, to) = (cell(low), cell(high));
        let is_in = |number: &u32| {
            let at = self.points[*number as usize];
            at.x >= low.x - 0.01 && at.x <= high.x + 0.01 && at.z >= low.z - 0.01 && at.z <= high.z + 0.01
        };
        let squares = (i64::from(to.0) - i64::from(from.0) + 1) * (i64::from(to.1) - i64::from(from.1) + 1);
        if squares > self.cells.len() as i64 {
            return (0..self.points.len() as u32).filter(is_in).collect();
        }
        let squares = (from.0..=to.0).flat_map(|x| (from.1..=to.1).map(move |z| (x, z)));
        squares.filter_map(|square| self.cells.get(&square)).flatten().copied().filter(is_in).collect()
    }

    /// Adds one solid with these triangles.
    fn add(&mut self, low: Vec3, high: Vec3, triangles: impl Iterator<Item = [Vec3; 3]>) {
        let solid = self.flat.len() as u32;
        let size = high - low;
        self.flat.push(size.x.min(size.z) > size.y * 2.0);
        for [a, b, c] in triangles {
            let (least, most) = (a.min(b).min(c), a.max(b).max(c));
            for number in self.over(least, most) {
                // A point on an edge would count twice or not at all, so all stand a little beside it.
                let at = self.points[number as usize] + Vec3::new(0.000_71, 0.0, 0.001_13);
                let cross = |a: Vec3, b: Vec3| (b.x - a.x) * (at.z - a.z) - (b.z - a.z) * (at.x - a.x);
                let (u, v, w) = (cross(b, c), cross(c, a), cross(a, b));
                let area = u + v + w;
                let is_inside = (u >= 0.0 && v >= 0.0 && w >= 0.0) || (u <= 0.0 && v <= 0.0 && w <= 0.0);
                if !is_inside || area.abs() < 1e-9 {
                    continue;
                }
                let y = (a.y * u + b.y * v + c.y * w) / area;
                self.columns[number as usize].push(Cross { y, up: area < 0.0, solid });
            }
        }
    }

    /// Goes on until `until`. Whether all is done.
    fn go(&mut self, view: &Viewport3D, until: Option<Instant>) -> bool {
        while let Some(id) = self.left.pop() {
            if let Some((low, high)) = view.box_of(id)
                && !self.over(low, high).is_empty()
            {
                self.add(low, high, view.triangles(id, Vec3::ZERO).into_iter());
            }
            if until.is_some_and(|until| Instant::now() > until) {
                break;
            }
        }
        self.left.is_empty()
    }

    /// The solid that has the body of a figure in it.
    fn holds(&self, column: &[Cross], foot: f32) -> Option<u32> {
        let mut solids: Vec<_> = column.iter().map(|cross| cross.solid).collect();
        solids.sort_unstable();
        solids.dedup();
        solids.into_iter().find(|solid| {
            let own = || column.iter().filter(|cross| cross.solid == *solid);
            BODY.iter().any(|high| {
                let at = foot + high;
                let (above, below) = (own().filter(|cross| cross.y > at).count(), own().filter(|cross| cross.y <= at).count());
                // A mesh that isn't closed has an inside only by chance.
                above % 2 == 1 && below % 2 == 1
            })
        })
    }

    fn judge(&self, column: &[Cross], foot: f32) -> Option<Fault> {
        let ups = || column.iter().filter(|cross| cross.up).map(|cross| cross.y);
        if let Some(solid) = self.holds(column, foot) {
            return Some(if self.flat[solid as usize] { Fault::BelowGround } else { Fault::InWall });
        }
        let below = ups().filter(|y| *y <= foot + STEP).fold(f32::NEG_INFINITY, f32::max);
        if below == f32::NEG_INFINITY && ups().any(|y| y > foot) {
            return Some(Fault::BelowGround);
        }
        (foot - below > STEP).then_some(Fault::InAir(foot - below))
    }

    /// The nearest height at which somebody can stand in a column.
    fn stand(&self, column: &[Cross], foot: f32) -> Option<f32> {
        let mut ups: Vec<_> = column.iter().filter(|cross| cross.up).map(|cross| cross.y).collect();
        ups.sort_by(|a, b| (a - foot).abs().total_cmp(&(b - foot).abs()));
        ups.into_iter().find(|y| self.judge(column, *y).is_none())
    }
}

/// The faults of all markers, looked for while nothing else happens.
#[derive(Default)]
pub(super) struct Checks {
    /// The revisions of the document and of the names that were looked at, and since when they are the same.
    made_of: Option<((u64, u64), Instant)>,
    work: Option<(Work, Vec<EntityId>)>,
    is_done: bool,
    faults: HashMap<EntityId, Vec<Fault>>,
    /// Another number for each result.
    pub revision: u64,
}

impl Checks {
    pub fn of(&self, id: EntityId) -> &[Fault] {
        self.faults.get(&id).map_or(&[], |faults| &**faults)
    }

    pub fn count(&self) -> usize {
        self.faults.len()
    }

    pub fn is_done(&self) -> bool {
        self.is_done
    }
}

/// Those of a kind that stand in the same place as one before them.
fn twice<'a>(marks: impl Iterator<Item = (&'a Mark, Vec3)>) -> Vec<(EntityId, String)> {
    let mut squares: HashMap<(&str, (i32, i32)), Vec<(&Mark, Vec3)>> = HashMap::new();
    let mut out = vec![];
    for (mark, at) in marks {
        let Some(kind) = mark.kind.as_deref() else { continue };
        let (x, z) = cell(at);
        let around = (x - 1..=x + 1).flat_map(|x| (z - 1..=z + 1).map(move |z| (x, z)));
        let near = around.filter_map(|square| squares.get(&(kind, square))).flatten();
        let other = near.into_iter().find(|(_, other)| other.distance(at) < TOGETHER).map(|(mark, _)| mark.name.clone());
        out.extend(other.map(|other| (mark.id, other)));
        squares.entry((kind, (x, z))).or_default().push((mark, at));
    }
    out
}

/// The values of a field that `@needs` asks for and nobody has.
pub(super) fn missing<'a>(wanted: &'a [String], there: impl Iterator<Item = String>) -> Vec<&'a str> {
    let there: HashSet<String> = there.collect();
    wanted.iter().filter(|value| !there.contains(*value)).map(|value| &**value).collect()
}

fn all_of(marks: &Marks) -> impl Iterator<Item = (&Mark, Vec3)> {
    marks.all().map(|(mark, place)| (mark, Vec3::from(place.translation)))
}

impl EngineWorkspaceView {
    /// Looks a little further. Whether it wants to go on.
    pub(super) fn check_marks(&mut self) -> bool {
        let Some(document) = &self.document else { return false };
        let of = (document.revision(), self.names.revision);
        let held = self.view3d.borrow();
        let Some(view) = held.as_ref() else { return false };
        let marks = self.marks.get_mut();
        if !marks.is_of(of) || view.is_held() {
            return true;
        }
        let checks = &mut self.checks;
        let since = match checks.made_of {
            Some((made_of, since)) if made_of == of => since,
            _ => {
                (checks.made_of, checks.work, checks.is_done) = (Some((of, Instant::now())), None, false);
                return true;
            }
        };
        if checks.is_done {
            return false;
        }
        if since.elapsed() < RESTS || !view.has_its_models() {
            return true;
        }
        let (work, ids) = checks.work.get_or_insert_with(|| {
            let figures = all_of(marks).filter(|(mark, _)| mark.shape == Shape::Figure);
            let (ids, points): (Vec<_>, Vec<_>) = figures.map(|(mark, at)| (mark.id, at)).unzip();
            let solids = if ids.is_empty() { vec![] } else { view.grounds() };
            (Work::new(points, solids), ids)
        });
        if !work.go(view, Some(Instant::now() + TURN)) {
            return true;
        }
        let mut faults: HashMap<EntityId, Vec<Fault>> = HashMap::new();
        // In a scene without anything solid nobody can say where the ground is.
        if view.has_grounds() {
            for (number, id) in ids.iter().enumerate() {
                let fault = work.judge(&work.columns[number], work.points[number].y);
                faults.entry(*id).or_default().extend(fault);
            }
        }
        for (id, other) in twice(all_of(marks)) {
            faults.entry(id).or_default().push(Fault::Twice(other));
        }
        let mut heard = HashSet::new();
        view.sight().scene.each(&mut |node| {
            if node.kinds().any(|kind| self.behaviours.contains_key(kind)) {
                heard.insert(node.id);
            }
        });
        for (mark, _) in all_of(marks).filter(|(mark, _)| mark.shape == Shape::Volume && !heard.contains(&mark.id)) {
            if mark.kind.as_deref().is_some_and(|kind| !self.names.index.asks_kind(kind)) {
                faults.entry(mark.id).or_default().push(Fault::NobodyListens);
            }
        }
        faults.retain(|_, faults| !faults.is_empty());
        (checks.faults, checks.work, checks.is_done) = (faults, None, true);
        checks.revision += 1;
        false
    }

    /// Moves markers to where nothing is wrong with them any more, all of them as one step back.
    pub(super) fn mend_marks(&mut self, ids: &[EntityId]) {
        let result = self.mended(ids);
        self.result(result);
    }

    fn mended(&mut self, ids: &[EntityId]) -> Result<(), String> {
        let Some(document) = &mut self.document else { return Ok(()) };
        let held = self.view3d.borrow();
        let Some(view) = held.as_ref() else { return Ok(()) };
        let marks = self.marks.get_mut();
        let (mut places, mut stuck, mut inside) = (vec![], vec![], 0);
        // Where those of each kind stand by now, so that two that go aside don't meet again.
        let mut standing: HashMap<EntityId, (Option<String>, Vec3)> =
            all_of(marks).map(|(mark, at)| (mark.id, (mark.kind.clone(), at))).collect();
        for (mark, at) in all_of(marks).filter(|(mark, _)| ids.contains(&mark.id)) {
            let faults = self.checks.of(mark.id);
            let goes_aside = faults.iter().any(|fault| matches!(fault, Fault::Twice(_)));
            if faults.iter().all(|fault| fault.fix().is_none()) {
                continue;
            }
            // What a prefab brings along can only be moved there.
            if view.sight().scene.id_of(mark.index) != Some(mark.id) {
                inside += 1;
                continue;
            }
            let others: Vec<_> = (standing.iter())
                .filter(|(id, (kind, _))| **id != mark.id && *kind == mark.kind)
                .map(|(_, (_, at))| *at)
                .collect();
            let is_figure = mark.shape == Shape::Figure;
            match free_place(view, at, goes_aside, is_figure, &others) {
                Some(place) => {
                    places.extend(shifted(document, mark.index, place - at));
                    standing.insert(mark.id, (mark.kind.clone(), place));
                }
                None => stuck.push(mark.name.clone()),
            }
        }
        drop(held);
        if !places.is_empty() {
            document.set_places(&places, true)?;
        }
        match stuck.first() {
            Some(name) if stuck.len() == 1 => Err(format!("There is no free place around {name}.")),
            Some(name) => Err(format!("There is no free place around {name} and {} more.", stuck.len() - 1)),
            None if inside > 0 => Err("What belongs to a prefab is moved in the prefab. Open it first.".into()),
            None => Ok(()),
        }
    }
}

/// The nearest place to `at` where somebody can stand and none of `others` is.
fn free_place(view: &Viewport3D, at: Vec3, goes_aside: bool, is_figure: bool, others: &[Vec3]) -> Option<Vec3> {
    let ways = (0..WAYS).map(|way| Vec2::from_angle(way as f32 / WAYS as f32 * std::f32::consts::TAU));
    let around = RINGS.iter().flat_map(|far| ways.clone().map(move |way| at + Vec3::new(way.x, 0.0, way.y) * *far));
    let points: Vec<_> = [at].into_iter().filter(|_| !goes_aside).chain(around).collect();
    let is_free = |place: &Vec3| others.iter().all(|other| other.distance(*place) >= TOGETHER * 2.0);
    if !is_figure || !view.has_grounds() {
        return points.into_iter().find(is_free);
    }
    let mut work = Work::new(points, view.grounds());
    work.go(view, None);
    let places = work.points.iter().zip(&work.columns).filter_map(|(point, column)| {
        Some(Vec3::new(point.x, work.stand(column, at.y)?, point.z)).filter(is_free)
    });
    // Right above or below is better than beside, as long as it isn't on the roof.
    let far = |place: &Vec3| (place.x - at.x).hypot(place.z - at.z) + (place.y - at.y).abs() * 0.8;
    places.min_by(|a, b| far(a).total_cmp(&far(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The triangles of a box, from the outside.
    fn boxed(low: Vec3, high: Vec3) -> Vec<[Vec3; 3]> {
        let block = horizon::components3d::PrototypeBlock3D { size: high - low, ..Default::default() };
        let mesh = block.spec().mesh();
        let middle = (low + high) * 0.5;
        // The mesh stands on the ground, whatever it is made of.
        let lowest = mesh.positions.iter().map(|at| at[1]).fold(f32::MAX, f32::min);
        let at = |i: u32| {
            let at = Vec3::from(mesh.positions[i as usize]);
            Vec3::new(at.x + middle.x, at.y - lowest + low.y, at.z + middle.z)
        };
        mesh.indices.iter().map(|corners| corners.map(at)).collect()
    }

    fn work(points: &[Vec3], boxes: &[(Vec3, Vec3)]) -> Work {
        let mut work = Work::new(points.to_vec(), vec![]);
        for (low, high) in boxes {
            work.add(*low, *high, boxed(*low, *high).into_iter());
        }
        work
    }

    #[test]
    fn a_figure_stands_on_the_ground_or_something_is_wrong() {
        let ground = (Vec3::new(-20.0, -1.0, -20.0), Vec3::new(20.0, 0.0, 20.0));
        let wall = (Vec3::new(4.0, 0.0, -2.0), Vec3::new(5.0, 6.0, 2.0));
        let at = [
            Vec3::ZERO,
            Vec3::new(0.0, 0.1, 3.0),
            Vec3::new(4.5, 0.0, 0.0),
            Vec3::new(1.0, 2.5, 1.0),
            Vec3::new(1.0, -4.0, 1.0),
            Vec3::new(60.0, 0.0, 0.0),
            // On the wall there is room.
            Vec3::new(4.5, 6.0, 0.0),
        ];
        let work = work(&at, &[ground, wall]);
        let found: Vec<_> = at.iter().zip(&work.columns).map(|(at, column)| work.judge(column, at.y)).collect();
        assert_eq!(found[..3], [None, None, Some(Fault::InWall)]);
        assert!(matches!(found[3], Some(Fault::InAir(high)) if (high - 2.5).abs() < 1e-3), "{:?}", found[3]);
        assert_eq!(found[4], Some(Fault::BelowGround));
        assert_eq!(found[5], Some(Fault::InAir(f32::INFINITY)));
        assert_eq!(found[6], None);
        assert_eq!(work.stand(&work.columns[3], 2.5), Some(0.0));
        assert_eq!(work.stand(&work.columns[4], -4.0), Some(0.0));
    }

    #[test]
    fn two_in_one_place_are_found_and_neighbours_are_not() {
        let mut world = horizon::scene::World::new();
        let mut mark = |number: usize, kind: &str| Mark {
            id: world.spawn(format!("P{number}")),
            index: number,
            name: format!("P{number}"),
            kind: Some(kind.into()),
            picture: None,
            color: horizon_core::Color::WHITE,
            shape: Shape::Point,
        };
        let marks = [mark(0, "A"), mark(1, "A"), mark(2, "B"), mark(3, "A")];
        // The second is in the next square, and still right beside the first.
        let at = [Vec3::new(0.95, 0.0, 0.0), Vec3::new(1.05, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let found: Vec<_> = twice(marks.iter().zip(at)).into_iter().map(|(_, other)| other).collect();
        assert_eq!(found, ["P0"]);
    }

    #[test]
    fn a_value_that_nobody_has_is_missing() {
        let wanted = ["red", "blue", "green"].map(str::to_owned);
        assert_eq!(missing(&wanted, ["blue".to_owned(), "blue".to_owned()].into_iter()), ["red", "green"]);
    }

    #[test]
    fn ten_thousand_figures_on_a_large_ground_are_looked_through_quickly() {
        let points: Vec<_> = (0..10_000).map(|i| Vec3::new((i % 100) as f32, 0.0, (i / 100) as f32)).collect();
        let ground = (Vec3::new(-500.0, -1.0, -500.0), Vec3::new(500.0, 0.0, 500.0));
        let houses: Vec<_> = (0..400)
            .map(|i| Vec3::new((i % 20) as f32 * 5.0 + 0.5, 0.0, (i / 20) as f32 * 5.0 + 0.5))
            .map(|low| (low, low + Vec3::new(1.0, 3.0, 1.0)))
            .collect();
        let from = Instant::now();
        let work = work(&points, &[&[ground], &houses[..]].concat());
        let wrong = points.iter().zip(&work.columns).filter(|(at, column)| work.judge(column, at.y).is_some()).count();
        let took = from.elapsed().as_secs_f64();
        assert_eq!(wrong, 400);
        println!("10,000 figures over 401 solids in {:.1} ms", took * 1000.0);
        assert!(took < if cfg!(debug_assertions) { 3.0 } else { 0.1 }, "{took}");
    }
}
