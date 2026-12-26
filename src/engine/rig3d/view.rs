//! What the Rig Editor draws over the model in the viewport, and what a click there means.

use glam::{Affine3A, Vec2, Vec3};
use horizon::motion::Role;
use horizon_core::Rect;
use horizon_ui::Paint;

use super::super::camera3d::Eye;
use super::panel::sign;
use super::{Part, RigEditor, Stage, bones, colliders, title};

impl RigEditor {
    pub(super) fn lines(&self) -> Vec<bones::Line> {
        let hips = self.edit.as_ref().and_then(|edit| edit.mapping().body.get(Role::Hips));
        self.rig.as_ref().map_or(vec![], |rig| bones::lines(rig, hips))
    }

    /// The bones or colliders under a point of the viewport, the one that a click means first. `world` is where the model stands.
    fn under(&self, point: Vec2, size: Vec2, eye: &Eye, world: &Affine3A) -> Vec<u32> {
        match (self.stage, &self.edit) {
            (_, None) => vec![],
            (Stage::BoneMapping, Some(_)) => bones::under(&self.lines(), world, eye, size, point),
            (Stage::Ragdoll, Some(edit)) => colliders::under(edit.shapes(), world, eye, size, point),
        }
    }

    /// A click in the viewport, which is `size` large. The same spot again means what lies behind.
    pub fn click_at(&mut self, point: Vec2, size: Vec2, eye: &Eye, world: &Affine3A) {
        let found = self.under(point, size, eye, world);
        let joint = self.clicks.choose(point, found);
        self.click(joint);
    }

    /// The tooltip for a point of the viewport.
    pub fn hint_at(&self, point: Vec2, size: Vec2, eye: &Eye, world: &Affine3A) -> Option<String> {
        let joint = *self.under(point, size, eye, world).first()?;
        Some(match self.edit.as_ref()?.mapping().role_of(joint as usize) {
            Some(role) => format!("{}, mapped to {}", self.name_of(joint), title(role)),
            None => self.name_of(joint).to_owned(),
        })
    }

    /// The room that the selected bone and its collider take up, so that the camera can go there.
    pub fn bounds(&self, world: &Affine3A) -> Option<(Vec3, Vec3)> {
        let joint = self.joint()?;
        let lines = self.lines();
        let bones = lines.iter().filter(|line| line.joint == joint).flat_map(|line| [(line.from, 0.0), (line.to, 0.0)]);
        let capsule = self.shape().into_iter().flat_map(|shape| shape.ends.map(|end| (end, shape.radius)));
        let scale = world.matrix3.determinant().abs().cbrt();
        bones.chain(capsule).map(|(at, round)| (world.transform_point3(at), Vec3::splat(round * scale))).fold(None, |room, (at, round)| {
            let (low, high) = room.unwrap_or((Vec3::MAX, Vec3::MIN));
            Some((low.min(at - round), high.max(at + round)))
        })
    }

    /// Draws the bones or the colliders over the model. `pointer` is where the mouse is, if it is over the viewport.
    pub fn paint_view(&self, ctx: &mut Paint<'_>, view: Rect, eye: &Eye, world: &Affine3A, pointer: Option<Vec2>) {
        let (Some(edit), Some(rig)) = (&self.edit, &self.rig) else { return };
        let theme = *ctx.theme;
        let hot = pointer.filter(|_| !self.is_sliding()).and_then(|at| self.under(at - view.min(), view.size(), eye, world).first().copied());
        let chosen = self.joint().filter(|_| self.part.is_some());
        match self.stage {
            Stage::BoneMapping => {
                let mapping = edit.mapping();
                let generic = edit.anatomy().four_legs;
                bones::paint(ctx.canvas, &self.lines(), world, eye, view, |joint| {
                    let role = mapping.role_of(joint as usize).filter(|_| !generic);
                    let fill = role.map_or(theme.text_dim().with_alpha(0.35), |role| sign(mapping.state(role), &theme).0.with_alpha(0.8));
                    let edge = if chosen == Some(joint) { Some(theme.text) } else { (hot == Some(joint)).then_some(theme.accent) };
                    bones::Look { fill, edge }
                });
            }
            Stage::Ragdoll => {
                let selected = edit.shapes().iter().find(|shape| Some(shape.joint) == chosen);
                for shape in edit.shapes().iter().filter(|shape| Some(shape.joint) != chosen) {
                    let look = if hot == Some(shape.joint) { (0.25, 2.0) } else { (0.1, 1.0) };
                    let look = colliders::Look { ink: theme.accent, fill: look.0, width: look.1 };
                    colliders::paint(ctx.canvas, shape, world, eye, view, look);
                }
                if let Some(shape) = selected {
                    let look = colliders::Look { ink: theme.text, fill: 0.25, width: 2.0 };
                    colliders::paint(ctx.canvas, shape, world, eye, view, look);
                    let joint = rig.joints_of(&rig.rest())[shape.joint as usize].translation.into();
                    colliders::paint_limit(ctx.canvas, shape, joint, world, eye, view, theme.warning());
                }
            }
        }
    }

    /// Whether the next click in the viewport maps a bone to what is selected.
    pub fn maps_a_click(&self) -> bool {
        self.stage == Stage::BoneMapping && self.takes_click && matches!(self.part, Some(Part::Role(_)))
    }
}
