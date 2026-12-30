//! Sculpts the land: raises and lowers it, and makes it smooth, flat or rough. The brush is the one of [`grass3d`], and what it
//! changes are the heights of the chosen `Terrain3D`, see [`lands`](super::lands).

use std::path::Path;
use std::sync::Arc;

use glam::{Affine3, Vec2, Vec3};
use horizon::components3d::{AssetPath, Terrain3D, TerrainHeights3D};
use horizon::scene::World;
use horizon::terrain::{Area, Blend, Brush, Falloff, Form, HeightMap, Heights, Patch, Reach, Shape, Stamp, Tool};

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
            tab(Tool::Raise, "Raise", "Raise the terrain. Ctrl: lower. Shift: smooth."),
            tab(Tool::Lower, "Lower", "Lower the terrain. Ctrl: raise. Shift: smooth."),
        ],
        vec![
            tab(Tool::Smooth, "Smooth", "Smooth out height differences"),
            tab(Tool::Flatten, "Flatten", "Flatten to the height at the start of the stroke"),
        ],
        vec![
            tab(Tool::Noise, "Roughen", "Add random noise to the height"),
            tab(Tool::Terrace, "Terrace", "Shape slopes into level steps. The third slider sets their height."),
        ],
        vec![
            tab(Tool::Erode, "Erode", "Wash out valleys as rain does"),
            Tab { paints: Paints::Ramp, name: "Ramp".into(), says: "Drag from the start to the end of an even slope".into() },
        ],
        vec![stamp(0), stamp(1), stamp(2)],
        vec![stamp(3), stamp(4), stamp(MAP)],
    ]
}

/// The landforms to stamp, with their names.
pub(super) const FORMS: [(Form, &str); 5] =
    [(Form::Mountain, "Mountain"), (Form::Ridge, "Ridge"), (Form::Plateau, "Plateau"), (Form::Crater, "Crater"), (Form::Dunes, "Dunes")];
/// The stamp of a file that somebody has chosen comes after them.
pub(super) const MAP: usize = FORMS.len();

fn stamp(which: usize) -> Tab {
    let (name, says) = match FORMS.get(which) {
        Some((_, name)) => (*name, "Click to place the landform, drag to move it. Ctrl: dig it out."),
        None => ("File...", "Place a height map from a PNG or RAW file"),
    };
    Tab { paints: Paints::Stamp(which), name: name.into(), says: says.into() }
}

/// What Ctrl does with a tool.
pub(super) fn undoes(tool: Tool) -> &'static str {
    match tool {
        Tool::Raise => "lowers, Shift smooths",
        Tool::Lower => "raises, Shift smooths",
        Tool::Smooth => "roughens",
        Tool::Flatten => "has no effect, Shift smooths",
        Tool::Noise | Tool::Terrace | Tool::Erode | Tool::Thermal => "smooths",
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

    pub fn heights(&self, world: &World) -> Option<Heights> {
        Some(world.resources.get::<TerrainHeights3D>()?.get(&self.path)?.clone().with_cell(self.cell))
    }

    /// The corners of the land in the world.
    pub fn reaches(&self) -> (Vec3, Vec3) {
        let (min, max) = (self.area.min.as_vec2() * self.cell, (self.area.max - 1).as_vec2() * self.cell);
        let corners = [min, Vec2::new(min.x, max.y), max, Vec2::new(max.x, min.y)].map(|at| self.place.transform_point3(Vec3::new(at.x, 0.0, at.y)));
        (corners.into_iter().reduce(Vec3::min).unwrap_or_default(), corners.into_iter().reduce(Vec3::max).unwrap_or_default())
    }

    /// How low and how high it goes, in metres of its own.
    pub fn range(&self, world: &World) -> Option<(f32, f32)> {
        Some(self.heights(world)?.range(self.area))
    }

    /// Where a ray meets the land.
    pub fn touch(&self, world: &World, ray: (Vec3, Vec3), far: f32) -> Option<Vec3> {
        self.touch_in(&self.heights(world)?, ray, far)
    }

    fn touch_in(&self, heights: &Heights, (from, along): (Vec3, Vec3), far: f32) -> Option<Vec3> {
        let back = self.place.inverse();
        let along = back.transform_vector3(along.normalize_or_zero());
        let hit = heights.ray(back.transform_point3(from), along, far * along.length(), self.area)?;
        Some(self.place.transform_point3(hit.place))
    }

    /// Two triangles for each cell of the land that touches a box.
    pub fn triangles(&self, world: &World, low: Vec3, high: Vec3, into: &mut Vec<[Vec3; 3]>) {
        let Some(heights) = self.heights(world) else { return };
        let back = self.place.inverse();
        let corners = [low, Vec3::new(low.x, low.y, high.z), high, Vec3::new(high.x, low.y, low.z)].map(|at| back.transform_point3(at));
        let flat = corners.map(|at| Vec2::new(at.x, at.z) / self.cell);
        let least = flat.into_iter().reduce(Vec2::min).unwrap_or_default().floor().as_ivec2().max(self.area.min);
        let most = flat.into_iter().reduce(Vec2::max).unwrap_or_default().ceil().as_ivec2().min(self.area.max - 1);
        let corner = |x: i32, z: i32| {
            let at = Vec2::new(x as f32, z as f32) * self.cell;
            self.place.transform_point3(Vec3::new(at.x, heights.height_at(at), at.y))
        };
        for z in least.y..most.y {
            for x in least.x..most.x {
                let [a, b, c, d] = [corner(x, z), corner(x, z + 1), corner(x + 1, z + 1), corner(x + 1, z)];
                into.extend([[a, b, c], [a, c, d]]);
            }
        }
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

    pub fn over(&self, heights: &Heights, place: Vec3) -> Option<Vec3> {
        let own = self.place.inverse().transform_point3(place);
        self.filled(heights, place).filter(|_| !heights.is_hole_at(Vec2::new(own.x, own.z)))
    }

    /// The same without the holes in it, for what makes one.
    pub fn uncut(&self, world: &World, place: Vec3) -> Option<Vec3> {
        self.filled(&self.heights(world)?, place)
    }

    fn filled(&self, heights: &Heights, place: Vec3) -> Option<Vec3> {
        let own = self.place.inverse().transform_point3(place);
        let flat = Vec2::new(own.x, own.z);
        self.area.contains(heights.corner(flat)).then(|| self.place.transform_point3(Vec3::new(own.x, heights.height_at(flat), own.z)))
    }
}

/// What is sculpted while the button is held.
pub(super) struct Stroke {
    path: String,
    stroke: horizon::terrain::Stroke,
    lies: Lies,
}

/// Lets the document have the heights of a terrain, if it hasn't yet, and answers with their folder.
fn take_up(document: &mut Document, root: &Path, world: &World, lies: &Lies) -> Result<String, String> {
    let path = lies.path.as_str().to_owned();
    if document.lands.get(&path).is_none_or(|land| land.is_outdated()) {
        let read = lies.heights(world).ok_or("Loading the terrain heights...")?;
        document.lands.open(&path, root.join(&path), read, None, next_revision());
    }
    document.lands.set_cell(&path, lies.cell);
    Ok(path)
}

/// Something that is done to the land in one go, with places and metres of the world.
#[derive(Clone, Copy)]
pub(super) enum Work<'a> {
    /// Along a line, or around the one place in it.
    Shape(Shape, &'a [Vec3], Reach),
    /// The whole terrain.
    Everywhere(Shape),
    /// `at` and `turn` are those of the world, seen from above.
    Stamp(&'a HeightMap, Stamp),
    /// The whole terrain becomes what a map shows, from the height of its 0 to that of its 1.
    Map(&'a HeightMap, [f32; 2]),
}

impl Work<'_> {
    /// Does it, and gives what undoes it. `None` if nothing is another height.
    fn on(self, heights: &mut Heights, lies: &Lies) -> Option<Patch> {
        let (back, scale) = (lies.place.inverse(), lies.place.matrix3.x_axis.length().max(1e-6));
        let up = lies.place.matrix3.y_axis.length().max(1e-6);
        let own = |shape: Shape| match shape {
            Shape::Raise(by) => Shape::Raise(by / up),
            Shape::Terrace(step) => Shape::Terrace(step / up),
            shape => shape,
        };
        match self {
            Self::Shape(shape, line, reach) => {
                let line: Vec<Vec3> = line.iter().map(|at| back.transform_point3(*at)).collect();
                heights.shape(own(shape), &line, Reach { full: reach.full / scale, fade: reach.fade / scale }, lies.area)
            }
            Self::Everywhere(shape) => {
                let middle = (lies.area.min + lies.area.max - 1).as_vec2() * 0.5 * lies.cell;
                let far = lies.area.size().as_vec2().length() * lies.cell;
                heights.shape(own(shape), &[Vec3::new(middle.x, 0.0, middle.y)], Reach { full: far, fade: 0.0 }, lies.area)
            }
            Self::Stamp(map, stamp) => {
                let at = back.transform_point3(Vec3::new(stamp.at.x, 0.0, stamp.at.y));
                let along = back.transform_vector3(Vec3::new(stamp.turn.cos(), 0.0, stamp.turn.sin()));
                let (at, turn) = (Vec2::new(at.x, at.z), along.z.atan2(along.x));
                heights.stamp(map, &Stamp { at, turn, size: stamp.size / scale, height: stamp.height / up, ..stamp }, lies.area)
            }
            Self::Map(map, range) => heights.take_map(map, range.map(|height| height / up), lies.area),
        }
    }
}

/// Does it as one step of undo, which begins at the text `before`. Whether anything is another height now.
pub(super) fn work(document: &mut Document, root: &Path, world: &World, lies: &Lies, work: Work<'_>, before: String) -> Result<bool, String> {
    let path = take_up(document, root, world, lies)?;
    let mut patch = None;
    document.lands.change(&path, next_revision(), |heights| {
        patch = work.on(heights, lies);
        patch.as_ref().map_or(Area::EMPTY, |patch| patch.area())
    });
    let Some(patch) = patch else { return Ok(false) };
    document.finish_stroke(before, Step::Sculpted(Arc::new(Sculpted { path, patch })));
    Ok(true)
}

/// What a press on the land places, a landform or a ramp. Until the button is let go it follows the pointer.
pub(super) struct Placed {
    path: String,
    lies: Lies,
    /// The land without it, which the pointer goes along. Otherwise it would climb its own mountain.
    bare: Heights,
    /// What takes back what is shown now.
    shown: Option<Patch>,
    pub what: Places,
}

pub(super) enum Places {
    Stamp { map: Arc<HeightMap>, stamp: Stamp },
    /// Where it begins, and by how many metres its other end is higher than the ground there.
    Ramp { from: Vec3, higher: f32, reach: Reach },
}

/// The least length of a ramp, in metres.
const LEAST_RAMP: f32 = 0.5;

impl Placed {
    pub fn begin(document: &mut Document, root: &Path, world: &World, lies: Lies, what: Places) -> Result<Self, String> {
        let path = take_up(document, root, world, &lies)?;
        let bare = document.lands.get(&path).ok_or("The terrain has no height data")?.heights.clone().with_cell(lies.cell);
        Ok(Self { path, lies, bare, shown: None, what })
    }

    /// Where the pointer is on the land as it was.
    pub fn touch(&self, ray: (Vec3, Vec3), far: f32) -> Option<Vec3> {
        self.lies.touch_in(&self.bare, ray, far)
    }

    /// Shows it at a place in the world.
    pub fn show(&mut self, document: &mut Document, at: Vec3) {
        let ends;
        let work = match &mut self.what {
            Places::Stamp { map, stamp } => {
                stamp.at = Vec2::new(at.x, at.z);
                Work::Stamp(&**map, *stamp)
            }
            Places::Ramp { from, higher, reach } => {
                if from.with_y(0.0).distance(at.with_y(0.0)) < LEAST_RAMP {
                    return;
                }
                ends = [*from, at + Vec3::Y * *higher];
                Work::Shape(Shape::Reach, &ends, *reach)
            }
        };
        let (shown, lies) = (&mut self.shown, &self.lies);
        document.lands.change(&self.path, next_revision(), |heights| {
            let back = shown.take().map_or(Area::EMPTY, |mut patch| {
                heights.swap(&mut patch);
                patch.area()
            });
            *shown = work.on(heights, lies);
            shown.as_ref().map_or(back, |patch| back.join(&patch.area()))
        });
    }

    pub fn end(self, document: &mut Document, before: String, keep: bool) {
        let Self { path, shown, .. } = self;
        match shown {
            Some(patch) if keep => document.finish_stroke(before, Step::Sculpted(Arc::new(Sculpted { path, patch }))),
            Some(patch) => {
                document.lands.step(&mut Sculpted { path, patch }, next_revision());
                document.cancel_edit(before);
            }
            None => document.cancel_edit(before),
        }
    }
}

/// A stamp of a brush: so far to each side, so high, and turned by a share of a whole turn.
pub(super) fn stamp_of(radius: f32, height: f32, turn: f32, digs: bool) -> Stamp {
    let blend = if digs { Blend::Subtract } else { Blend::Add };
    Stamp { at: Vec2::ZERO, size: Vec2::splat(radius * 2.0), turn: turn * std::f32::consts::TAU, height, fade: 0.15, blend }
}

/// Reads a height map. The name says what kind of file it is.
pub(super) fn read_map(file: &Path) -> Result<HeightMap, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let bytes = std::fs::read(file).map_err(|error| format!("Can't read {name}: {error}"))?;
    HeightMap::read(&name, &bytes).map_err(|error| format!("Can't read {name}: {error}"))
}

/// Writes the land as a height map, and gives the heights in metres of its black and its white.
pub(super) fn write_map(document: &Document, world: &World, lies: &Lies, file: &Path) -> Result<[f32; 2], String> {
    // What is sculpted and not shown yet counts too.
    let own = document.lands.get(lies.path.as_str()).map(|land| land.heights.clone());
    let heights = own.or_else(|| lies.heights(world)).ok_or("The terrain has no height data")?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let (map, range) = heights.to_map(lies.area).ok_or("The terrain is too large for a height map. The limit is 8192 x 8192 heights.")?;
    let bytes = map.write(&name).map_err(|error| format!("Can't write {name}: {error}"))?;
    std::fs::write(file, bytes).map_err(|error| format!("Can't write {name}: {error}"))?;
    let up = lies.place.matrix3.y_axis.length();
    Ok(range.map(|height| height * up))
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
    let path = take_up(document, root, world, &lies)?;
    let land = document.lands.get(&path).ok_or("The terrain has no height data")?;
    let heights = land.heights.clone().with_cell(lies.cell);
    let state = next_revision();
    // Every stroke of Noise is another one.
    let stroke = horizon::terrain::Stroke::begin(&heights, lies.own(brush), lies.area, lies.flat(at), state as i32);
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
pub(super) const LANDS: [(&str, f32); 3] = [("Small Terrain, 128 m", 128.0), ("Medium Terrain, 256 m", 256.0), ("Large Terrain, 512 m", 512.0)];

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
