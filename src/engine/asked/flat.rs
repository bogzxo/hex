//! The same questions about places in a 2D scene. There x goes to the right and y up, and what counts are the sizes that are
//! written for entities and their colliders, those of their prefabs included.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use glam::{Affine2, Vec2};
use horizon_agent::answer::Lines;

use super::super::document::{Document, tuple};
use super::super::prefabs::{self, Look};
use super::Scene;
use super::measure::{Ask, MOST_NEAR, MOST_POINTS, What, metres};

/// How far from a place something is near it.
const NEAR: f32 = 64.0;
/// How far down the ground is looked for.
const DEEP: f32 = 100_000.0;

/// An upright box in the scene.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    low: Vec2,
    high: Vec2,
}

impl Area {
    /// The one around a box of `size` whose middle is at `middle`, in the space of an entity.
    fn around(world: Affine2, middle: Vec2, size: Vec2) -> Self {
        let half = size.abs() * 0.5;
        let corners = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)];
        let corners = corners.map(|corner| world.transform_point2(middle + corner * half));
        Self { low: corners.into_iter().reduce(Vec2::min).unwrap_or_default(), high: corners.into_iter().reduce(Vec2::max).unwrap_or_default() }
    }

    /// The free way between two along x and along y. Below zero they overlap by so much.
    fn gap(&self, other: &Self) -> Vec2 {
        (other.low - self.high).max(self.low - other.high)
    }

    fn away(&self, at: Vec2) -> f32 {
        at.distance(at.clamp(self.low, self.high))
    }

    /// After which share of the way from `from` to `to` a line meets it. One that begins inside meets it at once.
    fn meets(&self, from: Vec2, to: Vec2) -> Option<f32> {
        let (mut first, mut last) = (0.0_f32, 1.0_f32);
        for axis in 0..2 {
            let (from, way) = (from[axis], to[axis] - from[axis]);
            if way.abs() < 1e-6 {
                if from < self.low[axis] || from > self.high[axis] {
                    return None;
                }
                continue;
            }
            let (one, other) = ((self.low[axis] - from) / way, (self.high[axis] - from) / way);
            first = first.max(one.min(other));
            last = last.min(one.max(other));
        }
        (first <= last).then_some(first)
    }

    fn says(&self) -> String {
        format!("{} large, from {} to {}", place(self.high - self.low), place(self.low), place(self.high))
    }
}

/// With two decimals.
fn place(at: Vec2) -> String {
    tuple((at * 100.0).round() / 100.0)
}

fn point(numbers: &[f32]) -> Result<Vec2, String> {
    match numbers {
        [x, y] if x.is_finite() && y.is_finite() => Ok(Vec2::new(*x, *y)),
        _ => Err("In a 2D scene a point is [x, y].".to_owned()),
    }
}

/// How far it is from one place to another, in words such as `48 right, 50 up, 69.31 straight`.
fn way(by: Vec2) -> String {
    let sides = [(by.x, "right", "left"), (by.y, "up", "down")];
    let mut parts: Vec<String> = sides.iter().filter(|(by, ..)| by.abs() >= 0.005).map(|(by, more, less)| format!("{} {}", metres(by.abs()), if *by > 0.0 { more } else { less })).collect();
    match parts.len() {
        0 => "the same place".to_owned(),
        1 => parts.swap_remove(0),
        _ => format!("{}, {} straight", parts.join(", "), metres(by.length())),
    }
}

/// A scene with the prefabs that were read for it.
struct Flat<'a> {
    scene: &'a Scene,
    paths: Vec<String>,
    prefabs: RefCell<HashMap<String, Option<Rc<Document>>>>,
}

impl Flat<'_> {
    fn look(&self, id: usize) -> Look {
        prefabs::look(&self.scene.document, id, &mut |base| {
            let mut known = self.prefabs.borrow_mut();
            let read = || prefabs::locate(&self.scene.root, base).and_then(|path| Document::load_alone(&path)).ok().map(Rc::new);
            known.entry(base.to_owned()).or_insert_with(read).clone()
        })
    }

    fn at(&self, id: usize) -> Vec2 {
        self.scene.document.world(id).translation
    }

    /// The size that is written for an entity, and each of its colliders with its name.
    fn areas(&self, id: usize) -> (Option<Area>, Vec<(String, Area)>) {
        let (look, world) = (self.look(id), self.scene.document.world(id));
        let own = look.size.map(|size| Area::around(world, (Vec2::splat(0.5) - look.pivot) * size, size));
        let shapes = look.colliders.iter().filter(|shape| shape.size != Vec2::ZERO);
        (own, shapes.map(|shape| (format!("{}2D {}", shape.kind, shape.name), Area::around(world, shape.offset, shape.size))).collect())
    }

    /// The box that stands for an entity where another one is measured from it: its colliders, or else its size.
    fn body(&self, id: usize) -> Option<Area> {
        let (own, shapes) = self.areas(id);
        let solid = shapes.iter().filter(|(name, _)| name.starts_with("Collider")).map(|(_, area)| *area);
        solid.reduce(|one, other| Area { low: one.low.min(other.low), high: one.high.max(other.high) }).or(own)
    }

    /// The first collider on the way from one place to another, not counting those of `without`.
    fn first_on(&self, from: Vec2, to: Vec2, without: Option<usize>) -> Option<(f32, usize)> {
        let ids = (0..self.paths.len()).filter(|id| Some(*id) != without);
        let hits = ids.flat_map(|id| {
            let shapes = self.areas(id).1.into_iter().filter(|(name, _)| name.starts_with("Collider"));
            shapes.filter_map(|(_, area)| area.meets(from, to)).map(move |share| (share, id)).collect::<Vec<_>>()
        });
        hits.min_by(|a, b| a.0.total_cmp(&b.0))
    }

    fn entity(&self, ask: &Ask, question: &str) -> Result<usize, String> {
        self.scene.at(ask.entity.as_deref().ok_or(question)?)
    }
}

/// Answers a question about a 2D scene.
pub(super) fn answer(scene: &Scene, ask: &Ask) -> Result<String, String> {
    let flat = Flat { scene, paths: scene.paths(), prefabs: RefCell::default() };
    let paths = &flat.paths;
    let mut lines = Lines::new(MOST_POINTS + 10);
    match ask.what {
        What::Distance => {
            let one = flat.entity(ask, "From what? Give entity.")?;
            let (to, name, other) = match (&ask.to, ask.points.as_slice()) {
                (Some(to), _) => {
                    let id = scene.at(to)?;
                    (flat.at(id), format!("{} at ", paths[id]), flat.body(id))
                }
                (None, [to]) => (point(to)?, String::new(), None),
                _ => return Err("To where? Give to, or one point.".to_owned()),
            };
            lines.note(&format!("From {} at {} to {name}{}: {}.", paths[one], place(flat.at(one)), place(to), way(to - flat.at(one))));
            if let (Some(one), Some(other)) = (flat.body(one), other) {
                let gap = one.gap(&other);
                let along = |by: f32| if by >= 0.0 { format!("{} free", metres(by)) } else { format!("{} of overlap", metres(-by)) };
                lines.note(&format!("Between their boxes: {} along x, {} along y.", along(gap.x), along(gap.y)));
            }
        }
        What::Size => {
            let id = flat.entity(ask, "The size of what? Give entity.")?;
            let (own, shapes) = flat.areas(id);
            match own {
                Some(area) => lines.note(&format!("{} at {} is {}.", paths[id], place(flat.at(id)), area.says())),
                None => lines.note(&format!("{} at {} has no size written, so its image decides.", paths[id], place(flat.at(id)))),
            }
            for (name, area) in shapes {
                lines.note(&format!("  {name} is {}", area.says()));
            }
        }
        What::Near => {
            let at = match (ask.points.as_slice(), &ask.entity) {
                ([at], _) => point(at)?,
                ([], Some(entity)) => flat.at(scene.at(entity)?),
                _ => return Err("Near what? Give one point, or entity.".to_owned()),
            };
            let radius = ask.radius.unwrap_or(NEAR).max(0.0);
            let away = |id: usize| flat.body(id).map_or_else(|| flat.at(id).distance(at), |area| area.away(at));
            let mut found: Vec<(f32, usize)> = (0..paths.len()).map(|id| (away(id), id)).filter(|(away, _)| *away <= radius).collect();
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            lines.note(&format!("Within {} of {} ({}):", metres(radius), place(at), found.len()));
            for (away, id) in found.iter().take(MOST_NEAR) {
                lines.push(&format!("  {} {}", metres(*away), scene.line(*id, &paths[*id])));
            }
            if found.len() > MOST_NEAR {
                lines.note(&format!("  and {} more. A smaller radius has fewer.", found.len() - MOST_NEAR));
            }
        }
        What::Ray => {
            let [from, to] = ask.points.as_slice() else { return Err("A ray has two points, from and to.".to_owned()) };
            let (from, to) = (point(from)?, point(to)?);
            match flat.first_on(from, to, None) {
                Some((share, id)) => lines.note(&format!("It meets {} at {}, after {}.", paths[id], place(from.lerp(to, share)), metres(from.distance(to) * share))),
                None => lines.note(&format!("No collider is on the way, {}.", metres(from.distance(to)))),
            }
        }
        What::Ground => {
            let without = ask.entity.as_deref().map(|entity| scene.at(entity)).transpose()?;
            let mut points = ask.points.iter().map(|at| point(at)).collect::<Result<Vec<_>, _>>()?;
            if let (true, Some(id)) = (points.is_empty(), without) {
                points.push(flat.at(id));
            }
            if points.is_empty() || points.len() > MOST_POINTS {
                return Err(format!("Below what? Give 1 to {MOST_POINTS} points, or entity."));
            }
            for at in points {
                let line = match flat.first_on(at, at - Vec2::Y * DEEP, without) {
                    Some((share, id)) => format!("{} {}, {} below", place(at - Vec2::Y * DEEP * share), paths[id], metres(DEEP * share)),
                    None => format!("{} nothing", place(at)),
                };
                lines.push(&line);
            }
        }
        What::Along => return Err("A 2D scene has no paths. distance, size, near, ray and ground work in it.".to_owned()),
    }
    Ok(lines.finish("Ask for fewer points."))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const LEVEL: &str = "scene 2d\n\nentity Ground {\n    position: (0, -96),\n    size: (400, 32),\n    Collider2D solid { size: (400, 32) },\n}\n\nentity Hero: prefabs.hero {\n    position: (-96, -66),\n}\n\nentity Block {\n    position: (-48, -16),\n    size: (32, 32),\n    Collider2D solid { size: (32, 32) },\n}\n\nentity Lamp {\n    position: (300, 0),\n}\n";
    const HERO: &str = "prefab 2d\nentity Hero {\n    size: (24, 28),\n    Collider2D feet { size: (18, 26), offset: (0, -1) },\n    Hitbox2D stomp { size: (16, 6), offset: (0, -13) },\n}\n";

    #[test]
    fn a_2d_scene_is_measured_with_the_boxes_of_its_prefabs() {
        let (folder, scene) = super::super::tests::project(LEVEL);
        std::fs::write(folder.path().join("prefabs/hero.prefab.hor"), HERO).expect("a prefab");
        let ask = |ask: Value| answer(&scene, &serde_json::from_value(ask).expect("a question"));
        let said = |question: Value| ask(question).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(
            said(json!({ "what": "distance", "entity": "Hero", "to": "Block" })),
            "From Hero at (-96, -66) to Block at (-48, -16): 48 right, 50 up, 69.31 straight.\nBetween their boxes: 23 free along x, 22 free along y."
        );
        assert_eq!(said(json!({ "what": "distance", "entity": "Hero", "points": [[-96, 80]] })), "From Hero at (-96, -66) to (-96, 80): 146 up.");
        assert_eq!(
            said(json!({ "what": "size", "entity": "Hero" })),
            "Hero at (-96, -66) is (24, 28) large, from (-108, -80) to (-84, -52).\n  Collider2D feet is (18, 26) large, from (-105, -80) to (-87, -54)\n  Hitbox2D stomp is (16, 6) large, from (-104, -82) to (-88, -76)"
        );
        assert!(said(json!({ "what": "size", "entity": "Lamp" })).contains("no size written"));
        assert_eq!(said(json!({ "what": "ray", "points": [[-48, -79], [-48, 100]] })), "It meets Block at (-48, -32), after 47.");
        assert_eq!(said(json!({ "what": "ray", "points": [[0, 0], [100, 0]] })), "No collider is on the way, 100.");
        assert_eq!(said(json!({ "what": "ground", "points": [[-48, 80], [900, 0]], })), "(-48, 0) Block, 80 below\n(900, 0) nothing");
        assert_eq!(said(json!({ "what": "ground", "entity": "Hero" })), "(-96, -80) Ground, 14 below");
        let near = said(json!({ "what": "near", "entity": "Hero", "radius": 40 }));
        assert!(near.starts_with("Within 40 of (-96, -66) (2):\n  0 Hero: prefabs.hero") && near.contains("\n  14 Ground") && !near.contains("Lamp"), "{near}");
        assert!(ask(json!({ "what": "along", "entity": "Hero" })).is_err() && ask(json!({ "what": "ray", "points": [[1, 2, 3], [1, 2, 3]] })).is_err());
    }
}
