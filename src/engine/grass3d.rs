//! Paints grass on the ground in the 3D view, and lets it grow there. The tool that pulls the faces of blocks is a
//! brush where a field of grass or a [ground of layers](super::ground3d) is chosen.

use glam::{Affine3, Vec2, Vec3};
use horizon::components3d::{
    AssetPath, Collider3D, ColliderShape3D, Grass3D, GrassField3D, GrassPaint, Ground3D, GroundPart3D, NaniteMesh3D,
};
use horizon::physics3d::{Filter, Physics3D};
use horizon::scene::{EntityId, Spatial, Transform3D, World};
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_input::{InputEvent, Key};
use horizon_ui::Theme;

use super::camera3d::Eye;
use super::document::{self, Document};
use super::gizmos::Tool;
use super::ground3d::{self, GROUND};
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
    /// Where a layer of the ground lies.
    Layer(GroundPart3D),
}

/// Something the brush can paint on what is chosen.
pub(super) struct Tab {
    pub paints: Paints,
    pub name: String,
    pub says: String,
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
    /// How much of the layer there is in the end where it paints one, from 0 to 1.
    amount: f32,
    stroke: Option<Stroke>,
    pub canvas: Canvas3D,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            paints: Paints::Density,
            radius: 2.0,
            strength: 0.35,
            density: 1.0,
            height: 0.3,
            amount: 1.0,
            stroke: None,
            canvas: Canvas3D::default(),
        }
    }
}

/// What is painted while the button is held. All of it is one step of undo.
struct Stroke {
    on: On,
    erase: bool,
    strength: f32,
    /// The density, the height or the amount it goes to.
    wanted: f32,
    last: Option<Vec3>,
    before: String,
}

enum On {
    Grass { index: usize, component: usize, field: GrassField3D, paint: GrassPaint, middle: Vec3, height: bool },
    Ground(ground3d::Stroke),
}

impl Brush {
    pub fn is_painting(&self) -> bool {
        self.stroke.is_some()
    }

    fn resize(&mut self, larger: bool) {
        let radius = self.radius * if larger { 1.25 } else { 0.8 };
        self.radius = radius.clamp(RADIUS.0, RADIUS.1);
    }

    /// What it paints of all that it could. The base lies everywhere already, so it is not what one begins with.
    pub fn active(&self, rows: &[Vec<Tab>]) -> Option<Paints> {
        let all = || rows.iter().flatten().map(|tab| tab.paints);
        let base = Paints::Layer(GroundPart3D::Base);
        all().find(|paints| *paints == self.paints).or_else(|| all().find(|paints| *paints != base)).or_else(|| all().next())
    }

    /// Where its three sliders stand, from 0 to 1, and what they say.
    pub fn sliders(&self, paints: Paints) -> [(f32, String); 3] {
        let size = (self.radius / RADIUS.0).ln() / (RADIUS.1 / RADIUS.0).ln();
        [
            (size, format!("Size  {:.1} m", self.radius)),
            (self.strength, format!("Strength  {:.0} %", self.strength * 100.0)),
            match paints {
                Paints::Layer(_) => (self.amount, format!("Amount  {:.0} %", self.amount * 100.0)),
                Paints::Density => (self.density, format!("Density  {:.0} %", self.density * 100.0)),
                Paints::Height => (self.height, format!("Height  {:.0} %", self.height * 100.0)),
            },
        ]
    }

    /// Moves one of the sliders.
    pub fn slide(&mut self, paints: Paints, which: usize, share: f32) {
        let share = share.clamp(0.0, 1.0);
        match which {
            0 => self.radius = RADIUS.0 * (RADIUS.1 / RADIUS.0).powf(share),
            // One without any strength would seem broken.
            1 => self.strength = share.max(0.05),
            _ => match paints {
                Paints::Height => self.height = share,
                Paints::Density => self.density = share,
                Paints::Layer(_) => self.amount = share,
            },
        }
    }

    /// What Ctrl does with it.
    pub fn undoes(paints: Paints) -> &'static str {
        match paints {
            Paints::Layer(_) => "brings the base back",
            Paints::Density => "takes grass away",
            Paints::Height => "lets it grow again",
        }
    }
}

/// What the brush can paint on an entity, a row for its grass and then its ground, whose names need room, two in a row.
pub(super) fn rows(document: &Document, index: usize, scene: &DocumentWorld3D) -> Vec<Vec<Tab>> {
    let node = &document.entities[index];
    let has = |kind: &str| node.components.iter().any(|component| component.kind == kind);
    let tab = |paints, name: &str| Tab { paints, name: name.into(), says: "What the brush paints".into() };
    let mut rows = vec![];
    if has(GRASS) {
        rows.push(vec![tab(Paints::Density, "Density"), tab(Paints::Height, "Height")]);
    }
    if has(GROUND)
        && let Some(entity) = scene.id_of(index).and_then(|id| scene.world.entity(id))
    {
        let mut tabs = ground3d::tabs(entity).into_iter().peekable();
        while tabs.peek().is_some() {
            rows.push(tabs.by_ref().take(2).collect());
        }
    }
    rows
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
    if changed || !world.resources.contains::<Physics3D>() {
        provide(world);
        Grass3D::find_ground(world);
    }
    Grass3D::grow(world, fields) || world.resources.get::<Grass3D>().is_some_and(Grass3D::is_growing)
}

/// The model whose ground is painted, alone in a world where it can be touched. In the scene it may have no collider, or
/// something may stand on it.
#[derive(Default)]
pub(super) struct Canvas3D {
    world: World,
    is: Option<(AssetPath, EntityId)>,
    /// Where the model stands in the scene.
    place: Affine3,
}

impl Canvas3D {
    /// Takes the model of the chosen entity. An entity without one is touched where the scene collides.
    pub fn take(&mut self, scene: &World, chosen: Option<EntityId>, provide: impl FnOnce(&mut World)) {
        let model = chosen.and_then(|id| {
            scene.get::<Ground3D>(id)?;
            Some((scene.get::<NaniteMesh3D>(id)?.asset.clone(), scene.world_matrix(id)?))
        });
        let Some((asset, place)) = model else {
            if self.is.is_some() {
                *self = Self::default();
            }
            return;
        };
        self.place = place;
        if self.is.as_ref().is_none_or(|(known, _)| *known != asset) {
            self.world = World::new();
            let id = self.world.spawn("Ground");
            self.world.set_spatial(id, Spatial::D3(Transform3D::default()));
            self.world.add(id, NaniteMesh3D { asset: asset.clone(), ..Default::default() });
            self.world.add(id, Collider3D { shape: ColliderShape3D::Mesh, ..Default::default() });
            self.is = Some((asset, id));
        }
        provide(&mut self.world);
        Grass3D::find_ground(&mut self.world);
    }

    /// Whether another entity has been chosen since, or its model is another one.
    pub fn is_of_another(&self, scene: &World, chosen: Option<EntityId>) -> bool {
        let model = chosen.filter(|id| scene.get::<Ground3D>(*id).is_some()).and_then(|id| scene.get::<NaniteMesh3D>(id));
        model.map(|model| &model.asset) != self.is.as_ref().map(|(asset, _)| asset)
    }

    fn touch(&self, (from, along): (Vec3, Vec3)) -> Option<Vec3> {
        let physics = self.world.resources.get::<Physics3D>()?;
        let back = self.place.inverse();
        let along = back.transform_vector3(along.normalize_or_zero());
        let hit = physics.raycast(back.transform_point3(from), along, FAR * along.length(), Filter::default())?;
        Some(self.place.transform_point3(hit.point))
    }
}

/// The ground that a ray meets first. Grass grows only where the scene collides, so its brush paints nowhere else.
fn ground(scene: &DocumentWorld3D, own: &Canvas3D, layer: bool, ray: (Vec3, Vec3)) -> Option<Vec3> {
    if layer && own.is.is_some() {
        return own.touch(ray);
    }
    let physics = scene.world.resources.get::<Physics3D>()?;
    physics.raycast(ray.0, ray.1, FAR, Filter::default()).map(|hit| hit.point)
}

/// The ring that the brush would paint in, a little above the ground, so that it is seen on it. Whether there is any
/// ground.
pub(super) fn paint_ring(
    canvas: &mut Canvas,
    theme: &Theme,
    eye: &Eye,
    area: Rect,
    scene: &DocumentWorld3D,
    brush: &Brush,
    layer: bool,
    at: Vec2,
) -> bool {
    let Some(middle) = ground(scene, &brush.canvas, layer, eye.ray(at - area.min(), area.size())) else { return false };
    let ring: Option<Vec<_>> = (0..48)
        .map(|step| {
            let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
            let from = middle + Vec3::new(cos, 0.0, sin) * brush.radius;
            // It goes up and down with the land.
            let on = ground(scene, &brush.canvas, layer, (from + Vec3::Y * brush.radius, Vec3::NEG_Y));
            let on = on.filter(|on| (on.y - middle.y).abs() < brush.radius).unwrap_or(from);
            eye.on_screen(on + Vec3::Y * 0.02, area.size()).map(|at| area.min() + at)
        })
        .collect();
    let erase = brush.stroke.as_ref().is_some_and(|stroke| stroke.erase);
    if let Some(ring) = ring {
        canvas.stroke_polyline(&ring, 2.0, if erase { theme.danger } else { theme.accent }, true);
    }
    true
}

impl EngineWorkspaceView {
    /// The chosen entity with grass or a ground on it, while the brush is out.
    pub(super) fn chosen_to_paint(&self) -> Option<usize> {
        if self.viewport.tool != Tool::Rect {
            return None;
        }
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = &document.entities[index];
        let paintable = node.components.iter().any(|component| component.kind == GRASS || component.kind == GROUND);
        (paintable && !node.locked(&document.source)).then_some(index)
    }

    /// What the brush paints there. `None` for a ground without layers.
    pub(super) fn paints(&mut self) -> Option<Paints> {
        let index = self.chosen_to_paint()?;
        let (document, view) = (self.document.as_ref()?, self.view3d.get_mut().as_ref()?);
        view.brush.active(&rows(document, index, &view.scene))
    }

    /// Begins a stroke at a point of the window. With `erase` it takes grass away, lets it grow again, or brings the base
    /// of the ground back.
    pub(super) fn begin_stroke(&mut self, point: Vec2, area: Rect, erase: bool) -> bool {
        let Some((index, paints)) = self.chosen_to_paint().zip(self.paints()) else { return false };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let kind = if matches!(paints, Paints::Layer(_)) { GROUND } else { GRASS };
        let component = document.entities[index].components.iter().position(|component| component.kind == kind);
        let (Some(component), Some(id)) = (component, view.scene.id_of(index)) else { return false };
        let world = &view.scene.world;
        let Some(place) = world.world_matrix(id) else { return false };
        let before = document.source.clone();
        let on = if let Paints::Layer(layer) = paints {
            let Some(ground) = world.get::<Ground3D>(id) else { return false };
            let begun = ground3d::begin(document, (index, component), &view.root, ground, ground.frame(&place), layer);
            begun.map(On::Ground)
        } else {
            let Some(field) = world.get::<GrassField3D>(id).cloned() else { return false };
            // The view's own copy of the scene can be a picture behind, and what was just painted would be lost.
            let fields = &document.entities[index].components[component].fields;
            let painted = document::field_value(fields, &document.source, &["painted"]).map(document::unquote);
            let paint = GrassPaint::read(&painted.unwrap_or_default())
                .ok_or("What was painted in this field can't be read, so it isn't painted over".to_owned());
            let (middle, height) = (place.translation.into(), paints == Paints::Height);
            paint.map(|paint| On::Grass { index, component, field, paint, middle, height })
        };
        let on = match on {
            Ok(on) => on,
            Err(error) => {
                self.push_console(error, true);
                return true;
            }
        };
        let Brush { strength, density, height, amount, .. } = view.brush;
        let wanted = match paints {
            Paints::Density if erase => 0.0,
            Paints::Density => density,
            Paints::Height if erase => 1.0,
            Paints::Height => height,
            Paints::Layer(_) => amount,
        };
        view.brush.stroke = Some(Stroke { on, erase, strength, wanted, last: None, before });
        self.stroke(point, area);
        true
    }

    /// Paints from where the stroke was last to a point of the window.
    pub(super) fn stroke(&mut self, point: Vec2, area: Rect) {
        self.hover = Some(point);
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let layer = view.brush.stroke.as_ref().is_some_and(|stroke| matches!(stroke.on, On::Ground(_)));
        let ray = view.eye.ray(point - area.min(), area.size());
        let Some(at) = ground(&view.scene, &view.brush.canvas, layer, ray) else { return };
        let radius = view.brush.radius;
        let Some(stroke) = &mut view.brush.stroke else { return };
        let places = stroke.along(at, radius);
        let (wanted, strength) = (stroke.wanted, stroke.strength);
        match &mut stroke.on {
            On::Ground(on) => on.dab(document, &places, radius, wanted, strength, stroke.erase),
            On::Grass { index, component, field, paint, middle, height } => {
                let mut changed = false;
                for place in places {
                    let place = place - *middle;
                    let place = Vec2::new(place.x, place.z);
                    changed |= if *height {
                        paint.trim(field.size, place, radius, wanted, strength)
                    } else {
                        paint.dab(field.size, field.density, place, radius, wanted, strength)
                    };
                }
                if changed {
                    let text = format!("\"{}\"", paint.text());
                    let result = document.preview_field(*index, Some(*component), "painted", text);
                    self.result(result);
                }
            }
        }
    }

    /// Lets go of the brush. Whether something was painted with it.
    pub(super) fn end_stroke(&mut self, keep: bool) -> bool {
        let Some(view) = self.view3d.get_mut() else { return false };
        let (Some(stroke), Some(document)) = (view.brush.stroke.take(), &mut self.document) else { return false };
        match stroke.on {
            On::Ground(on) => on.end(document, stroke.before, keep),
            On::Grass { .. } if keep => document.finish_edit(stroke.before),
            On::Grass { .. } => document.cancel_edit(stroke.before),
        }
        self.result(Ok(()));
        true
    }

    /// A key for the brush, which `[` and `]` make smaller and larger.
    pub(super) fn brush_key(&mut self, event: &InputEvent) -> bool {
        let InputEvent::Key { key: key @ (Key::LeftBracket | Key::RightBracket), down: true, .. } = event else {
            return false;
        };
        if self.chosen_to_paint().is_none() {
            return false;
        }
        let Some(view) = self.view3d.get_mut() else { return false };
        view.brush.resize(*key == Key::RightBracket);
        true
    }
}

impl Stroke {
    /// The places from the last one to this one, close enough to be a line.
    fn along(&mut self, at: Vec3, radius: f32) -> Vec<Vec3> {
        let from = self.last.unwrap_or(at);
        let step = (radius * 0.3).max(0.1);
        let count = (from.distance(at) / step).floor() as u32;
        if self.last.is_some() && count == 0 {
            return vec![];
        }
        self.last = Some(at);
        // A pointer that jumps over a hill doesn't paint for seconds.
        let count = count.clamp(1, 200);
        (1..=count).map(|number| from.lerp(at, number as f32 / count as f32)).collect()
    }
}

#[cfg(test)]
mod tests {
    use horizon::components3d::provide_collision;
    use horizon::render3d::nanite::CollisionMesh;

    use super::*;

    #[test]
    fn a_ground_without_a_collider_can_be_painted() {
        let (asset, other) = (AssetPath::new("ground.glb"), AssetPath::new("other.glb"));
        let provide = |world: &mut World| {
            for (asset, height) in [(&asset, 0.5), (&other, 1.5)] {
                let positions = [[-1.0, height, -1.0], [1.0, height, -1.0], [-1.0, height, 1.0], [1.0, height, 1.0]].into();
                let indices = [[0, 2, 1], [1, 2, 3]].into();
                let mesh = CollisionMesh { positions, indices, ..Default::default() };
                provide_collision(world, asset, &mesh);
            }
        };
        let mut scene = World::new();
        let id = scene.spawn("Ground");
        scene.set_spatial(id, Spatial::D3(Transform3D { scale: Vec3::splat(4.0), ..Transform3D::at(Vec3::new(10.0, 1.0, 0.0)) }));
        scene.add(id, NaniteMesh3D { asset: asset.clone(), ..Default::default() });
        let mut canvas = Canvas3D::default();
        let down = |x: f32| (Vec3::new(x, 50.0, 0.5), Vec3::NEG_Y);

        canvas.take(&scene, Some(id), provide);
        assert!(canvas.touch(down(12.0)).is_none() && !canvas.is_of_another(&scene, Some(id)), "it is no ground yet");
        scene.add(id, Ground3D::default());
        assert!(canvas.is_of_another(&scene, Some(id)));
        canvas.take(&scene, Some(id), provide);
        let at = canvas.touch(down(12.0)).expect("the ground");
        assert!(at.abs_diff_eq(Vec3::new(12.0, 3.0, 0.5), 1e-3), "{at}");
        assert_eq!(canvas.touch(down(15.0)), None, "beside it");

        scene.get_mut::<NaniteMesh3D>(id).expect("the model").asset = other.clone();
        assert!(canvas.is_of_another(&scene, Some(id)));
        canvas.take(&scene, Some(id), provide);
        assert!((canvas.touch(down(12.0)).expect("the other one").y - 7.0).abs() < 1e-3);
        canvas.take(&scene, None, provide);
        assert!(canvas.is.is_none() && canvas.touch(down(12.0)).is_none());
    }
}
