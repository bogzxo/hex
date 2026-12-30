//! What things of a scene do to each other: which touch, which go through each other, and what holds them.

use glam::Vec3;
use parry3d::math::Pose;
use parry3d::query;
use parry3d::shape::TriMesh;

use super::survey::Thing;
use super::*;

/// Things that are nearer than this touch, in metres.
const TOUCHES: f32 = 0.05;
/// What only stands on something or leans on it is free again after as many metres.
const PRESSED: f32 = 0.05;

/// A thing with its surface, for questions about it and others.
pub(in crate::engine) struct Body<'a> {
    pub thing: &'a Thing,
    mesh: TriMesh,
    /// The corners of its triangles, for the land below.
    corners: Vec<Vec3>,
}

/// How something stands on the land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Stands {
    /// Metres from its lowest place over the land down to it, below 0 where it is in the ground.
    pub gap: f32,
    /// The part of its height that is in the ground at its middle, from 0 to 1.
    pub sunk: f32,
}

impl Measurer {
    /// The surfaces of things, each as one. Something without triangles has none.
    pub fn bodies<'a>(&self, things: &'a [Thing]) -> Vec<Body<'a>> {
        let body = |thing: &'a Thing| {
            let own = self.solids.iter().filter(|solid| thing.parts.contains(&solid.id));
            let corners: Vec<Vec3> = own.flat_map(|solid| self.triangles(solid).iter().flatten().copied()).collect();
            let indices = (0..corners.len() as u32 / 3).map(|first| [first * 3, first * 3 + 1, first * 3 + 2]).collect();
            let mesh = TriMesh::new(corners.iter().map(|at| at.to_array().into()).collect(), indices).ok()?;
            Some(Body { thing, mesh, corners })
        };
        things.iter().filter_map(body).collect()
    }

    /// Penetration at a scattered model's pivot relative to the terrain supporting it.
    pub fn scatter_depth(&self, pivot: Vec3) -> Option<f32> {
        self.lands.iter().filter_map(|(_, land)| land.at(self.world(), pivot))
            .map(|place| place.y - pivot.y).min_by(|a, b| a.abs().total_cmp(&b.abs()))
    }

    /// How a thing stands on the land below it. `None` where there is no land.
    pub fn stands(&self, body: &Body) -> Option<Stands> {
        let world = self.world();
        let (low, high) = body.thing.span;
        let all = self.lands.iter().filter_map(|(_, land)| {
            let below = |at: Vec3| land.at(world, at).map(|ground| ground.y);
            // Of a model with many corners the lowest ones say it, and those that hang down over a slope are some of the others.
            let step = (body.corners.len() / 4000).max(1);
            let gap = body.corners.iter().step_by(step).filter_map(|at| Some(at.y - below(*at)?)).reduce(f32::min)?;
            let middle = below((low + high) * 0.5).unwrap_or(f32::NEG_INFINITY);
            Some(Stands { gap, sunk: ((middle - low.y) / (high.y - low.y).max(0.01)).clamp(0.0, 1.0) })
        });
        all.min_by(|a, b| a.gap.abs().total_cmp(&b.gap.abs()))
    }

    /// Whether the land comes through the floor of something that one can go into, as the most metres that it does so.
    pub fn land_above_floor(&self, body: &Body) -> Option<f32> {
        let (low, high) = body.thing.span;
        let world = self.world();
        let mut most: Option<f32> = None;
        for number in 0..49 {
            let share = Vec3::new((number % 7) as f32 + 1.0, 0.0, (number / 7) as f32 + 1.0) / 8.0;
            let at = low + (high - low) * share;
            // From below: the underside of the floor, its top, then the ceiling. Between an underside and a top it is solid.
            let mut heights = body.levels(at);
            heights.sort_by(|a, b| a.0.total_cmp(&b.0));
            let room = heights.windows(2).find(|pair| pair[0].1 && !pair[1].1 && pair[1].0 - pair[0].0 > 1.5);
            let Some((floor, above)) = room.map(|pair| (pair[0].0, pair[1].0)) else { continue };
            for (_, land) in &self.lands {
                if let Some(ground) = land.at(world, at).filter(|ground| ground.y > floor + 0.02 && ground.y < above) {
                    most = Some(most.unwrap_or(0.0).max(ground.y - floor));
                }
            }
        }
        most
    }
}

impl Body<'_> {
    /// How high its surfaces are above and below a place, those that one could stand on or that are over somebody. With
    /// each whether it looks up.
    fn levels(&self, at: Vec3) -> Vec<(f32, bool)> {
        let from = at.with_y(self.thing.span.1.y + 1.0);
        let triangles = self.corners.as_chunks::<3>().0.iter();
        triangles.filter(|triangle| normal_of(triangle).y.abs() >= LEVEL).filter_map(|triangle| Some((from.y - meets(from, Vec3::NEG_Y, triangle)?, normal_of(triangle).y > 0.0))).collect()
    }

    fn is_near(&self, other: &Self, within: f32) -> bool {
        let ((low, high), (from, to)) = (self.thing.span, other.thing.span);
        (low - within).cmple(to).all() && (high + within).cmpge(from).all()
    }

    pub fn touches(&self, other: &Self) -> bool {
        let still = Pose::IDENTITY;
        self.is_near(other, TOUCHES) && query::distance(&still, &self.mesh, &still, &other.mesh).is_ok_and(|away| away.distance <= TOUCHES)
    }

    /// Whether they go through each other. Those that only stand on each other or side by side come free when one of them is
    /// moved a little, and those that really do don't.
    pub fn is_through(&self, other: &Self) -> bool {
        if !self.is_near(other, 0.0) {
            return false;
        }
        let meets = |by: Vec3| query::intersection_test(&Pose::from_translation(by.to_array().into()), &self.mesh, &Pose::IDENTITY, &other.mesh).is_ok_and(|found| found.intersecting);
        if meets(Vec3::ZERO) {
            return [Vec3::Y, Vec3::NEG_Y, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].into_iter().all(|way| meets(way * PRESSED));
        }
        // Nothing of the surfaces meets, and yet one is as a whole in what the other is made of.
        let (small, large) = if self.thing.ground() < other.thing.ground() { (self, other) } else { (other, self) };
        small.corners.first().is_some_and(|at| large.is_inside(*at))
    }

    /// Whether a place is in what it is made of, and not only in a room of it: out of there every way goes through its surface an odd
    /// number of times.
    fn is_inside(&self, at: Vec3) -> bool {
        // Not along an axis, where the ways go through the edges of blocks.
        [Vec3::new(0.31, 0.9, 0.17), Vec3::new(-0.83, 0.21, 0.43), Vec3::new(0.27, -0.35, -0.87)].into_iter().all(|along| {
            self.corners.as_chunks::<3>().0.iter().filter(|triangle| meets(at, along.normalize(), triangle).is_some()).count() % 2 == 1
        })
    }

    /// The parts of a way straight through it that are in it, as metres from its beginning.
    pub fn along(&self, from: Vec3, to: Vec3) -> Vec<[f32; 2]> {
        let (way, most) = ((to - from).normalize_or_zero(), from.distance(to));
        if enters(from, way, self.thing.span).is_none_or(|begins| begins > most) {
            return vec![];
        }
        let mut hits: Vec<f32> = self.corners.as_chunks::<3>().0.iter().filter_map(|triangle| meets(from, way, triangle)).collect();
        hits.sort_by(f32::total_cmp);
        // Two triangles that share an edge are met there at once.
        hits.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        if hits.len() % 2 == 1 && self.is_inside(from) {
            hits.insert(0, 0.0);
        }
        hits.chunks(2).map(|pair| [pair[0], pair.get(1).copied().unwrap_or(pair[0])]).filter(|[begins, _]| *begins < most).map(|[begins, ends]| [begins, ends.min(most)]).collect()
    }
}

/// Which of some bodies hold each other up, as groups of their numbers. A single one is a group too.
pub(in crate::engine) fn held_together(bodies: &[Body]) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..bodies.len()).collect();
    fn root(group: &mut [usize], mut of: usize) -> usize {
        while group[of] != of {
            group[of] = group[group[of]];
            of = group[of];
        }
        of
    }
    for (one, other) in near_pairs(bodies, TOUCHES) {
        let (a, b) = (root(&mut group, one), root(&mut group, other));
        if a != b && bodies[one].touches(&bodies[other]) {
            group[a.max(b)] = a.min(b);
        }
    }
    let mut all: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    (0..bodies.len()).for_each(|number| all.entry(root(&mut group, number)).or_default().push(number));
    all.into_values().collect()
}

/// All pairs whose boxes come as near as this, found along x.
pub(in crate::engine) fn near_pairs(bodies: &[Body], within: f32) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by(|a, b| bodies[*a].thing.span.0.x.total_cmp(&bodies[*b].thing.span.0.x));
    let mut pairs = Vec::new();
    for (place, one) in order.iter().enumerate() {
        let end = bodies[*one].thing.span.1.x + within;
        let next = order[place + 1..].iter().take_while(|other| bodies[**other].thing.span.0.x <= end);
        pairs.extend(next.filter(|other| bodies[*one].is_near(&bodies[**other], within)).map(|other| (*one, *other)));
    }
    pairs
}
