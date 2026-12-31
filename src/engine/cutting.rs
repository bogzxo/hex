//! Applies all authored regions (and any [`Ruin3D`]) of an entity to its original geometry.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use glam::Vec3;
use horizon::assets3d::{CutModel, Whole};
use horizon::blockout3d::pieces::RegionShape;
use horizon::components3d::{Cut3D, CutRemoved3D, PrototypeBlock3D, cuts_of, ruin_of};
use horizon::physics3d::{Ground3D, Physics3D};

use super::breaking::{file_name, has_solid};
use super::document::{Document, Write, block_text, entries_of, field_value, quoted, stem_of, triple, unquote};
use super::world3d::DocumentWorld3D;

pub(super) const CUT: &str = "Cut3D";
pub(super) const RUIN: &str = "Ruin3D";
const MESH: &str = "Mesh3D";
const COLLIDER: &str = "cut_collider";

/// A generated model is kept after its scene edit is accepted. Dropping an unaccepted edit removes its unused file.
#[derive(Debug)]
pub(crate) struct Applied {
    path: Option<PathBuf>,
    pub(super) note: String,
    pub(super) masonry_note: Option<String>,
}

impl Applied {
    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn keep(mut self) {
        self.path = None;
    }
}

impl Drop for Applied {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            _ = std::fs::remove_file(path);
        }
    }
}

pub(super) fn fields(cut: &Cut3D) -> Vec<(&'static str, String)> {
    let shape = match cut.shape {
        RegionShape::Sphere => "sphere",
        RegionShape::Box => "box",
        RegionShape::Stroke => "stroke",
    };
    let removed = match cut.removed {
        CutRemoved3D::Vanish => "vanish",
        CutRemoved3D::Rubble => "rubble",
    };
    let points = cut.points.iter().copied().map(triple).collect::<Vec<_>>().join(", ");
    let mut fields = vec![
        ("shape", shape.to_owned()),
        ("center", triple(cut.center)),
        ("size", triple(cut.size)),
        ("rotation", triple(cut.rotation)),
        ("points", format!("[{points}]")),
        ("jaggedness", cut.jaggedness.to_string()),
        ("interior", quoted(cut.interior.as_str())),
        ("thickness", cut.thickness.to_string()),
        ("support_width", cut.support_width.to_string()),
        ("removed", removed.to_owned()),
        ("chunks", cut.chunks.to_string()),
        ("seed", cut.seed.to_string()),
    ];
    if cut.masonry != Vec3::ZERO || cut.masonry_origin != Vec3::ZERO {
        fields.extend([("masonry", triple(cut.masonry)), ("masonry_origin", triple(cut.masonry_origin))]);
    }
    fields
}

pub(super) fn add(document: &mut Document, index: usize, fields: &[(&str, &str)]) -> Result<(), String> {
    if !has_solid(document, index) {
        return Err("Can't add a cut: choose an entity with its own Mesh3D or PrototypeBlock3D.".to_owned());
    }
    let name = (1usize..).map(|number| format!("Cut {number}")).find(|name| !document.part_name_taken(index, name))
        .expect("a scene uses only finitely many cut names");
    let entries = entries_of(fields.iter().map(|(key, value)| (*key, (*value).to_owned())).collect(), true);
    document.preview_parts(index, &[block_text(&format!("{CUT} {}", quoted(&name)), &entries)])
}

fn cut_value(document: &Document, index: usize, part: usize, key: &str) -> String {
    field_value(&document.entities[index].components[part].fields, &document.source, &[key])
        .map(unquote)
        .unwrap_or_default()
}

fn enabled(document: &Document, index: usize, part: usize) -> bool {
    cut_value(document, index, part, "enabled") != "false"
}

pub(super) fn mesh_part(document: &Document, index: usize) -> Option<usize> {
    document.entities[index].components.iter().enumerate().find_map(|(part, component)| {
        (component.kind == MESH && enabled(document, index, part) && !cut_value(document, index, part, "asset").is_empty()).then_some(part)
    })
}

/// Removes a cut region. When no enabled cuts or ruins remain, restores the original asset or procedural block.
pub(super) fn remove(document: &mut Document, index: usize, part: usize) -> Result<bool, String> {
    let node = &document.entities[index];
    if !node.components.get(part).is_some_and(|component| component.kind == CUT) {
        return Err("That cut is no longer there.".to_owned());
    }
    let another = node
        .components
        .iter()
        .enumerate()
        .any(|(at, component)| at != part && matches!(component.kind.as_str(), CUT | RUIN) && enabled(document, index, at));
    let mut gone = if another { vec![] } else { original_model(document, index)? };
    gone.push(part);
    remove_parts(document, index, gone)?;
    Ok(another)
}

/// Restore what the model showed before cuts and ruins when none are enabled.
pub(super) fn restore(document: &mut Document, index: usize) -> Result<(), String> {
    if has_enabled_shape(document, index) {
        return Ok(());
    }
    let gone = original_model(document, index)?;
    remove_parts(document, index, gone)
}

pub(super) fn has_enabled_cut(document: &Document, index: usize) -> bool {
    document.entities[index].components.iter().enumerate().any(|(part, component)| component.kind == CUT && enabled(document, index, part))
}

/// Whether the entity still has any enabled [`Cut3D`] or [`Ruin3D`].
pub(super) fn has_enabled_shape(document: &Document, index: usize) -> bool {
    document.entities[index]
        .components
        .iter()
        .enumerate()
        .any(|(part, component)| matches!(component.kind.as_str(), CUT | RUIN) && enabled(document, index, part))
}

fn original_model(document: &mut Document, index: usize) -> Result<Vec<usize>, String> {
    let node = &document.entities[index];
    let mut gone = Vec::new();
    if let Some(mesh) = mesh_part(document, index)
        && let Some(cut) = node.components.iter().enumerate().find_map(|(at, component)| {
            (matches!(component.kind.as_str(), CUT | RUIN) && cut_value(document, index, at, "baked") == cut_value(document, index, mesh, "asset")).then_some(at)
        })
    {
        let model = cut_value(document, index, cut, "model");
        if model.is_empty() {
            gone.push(mesh);
            if let Some(collider) = node
                .components
                .iter()
                .position(|component| component.kind == "Collider3D" && component.name == COLLIDER)
            {
                gone.push(collider);
            }
        } else {
            document.preview_field(index, Some(mesh), "asset", quoted(&model))?;
        }
    }
    Ok(gone)
}

pub(super) fn remove_parts(document: &mut Document, index: usize, mut gone: Vec<usize>) -> Result<(), String> {
    gone.sort_unstable_by(|a, b| b.cmp(a));
    gone.dedup();
    for part in gone {
        document.write_all(vec![(index, Write::NoComponent(part))], false)?;
    }
    Ok(())
}

/// Creates one version per apply, so Undo can point to the previous file.
fn write_model(root: &Path, stem: &str, bytes: &[u8]) -> Result<String, String> {
    let folder = root.join("ruins");
    std::fs::create_dir_all(&folder).map_err(|error| format!("Can't create the ruins folder: {error}"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(&folder).map_err(|error| error.to_string())?;
    temporary.write_all(bytes).map_err(|error| error.to_string())?;
    for version in 1..=u32::MAX {
        let name = if version == 1 {
            format!("{stem}.glb")
        } else {
            format!("{stem}_{version}.glb")
        };
        match temporary.persist_noclobber(folder.join(&name)) {
            Ok(_) => return Ok(format!("ruins/{name}")),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => temporary = error.file,
            Err(error) => return Err(format!("Can't write {name}: {}", error.error)),
        }
    }
    Err("Can't find a free filename in ruins/ for the baked model.".to_owned())
}

/// Shared baker for an entity's enabled manual [`Cut3D`] regions and any enabled [`Ruin3D`].
/// Both Cut Apply and Ruin Apply call this so cuts and ruins on the same entity never overwrite each other.
pub(super) fn apply(
    root: &Path,
    scene: &DocumentWorld3D,
    document: &mut Document,
    index: usize,
    height: impl Fn(&Document, f32, f32, f32) -> Option<f32>,
    goes_on: &dyn Fn() -> bool,
) -> Result<Applied, String> {
    let id = scene.id_of(index).ok_or("Can't read the selected entity from the scene. Fix scene errors and try again.")?;
    if !goes_on() {
        return Err("Stopped.".to_owned());
    }
    let place = scene.world.world_matrix(id).ok_or("Can't bake: the entity needs a 3D transform.")?;

    let (mut model, original, manual_count, has_ruin) = if let Some((base, ruin)) = ruin_of(&scene.world, id) {
        let original = match &base.of {
            Whole::Model(model) => model.as_str().to_owned(),
            Whole::Block(_) => String::new(),
            Whole::Made(_) => return Err("Can't bake: choose an imported model or a prototype block.".to_owned()),
        };
        let manual_count = base.cuts.len();
        let model = CutModel::with_ruin(root, &base, &ruin, false).map_err(|error| error.to_string())?;
        (model, original, manual_count, true)
    } else if let Some(recipe) = cuts_of(&scene.world, id) {
        let original = match &recipe.of {
            Whole::Model(model) => model.as_str().to_owned(),
            Whole::Block(_) => String::new(),
            Whole::Made(_) => return Err("Can't bake: choose an imported model or a prototype block.".to_owned()),
        };
        let manual_count = recipe.cuts.len();
        let model = CutModel::new(root, &recipe).map_err(|error| error.to_string())?;
        (model, original, manual_count, false)
    } else {
        return Err("Can't bake: add an active cut or ruin on an imported model or prototype block first.".to_owned());
    };

    if !goes_on() {
        return Err("Stopped.".to_owned());
    }
    if manual_count > 0
        && let Some(missed) = model.taken().iter().take(manual_count).position(|volume| *volume <= 0.0)
    {
        let issue = if model.whole() == 0 {
            "missed the remaining model"
        } else {
            "reached geometry that couldn't be cut"
        };
        return Err(format!("Region {} {issue}.", missed + 1));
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

    let mut note = match (manual_count, has_ruin) {
        (0, true) => format!("Applied ruin to {baked}"),
        (count, true) => {
            let cuts = if count == 1 { "cut" } else { "cuts" };
            format!("Applied {count} {cuts} and ruin to {baked}")
        }
        (count, false) => {
            let cuts = if count == 1 { "cut" } else { "cuts" };
            format!("Applied {count} {cuts} to {baked}")
        }
    };
    if bake.chunks > 0 {
        let pieces = if bake.chunks == 1 { "piece" } else { "pieces" };
        note.push_str(&format!(", with {} rubble {pieces}", bake.chunks));
    }
    note.push('.');
    let unchecked = model.unchecked_support();
    if unchecked > 0 {
        let parts = if unchecked == 1 { "part" } else { "parts" };
        note.push_str(&format!(" Support couldn't be checked on {unchecked} {parts} of the model."));
    }
    let masonry_note = if model.masonry_skipped().is_empty() {
        None
    } else {
        let mut lines = Vec::new();
        for &(region, reason) in model.masonry_skipped() {
            let text = if manual_count > 1 {
                format!("Region {}: {reason}", region + 1)
            } else {
                reason.to_string()
            };
            if !lines.contains(&text) {
                lines.push(text);
            }
        }
        let joined = lines.join(" ");
        note.push(' ');
        note.push_str(&joined);
        Some(joined)
    };

    let applied = Applied {
        path: Some(root.join(&baked)),
        note,
        masonry_note,
    };
    let parts: Vec<usize> = document.entities[index]
        .components
        .iter()
        .enumerate()
        .filter_map(|(part, component)| matches!(component.kind.as_str(), CUT | RUIN).then_some(part))
        .collect();
    for part in parts {
        document.preview_field(index, Some(part), "model", quoted(&original))?;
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
    Ok(applied)
}
