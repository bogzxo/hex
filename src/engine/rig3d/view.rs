//! What the Rig Editor draws over the model in the viewport, and what a click there means.

use glam::{Affine3A, Vec2, Vec3};
use horizon::motion::Role;
use horizon::scene_view::CameraSight;
use horizon_core::Rect;
use horizon_ui::overlay::{Form, Shape, Shapes};
use horizon_ui::{Paint, Theme};

use super::panel::sign;
use super::{Part, RigEditor, Stage, bones, colliders, title};

impl RigEditor {
    pub(super) fn lines(&self) -> Vec<bones::Line> {
        let hips = self.edit.as_ref().and_then(|edit| edit.mapping().body.get(Role::Hips));
        self.rig.as_ref().map_or(vec![], |rig| bones::lines(rig, hips))
    }

    /// The bones or the colliders in the world, each with its joint. `world` is where the model stands.
    fn forms(&self, world: &Affine3A) -> Vec<(u32, Form)> {
        match (self.stage, &self.edit) {
            (_, None) => vec![],
            (Stage::BoneMapping, Some(_)) => self.lines().iter().map(|line| (line.joint, line.form(world))).collect(),
            (Stage::Ragdoll, Some(edit)) => edit.shapes().iter().map(|shape| (shape.joint, colliders::form(shape, world))).collect(),
        }
    }

    /// The joints under a point of the window, the one that a click means first.
    pub(super) fn under(&self, point: Vec2, sight: &CameraSight, world: &Affine3A) -> Vec<u32> {
        let shapes: Shapes = self.forms(world).into_iter().map(|(joint, form)| Shape::new(form).of(joint)).collect();
        shapes.under(sight, point)
    }

    /// A click in the viewport. The same spot again means what lies behind.
    pub fn click_at(&mut self, point: Vec2, sight: &CameraSight, world: &Affine3A) {
        let found = self.under(point, sight, world);
        let joint = self.clicks.choose(point, found);
        self.click(joint);
    }

    /// What is said beside a point of the window.
    pub fn hint_at(&self, point: Vec2, sight: &CameraSight, world: &Affine3A) -> Option<String> {
        let joint = *self.under(point, sight, world).first()?;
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

    /// How the bone or the collider of a joint is drawn. `strong` is one that is selected or under the pointer, and its line.
    fn drawn(&self, joint: u32, form: Form, theme: &Theme, strong: Option<horizon_core::Color>) -> Shape {
        let shape = Shape::new(form);
        if self.stage == Stage::Ragdoll {
            let ink = strong.unwrap_or(theme.accent);
            return if strong.is_some() { shape.filled(ink.with_alpha(0.25)).lined(2.0, ink) } else { shape.filled(ink.with_alpha(0.1)).lined(1.0, ink) };
        }
        let mapped = self.edit.as_ref().filter(|edit| !edit.anatomy().four_legs).map(|edit| edit.mapping());
        let role = mapped.and_then(|mapping| Some((mapping, mapping.role_of(joint as usize)?)));
        let fill = role.map_or(theme.quiet().with_alpha(0.35), |(mapping, role)| sign(mapping.state(role), theme).0.with_alpha(0.8));
        let shape = shape.filled(fill);
        strong.map_or(shape.clone(), |ink| shape.lined(1.5, ink))
    }

    /// Draws the bones or the colliders over the model, those that are selected or under the pointer last. They end at the
    /// edge of `view`, since the model goes on beyond it when the camera is close. `pointer` is where the mouse is, if it is over
    /// the viewport.
    pub fn paint_view(&self, ctx: &mut Paint<'_>, view: Rect, sight: &CameraSight, world: &Affine3A, pointer: Option<Vec2>) {
        let (Some(edit), Some(rig)) = (&self.edit, &self.rig) else { return };
        let theme = *ctx.theme;
        let hot = pointer.filter(|_| !self.is_sliding()).and_then(|at| self.under(at, sight, world).first().copied());
        let chosen = self.joint().filter(|_| self.part.is_some());
        let strong = |joint: u32| match joint {
            joint if chosen == Some(joint) => Some(theme.text),
            joint if hot == Some(joint) => Some(theme.accent),
            _ => None,
        };
        let mut forms = self.forms(world);
        forms.sort_by_key(|(joint, _)| (chosen == Some(*joint), hot == Some(*joint)));
        let mut shapes: Shapes = forms.into_iter().map(|(joint, form)| self.drawn(joint, form, &theme, strong(joint))).collect();
        let limited = edit.shapes().iter().filter(|_| self.stage == Stage::Ragdoll).find(|shape| Some(shape.joint) == chosen);
        if let Some(shape) = limited {
            let joint = rig.joints_of(&rig.rest())[shape.joint as usize].translation.into();
            colliders::limit_shapes(shape, joint, world, theme.warning()).for_each(|line| shapes.push(line));
        }
        ctx.canvas.clipped(view, |canvas| shapes.paint(canvas, sight));
    }

    /// Whether the next click in the viewport maps a bone to what is selected.
    pub fn maps_a_click(&self) -> bool {
        self.stage == Stage::BoneMapping && self.takes_click && matches!(self.part, Some(Part::Role(_)))
    }
}
