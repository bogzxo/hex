//! Paint and vegetation strokes on the cells of a streamed landscape.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use glam::{Vec2, Vec3, Vec3Swizzles};
use horizon::components3d::{GroundPart3D, Landscape3D};
use horizon::content::{ContentStore, DiskSource};
use horizon::core::diagnostics::SlowRender;
use horizon::scene3d::streaming::{Streaming3D, edits::{Addition, CellKey, Edits, Layer, Paint, PlantId, Record, Stroke as Records}};

use super::document::{self, Document};

pub(super) const LANDSCAPE: &str = "Landscape3D";
const METRES: f32 = 128.0;
const STEP: f32 = 2.0;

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
    pub inverse: Records,
}

impl Change {
    pub fn bytes(&self) -> usize {
        self.inverse.0.iter().map(|record| std::mem::size_of::<Record>() + match record {
            Record::Add { plant: Some(plant), .. } => plant.model.len(),
            _ => 0,
        }).sum()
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
}

pub(super) fn new_path(root: &Path, doc: &Document) -> String {
    let file = doc.path.file_stem().and_then(|file| file.to_str()).unwrap_or("Scene");
    let file = file.strip_suffix(".scene").unwrap_or(file);
    let parent = doc.path.strip_prefix(root).ok().and_then(Path::parent).unwrap_or(Path::new(""));
    let first = Path::new("landscape").join(parent).join(file).to_string_lossy().replace('\\', "/");
    let available = |name: &str| !root.join(name).exists() && !doc.landscapes.contains_key(name);
    std::iter::once(first.clone()).chain((2..).map(|number| format!("{first}-{number}")))
        .find(|name| available(name)).expect("a landscape folder name")
}

impl Stroke {
    pub fn begin(doc: &mut Document, root: &Path, (entity, component): (usize, usize), land: &Landscape3D, stream: &Streaming3D, target: Target) -> Result<Self, String> {
        let is_new = land.edits.is_empty();
        let path = if is_new { new_path(root, doc) } else { land.edits.as_str().to_owned() };
        let edits = if let Some(old) = doc.landscapes.get(&path).or_else(|| (!is_new).then(|| stream.source.edits()).flatten()) {
            old.clone()
        } else {
            let store = ContentStore::new(Arc::new(DiskSource::with_root(root)));
            Edits::open_shared(&store, &path).map_err(|why| format!("Can't read landscape edits: {why}"))?
        };
        let model = if let Target::Trees(at) = target {
            stream.names.get(at).cloned().ok_or("This tree is no longer in the landscape biome")?
        } else {
            String::new()
        };
        if is_new {
            doc.preview_field(entity, Some(component), "edits", document::quoted(&path))?;
        }
        doc.landscapes.insert(path.clone(), edits.clone());
        Ok(Self { edits, path, inverses: Vec::new(), target, model, seed: land.seed, half: land.cells() / 2, seen: BTreeSet::new(), last_tree: None })
    }

    pub fn dab(&mut self, stream: &Streaming3D, places: &[Vec3], radius: f32, wanted: f32, strength: f32, erase: bool) -> Result<(), String> {
        let _time = SlowRender::scope("landscape brush", "paint stroke");
        let records = match self.target {
            Target::Trees(_) => self.trees(stream, places, radius, wanted, strength, erase),
            _ => self.paint(places, radius, wanted, strength, erase).map_err(|why| format!("Can't read the landscape cells: {why}"))?,
        };
        if !records.is_empty() {
            let inverse = self.edits.apply(Records(records)).map_err(|why| format!("Can't paint the landscape: {why}"))?;
            self.inverses.push(inverse);
        }
        Ok(())
    }

    fn paint(&self, places: &[Vec3], radius: f32, wanted: f32, strength: f32, erase: bool) -> std::io::Result<Vec<Record>> {
        let mut touched: BTreeMap<CellKey, f32> = BTreeMap::new();
        let radius = radius.max(STEP);
        let side = self.half * (METRES / STEP) as i32;
        for place in places {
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
        let before = self.edits.paint_values(&vertices)?;
        Ok(touched.into_iter().zip(before).filter_map(|((vertex, share), before)| {
            let value = mixed(before, self.target, wanted, share, erase);
            (value != before).then_some(Record::Paint { vertex, value })
        }).collect())
    }

    fn trees(&mut self, stream: &Streaming3D, places: &[Vec3], radius: f32, density: f32, strength: f32, erase: bool) -> Vec<Record> {
        let mut records = Vec::new();
        let spacing = STEP / density.max(0.01).sqrt();
        for place in places {
            if erase {
                for plant in stream.active.plants_in(place.xz(), radius * (0.5 + 0.5 * strength)) {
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
                && let Some((height, _)) = stream.active.surface(place.xz())
            {
                let cell = (place.xz() / METRES).floor().as_ivec2();
                if cell.to_array().iter().any(|axis| !(-self.half..self.half).contains(axis)) {
                    continue;
                }
                let local = ((place.xz() - cell.as_vec2() * METRES) / STEP).floor().as_uvec2();
                let number = u64::from(local.x + local.y * (METRES / STEP) as u32);
                let id = PlantId { layer: Layer::Tree, x: cell.x, z: cell.y, number, member: 0, added: true };
                if self.seen.insert(id) {
                    self.last_tree = Some(place.xz());
                    let position = [place.x, height, place.z];
                    let scale = 0.65 + 0.35 * strength;
                    records.push(Record::Add { id, plant: Some(Addition { model: self.model.clone(), position, yaw: number as f32, scale }) });
                }
            }
        }
        records
    }

    pub fn finish(self, doc: &mut Document, before: String, keep: bool) -> Result<(), String> {
        let inverse = Records(self.inverses.into_iter().rev().flat_map(|stroke| stroke.0).collect());
        if inverse.0.is_empty() {
            doc.cancel_edit(before);
        } else if keep {
            doc.finish_stroke(before, document::Stroke::Landscape(Arc::new(Change { path: self.path, inverse })));
        } else {
            self.edits.apply(inverse).map_err(|why| format!("Can't restore the landscape: {why}"))?;
            doc.cancel_edit(before);
        }
        Ok(())
    }
}

/// The surface that is visible in the streamed cells, independent of ordinary scene objects.
pub(super) fn touch(stream: &Streaming3D, (from, direction): (Vec3, Vec3), limit: f32) -> Option<Vec3> {
    let direction = direction.try_normalize()?;
    let signed = |distance| {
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
