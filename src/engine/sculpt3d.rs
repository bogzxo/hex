//! Sculpts the land: raises and lowers it, and makes it smooth, flat or rough. The brush is the one of [`grass3d`], and what it
//! changes are the heights of the chosen `Terrain3D`, see [`lands`](super::lands).

use std::path::Path;
use std::sync::Arc;

use glam::{Affine3, Vec2, Vec3};
use horizon::components3d::{AssetPath, Terrain3D, TerrainHeights3D};
use horizon::scene::World;
use horizon::terrain::{Area, Brush, Falloff, Heights, Tool};

use super::document::{self, Document, Stroke as Step, block_text, next_revision, quoted};
use super::grass3d::{Paints, Tab};
use super::ground3d::{GROUND, GROUND_FIELD, Kept, free_path};
use super::lands::Sculpted;

/// A press that is over before the next frame does as much as one of this long, in seconds.
const TAP: f32 = 1.0 / 60.0;

/// The tools for the land, two in a row.
pub(super) fn tabs() -> Vec<Vec<Tab>> {
    let tab = |tool, name: &str, says: &str| Tab { paints: Paints::Land(tool), name: name.into(), says: says.into() };
    vec![
        vec![
            tab(Tool::Raise, "Raise", "Raises the terrain. With Ctrl it lowers it, with Shift it smooths"),
            tab(Tool::Lower, "Lower", "Lowers the terrain. With Ctrl it raises it, with Shift it smooths"),
        ],
        vec![
            tab(Tool::Smooth, "Smooth", "Takes away what stands out from the ground around it"),
            tab(Tool::Flatten, "Flatten", "Brings the terrain to the height where the stroke begins"),
        ],
        vec![tab(Tool::Noise, "Roughen", "Makes rough ground, never the same twice")],
    ]
}

/// What Ctrl does with a tool.
pub(super) fn undoes(tool: Tool) -> &'static str {
    match tool {
        Tool::Raise => "lowers and Shift smooths",
        Tool::Lower => "raises and Shift smooths",
        Tool::Smooth => "makes it rough",
        Tool::Flatten => "changes nothing and Shift smooths",
        Tool::Noise => "smooths",
    }
}

/// The edges a brush can have, with their names.
pub(super) const EDGES: [(Falloff, &str); 3] = [(Falloff::Soft, "soft"), (Falloff::Round, "round"), (Falloff::Hard, "hard")];

/// The land of the chosen entity, where it can be touched.
#[derive(Clone)]
pub(super) struct Lies {
    path: AssetPath,
    cell: f32,
    area: Area,
    place: Affine3,
}

impl Lies {
    /// `None` for an entity without land of its own.
    pub fn of(world: &World, terrain: &Terrain3D, place: Affine3) -> Option<Self> {
        let is_whole = place.matrix3.determinant().abs() > 1e-9;
        world.resources.get::<TerrainHeights3D>()?.get(&terrain.heights)?;
        terrain.area().filter(|_| is_whole).map(|area| Self { path: terrain.heights.clone(), cell: terrain.cell, area, place })
    }

    /// Whether [`of`](Self::of) would still say the same.
    pub fn is_of(&self, terrain: &Terrain3D, place: Affine3) -> bool {
        self.path == terrain.heights && self.cell == terrain.cell && terrain.area() == Some(self.area) && self.place == place
    }

    fn heights(&self, world: &World) -> Option<Heights> {
        Some(world.resources.get::<TerrainHeights3D>()?.get(&self.path)?.clone().with_cell(self.cell))
    }

    /// How low and how high it goes, in metres of its own.
    pub fn range(&self, world: &World) -> Option<(f32, f32)> {
        Some(self.heights(world)?.range(self.area))
    }

    /// Where a ray meets the land.
    pub fn touch(&self, world: &World, (from, along): (Vec3, Vec3), far: f32) -> Option<Vec3> {
        let back = self.place.inverse();
        let along = back.transform_vector3(along.normalize_or_zero());
        let hit = self.heights(world)?.ray(back.transform_point3(from), along, far * along.length(), self.area)?;
        Some(self.place.transform_point3(hit.place))
    }

    /// The land below or above some places, each of them where it was if there is none.
    pub fn below(&self, world: &World, places: impl Iterator<Item = Vec3>) -> Vec<Vec3> {
        let heights = self.heights(world);
        places.map(|place| heights.as_ref().and_then(|heights| self.over(heights, place)).unwrap_or(place)).collect()
    }

    /// The terrain below or above a place, where there is some.
    pub fn at(&self, world: &World, place: Vec3) -> Option<Vec3> {
        self.over(&self.heights(world)?, place)
    }

    fn over(&self, heights: &Heights, place: Vec3) -> Option<Vec3> {
        let own = self.place.inverse().transform_point3(place);
        let flat = Vec2::new(own.x, own.z);
        let is_there = self.area.contains(heights.corner(flat));
        is_there.then(|| self.place.transform_point3(Vec3::new(own.x, heights.height_at(flat), own.z)))
    }
}

/// What is sculpted while the button is held.
pub(super) struct Stroke {
    path: String,
    stroke: horizon::terrain::Stroke,
    lies: Lies,
}

/// Gets the heights of a terrain ready for the brush. `world` has what its files say, or what was sculpted before.
pub(super) fn begin(
    document: &mut Document,
    root: &Path,
    world: &World,
    lies: Lies,
    brush: Brush,
    at: Vec3,
) -> Result<Stroke, String> {
    let path = lies.path.as_str().to_owned();
    if document.lands.get(&path).is_none_or(|land| land.is_outdated()) {
        let read = lies.heights(world).ok_or("The heights of this terrain are still being read")?;
        document.lands.open(&path, root.join(&path), read, None, next_revision());
    }
    let land = document.lands.get(&path).ok_or("The terrain has no heights")?;
    let heights = land.heights.clone().with_cell(lies.cell);
    let state = next_revision();
    // Every stroke of Noise is another one.
    let stroke = horizon::terrain::Stroke::begin(&heights, lies.own(brush), lies.area, lies.flat(at), state as i32);
    document.lands.set_cell(&path, lies.cell);
    let mut stroke = Stroke { path, stroke, lies };
    stroke.go(document, at, TAP);
    Ok(stroke)
}

impl Lies {
    /// A place in the world as one of the terrain, seen from above.
    fn flat(&self, at: Vec3) -> Vec2 {
        let own = self.place.inverse().transform_point3(at);
        Vec2::new(own.x, own.z)
    }

    /// A brush with its size in metres of the terrain, which its entity may have made larger.
    fn own(&self, brush: Brush) -> Brush {
        let scale = self.place.matrix3.x_axis.length().max(1e-6);
        Brush { radius: brush.radius / scale, ..brush }
    }
}

impl Stroke {
    /// Goes on to a place in the world, or stays where it is, for so many seconds.
    pub fn go(&mut self, document: &mut Document, at: Vec3, seconds: f32) {
        let (stroke, at) = (&mut self.stroke, self.lies.flat(at));
        document.lands.change(&self.path, next_revision(), |heights| stroke.go(heights, at, seconds));
    }

    /// Another size while the button is held.
    pub fn resize(&mut self, radius: f32) {
        let brush = self.lies.own(Brush { radius, ..*self.stroke.brush() });
        self.stroke.change(brush);
    }

    pub fn end(self, document: &mut Document, before: String, keep: bool) {
        let Self { path, stroke, .. } = self;
        let mut patch = None;
        document.lands.change(&path, next_revision(), |heights| {
            if !keep {
                return stroke.cancel(heights);
            }
            patch = stroke.end(heights);
            // Rounded to what a file has, and that is more than the last dab.
            patch.as_ref().map_or(Area::EMPTY, |patch| patch.area())
        });
        match patch {
            Some(patch) => document.finish_stroke(before, Step::Sculpted(Arc::new(Sculpted { path, patch }))),
            None => document.cancel_edit(before),
        }
    }
}

/// Land to begin with, by name, with the metres of a side.
pub(super) const LANDS: [(&str, f32); 3] = [("Yard terrain, 128 m", 128.0), ("Valley terrain, 256 m", 256.0), ("Region terrain, 512 m", 512.0)];

/// The components of new land, as a scene has them: its heights in a folder of its own, and the layers to paint. They are the
/// ones of [`grounds3d`](super::grounds3d) if the project has their textures, and otherwise grass and earth in plain colors.
pub(super) fn components(document: &Document, root: &Path, name: &str, side: f32, textures: bool) -> Vec<String> {
    let folder = quoted(&free_path(document, Kept::Land, name, root));
    let [earth, grass] = document::GROUND_COLORS;
    let part = |head: String, fields: &[String]| block_text(&head, fields);
    let land = [format!("size: ({side}, {side})"), format!("heights: {folder}")];
    if textures {
        let land = [&land[..], &["sharpness: 0.7".into()]].concat();
        let layers = super::grounds3d::layers();
        let layers = layers.into_iter().map(|(head, fields)| part(head, &fields));
        return std::iter::once(part(format!("{GROUND} {GROUND_FIELD}"), &land)).chain(layers).collect();
    }
    vec![
        part(format!("{GROUND} {GROUND_FIELD}"), &land),
        part("TerrainLayer3D grass".into(), &[format!("base_color: {grass}")]),
        part("TerrainLayer3D earth".into(), &["paint: red".into(), format!("base_color: {earth}")]),
    ]
}
