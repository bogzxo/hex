//! The terrain tool uses the landscape brush with its own view of the requested tiles.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3, Vec3Swizzles};
use horizon::components3d::{GroundPart3D, Landscape3D};
use horizon::scene3d::streaming::edits::MAX_PREPARED_TILES;
use horizon::scene3d::streaming::{Detail, Node, Streaming3D, ground::ActiveGround, landscape};

use crate::engine::document::Document;
use crate::engine::grass3d::RADIUS;
use crate::engine::landscape_brush::{LANDSCAPE, METRES, Stroke, Target};

use super::{GROUND, Lent, Library3D, Shaping, Spot, Viewport3D, flat};

const CANCELLED: &str = "Stopped. Nothing was changed.";
const BRUSHES: &[(&str, Target)] = &[
    ("Base", Target::Layer(GroundPart3D::Base)),
    ("Red Layer", Target::Layer(GroundPart3D::Red)),
    ("Green Layer", Target::Layer(GroundPart3D::Green)),
    ("Blue Layer", Target::Layer(GroundPart3D::Blue)),
    ("Grass", Target::Grass),
    ("Clear Grass", Target::Grass),
];

pub(super) fn paint(root: &Path, lent: &mut Lent, asked: &Shaping, spots: &[Spot], goes_on: &dyn Fn() -> bool) -> Result<Option<String>, String> {
    let document = &mut lent.document;
    let has = |kind| document.entities.iter().any(|entity| entity.component(kind).is_some());
    if !document.is_3d() || !has(LANDSCAPE) {
        return Ok(None);
    }
    let named = asked.target.as_deref().map(|name| {
        let path: Vec<_> = name.split('/').map(str::to_owned).collect();
        document.at_path(&path).ok_or_else(|| format!("Landscape {name} was not found."))
    }).transpose()?;
    if named.is_none() && has(GROUND)
        || named.is_some_and(|index| document.entities[index].component(GROUND).is_some() && document.entities[index].component(LANDSCAPE).is_none())
    {
        return Ok(None);
    }

    let mut view = Viewport3D::new(Library3D::new(root), &document.path);
    view.read_now(document);
    let world = &view.scene.world;
    let land = landscape::wanted(world).ok_or("There is no enabled landscape to paint.")?;
    let (index, component) = document.entities.iter().enumerate().find_map(|(index, entity)| {
        let component = entity.components.iter().position(|part| part.kind == LANDSCAPE)?;
        let attached = view.scene.id_of(index).and_then(|id| world.get::<Landscape3D>(id))?;
        std::ptr::eq(land, attached).then_some((index, component))
    }).ok_or("The active landscape needs a local Landscape3D component in this scene.")?;
    let land = land.clone();
    let entity = &document.entities[index];
    let name = entity.name.clone();
    if named.is_some_and(|wanted| wanted != index) {
        return Err(format!("{name} is the active landscape. Paint that landscape."));
    }
    if entity.locked(&document.source) {
        return Err(format!("{name} is locked."));
    }
    let radius = asked.radius.unwrap_or(5.0);
    if !(RADIUS.0..=RADIUS.1).contains(&radius) {
        return Err(format!("The landscape brush radius is {} to {} m.", RADIUS.0, RADIUS.1));
    }
    let wanted = asked.with.as_deref().map(str::trim).filter(|name| !name.is_empty())
        .ok_or("Choose Base, Red Layer, Green Layer, Blue Layer, Grass, Clear Grass, Clear Trees or a tree model with the with field.")?;
    let target = BRUSHES.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, target)| *target);
    let clear_trees = wanted.eq_ignore_ascii_case("Clear Trees");
    let clear_grass = wanted.eq_ignore_ascii_case("Clear Grass");
    let half = land.cells() / 2;
    let edge = half as f32 * METRES;
    if let Some(outside) = spots.iter().find(|spot| spot.at.xz().abs().max_element() > edge) {
        return Err(format!("{} is beyond the edge of the landscape.", flat(outside.at)));
    }
    let reach = if clear_trees { radius + 32.0 } else if target.is_some() { radius.max(2.0) } else { radius };
    let keys = tiles_on_line(spots, half, reach, target.is_some(), goes_on)?;
    let places = places(spots, radius)?;
    let amount = asked.amount.unwrap_or(1.0).min(1.0);
    let before = document.source.clone();
    let stroke = if let Some(target) = target {
        let brush = Stroke::for_agent(document, root, (index, component), &land, None, target)?;
        if !goes_on() {
            return Err(CANCELLED.into());
        }
        brush.prepare(before, None, &places, radius, amount, clear_grass, goes_on)?
    } else {
        let stream = stream(&mut view, document, goes_on)?;
        let model = tree_model(stream, wanted, clear_trees)?;
        let brush = Stroke::for_agent(document, root, (index, component), &land, Some(stream), Target::Trees(model))?;
        let active = active_tiles(stream, keys, goes_on)?;
        brush.prepare(before, Some(&active), &places, radius, amount, clear_trees, goes_on)?
    };
    let tiles = stroke.tiles();
    let records = stroke.records();
    stroke.attach(document, (index, component), land.edits.is_empty())?;
    lent.landscape = Some(stroke);
    let unit = if tiles == 1 { "tile" } else { "tiles" };
    let plant = if records == 1 { "tree" } else { "trees" };
    let said = if clear_trees {
        format!("Cleared {records} {plant} in {tiles} {unit} of {name}.")
    } else if clear_grass {
        format!("Cleared grass in {tiles} {unit} of {name}.")
    } else if target.is_none() {
        format!("Planted {records} {plant} of {wanted} in {tiles} {unit} of {name}.")
    } else {
        format!("Painted {wanted} on {tiles} {unit} of {name}.")
    };
    Ok(Some(said))
}

fn places(spots: &[Spot], radius: f32) -> Result<Vec<Vec3>, String> {
    let mut places = vec![spots[0].at];
    let spacing = (radius * 0.25).max(0.5);
    for pair in spots.windows(2) {
        let [a, b] = [pair[0].at, pair[1].at];
        let steps = (a.xz().distance(b.xz()) / spacing).ceil().max(1.0) as usize;
        if places.len() + steps > 200_000 {
            return Err("The brush line has too many passes. Paint it in shorter sections.".into());
        }
        places.extend((1..=steps).map(|step| a.lerp(b, step as f32 / steps as f32)));
    }
    Ok(places)
}

fn stream<'a>(view: &'a mut Viewport3D, document: &Document, goes_on: &dyn Fn() -> bool) -> Result<&'a Streaming3D, String> {
    let end = Instant::now() + Duration::from_secs(120);
    while view.scene.load_landscape(&view.library.meshes, document, false).is_some() {
        if !goes_on() {
            return Err(CANCELLED.into());
        }
        if Instant::now() >= end {
            return Err("The landscape biome took too long to load.".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.scene.world.resources.get::<Streaming3D>().ok_or_else(|| {
        view.scene.problems.last().cloned().unwrap_or_else(|| "The landscape biome couldn't be loaded.".into())
    })
}

fn tree_model(stream: &Streaming3D, wanted: &str, erase: bool) -> Result<usize, String> {
    let names: BTreeSet<_> = stream.source.plant_groups().iter().flat_map(|group| group.members.iter())
        .filter_map(|member| Some((member.template, stream.names.get(member.template)?))).collect();
    names.iter().find(|(_, name)| erase || name.eq_ignore_ascii_case(wanted)
        || name.strip_prefix("landscape:").is_some_and(|name| name.eq_ignore_ascii_case(wanted)))
        .map(|(index, _)| *index)
        .ok_or_else(|| {
            if names.is_empty() {
                return if erase {
                    "This biome has no trees to clear.".into()
                } else {
                    format!("{wanted} isn't a brush and this biome has no tree models.")
                };
            }
            let choices: Vec<_> = names.iter().map(|(_, name)| name.strip_prefix("landscape:").unwrap_or(name)).collect();
            format!("{wanted} isn't a brush or tree model in this landscape biome. Its trees are {}.", choices.join(", "))
        })
}

fn tiles_on_line(spots: &[Spot], half: i32, reach: f32, has_edge_vertices: bool, goes_on: &dyn Fn() -> bool) -> Result<BTreeSet<Node>, String> {
    let mut keys = BTreeSet::new();
    let points = spots.iter().map(|spot| spot.at.xz());
    let previous = std::iter::once(spots[0].at.xz()).chain(points.clone());
    let last = if has_edge_vertices { half } else { half - 1 };
    let reach_squared = reach * reach;
    for (a, b) in previous.zip(points) {
        let min = ((a.min(b) - Vec2::splat(reach)) / METRES).floor().as_ivec2();
        let max = ((a.max(b) + Vec2::splat(reach)) / METRES).floor().as_ivec2();
        for z in min.y.max(-half)..=max.y.min(last) {
            if !goes_on() {
                return Err(CANCELLED.into());
            }
            for x in min.x.max(-half)..=max.x.min(last) {
                let lo = Vec2::new(x as f32, z as f32) * METRES;
                let limit = half as f32 * METRES;
                let hi = (lo + Vec2::splat(METRES)).min(Vec2::splat(limit));
                if within_reach(a, b, lo, hi, reach_squared) {
                    keys.insert(Node { x, z, level: 0 });
                }
            }
        }
    }
    if keys.len() > MAX_PREPARED_TILES {
        return Err(format!("This stroke needs {} tiles. Paint in shorter sections of at most {MAX_PREPARED_TILES} tiles.", keys.len()));
    }
    Ok(keys)
}

/// Whether the brush swept along this segment reaches the tile box.
fn within_reach(a: Vec2, b: Vec2, lo: Vec2, hi: Vec2, reach_squared: f32) -> bool {
    if [a, b].into_iter().any(|p| p.distance_squared(p.clamp(lo, hi)) < reach_squared) {
        return true;
    }
    let line = b - a;
    let length = line.length_squared();
    if length == 0.0 {
        return false;
    }
    let corners = [lo, hi, Vec2::new(lo.x, hi.y), Vec2::new(hi.x, lo.y)];
    if corners.into_iter().any(|p| {
        let t = ((p - a).dot(line) / length).clamp(0.0, 1.0);
        p.distance_squared(a + t * line) < reach_squared
    }) {
        return true;
    }
    // A crossing through the middle may pass farther than the brush reaches from every corner.
    let (mut first, mut last) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        if line[axis] == 0.0 {
            if !(lo[axis]..=hi[axis]).contains(&a[axis]) {
                return false;
            }
        } else {
            let ends = [(lo[axis] - a[axis]) / line[axis], (hi[axis] - a[axis]) / line[axis]];
            first = first.max(ends[0].min(ends[1]));
            last = last.min(ends[0].max(ends[1]));
        }
    }
    first <= last
}

fn active_tiles(stream: &Streaming3D, keys: BTreeSet<Node>, goes_on: &dyn Fn() -> bool) -> Result<ActiveGround, String> {
    let mut tiles = Vec::with_capacity(keys.len());
    for key in keys {
        if !goes_on() {
            return Err(CANCELLED.into());
        }
        let tile = stream.source.load(key, Detail::Trees).tile.ok_or_else(|| format!("Can't read landscape tile {}, {}.", key.x, key.z))?;
        tiles.push(tile);
    }
    Ok(ActiveGround::for_editing(tiles))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, fs, path::PathBuf, sync::Arc};

    use horizon::content::{ContentStore, DiskSource};
    use horizon::scene3d::streaming::edits::{Edits, Layer, Paint, Record, Stroke as Records};

    use crate::engine::EngineWorkspaceView;
    use crate::engine::saves::CHANGED_MEANWHILE;

    use super::*;

    const DIRECTORY: &str = "landscape/Valley";
    const SCENE: &str = "scene 3d\nentity Valley { Landscape3D land { size: 4096, edits: \"landscape/Valley\" } }\n";

    fn open(root: &Path) -> (EngineWorkspaceView, PathBuf, ContentStore) {
        open_scene(root, SCENE)
    }

    fn open_scene(root: &Path, scene: &str) -> (EngineWorkspaceView, PathBuf, ContentStore) {
        let path = root.join("Valley.scene.hor");
        fs::write(&path, scene).unwrap();
        let store = ContentStore::new(Arc::new(DiskSource::with_root(root)));
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.to_path_buf()), None);
        view.load(path.clone());
        (view, path, store)
    }

    fn shoulder() -> Shaping {
        serde_json::from_value(serde_json::json!({
            "do": "paint",
            "target": "Valley",
            "points": [[1916, 8], [1924, 8]],
            "radius": 6,
            "with": "Green Layer"
        })).unwrap()
    }

    fn tree_brush(wanted: &str, point: [f32; 2], radius: f32) -> Shaping {
        serde_json::from_value(serde_json::json!({
            "do": "paint", "points": [point], "radius": radius, "with": wanted, "amount": 0.5
        })).unwrap()
    }

    fn tree_scene(root: &Path) -> (EngineWorkspaceView, PathBuf, ContentStore) {
        let points: [[f32; 3]; 6] = [
            [-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 2.0, 0.0],
            [0.0, 0.0, -0.5], [0.0, 2.0, 0.0], [0.0, 0.0, 0.5],
        ];
        let mesh: Vec<u8> = points.into_iter().flatten().flat_map(f32::to_le_bytes).collect();
        fs::write(root.join("tree.bin"), mesh).unwrap();
        fs::write(root.join("tree.gltf"), r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "buffers":[{"byteLength":72,"uri":"tree.bin"}],"bufferViews":[{"buffer":0,"byteLength":72}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":6,"type":"VEC3","min":[-0.5,0,-0.5],"max":[0.5,2,0.5]}]}"#).unwrap();
        fs::write(root.join("Trees.prefab.hor"), r#"prefab 3d
entity Biome {
    Terrain3D ground {},
    entity Stand {
        TreeStand3D group { habitat: mixed },
        entity Tree { position: (25, 0, 0), Mesh3D mesh { asset: "tree.gltf", wind: tree } },
    },
}
"#).unwrap();
        open_scene(root, r#"scene 3d
entity Valley {
    Landscape3D land { size: 1024, biome: "Trees.prefab.hor", tree_density: 400, edits: "landscape/Valley" }
}
"#)
    }

    fn grass(vertex: [i32; 2]) -> Records {
        Records(vec![Record::Paint { vertex, value: Paint { grass: Some(82), ..Paint::default() } }])
    }

    fn apply(view: &mut EngineWorkspaceView, lent: Lent) {
        let save = view.take_lent(lent).unwrap();
        view.finish_saves().unwrap();
        if let Some(save) = save {
            save.recv().unwrap().unwrap();
        }
    }

    fn undo_and_save(view: &mut EngineWorkspaceView) {
        view.document.as_mut().unwrap().move_history(false).unwrap();
        assert!(view.save());
    }

    #[test]
    fn an_agent_paints_an_unloaded_road_shoulder_and_undo_restores_its_files() {
        let root = tempfile::tempdir().unwrap();
        let (mut view, path, store) = open(root.path());
        let edits = Edits::open_shared(&store, DIRECTORY).unwrap();
        edits.apply(grass([958, 4])).unwrap();
        let paths = edits.save().unwrap();
        assert_eq!(paths.len(), 1);
        let left = &paths[0];
        let right = root.path().join(DIRECTORY).join("15_0.tile");
        let before = fs::read(left).unwrap();
        assert!(!right.exists());
        assert!(view.view3d.borrow().as_deref().is_none_or(|view| !view.scene.world.resources.contains::<Streaming3D>()));

        let mut lent = view.lend(&path).unwrap();
        let said = super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap();
        assert_eq!(said, "Painted Green Layer on 2 tiles of Valley.");
        assert_eq!(edits.paint([958, 4]).layers, None, "preparation must leave the live scene alone");
        assert_eq!(fs::read(left).unwrap(), before);
        apply(&mut view, lent);

        let saved = Edits::open(&store, DIRECTORY).unwrap();
        assert_eq!(saved.paint([958, 4]).layers, Some([0, 255, 0]));
        assert_eq!(saved.paint([962, 4]).layers, Some([0, 255, 0]));
        assert!(right.is_file());
        let doc = view.document.as_mut().unwrap();
        doc.move_history(false).unwrap();
        assert_eq!(doc.steps(), [false, true]);
        assert!(view.save());
        assert_eq!(fs::read(left).unwrap(), before);
        assert!(!right.exists());
        assert_eq!(fs::read_to_string(path).unwrap(), SCENE);
    }

    #[test]
    fn an_agent_names_the_owner_and_a_stale_stroke_leaves_the_tiles_alone() {
        let root = tempfile::tempdir().unwrap();
        let (mut view, path, store) = open(root.path());
        let edits = Edits::open_shared(&store, DIRECTORY).unwrap();
        let other = root.path().join("Other.scene.hor");
        edits.apply_from(&other, grass([958, 4]), None).unwrap();
        let mut lent = view.lend(&path).unwrap();
        let error = super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap_err();
        assert!(error.contains("Other.scene.hor"), "{error}");
        edits.discard_from(&other);

        let mut lent = view.lend(&path).unwrap();
        super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap();
        edits.apply_from(&path, grass([958, 4]), None).unwrap();
        assert_eq!(view.take_lent(lent).unwrap_err(), CHANGED_MEANWHILE);
        assert_eq!(edits.paint([958, 4]).grass, Some(82));
        assert_eq!(edits.paint([958, 4]).layers, None);
        assert_eq!(edits.paint([962, 4]), Paint::default());
        assert_eq!(view.document.as_ref().unwrap().steps(), [false, false]);
    }

    #[test]
    fn an_agent_creates_undoes_and_reuses_a_landscape_edits_folder() {
        let root = tempfile::tempdir().unwrap();
        let text = "scene 3d\nentity Valley { Landscape3D land { size: 4096 } }\n";
        let (mut view, path, _) = open_scene(root.path(), text);
        let folder = root.path().join(DIRECTORY);

        let mut lent = view.lend(&path).unwrap();
        let checks = Cell::new(0);
        let goes_on = || {
            checks.set(checks.get() + 1);
            checks.get() < 6
        };
        let error = super::super::shape(root.path(), &mut lent, &shoulder(), &goes_on).unwrap_err();
        assert_eq!(error, CANCELLED);
        assert_eq!(lent.text(), text);
        assert!(!folder.exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);

        let mut lent = view.lend(&path).unwrap();
        super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap();
        assert!(!folder.exists());
        apply(&mut view, lent);
        let tile = folder.join("14_0.tile");
        let before = fs::read(&tile).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains(DIRECTORY));
        undo_and_save(&mut view);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(!tile.exists() && !folder.join("15_0.tile").exists());

        view.document.as_mut().unwrap().move_history(true).unwrap();
        assert!(view.save());
        assert_eq!(fs::read(&tile).unwrap(), before);
        assert!(fs::read_to_string(&path).unwrap().contains(DIRECTORY));
        let document = view.document.as_mut().unwrap();
        document.move_history(false).unwrap();
        document.change_text(format!("{text}// A separate scene edit.\n")).unwrap();
        assert!(view.save());
        assert!(!tile.exists() && !folder.join("15_0.tile").exists());
        let mut lent = view.lend(&path).unwrap();
        super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap();
        assert!(lent.text().contains(&format!("\"{DIRECTORY}\"")));
        assert!(!root.path().join("landscape/Valley-2").exists());
    }

    #[test]
    fn a_stroke_that_needs_more_than_128_tiles_is_refused_before_opening_edits() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(DIRECTORY);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("0_0.tile"), b"not a tile").unwrap();
        let (_view, scene, _) = open(root.path());
        let mut lent = Lent::from_file(&scene).unwrap();
        let asked: Shaping = serde_json::from_value(serde_json::json!({
            "do": "paint",
            "points": [
                [-1980, -1856], [1980, -1856], [1980, -1344], [-1980, -1344],
                [-1980, -832], [1980, -832], [1980, -320], [-1980, -320],
                [-1980, 192], [1980, 192]
            ],
            "radius": 25,
            "with": "Grass"
        })).unwrap();
        let why = super::super::shape(root.path(), &mut lent, &asked, &|| true).unwrap_err();
        assert!(why.starts_with("This stroke needs "), "{why}");
        assert!(why.ends_with("at most 128 tiles."), "{why}");
        assert_eq!(fs::read(path.join("0_0.tile")).unwrap(), b"not a tile");
        assert_eq!(lent.text(), SCENE);
    }

    #[test]
    fn the_agent_leaves_a_running_brush_alone_and_uses_its_finished_paint() {
        let root = tempfile::tempdir().unwrap();
        let (mut view, path, store) = open(root.path());
        let edits = Edits::open_shared(&store, DIRECTORY).unwrap();
        let mut lent = view.lend(&path).unwrap();
        super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap();

        let human = edits.hold_brush(&path).unwrap();
        assert_eq!(view.take_lent(lent).unwrap_err(), crate::engine::LANDSCAPE_PAINTING);
        let mut while_held = view.lend(&path).unwrap();
        let why = super::super::shape(root.path(), &mut while_held, &shoulder(), &|| true).unwrap_err();
        assert_eq!(why, crate::engine::LANDSCAPE_PAINTING);
        assert_eq!(edits.paint([958, 4]), Paint::default());
        edits.apply_from(&path, grass([958, 4]), None).unwrap();
        drop(human);

        let mut lent = view.lend(&path).unwrap();
        super::super::shape(root.path(), &mut lent, &shoulder(), &|| true).unwrap();
        apply(&mut view, lent);
        assert_eq!(edits.paint([958, 4]).grass, Some(82));
        assert_eq!(edits.paint([958, 4]).layers, Some([0, 255, 0]));
        undo_and_save(&mut view);
        assert_eq!(edits.paint([958, 4]).grass, Some(82));
        assert_eq!(edits.paint([958, 4]).layers, None);
    }

    #[test]
    fn an_agent_fills_the_tree_brush_radius_in_unloaded_tiles_and_can_undo_it() {
        let root = tempfile::tempdir().unwrap();
        let (mut view, path, _) = tree_scene(root.path());
        let mut lent = view.lend(&path).unwrap();
        let request = tree_brush("tree.gltf", [384.0, 80.0], 20.0);
        let said = super::super::shape(root.path(), &mut lent, &request, &|| true).unwrap();
        assert!(said.starts_with("Planted ") && said.contains(" in 2 tiles of Valley."), "{said}");
        let count: usize = said.split_whitespace().nth(1).unwrap().parse().unwrap();
        assert!(count > 20, "{said}");
        apply(&mut view, lent);
        let tiles = root.path().join(DIRECTORY);
        assert!(tiles.join("2_0.tile").exists() && tiles.join("3_0.tile").exists());
        undo_and_save(&mut view);
        assert!(!tiles.join("2_0.tile").exists() && !tiles.join("3_0.tile").exists());
    }

    #[test]
    fn clearing_an_unloaded_tree_uses_its_home_tile_across_the_edge_and_undo_restores_it() {
        let root = tempfile::tempdir().unwrap();
        let (mut view, path, _) = tree_scene(root.path());
        let doc = view.document.as_ref().unwrap();
        let mut look = Viewport3D::new(Library3D::new(root.path()), &path);
        look.read_now(doc);
        let stream = stream(&mut look, doc, &|| true).unwrap();
        let keys = (-3..=2).flat_map(|x| (-3..=2).map(move |z| Node { x, z, level: 0 })).collect();
        let ground = active_tiles(stream, keys, &|| true).unwrap();
        let tree = ground.plants_in(Vec2::ZERO, 480.0).into_iter().find(|plant| {
            let p = plant.transform.translation.xz();
            let at = (p / METRES).floor().as_ivec2();
            plant.id.layer == Layer::Tree && !plant.id.added && at.to_array() != [plant.id.x, plant.id.z]
                && at.x.abs() < 3 && at.y.abs() < 3
        }).expect("a stand put a tree across the line of its home tile");
        let point = tree.transform.translation.xz().to_array();
        let mut lent = view.lend(&path).unwrap();
        let said = super::super::shape(root.path(), &mut lent, &tree_brush("Clear Trees", point, 0.5), &|| true).unwrap();
        assert!(said.starts_with("Cleared "), "{said}");
        apply(&mut view, lent);
        let tile = root.path().join(DIRECTORY).join(format!("{}_{}.tile", tree.id.x, tree.id.z));
        assert!(tile.is_file(), "{said}");
        undo_and_save(&mut view);
        assert!(!tile.exists());
    }

    #[test]
    fn an_agent_can_clear_grass_and_undo_the_stroke() {
        let root = tempfile::tempdir().unwrap();
        let (mut view, path, store) = open(root.path());
        let edits = Edits::open_shared(&store, DIRECTORY).unwrap();
        edits.apply(grass([958, 4])).unwrap();
        edits.save().unwrap();
        let mut lent = view.lend(&path).unwrap();
        let asked = tree_brush("Clear Grass", [1916.0, 8.0], 3.0);
        let said = super::super::shape(root.path(), &mut lent, &asked, &|| true).unwrap();
        assert_eq!(said, "Cleared grass in 1 tile of Valley.");
        apply(&mut view, lent);
        assert_eq!(edits.paint([958, 4]).grass, Some(0));
        undo_and_save(&mut view);
        assert_eq!(edits.paint([958, 4]).grass, Some(82));
    }

    #[test]
    fn taking_a_full_agent_stroke_back_into_the_window_takes_under_16_ms() {
        use horizon::components3d::AssetPath;

        let root = tempfile::tempdir().unwrap();
        let (mut view, path, _) = open(root.path());
        let mut lent = view.lend(&path).unwrap();
        let before = lent.text().to_owned();
        let land = Landscape3D { edits: AssetPath::new(DIRECTORY), ..Landscape3D::default() };
        let places: Vec<_> = (0..1024).flat_map(|x| (0..512).map(move |z| Vec3::new((x * 2) as f32, 0.0, (z * 2) as f32))).collect();
        let brush = Stroke::for_agent(&mut lent.document, root.path(), (0, 0), &land, None, Target::Grass).unwrap();
        let stroke = brush.prepare(before, None, &places, 2.0, 1.0, false, &|| true).unwrap();
        assert_eq!(stroke.tiles(), MAX_PREPARED_TILES);
        stroke.attach(&mut lent.document, (0, 0), false).unwrap();
        lent.landscape = Some(stroke);
        let began = Instant::now();
        let save = view.take_lent(lent).unwrap().unwrap();
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        eprintln!("The window accepted {MAX_PREPARED_TILES} populated landscape tiles in {ms:.2} ms");
        if !cfg!(debug_assertions) {
            assert!(ms <= 16.0, "The window took {ms:.2} ms to take back the stroke.");
        }
        view.finish_saves().unwrap();
        save.recv().unwrap().unwrap();
    }
}
