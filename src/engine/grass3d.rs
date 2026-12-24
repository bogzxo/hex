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
use super::document::{self, Document};
use super::gizmos::Tool;
use super::world3d::DocumentWorld3D;
use super::EngineWorkspaceView;

pub(super) const GRASS: &str = "GrassField3D";

/// How far away the ground may be that is painted on, in metres.
const FAR: f32 = 1_000.0;
/// The smallest and the largest brush, in metres.
const RADIUS: (f32, f32) = (0.5, 50.0);

/// What the brush changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Paints {
    /// How much grass there is.
    Density,
    /// How tall it is.
    Height,
}

pub(super) struct Brush {
    pub paints: Paints,
    /// Metres.
    pub radius: f32,
    /// How much of the way to its density it goes at each place of the pointer.
    strength: f32,
    /// How dense the grass gets that it paints, from 0 to 1.
    density: f32,
    /// How tall it gets, from 0 to 1, where 1 is as tall as the field lets it grow.
    height: f32,
    stroke: Option<Stroke>,
}

impl Default for Brush {
    fn default() -> Self {
        Self { paints: Paints::Density, radius: 2.0, strength: 0.35, density: 1.0, height: 0.3, stroke: None }
    }
}

/// What is painted while the button is held. All of it is one step of undo.
struct Stroke {
    index: usize,
    component: usize,
    field: GrassField3D,
    paint: GrassPaint,
    middle: Vec3,
    paints: Paints,
    erase: bool,
    strength: f32,
    /// The density or the height it goes to.
    wanted: f32,
    last: Option<Vec3>,
    before: String,
}

impl Brush {
    pub fn is_painting(&self) -> bool {
        self.stroke.is_some()
    }

    fn resize(&mut self, larger: bool) {
        let radius = self.radius * if larger { 1.25 } else { 0.8 };
        self.radius = radius.clamp(RADIUS.0, RADIUS.1);
    }

    /// Where its three sliders stand, from 0 to 1, and what they say.
    pub fn sliders(&self) -> [(f32, String); 3] {
        let size = (self.radius / RADIUS.0).ln() / (RADIUS.1 / RADIUS.0).ln();
        [
            (size, format!("Size  {:.1} m", self.radius)),
            (self.strength, format!("Strength  {:.0} %", self.strength * 100.0)),
            match self.paints {
                Paints::Density => (self.density, format!("Density  {:.0} %", self.density * 100.0)),
                Paints::Height => (self.height, format!("Height  {:.0} %", self.height * 100.0)),
            },
        ]
    }

    /// Moves one of the sliders.
    pub fn slide(&mut self, which: usize, share: f32) {
        let share = share.clamp(0.0, 1.0);
        match which {
            0 => self.radius = RADIUS.0 * (RADIUS.1 / RADIUS.0).powf(share),
            // One without any strength would seem broken.
            1 => self.strength = share.max(0.05),
            _ if self.paints == Paints::Height => self.height = share,
            _ => self.density = share,
        }
    }

    /// What Ctrl does with it.
    pub fn undoes(&self) -> &'static str {
        match self.paints {
            Paints::Density => "takes grass away",
            Paints::Height => "lets it grow again",
        }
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

    /// Begins a stroke at a point of the window. With `erase` it takes grass away, or lets it grow again.
    pub(super) fn begin_stroke(&mut self, point: Vec2, area: Rect, erase: bool) -> bool {
        let Some((index, component)) = self.chosen_grass() else { return false };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return false };
        let Some(id) = view.scene.id_of(index) else { return false };
        let world = &view.scene.world;
        let (Some(field), Some(place)) = (world.get::<GrassField3D>(id), world.world_matrix(id)) else { return false };
        let field = field.clone();
        // The view's own copy of the scene can be a picture behind, and what was just painted would be lost.
        let fields = &document.entities[index].components[component].fields;
        let painted = document::field_value(fields, &document.source, &["painted"]).map(document::unquote);
        let Some(paint) = GrassPaint::read(&painted.unwrap_or_default()) else {
            self.push_console("What was painted in this field can't be read, so it isn't painted over".into(), true);
            return true;
        };
        let Brush { paints, strength, density, height, .. } = view.brush;
        let wanted = match paints {
            Paints::Density if erase => 0.0,
            Paints::Density => density,
            Paints::Height if erase => 1.0,
            Paints::Height => height,
        };
        view.brush.stroke = Some(Stroke {
            index,
            component,
            field,
            paint,
            middle: place.translation.into(),
            paints,
            erase,
            strength,
            wanted,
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
        // A pointer that jumps over a hill doesn't paint for seconds.
        let count = count.clamp(1, 200);
        let mut changed = false;
        for number in 1..=count {
            let part = number as f32 / count as f32;
            let place = from.lerp(at, part) - self.middle;
            let place = Vec2::new(place.x, place.z);
            let (field, wanted, strength) = (self.field.size, self.wanted, self.strength);
            changed |= match self.paints {
                Paints::Density => self.paint.dab(field, self.field.density, place, radius, wanted, strength),
                Paints::Height => self.paint.trim(field, place, radius, wanted, strength),
            };
        }
        changed
    }
}
