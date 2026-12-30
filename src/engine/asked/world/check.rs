//! What somebody would find who walks through a scene that was just built: what floats, what is stuck in something else, what blocks a
//! way, and what nobody gets to. Everything here is measured, and what couldn't be is said.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3};
use horizon::components3d::{LightProbeVolume3D, OmniLight3D, PrototypeBlock3D, Shores3D, SpotLight3D};
use horizon::physics3d::{BodyKind3D, RigidBody3D};
use horizon::scatter::MAX_PIVOT_SINK;

use super::super::super::viewport3d::measure::{Body, Reached, Thing, Way, held_together, near_pairs};
use super::area::{Part, Spot};
use super::overview::{m, number, xz};
use super::{Known, last_word};

/// Metres that something may be over the ground before it floats.
const FLOATS: f32 = 0.05;
/// As much of something may be in the ground, from 0 to 1.
const SUNK: f32 = 0.5;
/// The same for blocks. A rock looks right half in the ground, and a box doesn't.
const BLOCK_SUNK: f32 = 0.2;
/// The part of the smaller box that both have, from which on two things are looked at.
const SHARED: f32 = 0.15;
/// Leaves and branches of plants go through each other above this height, in metres.
const CANOPY: f32 = 2.0;
/// How deep in water something may stand, in metres.
const WET: f32 = 0.3;
/// The part of a road that has to be free, and how high over it somebody looks for obstacles.
const FREE: f32 = 0.75;
const OVER_ROAD: [f32; 2] = [0.5, 1.2];
/// A way that is mostly no farther from the ground is one to walk, in metres.
const ON_GROUND: f32 = 1.0;
/// Lamps with shadows that reach the same place, triangles of something small, and probes, from which on they are named.
const SHADOWS: usize = 6;
const DENSE: (u64, f32) = (300_000, 3.0);
const PROBES: u64 = 8_000;
/// The most lines of a kind.
const MOST: usize = 12;

/// What was found, in the order of how much it matters.
#[derive(Default)]
struct Found {
    lines: Vec<String>,
    counted: Vec<String>,
    unread: Vec<String>,
}

impl Found {
    fn add(&mut self, what: &str, mut all: Vec<String>) {
        self.counted.push(format!("{} {what}", all.len()));
        let more = all.len().saturating_sub(MOST);
        all.truncate(MOST);
        self.lines.extend(all);
        if more > 0 {
            self.lines.push(format!("{more} more {what}. A part of the scene has all of its own"));
        }
    }
}

impl Known {
    /// Looks through all of the scene, or a part of it.
    pub(super) fn check(&self, spot: Option<(&Spot, Option<f32>)>, goes_on: &dyn Fn() -> bool) -> Result<String, String> {
        let shores = self.measurer.shores();
        let ways = self.measurer.ways();
        let part = spot.map(|(spot, radius)| self.part(spot, radius, &ways, &shores)).transpose()?;
        let paths_are_ready = self.measurer.prepare_path_diagnostics(goes_on);
        let mut found = self.odd(part.as_ref(), &shores, &ways, goes_on)?;
        if !paths_are_ready {
            found.unread.push("path sections that are still cooking".into());
        }
        self.on_foot(part.as_ref(), &shores, &mut found, goes_on);
        self.costs(part.as_ref(), &mut found);
        let of = part.map_or_else(|| "the whole scene".to_owned(), |part| part.says.replacen("Within", "within", 1).replacen("Along", "along", 1));
        let mut lines = vec![format!("Checked {of}: {}.", found.counted.join(", "))];
        lines.extend(found.lines.iter().map(|line| format!("  {line}.")));
        if !self.measurer.missing.is_empty() {
            found.unread.push(format!("{}, which can't be read or are still being prepared", self.measurer.missing.join(", ")));
        }
        lines.push(if found.unread.is_empty() { "Not checked: how it looks. Take a screenshot for that.".to_owned() } else { format!("Not checked: {}, and how it looks.", found.unread.join("; ")) });
        Ok(lines.join("\n"))
    }

    /// The same without what takes long, for the answer about a part.
    pub(super) fn odd_in(&self, part: &Part, shores: &Shores3D, ways: &[Way]) -> Vec<String> {
        self.odd(Some(part), shores, ways, &|| true).map(|found| found.lines).unwrap_or_default()
    }

    fn odd(&self, part: Option<&Part>, shores: &Shores3D, ways: &[Way], goes_on: &dyn Fn() -> bool) -> Result<Found, String> {
        let (measurer, document) = (&self.measurer, &self.scene.document);
        let things = measurer.things(document);
        // What touches the part from outside holds and hides things in it as well.
        let near: Vec<Thing> = match part {
            Some(part) => things.iter().filter(|thing| part.away_from(thing) <= part.radius + 5.0).cloned().collect(),
            None => things,
        };
        let bodies = measurer.bodies(&near);
        let is_in = |body: &Body| part.is_none_or(|part| part.away_from(body.thing) <= part.radius);
        let stopped = || if goes_on() { Ok(()) } else { Err("Stopped.".to_owned()) };
        let mut found = Found::default();
        stopped()?;
        found.add("floating", self.floating(&bodies, &is_in));
        found.add("too deep in the ground", self.sunk(&bodies, &is_in));
        stopped()?;
        found.add("through each other", self.overlaps(&bodies, &is_in));
        stopped()?;
        found.add("on a road", self.blocked(&bodies, ways, part));
        let path_issues = measurer.path_issues(|at| part.is_none_or(|part| part.away(Vec2::new(at.x, at.z)) <= part.radius));
        if !path_issues.is_empty() {
            found.add("path issues", path_issues);
        }
        found.add("in water", self.in_water(&bodies, shores, &is_in));
        Ok(found)
    }

    /// Groups that hold each other, and nothing holds them.
    fn floating(&self, bodies: &[Body], is_in: &dyn Fn(&Body) -> bool) -> Vec<String> {
        let measurer = &self.measurer;
        let stands: Vec<_> = bodies.iter().map(|body| measurer.stands(body)).collect();
        // Without land the largest thing is what everything else stands on.
        let floor = (0..bodies.len()).max_by(|a, b| bodies[*a].thing.ground().total_cmp(&bodies[*b].thing.ground()));
        let mut all = Vec::new();
        for group in held_together(bodies) {
            let is_held = |number: &usize| stands[*number].map_or(Some(*number) == floor, |stands| stands.gap <= FLOATS);
            let Some(lowest) = group.iter().copied().min_by(|a, b| bodies[*a].thing.span.0.y.total_cmp(&bodies[*b].thing.span.0.y)) else { continue };
            if group.iter().any(is_held) || !group.iter().any(|number| is_in(&bodies[*number])) {
                continue;
            }
            let thing = bodies[lowest].thing;
            let (low, high) = thing.span;
            let middle = (low + high) * 0.5;
            // What is directly below it, which is the land or something else.
            let below = measurer.levels(middle.with_y(low.y), None).into_iter().map(|level| level.height).find(|height| *height < low.y - 1e-3);
            let Some(gap) = below.map(|below| low.y - below) else {
                all.push(format!("{} at {} has nothing below it", thing.name, xz(middle)));
                continue;
            };
            let gap = stands[lowest].map_or(gap, |stands| stands.gap.min(gap));
            let others = if group.len() > 1 { format!(" with {} that touch it", group.len() - 1) } else { String::new() };
            let falls = thing.parts.iter().any(|id| measurer.of::<RigidBody3D>(*id).is_some_and(|body| body.kind == BodyKind3D::Dynamic));
            let falls = if falls { ", and falls when the game begins" } else { "" };
            all.push(format!("{} at {} floats {} m over the ground{others}{falls}", thing.name, xz(middle), m(gap)));
        }
        all
    }

    fn sunk(&self, bodies: &[Body], is_in: &dyn Fn(&Body) -> bool) -> Vec<String> {
        let mut all = Vec::new();
        for body in bodies.iter().filter(|body| is_in(body)) {
            let (thing, (low, high)) = (body.thing, body.thing.span);
            if let Some((pivot, scale)) = thing.scatter_pivot {
                // A written position is rounded to millimetres.
                if let Some(depth) = self.measurer.scatter_depth(pivot).filter(|depth| *depth > MAX_PIVOT_SINK * scale + 0.001) {
                    all.push(format!("{} at {} stands {} m below the ground at its pivot.", thing.name, xz(pivot), m(depth)));
                }
                continue;
            }
            let at = xz((low + high) * 0.5);
            // A floor or a path is flat and may lie in the ground, so only what is seen of it says something.
            let stands = self.measurer.stands(body).filter(|_| high.y - low.y > 0.3);
            let is_sunk = |share: f32| stands.filter(|stands| stands.sunk >= share);
            let above = if is_sunk(SUNK).is_none() { self.measurer.land_above_floor(body) } else { None };
            let is_block = thing.parts.iter().all(|id| self.measurer.of::<PrototypeBlock3D>(*id).is_some());
            if let Some(above) = above {
                all.push(format!("the ground comes up to {} m through the floor of {} at {at}", m(above.max(0.1)), thing.name));
            } else if let Some(stands) = is_sunk(if is_block { BLOCK_SUNK } else { SUNK }) {
                let deep = stands.sunk * (high.y - low.y);
                let how = if stands.sunk >= 1.0 { "is wholly below the ground".to_owned() } else { format!("is {} m in the ground, {:.0} % of its height", m(deep), stands.sunk * 100.0) };
                all.push(format!("{} at {at} {how}", thing.name));
            }
        }
        all
    }

    fn overlaps(&self, bodies: &[Body], is_in: &dyn Fn(&Body) -> bool) -> Vec<String> {
        let is_plant = |thing: &Thing| thing.parts.iter().any(|id| self.measurer.of::<horizon::components3d::Mesh3D>(*id).is_some_and(|mesh| mesh.plant().is_some()));
        let mut all: Vec<(String, String, String, String)> = Vec::new();
        for (one, other) in near_pairs(bodies, 0.0) {
            let (a, b) = (&bodies[one], &bodies[other]);
            if !is_in(a) && !is_in(b) {
                continue;
            }
            let (low, high) = (a.thing.span.0.max(b.thing.span.0), a.thing.span.1.min(b.thing.span.1));
            let volume = |(low, high): (Vec3, Vec3)| (high - low).max(Vec3::splat(0.01)).element_product();
            let shared = volume((low, high)) / volume(a.thing.span).min(volume(b.thing.span));
            // Crowns grow through each other and over roofs, trunks don't.
            let has_plant = is_plant(a.thing) || is_plant(b.thing);
            if has_plant && low.y > a.thing.span.0.y.max(b.thing.span.0.y) + CANOPY || has_plant && !trunks_meet(a.thing, b.thing, &is_plant) {
                continue;
            }
            if shared >= SHARED && a.is_through(b) {
                let (small, large) = if a.thing.ground() < b.thing.ground() { (a.thing, b.thing) } else { (b.thing, a.thing) };
                let is_twin = small.what == large.what && small.span.0.distance(large.span.0) < 0.02 && small.span.1.distance(large.span.1) < 0.02;
                let how = if is_twin { "stands in the same place as" } else { "goes through" };
                all.push((format!("{} {how} {} at {}", small.name, large.name, xz((low + high) * 0.5)), small.within.clone(), small.kind(), large.name.clone()));
            }
        }
        // Many of a kind in the same thing are one line.
        let mut groups: BTreeMap<(String, String, String), Vec<String>> = BTreeMap::new();
        for (line, within, what, large) in all {
            groups.entry((within, what, large)).or_default().push(line);
        }
        let line = |((_, what, large), mut lines): ((String, String, String), Vec<String>)| match lines.len() {
            1..=3 => lines,
            count => vec![format!("{count} {what} go through {large}, the first one: {}", lines.swap_remove(0))],
        };
        groups.into_iter().flat_map(line).collect()
    }

    /// Things that leave too little of a road.
    fn blocked(&self, bodies: &[Body], ways: &[Way], part: Option<&Part>) -> Vec<String> {
        let mut all = Vec::new();
        for way in ways.iter().filter(|way| way.width[1] >= 1.0 && (
            way.kinds.iter().any(|kind| kind == "Road3D") || !way.kinds.iter().any(|kind| matches!(kind.as_str(), "River3D" | "PathMesh3D" | "Tube3D"))
        )) {
            let ground = |at: Vec3| self.measurer.levels(at, None).into_iter().map(|level| level.height).find(|height| *height <= at.y + ON_GROUND);
            // The way of a camera or a bird is none to walk on.
            let on_ground = way.line.iter().filter(|at| ground(**at).is_some_and(|height| at.y - height <= ON_GROUND)).count();
            if on_ground * 2 < way.line.len() {
                continue;
            }
            // By the name of what is in the way: the least that it leaves, and where.
            let mut worst: BTreeMap<&str, (f32, Vec3)> = BTreeMap::new();
            for pair in way.line.windows(2) {
                let along = (pair[1] - pair[0]).with_y(0.0);
                let steps = (along.length() / 0.5).ceil().max(1.0) as usize;
                let across = Vec3::new(-along.z, 0.0, along.x).normalize_or_zero() * way.width[1] * 0.5;
                for step in 0..steps {
                    let at = pair[0].lerp(pair[1], step as f32 / steps as f32);
                    if part.is_some_and(|part| part.away(Vec2::new(at.x, at.z)) > part.radius) {
                        continue;
                    }
                    let at = at.with_y(ground(at).unwrap_or(at.y));
                    for height in OVER_ROAD {
                        let up = Vec3::Y * height;
                        let (from, to) = (at - across + up, at + across + up);
                        let near = bodies.iter().filter(|body| !way.name.starts_with(&body.thing.name));
                        let mut taken: Vec<([f32; 2], &str)> = near.flat_map(|body| body.along(from, to).into_iter().map(|piece| (piece, body.thing.name.as_str()))).collect();
                        if taken.is_empty() {
                            continue;
                        }
                        taken.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
                        let (mut free, mut end) = (0.0_f32, 0.0_f32);
                        for ([begins, ends], _) in &taken {
                            free = free.max(begins - end);
                            end = end.max(*ends);
                        }
                        free = free.max(way.width[1] - end);
                        let widest = taken.iter().max_by(|a, b| (a.0[1] - a.0[0]).total_cmp(&(b.0[1] - b.0[0])));
                        if let Some((_, name)) = widest.filter(|_| free < way.width[1] * FREE) {
                            let own = worst.entry(name).or_insert((free, at));
                            if free < own.0 {
                                *own = (free, at);
                            }
                        }
                    }
                }
            }
            // The place of the thing itself, unless it is so long that its middle is somewhere else.
            let place = |name: &str, at: Vec3| {
                let middle = bodies.iter().find(|body| body.thing.name == name).map(|body| (body.thing.span.0 + body.thing.span.1) * 0.5);
                middle.filter(|middle| Vec2::new(middle.x - at.x, middle.z - at.z).length() <= way.width[1]).unwrap_or(at)
            };
            all.extend(worst.into_iter().map(|(name, (free, at))| format!("{name} stands on {} at {} and leaves {} of its {} m", way.name, xz(place(name, at)), m(free.max(0.0)), m(way.width[1]))));
        }
        all
    }

    fn in_water(&self, bodies: &[Body], shores: &Shores3D, is_in: &dyn Fn(&Body) -> bool) -> Vec<String> {
        if shores.waters().is_empty() {
            return vec![];
        }
        let mut all = Vec::new();
        for body in bodies.iter().filter(|body| is_in(body)) {
            let (low, high) = body.thing.span;
            let at = ((low + high) * 0.5).with_y(low.y);
            let Some(water) = shores.at(at) else { continue };
            // A bridge is over it, and a rock on the bed is part of the water when it is meant so. That is for who built it to say.
            if water.surface - low.y > WET && high.y > water.bed {
                let how = if high.y < water.surface { "is wholly under the water of" } else { "stands in the water of" };
                all.push(format!("{} at {} {how} {}, {} m deep there", body.thing.name, xz(at), self.measurer.path_of(water.entity), m(water.surface - water.bed)));
            }
        }
        all
    }

    /// Places that somebody has to get to: rooms, markers and what has a tag.
    fn on_foot(&self, part: Option<&Part>, shores: &Shores3D, found: &mut Found, goes_on: &dyn Fn() -> bool) {
        let measurer = &self.measurer;
        let Some(start) = self.scene.player_start() else {
            return found.unread.push("what can be reached on foot, because the scene has no player start".to_owned());
        };
        let from = self.scene.world_of(start);
        let mut places: Vec<(String, Vec3)> = Vec::new();
        for (id, block) in measurer.all::<PrototypeBlock3D>().filter(|(_, block)| format!("{:?}", block.shape) == "HollowRoom") {
            // A little over the floor in its middle.
            let floor = measurer.place_of(id).transform_point3(Vec3::NEG_Y * (block.size.y * 0.5 - 0.3));
            places.push((format!("the inside of {}", measurer.path_of(id)), floor));
        }
        let own = self.scene.paths();
        let is_mark = |index: usize| self.scene.document.entities[index].components.iter().any(|component| last_word(&component.kind) == "PlayerStart");
        let start_name = own.get(start).cloned().unwrap_or_default();
        for one in measurer.placed().into_iter().filter(|one| one.name != start_name) {
            let is_start = own.iter().position(|path| *path == one.name).is_some_and(is_mark);
            if is_start || !one.tags.is_empty() {
                places.push((one.name, one.at));
            }
        }
        places.retain(|(_, at)| part.is_none_or(|part| part.away(Vec2::new(at.x, at.z)) <= part.radius));
        if places.is_empty() {
            return found.counted.push("no room, marker or tag to reach on foot".to_owned());
        }
        let Some(foot) = measurer.on_foot(None, shores, goes_on) else {
            return found.unread.push("what can be reached on foot, because the scene is larger than 600 m".to_owned());
        };
        let Some(from) = foot.stand(from, 2.0) else {
            return found.add("not reached on foot", vec![format!("nobody can stand at the player start {start_name} at {}", xz(from))]);
        };
        let mut all = Vec::new();
        for (name, at) in &places {
            match foot.reach(from, *at) {
                Reached::After(_) => {}
                Reached::UpTo(end) => all.push(format!("{name} at {} isn't reached on foot from {start_name}, the way ends at {}", xz(*at), xz(end))),
                Reached::NoGround => all.push(format!("nobody can stand at {name} at {}", xz(*at))),
                Reached::Unknown => found.unread.push(format!("the way to {name}, which is beside the ground")),
            }
        }
        let count = places.len();
        let has_blocked = !all.is_empty();
        found.add(&format!("of {count} rooms, markers and tags not reached on foot"), all);
        if has_blocked {
            found.lines.push(format!("On foot is somebody {}", foot.says()));
        }
    }

    /// What costs more in each frame than it shows.
    fn costs(&self, part: Option<&Part>, found: &mut Found) {
        let measurer = &self.measurer;
        let mut all = Vec::new();
        let lamps = measurer.all::<OmniLight3D>().map(|(id, lamp)| (id, lamp.cast_shadows, lamp.range)).chain(measurer.all::<SpotLight3D>().map(|(id, lamp)| (id, lamp.cast_shadows, lamp.range)));
        let lamps: Vec<_> = lamps.filter(|(_, shadows, _)| *shadows).map(|(id, _, range)| (id, Vec3::from(measurer.place_of(id).translation), range)).collect();
        let reaching = lamps.iter().map(|(id, at, _)| (lamps.iter().filter(|(_, other, range)| other.distance(*at) < *range).count(), id, at));
        let is_in = |at: Vec3| part.is_none_or(|part| part.away(Vec2::new(at.x, at.z)) <= part.radius);
        if let Some((count, id, at)) = reaching.filter(|(_, _, at)| is_in(**at)).max_by_key(|(count, ..)| *count).filter(|(count, ..)| *count > SHADOWS) {
            all.push(format!("{count} lamps with shadows reach {} at {}, each draws the scene around it again", measurer.path_of(*id), xz(*at)));
        }
        let mut dense: BTreeMap<String, (usize, u64, Vec3)> = BTreeMap::new();
        for thing in measurer.things(&self.scene.document) {
            let size = thing.span.1 - thing.span.0;
            let at = (thing.span.0 + thing.span.1) * 0.5;
            if thing.triangles > DENSE.0 && size.max_element() < DENSE.1 && is_in(at) {
                dense.entry(thing.what).or_insert((0, thing.triangles, at)).0 += 1;
            }
        }
        all.extend(dense.into_iter().map(|(what, (count, triangles, at))| format!("{what} has {} triangles for less than {} m, {count} of it, one at {}", number(triangles), m(DENSE.1), xz(at))));
        for (id, volume) in measurer.all::<LightProbeVolume3D>().filter(|(_, volume)| volume.count() > PROBES) {
            all.push(format!("{} has {} light probes, a larger spacing needs fewer", measurer.path_of(id), number(volume.count())));
        }
        found.add("that cost a lot", all);
    }
}

/// Whether two of which one is a plant come together near the ground, where a trunk is as thin as a sixth of its crown.
fn trunks_meet(one: &Thing, other: &Thing, is_plant: &dyn Fn(&Thing) -> bool) -> bool {
    let core = |thing: &Thing| {
        let (low, high) = thing.span;
        let (middle, half) = ((low + high) * 0.5, (high - low) * 0.5);
        let half = if is_plant(thing) { half / 6.0 } else { half };
        [Vec2::new(middle.x - half.x, middle.z - half.z), Vec2::new(middle.x + half.x, middle.z + half.z)]
    };
    let ([low, high], [from, to]) = (core(one), core(other));
    low.cmple(to).all() && high.cmpge(from).all()
}
