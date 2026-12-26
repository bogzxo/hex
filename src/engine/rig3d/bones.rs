//! The bones of a model, as they are drawn over it in the viewport and clicked there. Plain arithmetic like the gizmos, so it is
//! tested without a window.

use glam::{Affine3A, Vec2, Vec3};
use horizon::render3d::nanite::mesh3d::rig::Rig;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;

use super::super::camera3d::Eye;

/// Logical pixels from a bone within which a click means it, and within which two of them are equally near.
const NEAR: f32 = 14.0;
const SAME: f32 = 5.0;
/// Around its joint a bone comes before the one that ends there.
const JOINT: f32 = 6.0;

/// A line of a bone in the space of the model at rest: from its joint to one that hangs on it, or to the end of its skin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub joint: u32,
    pub from: Vec3,
    pub to: Vec3,
}

/// All lines of the bones that move a part of the skin. What lies above the hips is only there to hold them.
pub(super) fn lines(rig: &Rig, hips: Option<usize>) -> Vec<Line> {
    let places = rig.joints_of(&rig.rest());
    let point = |joint: usize| Vec3::from(places[joint].translation);
    let moves = rig.carriers_of(rig.bones.iter().map(|bone| bone.joint as usize));
    let mut hangs: Vec<Vec<usize>> = vec![vec![]; places.len()];
    for (joint, own) in rig.joints.iter().enumerate() {
        own.parent.iter().for_each(|parent| hangs[*parent as usize].push(joint));
    }
    let parent = |joint: usize| rig.joints[joint].parent.map(|parent| parent as usize);
    let holds: Vec<usize> = std::iter::successors(hips.and_then(parent), |joint| parent(*joint)).collect();
    let skin = |joint: usize| {
        let mut boxes = rig.bones.iter().filter(|bone| bone.joint as usize == joint && bone.low.cmple(bone.high).all()).peekable();
        boxes.peek()?;
        let middle = |(low, high): (Vec3, Vec3)| (low + high) * 0.5;
        let place = boxes.map(|bone| (places[joint] * bone.bind).transform_point3(middle((bone.low, bone.high))));
        Some(middle(place.fold((Vec3::MAX, Vec3::MIN), |(low, high), at| (low.min(at), high.max(at)))))
    };
    let mut lines = vec![];
    for joint in (0..places.len()).filter(|joint| moves[*joint] && !holds.contains(joint)) {
        let from = point(joint);
        // One that only marks an end counts where nothing else hangs.
        let some = hangs[joint].iter().any(|child| moves[*child]);
        let mut ends: Vec<Vec3> = hangs[joint].iter().filter(|child| moves[**child] || !some).map(|child| point(*child)).collect();
        if ends.is_empty() {
            // The box round the skin begins about at the joint, so its middle is half of the way.
            ends.extend(skin(joint).map(|middle| from + (middle - from) * 2.0));
        }
        let long = |to: &Vec3| from.distance_squared(*to) > 1.0e-8;
        lines.extend(ends.into_iter().filter(long).map(|to| Line { joint: joint as u32, from, to }));
    }
    lines
}

/// The bones under a point of the viewport. The one that a click means comes first, then those behind it.
pub(super) fn under(lines: &[Line], world: &Affine3A, eye: &Eye, size: Vec2, point: Vec2) -> Vec<u32> {
    let near = |line: &Line| {
        let ends = [line.from, line.to].map(|end| world.transform_point3(end));
        let (from, to) = (eye.on_screen(ends[0], size)?, eye.on_screen(ends[1], size)?);
        let along = to - from;
        let share = ((point - from).dot(along) / along.length_squared().max(1.0e-6)).clamp(0.0, 1.0);
        let away = point.distance(from + along * share);
        if away > NEAR {
            return None;
        }
        let place = ends[0].lerp(ends[1], share);
        let first = if point.distance(from) < JOINT { eye.metres_per_pixel(place, size) * JOINT } else { 0.0 };
        let deep = (place - eye.at).dot(eye.ahead()) - first;
        // Whether the pointer is on it, or how far beside it.
        Some((line.joint, (away - SAME).max(0.0), deep))
    };
    let mut found: Vec<_> = lines.iter().filter_map(near).collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    let mut joints = vec![];
    for (joint, ..) in found {
        if !joints.contains(&joint) {
            joints.push(joint);
        }
    }
    joints
}

/// Goes on to what lies behind when somebody clicks the same spot again.
#[derive(Debug, Default)]
pub(super) struct Clicks {
    last: Option<(Vec2, Vec<u32>, usize)>,
}

impl Clicks {
    pub fn choose(&mut self, point: Vec2, found: Vec<u32>) -> Option<u32> {
        let at = match &self.last {
            Some((before, same, at)) if before.distance(point) < 4.0 && *same == found && !found.is_empty() => (at + 1) % found.len(),
            _ => 0,
        };
        let chosen = found.get(at).copied();
        self.last = Some((point, found, at));
        chosen
    }
}

/// How a bone is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    pub fill: Color,
    /// Drawn around it where it is selected or under the pointer.
    pub edge: Option<Color>,
}

/// Draws bones over the model, those with an edge last.
pub(super) fn paint(canvas: &mut Canvas, lines: &[Line], world: &Affine3A, eye: &Eye, view: Rect, look: impl Fn(u32) -> Look) {
    let seen = |place: Vec3| Some(view.min() + eye.on_screen(world.transform_point3(place), view.size())?);
    for on_top in [false, true] {
        for line in lines {
            let Look { fill, edge } = look(line.joint);
            let (Some(from), Some(to)) = (seen(line.from), seen(line.to)) else { continue };
            if edge.is_some() != on_top {
                continue;
            }
            let long = from.distance(to);
            let along = (to - from).normalize_or_zero();
            let waist = from + along * long * 0.15;
            let side = along.perp() * (long * 0.08).clamp(1.5, 8.0);
            let points = [from, waist + side, to, waist - side];
            canvas.fill_convex_polygon(&points, fill);
            canvas.circle(from, 2.5, fill.with_alpha(1.0));
            if let Some(edge) = edge {
                canvas.stroke_polyline(&points, 1.5, edge, true);
            }
        }
    }
}
