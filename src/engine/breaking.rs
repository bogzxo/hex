//! Things that break, for the panel of the 3D viewport and for agents: what they become in a scene, their files, and what there is to
//! say about them.

use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use glam::Affine3A;
use horizon::assets3d::{AssetPath, Bake, BakeState, PiecesOf, Whole, bake_chunks, bake_rubble, bake_state};
use horizon::components3d::{Breakable3D, Cause3D, Look3D, Pieces3D, Trial3D, cut_pieces_of};

use super::document::{Document, block_text, quoted, stem_of};
use super::library3d::Library3D;
use super::world3d::DocumentWorld3D;

pub(super) const BREAKABLE: &str = "Breakable3D";
const CHUNKS: &str = ".chunks.glb";
const RUBBLE: &str = ".rubble.glb";
/// The files of blocks, which have no model that they could lie beside.
const BLOCKS: &str = "assets/breakables";
/// How long an agent waits for the chunks of one model.
const PATIENCE: Duration = Duration::from_secs(120);

/// The number of a component among those of an entity.
pub(super) fn part_of(document: &Document, index: usize) -> Option<usize> {
    document.entities.get(index)?.components.iter().position(|part| part.kind == BREAKABLE)
}

/// Whether there is something that can break.
pub(super) fn has_solid(document: &Document, index: usize) -> bool {
    let node = &document.entities[index];
    ["Mesh3D", "PrototypeBlock3D", "FloorPlan3D", "BlockMesh3D"].iter().any(|kind| node.component(kind).is_some())
}

/// A name as files have it, `stone_wall` for `Stone Wall`.
pub(super) fn file_name(name: &str) -> String {
    let words = name.split(|sign: char| !sign.is_alphanumeric()).filter(|word| !word.is_empty());
    let name = words.map(str::to_lowercase).collect::<Vec<_>>().join("_");
    if name.is_empty() { "breakable".to_owned() } else { name }
}

/// Where the files of something lie, without their ending. `name` is that of the entity.
fn beside(pieces: &PiecesOf, name: &str) -> String {
    let Whole::Model(model) = &pieces.of else { return format!("{BLOCKS}/{}", file_name(name)) };
    let (file, part) = model.split();
    let folder = file.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/"));
    let part = part.map_or(String::new(), |part| format!("_{}", file_name(part)));
    format!("{folder}{}{part}", stem_of(file))
}

/// The first of `wall.chunks.glb`, `wall_2.chunks.glb` and so on that `is_free`.
fn numbered(stem: &str, end: &str, is_free: impl Fn(&str) -> bool) -> String {
    let names = std::iter::once(format!("{stem}{end}")).chain((2..).map(|number| format!("{stem}_{number}{end}")));
    names.into_iter().find(|name| is_free(name)).unwrap_or_default()
}

/// The file that the chunks go into. Another entity may have the same model with other settings, so only one's own file is written
/// again.
pub(super) fn chunks_file(root: &Path, pieces: &PiecesOf, name: &str, own: &AssetPath) -> String {
    if own.as_str().ends_with(CHUNKS) {
        return own.as_str().to_owned();
    }
    let is_free = |file: &str| !root.join(file).exists() || bake_state(root, pieces, &AssetPath::new(file)) == BakeState::UpToDate;
    numbered(&beside(pieces, name), CHUNKS, is_free)
}

/// A file for rubble that isn't there yet, since each moment is another one.
pub(super) fn rubble_file(root: &Path, pieces: &PiecesOf, name: &str) -> String {
    numbered(&beside(pieces, name), RUBBLE, |file| !root.join(file).exists())
}

/// Writes a file of the project. Whoever reads it meanwhile has the old one or the new one.
pub(super) fn write(root: &Path, file: &str, bytes: &[u8]) -> Result<(), String> {
    let (to, part) = (root.join(file), root.join(format!("{file}.part")));
    let written = || {
        to.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, &to)
    };
    written().map_err(|why| {
        _ = std::fs::remove_file(&part);
        format!("Can't write {file}: {why}")
    })
}

/// Lets an entity break, with these fields. It is no step of undo yet.
pub(super) fn set_fields(document: &mut Document, index: usize, fields: &[(&str, String)]) -> Result<(), String> {
    if !has_solid(document, index) {
        return Err(format!("{} has no mesh, block or floor plan to break", document.entities[index].name));
    }
    let Some(component) = part_of(document, index) else {
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (*name, &**value)).collect();
        return document.bring_component(index, BREAKABLE, &fields, false);
    };
    for (name, value) in fields {
        document.preview_field(index, Some(component), name, value.clone())?;
    }
    Ok(())
}

/// Adds an entity with the rubble of another one at the same place, and answers with its name. It is no step of undo yet.
pub(super) fn add_rubble(document: &mut Document, index: usize, file: &str, interior: &AssetPath) -> Result<String, String> {
    let node = &document.entities[index];
    let (place, is_root) = (node.place(&document.source), document.root_of_prefab() == Some(index));
    let mut parts = vec![block_text("Collider3D collider", &["shape: mesh".to_owned()])];
    // The rubble has the materials of its model. What the scene says of them counts for it as well.
    let materials = node.components.iter().filter(|part| part.kind == "Material3D");
    let has_interior = |text: &str| text.contains("\"interior\"");
    parts.extend(materials.map(|part| document.text_of_component(part).to_owned()));
    if !interior.is_empty() && !parts.iter().any(|part| has_interior(part)) {
        let fields = ["slot: \"interior\"".to_owned(), format!("base_color_map: {}", quoted(interior.as_str())), "roughness: 0.95".to_owned()];
        parts.push(block_text("Material3D interior", &fields));
    }
    let parent = if is_root { Some(index) } else { document.entities[index].parent };
    let name = document.free_name(parent, &format!("{} Rubble", document.entities[index].name));
    let added = document.paste(&Document::thing_text(&name, file, &[], false), parent)?;
    let added = *added.first().ok_or("Can't add the rubble")?;
    document.preview_parts(added, &parts)?;
    // The mesh is seen from the thing. Below that itself there is nothing to move.
    let place = if is_root { super::document::Place3::default() } else { place };
    document.set_place(added, place, false)?;
    Ok(name)
}

/// Why something can't be cut, as a sentence.
pub(super) fn trouble(why: &str) -> String {
    // The button beside it does what the engine tells somebody without one.
    let why = why.split(". Set `repair`").next().unwrap_or(why).trim_end_matches('.');
    match why.strip_prefix("the model isn't closed: ") {
        Some(edges) => format!("Can't cut: {edges}."),
        None => format!("Can't cut: {why}."),
    }
}

/// How many chunks there are, and their sizes.
pub(super) fn sizes(look: &Look3D) -> String {
    let splinters = match look.splinters {
        0 => String::new(),
        1 => ", 1 splinter".to_owned(),
        all => format!(", {all} splinters"),
    };
    format!("{} chunks, {:.2}\u{2013}{:.2} m{splinters}", look.pieces, look.shortest, look.longest)
}

/// What came of a simulation, or how far it is.
pub(super) fn outcome(trial: &Trial3D) -> String {
    let broken = trial.broken();
    let loose = if broken > 0.0 { format!("{:.0}% broken", (broken * 100.0).max(1.0)) } else { "Not broken".to_owned() };
    let moving = match trial.moving() {
        1 => "1 chunk moving".to_owned(),
        count => format!("{count} chunks moving"),
    };
    match trial.is_over() {
        true if trial.moving() == 0 => format!("{loose}, at rest after {:.1} s", trial.seconds()),
        true => format!("{loose}, {moving} after {:.0} s", trial.seconds()),
        false => format!("{loose}, {moving}, {:.1} s", trial.seconds()),
    }
}

/// What an agent wants of something that breaks.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Order {
    pub simulate: Option<Cause3D>,
    pub chunks: bool,
    pub rubble: bool,
}

/// Cuts a thing, simulates it and writes its files, all of it or nothing. The scene has to be read. Answers with what came of it.
pub(super) fn carry_out(library: &Library3D, scene: &mut DocumentWorld3D, document: &mut Document, index: usize, order: &Order, goes_on: &dyn Fn() -> bool) -> Result<(String, Vec<PathBuf>), String> {
    let (root, name) = (library.root.as_path(), document.entities[index].name.clone());
    let id = scene.id_of(index).ok_or("it can't be read")?;
    let pieces = cut_pieces_of(&scene.world, id).ok_or("it has no block or model that can break")?;
    let baked = bake_chunks(root, &pieces).map_err(|why| trouble(&why.to_string()))?;
    let mut said = vec![format!("breaks into {} chunks", baked.chunks)];
    let cause = order.simulate.or(order.rubble.then_some(Cause3D::Hit { at: None, direction: None, impulse: HIT }));
    let mut rubble: Option<(String, Bake)> = None;
    if let Some(cause) = cause {
        Pieces3D::look_at(&mut scene.world, Some(id));
        let trial = Trial3D::new(&scene.world, id, cause);
        Pieces3D::look_at(&mut scene.world, None);
        let mut trial = trial.ok_or("it has no place in 3D")?;
        let end = Instant::now() + PATIENCE;
        while !trial.provide(&mut library.cooks().lock().unwrap_or_else(PoisonError::into_inner)).map_err(|why| trouble(&why))? {
            if !goes_on() || Instant::now() > end {
                return Err("it took too long to cut it".to_owned());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        trial.run(goes_on);
        if !goes_on() {
            return Err("Stopped".to_owned());
        }
        said.push(format!("simulation: {}", outcome(&trial)));
        if order.rubble {
            let made = bake_rubble(root, &pieces, &trial.rubble()).map_err(|why| why.to_string())?;
            rubble = Some((rubble_file(root, &pieces, &name), made));
        }
    }
    // Nothing is written before all of it is there.
    let known = scene.world.get::<Breakable3D>(id).cloned().unwrap_or_default();
    let mut written = Vec::new();
    if order.chunks {
        let file = chunks_file(root, &pieces, &name, &known.baked);
        write(root, &file, &baked.bytes)?;
        written.push(root.join(&file));
        set_fields(document, index, &[("baked", quoted(&file))])?;
        said.push(format!("chunks in {file}"));
    }
    if let Some((file, made)) = rubble {
        write(root, &file, &made.bytes)?;
        written.push(root.join(&file));
        let added = add_rubble(document, index, &file, &known.interior)?;
        said.push(format!("rubble in {file}, added as {added}"));
    }
    Ok((said.join("; "), written))
}

/// Newton seconds of a blow, metres of a fall, and the impulse of an explosion and how far it reaches, where nobody says anything else.
pub(super) const HIT: f32 = 2_000.0;
pub(super) const FALL: f32 = 3.0;
pub(super) const BLAST: f32 = 6_000.0;
pub(super) const REACH: f32 = 3.0;

/// The work of the panel, on a thread beside the window.
pub(super) fn bake(root: &Path, file: &str, pieces: &PiecesOf, places: Option<&[Option<Affine3A>]>) -> Result<Bake, String> {
    let made = match places {
        None => bake_chunks(root, pieces),
        Some(places) => bake_rubble(root, pieces, places),
    };
    let made = made.map_err(|why| trouble(&why.to_string()))?;
    write(root, file, &made.bytes)?;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL: &str = "scene 3d\n\nentity \"Stone Wall\" {\n    position: (1, 2, 3),\n    rotation: (0, 90, 0),\n    PrototypeBlock3D block { size: (3, 2, 0.3), surface: brick },\n}\n";

    #[test]
    fn names_of_files_come_from_the_model_or_the_entity() {
        let of = |of| PiecesOf { of, cutting: Default::default(), baked: AssetPath::default() };
        let model = |path: &str| of(Whole::Model(AssetPath::new(path)));
        assert_eq!(beside(&model("assets/props/crate.glb"), "Big Crate"), "assets/props/crate");
        assert_eq!(beside(&model("crate.glb#Lid Top"), "Crate"), "crate_lid_top");
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        assert_eq!(rubble_file(root, &model("assets/crate.glb"), "Crate"), "assets/crate.rubble.glb");
        write(root, "assets/crate.rubble.glb", b"glb").unwrap();
        assert_eq!(rubble_file(root, &model("assets/crate.glb"), "Crate"), "assets/crate_2.rubble.glb");
        assert_eq!(file_name("  Stone  Wall 2"), "stone_wall_2");
        // One's own file is written again, and never that of somebody else.
        write(root, "assets/crate.chunks.glb", b"glb").unwrap();
        let chunks = |own: &str| chunks_file(root, &model("assets/crate.glb"), "Crate", &AssetPath::new(own));
        assert_eq!([chunks("assets/crate.chunks.glb"), chunks("")], ["assets/crate.chunks.glb", "assets/crate_2.chunks.glb"]);
    }

    #[test]
    fn rubble_stands_where_the_thing_is() {
        let mut document = Document::parse("Test.scene.hor".into(), WALL.into()).unwrap();
        let name = add_rubble(&mut document, 0, "assets/wall.rubble.glb", &AssetPath::new("assets/brick.png")).unwrap();
        assert_eq!(name, "Stone Wall Rubble");
        let source = &document.source;
        for says in ["asset: \"assets/wall.rubble.glb\"", "shape: mesh", "slot: \"interior\"", "base_color_map: \"assets/brick.png\""] {
            assert!(source.contains(says), "{says}\n{source}");
        }
        let rubble = document.entities.iter().position(|node| node.name == name).unwrap();
        assert!(document.world3(rubble).abs_diff_eq(document.world3(0), 1e-4), "{source}");
    }

    #[test]
    fn the_reason_is_short_beside_the_button_that_repairs() {
        assert_eq!(trouble("the model isn't closed: 214 open edges. Set `repair` to close it"), "Can't cut: 214 open edges.");
        assert_eq!(trouble("the model has no volume at this size"), "Can't cut: the model has no volume at this size.");
        let look = Look3D { pieces: 97, shortest: 0.118, longest: 0.81, splinters: 11, largest: 0.1 };
        assert_eq!(sizes(&look), "97 chunks, 0.12\u{2013}0.81 m, 11 splinters");
    }
}
