//! Roads, models and tubes along a path. The panel and agent tools use these helpers to find terrain, layers and water.

use std::path::Path;

use glam::{Affine3, Vec3};
use horizon::components3d::{GroundPart3D, Shores3D, Terrain3D};
use horizon::nature::Line;

use super::biomes3d::{all_of, find, part_of};
use super::document::{self, Document, block_text, quoted};
use super::ground3d::{self, GROUND, Kept, free_path};
use super::world3d::DocumentWorld3D;

pub(super) const ROAD: &str = "Road3D";
pub(super) const PATH_MESH: &str = "PathMesh3D";
pub(super) const TUBE: &str = "Tube3D";
pub(super) const LAYER: &str = "TerrainLayer3D";

/// A bent curb starts at the road edge when no offset is given.
pub(super) fn curb_offset(document: &Document, index: usize, fit: &str) -> Option<&'static str> {
    (fit == "bend" && document.entities[index].component(ROAD).is_some()).then_some("0")
}

/// The layer that a terrain gets for a road when it has none that would do, and its color.
const EARTH: (&str, &str) = ("earth", "0x6a5038");
/// The words in the name of a layer that looks like a road, the best ones first.
const ROADS: [&str; 14] = ["road", "path", "track", "earth", "dirt", "gravel", "soil", "mud", "cobble", "paving", "asphalt", "sand", "clay", "stone"];
/// The words in the name of a model that is made to stand in a row.
const FENCES: [&str; 7] = ["fence", "railing", "rail", "guardrail", "hedge", "palisade", "wall"];

#[derive(Clone, Copy)]
pub(super) enum TubePreset {
    Cable,
    Rope,
    Pipe,
}

impl TubePreset {
    pub const ALL: [Self; 3] = [Self::Cable, Self::Rope, Self::Pipe];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cable => "Cable",
            Self::Rope => "Rope",
            Self::Pipe => "Pipe",
        }
    }

    pub fn fields(self) -> Vec<(&'static str, String)> {
        let fields: &[(&str, &str)] = match self {
            Self::Cable => &[("radius", "0.035"), ("sag", "0.06"), ("height", "6"), ("sides", "8"), ("collision", "false")],
            Self::Rope => &[("radius", "0.025"), ("sag", "0.14"), ("height", "1"), ("sides", "8"), ("collision", "false")],
            Self::Pipe => &[("radius", "0.08"), ("bend_radius", "0.2"), ("sides", "12"), ("collision", "true")],
        };
        fields.iter().map(|&(field, value)| (field, value.into())).collect()
    }
}

pub(super) fn replace_field(fields: &mut Vec<(&'static str, String)>, key: &'static str, value: String) {
    if let Some((_, old)) = fields.iter_mut().find(|(field, _)| *field == key) {
        *old = value;
    } else {
        fields.push((key, value));
    }
}

/// Which layer a road is painted with.
#[derive(Clone, Copy)]
pub(super) enum Paves<'a> {
    /// The one that looks most like a road. A terrain without one gets one.
    Any,
    /// The one with this name, or it is a fault.
    Named(&'a str),
    /// The one with this name. A terrain without it gets it.
    Same(&'a str),
}

/// The layers of a terrain that can be painted, by their names.
pub(super) fn layers(document: &Document, index: usize) -> Vec<String> {
    let node = &document.entities[index];
    let painted = all_of(document, index, LAYER).filter(|layer| part_of(document, index, *layer) != GroundPart3D::Base);
    painted.map(|layer| node.components[layer].name.to_string()).collect()
}

/// The terrains that a line goes over, by the numbers of their entities.
pub(super) fn below(scene: &DocumentWorld3D, line: &Line) -> Vec<usize> {
    let world = &scene.world;
    let is_over = |terrain: &Terrain3D, place: &Affine3| {
        let (frame, half) = (terrain.frame(place), terrain.size.abs() * 0.5);
        line.cuts().iter().any(|cut| frame.place(cut.at).abs().cmple(half).all())
    };
    let all = world.query::<Terrain3D>().filter(|(id, _)| world.hierarchy_enabled(*id));
    let mut all: Vec<usize> = all.filter(|(id, terrain)| world.world_matrix(*id).is_some_and(|place| is_over(terrain, &place))).filter_map(|(id, _)| scene.index_of(id)).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// The entities whose water a line goes through, in its direction.
pub(super) fn waters(scene: &DocumentWorld3D, line: &Line) -> Vec<usize> {
    let shores = Shores3D::of(&scene.world);
    let mut all: Vec<usize> = vec![];
    if shores.waters().is_empty() {
        return all;
    }
    for cut in line.cuts() {
        let there = shores.at(cut.at).filter(|depth| depth.surface > depth.bed).and_then(|depth| scene.index_of(depth.entity));
        if let Some(index) = there.filter(|index| !all.contains(index)) {
            all.push(index);
        }
    }
    all
}

fn plain(name: &str) -> String {
    name.to_lowercase().replace(['_', ' ', '-'], "")
}

/// Which part of the mask no layer of a terrain has yet. The base is none of them.
pub(super) fn free_part(document: &Document, index: usize) -> Option<&'static str> {
    let taken: Vec<GroundPart3D> = all_of(document, index, LAYER).map(|layer| part_of(document, index, layer)).collect();
    let free = [("green", GroundPart3D::Green), ("blue", GroundPart3D::Blue), ("red", GroundPart3D::Red)];
    free.into_iter().find(|(_, part)| !taken.contains(part)).map(|(name, _)| name)
}

/// Gets a terrain ready for a road, without a step of undo of its own: a layer to paint it with, a mask that says where that lies and
/// a folder for the heights. Answers with the name of the layer.
pub(super) fn pave(document: &mut Document, index: usize, root: &Path, terrain: &Terrain3D, paves: Paves<'_>) -> Result<String, String> {
    let there = layers(document, index);
    let known = |wanted: &str| there.iter().find(|name| plain(name) == plain(wanted)).cloned();
    let found = match paves {
        Paves::Any => ROADS.iter().find_map(|word| there.iter().find(|name| name.to_lowercase().contains(word))).cloned(),
        Paves::Same(name) => known(name),
        Paves::Named(name) => Some(known(name).ok_or_else(|| {
            let has = if there.is_empty() { "no layer that can be painted".to_owned() } else { there.join(", ") };
            format!("{} has no layer {name}. It has {has}.", document.entities[index].name)
        })?),
    };
    let layer = match found {
        Some(layer) => layer,
        None => {
            match free_part(document, index) {
                Some(part) => {
                    let name = if let Paves::Same(name) = paves { name } else { EARTH.0 };
                    let fields = [format!("paint: {part}"), format!("base_color: {}", EARTH.1)];
                    document.preview_parts(index, &[block_text(&format!("{LAYER} {name}"), &fields)])?;
                    name.to_owned()
                }
                // All of its layers are something else, and one of them has to do.
                None => there.first().cloned().unwrap_or_default(),
            }
        }
    };
    let Some(component) = all_of(document, index, GROUND).next() else { return Err("Can't read the terrain".into()) };
    let node = &document.entities[index];
    let is_level = document::field_value(&node.components[component].fields, &document.source, &["heights"]).map(document::unquote).unwrap_or_default().is_empty();
    if is_level && ["Mesh3D", "PrototypeBlock3D"].iter().all(|kind| node.component(kind).is_none()) {
        let folder = free_path(document, Kept::Land, &node.name, root);
        document.preview_field(index, Some(component), "heights", quoted(&folder))?;
    }
    ground3d::mask(document, (index, component), root, terrain)?;
    Ok(layer)
}

/// Paves all terrains below a line with the same layer. Answers with its name, which is empty where there is no terrain.
pub(super) fn pave_below(document: &mut Document, scene: &DocumentWorld3D, root: &Path, line: &Line, paves: Paves<'_>) -> Result<String, String> {
    let mut layer = String::new();
    for index in below(scene, line) {
        let terrain = scene.id_of(index).and_then(|id| scene.world.get::<Terrain3D>(id)).cloned().ok_or("Can't read the terrain")?;
        let paves = if layer.is_empty() { paves } else { Paves::Same(&layer) };
        let own = pave(document, index, root, &terrain, paves)?;
        if layer.is_empty() {
            layer = own;
        }
    }
    Ok(layer)
}

/// The model of the project that looks like a fence.
pub(super) fn a_fence(root: &Path) -> Option<String> {
    FENCES.iter().find_map(|word| find(root, &[word], &["glb", "gltf"]))
}

/// The names of waters in a sentence, or nothing without any.
pub(super) fn crosses(names: &[String]) -> Option<String> {
    let (last, before) = names.split_last()?;
    let names = if before.is_empty() { last.clone() } else { format!("{} and {last}", before.join(", ")) };
    Some(format!("Crosses {names}. The terrain below the water isn't changed."))
}

/// Points of a path from its first one on, as the text has them.
pub(super) fn points(line: &[Vec3]) -> String {
    let start = line.first().copied().unwrap_or_default();
    let all: Vec<String> = line.iter().map(|at| document::triple(((*at - start) * 100.0).round() / 100.0)).collect();
    format!("points: [{}]", all.join(", "))
}
