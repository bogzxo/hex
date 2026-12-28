//! The bones of a model, as they are drawn over it in the viewport and clicked there.

use glam::{Affine3A, Vec3};
use horizon::render3d::nanite::mesh3d::rig::Rig;
use horizon_ui::overlay::Form;

/// A line of a bone in the space of the model at rest: from its joint to one that hangs on it, or to the end of its skin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub joint: u32,
    pub from: Vec3,
    pub to: Vec3,
}

impl Line {
    /// What it is in the world, where the model stands at `world`.
    pub fn form(&self, world: &Affine3A) -> Form {
        Form::Bone { from: world.transform_point3(self.from), to: world.transform_point3(self.to) }
    }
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
