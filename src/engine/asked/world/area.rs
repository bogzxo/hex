//! What is in a part of a scene, and where there is room for something.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3};
use horizon::components3d::{DirectionalLight3D, Environment3D, LightProbeVolume3D, OmniLight3D, Shore3D, Shores3D, SpotLight3D};
use serde::Deserialize;

use super::super::super::viewport3d::measure::{Land, OnFoot, Reached, Thing, Way};
use super::map::Map;
use super::overview::{m, xz};
use super::{EYES, Known, point};

/// How far a part reaches around its place when nobody says it, in metres.
const USUAL: f32 = 15.0;
/// The most things in lines of their own.
const MOST_THINGS: usize = 30;
/// So many that are alike stand in one line.
const ALIKE: usize = 4;
/// With fewer things in it nothing is said about how many a hectare would have.
const DENSE: usize = 5;
/// A stretch of a way beside which nothing stands is told from this length on, as so many radii.
const EMPTY: f32 = 2.0;
/// The places that `find` gives when nobody says how many, and at most.
const USUAL_FOUND: usize = 3;
const MOST_FOUND: usize = 12;
/// Ground for something that somebody builds, in degrees.
const LEVEL: f32 = 12.0;

/// A place of a question: an entity by its name, or `[x, z]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum Spot {
    At(Vec<f32>),
    Name(String),
}

/// What `find` looks for.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wish {
    /// Metres across.
    pub size: f32,
    pub near: Option<Spot>,
    /// Metres from `near` at most.
    pub within: Option<f32>,
    pub away_from: Vec<Spot>,
    /// Metres from each of `away_from` at least.
    pub distance: Option<f32>,
    pub seen_from: Option<Spot>,
    pub hidden_from: Option<Spot>,
    /// Degrees.
    pub slope: Option<f32>,
    pub on_foot: bool,
    pub count: Option<usize>,
}

/// A part of the ground: everything at most `radius` metres from a line, a box or a place.
pub(super) struct Part {
    line: Vec<Vec3>,
    /// The corners of a box along x and z.
    low: Vec2,
    high: Vec2,
    /// The edge of a water in pieces, which a box would be too large for.
    edge: Vec<[Vec2; 2]>,
    pub radius: f32,
    pub says: String,
    /// What distances to it are measured to.
    to: String,
}

fn flat(at: Vec3) -> Vec2 {
    Vec2::new(at.x, at.z)
}

/// How far a place is from a piece of a line, and which share of the piece is before the nearest one.
fn beside(at: Vec2, from: Vec2, to: Vec2) -> (f32, f32) {
    let way = to - from;
    let part = ((at - from).dot(way) / way.length_squared().max(1e-9)).clamp(0.0, 1.0);
    ((from + way * part).distance(at), part)
}

fn edge_of(water: &str) -> String {
    format!("the edge of {water}")
}

impl Part {
    fn new(line: Vec<Vec3>, (low, high): (Vec2, Vec2), radius: f32, says: String, to: String) -> Self {
        Self { line, low, high, edge: vec![], radius, says, to }
    }

    /// Everything around a lake, the lake itself as well.
    fn around(shore: &Shore3D, path: &str, radius: f32) -> Self {
        let mut edge: Vec<[Vec2; 2]> = shore.lines.iter().flat_map(|line| line.windows(2)).map(|pair| [flat(pair[0]), flat(pair[1])]).collect();
        // Where a river flows in there is no edge. The lake ends there all the same, or what is beside it would be inside.
        let ends = shore.lines.iter().filter_map(|line| Some([flat(*line.first()?), flat(*line.last()?)])).filter(|[first, last]| first != last);
        let ends: Vec<[Vec2; 2]> = ends.collect();
        let next = |last: Vec2| ends.iter().map(|[first, _]| *first).min_by(|a, b| a.distance(last).total_cmp(&b.distance(last)));
        edge.extend(ends.iter().filter_map(|[_, last]| Some([*last, next(*last)?])));
        let [low, high] = edge.iter().flatten().fold([Vec2::INFINITY, Vec2::NEG_INFINITY], |[low, high], at| [low.min(*at), high.max(*at)]);
        Self { edge, ..Self::new(vec![], (low, high), radius, format!("Within {} m of {path}", m(radius)), edge_of(path)) }
    }

    /// Whether a place is inside of its edge: a line from there to one side goes through it an odd number of times.
    fn holds(&self, at: Vec2) -> bool {
        let crosses = |[a, b]: &&[Vec2; 2]| (a.y > at.y) != (b.y > at.y) && at.x < a.x + (at.y - a.y) / (b.y - a.y) * (b.x - a.x);
        self.edge.iter().filter(crosses).count() % 2 == 1
    }

    /// The pieces of its line or its edge.
    fn pieces(&self) -> impl Iterator<Item = [Vec2; 2]> + '_ {
        self.line.windows(2).map(|pair| [flat(pair[0]), flat(pair[1])]).chain(self.edge.iter().copied())
    }

    /// Metres from its middle line or its box to a place.
    pub fn away(&self, at: Vec2) -> f32 {
        if self.line.is_empty() && self.edge.is_empty() {
            return at.clamp(self.low, self.high).distance(at);
        }
        if self.holds(at) {
            return 0.0;
        }
        self.pieces().map(|[from, to]| beside(at, from, to).0).fold(f32::INFINITY, f32::min)
    }

    /// The same to the nearest place of something.
    pub fn away_from(&self, thing: &Thing) -> f32 {
        let (low, high) = (flat(thing.span.0), flat(thing.span.1));
        if self.line.is_empty() && self.edge.is_empty() {
            return (self.low - high).max(low - self.high).max(Vec2::ZERO).length();
        }
        let middle = (low + high) * 0.5;
        if self.holds(middle) {
            return 0.0;
        }
        // The place on the line that is nearest to its middle, and from there to its box.
        let near = self.pieces().map(|[from, to]| {
            let (away, part) = beside(middle, from, to);
            (away, from.lerp(to, part))
        });
        near.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(f32::INFINITY, |(_, at)| at.clamp(low, high).distance(at))
    }

    /// How many metres along its line a place is, and how far to the right of it.
    fn along(&self, at: Vec2) -> Option<(f32, f32)> {
        let mut gone = 0.0;
        let mut best: Option<(f32, f32, f32)> = None;
        for pair in self.line.windows(2) {
            let (from, to) = (flat(pair[0]), flat(pair[1]));
            let (away, part) = beside(at, from, to);
            let long = from.distance(to);
            if best.is_none_or(|(nearest, ..)| away < nearest) {
                // To the right of somebody who goes along it, seen from above with z down.
                let side = (to - from).perp_dot(at - from).signum();
                best = Some((away, gone + long * part, away * side));
            }
            gone += long;
        }
        best.map(|(_, gone, side)| (gone, side))
    }

    pub fn corners(&self) -> [Vec2; 2] {
        let line = self.line.iter().map(|at| flat(*at));
        let [low, high] = line.fold([Vec2::INFINITY, Vec2::NEG_INFINITY], |[low, high], at| [low.min(at), high.max(at)]);
        let [low, high] = if self.line.is_empty() { [self.low, self.high] } else { [low, high] };
        [low - self.radius, high + self.radius]
    }
}

impl Known {
    /// The part that a question means: around a place, along a line or around something.
    pub(super) fn part(&self, spot: &Spot, radius: Option<f32>, ways: &[Way], shores: &Shores3D) -> Result<Part, String> {
        let radius = radius.unwrap_or(USUAL).clamp(0.5, 5_000.0);
        match spot {
            Spot::At(numbers) => {
                let (at, _) = point(numbers)?;
                Ok(Part::new(vec![], (flat(at), flat(at)), radius, format!("Within {} m of {}", m(radius), xz(at)), xz(at)))
            }
            Spot::Name(name) => {
                let index = self.scene.at(name)?;
                let path = self.scene.path_of(index);
                if let Some(way) = ways.iter().find(|way| way.name == path || way.name.starts_with(&format!("{path}/"))) {
                    let radius = radius + way.width[1] * 0.5;
                    return Ok(Part::new(way.line.clone(), Default::default(), radius, format!("Along {path}, {} m long, up to {} m from its middle", m(way.length), m(radius)), format!("the middle of {path}")));
                }
                let is_own = |shore: &&Shore3D| (self.measurer.path_of(shore.entity) + "/").starts_with(&format!("{path}/")) && !shore.lines.is_empty();
                if let Some(shore) = shores.waters().iter().find(is_own) {
                    return Ok(Part::around(shore, &path, radius));
                }
                let (low, high) = self.measurer.span(index).unwrap_or_else(|| {
                    let at = self.scene.world_of(index);
                    (at, at)
                });
                Ok(Part::new(vec![], (flat(low), flat(high)), radius, format!("Within {} m of {path}", m(radius)), path))
            }
        }
    }

    /// What stands in a part, what its ground is like, its water and its light.
    pub(super) fn area(&self, spot: &Spot, radius: Option<f32>) -> Result<(String, Option<Map>), String> {
        let (measurer, document) = (&self.measurer, &self.scene.document);
        let (shores, ways, things) = (measurer.shores(), measurer.ways(), measurer.things(document));
        let part = self.part(spot, radius, &ways, &shores)?;
        let land = measurer.land(Some(part.corners()), &shores);
        let mut lines = vec![format!("{}:", part.says)];
        if let Some(land) = &land {
            lines.extend(self.ground_of(land, &part));
        } else if measurer.levels(Vec3::new(part.corners()[0].x + part.radius, 0.0, part.corners()[0].y + part.radius), None).is_empty() {
            lines.push("Ground: none, neither a terrain nor a floor.".to_owned());
        }

        let mut near: Vec<(f32, &Thing)> = things.iter().map(|thing| (part.away_from(thing), thing)).filter(|(away, _)| *away <= part.radius).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let hectares = land.as_ref().map_or(1.0, |land| self.inside(land, &part).count() as f32 * land.survey.step().powi(2)) / 10_000.0;
        lines.push(match near.len() {
            0 => "Stands there: nothing.".to_owned(),
            count if count < DENSE => format!("Stands there: {count}."),
            count => format!("Stands there: {count}, {} on a hectare.", m(count as f32 / hectares.max(1e-6))),
        });
        let mut groups: BTreeMap<(&str, String), Vec<(f32, &Thing)>> = BTreeMap::new();
        near.iter().for_each(|(away, thing)| groups.entry((&thing.within, thing.kind())).or_default().push((*away, *thing)));
        let place = |away: f32, thing: &Thing| {
            let middle = (thing.span.0 + thing.span.1) * 0.5;
            match part.along(flat(middle)) {
                Some((gone, side)) => format!("{} m along it, {} m to the {}", m(gone), m(side.abs()), if side > 0.0 { "right" } else { "left" }),
                None => format!("{} m away", m(away)),
            }
        };
        let mut told: Vec<(f32, String)> = Vec::new();
        for ((within, kind), all) in groups {
            if all.len() >= ALIKE {
                let within = if within.is_empty() { String::new() } else { format!(" in {within}") };
                told.push((all[0].0, format!("{} {kind}{within}, the nearest {} {}", all.len(), xz((all[0].1.span.0 + all[0].1.span.1) * 0.5), place(all[0].0, all[0].1))));
            } else {
                told.extend(all.iter().map(|(away, thing)| {
                    let (low, high) = thing.span;
                    let size = high - low;
                    let what = if thing.what.is_empty() { String::new() } else { format!(", {}", thing.what) };
                    (*away, format!("{}{what}, {} x {} x {} m at {}, {}", thing.name, m(size.x), m(size.y), m(size.z), xz((low + high) * 0.5), place(*away, thing)))
                }));
            }
        }
        told.sort_by(|a, b| a.0.total_cmp(&b.0));
        let more = told.len().saturating_sub(MOST_THINGS);
        lines.extend(told.into_iter().take(MOST_THINGS).map(|(_, line)| format!("  {line}")));
        lines.extend(self.empty_stretches(&part, &near));

        for shore in shores.waters() {
            if part.to == edge_of(&measurer.path_of(shore.entity)) {
                let surface = shore.lines.iter().flatten().next().map_or(0.0, |at| at.y);
                lines.push(format!("Water: {} itself, its surface at {} m.", measurer.path_of(shore.entity), m(surface)));
                continue;
            }
            let edge = shore.lines.iter().flatten().map(|at| (part.away(flat(*at)), *at)).min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((away, at)) = edge.filter(|(away, _)| *away <= part.radius) {
                lines.push(format!("Water: the edge of {} is {} m away at {}, its surface at {} m.", measurer.path_of(shore.entity), m(away), xz(at), m(at.y)));
            }
        }
        for way in ways.iter().filter(|way| !way.kinds.iter().any(|kind| kind == "River3D") && !part.says.contains(&format!("{},", way.name))) {
            let nearest = way.line.iter().map(|at| (part.away(flat(*at)), *at)).min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((away, at)) = nearest.filter(|(away, _)| *away <= part.radius) {
                lines.push(format!("Ways: {} is {} m away at {}.", way.name, m(away), xz(at)));
            }
        }
        for field in measurer.fields() {
            let [low, high] = part.corners();
            let half = flat(field.size) * 0.5;
            if (flat(field.at) - half).cmple(high).all() && (flat(field.at) + half).cmpge(low).all() {
                lines.push(format!("Plants: the field {} reaches in here, with grass{}.", field.name, field.kinds.iter().map(|(name, _)| format!(", {name}")).collect::<String>()));
            }
        }
        for one in measurer.placed().iter().filter(|one| (!one.tags.is_empty() || one.kinds.iter().any(|kind| kind == "PlayerStart")) && part.away(flat(one.at)) <= part.radius) {
            let tags = if one.tags.is_empty() { String::new() } else { format!(", tags {}", one.tags.join(", ")) };
            lines.push(format!("Place: {} at {}{tags}.", one.name, xz(one.at)));
        }
        lines.push(self.light_of(&part, land.as_ref()));
        let odd = self.odd_in(&part, &shores, &ways);
        if !odd.is_empty() {
            lines.push("Odd:".to_owned());
            lines.extend(odd.into_iter().map(|line| format!("  {line}.")));
        }
        lines.push(if more > 0 { format!("Left out: {more} more lines of things. A smaller radius has them.") } else { "Left out: nothing.".to_owned() });

        let [low, high] = part.corners();
        let heights = land.as_ref().and_then(|land| land.survey.range()).map_or((0.0, 0.0), |[low, high]| (low.y, high.y));
        let span = (Vec3::new(low.x, heights.0, low.y), Vec3::new(high.x, heights.1, high.y));
        let map = Map::of(span, &land, (&things, &measurer.waters(&shores), &ways, &measurer.placed()));
        Ok((lines.join("\n"), Some(map)))
    }

    /// The numbers of the places of the land that are in a part.
    fn inside<'a>(&self, land: &'a Land, part: &'a Part) -> impl Iterator<Item = usize> + 'a {
        let spots = land.survey.spots().iter().enumerate().filter(|(_, spot)| spot.is_some());
        spots.map(|(number, _)| number).filter(|number| part.away(land.survey.place_of(*number)) <= part.radius)
    }

    fn ground_of(&self, land: &Land, part: &Part) -> Vec<String> {
        let survey = &land.survey;
        let (mut least, mut most, mut slopes, mut wet) = (Vec3::INFINITY, Vec3::NEG_INFINITY, Vec::new(), 0);
        let mut layers: BTreeMap<String, usize> = BTreeMap::new();
        for number in self.inside(land, part) {
            let Some(spot) = &survey.spots()[number] else { continue };
            let at = survey.place_of(number);
            let at = Vec3::new(at.x, spot.height, at.y);
            if at.y < least.y {
                least = at;
            }
            if at.y > most.y {
                most = at;
            }
            slopes.push(spot.slope);
            wet += usize::from(land.water[number] > 0.0);
            if let Some(shares) = spot.shares {
                let layer = (0..4).max_by(|a, b| shares[*a].total_cmp(&shares[*b])).unwrap_or(0);
                *layers.entry(self.layer_name(spot.land, layer)).or_default() += 1;
            }
        }
        if slopes.is_empty() {
            return vec!["Ground: no terrain.".to_owned()];
        }
        slopes.sort_by(f32::total_cmp);
        let share = |count: usize| format!("{:.0} %", count as f32 / slopes.len() as f32 * 100.0);
        let mut layers: Vec<(String, usize)> = layers.into_iter().collect();
        layers.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let layers: Vec<String> = layers.into_iter().map(|(name, count)| format!("{name} {}", share(count))).collect();
        let wet = if wet > 0 { format!(", {} under water", share(wet)) } else { String::new() };
        let ground = format!(
            "Ground: {} to {} m high, lowest at {}, highest at {}, half of it under {:.0}° steep, the steepest {:.0}°{wet}. {}.",
            m(least.y),
            m(most.y),
            xz(least),
            xz(most),
            slopes[slopes.len() / 2].max(1.0),
            slopes[slopes.len() - 1],
            layers.join(", ")
        );
        vec![ground]
    }

    /// The parts of a way beside which nothing stands.
    fn empty_stretches(&self, part: &Part, near: &[(f32, &Thing)]) -> Option<String> {
        let length: f32 = part.line.windows(2).map(|pair| flat(pair[0]).distance(flat(pair[1]))).sum();
        if part.line.is_empty() {
            return None;
        }
        let mut there: Vec<[f32; 2]> = Vec::new();
        // A floor that the way lies on stands beside nothing.
        let highest = part.line.iter().map(|at| at.y).fold(f32::NEG_INFINITY, f32::max);
        for (_, thing) in near.iter().filter(|(_, thing)| thing.span.1.y > highest + 0.2) {
            let (low, high) = (flat(thing.span.0), flat(thing.span.1));
            let half = (high - low).max_element() * 0.5;
            if let Some((gone, _)) = part.along((low + high) * 0.5) {
                there.push([gone - half, gone + half]);
            }
        }
        there.sort_by(|a, b| a[0].total_cmp(&b[0]));
        there.push([length, length]);
        let (mut at, mut empty) = (0.0_f32, Vec::new());
        for [from, to] in there {
            if from - at > part.radius * EMPTY {
                empty.push(format!("{} to {} m", m(at), m(from)));
            }
            at = at.max(to);
        }
        (!empty.is_empty()).then(|| format!("Empty: nothing stands beside it from {}.", empty.join(", ")))
    }

    /// Lamps that reach into a part, whether the sun does, and its bounced light.
    fn light_of(&self, part: &Part, land: Option<&Land>) -> String {
        let measurer = &self.measurer;
        let mut said = Vec::new();
        let lamps = measurer.all::<OmniLight3D>().map(|(id, lamp)| (id, lamp.range)).chain(measurer.all::<SpotLight3D>().map(|(id, lamp)| (id, lamp.range)));
        let lamps: Vec<String> = lamps.filter(|(id, range)| part.away(flat(Vec3::from(measurer.place_of(*id).translation))) <= part.radius + range).map(|(id, _)| measurer.path_of(id)).collect();
        said.push(match lamps.len() {
            0 => "no lamps".to_owned(),
            1..=6 => format!("lamps {}", lamps.join(", ")),
            count => format!("{count} lamps"),
        });
        // With a time of day the sun stands somewhere else, which only the game knows.
        let has_time = measurer.all::<Environment3D>().any(|(_, environment)| environment.time_of_day.is_some());
        if let Some(((id, _), land)) = measurer.all::<DirectionalLight3D>().next().filter(|_| !has_time).zip(land) {
            let to = -(measurer.place_of(id).matrix3 * Vec3::NEG_Z).normalize_or_zero();
            let all: Vec<usize> = self.inside(land, part).collect();
            // Some places of all of it are enough for a share.
            let some: Vec<Vec3> = all.iter().step_by((all.len() / 60).max(1)).filter_map(|number| {
                let at = land.survey.place_of(*number);
                Some(Vec3::new(at.x, land.survey.spots()[*number]?.height + 0.3, at.y))
            }).collect();
            let lit = some.iter().filter(|at| to.y > 0.0 && measurer.ray(**at, **at + to * 200.0).is_none()).count();
            if !some.is_empty() {
                said.push(format!("{:.0} % of the ground in the sun", lit as f32 / some.len() as f32 * 100.0));
            }
        }
        let [low, high] = part.corners();
        let middle = (low + high) * 0.5;
        let has_probes = measurer.all::<LightProbeVolume3D>().any(|(id, volume)| {
            let own = measurer.place_of(id).inverse().transform_point3(Vec3::new(middle.x, measurer.place_of(id).translation.y, middle.y));
            own.abs().cmple(volume.size * 0.5).all()
        });
        said.push(if has_probes { "light probes" } else { "no light probes in its middle" }.to_owned());
        format!("Light: {}.", said.join(", "))
    }

    /// The place that a question names, on the ground.
    fn spot(&self, spot: &Spot) -> Result<(Vec3, String), String> {
        let (at, name) = match spot {
            Spot::At(numbers) => {
                let (at, has_height) = point(numbers)?;
                (at, if has_height { String::new() } else { xz(at) })
            }
            Spot::Name(name) => {
                let index = self.scene.at(name)?;
                let at = self.measurer.span(index).map_or_else(|| self.scene.world_of(index), |(low, high)| (low + high) * 0.5);
                (at, self.scene.path_of(index))
            }
        };
        let name = if name.is_empty() { xz(at) } else { name };
        // From below a roof it is the floor, from above the ground.
        let levels = self.measurer.levels(at, None);
        let below = levels.iter().find(|level| level.height <= at.y + 0.5).or(levels.first());
        Ok((at.with_y(below.map_or(at.y, |level| level.height)), name))
    }

    /// Places with room for something, the best first, and why they are.
    pub(super) fn find(&self, wish: &Wish, goes_on: &dyn Fn() -> bool) -> Result<(String, Option<Map>), String> {
        let (measurer, document) = (&self.measurer, &self.scene.document);
        let half = wish.size.clamp(0.5, 2_000.0) * 0.5;
        let (shores, ways, things) = (measurer.shores(), measurer.ways(), measurer.things(document));
        let near = wish.near.as_ref().map(|spot| self.part(spot, wish.within.or(Some(f32::MAX)), &ways, &shores).map(|part| (part, spot))).transpose()?;
        let away: Vec<Part> = wish.away_from.iter().map(|spot| self.part(spot, wish.distance.or(Some(30.0)), &ways, &shores)).collect::<Result<_, _>>()?;
        let land = measurer.land(None, &shores).ok_or("Room is looked for on a terrain, and the scene has none.")?;
        let survey = &land.survey;
        let slope = wish.slope.unwrap_or(LEVEL);

        // Where nothing can be built: water, slopes, ways and what stands there.
        let mut taken = vec![false; survey.spots().len()];
        let mut take = |low: Vec2, high: Vec2, is_in: &dyn Fn(Vec2) -> bool| {
            let step = survey.step();
            let count = ((high - low) / step).ceil().as_uvec2() + 1;
            for number in 0..count.x as usize * count.y as usize {
                let at = low + Vec2::new((number % count.x as usize) as f32, (number / count.x as usize) as f32) * step;
                if let Some(number) = survey.number_of(at.min(high)).filter(|_| is_in(at.min(high))) {
                    taken[number] = true;
                }
            }
        };
        for thing in &things {
            take(flat(thing.span.0), flat(thing.span.1), &|_| true);
        }
        for way in &ways {
            let wide = way.width[1] * 0.5;
            for pair in way.line.windows(2) {
                let (from, to) = (flat(pair[0]), flat(pair[1]));
                take(from.min(to) - wide, from.max(to) + wide, &|at| beside(at, from, to).0 <= wide);
            }
        }
        let room = survey.room(|number, spot| !taken[number] && land.water[number] <= 0.0 && spot.slope <= slope);

        // The places with enough room, those that fit the wish best first.
        let mut all: Vec<(f32, usize)> = Vec::new();
        for (number, room) in room.iter().enumerate().filter(|(_, room)| **room >= half) {
            let at = survey.place_of(number);
            if away.iter().any(|part| part.away(at) < part.radius + half) {
                continue;
            }
            let far = near.as_ref().map(|(part, _)| part.away(at));
            if far.is_some_and(|far| far > wish.within.unwrap_or(f32::MAX) + half) {
                continue;
            }
            // Near is what counts, and with more room around it the place is better.
            let better = (room / half).min(2.0) * half;
            all.push((far.unwrap_or(0.0) - better, number));
        }
        let fits = all.len();
        all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

        let seen = [(&wish.seen_from, true), (&wish.hidden_from, false)];
        let seen: Vec<(Vec3, String, bool)> = seen.into_iter().filter_map(|(spot, is_seen)| Some((spot.as_ref()?, is_seen))).map(|(spot, is_seen)| self.spot(spot).map(|(at, name)| (at + Vec3::Y * EYES, name, is_seen))).collect::<Result<_, _>>()?;
        let start = self.scene.player_start().map(|index| self.scene.world_of(index));
        let mut foot: Option<Option<OnFoot>> = None;
        let mut found: Vec<(Vec3, f32, Vec<String>)> = Vec::new();
        let (mut unseen, mut unreached) = (0, 0);
        for (_, number) in all {
            let (at, Some(spot)) = (survey.place_of(number), survey.spots()[number]) else { continue };
            let at = Vec3::new(at.x, spot.height, at.y);
            // Another one that overlaps the first says nothing new.
            if found.iter().any(|(other, ..)| flat(*other).distance(flat(at)) < half * 2.0) {
                continue;
            }
            if !goes_on() {
                return Err("Stopped.".to_owned());
            }
            let head = at + Vec3::Y * EYES;
            if seen.iter().any(|(from, _, is_seen)| measurer.ray(*from, head).is_none_or(|hit| hit.away > from.distance(head) - 0.5) != *is_seen) {
                unseen += 1;
                if unseen > 400 {
                    break;
                }
                continue;
            }
            let mut says = Vec::new();
            if let Some(start) = start.filter(|_| wish.on_foot) {
                let foot = foot.get_or_insert_with(|| measurer.on_foot(None, &shores, goes_on));
                match foot.as_ref().map_or(Reached::Unknown, |foot| foot.reach(start, at)) {
                    Reached::After(metres) => says.push(format!("{} m on foot from the player start", m(metres))),
                    Reached::Unknown => says.push("not looked at whether it is reached on foot, the scene is too large for that".to_owned()),
                    Reached::UpTo(_) | Reached::NoGround => {
                        unreached += 1;
                        if unreached > 40 {
                            break;
                        }
                        continue;
                    }
                }
            }
            found.push((at, room[number], says));
            if found.len() >= wish.count.unwrap_or(USUAL_FOUND).clamp(1, MOST_FOUND) {
                break;
            }
        }
        if found.is_empty() {
            let largest = room.iter().copied().fold(0.0, f32::max) * 2.0;
            let why = match (fits, unseen, unreached) {
                (0, ..) => format!("The largest free level place under {slope}° is {} m across", m(largest)),
                (_, 0, _) => format!("{fits} places have the room, but none that was tried is reached on foot from the player start"),
                _ => format!("{fits} places have the room, but none that was tried is seen or hidden as you want it"),
            };
            return Err(format!("No place is {} m across, free, dry and as you want it. {why}.", m(half * 2.0)));
        }
        let mut lines = vec![format!("{} for something {} m across, dry, free and under {slope}° steep, the best first:", if found.len() == 1 { "One place" } else { "Places" }, m(half * 2.0))];
        for (number, (at, room, says)) in found.iter().enumerate() {
            let inside = survey.spots().iter().enumerate().filter(|(number, _)| survey.place_of(*number).distance(flat(*at)) <= half);
            let heights = inside.filter_map(|(_, spot)| Some(spot.as_ref()?.height));
            let [low, high] = heights.fold([f32::MAX, f32::MIN], |[low, high], height| [low.min(height), high.max(height)]);
            let mut line = format!("{}. ({}, {}, {}), free for {} m around, {} m between its lowest and highest ground", number + 1, m(at.x), m(at.y), m(at.z), m(*room), m((high - low).max(0.0)));
            if let Some((part, _)) = &near {
                line.push_str(&format!(", {} m from {}", m(part.away(flat(*at))), part.to));
            }
            for (_, name, is_seen) in &seen {
                line.push_str(&format!(", {} from {name}", if *is_seen { "seen" } else { "hidden" }));
            }
            let water = shores.nearest(*at).map(|water| (water.metres, edge_of(&measurer.path_of(water.entity))));
            if let Some((metres, edge)) = water.filter(|(_, edge)| near.as_ref().is_none_or(|(part, _)| part.to != *edge)) {
                line.push_str(&format!(", {} m from {edge}", m(metres)));
            }
            says.iter().for_each(|more| line.push_str(&format!(", {more}")));
            lines.push(line + ".");
        }
        let map = measurer.reaches().map(|reach| {
            let mut map = Map::of(reach, &Some(land), (&things, &measurer.waters(&shores), &ways, &measurer.placed()));
            found.iter().enumerate().for_each(|(number, (at, ..))| map.ring(*at, half, &(number + 1).to_string()));
            map
        });
        Ok((lines.join("\n"), map))
    }
}
