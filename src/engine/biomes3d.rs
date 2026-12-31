//! Whole kinds of places for the brush of the 3D view. One stroke lays the ground, lets the blades grow and sets every plant that
//! belongs there, and it keeps off paths, bridges and water. The brush is the one of [`grass3d`](super::grass3d).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{IVec2, Vec2, Vec3};
use horizon::components3d::{GroundPart3D, PlantPaint, Plants3D, River3D, Terrain3D, Water3D};
use horizon::core::diagnostics::SlowRender;
use horizon::nature::Waters;
use horizon::physics3d::{Filter, Physics3D};
use horizon::scene::{ComponentId, EntityId, World};

use super::EngineWorkspaceView;
use super::document::{self, Document, block_text, quoted};
use super::grass3d::{self, Canvas3D, GRASS, KIND, Paints, Tab};
use super::ground3d::{self, GROUND};
use super::nature_set::Offer;
use super::sculpt3d::Lies;
use super::world3d::DocumentWorld3D;

/// A kind of place.
pub(super) struct Biome {
    pub name: &'static str,
    /// A picture of such a place, for its tile.
    pub looks: &'static [u8],
    says: &'static str,
    /// What lies on the ground, by its place among [`GROUNDS`]. `None` for the base.
    ground: Option<usize>,
    /// How many blades there are and how tall they get, from 0 to 1.
    blades: [f32; 2],
    /// Where in the place its ground lies, and its blades.
    floor: Zone,
    grass: Zone,
    /// The slopes, as metres up on each metre, between which its ground runs out. What is steeper keeps the ground that it has.
    holds: Option<[f32; 2]>,
    /// The names of its [`PLANTS`], how much there is of each, from 0 to 1, and in which part of the place.
    plants: &'static [(&'static str, f32, Zone)],
}

/// Where in a place something grows. A stroke makes a weight from 0 outside to 1 in the middle, and each plant takes what it needs from
/// that, so that one stroke makes a wood with its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    /// From the first weight on, and all of it from the second one on.
    Inside(f32, f32),
    /// The same for old trees, which leave gaps where light gets in.
    Trees,
    /// The same for what grows below them, and there is more of it in the gaps and close to the trunks.
    Below,
    /// Most of it where the weight is a half and in the gaps, and this part of it in the middle.
    Edge(f32),
    /// Most of it close to the outside, so that a place runs into the one beside it, and what the place has itself further in.
    Rim,
}

const ALL: Zone = Zone::Inside(0.1, 0.6);
/// What was there before goes away a little further in than the first young trees stand.
const GOES: Zone = Zone::Inside(0.25, 0.6);
/// Where the trees of a wood stand, and what lies between them.
const OLD: (f32, f32) = (0.55, 0.8);
const DEAD: Zone = Zone::Inside(OLD.0, OLD.1);
/// How much grass grows at the rim of a place.
const RIM: f32 = 0.85;

fn smooth(from: f32, to: f32, at: f32) -> f32 {
    let part = ((at - from) / (to - from)).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

impl Zone {
    /// How much there is of something that is to get `share`, where there was `old` of it before the stroke. `gap` says how much light
    /// comes in between the trees, from 0 to 1. What grows below them has as much of it at a trunk as in a gap.
    fn grows(self, old: f32, share: f32, weight: f32, gap: f32) -> f32 {
        let mix = |a: f32, b: f32, part: f32| a + (b - a) * part;
        match self {
            Self::Inside(from, to) => mix(old, share, smooth(from, to, weight)),
            Self::Trees => mix(old, share * (1.0 - 0.93 * gap), smooth(OLD.0, OLD.1, weight)),
            Self::Below => mix(old, share * (0.45 + 0.55 * gap), smooth(0.45, 0.7, weight)),
            Self::Edge(few) => {
                let rises = old.max(share * smooth(0.12, 0.5, weight));
                mix(rises, share * mix(1.0, few.max(0.8 * gap), smooth(0.6, 0.98, weight)), smooth(0.5, 0.8, weight))
            }
            Self::Rim => mix(old.max(RIM * smooth(0.0, 0.25, weight)), share.max(0.7 * gap), smooth(0.4, 0.75, weight)),
        }
    }
}

/// The weight of a place at `part` of the brush's size from its middle.
fn weight_at(part: f32) -> f32 {
    1.0 - smooth(0.4, 1.0, part)
}

pub(super) const BIOMES: [Biome; 3] = [
    Biome {
        name: "Meadow",
        looks: include_bytes!("../../assets/biomes/meadow.png"),
        says: "Tall grass with flowers, scattered bushes and trees. Paths, bridges and water stay clear.",
        ground: None,
        blades: [1.0, 1.0],
        floor: ALL,
        grass: ALL,
        holds: None,
        plants: &[
            ("daisies", 1.0, ALL),
            ("poppies", 1.0, ALL),
            ("cornflowers", 1.0, ALL),
            ("buttercups", 1.0, ALL),
            ("sage", 1.0, ALL),
            ("dandelions", 1.0, ALL),
            ("periwinkles", 1.0, ALL),
            ("tall_grass", 1.0, ALL),
            ("weeds", 1.0, ALL),
            ("hedges", 1.0, ALL),
            ("boulders", 1.0, ALL),
            ("broadleaves", 1.0, ALL),
            ("steep_grass", 1.0, ALL),
            ("steep_shrubs", 1.0, ALL),
            ("steep_stones", 1.0, ALL),
            ("fallen_stones", 1.0, ALL),
            ("fallen_rocks", 1.0, ALL),
        ],
    },
    Biome {
        name: "Fir Forest",
        looks: include_bytes!("../../assets/biomes/fir_wood.png"),
        says: "Firs of mixed age on a needle floor, ferns and dead wood. Paths, bridges and water stay clear.",
        ground: Some(0),
        blades: [0.2, 0.5],
        floor: Zone::Inside(0.4, 0.75),
        grass: Zone::Rim,
        // 27 and 35 degrees. Firs stand up to 36, and needles without trees above them look like bare red earth.
        holds: Some([0.51, 0.7]),
        plants: &[
            ("firs", 1.0, Zone::Trees),
            ("cone_firs", 1.0, Zone::Edge(0.45)),
            ("small_firs", 1.0, Zone::Edge(0.1)),
            ("young_firs", 1.0, Zone::Edge(0.5)),
            ("saplings", 1.0, Zone::Edge(0.1)),
            ("small_broadleaves", 1.0, Zone::Edge(0.0)),
            ("shrubs", 1.0, Zone::Edge(0.1)),
            ("nettles", 1.0, Zone::Edge(0.1)),
            ("seedlings", 1.0, Zone::Below),
            ("ferns", 1.0, Zone::Below),
            ("low_ferns", 1.0, Zone::Below),
            ("undergrowth", 1.0, Zone::Below),
            ("mossy_stones", 1.0, DEAD),
            ("dead_wood", 1.0, DEAD),
            ("branches", 1.0, Zone::Below),
            ("steep_firs", 1.0, ALL),
            ("steep_grass", 1.0, ALL),
            ("steep_shrubs", 1.0, ALL),
            ("steep_stones", 1.0, ALL),
            ("fallen_stones", 1.0, ALL),
            ("fallen_rocks", 1.0, ALL),
        ],
    },
    Biome {
        name: "Shore",
        looks: include_bytes!("../../assets/biomes/shore.png"),
        says: "Pebbles and stones down to the water, reeds along the edge. Paths and bridges stay clear.",
        ground: Some(1),
        blades: [0.35, 0.7],
        floor: ALL,
        grass: ALL,
        holds: None,
        plants: &[
            ("shrubs", 0.2, ALL),
            ("tall_grass", 1.0, ALL),
            ("reeds", 1.0, ALL),
            ("pebbles", 1.0, ALL),
            ("stones", 1.0, ALL),
            ("shore_boulders", 1.0, ALL),
            ("driftwood", 1.0, ALL),
        ],
    },
];

/// Something that lies on the ground of a biome.
struct Ground {
    /// The name of its layer in a scene, by which it is known again.
    name: &'static str,
    /// What the names of its maps in the nature set begin with, and how it lies there. The first one that a project has is taken.
    sets: &'static [(&'static str, &'static [(&'static str, &'static str)])],
    /// One of them is in the name of a picture of it.
    words: &'static [&'static str],
    /// The maps of another ground of a new terrain, as long as the project has no picture of it.
    last: Option<(&'static str, &'static [(&'static str, &'static str)])>,
    /// As long as the project has none of these.
    color: &'static str,
}

const GROUNDS: [Ground; 2] = [
    Ground {
        name: "forest",
        sets: &[
            ("needle_floor", &[("tile_size", "1.6"), ("variation", "0.45"), ("scatter", "true"), ("height", "1.2")]),
            ("forest_floor", &[("tile_size", "3"), ("variation", "0.5"), ("height", "1.5")]),
        ],
        words: &["needles", "forest", "forrest"],
        last: None,
        color: "0x6f5d43",
    },
    Ground {
        name: "pebbles",
        sets: &[("river_pebbles", &[("tile_size", "2.2"), ("variation", "0.4"), ("height", "1.6")])],
        words: &["pebbles", "gravel", "rocks", "shore"],
        last: Some(("earth_path", &[("tile_size", "3.2"), ("variation", "0.4"), ("height", "1.5")])),
        color: "0x958c7d",
    },
];
/// The maps of a ground in the nature set, and the fields of a layer that they are for.
const MAPS: [(&str, &str); 4] =
    [("base_color_map", "_color.jpg"), ("normal_map", "_normal.png"), ("orm_map", "_orm.jpg"), ("height_map", "_height.jpg")];

/// Where a plant stands.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Keeps {
    /// Metres that it keeps off water, and off paths and what stands on the ground.
    off: [f32; 2],
    /// Metres of water that it stands in at most.
    wades: f32,
    /// Metres from water up to which it grows. `None` for one that needs none.
    beside: Option<f32>,
    /// Whether it grows in patches with free ground between them.
    is_patchy: bool,
    /// Whether it has fallen down a slope and lies at its foot.
    is_at_foot: bool,
}

impl Keeps {
    const fn off(water: f32, path: f32) -> Self {
        Self { off: [water, path], wades: 0.0, beside: None, is_patchy: false, is_at_foot: false }
    }
}

/// A plant that biomes have, or several of a kind that grow together.
struct Plant {
    /// The name of its component in a scene, if the project has a model of its own for it.
    name: &'static str,
    /// One of them is in the name of that model. Without any only the nature set has it.
    words: &'static [&'static str],
    /// What it has then, as a scene has it.
    fields: &'static str,
    /// How much larger a sapling is made, to stand for a tree.
    sapling: Option<&'static str>,
    /// What stands for it in a project with the nature set: the name of each component, its model, and what it alone has.
    set: &'static [(&'static str, &'static str, &'static str)],
    /// The same for a set without any of these models, as the one of the forest sample.
    other: &'static [(&'static str, &'static str, &'static str)],
    /// What all of those have.
    all: &'static str,
    keeps: Keeps,
}

const NONE: Plant = Plant { name: "", words: &[], fields: "", sapling: None, set: &[], other: &[], all: "", keeps: Keeps::off(0.0, 0.0) };

/// The numbers of the nature set are those that its scenes were made with.
const PLANTS: [Plant; 38] = [
    Plant {
        name: "firs",
        words: &["fir", "spruce", "pine"],
        fields: "spacing: 3.6, weight: 0.85, scale_spread: 0.45, random_tilt: 3deg, draw_distance: 260, wind: tree",
        sapling: Some("6.5"),
        set: &[
            ("fir_a", "fir_a.gltf", "weight: 0.34"),
            ("fir_b", "fir_b.gltf", "weight: 0.32, scale: 1.1"),
            ("fir_c", "fir_c.gltf", "weight: 0.26, scale: 1.05"),
        ],
        // Young firs of 6 to 9 m, as tall as old ones.
        other: &[
            ("fir_tall1", "fir_young.gltf#Young1", "weight: 0.34, scale: 1.9, ground_offset: -0.2"),
            ("fir_tall2", "fir_young.gltf#Young2", "weight: 0.32, scale: 2, ground_offset: -0.2"),
            ("fir_tall3", "fir_young.gltf#Young3", "weight: 0.26, scale: 2.2, ground_offset: -0.2"),
        ],
        all: "spacing: 6, scale_spread: 0.18, draw_distance: 900, wind: tree, slope_limit: 36deg, random_tilt: 2deg, ground_offset: -0.32",
        keeps: Keeps::off(2.0, 1.5),
    },
    Plant {
        name: "cone_firs",
        set: &[("fir_d", "fir_d.gltf", "")],
        all: "spacing: 6.5, weight: 0.36, scale: 0.95, scale_spread: 0.3, draw_distance: 900, wind: tree, slope_limit: 40deg, \
            random_tilt: 2deg, ground_offset: -0.05",
        keeps: Keeps::off(2.0, 1.5),
        ..NONE
    },
    Plant {
        name: "small_firs",
        set: &[("fir_e", "fir_e.gltf", "")],
        all: "spacing: 5, weight: 0.55, scale: 0.85, scale_spread: 0.4, draw_distance: 700, wind: tree, slope_limit: 42deg, \
            random_tilt: 3deg, ground_offset: -0.03",
        keeps: Keeps::off(1.5, 1.5),
        ..NONE
    },
    Plant {
        name: "young_firs",
        set: &[
            ("fir_young1", "fir_young.gltf#Young1", ""),
            ("fir_young2", "fir_young.gltf#Young2", ""),
            ("fir_young3", "fir_young.gltf#Young3", ""),
        ],
        all: "spacing: 5, weight: 0.24, scale: 0.9, scale_spread: 0.35, draw_distance: 600, wind: tree, slope_limit: 40deg, \
            random_tilt: 3deg",
        keeps: Keeps::off(1.5, 1.5),
        ..NONE
    },
    Plant {
        name: "saplings",
        set: &[
            ("fir_sapling1", "fir_sapling.gltf#Sapling1", ""),
            ("fir_sapling2", "fir_sapling.gltf#Sapling2", ""),
            ("fir_sapling3", "fir_sapling.gltf#Sapling3", ""),
        ],
        all: "spacing: 2.2, weight: 0.22, scale: 1.1, scale_spread: 0.45, draw_distance: 160, wind: tree, patch_size: 11, \
            patch_cover: 0.5, random_tilt: 5deg",
        keeps: Keeps::off(1.0, 1.0),
        ..NONE
    },
    Plant {
        name: "seedlings",
        set: &[
            ("fir_seedling1", "fir_sapling.gltf#Sapling1", ""),
            ("fir_seedling2", "fir_sapling.gltf#Sapling2", ""),
            ("fir_seedling3", "fir_sapling.gltf#Sapling3", ""),
        ],
        all: "spacing: 1.5, weight: 0.35, scale: 0.5, scale_spread: 0.5, draw_distance: 90, wind: tree, patch_size: 8, \
            patch_cover: 0.45, random_tilt: 6deg",
        keeps: Keeps::off(0.5, 0.5),
        ..NONE
    },
    Plant {
        name: "ferns",
        words: &["fern"],
        fields: "spacing: 1.1, weight: 0.6, scale: 1.3, draw_distance: 70, wind: grass",
        set: &[("fern1", "fern.gltf#Fern1", ""), ("fern2", "fern.gltf#Fern2", ""), ("fern_patch", "fern.gltf#FernPatch", "")],
        all: "spacing: 0.95, weight: 0.7, scale: 1.35, scale_spread: 0.4, draw_distance: 90, wind: bush, patch_size: 7, patch_cover: 0.58",
        keeps: Keeps::off(0.5, 0.5),
        ..NONE
    },
    Plant {
        name: "low_ferns",
        set: &[("fern3", "fern.gltf#Fern3", ""), ("fern4", "fern.gltf#Fern4", "")],
        all: "spacing: 0.9, weight: 0.45, scale: 1.2, scale_spread: 0.35, draw_distance: 60, wind: bush",
        keeps: Keeps::off(0.5, 0.3),
        ..NONE
    },
    Plant {
        name: "nettles",
        set: &[("nettle1", "nettle.gltf#Nettle1", ""), ("nettle2", "nettle.gltf#Nettle2", ""), ("nettle3", "nettle.gltf#Nettle3", "")],
        all: "spacing: 1, weight: 0.45, scale: 1.8, scale_spread: 0.35, draw_distance: 70, wind: bush, patch_size: 8, patch_cover: 0.4",
        keeps: Keeps::off(0.5, 0.5),
        ..NONE
    },
    Plant {
        name: "shrubs",
        words: &["bush", "shrub"],
        fields: "spacing: 3, weight: 0.5, scale: 1.1, draw_distance: 120, wind: bush",
        set: &[
            ("shrub1", "hedge.gltf#Hedge1", ""),
            ("shrub3", "hedge.gltf#Hedge3", ""),
            ("edge_thorn", "bush_thorn.gltf#Thorn", "weight: 0.26, scale: 1.0, scale_spread: 0.4, ground_offset: -0.05, random_tilt: 5deg"),
            (
                "edge_hazel",
                "bush_hazel.gltf#Hazel",
                "spacing: 5, weight: 0.24, scale: 1.05, scale_spread: 0.3, draw_distance: 400, ground_offset: 0, slope_limit: 40deg, \
                    random_tilt: 4deg",
            ),
        ],
        all: "spacing: 4.5, weight: 0.2, scale: 1.1, scale_spread: 0.35, draw_distance: 300, wind: bush, ground_offset: -0.12, \
            slope_limit: 42deg",
        keeps: Keeps::off(0.5, 1.0),
        ..NONE
    },
    Plant {
        name: "hedges",
        set: &[
            ("hedge1", "hedge.gltf#Hedge1", ""),
            ("hedge3", "hedge.gltf#Hedge3", ""),
            (
                "thorn",
                "bush_thorn.gltf#Thorn",
                "spacing: 4.2, weight: 0.4, scale: 1.15, scale_spread: 0.45, ground_offset: -0.05, patch_cover: 0.1, random_tilt: 5deg",
            ),
            (
                "hazel",
                "bush_hazel.gltf#Hazel",
                "spacing: 5, scale: 1.0, draw_distance: 500, ground_offset: 0, patch_size: 40, patch_cover: 0.07, random_tilt: 4deg",
            ),
        ],
        all: "spacing: 4.5, weight: 0.3, scale: 1.1, scale_spread: 0.35, draw_distance: 400, wind: bush, ground_offset: -0.12, \
            patch_size: 34, patch_cover: 0.09",
        keeps: Keeps::off(1.0, 1.5),
        ..NONE
    },
    Plant {
        name: "undergrowth",
        set: &[("undergrowth1", "undergrowth.gltf#Undergrowth1", ""), ("undergrowth2", "undergrowth.gltf#Undergrowth2", "")],
        all: "spacing: 0.9, weight: 0.5, scale: 1.1, scale_spread: 0.35, draw_distance: 60, wind: bush, patch_size: 6, patch_cover: 0.5",
        keeps: Keeps::off(0.5, 0.3),
        ..NONE
    },
    Plant {
        name: "daisies",
        set: &[("daisy1", "flowers.gltf#Daisy1", ""), ("daisy2", "flowers.gltf#Daisy2", ""), ("daisy3", "flowers.gltf#Daisy3", "")],
        all: "spacing: 0.8, weight: 0.6, patch_size: 9, patch_cover: 0.1, scale_spread: 0.2, draw_distance: 170, wind: grass",
        keeps: Keeps::off(0.3, 0.2),
        ..NONE
    },
    Plant {
        name: "poppies",
        set: &[("poppy1", "flowers.gltf#Poppy1", ""), ("poppy2", "flowers.gltf#Poppy2", ""), ("poppy3", "flowers.gltf#Poppy3", "")],
        all: "spacing: 0.9, weight: 0.5, patch_size: 12, patch_cover: 0.09, scale_spread: 0.2, draw_distance: 170, wind: grass",
        keeps: Keeps::off(0.3, 0.2),
        ..NONE
    },
    Plant {
        name: "cornflowers",
        set: &[
            ("cornflower1", "flowers.gltf#Cornflower1", ""),
            ("cornflower2", "flowers.gltf#Cornflower2", ""),
            ("cornflower3", "flowers.gltf#Cornflower3", ""),
        ],
        all: "spacing: 0.9, weight: 0.5, patch_size: 8, patch_cover: 0.07, scale_spread: 0.2, draw_distance: 170, wind: grass",
        keeps: Keeps::off(0.3, 0.2),
        ..NONE
    },
    Plant {
        name: "buttercups",
        set: &[
            ("buttercup1", "flowers.gltf#Buttercup1", ""),
            ("buttercup2", "flowers.gltf#Buttercup2", ""),
            ("buttercup3", "flowers.gltf#Buttercup3", ""),
        ],
        all: "spacing: 0.8, weight: 0.6, patch_size: 11, patch_cover: 0.11, scale_spread: 0.2, draw_distance: 170, wind: grass",
        keeps: Keeps::off(0.3, 0.2),
        ..NONE
    },
    Plant {
        name: "sage",
        set: &[("sage1", "flowers.gltf#Sage1", ""), ("sage2", "flowers.gltf#Sage2", ""), ("sage3", "flowers.gltf#Sage3", "")],
        all: "spacing: 1, weight: 0.5, patch_size: 10, patch_cover: 0.07, scale_spread: 0.2, draw_distance: 170, wind: grass",
        keeps: Keeps::off(0.3, 0.2),
        ..NONE
    },
    Plant {
        name: "dandelions",
        set: &[("dandelion1", "dandelion.gltf#Dandelion1", ""), ("dandelion2", "dandelion.gltf#Dandelion2", "")],
        all: "spacing: 1.2, weight: 0.35, scale: 1.2, scale_spread: 0.25, draw_distance: 60, wind: bush, patch_size: 7, patch_cover: 0.2",
        keeps: Keeps::off(0.5, 0.0),
        ..NONE
    },
    Plant {
        name: "periwinkles",
        set: &[("periwinkle1", "periwinkle.gltf#Periwinkle1", ""), ("periwinkle3", "periwinkle.gltf#Periwinkle3", "")],
        all: "spacing: 1.2, weight: 0.4, scale: 1.3, scale_spread: 0.3, draw_distance: 80, wind: bush, patch_size: 8, patch_cover: 0.15",
        keeps: Keeps::off(0.5, 0.3),
        ..NONE
    },
    Plant {
        name: "tall_grass",
        set: &[
            ("tall_grass1", "tall_grass.gltf#TallGrass1", ""),
            ("tall_grass2", "tall_grass.gltf#TallGrass2", ""),
            ("tall_grass3", "tall_grass.gltf#TallGrass3", ""),
        ],
        all: "spacing: 0.9, weight: 0.5, scale: 1.5, scale_spread: 0.35, draw_distance: 110, wind: grass, patch_size: 9, patch_cover: 0.14",
        keeps: Keeps::off(0.0, 0.3),
        ..NONE
    },
    Plant {
        name: "weeds",
        set: &[("weed1", "weed.gltf#Weed1", "")],
        all: "spacing: 1.6, weight: 0.3, scale: 1.1, scale_spread: 0.3, draw_distance: 50, wind: bush, patch_size: 6, patch_cover: 0.3",
        keeps: Keeps::off(0.5, 0.0),
        ..NONE
    },
    Plant {
        name: "broadleaves",
        set: &[
            ("broad_tree", "broadleaf_broad.gltf#Broad", "weight: 0.36, scale: 1.15, scale_spread: 0.22"),
            ("tall_tree", "broadleaf_tall.gltf#Tall", "weight: 0.22, scale: 1.1, scale_spread: 0.2"),
            ("lean_tree", "broadleaf_lean.gltf#Lean", "weight: 0.2, scale: 1.1, scale_spread: 0.25"),
        ],
        all: "spacing: 34, draw_distance: 900, wind: tree, random_tilt: 3deg, slope_limit: 25deg",
        keeps: Keeps::off(3.0, 2.0),
        ..NONE
    },
    Plant {
        name: "small_broadleaves",
        set: &[
            ("small_broad_tree", "broadleaf_broad.gltf#Broad", "spacing: 16, weight: 0.18, scale: 0.8, random_tilt: 3deg"),
            ("small_tall_tree", "broadleaf_tall.gltf#Tall", "spacing: 14, weight: 0.24, scale: 0.85, random_tilt: 4deg"),
            ("small_lean_tree", "broadleaf_lean.gltf#Lean", "spacing: 16, weight: 0.22, scale: 0.9, random_tilt: 5deg"),
        ],
        all: "scale_spread: 0.3, draw_distance: 700, wind: tree, slope_limit: 30deg",
        keeps: Keeps::off(2.0, 1.5),
        ..NONE
    },
    Plant {
        name: "boulders",
        set: &[
            ("boulder1", "mossy_stone.gltf#MossyStone1", ""),
            ("boulder4", "mossy_stone.gltf#MossyStone4", ""),
            ("boulder6", "mossy_stone.gltf#MossyStone6", ""),
        ],
        all: "spacing: 5, weight: 0.25, scale: 0.9, scale_spread: 0.4, draw_distance: 220, wind: none, ground_offset: -0.15, \
            random_tilt: 8deg, patch_size: 30, patch_cover: 0.12",
        keeps: Keeps::off(0.0, 1.5),
        ..NONE
    },
    Plant {
        name: "mossy_stones",
        set: &[
            ("mossy_stone2", "mossy_stone.gltf#MossyStone2", ""),
            ("mossy_stone5", "mossy_stone.gltf#MossyStone5", ""),
            ("mossy_rock3", "mossy_rock.gltf#MossyRock3", ""),
        ],
        all: "spacing: 6, weight: 0.2, scale_spread: 0.35, draw_distance: 160, wind: none, ground_offset: -0.1, random_tilt: 6deg, \
            patch_size: 22, patch_cover: 0.45",
        keeps: Keeps::off(0.0, 1.0),
        ..NONE
    },
    Plant {
        name: "dead_wood",
        set: &[("stump1", "stump1.gltf", ""), ("stump2", "stump2.gltf", ""), ("trunk", "trunk.gltf", "ground_offset: 0.1")],
        all: "spacing: 7, weight: 0.24, scale_spread: 0.25, draw_distance: 160, wind: none, random_tilt: 4deg",
        keeps: Keeps::off(1.0, 2.0),
        ..NONE
    },
    Plant {
        name: "branches",
        set: &[
            ("branch1", "branches.gltf#Branch1", ""),
            ("branch2", "branches.gltf#Branch2", ""),
            ("branch3", "branches.gltf#Branch3", ""),
            ("branch_pile", "branches.gltf#BranchPile", ""),
        ],
        all: "spacing: 1.6, weight: 0.42, scale: 1.15, scale_spread: 0.4, draw_distance: 70, wind: none, ground_offset: 0.02",
        keeps: Keeps::off(0.3, 0.8),
        ..NONE
    },
    Plant {
        name: "reeds",
        set: &[
            ("reed1", "reed.gltf#Reed1", "spacing: 1.15, weight: 0.5"),
            ("reed2", "reed.gltf#Reed2", "spacing: 1.15, weight: 0.5"),
            ("reed3", "reed.gltf#Reed3", "spacing: 1.15, weight: 0.5"),
            ("cattail1", "reed.gltf#Cattail1", "spacing: 1.3, weight: 0.22"),
            ("cattail2", "reed.gltf#Cattail2", "spacing: 1.3, weight: 0.22"),
        ],
        all: "scale_spread: 0.2, draw_distance: 200, wind: grass, random_tilt: 3deg",
        keeps: Keeps { off: [0.0, 1.0], wades: 0.57, beside: Some(1.2), is_patchy: true, ..Keeps::off(0.0, 0.0) },
        ..NONE
    },
    Plant {
        name: "pebbles",
        set: &[
            ("pebbles1", "pebble.gltf#Pebbles1", ""),
            ("pebbles2", "pebble.gltf#Pebbles2", ""),
            ("pebbles3", "pebble.gltf#Pebbles3", ""),
        ],
        all: "spacing: 1.5, weight: 0.62, scale: 1.1, scale_spread: 0.4, draw_distance: 90, wind: none, random_tilt: 3deg",
        keeps: Keeps { wades: 0.55, ..Keeps::off(0.0, 0.0) },
        ..NONE
    },
    Plant {
        name: "stones",
        set: &[
            ("stone1", "pebble.gltf#Stone1", "spacing: 5, weight: 0.3, scale_spread: 0.4, ground_offset: 0.02, random_tilt: 12deg"),
            ("stone2", "pebble.gltf#Stone2", "spacing: 5, weight: 0.3, scale_spread: 0.4, ground_offset: 0.02, random_tilt: 12deg"),
            ("stone3", "pebble.gltf#Stone3", "spacing: 5, weight: 0.3, scale_spread: 0.4, ground_offset: 0.02, random_tilt: 12deg"),
            (
                "shore_stones1",
                "shore_stones.gltf#ShoreStones1",
                "spacing: 5.5, weight: 0.35, scale_spread: 0.2, ground_offset: -0.03, random_tilt: 2deg",
            ),
            (
                "shore_stones2",
                "shore_stones.gltf#ShoreStones2",
                "spacing: 5.5, weight: 0.35, scale_spread: 0.2, ground_offset: -0.03, random_tilt: 2deg",
            ),
        ],
        all: "draw_distance: 120, wind: none",
        keeps: Keeps { wades: 0.55, ..Keeps::off(0.0, 0.5) },
        ..NONE
    },
    Plant {
        name: "shore_boulders",
        set: &[
            ("shore_boulder2", "mossy_stone.gltf#MossyStone2", ""),
            ("shore_boulder4", "mossy_stone.gltf#MossyStone4", ""),
            ("shore_boulder6", "mossy_stone.gltf#MossyStone6", ""),
        ],
        all: "spacing: 12, weight: 0.3, scale_spread: 0.3, draw_distance: 200, wind: none, ground_offset: -0.2, random_tilt: 5deg",
        keeps: Keeps { wades: 0.55, ..Keeps::off(0.0, 1.5) },
        ..NONE
    },
    Plant {
        name: "driftwood",
        set: &[
            ("drift_trunk", "trunk.gltf", "spacing: 24, weight: 0.4, scale_spread: 0.1, draw_distance: 200, ground_offset: 0.12"),
            ("drift_pile", "branches.gltf#BranchPile", "spacing: 6, weight: 0.3, scale_spread: 0.3, draw_distance: 80"),
        ],
        all: "wind: none",
        keeps: Keeps { wades: 0.2, ..Keeps::off(0.0, 1.5) },
        ..NONE
    },
    Plant {
        name: "steep_grass",
        set: &[
            ("steep_grass1", "tall_grass.gltf#TallGrass1", ""),
            ("steep_grass2", "tall_grass.gltf#TallGrass2", ""),
            ("steep_grass3", "tall_grass.gltf#TallGrass3", ""),
        ],
        all: "spacing: 0.8, weight: 0.6, scale: 2.3, scale_spread: 0.45, draw_distance: 160, wind: grass, slope_min: 30deg, \
            slope_limit: 68deg, patch_size: 5, patch_cover: 0.34, random_tilt: 5deg",
        keeps: Keeps::off(0.0, 0.3),
        ..NONE
    },
    Plant {
        name: "steep_shrubs",
        set: &[
            ("steep_shrub4", "hedge.gltf#Hedge4", ""),
            ("steep_shrub5", "hedge.gltf#Hedge5", ""),
            ("steep_thorn", "bush_thorn.gltf#Thorn", ""),
        ],
        all: "spacing: 2.4, weight: 0.3, scale: 0.8, scale_spread: 0.45, draw_distance: 300, wind: bush, slope_min: 27deg, \
            slope_limit: 66deg, patch_size: 11, patch_cover: 0.38, ground_offset: -0.15",
        keeps: Keeps::off(0.5, 0.5),
        ..NONE
    },
    Plant {
        name: "steep_firs",
        set: &[("steep_fir1", "fir_young.gltf#Young1", ""), ("steep_fir3", "fir_young.gltf#Young3", "")],
        all: "spacing: 4.5, weight: 0.3, scale: 0.75, scale_spread: 0.4, draw_distance: 600, wind: tree, slope_min: 30deg, \
            slope_limit: 60deg, patch_size: 26, patch_cover: 0.35, random_tilt: 4deg, ground_offset: -0.1",
        keeps: Keeps::off(1.0, 1.0),
        ..NONE
    },
    Plant {
        name: "steep_stones",
        set: &[
            ("steep_stone1", "mossy_stone.gltf#MossyStone1", ""),
            ("steep_stone3", "mossy_stone.gltf#MossyStone3", ""),
            ("steep_stone7", "mossy_stone.gltf#MossyStone7", ""),
        ],
        all: "spacing: 2, weight: 0.35, scale: 0.8, scale_spread: 0.5, draw_distance: 200, wind: none, slope_min: 20deg, \
            slope_limit: 44deg, patch_size: 9, patch_cover: 0.4, ground_offset: -0.15, random_tilt: 12deg",
        keeps: Keeps::off(0.0, 0.5),
        ..NONE
    },
    Plant {
        name: "fallen_stones",
        set: &[
            ("fallen_stone1", "mossy_stone.gltf#MossyStone1", ""),
            ("fallen_stone4", "mossy_stone.gltf#MossyStone4", ""),
            ("fallen_stone6", "mossy_stone.gltf#MossyStone6", ""),
            ("fallen_stone7", "mossy_stone.gltf#MossyStone7", ""),
        ],
        all: "spacing: 1.7, weight: 0.4, scale: 0.75, scale_spread: 0.6, draw_distance: 220, wind: none, ground_offset: -0.12, \
            random_tilt: 14deg, patch_size: 7, patch_cover: 0.6",
        keeps: Keeps { is_at_foot: true, ..Keeps::off(0.0, 0.5) },
        ..NONE
    },
    Plant {
        name: "fallen_rocks",
        set: &[
            ("fallen_rock1", "mossy_rock.gltf#MossyRock1", ""),
            ("fallen_rock2", "mossy_rock.gltf#MossyRock2", ""),
            ("fallen_rock3", "mossy_rock.gltf#MossyRock3", ""),
        ],
        all: "spacing: 5, weight: 0.35, scale: 1.1, scale_spread: 0.4, draw_distance: 300, wind: none, ground_offset: -0.3, \
            random_tilt: 10deg",
        keeps: Keeps { is_at_foot: true, ..Keeps::off(0.0, 0.5) },
        ..NONE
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
pub(super) fn find(root: &Path, words: &[&str], endings: &[&str]) -> Option<String> {
    // Masks and heights are no pictures of a ground, and those of a model belong to it.
    const NOT_THERE: [&str; 4] = ["paint", "terrain", "textures", "nature"];
    // One that goes along with a picture, and is none by itself.
    const BESIDE: [&str; 9] = ["nor", "normal", "arm", "orm", "ao", "rough", "roughness", "disp", "height"];
    first(root, &NOT_THERE, |name| {
        let Some((stem, ending)) = name.rsplit_once('.') else { return false };
        let said: Vec<_> = stem.split(['_', '-', ' ']).collect();
        let is_called = |among: &[&str]| said.iter().any(|word| among.contains(word));
        endings.contains(&ending) && is_called(words) && !is_called(&BESIDE)
    })
}

/// The file of a project that lies least deep and `fits`, which gets its name in small letters. Folders in `not_there` are left out.
fn first(root: &Path, not_there: &[&str], fits: impl Fn(&str) -> bool) -> Option<String> {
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
            if name.starts_with('.') || ["target", "node_modules"].contains(&&*name) || not_there.contains(&&*name) {
                continue;
            }
            let path = folder.join(&own);
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if deep < DEEP {
                    folders.push_back((path, deep + 1));
                }
            } else if fits(&name) {
                return Some(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    None
}

/// A file that each nature set has. The first fir of the whole one is beside it, or the one of the forest sample.
const IN_SET: &str = "undergrowth.gltf";
const FIRS_IN_SET: [&str; 2] = ["fir_a.gltf", "fir_young.gltf"];

/// Whether this folder has the plants of the nature set. Two of its files have to be there, so that nobody's own fir is taken for it.
pub(super) fn is_nature_set(folder: &Path) -> bool {
    folder.join(IN_SET).is_file() && FIRS_IN_SET.iter().any(|fir| folder.join(fir).is_file())
}

/// The folder of a project with the plants of the nature set, with a `/` at its end.
pub(super) fn nature_set(root: &Path) -> Option<String> {
    let found = first(root, &[], |name| name == IN_SET)?;
    let folder = found.strip_suffix(IN_SET)?;
    is_nature_set(&root.join(folder)).then(|| folder.to_owned())
}

/// The models of the nature set, some of them more than once.
pub(super) fn files_of_set() -> impl Iterator<Item = &'static str> {
    PLANTS.iter().flat_map(|plant| plant.set.iter().chain(plant.other)).map(|(_, file, _)| file.split('#').next().unwrap_or(file))
}

/// The maps of the grounds that a project has none of.
pub(super) fn maps_not_in(root: &Path) -> impl Iterator<Item = String> {
    let names = GROUNDS.iter().flat_map(|ground| ground.sets.iter().chain(&ground.last)).map(|(name, _)| *name);
    let lacks = names.filter(|name| first(root, &[], |file| file.strip_suffix(MAPS[0].1) == Some(*name)).is_none());
    lacks.flat_map(|name| MAPS.iter().flat_map(move |(_, ending)| [format!("{name}{ending}"), format!("{name}{}", ending.replace(".png", ".jpg"))]))
}

/// The text of a field of a component, without quotes.
fn text(document: &Document, (index, component): (usize, usize), key: &str) -> Option<String> {
    let fields = &document.entities[index].components[component].fields;
    document::field_value(fields, &document.source, &[key]).map(document::unquote)
}

/// The components of a kind that an entity has, by their places.
pub(super) fn all_of<'a>(document: &'a Document, index: usize, kind: &'a str) -> impl Iterator<Item = usize> + 'a {
    let all = document.entities[index].components.iter().enumerate();
    all.filter(move |(_, component)| component.kind == kind).map(|(at, _)| at)
}

/// Which part of the mask a layer lies on.
pub(super) fn part_of(document: &Document, index: usize, layer: usize) -> GroundPart3D {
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

/// The components with a plant of the biomes: those with its names, or one with a model of it that somebody has added.
fn stands_in(document: &Document, index: usize, plant: &Plant) -> Vec<usize> {
    let kinds = &document.entities[index].components;
    let is_own = |name: &str| name == plant.name || plant.set.iter().chain(plant.other).any(|(own, ..)| *own == name);
    let named: Vec<_> = all_of(document, index, KIND).filter(|kind| is_own(&kinds[*kind].name)).collect();
    if !named.is_empty() || plant.words.is_empty() {
        return named;
    }
    // One of the set is another plant and stands for itself.
    let is_of_set = |name: &str| PLANTS.iter().flat_map(|plant| plant.set.iter().chain(plant.other)).any(|(own, ..)| *own == name);
    let mut others = all_of(document, index, KIND).filter(|kind| !is_of_set(&kinds[*kind].name));
    let added = others.find(|kind| {
        let asset = text(document, (index, *kind), "asset").unwrap_or_default().to_ascii_lowercase();
        let file = asset.split('#').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
        file.split(['_', '-', ' ', '.']).any(|word| plant.words.contains(&word))
    });
    added.into_iter().collect()
}

/// How a ground looks: with the maps of the nature set, with a picture that the project has, or in a color.
fn looks_of(root: &Path, ground: &Ground) -> Vec<(&'static str, String)> {
    let [(field, color), others @ ..] = MAPS;
    let of_set = |(set, lies)| Some((first(root, &[], |name| name.strip_suffix(color) == Some(set))?, lies));
    let picture = || find(root, ground.words, &["png", "jpg", "jpeg"]);
    let maps = ground.sets.iter().copied().find_map(of_set);
    let picture = if maps.is_some() { None } else { picture() };
    let last = || ground.last.filter(|_| picture.is_none()).and_then(of_set);
    if let Some((path, lies)) = maps.or_else(last) {
        let start = &path[..path.len() - color.len()];
        // Those that come with a new terrain are all JPEG.
        let map = |ending: &str| {
            let path = format!("{start}{ending}");
            [path.replace(".png", ".jpg"), path].into_iter().rev().find(|path| root.join(path).is_file())
        };
        let maps = others.iter().filter_map(|(field, ending)| Some((*field, map(ending)?)));
        let maps = maps.map(|(field, path)| (field, quoted(&path)));
        let lies = lies.iter().map(|(field, value)| (*field, (*value).to_owned()));
        return lies.chain([(field, quoted(&path))]).chain(maps).collect();
    }
    match picture {
        Some(picture) => vec![("base_color_map", quoted(&picture)), ("tile_size", "3".into())],
        None => vec![("base_color", ground.color.into())],
    }
}

/// The blades between the flowers of the nature set.
const MEADOW: &str = "blades: 600, blade_height: 0.3, slope_limit: 50deg, patch_size: 13, patch_height: 0.6, patch_color: 0.75";

/// Each of the fields in one of these texts.
fn each(fields: &str) -> impl Iterator<Item = &str> {
    fields.split(',').map(str::trim).filter(|field| !field.is_empty())
}

/// The components that an entity lacks for a biome, as a scene has them, and what the project can't give.
fn missing(document: &Document, index: usize, root: &Path, biome: &Biome, size: Vec3) -> (Vec<String>, Vec<String>) {
    let (mut parts, mut lacks) = (vec![], vec![]);
    let written = |fields: &[(&str, &str)]| fields.iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>();
    let set = nature_set(root);
    if document.entities[index].component(GRASS).is_none() {
        let size = document::triple(size);
        // Nothing grows until somebody paints, and the brush knows better than the field where nothing may. Flowers are seen in low grass,
        // which is higher in some places and has another color there.
        let blades = if set.is_some() { MEADOW } else { "blades: 500" };
        let all = [format!("size: {size}"), "density: 0".into()].into_iter().chain(each(blades).map(str::to_owned)).collect::<Vec<_>>();
        parts.push(block_text(&format!("{GRASS} plants"), &all));
    }
    let ground = biome.ground.map(|ground| &GROUNDS[ground]);
    if let Some(ground) = ground.filter(|ground| lies_on(document, index, ground).is_none()) {
        let taken: Vec<_> = all_of(document, index, "TerrainLayer3D").map(|layer| part_of(document, index, layer)).collect();
        let free = [("green", GroundPart3D::Green), ("blue", GroundPart3D::Blue), ("red", GroundPart3D::Red)];
        match free.into_iter().find(|(_, part)| !taken.contains(part)) {
            Some((part, _)) => {
                let looks = looks_of(root, ground);
                let all: Vec<_> = std::iter::once(("paint", part)).chain(looks.iter().map(|(name, value)| (*name, &**value))).collect();
                parts.push(block_text(&format!("TerrainLayer3D {}", ground.name), &written(&all)));
            }
            None => lacks.push(format!("No free terrain layer for {}. The ground isn't changed.", ground.name)),
        }
    }
    let mut kind = |name: &str, asset: &str, fields: Vec<&str>| {
        let first = [format!("asset: {}", quoted(asset)), "density: 0".into()];
        let all: Vec<_> = first.into_iter().chain(fields.into_iter().map(str::to_owned)).collect();
        parts.push(block_text(&format!("{KIND} {name}"), &all));
    };
    let (mut unknown, mut has_plants) = (vec![], set.is_some());
    for (name, ..) in biome.plants {
        let plant = PLANTS.iter().find(|plant| plant.name == *name).expect("a biome has plants that there are");
        if !stands_in(document, index, plant).is_empty() {
            has_plants = true;
            continue;
        }
        let is_there = |file: &str| set.as_ref().is_some_and(|set| root.join(set).join(file.split('#').next().unwrap_or(file)).is_file());
        let mut of_set: Vec<_> = plant.set.iter().filter(|(_, file, _)| is_there(file)).collect();
        if of_set.is_empty() {
            of_set.extend(plant.other.iter().filter(|(_, file, _)| is_there(file)));
        }
        for (name, file, own) in &of_set {
            // What one says about itself counts for it, and the rest is that of all.
            let name_of = |field: &str| field.split(':').next().unwrap_or_default().to_owned();
            let shared = each(plant.all).filter(|field| each(own).all(|own| name_of(own) != name_of(field)));
            kind(name, &format!("{}{file}", set.as_deref().unwrap_or_default()), each(own).chain(shared).collect());
        }
        if !of_set.is_empty() || plant.words.is_empty() {
            continue;
        }
        let Some(asset) = find(root, plant.words, &["gltf", "glb"]) else {
            unknown.push(plant);
            continue;
        };
        has_plants = true;
        let scale = plant.sapling.filter(|_| asset.to_ascii_lowercase().contains("sapling")).map(|scale| format!("scale: {scale}"));
        kind(plant.name, &asset, each(plant.fields).chain(scale.as_deref()).collect());
    }
    lacks.extend(without(biome, &unknown, has_plants));
    (parts, lacks)
}

/// What to say of a biome for whose plants `unknown` the project has no model. `has_plants` if it has any other. Nothing if it lacks none.
fn without(biome: &Biome, unknown: &[&Plant], has_plants: bool) -> Option<String> {
    let any_of = |words: Vec<String>| match words.split_last() {
        Some((last, before)) if !before.is_empty() => format!("{} or {last}", before.join(", ")),
        _ => words.concat(),
    };
    let named = any_of(unknown.iter().map(|plant| plant.name.to_owned()).collect());
    let words = any_of(unknown.iter().map(|plant| format!("\"{}\"", plant.words[0])).collect());
    let name = biome.name;
    let first = if has_plants && !unknown.is_empty() {
        format!("{name}: no models for {named} in this project.")
    } else if !has_plants {
        let paints = if biome.ground.is_some() { "grass and ground" } else { "grass" };
        format!("No models for {name} in this project. The brush paints {paints} only.")
    } else {
        return None;
    };
    let add = format!("Add models with {words} in the file name and select {name} again");
    let alone = format!("dd one {KIND} per model to the terrain and paint them individually.");
    Some(match (has_plants, unknown.is_empty()) {
        (true, _) => format!("{first} {add}."),
        (false, true) => format!("{first} A{alone}"),
        (false, false) => format!("{first} {add}, or a{alone}"),
    })
}

/// The size of a field of plants that covers a whole terrain.
fn field_size(world: &World, id: EntityId) -> Option<Vec3> {
    let terrain = world.get::<Terrain3D>(id)?;
    let land = Lies::of(world, id, terrain, world.world_matrix(id)?);
    let (low, high) = land.and_then(|land| land.range(world)).unwrap_or_default();
    // Room for hills that come later, as rays look for the ground from the top of the field to its bottom.
    let tall = (2.0 * low.abs().max(high.abs()) + 40.0).max(100.0).ceil();
    Some(Vec3::new(terrain.size.x.abs(), tall, terrain.size.y.abs()))
}

/// Gives a terrain what a biome needs and it lacks, without a step of undo of its own. Answers with what the project can't give.
pub(super) fn prepare(document: &mut Document, index: usize, which: usize, root: &Path, scene: &DocumentWorld3D) -> Result<Vec<String>, String> {
    let size = scene.id_of(index).and_then(|id| field_size(&scene.world, id)).ok_or("The terrain can't be read.")?;
    let (parts, lacks) = missing(document, index, root, &BIOMES[which], size);
    document.preview_parts(index, &parts)?;
    Ok(lacks)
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
    /// the ground. All of it is one step of undo. What the project can't give stands in the panel of the brush. The Console gets it when
    /// somebody chooses the biome, and not again with each stroke.
    pub(super) fn prepare_biome(&mut self, which: usize, says: bool) {
        let Some(index) = self.chosen_to_paint() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(size) = view.scene.id_of(index).and_then(|id| field_size(&view.scene.world, id)) else { return };
        let _slow = SlowRender::scope("a biome", "add what the terrain lacks for it");
        let (parts, lacks) = missing(document, index, &view.library.root, &BIOMES[which], size);
        view.brush.lacks.clone_from(&lacks);
        if !matches!(view.brush.offer, Offer::Copies(_)) {
            view.brush.offer = if lacks.is_empty() { Offer::Nothing } else { Offer::of(&view.library.root) };
        }
        let result = if parts.is_empty() { Ok(()) } else { document.add_parts(index, &parts) };
        self.result(result);
        for lack in lacks.into_iter().filter(|_| says) {
            self.push_console(lack, false);
        }
    }
}

/// Metres of a cell of what is painted, as [`PlantPaint`] has them.
const CELL: f32 = 0.5;
/// How high over the ground something may be that keeps plants off it, such as a bridge or a roof, and from which height on it does.
const OVER: (f32, f32) = (0.25, 12.0);
/// How much of a path has to lie at a place for nothing to grow there.
const PATH: f32 = 0.4;
/// How much of its own ground a biome lays where plants grow on the base alone. With more of it they would get fewer.
const THIN: f32 = 0.3;

/// Metres from the foot of a slope up to which stones have rolled.
const ROLLS: f32 = 5.0;
/// The slopes, as metres up on each metre, from which stones fall and on which they stay: 42 and 32 degrees.
const FALLS: f32 = 0.9;
const STAYS: f32 = 0.62;

/// Metres from one patch of reeds to the next.
const PATCHES: f32 = 16.0;

/// What is at a cell of the field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Finds {
    Free,
    /// So many metres deep.
    Water(f32),
    /// A path, or something that stands on the ground or over it.
    Taken,
}

/// Where plants may stand. What was found out about a cell is known until the stroke ends.
struct Rules {
    /// Cells to each side of the middle of the field, and what is at each of them, row by row. `None` for one that nobody has asked for.
    half: IVec2,
    cells: Vec<Option<Finds>>,
    /// How high the ground is in each of them.
    heights: Vec<f32>,
    waters: Waters,
    /// What was asked already, for each way of keeping off. To look around a cell is most of the work of a stroke, and it goes over each
    /// of them many times.
    known: Vec<(Keeps, Vec<Option<bool>>)>,
}

/// Metres around a field in which paths and water count as well.
const BESIDE: f32 = 4.0;

impl Rules {
    fn new(size: Vec2, waters: Waters) -> Self {
        let half = ((size.abs() * 0.5 + BESIDE) / CELL).ceil().min(Vec2::splat(4096.0)).as_ivec2();
        let many = (4 * half.x * half.y) as usize;
        Self { half, cells: vec![None; many], heights: vec![0.0; many], waters, known: vec![] }
    }

    fn of(world: &World, size: Vec2) -> Self {
        let mut waters = Waters::default();
        let lakes = world.query::<Water3D>().map(|(id, _)| id);
        let mut ids: Vec<_> = lakes.chain(world.query::<River3D>().map(|(id, _)| id)).collect();
        ids.sort_unstable();
        ids.dedup();
        waters.settle(world, &ids, None);
        Self::new(size, waters)
    }

    fn at(&self, cell: IVec2) -> Option<usize> {
        let place = cell + self.half;
        let is_inside = place.cmpge(IVec2::ZERO).all() && place.cmplt(2 * self.half).all();
        is_inside.then(|| (place.y * 2 * self.half.x + place.x) as usize)
    }

    /// Finds out about cells that nobody has asked for yet. `middle` is that of the field, and `path` says how much of one there is.
    fn look(&mut self, cells: &[(IVec2, f32)], middle: Vec3, world: &World, land: Option<&Lies>, path: impl Fn(Vec3) -> f32) {
        let new = cells.iter().filter_map(|(cell, _)| Some((*cell, self.at(*cell)?))).filter(|(_, at)| self.cells[*at].is_none());
        let new: Vec<_> = new.collect();
        if new.is_empty() {
            return;
        }
        let at = |(cell, _): &(IVec2, usize)| {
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
        for ((_, at), on) in new.into_iter().zip(on) {
            let deep = self.waters.surface(on).map(|level| level - on.y).filter(|deep| *deep > 0.0);
            let above = || physics?.raycast(on + Vec3::Y * OVER.1, Vec3::NEG_Y, OVER.1 - OVER.0, Filter::default());
            let lies = match deep {
                Some(deep) => Finds::Water(deep),
                None if path(on) >= PATH || above().is_some() => Finds::Taken,
                None => Finds::Free,
            };
            (self.cells[at], self.heights[at]) = (Some(lies), on.y);
        }
    }

    /// How steep the ground is, as metres up on each metre. `None` where nobody has looked.
    fn slope(&self, cell: IVec2) -> Option<f32> {
        let height = |way: IVec2| self.at(cell + way).filter(|at| self.cells[*at].is_some()).map(|at| self.heights[at]);
        let along = |way: IVec2| Some((height(way)? - height(-way)?) / (2.0 * CELL));
        Some(Vec2::new(along(IVec2::X)?, along(IVec2::Y)?).length())
    }

    /// Whether a cell lies at the foot of a slope from which stones fall.
    fn is_at_foot(&self, cell: IVec2) -> bool {
        let is_above = |way: IVec2| {
            let [Some(own), Some(other)] = [cell, cell + way].map(|cell| self.at(cell)) else { return false };
            self.heights[other] > self.heights[own] + 0.3 && self.slope(cell + way).is_some_and(|slope| slope > FALLS)
        };
        let ring = |metres: f32| (0..8).map(move |step| Vec2::from_angle(step as f32 * std::f32::consts::FRAC_PI_4) * (metres / CELL));
        let ways = ring(ROLLS * 0.3).chain(ring(ROLLS * 0.6)).chain(ring(ROLLS));
        self.slope(cell).is_some_and(|slope| slope < STAYS) && ways.map(|way| way.round().as_ivec2()).any(is_above)
    }

    /// The same as [`allow`](Self::allow) for many cells that somebody has looked at with all that lies around them.
    fn allow_all(&mut self, cells: impl Iterator<Item = IVec2>, keeps: &Keeps) -> Vec<bool> {
        let number = self.known.iter().position(|(own, _)| own == keeps).unwrap_or_else(|| {
            self.known.push((*keeps, vec![None; self.cells.len()]));
            self.known.len() - 1
        });
        let mut known = std::mem::take(&mut self.known[number].1);
        let all = cells.map(|cell| match self.at(cell) {
            Some(at) => *known[at].get_or_insert_with(|| self.allow(cell, keeps)),
            None => self.allow(cell, keeps),
        });
        let all = all.collect();
        self.known[number].1 = known;
        all
    }

    /// Whether something may stand in a cell.
    fn allow(&self, cell: IVec2, keeps: &Keeps) -> bool {
        let lies = |cell: IVec2| self.at(cell).and_then(|at| self.cells[at]).unwrap_or(Finds::Free);
        let around = |metres: f32, what: fn(Finds) -> bool| {
            let ring = |metres: f32| (0..8).map(move |step| Vec2::from_angle(step as f32 * std::f32::consts::FRAC_PI_4) * (metres / CELL));
            metres > 0.0 && ring(metres).chain(ring(metres * 0.5)).any(|way| what(lies(cell + way.round().as_ivec2())))
        };
        let is_water = |finds: Finds| matches!(finds, Finds::Water(_));
        let stands = match lies(cell) {
            Finds::Free => keeps.beside.is_none_or(|metres| around(metres, is_water)),
            Finds::Water(deep) => deep <= keeps.wades,
            Finds::Taken => false,
        };
        stands
            && (!keeps.is_patchy || is_in_patch(cell))
            && (!keeps.is_at_foot || self.is_at_foot(cell))
            && !around(keeps.off[0], is_water)
            && !around(keeps.off[1], |finds| finds == Finds::Taken)
    }
}

/// How much of its ground a biome lays at each cell around some places, because of the slope.
struct Holds {
    low: IVec2,
    size: IVec2,
    shares: Vec<f32>,
}

impl Holds {
    /// Of the cells nearer than `reach` to one of `places`. The rules have looked at all of them and at those beside them.
    fn new(rules: &Rules, places: &[Vec2], reach: f32, [from, to]: [f32; 2]) -> Self {
        // A pixel of the mask lies between the middles of four cells.
        let (low, high) = corners(places, reach);
        let (low, high) = (low - 1, high + 1);
        let square = (low.y..=high.y).flat_map(|z| (low.x..=high.x).map(move |x| IVec2::new(x, z)));
        let share = |cell: IVec2| 1.0 - rules.slope(cell).map_or(0.0, |slope| smooth(from, to, slope));
        Self { low, size: high - low + 1, shares: square.map(share).collect() }
    }

    /// `place` is counted from the middle of the field.
    fn at(&self, place: Vec2) -> f32 {
        let place = place / CELL - 0.5 - self.low.as_vec2();
        let (from, part) = (place.floor(), place - place.floor());
        let share = |x: i32, z: i32| {
            let cell = (from.as_ivec2() + IVec2::new(x, z)).clamp(IVec2::ZERO, self.size - 1);
            self.shares[(cell.y * self.size.x + cell.x) as usize]
        };
        let row = |z: i32| share(0, z) + (share(1, z) - share(0, z)) * part.x;
        row(0) + (row(1) - row(0)) * part.y
    }
}

/// The first and the last cell of a box around `places` with `reach` metres on each side.
fn corners(places: &[Vec2], reach: f32) -> (IVec2, IVec2) {
    let none = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    let (low, high) = places.iter().fold(none, |(low, high), place| (low.min(*place), high.max(*place)));
    (((low - reach) / CELL).floor().as_ivec2(), ((high + reach) / CELL).floor().as_ivec2())
}

/// The cells that are nearer than `reach` to one of `places`, and how far away the nearest of these is.
fn around(places: &[Vec2], reach: f32) -> Vec<(IVec2, f32)> {
    let (low, high) = corners(places, reach);
    let square = (low.y..=high.y).flat_map(|z| (low.x..=high.x).map(move |x| IVec2::new(x, z)));
    let nearest = |cell: IVec2| {
        let middle = (cell.as_vec2() + 0.5) * CELL;
        places.iter().map(|place| middle.distance_squared(*place)).fold(f32::INFINITY, f32::min).sqrt()
    };
    square.map(|cell| (cell, nearest(cell))).filter(|(_, far)| *far < reach).collect()
}

/// Even noise from 0 to 1, the same in each stroke. `metres` is the way from one hill of it to the next.
fn noise(cell: IVec2, metres: f32, seed: u32) -> f32 {
    let place = cell.as_vec2() * (CELL / metres);
    let (from, part) = (place.floor(), place - place.floor());
    let part = part * part * (3.0 - 2.0 * part);
    let corner = |x: i32, z: i32| {
        let at = from.as_ivec2() + IVec2::new(x, z);
        let mixed = (at.x as u32).wrapping_mul(0x9E37_79B1) ^ (at.y as u32).wrapping_mul(0x85EB_CA77) ^ seed;
        ((mixed ^ (mixed >> 15)).wrapping_mul(0x2C1B_3C6D) >> 16) as f32 / 65_535.0
    };
    let row = |z: i32| corner(0, z) + (corner(1, z) - corner(0, z)) * part.x;
    row(0) + (row(1) - row(0)) * part.y
}

/// Whether a cell lies in one of the patches that some plants grow in. About half of all do.
fn is_in_patch(cell: IVec2) -> bool {
    noise(cell, PATCHES, 0) > 0.5
}

/// How much light comes in between the trees of a wood, from 0 to 1. It has a gap every 20 m or so.
fn gap_at(cell: IVec2) -> f32 {
    smooth(0.61, 0.75, noise(cell, 19.0, 0x5BD1_E995))
}

/// Metres around the middle of a trunk in which more grows than elsewhere below the trees.
const TRUNK: f32 = 1.4;

/// The cells close to the trunks of these kinds, as they stand in the world of the view. `middle` is that of the field.
fn at_trunks(plants: &Plants3D, trees: impl Iterator<Item = ComponentId>, middle: Vec3) -> HashSet<IVec2> {
    let stand = |id: ComponentId| plants.sown(id).into_iter().flat_map(|sown| &sown.places).map(|tree| tree.at - middle);
    trees.flat_map(stand).flat_map(|tree| around(&[Vec2::new(tree.x, tree.z)], TRUNK)).map(|(cell, _)| cell).collect()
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
    /// How much of its ground there is in the end, and where.
    amount: f32,
    floor: Zone,
    holds: Option<[f32; 2]>,
    /// The weight that the stroke has given to each cell so far.
    weights: HashMap<IVec2, f32>,
    /// The trees that stood in the middle of such a place before the stroke, and how dense they are where nobody has painted. A stroke
    /// that begins at the edge of a wood and goes along inside of it makes no second edge there.
    stood: Option<(Arc<PlantPaint>, f32)>,
    /// The cells close to the trunks that stood there before the stroke. Those that it brings are asked about at its end, because they
    /// only stand in the next frame.
    trunks: HashSet<IVec2>,
    erases: bool,
}

/// What a stroke changes in the blades, or in the kinds of a plant that were painted alike so far.
struct Sown {
    /// Their places in the document, and the same ones in the world of the view.
    components: Vec<usize>,
    ids: Vec<ComponentId>,
    paint: Arc<PlantPaint>,
    /// What was painted before the stroke.
    before: Arc<PlantPaint>,
    zone: Zone,
    /// How dense it is where nobody has painted.
    usual: f32,
    /// How dense it gets, and how tall if they are blades.
    density: f32,
    tall: Option<f32>,
    keeps: Keeps,
}

/// Gets everything ready that a biome paints. `density` thins out all of its plants.
pub(super) fn begin(
    document: &mut Document,
    index: usize,
    which: usize,
    density: f32,
    (root, scene, terrain): (&Path, &DocumentWorld3D, (&Terrain3D, glam::Affine3)),
) -> Result<Stroke, String> {
    let biome = &BIOMES[which];
    let field = all_of(document, index, GRASS).next().ok_or("No plant field to paint in")?;
    let painted = |component: usize| {
        let usual = text(document, (index, component), "density").and_then(|text| document::number(&text)).unwrap_or(1.0);
        (text(document, (index, component), "painted").unwrap_or_default(), usual)
    };
    let known = scene.components_of(document, index);
    let shown = scene.world.resources.get::<Plants3D>();
    let read = |components: Vec<usize>, (own, zone): (f32, Zone), tall, keeps| {
        let (painted, usual) = painted(components[0]);
        let paint = shown.map_or_else(|| PlantPaint::read(&painted).map(Arc::new), |shown| shown.read(&painted));
        let paint = paint.ok_or("Can't read the painted data of this field. It isn't overwritten.")?;
        let ids = components.iter().filter_map(|component| known[*component]).collect();
        Ok::<_, String>(Sown { components, ids, before: paint.clone(), paint, zone, usual, density: own * density, tall, keeps })
    };
    let goes = if biome.grass == Zone::Rim { GOES } else { ALL };
    let mut sown = vec![read(vec![field], (biome.blades[0], biome.grass), Some(biome.blades[1]), Keeps::off(0.0, 0.0))?];
    for plant in &PLANTS {
        // One that the biome doesn't have goes away, as this place was another one before.
        let own = biome.plants.iter().find(|(name, ..)| *name == plant.name).map_or((0.0, goes), |(_, share, zone)| (*share, *zone));
        let mut kinds = stands_in(document, index, plant);
        while let Some(first) = kinds.first().map(|kind| painted(*kind)) {
            let (alike, others) = kinds.into_iter().partition(|kind| painted(*kind) == first);
            sown.push(read(alike, own, None, plant.keeps)?);
            kinds = others;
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
    let stood = sown.iter().find(|sown| sown.zone == Zone::Trees).map(|sown| (sown.before.clone(), sown.usual));
    let middle = place.translation.into();
    let trees = sown.iter().filter(|sown| sown.zone == Zone::Trees).flat_map(|sown| sown.ids.iter().copied());
    let trunks = shown.map(|shown| at_trunks(shown, trees, middle)).unwrap_or_default();
    Ok(Stroke {
        index,
        size,
        middle,
        sown,
        ground,
        kept,
        rules: Rules::of(&scene.world, Vec2::new(size.x, size.z)),
        is_base,
        amount,
        floor: biome.floor,
        holds: biome.holds,
        weights: HashMap::new(),
        stood,
        trunks,
        erases: false,
    })
}

impl Stroke {
    /// Paints a spot at each of `places`. With `erase` nothing grows there any more and the base of the ground comes back.
    pub fn dab(
        &mut self,
        document: &mut Document,
        (world, canvas): (&mut World, &Canvas3D),
        places: &[Vec3],
        (radius, strength): (f32, f32),
        erase: bool,
    ) {
        if places.is_empty() {
            return;
        }
        let _slow = SlowRender::scope("a stroke with a biome", "paint");
        self.erases = erase;
        let kept = self.kept;
        let middle = self.middle;
        let own: Vec<_> = places.iter().map(|place| Vec2::new(place.x - middle.x, place.z - middle.z)).collect();
        if !erase {
            let furthest = PLANTS.iter().flat_map(|plant| [plant.keeps.off[0], plant.keeps.off[1], plant.keeps.beside.unwrap_or(0.0)]);
            let furthest = furthest.fold(ROLLS, f32::max);
            let ground = self.ground.as_ref();
            let path = |place: Vec3| {
                let lies = ground.map_or([1.0, 0.0, 0.0, 0.0], |ground| ground.lay(place));
                (0..3).filter(|at| kept[*at]).map(|at| lies[at + 1]).sum::<f32>()
            };
            let _slow = SlowRender::scope("where plants may stand", "find out");
            self.rules.look(&around(&own, radius + furthest + CELL), middle, world, canvas.land.as_ref(), path);
        }
        if let Some(ground) = &mut self.ground {
            let _slow = SlowRender::scope("the ground of a biome", "lay");
            let (amount, zone) = if erase { (1.0, ALL) } else { (self.amount, self.floor) };
            let holds = self.holds.filter(|_| !erase).map(|slopes| Holds::new(&self.rules, &own, radius, slopes));
            let lies = |part: f32, place: Vec2| {
                let holds = holds.as_ref().map_or(1.0, |holds| holds.at(place - Vec2::new(middle.x, middle.z)));
                amount * holds * zone.grows(0.0, 1.0, weight_at(part), 0.0)
            };
            ground.lay_around(document, places, (radius, strength), lies, erase || self.is_base, kept);
        }
        // What has got more weight now. Going over a place again doesn't widen it, so its edge stays soft.
        let mut under = vec![];
        for (cell, far) in around(&own, radius) {
            let weight = self.weights.entry(cell).or_default();
            let more = (weight_at(far / radius) - *weight).max(0.0) * strength.clamp(0.0, 1.0);
            *weight += more;
            if more > 0.002 {
                under.push((cell, *weight));
            }
        }
        let stood = self.stood.as_ref().filter(|_| !erase);
        let known = |(cell, weight): &(IVec2, f32)| {
            let trees = stood.map(|(trees, usual)| trees.at((cell.as_vec2() + 0.5) * CELL).unwrap_or(*usual));
            weight.max(trees.filter(|trees| *trees > 0.0).map_or(0.0, |trees| 0.6 + 0.4 * trees))
        };
        let weights: Vec<_> = under.iter().map(known).collect();
        let gaps: Vec<_> = under.iter().map(|(cell, _)| gap_at(*cell)).collect();
        let trunks: Vec<_> = under.iter().map(|(cell, _)| self.trunks.contains(cell)).collect();
        let _slow = SlowRender::scope("the kinds of a biome", "sow");
        // Where something may stand, for each way of keeping off.
        let mut free: Vec<(Keeps, Vec<bool>)> = vec![];
        let mut shown = std::mem::take(world.resources.get_or_default::<Plants3D>());
        let (mut cells, mut blades) = (Vec::with_capacity(under.len()), vec![]);
        for Sown { ids, paint, before, zone, usual, density, tall, keeps, .. } in &mut self.sown {
            cells.clear();
            let (zone, density) = if erase { (ALL, 0.0) } else { (*zone, *density) };
            // What goes away goes everywhere.
            let known = (density > 0.0).then(|| {
                free.iter().position(|(own, _)| own == keeps).unwrap_or_else(|| {
                    free.push((*keeps, self.rules.allow_all(under.iter().map(|(cell, _)| *cell), keeps)));
                    free.len() - 1
                })
            });
            for (at, (cell, own)) in under.iter().enumerate() {
                let place = (cell.as_vec2() + 0.5) * CELL;
                let old = before.at(place).unwrap_or(*usual);
                let weight = if matches!(zone, Zone::Edge(_)) { weights[at] } else { *own };
                let gap = if zone == Zone::Below && trunks[at] { 1.0 } else { gaps[at] };
                let new = if known.is_none_or(|known| free[known].1[at]) { zone.grows(old, density, weight, gap) } else { 0.0 };
                cells.push((*cell, new));
                if let Some(tall) = tall.filter(|_| !erase) {
                    blades.push((*cell, zone.grows(before.height(place), tall, weight, gaps[at])));
                }
            }
            let is_new = PlantPaint::set(paint, self.size, *usual, &cells);
            // Only the blades can be mowed, and they come first.
            if PlantPaint::mow(paint, self.size, &std::mem::take(&mut blades)) || is_new {
                ids.iter().for_each(|id| shown.paint(*id, paint.clone()));
            }
        }
        *world.resources.get_or_default::<Plants3D>() = shown;
    }

    /// Lets more grow at the trunks of the trees that the stroke has brought.
    fn grow_at_trunks(&mut self, plants: &Plants3D) {
        let trees = self.sown.iter().filter(|sown| sown.zone == Zone::Trees).flat_map(|sown| sown.ids.iter().copied());
        let trunks = at_trunks(plants, trees, self.middle);
        let new: Vec<_> = self.weights.iter().filter(|(cell, _)| trunks.contains(cell) && !self.trunks.contains(cell)).collect();
        for Sown { paint, before, zone, usual, density, keeps, .. } in &mut self.sown {
            if *zone != Zone::Below || *density <= 0.0 {
                continue;
            }
            let free = new.iter().filter(|(cell, _)| self.rules.allow(**cell, keeps));
            let grown = free.map(|(cell, weight)| {
                let old = before.at((cell.as_vec2() + 0.5) * CELL).unwrap_or(*usual);
                (**cell, zone.grows(old, *density, **weight, 1.0))
            });
            PlantPaint::set(paint, self.size, *usual, &grown.collect::<Vec<_>>());
        }
    }

    /// All of it is one step of undo, the text and the mask.
    pub fn end(mut self, document: &mut Document, world: &mut World, before: String, keep: bool) -> Result<(), String> {
        if let Some(plants) = world.resources.get::<Plants3D>().filter(|_| keep && !self.erases) {
            self.grow_at_trunks(plants);
        }
        let new = self.sown.iter().filter(|sown| sown.paint != sown.before);
        let painted = new.map(|sown| (sown.paint.clone(), sown.components.clone())).collect();
        let written = if keep { grass3d::write(document, world, self.index, painted) } else { Ok(()) };
        match self.ground.filter(ground3d::Stroke::has_changed) {
            Some(ground) => ground.end(document, before, keep),
            None if keep => document.finish_edit(before),
            None => document.cancel_edit(before),
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> &'static Plant {
        const ALL: &[Plant] = &PLANTS;
        ALL.iter().find(|plant| plant.name == name).unwrap()
    }

    #[test]
    fn the_plants_of_a_biome_are_there_and_no_name_is_taken_twice() {
        let known: Vec<_> = PLANTS.iter().map(|plant| plant.name).collect();
        assert!(BIOMES.iter().flat_map(|biome| biome.plants).all(|(name, share, _)| known.contains(name) && *share > 0.0));
        let mut names: Vec<_> = PLANTS.iter().flat_map(|plant| plant.set.iter().chain(plant.other)).map(|(name, ..)| *name).chain(known).collect();
        let many = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), many);
    }

    /// Without any models a biome still paints its grass and its ground, names no file that isn't there, and says in one line what to do.
    #[test]
    fn a_project_without_models_gets_grass_and_ground_and_is_told_why() {
        let root = std::env::temp_dir().join(format!("hex-biome-bare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("Bare.scene.hor");
        std::fs::write(&path, "scene 3d\n\nentity Land {\n    Terrain3D ground { size: (64, 64) },\n}\n").unwrap();
        for (which, says) in [
            (0, "No models for Meadow in this project. The brush paints grass only. Add one PlantKind3D per model"),
            (1, "No models for Fir Forest in this project. The brush paints grass and ground only. Add models with \"fir\", \"bush\" or \"fern\" in the file name"),
            (2, "No models for Shore in this project. The brush paints grass and ground only. Add models with \"bush\" in the file name and"),
        ] {
            let mut document = Document::load(&path).unwrap();
            let (parts, lacks) = missing(&document, 0, &root, &BIOMES[which], Vec3::splat(100.0));
            assert!(lacks.len() == 1 && lacks[0].contains(says), "{lacks:?}");
            document.add_parts(0, &parts).unwrap();
            let source = &document.source;
            assert!(source.contains(GRASS) && !source.contains(KIND), "{source}");
            assert!(["_map", "asset", "\""].iter().all(|file| !source.contains(file)), "{source}");
            assert_eq!(source.contains("base_color: 0x"), BIOMES[which].ground.is_some(), "{source}");
        }
        // One model of its own is enough for a wood, and what else it could have is said as before.
        std::fs::write(root.join("old_pine.glb"), "").unwrap();
        let document = Document::load(&path).unwrap();
        let (parts, lacks) = missing(&document, 0, &root, &BIOMES[1], Vec3::splat(100.0));
        assert!(parts.iter().any(|part| part.contains("old_pine.glb")), "{parts:?}");
        assert!(lacks.len() == 1 && lacks[0].starts_with("Fir Forest: no models for shrubs or ferns in this project"), "{lacks:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The forest sample has no old firs, no stumps and no maps of pebbles, and each biome still has its plants.
    #[test]
    fn a_project_with_the_models_of_the_sample_has_tall_firs_from_young_ones() {
        let root = std::env::temp_dir().join(format!("hex-biome-sample-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = ["models/forest/fir_young.gltf", "models/forest/undergrowth.gltf", "models/forest/trunk.gltf", "models/forest/reed.gltf"];
        for file in files.into_iter().chain(["textures/grounds/earth_path_color.jpg"]) {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "").unwrap();
        }
        let path = root.join("Wood.scene.hor");
        std::fs::write(&path, "scene 3d\n\nentity Land {\n    Terrain3D ground { size: (64, 64) },\n}\n").unwrap();
        let of = |which: usize| {
            let mut document = Document::load(&path).unwrap();
            let (parts, _) = missing(&document, 0, &root, &BIOMES[which], Vec3::splat(100.0));
            document.add_parts(0, &parts).unwrap();
            document
        };
        let wood = of(1);
        assert_eq!(stands_in(&wood, 0, named("firs")).len(), 3);
        assert_eq!(stands_in(&wood, 0, named("dead_wood")).len(), 1);
        assert!(wood.source.contains("scale: 1.9") && !wood.source.contains("stump"), "{}", wood.source);
        let shore = of(2);
        assert_eq!(stands_in(&shore, 0, named("reeds")).len(), 5);
        assert!(shore.source.contains("earth_path_color.jpg"), "{}", shore.source);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With the nature set in a project a biome takes all of its models from there, and leaves out what somebody has deleted.
    #[test]
    fn a_project_with_the_nature_set_gets_its_plants_and_grounds() {
        let root = std::env::temp_dir().join(format!("hex-biome-set-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let set = "assets/models/nature";
        let models = PLANTS.iter().flat_map(|plant| plant.set).map(|(_, file, _)| file.split('#').next().unwrap());
        let models = models.filter(|file| *file != "branches.gltf").map(|file| format!("{set}/{file}"));
        let maps = MAPS.iter().map(|(_, ending)| format!("assets/textures/grounds/forest_floor{ending}"));
        for file in models.chain(maps).chain(["assets/models/fir.glb".to_owned()]) {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let path = root.join("Wood.scene.hor");
        let scene = "scene 3d\n\nentity Land {\n    Terrain3D ground { size: (64, 64) },\n    TerrainLayer3D grass {},\n}\n";
        std::fs::write(&path, scene).unwrap();
        let mut document = Document::load(&path).unwrap();
        let (parts, lacks) = missing(&document, 0, &root, &BIOMES[1], Vec3::splat(100.0));
        assert!(lacks.is_empty(), "{lacks:?}");
        document.add_parts(0, &parts).unwrap();
        let has = |text: &str| assert!(document.source.contains(text), "no {text} in {}", document.source);
        has("blade_height: 0.3");
        has("patch_height: 0.6");
        has("height_map: \"assets/textures/grounds/forest_floor_height.jpg\"");
        has("asset: \"assets/models/nature/fir_young.gltf#Young2\"");
        assert!(!document.source.contains("fir.glb") && !document.source.contains("Branch"));
        let trunk = &document.source[document.source.find("PlantKind3D trunk").unwrap()..];
        assert!(trunk[..trunk.find('}').unwrap()].contains("ground_offset: 0.1") && trunk.contains("spacing: 7"), "{trunk}");
        assert_eq!(stands_in(&document, 0, named("firs")).len(), 3);
        assert!(missing(&document, 0, &root, &BIOMES[1], Vec3::ONE).0.is_empty(), "all of it is there");
        // As soon as the project has needles they lie below the firs.
        for (_, ending) in &MAPS {
            std::fs::write(root.join(format!("assets/textures/grounds/needle_floor{ending}")), "").unwrap();
        }
        let floor = looks_of(&root, &GROUNDS[0]);
        let is = |name: &str| floor.iter().find(|(field, _)| *field == name).map(|(_, value)| value.as_str());
        assert_eq!((is("tile_size"), is("scatter")), (Some("1.6"), Some("true")));
        assert_eq!(is("normal_map"), Some("\"assets/textures/grounds/needle_floor_normal.png\""));
        // Those that a new terrain has brought are JPEG, the normals too.
        let normals = root.join("assets/textures/grounds/needle_floor_normal.png");
        std::fs::rename(&normals, normals.with_extension("jpg")).unwrap();
        let floor = looks_of(&root, &GROUNDS[0]);
        assert!(floor.contains(&("normal_map", quoted("assets/textures/grounds/needle_floor_normal.jpg"))), "{floor:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A field of a component that somebody has misspelled here would be an error in the scene of everybody who paints.
    #[test]
    fn every_plant_has_fields_that_a_scene_knows() {
        let texts = PLANTS.iter().flat_map(|plant| [plant.fields, plant.all].into_iter().chain(plant.set.iter().chain(plant.other).map(|(.., own)| *own)));
        let registry = horizon::assets2d::Registry::standard();
        for (kind, field) in texts.flat_map(each).map(|field| (KIND, field)).chain(each(MEADOW).map(|field| (GRASS, field))) {
            let (name, value) = field.split_once(':').unwrap_or_else(|| panic!("{field} has no value"));
            assert!(registry.component_knows(kind, name) && !value.trim().is_empty(), "{kind} has no field {name}");
        }
        for (name, _) in GROUNDS.iter().flat_map(|ground| ground.sets).flat_map(|(_, lies)| *lies) {
            assert!(registry.component_knows("TerrainLayer3D", name), "a layer has no field {name}");
        }
    }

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
        assert_eq!(models(named("ferns").words), None);
        assert_eq!(find(&root, GROUNDS[0].words, &["png"]).as_deref(), Some("ground/earth_forest.png"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Reeds leave free beach between them, and stand in the same places whoever paints.
    #[test]
    fn a_wood_has_its_edge_around_it() {
        let edge = Zone::Edge(0.15);
        let (trees, young) = (|weight| Zone::Trees.grows(0.0, 1.0, weight, 0.0), |weight| edge.grows(0.0, 1.0, weight, 0.0));
        assert_eq!([trees(0.5), trees(0.9)], [0.0, 1.0], "old trees stand in the middle alone");
        assert!(young(0.5) > 0.99 && young(1.0) < 0.2, "young ones stand around them, {} and {}", young(0.5), young(1.0));
        assert!((1..100).all(|at| (young(at as f32 / 100.0) - young((at - 1) as f32 / 100.0)).abs() < 0.1), "without a line where it ends");
        assert_eq!(young(0.0), 0.0);
        // Another stroke that ends inside of the wood finds what the first one has left, and brings no second edge.
        let inside = young(1.0);
        assert!((edge.grows(inside, 1.0, 1.0, 0.0) - inside).abs() < 1e-6);
        // One beside it leaves the young trees that stand there.
        assert_eq!(edge.grows(1.0, 1.0, 0.2, 0.0), 1.0);
        assert!(GOES.grows(1.0, 0.0, 0.2, 0.0) > 0.99 && GOES.grows(1.0, 0.0, 0.7, 0.0) == 0.0, "the meadow ends below the young trees");
        let grass = |old, weight| Zone::Rim.grows(old, 0.2, weight, 0.0);
        assert!(grass(0.0, 0.3) > 0.8 && grass(1.0, 0.3) == 1.0, "grass grows around it, whatever was there before");
        assert!((grass(0.0, 1.0) - 0.2).abs() < 1e-6 && (grass(1.0, 1.0) - 0.2).abs() < 1e-6, "and little of it below the trees");
        // Where light comes in stand young trees and ferns, and few old ones.
        let in_gap = |zone: Zone| (zone.grows(0.0, 1.0, 1.0, 1.0), zone.grows(0.0, 1.0, 1.0, 0.0));
        assert!(in_gap(Zone::Trees).0 < 0.1 && in_gap(Zone::Below).0 > 2.0 * in_gap(Zone::Below).1 && in_gap(edge).0 > 0.7);
        let gaps = (0..90_000).filter(|at| gap_at(IVec2::new(at % 300, at / 300)) > 0.5).count();
        assert!((0.08..0.35).contains(&(gaps as f32 / 90_000.0)), "{gaps}");
        assert!(weight_at(0.0) == 1.0 && weight_at(1.0) == 0.0 && (weight_at(0.7) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn about_half_of_a_shore_has_reeds() {
        let cells = (-300..300).flat_map(|x| (-300..300).map(move |z| IVec2::new(x, z)));
        let inside = cells.filter(|cell| is_in_patch(*cell)).count();
        assert!((0.35..0.65).contains(&(inside as f32 / 360_000.0)), "{inside}");
        let changes = (-300..300).filter(|x| is_in_patch(IVec2::new(*x, 7)) != is_in_patch(IVec2::new(x + 1, 7))).count();
        assert!((6..40).contains(&changes), "{changes} edges in 300 m");
    }

    /// Needles on a slope that no fir stands on look like bare red earth.
    #[test]
    fn the_floor_of_a_wood_runs_out_where_firs_no_longer_stand() {
        let wood = BIOMES.iter().find(|biome| biome.name == "Fir Forest").unwrap();
        let laid = |degrees: f32| {
            let mut hill = Rules::new(Vec2::splat(40.0), Waters::default());
            for (at, cell) in (0..hill.cells.len()).zip(0..) {
                let x = (cell % (2 * hill.half.x) - hill.half.x) as f32 * CELL;
                (hill.cells[at], hill.heights[at]) = (Some(Finds::Free), x.max(0.0) * degrees.to_radians().tan());
            }
            let holds = Holds::new(&hill, &[Vec2::new(4.0, 1.0)], 8.0, wood.holds.unwrap());
            assert_eq!(holds.at(Vec2::new(-3.0, 1.0)), 1.0, "level ground beside a slope of {degrees} degrees");
            let along: Vec<_> = (4..=11).map(|x| holds.at(Vec2::new(x as f32 + 0.3, -2.1))).collect();
            assert!(along.iter().all(|share| (share - along[0]).abs() < 1.0e-3), "{along:?}");
            along[0]
        };
        let shares = [20.0, 26.0, 31.0, 36.0, 50.0].map(laid);
        assert!(shares[0] == 1.0 && shares[1] == 1.0 && (0.2..0.8).contains(&shares[2]), "{shares:?}");
        assert!(shares[3] == 0.0 && shares[4] == 0.0, "{shares:?}");
        assert!(BIOMES.iter().filter(|biome| biome.name != "Fir Forest").all(|biome| biome.holds.is_none()));
    }

    /// Nothing stands in the water or on a path, a fir keeps off both, and blades go up to the edge.
    #[test]
    fn plants_keep_off_water_and_paths() {
        let cells = (-20..20).map(|x| {
            let lies = if x < -10 { Finds::Water((-10 - x) as f32 * 0.1) } else if x > 10 { Finds::Taken } else { Finds::Free };
            (IVec2::new(x, 0), lies)
        });
        let mut rules = Rules::new(Vec2::splat(20.0), Waters::default());
        for (cell, lies) in cells {
            let at = rules.at(cell).unwrap();
            rules.cells[at] = Some(lies);
        }
        let first = |keeps: Keeps| (-20..20).find(|x| rules.allow(IVec2::new(*x, 0), &keeps)).unwrap();
        let last = |keeps: Keeps| (-20..20).rev().find(|x| rules.allow(IVec2::new(*x, 0), &keeps)).unwrap();
        let blades = Keeps::off(0.0, 0.0);
        assert_eq!((first(blades), last(blades)), (-10, 10));
        let firs = PLANTS[0].keeps;
        assert_eq!((first(firs), last(firs)), (-6, 7), "2 m from the water and 1.5 m from the path");
        // What has rolled down a slope lies below it, not on it and not above it.
        let mut hill = Rules::new(Vec2::splat(40.0), Waters::default());
        for (at, cell) in (0..hill.cells.len()).zip(0..) {
            let x = (cell % (2 * hill.half.x) - hill.half.x) as f32 * CELL;
            (hill.cells[at], hill.heights[at]) = (Some(Finds::Free), x.clamp(0.0, 6.0) * 1.2);
        }
        let stones = named("fallen_stones").keeps;
        let lies: Vec<_> = (-30..30).filter(|x| hill.allow(IVec2::new(*x, 0), &stones)).collect();
        assert!(lies.first().is_some_and(|x| (-11..=-9).contains(x)) && lies.last().is_some_and(|x| (-2..=0).contains(x)), "{lies:?}");
        // Reeds stand in the water where it is shallow, and near it on the land.
        let reeds = Keeps { is_patchy: false, ..named("reeds").keeps };
        assert_eq!((first(reeds), last(reeds)), (-15, -9));
        // A cell that was asked about before says the same again.
        for keeps in [firs, reeds, firs, blades, reeds] {
            let asked = (-20..20).map(|x| IVec2::new(x, 0));
            let alone: Vec<_> = asked.clone().map(|cell| rules.allow(cell, &keeps)).collect();
            assert_eq!(rules.allow_all(asked, &keeps), alone);
        }
    }
}
