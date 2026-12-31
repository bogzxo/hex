//! Applies a seeded [`Ruin3D`] recipe (and optional surface growth) to an entity's original geometry.

use std::path::{Path, PathBuf};

use glam::Vec3;
use horizon::assets3d::{CutModel, Whole};
use horizon::components3d::{Growth3D, PrototypeBlock3D, Ruin3D, ruin_of};
use horizon::physics3d::{Ground3D, Physics3D};

use super::breaking::{file_name, has_solid};
use super::cutting::{Applied, CUT, cut_value, mesh_part, write_model};
use super::document::{Document, FileChange, block_text, entries_of, quoted, stem_of};
use super::file_editor::{ProjectSave, project_file, remove_project_file, save_project_file};
use super::world3d::DocumentWorld3D;

pub(super) const RUIN: &str = "Ruin3D";
const COLLIDER: &str = "cut_collider";

pub(super) const GROWTH_KINDS: [&str; 7] = [
    "None",
    "Moss",
    "Ivy",
    "Lichen",
    "Grass",
    "Moss, Grass",
    "Moss, Ivy",
];

struct GrowthPreset {
    name: &'static str,
    color: u32,
    surface: &'static str,
    climbs: bool,
    base: (f32, f32, f32, f32, f32),
}

const PRESETS: [GrowthPreset; 4] = [
    GrowthPreset { name: "moss", color: 0x607049, surface: "grass", climbs: false, base: (0.56, 1.5, 0.82, 0.48, 0.62) },
    GrowthPreset { name: "ivy", color: 0x4c6135, surface: "grass", climbs: true, base: (0.65, 5.0, 0.45, 0.2, 0.2) },
    GrowthPreset { name: "lichen", color: 0xa6a072, surface: "stone", climbs: false, base: (0.38, 0.0, 0.32, 0.45, 0.2) },
    GrowthPreset { name: "grass", color: 0x77884c, surface: "grass", climbs: false, base: (0.62, 1.2, 0.15, 0.96, 0.1) },
];

/// A newly created growth material file that is removed if its scene edit is discarded.
#[derive(Debug)]
struct NewMaterial {
    root: PathBuf,
    relative: String,
    text: String,
    keep: bool,
}

impl Drop for NewMaterial {
    fn drop(&mut self) {
        if !self.keep {
            let _ = remove_project_file(&self.root, Path::new(&self.relative), |old| old == Some(self.text.as_bytes()));
        }
    }
}

#[derive(Debug)]
pub(crate) struct AppliedRuin {
    applied: Applied,
    materials: Vec<NewMaterial>,
    pub(super) changes: Vec<FileChange>,
}

impl AppliedRuin {
    pub(crate) fn note(&self) -> &str {
        &self.applied.note
    }

    pub(crate) fn keep(mut self) {
        self.applied.keep();
        for material in &mut self.materials {
            material.keep = true;
        }
    }
}

pub(super) fn fields(ruin: &Ruin3D) -> Vec<(&'static str, String)> {
    vec![
        ("amount", format!("{:.3}", ruin.amount)),
        ("missing", format!("{:.3}", ruin.missing)),
        ("chips", format!("{:.3}", ruin.chips)),
        ("cracks", format!("{:.3}", ruin.cracks)),
        ("lean", format!("{:.3}", ruin.lean)),
        ("rubble", format!("{:.3}", ruin.rubble)),
        ("growth", format!("{:.3}", ruin.growth)),
        ("seed", ruin.seed.to_string()),
    ]
}

pub(super) fn set(document: &mut Document, index: usize, values: &[(&str, &str)]) -> Result<(), String> {
    if !has_solid(document, index) {
        return Err("Choose an entity with its own Mesh3D or PrototypeBlock3D.".to_owned());
    }
    if let Some(part) = document.entities[index].components.iter().position(|component| component.kind == RUIN) {
        for (key, value) in values {
            document.preview_field(index, Some(part), key, (*value).to_owned())?;
        }
        return Ok(());
    }
    let name = if document.part_name_taken(index, "ruin") {
        (2usize..).map(|number| format!("ruin_{number}")).find(|name| !document.part_name_taken(index, name))
            .expect("a scene uses only finitely many ruin names")
    } else {
        "ruin".to_owned()
    };
    let entries = entries_of(values.iter().map(|(key, value)| (*key, (*value).to_owned())).collect(), true);
    document.preview_parts(index, &[block_text(&format!("{RUIN} {name}"), &entries)])
}

fn selected_presets(kinds: &str) -> Vec<&'static GrowthPreset> {
    let lower = kinds.to_ascii_lowercase();
    PRESETS.iter().filter(|preset| lower.contains(preset.name)).collect()
}

pub(super) fn apply(
    root: &Path,
    scene: &DocumentWorld3D,
    document: &mut Document,
    index: usize,
    kinds: &str,
    height: impl Fn(&Document, f32, f32, f32) -> Option<f32>,
    goes_on: &dyn Fn() -> bool,
) -> Result<AppliedRuin, String> {
    let id = scene.id_of(index).ok_or("The entity could not be read.")?;
    if !goes_on() {
        return Err("Stopped.".to_owned());
    }
    let (base, ruin) = ruin_of(&scene.world, id).ok_or("No active Ruin3D or no original model to ruin.")?;
    let original = match &base.of {
        Whole::Model(model) => model.as_str(),
        Whole::Block(_) => "",
        Whole::Made(_) => return Err("Choose an imported model or a prototype block to ruin.".to_owned()),
    };
    let place = scene.world.world_matrix(id).ok_or("The ruin needs a 3D transform.")?;
    let mut model = CutModel::with_ruin(root, &base, &ruin, false).map_err(|error| error.to_string())?;
    if !goes_on() {
        return Err("Stopped.".to_owned());
    }
    if model.pieces() > 0 && goes_on() {
        let mut positions = model.rest().positions.iter().copied().map(|point| place.transform_point3(point));
        let first = positions.next().unwrap_or_else(|| place.translation.into());
        let [low, high] = positions.fold([first; 2], |[low, high], point| [low.min(point), high.max(point)]);
        let (low, high) = (low - Vec3::splat(2.0), high + Vec3::splat(2.0));
        let ground = Ground3D::sampled(low, high, 0.5, |x, z| height(document, x, high.y, z));
        let gravity = scene
            .world
            .resources
            .get::<Physics3D>()
            .map_or(Vec3::new(0.0, -9.81, 0.0), Physics3D::gravity);
        model.settle(&place.into(), vec![ground], gravity, goes_on);
    }
    if !goes_on() {
        return Err("Stopped.".to_owned());
    }
    let bake = model.bake().map_err(|error| error.to_string())?;
    if !goes_on() {
        return Err("Stopped.".to_owned());
    }
    let file = document.path.file_name().and_then(|file| file.to_str()).unwrap_or_default();
    let name = format!("{}_{}", file_name(stem_of(file)), file_name(&document.entities[index].name));
    let baked = write_model(root, &name, &bake.bytes)?;
    let mut note = format!("Applied ruin to {baked}");
    if bake.chunks > 0 {
        let pieces = if bake.chunks == 1 { "piece" } else { "pieces" };
        note.push_str(&format!(", with {} rubble {pieces}", bake.chunks));
    }
    note.push('.');
    let applied = Applied::new(root.join(&baked), note);

    let ruin_parts: Vec<usize> = document.entities[index]
        .components
        .iter()
        .enumerate()
        .filter_map(|(part, component)| matches!(component.kind.as_str(), RUIN | CUT).then_some(part))
        .collect();
    for part in ruin_parts {
        document.preview_field(index, Some(part), "model", quoted(original))?;
        document.preview_field(index, Some(part), "baked", quoted(&baked))?;
    }
    if let Some(mesh) = mesh_part(document, index) {
        document.preview_field(index, Some(mesh), "asset", quoted(&baked))?;
    } else {
        let mut parts = vec![block_text("Mesh3D cut_mesh", &[format!("asset: {}", quoted(&baked))])];
        let block_collision = scene.world.get::<PrototypeBlock3D>(id).is_some_and(|block| block.collision);
        if block_collision && document.entities[index].component("Collider3D").is_none() {
            parts.push(block_text(&format!("Collider3D {COLLIDER}"), &["shape: mesh".to_owned()]));
        }
        document.preview_parts(index, &parts)?;
    }

    let mut materials = Vec::new();
    let mut changes = Vec::new();
    if let Some(grown) = ruin.growth(Growth3D::default()) {
        for preset in selected_presets(kinds) {
            let file = format!("growth/materials/{}.material.hor", preset.name);
            let relative = Path::new(&file);
            let path = project_file(root, relative)?;
            if !path.exists() {
                let text = format!(
                    "material {} {{ base_color: 0x{:06x}, roughness: 0.97, surface: {} }}\n",
                    preset.name, preset.color, preset.surface
                );
                if matches!(save_project_file(root, relative, text.as_bytes(), |old| old.is_none())?, ProjectSave::Written) {
                    changes.push(FileChange { path, before: String::new(), after: text.clone() });
                    materials.push(NewMaterial { root: root.to_owned(), relative: file.clone(), text, keep: false });
                }
            }
            let amount = (grown.amount * preset.base.0).clamp(0.0, 1.0);
            let (_, max_height, joints, top_faces, damp_side) = preset.base;
            let entries = [
                ("amount", format!("{amount:.4}")),
                ("max_height", format!("{max_height:.4}")),
                ("joints", format!("{joints:.4}")),
                ("top_faces", format!("{top_faces:.4}")),
                ("damp_side", format!("{damp_side:.4}")),
                ("seed", grown.seed.to_string()),
                ("material", quoted(&file)),
            ];
            let existing = document.entities[index].components.iter().position(|component| {
                component.kind == "Growth3D" && component.name == preset.name
            });
            if let Some(part) = existing {
                for (key, value) in entries {
                    document.preview_field(index, Some(part), key, value)?;
                }
            } else {
                let mut pairs: Vec<(&str, String)> = entries.into_iter().collect();
                if preset.climbs {
                    pairs.push(("climbs", "true".into()));
                }
                let name = if document.part_name_taken(index, preset.name) {
                    (2usize..).map(|n| format!("{}_{n}", preset.name)).find(|name| !document.part_name_taken(index, name))
                        .expect("a scene uses only finitely many growth names")
                } else {
                    preset.name.to_owned()
                };
                let formatted = entries_of(pairs, true);
                document.preview_parts(index, &[block_text(&format!("Growth3D {name}"), &formatted)])?;
            }
        }
    }
    let _ = cut_value;
    Ok(AppliedRuin { applied, materials, changes })
}
