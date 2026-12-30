//! The terrain tool uses the landscape brush with its own view of the requested tiles.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3, Vec3Swizzles};
use horizon::components3d::{GroundPart3D, Landscape3D};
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
    let half = land.cells() / 2;
    let places = places(spots, half, radius)?;
    let wanted = asked.with.as_deref().map(str::trim).filter(|name| !name.is_empty())
        .ok_or("Choose Base, Red Layer, Green Layer, Blue Layer, Grass or a tree model with the with field.")?;
    let amount = asked.amount.unwrap_or(1.0).min(1.0);
    let before = document.source.clone();
    let erase = wanted.eq_ignore_ascii_case("Clear Trees");
    let stroke = if let Some((_, target)) = BRUSHES.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)) {
        let brush = Stroke::for_agent(document, root, (index, component), &land, None, *target)?;
        if !goes_on() {
            return Err(CANCELLED.into());
        }
        brush.prepare(before, None, &places, radius, amount, false)?
    } else {
        let stream = stream(&mut view, document, goes_on)?;
        let model = tree_model(stream, wanted, erase)?;
        let brush = Stroke::for_agent(document, root, (index, component), &land, Some(stream), Target::Trees(model))?;
        let active = active_tiles(stream, &places, half, radius, erase, goes_on)?;
        brush.prepare(before, Some(&active), &places, radius, amount, erase)?
    };
    let tiles = stroke.tiles();
    stroke.attach(document, (index, component), land.edits.is_empty())?;
    lent.landscape = Some(stroke);
    let unit = if tiles == 1 { "tile" } else { "tiles" };
    let said = if erase {
        format!("Cleared trees in {tiles} {unit} of {name}.")
    } else {
        format!("Painted {wanted} on {tiles} {unit} of {name}.")
    };
    Ok(Some(said))
}

fn places(spots: &[Spot], half: i32, radius: f32) -> Result<Vec<Vec3>, String> {
    let edge = half as f32 * METRES;
    if let Some(outside) = spots.iter().find(|spot| spot.at.xz().abs().max_element() > edge) {
        return Err(format!("{} is beyond the edge of the landscape.", flat(outside.at)));
    }
    let mut places = vec![spots[0].at];
    let spacing = (radius * 0.25).max(0.5);
    for pair in spots.windows(2) {
        let [a, b] = [pair[0].at, pair[1].at];
        let steps = (a.xz().distance(b.xz()) / spacing).ceil().max(1.0) as usize;
        if places.len() + steps > 8192 {
            return Err("The brush line needs more than 8,192 samples. Paint it in shorter sections.".into());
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
    view.scene.world.resources.get::<Streaming3D>().ok_or_else(|| "The landscape biome couldn't be loaded.".into())
}

fn tree_model(stream: &Streaming3D, wanted: &str, erase: bool) -> Result<usize, String> {
    let mut names = stream.source.plant_groups().iter().flat_map(|group| group.members.iter())
        .filter_map(|member| Some((member.template, stream.names.get(member.template)?)));
    names.find(|(_, name)| erase || name.eq_ignore_ascii_case(wanted)
        || name.strip_prefix("landscape:").is_some_and(|name| name.eq_ignore_ascii_case(wanted)))
        .map(|(index, _)| index)
        .ok_or_else(|| if erase { "This biome has no trees to clear.".into() } else { format!("{wanted} isn't a brush or tree model in this landscape biome.") })
}

fn active_tiles(stream: &Streaming3D, places: &[Vec3], half: i32, radius: f32, erase: bool, goes_on: &dyn Fn() -> bool) -> Result<ActiveGround, String> {
    let mut keys = BTreeSet::new();
    // A generated tree can stand outside its home tile, so clearing needs its neighbours as well.
    let margin = if erase { radius + 32.0 } else { 0.0 };
    for place in places {
        let min = ((place.xz() - Vec2::splat(margin)) / METRES).floor().as_ivec2();
        let max = ((place.xz() + Vec2::splat(margin)) / METRES).floor().as_ivec2();
        for z in min.y.max(-half)..=max.y.min(half - 1) {
            for x in min.x.max(-half)..=max.x.min(half - 1) {
                keys.insert(Node { x, z, level: 0 });
            }
        }
    }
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
    use std::{fs, path::PathBuf, sync::Arc};

    use horizon::content::{ContentStore, DiskSource};
    use horizon::scene3d::streaming::edits::{Edits, Paint, Record, Stroke as Records};

    use crate::engine::EngineWorkspaceView;
    use crate::engine::saves::CHANGED_MEANWHILE;

    use super::*;

    const DIRECTORY: &str = "landscape/Valley";
    const SCENE: &str = "scene 3d\nentity Valley { Landscape3D land { size: 4096, edits: \"landscape/Valley\" } }\n";

    fn open(root: &Path) -> (EngineWorkspaceView, PathBuf, ContentStore) {
        let path = root.join("Valley.scene.hor");
        fs::write(&path, SCENE).unwrap();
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

    fn grass(vertex: [i32; 2]) -> Records {
        Records(vec![Record::Paint { vertex, value: Paint { grass: Some(82), ..Paint::default() } }])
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
        view.take_lent(lent).unwrap();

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
}
