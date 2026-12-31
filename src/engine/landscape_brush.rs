//! Paint and vegetation strokes on the cells of a streamed landscape.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use glam::{Vec2, Vec3, Vec3Swizzles};
use horizon::components3d::{GroundPart3D, Landscape3D};
use horizon::content::{ContentStore, DiskSource};
use horizon::core::diagnostics::SlowRender;
use horizon::scene3d::streaming::{Streaming3D, edits::{Addition, BrushLease, CellKey, Edits, Layer, Paint, PlantId, PreparedStroke, Record, Stroke as Records, TileHistory}, ground::ActiveGround};

use super::document::{self, Document};

pub(super) const LANDSCAPE: &str = "Landscape3D";
pub(super) const METRES: f32 = 128.0;
const STEP: f32 = 2.0;
const MAX_PLANTED_TREES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Layer(GroundPart3D),
    Grass,
    Trees(usize),
}

/// The inverse records of a stroke. Applying them yields the next inverse for Redo.
#[derive(Clone)]
pub(super) struct Change {
    pub path: String,
    pub inverse: Inverse,
    pub revision: u64,
}

#[derive(Clone)]
pub(super) enum Inverse {
    Records(Records),
    Tiles(TileHistory),
}

impl Inverse {
    pub fn apply(&self, edits: &Edits, owner: &Path, revision: u64) -> std::io::Result<(Self, u64)> {
        match self {
            Self::Records(records) => edits.apply_from(owner, records.clone(), Some(revision))
                .map(|(inverse, revision)| (Self::Records(inverse), revision)),
            Self::Tiles(tiles) => edits.apply_tile_history(owner, tiles.clone(), revision)
                .map(|(inverse, revision)| (Self::Tiles(inverse), revision)),
        }
    }
}

pub(super) struct RecoveryCopy {
    folder: std::path::PathBuf,
    revision: u64,
    edits: Edits,
}

impl RecoveryCopy {
    pub fn of(edits: &Edits, revision: u64) -> Option<Self> {
        Some(Self { folder: edits.disk_directory()?, revision, edits: edits.clone() })
    }
}

impl super::beside::Beside for RecoveryCopy {
    type What = horizon::scene3d::streaming::edits::LandscapeBackup;
    const COPIES: &str = ".hex/landscape";
    const NOTE: &str = "// landscape painted and not saved: ";
    const ENDING: &str = ".tiles";

    fn file(&self) -> &Path { &self.folder }
    fn state(&self) -> u64 { self.revision }
    fn what(&self) -> Self::What { self.edits.backup() }
    fn write(_: &Path, _: &Self::What) -> std::io::Result<()> { Err(std::io::ErrorKind::Unsupported.into()) }
    fn write_copy(copy: &Path, what: &Self::What) -> std::io::Result<()> { what.write(copy) }
    fn remove_copy(copy: &Path) -> std::io::Result<()> { std::fs::remove_dir_all(copy) }
}

impl Change {
    pub fn bytes(&self) -> usize {
        match &self.inverse {
            Inverse::Records(records) => records.0.iter().map(|record| std::mem::size_of::<Record>() + match record {
                Record::Add { plant: Some(plant), .. } => plant.model.len(),
                _ => 0,
            }).sum(),
            Inverse::Tiles(tiles) => tiles.bytes(),
        }
    }
}

pub(super) struct Stroke {
    edits: Edits,
    path: String,
    inverses: Vec<Records>,
    target: Target,
    model: String,
    seed: u32,
    half: i32,
    seen: BTreeSet<PlantId>,
    last_tree: Option<Vec2>,
    owner: std::path::PathBuf,
    _holding: Option<BrushLease>,
    revision: u64,
}

/// A stroke prepared off the editor thread. Its edits are committed only after the scene is accepted back.
pub(super) struct Prepared {
    edits: Edits,
    path: String,
    before: String,
    stroke: PreparedStroke,
}

impl Prepared {
    pub fn tiles(&self) -> usize {
        self.stroke.tile_count()
    }

    pub fn records(&self) -> usize {
        self.stroke.record_count()
    }

    pub fn attach(&self, document: &mut Document, part: (usize, usize), is_new: bool) -> Result<(), String> {
        attach(document, part, is_new, &self.path, &self.edits)
    }

    pub fn apply(self, document: &mut Document) -> Result<(), String> {
        let (inverse, revision) = self.stroke.apply().map_err(preparation_error)?;
        document.finish_stroke(self.before, document::Stroke::Landscape(Arc::new(Change { path: self.path, inverse: Inverse::Tiles(inverse), revision })));
        Ok(())
    }
}

fn preparation_error(why: std::io::Error) -> String {
    match why.kind() {
        std::io::ErrorKind::WouldBlock => super::saves::CHANGED_MEANWHILE.into(),
        std::io::ErrorKind::ResourceBusy => super::saves::LANDSCAPE_PAINTING.into(),
        std::io::ErrorKind::Interrupted => "Stopped. Nothing was changed.".into(),
        _ => format!("Can't paint the landscape: {why}"),
    }
}

fn attach(document: &mut Document, (entity, component): (usize, usize), is_new: bool, path: &str, edits: &Edits) -> Result<(), String> {
    if is_new {
        document.preview_field(entity, Some(component), "edits", document::quoted(path))?;
    }
    document.landscapes.insert(path.to_owned(), edits.clone());
    Ok(())
}

pub(super) fn new_path(root: &Path, doc: &Document) -> String {
    let file = doc.path.file_stem().and_then(|file| file.to_str()).unwrap_or("Scene");
    let file = file.strip_suffix(".scene").unwrap_or(file);
    let parent = doc.path.strip_prefix(root).ok().and_then(Path::parent).unwrap_or(Path::new(""));
    let first = Path::new("landscape").join(parent).join(file).to_string_lossy().replace('\\', "/");
    let available = |name: &str| doc.undid_landscape_field(name)
        || !root.join(name).exists() && !doc.landscapes.contains_key(name);
    std::iter::once(first.clone()).chain((2..).map(|number| format!("{first}-{number}")))
        .find(|name| available(name)).expect("a landscape folder name")
}

impl Stroke {
    pub fn begin(doc: &mut Document, root: &Path, part: (usize, usize), land: &Landscape3D, stream: &Streaming3D, target: Target) -> Result<Self, String> {
        Self::start(doc, root, part, land, Some(stream), target, true)
    }

    pub fn for_agent(doc: &mut Document, root: &Path, part: (usize, usize), land: &Landscape3D, stream: Option<&Streaming3D>, target: Target) -> Result<Self, String> {
        Self::start(doc, root, part, land, stream, target, false)
    }

    fn start(doc: &mut Document, root: &Path, part: (usize, usize), land: &Landscape3D, stream: Option<&Streaming3D>, target: Target, paint_now: bool) -> Result<Self, String> {
        let is_new = land.edits.is_empty();
        let path = if is_new { new_path(root, doc) } else { land.edits.as_str().to_owned() };
        let edits = if let Some(old) = doc.landscapes.get(&path).or_else(|| stream.filter(|_| !is_new).and_then(|stream| stream.source.edits())) {
            old.clone()
        } else {
            let store = ContentStore::new(Arc::new(DiskSource::with_root(root)));
            Edits::open_shared(&store, &path).map_err(|why| format!("Can't read landscape edits: {why}"))?
        };
        let model = if let Target::Trees(at) = target {
            stream.and_then(|stream| stream.names.get(at)).cloned().ok_or("This tree is no longer in the landscape biome")?
        } else {
            String::new()
        };
        let owner = doc.path.clone();
        let (holding, revision) = if paint_now {
            (Some(edits.hold_brush(&owner).map_err(|why| why.to_string())?), 0)
        } else {
            (None, edits.revision_for(&owner).map_err(preparation_error)?)
        };
        if paint_now {
            attach(doc, part, is_new, &path, &edits)?;
        }
        Ok(Self {
            edits, path, inverses: Vec::new(), target, model, seed: land.seed, half: land.cells() / 2, seen: BTreeSet::new(), last_tree: None,
            owner, _holding: holding, revision,
        })
    }

    pub fn dab(&mut self, stream: &Streaming3D, places: &[Vec3], radius: f32, wanted: f32, strength: f32, erase: bool) -> Result<(), String> {
        let _time = SlowRender::scope("landscape brush", "paint stroke");
        let records = self.records(Some(&stream.active), places, radius, wanted, strength, erase, &|| true)?;
        if !records.0.is_empty() {
            let (inverse, revision) = self.edits.apply_from(&self.owner, records, None).map_err(|why| format!("Can't paint the landscape: {why}"))?;
            self.inverses.push(inverse);
            self.revision = revision;
        }
        Ok(())
    }

    pub fn prepare(mut self, before: String, active: Option<&ActiveGround>, places: &[Vec3], radius: f32, wanted: f32, erase: bool, goes_on: &dyn Fn() -> bool) -> Result<Prepared, String> {
        let trees = matches!(self.target, Target::Trees(_));
        let records = if trees && !erase {
            Records(self.plant_area(active.ok_or("The landscape trees couldn't be read.")?, places, radius, wanted, goes_on)?)
        } else {
            self.records(active, places, radius, wanted, 1.0, erase, goes_on)?
        };
        let stroke = self.edits.prepare_at_revision(&self.owner, records, self.revision, goes_on).map_err(preparation_error)?;
        if stroke.tile_count() == 0 {
            return Err(match (trees, erase) {
                (true, true) => "There are no trees to clear at these points.",
                (true, false) => "No trees could be planted at these points.",
                _ => "The landscape already has that paint at these points.",
            }.into());
        }
        Ok(Prepared { edits: self.edits, path: self.path, before, stroke })
    }

    fn records(&mut self, active: Option<&ActiveGround>, places: &[Vec3], radius: f32, wanted: f32, strength: f32, erase: bool, goes_on: &dyn Fn() -> bool) -> Result<Records, String> {
        let records = match self.target {
            Target::Trees(_) => self.trees(active.ok_or("The landscape trees couldn't be read.")?, places, radius, wanted, strength, erase, goes_on)?,
            _ => self.paint(places, radius, wanted, strength, erase, goes_on).map_err(preparation_error)?,
        };
        Ok(Records(records))
    }

    fn paint(&self, places: &[Vec3], radius: f32, wanted: f32, strength: f32, erase: bool, goes_on: &dyn Fn() -> bool) -> std::io::Result<Vec<Record>> {
        let mut touched: BTreeMap<CellKey, f32> = BTreeMap::new();
        let radius = radius.max(STEP);
        let side = self.half * (METRES / STEP) as i32;
        for place in places {
            if !goes_on() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let middle = place.xz() / STEP;
            let r = radius / STEP;
            let min = (middle - Vec2::splat(r)).floor().as_ivec2();
            let max = (middle + Vec2::splat(r)).ceil().as_ivec2();
            for z in min.y.max(-side)..=max.y.min(side) {
                for x in min.x.max(-side)..=max.x.min(side) {
                    let weight = (1.0 - middle.distance(Vec2::new(x as f32, z as f32)) / r).max(0.0) * strength;
                    if weight > 0.0 {
                        let old = touched.entry([x, z]).or_default();
                        *old = old.max(weight);
                    }
                }
            }
        }
        let vertices: Vec<_> = touched.keys().copied().collect();
        let before = self.edits.paint_values_until(&vertices, goes_on)?;
        let mut records = Vec::new();
        for (at, ((vertex, share), before)) in touched.into_iter().zip(before).enumerate() {
            if at % 1024 == 0 && !goes_on() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let value = mixed(before, self.target, wanted, share, erase);
            if value != before {
                records.push(Record::Paint { vertex, value });
            }
        }
        Ok(records)
    }

    fn trees(&mut self, active: &ActiveGround, places: &[Vec3], radius: f32, density: f32, strength: f32, erase: bool, goes_on: &dyn Fn() -> bool) -> Result<Vec<Record>, String> {
        let mut records = Vec::new();
        let spacing = STEP / density.max(0.01).sqrt();
        for place in places {
            if !goes_on() {
                return Err("Stopped. Nothing was changed.".into());
            }
            if erase {
                for plant in active.plants_in(place.xz(), radius * (0.5 + 0.5 * strength)) {
                    let id = plant.id;
                    if id.layer != Layer::Tree || !self.seen.insert(id) {
                        continue;
                    }
                    records.push(if id.added {
                        Record::Add { id, plant: None }
                    } else {
                        Record::Remove { id, seed: self.seed, original: Some(plant.transform.translation.to_array()) }
                    });
                }
            } else if density > 0.0
                && self.last_tree.is_none_or(|last| last.distance(place.xz()) >= spacing)
                && let Some(tree) = self.plant(active, place.xz(), strength)
            {
                self.last_tree = Some(place.xz());
                records.push(tree);
            }
        }
        Ok(records)
    }

    fn plant(&mut self, active: &ActiveGround, place: Vec2, strength: f32) -> Option<Record> {
        let cell = (place / METRES).floor().as_ivec2();
        if cell.to_array().iter().any(|axis| !(-self.half..self.half).contains(axis)) {
            return None;
        }
        let local = ((place - cell.as_vec2() * METRES) / STEP).floor().as_uvec2();
        let number = u64::from(local.x + local.y * (METRES / STEP) as u32);
        let id = PlantId { layer: Layer::Tree, x: cell.x, z: cell.y, number, member: 0, added: true };
        let (height, _) = active.surface(place)?;
        self.seen.insert(id).then(|| Record::Add {
            id,
            plant: Some(Addition { model: self.model.clone(), position: [place.x, height, place.y], yaw: number as f32, scale: 0.65 + 0.35 * strength }),
        })
    }

    /// Fills a footprint for a tool call. A person makes the same placements by moving the brush.
    fn plant_area(&mut self, active: &ActiveGround, places: &[Vec3], radius: f32, density: f32, goes_on: &dyn Fn() -> bool) -> Result<Vec<Record>, String> {
        let mut records = Vec::new();
        let mut visited = BTreeSet::new();
        for place in places {
            if !goes_on() {
                return Err("Stopped. Nothing was changed.".into());
            }
            let center = place.xz();
            let min = ((center - Vec2::splat(radius)) / STEP).floor().as_ivec2();
            let max = ((center + Vec2::splat(radius)) / STEP).floor().as_ivec2();
            for z in min.y..=max.y {
                for x in min.x..=max.x {
                    let spread = tree_spread([x, z], self.seed);
                    let at = (Vec2::new(x as f32, z as f32) + Vec2::new(spread[0], spread[1])) * STEP;
                    if spread[2] <= density && at.distance_squared(center) < radius * radius
                        && visited.insert([x, z]) && let Some(tree) = self.plant(active, at, 1.0)
                    {
                        records.push(tree);
                        if records.len() > MAX_PLANTED_TREES {
                            return Err(format!("One stroke can plant at most {MAX_PLANTED_TREES} trees. Reduce the amount or paint in shorter sections."));
                        }
                    }
                }
            }
        }
        Ok(records)
    }

    pub fn finish(self, doc: &mut Document, before: String, keep: bool) -> Result<(), String> {
        let inverse = Records(self.inverses.into_iter().rev().flat_map(|stroke| stroke.0).collect());
        if inverse.0.is_empty() {
            doc.cancel_edit(before);
        } else if keep {
            doc.finish_stroke(before, document::Stroke::Landscape(Arc::new(Change { path: self.path, inverse: Inverse::Records(inverse), revision: self.revision })));
        } else {
            self.edits.apply_from(&self.owner, inverse, None).map_err(|why| format!("Can't restore the landscape: {why}"))?;
            doc.cancel_edit(before);
        }
        Ok(())
    }
}

fn tree_spread([x, z]: CellKey, seed: u32) -> [f32; 3] {
    let mut bits = (x as u32).wrapping_mul(0x045d_9f3b) ^ (z as u32).rotate_left(17) ^ seed;
    bits = (bits ^ (bits >> 16)).wrapping_mul(0x045d_9f3b);
    bits = (bits ^ (bits >> 16)).wrapping_mul(0x045d_9f3b);
    [0, 8, 16].map(|shift| (((bits.rotate_left(7) >> shift) & 255) as f32 + 0.5) / 256.0)
}

/// The surface that is visible in the streamed cells, independent of ordinary scene objects.
pub(super) fn touch(stream: &Streaming3D, (from, direction): (Vec3, Vec3), limit: f32) -> Option<Vec3> {
    let direction = direction.try_normalize()?;
    let signed = |distance: f32| {
        let p = from + direction * distance;
        stream.active.surface(p.xz()).map(|(height, _)| p.y - height)
    };
    let mut above = signed(0.0).is_some_and(|height| height >= 0.0);
    let mut low = 0.0;
    while low < limit {
        let high = (low + STEP).min(limit);
        let height = signed(high);
        if above && height.is_some_and(|height| height <= 0.0) {
            let mut high = high;
            for _ in 0..10 {
                let middle = (low + high) * 0.5;
                if signed(middle).is_some_and(|height| height >= 0.0) {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            return Some(from + direction * high);
        }
        above = height.is_some_and(|height| height >= 0.0);
        low = high;
    }
    None
}

fn mixed(mut current: Paint, target: Target, wanted: f32, share: f32, erase: bool) -> Paint {
    let desired = if erase { 0 } else { (wanted * 255.0).round() as u8 };
    let toward = |old, new| (f32::from(old) + (f32::from(new) - f32::from(old)) * share).round() as u8;
    match target {
        Target::Layer(layer) => {
            let mix = toward(current.layers.map_or(0, |_| current.layer_mix), 255);
            if mix == 0 {
                return current;
            }
            current.layer_mix = mix;
            let mut left = mix;
            let old = current.layers.unwrap_or([0; 3]);
            current.layers = Some([GroundPart3D::Red, GroundPart3D::Green, GroundPart3D::Blue].map(|part| {
                let value = toward(old[part as usize - 1], if part == layer { desired } else { 0 }).min(left);
                left -= value;
                value
            }));
        }
        Target::Grass => {
            let mix = toward(current.grass.map_or(0, |_| current.grass_mix), 255);
            if mix > 0 {
                current.grass_mix = mix;
                current.grass = Some(toward(current.grass.unwrap_or(0), desired).min(mix));
            }
        }
        Target::Trees(_) => {}
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon::components3d::AssetPath;
    use horizon::scene3d::streaming::{Cell, CellSource, Detail, Node};

    struct TestCells;

    impl CellSource for TestCells {
        fn roots(&self) -> Vec<Node> { vec![] }
        fn count(&self) -> u64 { 0 }
        fn load(&self, _: Node, _: Detail) -> Cell { Cell::default() }
    }

    #[test]
    fn a_faint_stroke_preserves_procedural_grass_and_layers_at_the_rim() {
        let natural = [93, 141, 12, 190];
        let grass = mixed(Paint::default(), Target::Grass, 0.0, 0.01, true);
        let layers = mixed(grass, Target::Layer(GroundPart3D::Red), 1.0, 0.01, false);
        assert!(layers.on(natural).into_iter().zip(natural).all(|(painted, original)| painted.abs_diff(original) <= 3));
        let all = mixed(layers, Target::Layer(GroundPart3D::Red), 1.0, 1.0, false);
        assert_eq!(&all.on(natural)[..3], &[255, 0, 0]);
    }

    #[test]
    fn painting_and_saving_twice_keeps_both_strokes_in_one_tile() {
        use super::super::EngineWorkspaceView;

        for existing in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let file = root.path().join("Country.scene.hor");
            let directory = "landscape/Country";
            let store = ContentStore::new(Arc::new(DiskSource::with_root(root.path())));
            let field = if existing { format!("edits: \"{directory}\"") } else { String::new() };
            std::fs::write(&file, format!("scene 3d\nentity Country {{ Landscape3D land {{ {field} }} }}\n")).unwrap();
            if existing {
                let stored = Edits::open(&store, directory).unwrap();
                stored.apply(Records(vec![Record::Paint { vertex: [16, 4], value: Paint { grass: Some(10), ..Paint::default() } }])).unwrap();
                stored.save().unwrap();
            }

            let stream = Streaming3D { active: Default::default(), names: vec![], source: Arc::new(TestCells) };
            let mut view = EngineWorkspaceView::new();
            view.set_workspace_data(Some(root.path().to_path_buf()), None);
            view.load(file.clone());
            for (x, part) in [(8., GroundPart3D::Red), (16., GroundPart3D::Green)] {
                let doc = view.document.as_mut().unwrap();
                let before = doc.source.clone();
                let edits = if before.contains(directory) { directory } else { "" };
                let land = Landscape3D { edits: AssetPath::new(edits), ..Landscape3D::default() };
                let mut brush = Stroke::begin(doc, root.path(), (0, 0), &land, &stream, Target::Layer(part)).unwrap();
                brush.dab(&stream, &[Vec3::new(x, 0.0, 8.0)], 4.0, 1.0, 1.0, false).unwrap();
                brush.finish(doc, before, true).unwrap();
                assert!(view.save());
            }
            assert!(!view.document.as_ref().unwrap().dirty());
            drop(view);

            let fresh = Document::load(&file).unwrap();
            assert!(fresh.source.contains(directory));
            let loaded = Edits::open(&store, directory).unwrap();
            assert_eq!(loaded.paint([4, 4]).layers, Some([255, 0, 0]));
            assert_eq!(loaded.paint([8, 4]).layers, Some([0, 255, 0]));
            assert_eq!(loaded.paint([16, 4]).grass, existing.then_some(10));
        }
    }

    #[test]
    fn reloading_or_closing_without_saving_drops_the_live_strokes() {
        use super::super::EngineWorkspaceView;

        for close in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let file = root.path().join("Country.scene.hor");
            let directory = "landscape/Country";
            let text = "scene 3d\nentity Country { Landscape3D land { edits: \"landscape/Country\" } }\n";
            std::fs::write(&file, text).unwrap();
            let store = ContentStore::new(Arc::new(DiskSource::with_root(root.path())));
            let live = Edits::open_shared(&store, directory).unwrap();
            let value = Paint { grass: Some(10), ..Paint::default() };
            live.apply(Records(vec![Record::Paint { vertex: [4, 4], value }])).unwrap();
            let files = live.save().unwrap();
            let original = std::fs::read(&files[0]).unwrap();

            let mut view = EngineWorkspaceView::new();
            view.set_workspace_data(Some(root.path().to_path_buf()), None);
            view.load(file.clone());
            let doc = view.document.as_mut().unwrap();
            let stream = Streaming3D { active: Default::default(), names: vec![], source: Arc::new(TestCells) };
            let land = Landscape3D { edits: AssetPath::new(directory), ..Landscape3D::default() };
            let mut brush = Stroke::begin(doc, root.path(), (0, 0), &land, &stream, Target::Grass).unwrap();
            brush.dab(&stream, &[Vec3::new(8., 0., 8.)], 4., 1., 1., false).unwrap();
            brush.finish(doc, text.into(), true).unwrap();
            assert_eq!(live.paint([4, 4]).grass, Some(255));

            if close {
                view.close_now(&file, false);
                view.load(file);
            } else {
                assert!(view.take_other(&file));
            }
            let reopened = Edits::open_shared(&store, directory).unwrap();
            assert_eq!(reopened.paint([4, 4]), value, "discard must replace the values even while the old viewport holds the store");
            assert!(!view.document.as_ref().unwrap().dirty());
            assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        }
    }

    #[test]
    fn a_shared_folder_keeps_one_owner_and_protects_another_scenes_paint_from_undo() {
        use super::super::EngineWorkspaceView;

        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("A.scene.hor");
        let b = root.path().join("B.scene.hor");
        let directory = "landscape/Common";
        let text = "scene 3d\nentity Country { Landscape3D land { edits: \"landscape/Common\" } }\n";
        std::fs::write(&a, text).unwrap();
        std::fs::write(&b, text).unwrap();
        let store = ContentStore::new(Arc::new(DiskSource::with_root(root.path())));
        let shared = Edits::open_shared(&store, directory).unwrap();
        let stream = Streaming3D { active: Default::default(), names: vec![], source: Arc::new(TestCells) };
        let land = Landscape3D { edits: AssetPath::new(directory), ..Landscape3D::default() };
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.path().to_path_buf()), None);
        let paint = |view: &mut EngineWorkspaceView, place: f32, part| {
            let doc = view.document.as_mut().unwrap();
            let mut brush = Stroke::begin(doc, root.path(), (0, 0), &land, &stream, Target::Layer(part))?;
            brush.dab(&stream, &[Vec3::new(place, 0., 8.)], 4., 1., 1., false)?;
            brush.finish(doc, text.into(), true)
        };

        view.load(a.clone());
        paint(&mut view, 8., GroundPart3D::Red).unwrap();
        paint(&mut view, 136., GroundPart3D::Red).unwrap();
        view.load(b.clone());
        assert_eq!(shared.paint([4, 4]).layers, Some([255, 0, 0]));
        assert!(paint(&mut view, 8., GroundPart3D::Green).unwrap_err().contains("A.scene.hor"));
        view.save_landscape_owner(&a);
        view.finish_saves().unwrap();
        assert!(shared.owner().is_none());

        paint(&mut view, 8., GroundPart3D::Green).unwrap();
        assert!(view.save());
        view.load(a);
        let doc = view.document.as_mut().unwrap();
        doc.move_history(false).unwrap();
        assert_eq!(shared.paint([68, 4]), Paint::default());
        assert!(doc.move_history(false).unwrap_err().contains("Another scene"));
        assert_eq!(shared.paint([4, 4]).layers, Some([0, 255, 0]));
        assert_eq!(doc.steps(), [true, true]);
    }

    #[test]
    fn renaming_the_scene_keeps_its_landscape_strokes() {
        use super::super::{EngineWorkspaceView, moved::Names};

        let root = tempfile::tempdir().unwrap();
        let before = root.path().join("Country.scene.hor");
        let after = root.path().join("Valley.scene.hor");
        let directory = "landscape/Country";
        let text = "scene 3d\nentity Country { Landscape3D land { edits: \"landscape/Country\" } }\n";
        std::fs::write(root.path().join("project.hor"), "project {}\n").unwrap();
        std::fs::write(&before, text).unwrap();
        let store = ContentStore::new(Arc::new(DiskSource::with_root(root.path())));
        let stream = Streaming3D { active: Default::default(), names: vec![], source: Arc::new(TestCells) };
        let land = Landscape3D { edits: AssetPath::new(directory), ..Landscape3D::default() };
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.path().to_path_buf()), None);
        view.load(before.clone());
        let paint = |view: &mut EngineWorkspaceView, x| {
            let doc = view.document.as_mut().unwrap();
            let mut brush = Stroke::begin(doc, root.path(), (0, 0), &land, &stream, Target::Grass).unwrap();
            brush.dab(&stream, &[Vec3::new(x, 0., 8.)], 4., 1., 1., false).unwrap();
            brush.finish(doc, text.into(), true).unwrap();
        };
        paint(&mut view, 8.);
        paint(&mut view, 16.);

        std::fs::rename(&before, &after).unwrap();
        view.take_names(&Names::new(root.path(), &[(before, after.clone())]).unwrap());
        {
            let doc = view.document.as_ref().unwrap();
            assert_eq!(doc.path, after);
            assert_eq!(doc.source, text);
            assert!(doc.dirty());
            assert_eq!(doc.landscape_copies().len(), 1);
        }
        paint(&mut view, 136.);
        let doc = view.document.as_mut().unwrap();
        for _ in 0..3 {
            doc.move_history(false).unwrap();
        }
        doc.move_history(true).unwrap();
        assert!(view.save());
        assert!(!view.document.as_ref().unwrap().dirty());
        let saved = Edits::open(&store, directory).unwrap();
        assert_eq!(saved.paint([4, 4]).grass, Some(255));
        assert_eq!(saved.paint([8, 4]), Paint::default());
        assert_eq!(saved.paint([68, 4]), Paint::default());
    }

    #[test]
    fn a_recovered_stroke_keeps_the_scene_as_the_owner() {
        use super::super::EngineWorkspaceView;

        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("Country.scene.hor");
        let directory = "landscape/Country";
        let text = "scene 3d\nentity Country { Landscape3D land { edits: \"landscape/Country\" } }\n";
        std::fs::write(&file, text).unwrap();
        let stream = Streaming3D { active: Default::default(), names: vec![], source: Arc::new(TestCells) };
        let land = Landscape3D { edits: AssetPath::new(directory), ..Landscape3D::default() };
        let opened = || {
            let mut view = EngineWorkspaceView::new();
            view.set_workspace_data(Some(root.path().to_path_buf()), None);
            view.load(file.clone());
            view
        };
        let mut first = opened();
        let doc = first.document.as_mut().unwrap();
        let mut brush = Stroke::begin(doc, root.path(), (0, 0), &land, &stream, Target::Grass).unwrap();
        brush.dab(&stream, &[Vec3::new(8., 0., 8.)], 4., 1., 1., false).unwrap();
        brush.finish(doc, text.into(), true).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while first.copy_strokes() {
            assert!(std::time::Instant::now() < end, "the backup worker must finish");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (_, _, recovered) = first.unsaved_texts().next().unwrap();
        let recovered = recovered.into_owned();
        drop(first);

        let mut second = opened();
        assert!(second.take_back(&file, &recovered).unwrap());
        let doc = second.document.as_ref().unwrap();
        let edits = &doc.landscapes[directory];
        assert_eq!(edits.owner().as_deref(), Some(file.as_path()));
        assert_eq!(edits.paint([4, 4]).grass, Some(255));
        assert!(edits.hold_brush(&root.path().join("Elsewhere.scene.hor")).is_err());
        assert!(doc.dirty());
    }

    #[test]
    fn a_landscape_stroke_is_one_undo_step_and_saves_its_own_cells() {
        let root = tempfile::tempdir().unwrap();
        let text = "scene 3d\nentity Country { Landscape3D ground {} }\n";
        let mut doc = Document::parse(root.path().join("Country.scene.hor"), text.into()).unwrap();
        let stream = Streaming3D { active: Default::default(), names: vec![], source: Arc::new(TestCells) };
        let land = Landscape3D::default();
        let mut stroke = Stroke::begin(&mut doc, root.path(), (0, 0), &land, &stream, Target::Layer(GroundPart3D::Red)).unwrap();
        stroke.dab(&stream, &[Vec3::new(-1920.0, 0.0, 1920.0)], 6.0, 1.0, 1.0, false).unwrap();
        stroke.dab(&stream, &[Vec3::new(1920.0, 0.0, -1920.0)], 6.0, 1.0, 1.0, false).unwrap();
        stroke.finish(&mut doc, text.into(), true).unwrap();
        let path = "landscape/Country";
        let edits = doc.landscapes[path].clone();
        assert!(doc.source.contains(&document::quoted(path)));
        assert_eq!(edits.paint([-960, 960]).layers, Some([255, 0, 0]));
        assert_eq!(edits.paint([960, -960]).layers, Some([255, 0, 0]));
        assert_eq!(doc.steps(), [true, false]);
        doc.undo();
        assert_eq!(doc.source, text);
        assert_eq!(edits.paint([-960, 960]), Paint::default());
        assert_eq!(edits.paint([960, -960]), Paint::default());
        doc.redo();
        assert_eq!(edits.paint([960, -960]).layers, Some([255, 0, 0]));

        let land = Landscape3D { edits: AssetPath::new(path), ..land };
        let before = doc.source.clone();
        let mut grass = Stroke::begin(&mut doc, root.path(), (0, 0), &land, &stream, Target::Grass).unwrap();
        grass.dab(&stream, &[Vec3::new(-1920.0, 0.0, -1920.0)], 4.0, 0.5, 1.0, false).unwrap();
        grass.finish(&mut doc, before, true).unwrap();
        assert_eq!(edits.paint([-960, -960]).grass, Some(128));
        assert!(doc.dirty());
        assert!(!root.path().join(path).exists());
        let files = edits.save().unwrap();
        assert!(files.len() >= 3 && files.iter().all(|file| file.extension().is_some_and(|ext| ext == "tile")));
        let store = ContentStore::new(Arc::new(DiskSource::with_root(root.path())));
        let loaded = Edits::open(&store, path).unwrap();
        assert_eq!(loaded.paint([-960, -960]).grass, Some(128));
    }
}
