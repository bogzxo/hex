//! Whole kinds of places for the brush of the 3D view. One stroke lays the ground, lets the blades grow and sets every plant that
//! belongs there, and it keeps off paths, bridges and water. The brush is the one of [`grass3d`](super::grass3d).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use glam::{IVec2, Vec2, Vec3};
use horizon::components3d::{GroundPart3D, PlantPaint, River3D, Terrain3D, Water3D};
use horizon::nature::Waters;
use horizon::physics3d::{Filter, Physics3D};
use horizon::scene::{EntityId, World};

use super::EngineWorkspaceView;
use super::document::{self, Document, block_text, quoted};
use super::grass3d::{Canvas3D, GRASS, KIND, Paints, Tab};
use super::ground3d::{self, GROUND};
use super::sculpt3d::Lies;

/// A kind of place.
pub(super) struct Biome {
    pub name: &'static str,
    says: &'static str,
    /// What lies on the ground, by its place among [`GROUNDS`]. `None` for the base.
    ground: Option<usize>,
    /// How many blades there are and how tall they get, from 0 to 1.
    blades: [f32; 2],
    /// How much there is of each of [`PLANTS`], from 0 to 1.
    plants: [f32; PLANTS.len()],
}

pub(super) const BIOMES: [Biome; 3] = [
    Biome {
        name: "Meadow",
        says: "Tall grass with a bush here and there. Paths, bridges and water stay free",
        ground: None,
        blades: [1.0, 1.0],
        plants: [0.0, 0.0, 0.1],
    },
    Biome {
        name: "Fir wood",
        says: "Firs on needles, with ferns below them. Paths, bridges and water stay free",
        ground: Some(0),
        blades: [0.2, 0.5],
        plants: [1.0, 0.75, 0.3],
    },
    Biome {
        name: "Shore",
        says: "Pebbles with ferns and bushes between them. Paths, bridges and water stay free",
        ground: Some(1),
        blades: [0.35, 0.7],
        plants: [0.0, 0.35, 0.7],
    },
];

/// Something that lies on the ground of a biome.
struct Ground {
    /// The name of its layer in a scene, by which it is known again.
    name: &'static str,
    /// One of them is in the name of a picture of it.
    words: &'static [&'static str],
    /// As long as the project has no picture of it.
    color: &'static str,
}

const GROUNDS: [Ground; 2] = [
    Ground { name: "needles", words: &["needles", "forest", "forrest"], color: "0x6f5d43" },
    Ground { name: "pebbles", words: &["pebbles", "gravel", "rocks", "shore"], color: "0x958c7d" },
];

/// A plant that biomes have.
struct Plant {
    /// The name of its component in a scene.
    name: &'static str,
    /// One of them is in the name of its model.
    words: &'static [&'static str],
    fields: &'static [(&'static str, &'static str)],
    /// How much larger a sapling is made, to stand for a tree.
    sapling: Option<&'static str>,
    /// Metres that it keeps off water, and off paths and what stands on the ground.
    off: [f32; 2],
}

const PLANTS: [Plant; 3] = [
    Plant {
        name: "firs",
        words: &["fir", "spruce", "pine"],
        fields: &[
            ("spacing", "3.6"),
            ("weight", "0.85"),
            ("scale_spread", "0.45"),
            ("random_tilt", "3deg"),
            ("draw_distance", "260"),
            ("wind", "tree"),
        ],
        sapling: Some("6.5"),
        off: [2.0, 1.5],
    },
    Plant {
        name: "ferns",
        words: &["fern"],
        fields: &[("spacing", "1.1"), ("weight", "0.6"), ("scale", "1.3"), ("draw_distance", "70"), ("wind", "grass")],
        sapling: None,
        off: [0.5, 0.5],
    },
    Plant {
        name: "shrubs",
        words: &["shrub", "bush"],
        fields: &[("spacing", "3"), ("weight", "0.5"), ("scale", "1.1"), ("draw_distance", "120"), ("wind", "bush")],
        sapling: None,
        off: [0.5, 1.0],
    },
];

/// The brush's row with the kinds of places.
pub(super) fn tabs() -> Vec<Tab> {
    let tab = |(at, biome): (usize, &Biome)| Tab { paints: Paints::Biome(at), name: biome.name.into(), says: biome.says.into() };
    BIOMES.iter().enumerate().map(tab).collect()
}

/// How deep in a project a model or a picture is looked for, and how many files are looked at.
const DEEP: usize = 5;
const MOST: usize = 20_000;

/// The file of a project that lies least deep and has one of `words` in its name, as a scene names it.
fn find(root: &Path, words: &[&str], endings: &[&str]) -> Option<String> {
    // Masks and heights are no pictures of a ground, and those of a model belong to it.
    const NOT_THERE: [&str; 5] = ["target", "paint", "terrain", "textures", "node_modules"];
    // One that goes along with a picture, and is none by itself.
    const BESIDE: [&str; 9] = ["nor", "normal", "arm", "orm", "ao", "rough", "roughness", "disp", "height"];
    let mut folders = VecDeque::from([(PathBuf::new(), 0)]);
    let mut looked = 0;
    while let Some((folder, deep)) = folders.pop_front() {
        let mut names: Vec<_> = std::fs::read_dir(root.join(&folder)).into_iter().flatten().flatten().collect();
        names.sort_by_key(std::fs::DirEntry::file_name);
        for entry in names {
            looked += 1;
            if looked > MOST {
                return None;
            }
            let own = entry.file_name();
            let name = own.to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.') || NOT_THERE.contains(&&*name) {
                continue;
            }
            let path = folder.join(&own);
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if deep < DEEP {
                    folders.push_back((path, deep + 1));
                }
                continue;
            }
            let Some((stem, ending)) = name.rsplit_once('.') else { continue };
            let said: Vec<_> = stem.split(['_', '-', ' ']).collect();
            let is_called = |among: &[&str]| said.iter().any(|word| among.contains(word));
            if endings.contains(&ending) && is_called(words) && !is_called(&BESIDE) {
                return Some(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    None
}

/// The text of a field of a component, without quotes.
fn text(document: &Document, (index, component): (usize, usize), key: &str) -> Option<String> {
    let fields = &document.entities[index].components[component].fields;
    document::field_value(fields, &document.source, &[key]).map(document::unquote)
}

/// The components of a kind that an entity has, by their places.
fn all_of<'a>(document: &'a Document, index: usize, kind: &'a str) -> impl Iterator<Item = usize> + 'a {
    let all = document.entities[index].components.iter().enumerate();
    all.filter(move |(_, component)| component.kind == kind).map(|(at, _)| at)
}

/// Which part of the mask a layer lies on.
fn part_of(document: &Document, index: usize, layer: usize) -> GroundPart3D {
    match text(document, (index, layer), "paint").as_deref() {
        Some("red") => GroundPart3D::Red,
        Some("green") => GroundPart3D::Green,
        Some("blue") => GroundPart3D::Blue,
        _ => GroundPart3D::Base,
    }
}

/// The part of the mask that a ground of the biomes has.
fn lies_on(document: &Document, index: usize, ground: &Ground) -> Option<GroundPart3D> {
    let mut layers = all_of(document, index, "TerrainLayer3D");
    let own = layers.find(|layer| document.entities[index].components[*layer].name == ground.name)?;
    Some(part_of(document, index, own)).filter(|part| *part != GroundPart3D::Base)
}

/// The component with a plant of the biomes: the one with its name, or one with a model of it that somebody has added.
fn stands_in(document: &Document, index: usize, plant: &Plant) -> Option<usize> {
    let named = all_of(document, index, KIND).find(|kind| document.entities[index].components[*kind].name == plant.name);
    named.or_else(|| {
        all_of(document, index, KIND).find(|kind| {
            let asset = text(document, (index, *kind), "asset").unwrap_or_default().to_ascii_lowercase();
            let stem = asset.rsplit(['/', '#']).next().unwrap_or_default();
            stem.split(['_', '-', ' ', '.']).any(|word| plant.words.contains(&word))
        })
    })
}

/// The components that an entity lacks for a biome, as a scene has them, and what the project can't give.
fn missing(document: &Document, index: usize, root: &Path, biome: &Biome, size: Vec3) -> (Vec<String>, Vec<String>) {
    let (mut parts, mut lacks) = (vec![], vec![]);
    let fields = |fields: &[(&str, &str)]| fields.iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>();
    if document.entities[index].component(GRASS).is_none() {
        let size = document::triple(size);
        // Nothing grows until somebody paints, and the brush knows better than the field where nothing may.
        parts.push(block_text(&format!("{GRASS} plants"), &fields(&[("size", &size), ("density", "0"), ("blades", "500")])));
    }
    let ground = biome.ground.map(|ground| &GROUNDS[ground]);
    if let Some(ground) = ground.filter(|ground| lies_on(document, index, ground).is_none()) {
        let taken: Vec<_> = all_of(document, index, "TerrainLayer3D").map(|layer| part_of(document, index, layer)).collect();
        let free = [("green", GroundPart3D::Green), ("blue", GroundPart3D::Blue), ("red", GroundPart3D::Red)];
        match free.into_iter().find(|(_, part)| !taken.contains(part)) {
            Some((part, _)) => {
                let picture = find(root, ground.words, &["png", "jpg", "jpeg"]).map(|path| quoted(&path));
                let looks = match &picture {
                    Some(picture) => [("base_color_map", &**picture), ("tile_size", "3")].to_vec(),
                    None => vec![("base_color", ground.color)],
                };
                let all: Vec<_> = std::iter::once(("paint", part)).chain(looks).collect();
                parts.push(block_text(&format!("TerrainLayer3D {}", ground.name), &fields(&all)));
            }
            None => lacks.push(format!("This terrain has no layer left for {}, so the ground stays as it is.", ground.name)),
        }
    }
    for (plant, share) in PLANTS.iter().zip(biome.plants) {
        if share <= 0.0 || stands_in(document, index, plant).is_some() {
            continue;
        }
        let Some(asset) = find(root, plant.words, &["gltf", "glb"]) else {
            let (biome, plant, word) = (biome.name, plant.name, plant.words[0]);
            lacks.push(format!(
                "{biome} has no {plant} yet, as this project has no model of them. Add one with \"{word}\" in its file name and choose {biome} again."
            ));
            continue;
        };
        let scale = plant.sapling.filter(|_| asset.to_ascii_lowercase().contains("sapling"));
        let own = quoted(&asset);
        let all = [("asset", &*own), ("density", "0")].into_iter().chain(plant.fields.iter().copied());
        let all: Vec<_> = all.chain(scale.map(|scale| ("scale", scale))).collect();
        parts.push(block_text(&format!("{KIND} {}", plant.name), &fields(&all)));
    }
    (parts, lacks)
}

/// The size of a field of plants that covers a whole terrain.
fn field_size(world: &World, id: EntityId) -> Option<Vec3> {
    let terrain = world.get::<Terrain3D>(id)?;
    let land = Lies::of(world, terrain, world.world_matrix(id)?);
    let (low, high) = land.and_then(|land| land.range(world)).unwrap_or_default();
    // Room for hills that come later, as rays look for the ground from the top of the field to its bottom.
    let tall = (2.0 * low.abs().max(high.abs()) + 40.0).max(100.0).ceil();
    Some(Vec3::new(terrain.size.x.abs(), tall, terrain.size.y.abs()))
}

impl EngineWorkspaceView {
    /// What a field of plants begins with on the chosen terrain. Nothing on anything else.
    pub(super) fn field_on_land(&mut self) -> Vec<(String, String)> {
        let Some(index) = self.selected() else { return vec![] };
        let Some(view) = self.view3d.get_mut() else { return vec![] };
        let Some(size) = view.scene.id_of(index).and_then(|id| field_size(&view.scene.world, id)) else { return vec![] };
        vec![("size".into(), document::triple(size)), ("grows_on".into(), "base".into())]
    }

    /// Gives the chosen terrain what a biome needs and it lacks: a field of plants as large as the land, the plants, and the layer of
    /// the ground. All of it is one step of undo.
    pub(super) fn prepare_biome(&mut self, which: usize) {
        let Some(index) = self.chosen_to_paint() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(size) = view.scene.id_of(index).and_then(|id| field_size(&view.scene.world, id)) else { return };
        let (parts, lacks) = missing(document, index, &view.library.root, &BIOMES[which], size);
        let result = if parts.is_empty() { Ok(()) } else { document.add_parts(index, &parts) };
        self.result(result);
        for says in lacks {
            self.push_console(says, false);
        }
    }
}

/// Metres of a cell of what is painted, as [`PlantPaint`] has them, and a spot that is in one of them alone.
const CELL: f32 = 0.5;
const SPOT: f32 = 0.4;
/// How high over the ground something may be that keeps plants off it, such as a bridge or a roof, and from which height on it does.
const OVER: (f32, f32) = (0.25, 12.0);
/// How much of a path has to lie at a place for nothing to grow there.
const PATH: f32 = 0.4;
/// How much of its own ground a biome lays where plants grow on the base alone. With more of it they would get fewer.
const THIN: f32 = 0.3;

/// What is at a cell of the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Finds {
    Free,
    Water,
    /// A path, or something that stands on the ground or over it.
    Taken,
}

/// Where plants may stand. What was found out about a cell is known until the stroke ends.
#[derive(Default)]
struct Rules {
    cells: HashMap<IVec2, Finds>,
    waters: Waters,
}

impl Rules {
    fn of(world: &World) -> Self {
        let mut waters = Waters::default();
        let lakes = world.query::<Water3D>().map(|(id, _)| id);
        let mut ids: Vec<_> = lakes.chain(world.query::<River3D>().map(|(id, _)| id)).collect();
        ids.sort_unstable();
        ids.dedup();
        waters.settle(world, &ids, None);
        Self { cells: HashMap::new(), waters }
    }

    /// Finds out about cells that nobody has asked for yet. `middle` is that of the field, and `path` says how much of one there is.
    fn look(&mut self, cells: &HashSet<IVec2>, middle: Vec3, world: &World, land: Option<&Lies>, path: impl Fn(Vec3) -> f32) {
        let new: Vec<_> = cells.iter().copied().filter(|cell| !self.cells.contains_key(cell)).collect();
        if new.is_empty() {
            return;
        }
        let at = |cell: &IVec2| {
            let place = (cell.as_vec2() + 0.5) * CELL;
            Vec3::new(middle.x + place.x, middle.y, middle.z + place.y)
        };
        let physics = world.resources.get::<Physics3D>();
        let on = match land {
            Some(land) => land.below(world, new.iter().map(at)),
            None => {
                let far = 1_000.0;
                let ground = |place: Vec3| physics?.raycast(place + Vec3::Y * far, Vec3::NEG_Y, 2.0 * far, Filter::default());
                new.iter().map(at).map(|place| ground(place).map_or(place, |hit| hit.point)).collect()
            }
        };
        for (cell, on) in new.into_iter().zip(on) {
            let is_wet = self.waters.surface(on).is_some_and(|level| level > on.y);
            let above = || physics?.raycast(on + Vec3::Y * OVER.1, Vec3::NEG_Y, OVER.1 - OVER.0, Filter::default());
            let lies = if is_wet {
                Finds::Water
            } else if path(on) >= PATH || above().is_some() {
                Finds::Taken
            } else {
                Finds::Free
            };
            self.cells.insert(cell, lies);
        }
    }

    /// Whether something may stand in a cell that keeps so many metres off water, and off paths and what stands there.
    fn allow(&self, cell: IVec2, off: [f32; 2]) -> bool {
        let lies = |cell: IVec2| self.cells.get(&cell).copied().unwrap_or(Finds::Free);
        let around = |metres: f32, what: Finds| {
            let ring = |metres: f32| (0..8).map(move |step| Vec2::from_angle(step as f32 * std::f32::consts::FRAC_PI_4) * (metres / CELL));
            metres > 0.0 && ring(metres).chain(ring(metres * 0.5)).any(|way| lies(cell + way.round().as_ivec2()) == what)
        };
        lies(cell) == Finds::Free && !around(off[0], Finds::Water) && !around(off[1], Finds::Taken)
    }
}

/// One stroke with a biome.
pub(super) struct Stroke {
    index: usize,
    /// The size of the field of plants, and its middle in the world.
    size: Vec3,
    middle: Vec3,
    sown: Vec<Sown>,
    ground: Option<ground3d::Stroke>,
    /// The parts of the mask that the ground of a biome never covers, red, green and blue: paths and whatever else somebody has laid.
    kept: [bool; 3],
    rules: Rules,
    is_base: bool,
    /// How much of its ground there is in the end.
    amount: f32,
}

/// What a stroke changes in the blades, or in one kind of plant.
struct Sown {
    component: usize,
    paint: PlantPaint,
    /// How dense it is where nobody has painted.
    usual: f32,
    /// How dense it gets, and how tall if they are blades.
    density: f32,
    tall: Option<f32>,
    off: [f32; 2],
}

/// Gets everything ready that a biome paints. `density` thins out all of its plants.
pub(super) fn begin(
    document: &mut Document,
    index: usize,
    which: usize,
    density: f32,
    (root, world, terrain): (&Path, &World, (&Terrain3D, glam::Affine3)),
) -> Result<Stroke, String> {
    let biome = &BIOMES[which];
    let field = all_of(document, index, GRASS).next().ok_or("There is no field of plants to paint in")?;
    let read = |component: usize, own: f32, tall, off| {
        let painted = text(document, (index, component), "painted").unwrap_or_default();
        let paint = PlantPaint::read(&painted).ok_or("What was painted in this field can't be read, so it isn't painted over")?;
        let usual = text(document, (index, component), "density").and_then(|text| document::number(&text)).unwrap_or(1.0);
        Ok::<_, String>(Sown { component, paint, usual, density: own * density, tall, off })
    };
    let mut sown = vec![read(field, biome.blades[0], Some(biome.blades[1]), [0.0; 2])?];
    for (plant, share) in PLANTS.iter().zip(biome.plants) {
        // One that the biome doesn't have goes away, as this place was another one before.
        if let Some(kind) = stands_in(document, index, plant) {
            sown.push(read(kind, share, None, plant.off)?);
        }
    }
    let size = text(document, (index, field), "size").and_then(|text| document::vector3(&text)).unwrap_or(Vec3::new(20.0, 10.0, 20.0));
    // A field that keeps to the base has nothing where another ground lies thick, so there it only shines through.
    let amount = match text(document, (index, field), "grows_on").as_deref() {
        None | Some("any") => 1.0,
        Some("base") => THIN,
        Some(_) => 0.0,
    };
    let own: Vec<_> = GROUNDS.iter().filter_map(|ground| lies_on(document, index, ground)).collect();
    let part = biome.ground.map_or(Some(GroundPart3D::Base), |ground| lies_on(document, index, &GROUNDS[ground])).filter(|_| amount > 0.0);
    let laid = all_of(document, index, GROUND).next();
    let has_mask = laid.and_then(|ground| text(document, (index, ground), "mask")).is_some_and(|mask| !mask.is_empty());
    let (terrain, place) = terrain;
    let ground = match (laid, part) {
        // Nobody has painted there, so the base lies everywhere already.
        (_, Some(GroundPart3D::Base)) if !has_mask => None,
        (Some(component), Some(part)) if !terrain.vertex_colors => {
            Some(ground3d::begin(document, (index, component), root, terrain, terrain.frame(&place), part)?)
        }
        _ => None,
    };
    let kept = [GroundPart3D::Red, GroundPart3D::Green, GroundPart3D::Blue].map(|part| !own.contains(&part));
    let is_base = part == Some(GroundPart3D::Base);
    Ok(Stroke { index, size, middle: place.translation.into(), sown, ground, kept, rules: Rules::of(world), is_base, amount })
}

impl Stroke {
    /// Paints a spot at each of `places`. With `erase` nothing grows there any more and the base of the ground comes back.
    pub fn dab(
        &mut self,
        document: &mut Document,
        (world, canvas): (&World, &Canvas3D),
        places: &[Vec3],
        (radius, strength): (f32, f32),
        erase: bool,
    ) -> Result<(), String> {
        let kept = self.kept;
        if let Some(ground) = &mut self.ground {
            ground.dab_beside(document, places, radius, self.amount, strength, erase || self.is_base, kept);
        }
        let middle = self.middle;
        let own: Vec<_> = places.iter().map(|place| Vec2::new(place.x - middle.x, place.z - middle.z)).collect();
        let around = |reach: f32| {
            let mut cells = HashSet::new();
            for place in &own {
                let (low, high) = (((place - reach) / CELL).floor().as_ivec2(), ((place + reach) / CELL).floor().as_ivec2());
                let square = (low.y..=high.y).flat_map(|z| (low.x..=high.x).map(move |x| IVec2::new(x, z)));
                cells.extend(square.filter(|cell| ((cell.as_vec2() + 0.5) * CELL).distance_squared(*place) < reach * reach));
            }
            cells
        };
        let mut bare = vec![];
        if !erase {
            let furthest = PLANTS.iter().flat_map(|plant| plant.off).fold(0.0, f32::max);
            let ground = self.ground.as_ref();
            let path = |place: Vec3| {
                let lies = ground.map_or([1.0, 0.0, 0.0, 0.0], |ground| ground.lay(place));
                (0..3).filter(|at| kept[*at]).map(|at| lies[at + 1]).sum::<f32>()
            };
            self.rules.look(&around(radius + furthest + CELL), middle, world, canvas.land.as_ref(), path);
            bare = around(radius).into_iter().collect();
        }
        for Sown { component, paint, usual, density, tall, off } in &mut self.sown {
            let density = if erase { 0.0 } else { *density };
            let mut changed = false;
            for place in &own {
                changed |= paint.dab(self.size, *usual, *place, radius, density, strength);
                if let Some(tall) = tall.filter(|_| !erase) {
                    changed |= paint.trim(self.size, *place, radius, tall, strength);
                }
            }
            for cell in bare.iter().filter(|cell| density > 0.0 && !self.rules.allow(**cell, *off)) {
                changed |= paint.dab(self.size, *usual, (cell.as_vec2() + 0.5) * CELL, SPOT, 0.0, 1.0);
            }
            if changed {
                document.preview_field(self.index, Some(*component), "painted", format!("\"{}\"", paint.text()))?;
            }
        }
        Ok(())
    }

    /// All of it is one step of undo, the text and the mask.
    pub fn end(self, document: &mut Document, before: String, keep: bool) {
        match self.ground.filter(ground3d::Stroke::has_changed) {
            Some(ground) => ground.end(document, before, keep),
            None if keep => document.finish_edit(before),
            None => document.cancel_edit(before),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_found_by_a_word_of_its_name() {
        let root = std::env::temp_dir().join(format!("hex-biome-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            "models/deep/er/fir.glb",
            "models/fir_sapling/fir_sapling_1k.gltf",
            "models/fir_sapling/textures/fir_sapling_diff_1k.jpg",
            "models/fire.glb",
            ".hex/cache/fir.glb",
            "ground/forest_nor.png",
            "ground/earth_forest.png",
            "paint/Main_forest.png",
        ];
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let models = |words: &[&str]| find(&root, words, &["gltf", "glb"]);
        assert_eq!(models(PLANTS[0].words).as_deref(), Some("models/fir_sapling/fir_sapling_1k.gltf"), "the one that lies least deep");
        assert_eq!(models(PLANTS[1].words), None);
        assert_eq!(find(&root, GROUNDS[0].words, &["png"]).as_deref(), Some("ground/earth_forest.png"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Nothing stands in the water or on a path, a fir keeps off both, and blades go up to the edge.
    #[test]
    fn plants_keep_off_water_and_paths() {
        let cells = (-20..20).map(|x| {
            let lies = if x < -10 { Finds::Water } else if x > 10 { Finds::Taken } else { Finds::Free };
            (IVec2::new(x, 0), lies)
        });
        let rules = Rules { cells: cells.collect(), waters: Waters::default() };
        let first = |off: [f32; 2]| (-20..20).find(|x| rules.allow(IVec2::new(*x, 0), off)).unwrap();
        let last = |off: [f32; 2]| (-20..20).rev().find(|x| rules.allow(IVec2::new(*x, 0), off)).unwrap();
        assert_eq!((first([0.0; 2]), last([0.0; 2])), (-10, 10));
        assert_eq!((first(PLANTS[0].off), last(PLANTS[0].off)), (-6, 7), "2 m from the water and 1.5 m from the path");
    }
}
