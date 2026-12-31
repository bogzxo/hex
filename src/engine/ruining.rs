//! Applies or removes a seeded [`Ruin3D`] recipe (and its ruin-owned surface growth) on an entity's original geometry.

use std::path::{Path, PathBuf};

use horizon::components3d::{Growth3D, Ruin3D, ruin_of};

use super::breaking::has_solid;
use super::cutting::{self, Applied, RUIN, remove_parts};
use super::document::{Document, FileChange, block_text, entries_of, quoted};
use super::file_editor::{ProjectSave, project_file, remove_project_file, save_project_file};
use super::world3d::DocumentWorld3D;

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
    label: &'static str,
    component: &'static str,
    color: u32,
    surface: &'static str,
    climbs: bool,
    base: (f32, f32, f32, f32, f32),
}

const PRESETS: [GrowthPreset; 4] = [
    GrowthPreset { name: "moss", label: "Moss", component: "ruin_moss", color: 0x607049, surface: "grass", climbs: false, base: (0.56, 1.5, 0.82, 0.48, 0.62) },
    GrowthPreset { name: "ivy", label: "Ivy", component: "ruin_ivy", color: 0x4c6135, surface: "grass", climbs: true, base: (0.65, 5.0, 0.45, 0.2, 0.2) },
    GrowthPreset { name: "lichen", label: "Lichen", component: "ruin_lichen", color: 0xa6a072, surface: "stone", climbs: false, base: (0.38, 0.0, 0.32, 0.45, 0.2) },
    GrowthPreset { name: "grass", label: "Grass", component: "ruin_grass", color: 0x77884c, surface: "grass", climbs: false, base: (0.62, 1.2, 0.15, 0.96, 0.1) },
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

    /// The files that are removed again unless the edit is kept.
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        let materials = self.materials.iter().map(|material| material.root.join(&material.relative));
        self.applied.path().map(Path::to_path_buf).into_iter().chain(materials).collect()
    }

    pub(crate) fn keep(mut self) {
        self.applied.keep();
        for material in &mut self.materials {
            material.keep = true;
        }
    }
}

fn format_number(value: f32) -> String {
    let text = format!("{value:.3}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub(super) fn fields(ruin: &Ruin3D) -> Vec<(&'static str, String)> {
    vec![
        ("amount", format_number(ruin.amount)),
        ("missing", format_number(ruin.missing)),
        ("chips", format_number(ruin.chips)),
        ("cracks", format_number(ruin.cracks)),
        ("lean", format_number(ruin.lean)),
        ("rubble", format_number(ruin.rubble)),
        ("growth", format_number(ruin.growth)),
        ("seed", ruin.seed.to_string()),
    ]
}

pub(super) fn set(document: &mut Document, index: usize, values: &[(&str, &str)]) -> Result<(), String> {
    if !has_solid(document, index) {
        return Err("Can't ruin this entity: choose an entity with its own Mesh3D or PrototypeBlock3D.".to_owned());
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

/// Validates and normalizes growth kind names from an agent command or UI choice.
pub(super) fn parse_kinds(kinds: &str) -> Result<Vec<&'static str>, String> {
    let trimmed = kinds.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut selected = Vec::new();
    for raw in trimmed.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        if token.eq_ignore_ascii_case("none") {
            return Err("Can't combine 'None' with other growth kinds. Use 'None' alone or choose from: Moss, Ivy, Lichen, Grass.".to_owned());
        }
        let Some(preset) = PRESETS.iter().find(|preset| preset.name.eq_ignore_ascii_case(token)) else {
            return Err(format!("Unknown growth kind '{token}'. Valid kinds are: None, Moss, Ivy, Lichen, Grass."));
        };
        if !selected.contains(&preset.name) {
            selected.push(preset.name);
        }
    }
    Ok(selected)
}

/// Reads the ruin-managed growth kinds currently attached to `index`.
pub(super) fn detect_kinds(document: &Document, index: usize) -> String {
    let has_ruin = document.entities[index].components.iter().any(|component| component.kind == RUIN);
    if !has_ruin {
        return "Moss, Grass".to_owned();
    }
    let labels: Vec<&'static str> = PRESETS
        .iter()
        .filter(|preset| {
            document.entities[index]
                .components
                .iter()
                .any(|component| component.kind == "Growth3D" && component.name == preset.component)
        })
        .map(|preset| preset.label)
        .collect();
    if labels.is_empty() {
        "None".to_owned()
    } else {
        labels.join(", ")
    }
}

fn is_ruin_growth(kind: &str, name: &str) -> bool {
    kind == "Growth3D" && PRESETS.iter().any(|preset| preset.component == name)
}

fn selected_presets(kinds: &str) -> Result<Vec<&'static GrowthPreset>, String> {
    let names = parse_kinds(kinds)?;
    Ok(PRESETS.iter().filter(|preset| names.contains(&preset.name)).collect())
}

/// Removes `Ruin3D` and all ruin-managed `Growth3D` components from `index`.
/// Returns `Ok(true)` if enabled manual cuts remain and should be re-baked; otherwise restores the original model.
pub(super) fn remove(document: &mut Document, index: usize) -> Result<bool, String> {
    let ruin_parts: Vec<usize> = document.entities[index]
        .components
        .iter()
        .enumerate()
        .filter_map(|(part, component)| {
            (component.kind == RUIN || is_ruin_growth(&component.kind, &component.name)).then_some(part)
        })
        .collect();
    if !document.entities[index].components.iter().any(|component| component.kind == RUIN) {
        return Err("Can't remove ruin: this entity has no Ruin3D.".to_owned());
    }
    let has_cuts = cutting::has_enabled_cut(document, index);
    if !has_cuts {
        restore_before_removing_ruin(document, index, ruin_parts)?;
        return Ok(false);
    }
    remove_parts(document, index, ruin_parts)?;
    Ok(true)
}

fn restore_before_removing_ruin(document: &mut Document, index: usize, mut gone: Vec<usize>) -> Result<(), String> {
    // Temporarily inspect the baked mesh against Ruin3D to restore the original model or remove generated block mesh/collider.
    let restore_asset = document.entities[index]
        .components
        .iter()
        .enumerate()
        .find(|(_, component)| component.kind == RUIN)
        .and_then(|(ruin_part, _)| {
            let mesh = cutting::mesh_part(document, index)?;
            let baked = super::document::field_value(&document.entities[index].components[ruin_part].fields, &document.source, &["baked"])
                .map(super::document::unquote)
                .unwrap_or_default();
            let current = super::document::field_value(&document.entities[index].components[mesh].fields, &document.source, &["asset"])
                .map(super::document::unquote)
                .unwrap_or_default();
            if baked != current {
                return None;
            }
            let model = super::document::field_value(&document.entities[index].components[ruin_part].fields, &document.source, &["model"])
                .map(super::document::unquote)
                .unwrap_or_default();
            Some((mesh, model))
        });
    if let Some((mesh, model)) = restore_asset {
        if model.is_empty() {
            gone.push(mesh);
            if let Some(collider) = document.entities[index]
                .components
                .iter()
                .position(|component| component.kind == "Collider3D" && component.name == "cut_collider")
            {
                gone.push(collider);
            }
        } else {
            document.preview_field(index, Some(mesh), "asset", quoted(&model))?;
        }
    }
    remove_parts(document, index, gone)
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
    let chosen = selected_presets(kinds)?;
    let id = scene.id_of(index).ok_or("Can't read the selected entity from the scene. Fix scene errors and try again.")?;
    let (_, ruin) = ruin_of(&scene.world, id).ok_or("Can't apply ruin: add an active Ruin3D on an imported model or prototype block first.")?;
    let applied = cutting::apply(root, scene, document, index, height, goes_on)?;

    let mut materials = Vec::new();
    let mut changes = Vec::new();
    let active_presets: Vec<&'static GrowthPreset> = if ruin.growth(Growth3D::default()).is_some() { chosen } else { Vec::new() };
    let stale: Vec<usize> = document.entities[index]
        .components
        .iter()
        .enumerate()
        .filter_map(|(part, component)| {
            (is_ruin_growth(&component.kind, &component.name)
                && !active_presets.iter().any(|preset| preset.component == component.name))
            .then_some(part)
        })
        .collect();
    if !stale.is_empty() {
        remove_parts(document, index, stale)?;
    }

    if let Some(grown) = ruin.growth(Growth3D::default()) {
        for preset in active_presets {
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
                ("amount", format_number(amount)),
                ("max_height", format_number(max_height)),
                ("joints", format_number(joints)),
                ("top_faces", format_number(top_faces)),
                ("damp_side", format_number(damp_side)),
                ("seed", grown.seed.to_string()),
                ("material", quoted(&file)),
            ];
            let existing = document.entities[index].components.iter().position(|component| {
                component.kind == "Growth3D" && component.name == preset.component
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
                let formatted = entries_of(pairs, true);
                document.preview_parts(index, &[block_text(&format!("Growth3D {}", preset.component), &formatted)])?;
            }
        }
    }
    Ok(AppliedRuin { applied, materials, changes })
}
