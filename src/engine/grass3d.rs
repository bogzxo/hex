//! Paints grass on the ground in the 3D view, and lets it grow there. The tool that pulls the faces of blocks is a
//! brush where a field of grass is chosen.

use glam::{Vec2, Vec3};
use horizon::components3d::{Grass3D, GrassField3D, GrassPaint};
use horizon::physics3d::{Filter, Physics3D};
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_input::{InputEvent, Key};
use horizon_ui::Theme;

use super::camera3d::Eye;
use super::document::Document;
use super::gizmos::Tool;
use super::world3d::DocumentWorld3D;
use super::EngineWorkspaceView;

pub(super) const GRASS: &str = "GrassField3D";

/// How far away the ground may be that is painted on, in metres.
const FAR: f32 = 1_000.0;
/// How much of the way to its density a soft brush goes at each place of the pointer.
const FLOW: f32 = 0.35;

pub(super) struct Brush {
    /// Metres.
    pub radius: f32,
    stroke: Option<Stroke>,
}

impl Default for Brush {
    fn default() -> Self {
        Self { radius: 2.0, stroke: None }
    }
}

/// What is painted while the button is held. All of it is one step of undo.
struct Stroke {
    index: usize,
    component: usize,
    field: GrassField3D,
    paint: GrassPaint,
    middle: Vec3,
    erase: bool,
    last: Option<Vec3>,
    before: String,
}

impl Brush {
    pub fn is_painting(&self) -> bool {
        self.stroke.is_some()
    }

    fn resize(&mut self, larger: bool) {
        let radius = self.radius * if larger { 1.25 } else { 0.8 };
        self.radius = radius.clamp(0.5, 50.0);
    }
}

/// Brings the ground up to date when something in the scene has changed, and lets the grass on it grow by a frame.
/// Whether there is more to come. `provide` hands the shapes of the models to physics.
pub(super) fn grow(
    scene: &mut DocumentWorld3D,
    fields: &[(horizon::scene::ComponentId, Vec3)],
    changed: bool,
    provide: impl FnOnce(&mut horizon::scene::World),
) -> bool {
    let world = &mut scene.world;
    if fields.is_empty() && !world.resources.contains::<Grass3D>() {
        return false;
    }
    if changed || !world.resources.contains::<Physics3D>() {
        provide(world);
        Grass3D::find_ground(world);
    }
    Grass3D::grow(world, fields) || world.resources.get::<Grass3D>().is_some_and(Grass3D::is_growing)
}

/// The ground that a ray meets first.
fn ground(scene: &DocumentWorld3D, ray: (Vec3, Vec3)) -> Option<Vec3> {
    let physics = scene.world.resources.get::<Physics3D>()?;
    physics.raycast(ray.0, ray.1, FAR, Filter::default()).map(|hit| hit.point)
}

/// The ring that the brush would paint in, a little above the ground, so that it is seen on it.
pub(super) fn paint_ring(canvas: &mut Canvas, theme: &Theme, eye: &Eye, area: Rect, scene: &DocumentWorld3D, brush: &Brush, at: Vec2) {
    let Some(middle) = ground(scene, eye.ray(at - area.min(), area.size())) else { return };
    let ring: Option<Vec<_>> = (0..48)
        .map(|step| {
            let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
            let from = middle + Vec3::new(cos, 0.0, sin) * brush.radius;
            // It goes up and down with the land.
            let on = ground(scene, (from + Vec3::Y * brush.radius, Vec3::NEG_Y));
            let on = on.filter(|on| (on.y - middle.y).abs() < brush.radius).unwrap_or(from);
            eye.on_screen(on + Vec3::Y * 0.02, area.size()).map(|at| area.min() + at)
        })
        .collect();
    let erase = brush.stroke.as_ref().is_some_and(|stroke| stroke.erase);
    if let Some(ring) = ring {
        canvas.stroke_polyline(&ring, 2.0, if erase { theme.danger } else { theme.accent }, true);
    }
}

impl EngineWorkspaceView {
    /// The chosen field of grass, as its entity and component, while the brush is out.
    pub(super) fn chosen_grass(&self) -> Option<(usize, usize)> {
        if self.viewport.tool != Tool::Rect {
            return None;
        }
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = &document.entities[index];
        let component = node.components.iter().position(|component| component.kind == GRASS)?;
        (!node.locked(&document.source)).then_some((index, component))
    }

    /// Begins a stroke at a point of the window. With `erase` it takes grass away.
    pub(super) fn begin_stroke(&mut self, point: Vec2, area: Rect, erase: bool) -> bool {
        let Some((index, component)) = self.chosen_grass() else { return false };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return false };
        let Some(id) = view.scene.id_of(index) else { return false };
        let world = &view.scene.world;
        let (Some(field), Some(place)) = (world.get::<GrassField3D>(id), world.world_matrix(id)) else { return false };
        let field = field.clone();
        let Some(paint) = GrassPaint::read(&field.painted) else {
            self.push_console("What was painted in this field can't be read, so it isn't painted over".into(), true);
            return true;
        };
        view.brush.stroke = Some(Stroke {
            index,
            component,
            field,
            paint,
            middle: place.translation.into(),
            erase,
            last: None,
            before: document.source.clone(),
        });
        self.stroke(point, area);
        true
    }

    /// Paints from where the stroke was last to a point of the window.
    pub(super) fn stroke(&mut self, point: Vec2, area: Rect) {
        self.hover = Some(point);
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(at) = ground(&view.scene, view.eye.ray(point - area.min(), area.size())) else { return };
        let radius = view.brush.radius;
        let Some(stroke) = &mut view.brush.stroke else { return };
        if !stroke.along(at, radius) {
            return;
        }
        let text = format!("\"{}\"", stroke.paint.text());
        let result = document.preview_field(stroke.index, Some(stroke.component), "painted", text);
        self.result(result);
    }

    /// Lets go of the brush. Whether something was painted with it.
    pub(super) fn end_stroke(&mut self, keep: bool) -> bool {
        let Some(view) = self.view3d.get_mut() else { return false };
        let (Some(stroke), Some(document)) = (view.brush.stroke.take(), &mut self.document) else { return false };
        finish(document, stroke.before, keep);
        self.result(Ok(()));
        true
    }

    /// A key for the brush, which `[` and `]` make smaller and larger.
    pub(super) fn brush_key(&mut self, event: &InputEvent) -> bool {
        let InputEvent::Key { key: key @ (Key::LeftBracket | Key::RightBracket), down: true, .. } = event else {
            return false;
        };
        if self.chosen_grass().is_none() {
            return false;
        }
        let Some(view) = self.view3d.get_mut() else { return false };
        view.brush.resize(*key == Key::RightBracket);
        true
    }
}

fn finish(document: &mut Document, before: String, keep: bool) {
    if keep { document.finish_edit(before) } else { document.cancel_edit(before) }
}

impl Stroke {
    /// Dabs from the last place to this one, close enough to be a line. Whether anything has changed.
    fn along(&mut self, at: Vec3, radius: f32) -> bool {
        let from = self.last.unwrap_or(at);
        let step = (radius * 0.3).max(0.1);
        let count = (from.distance(at) / step).floor() as u32;
        if self.last.is_some() && count == 0 {
            return false;
        }
        self.last = Some(at);
        let wanted = if self.erase { 0.0 } else { 1.0 };
        // A pointer that jumps over a hill doesn't paint for seconds.
        let count = count.clamp(1, 200);
        let mut changed = false;
        for number in 1..=count {
            let part = number as f32 / count as f32;
            let place = from.lerp(at, part) - self.middle;
            let place = Vec2::new(place.x, place.z);
            changed |= self.paint.dab(self.field.size, self.field.density, place, radius, wanted, FLOW);
        }
        changed
    }
}
