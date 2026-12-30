//! Writes outlines, walls and openings to a scene in one edit.

use glam::{Vec2, Vec3, Vec4};
use horizon::build3d::{FloorPlan, Opening};

use super::document::{self, Document, Write};

pub(super) const PLAN: &str = "FloorPlan3D";
pub(super) const OPENING: &str = "Opening3D";
/// A wall that was removed while its opening remained in the scene.
pub(super) const MISSING_WALL: u32 = i32::MAX as u32;
const PATH: &str = "Path3D";

pub(super) fn component(document: &Document, index: usize, kind: &str) -> Option<usize> {
    document
        .entities
        .get(index)?
        .components
        .iter()
        .position(|part| part.kind == kind)
}

pub(super) fn path_fields(points: &[Vec2]) -> Vec<(String, String)> {
    let points = points
        .iter()
        .map(|v| document::triple(Vec3::new(v.x, 0.0, v.y)))
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        ("points".into(), format!("[{points}]")),
        ("closed".into(), "true".into()),
        ("corners".into(), "sharp".into()),
    ]
}

pub(super) fn outline_fields(points: &[Vec2]) -> Vec<String> {
    path_fields(points)
        .into_iter()
        .map(|(key, value)| format!("{key}: {value}"))
        .collect()
}

pub(super) fn rectangle() -> [Vec2; 4] {
    [
        Vec2::new(-4.0, -3.0),
        Vec2::new(4.0, -3.0),
        Vec2::new(4.0, 3.0),
        Vec2::new(-4.0, 3.0),
    ]
}

pub(super) fn walls_text(walls: &[[Vec2; 2]]) -> String {
    let walls = walls
        .iter()
        .map(|&[a, b]| document::quadruple(Vec4::new(a.x, a.y, b.x, b.y)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{walls}]")
}

pub(super) fn create_opening(
    document: &mut Document,
    parent: usize,
    opening: Opening,
    name: &str,
    model: &str,
) -> Result<(), String> {
    let fields = format!(
        "wall: {}\nalong: {}\nsize: ({}, {})\nsill: {}\nfloor: {}\nmodel: {}",
        opening.wall,
        opening.along,
        opening.size.x,
        opening.size.y,
        opening.sill,
        opening.floor,
        document::quoted(model)
    );
    (document
        .entities
        .get(parent)
        .and_then(|node| node.component(PLAN))
        .is_some())
    .then_some(())
    .ok_or("An opening needs a floor plan")?;
    document.create_3d(
        Some(parent),
        name,
        Some((OPENING, &fields)),
        Vec3::ZERO,
        None,
    )
}

pub(super) fn move_wall(plan: &FloorPlan, wall: u32, metres: f32) -> Result<FloorPlan, String> {
    let [a, b] = plan.wall(wall).ok_or("Select a wall first")?;
    let along = (b - a).try_normalize().ok_or("The wall has no length")?;
    let shift = along.perp() * metres;
    let mut next = plan.clone();
    if (wall as usize) < plan.outline.len() {
        let i = wall as usize;
        let j = (i + 1) % next.outline.len();
        next.outline[i] += shift;
        next.outline[j] += shift;
        // Endpoints attached to the moved wall follow its displacement. Endpoints attached to
        // its neighbours keep their fraction along those walls as they shorten or lengthen.
        let count = plan.outline.len();
        let adjacent = [(i + count - 1) % count, i, j];
        for point in next.inner_walls.iter_mut().flatten() {
            for edge in adjacent {
                let end = (edge + 1) % count;
                let distance = plan.outline[edge].distance(plan.outline[end]);
                let fraction = (*point - plan.outline[edge])
                    .dot(plan.outline[end] - plan.outline[edge])
                    / (distance * distance);
                if !(0.0..=1.0).contains(&fraction) {
                    continue;
                }
                let old = plan.outline[edge].lerp(plan.outline[end], fraction);
                if point.distance(old) < 0.002 {
                    *point = next.outline[edge].lerp(next.outline[end], fraction);
                    break;
                }
            }
        }
    } else {
        let wall = &mut next.inner_walls[wall as usize - plan.outline.len()];
        for point in wall {
            *point += shift;
            // An interior wall that reaches the outside follows the nearest exterior edge.
            if let Some(projected) = nearest(&next.outline, *point, metres.abs() + 0.01) {
                *point = projected;
            }
        }
    }
    next.rooms().map_err(|why| why.to_string())?;
    Ok(next)
}

pub(super) fn nearest(outline: &[Vec2], at: Vec2, tolerance: f32) -> Option<Vec2> {
    walls(outline)
        .map(|[a, b]| {
            let t = (at - a).dot(b - a) / a.distance_squared(b).max(1e-8);
            a.lerp(b, t.clamp(0.0, 1.0))
        })
        .filter(|point| at.distance(*point) <= tolerance)
        .min_by(|a, b| at.distance_squared(*a).total_cmp(&at.distance_squared(*b)))
}

pub(super) fn walls(outline: &[Vec2]) -> impl Iterator<Item = [Vec2; 2]> + '_ {
    outline
        .iter()
        .copied()
        .zip(outline.iter().copied().cycle().skip(1))
        .map(|(a, b)| [a, b])
}

pub(super) fn write_plan(
    document: &mut Document,
    index: usize,
    next: &FloorPlan,
    record: bool,
) -> Result<(), String> {
    let part = component(document, index, PLAN).ok_or("Can't find the floor plan")?;
    let path = match component(document, index, PATH) {
        Some(path) => Write::Fields(Some(path), path_fields(&next.outline)),
        None => Write::Component(PATH.into(), path_fields(&next.outline)),
    };
    document.write_all(
        vec![
            (index, path),
            (
                index,
                Write::Fields(
                    Some(part),
                    vec![("inner_walls".into(), walls_text(&next.inner_walls))],
                ),
            ),
        ],
        record,
    )
}

pub(super) fn replace_plan(
    document: &mut Document,
    index: usize,
    previous: &FloorPlan,
    next: &FloorPlan,
    remap: impl Fn(u32, f32) -> (u32, f32),
) -> Result<(), String> {
    let before = document.source.clone();
    let result = write_plan(document, index, next, false).and_then(|_| {
        remap_openings(
            document,
            index,
            previous.outline.len() + previous.inner_walls.len(),
            remap,
        )
    });
    if result.is_ok() {
        document.finish_edit(before);
    } else {
        document.cancel_edit(before);
    }
    result
}

pub(super) fn remap_openings(
    document: &mut Document,
    index: usize,
    old_count: usize,
    remap: impl Fn(u32, f32) -> (u32, f32),
) -> Result<(), String> {
    let writes = document
        .children_of(index)
        .filter_map(|child| {
            let part = component(document, child, OPENING)?;
            let fields = &document.entities[child].components[part].fields;
            let value = |field| {
                document::field_value(fields, &document.source, &[field]).and_then(document::number)
            };
            let wall = value("wall").unwrap_or(0.0) as u32;
            if wall as usize >= old_count {
                return None;
            }
            let along = value("along").unwrap_or(1.0);
            let (next, distance) = remap(wall, along);
            if next == wall && distance == along {
                return None;
            }
            Some((
                child,
                Write::Fields(
                    Some(part),
                    vec![
                        ("wall".into(), next.to_string()),
                        ("along".into(), distance.to_string()),
                    ],
                ),
            ))
        })
        .collect();
    document.write_all(writes, false)
}
