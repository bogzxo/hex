//! The panel of a path: whether it is a road, and whether a fence goes along it. It is there while the path is chosen. Each press is a
//! step of undo, and so is a slider from the press to the release.

use std::path::PathBuf;

use horizon::components3d::{PathMesh3D, PathSide3D, Road3D, TerrainHeights3D};
use horizon_ui::look::parts;

use super::super::document::{Document, Write, stem_of};
use super::super::ways::{self, FENCE, Paves, ROAD};
use super::super::{Category, EngineWorkspaceView, path3d, pipeline};
use super::Viewport3D;
use super::scattering::Offers;
use super::tool_panel::{Line, Part, Tracks, grown, share_of, stepped};

/// Metres.
const WIDTH: (f32, f32) = (0.5, 40.0);
const SHOULDER: f32 = 10.0;
const SIDES: [&str; 4] = ["Center", "Left", "Right", "Both"];

const WIDE: u8 = 40;
const PAVED: u8 = 41;
const AWAY: u8 = 42;
pub(super) const LAYER: u8 = 43;
const SHAPES: u8 = 44;
const FENCED: u8 = 45;
pub(super) const MODEL: u8 = 46;
const SIDE: u8 = 47;
/// What the list of layers has for a road that isn't painted.
const UNPAINTED: &str = "None";

pub(super) struct Wayside {
    /// The names that lead to the path.
    of: Vec<String>,
    /// The revision of the text and the version of the heights that all of this was read from.
    seen: (u64, u64),
    width: f32,
    road: Option<Road3D>,
    fence: Option<PathMesh3D>,
    has_terrain: bool,
    layers: Vec<String>,
    waters: Vec<String>,
    /// The text before a slider was taken.
    before: Option<String>,
    pub tracks: Tracks,
}

fn metres(value: f32) -> String {
    format!("{}", (value * 100.0).round() / 100.0)
}

impl Wayside {
    pub fn lines(&self) -> Vec<Line> {
        let said = format!("Width  {} m", metres(self.width));
        let mut lines = vec![Line::Title("Path"), Line::Slide(WIDE, said, share_of(WIDTH, self.width.max(WIDTH.0)), "Width of the path")];
        lines.push(Line::Switch(PAVED, "Road", self.road.is_some(), "Levels and paints the terrain along the path"));
        if let Some(road) = &self.road {
            let share = (road.shoulder.max(0.0) / SHOULDER).sqrt();
            let said = format!("Shoulder  {} m", metres(road.shoulder));
            lines.push(Line::Slide(AWAY, said, share, "Width of the transition to the terrain"));
            let layer = if road.terrain_layer.is_empty() { UNPAINTED } else { &*road.terrain_layer };
            lines.push(Line::Menu(LAYER, "Surface", layer.to_owned(), "Terrain layer that the road is painted with"));
            lines.push(Line::Switch(SHAPES, "Shape Terrain", road.shapes_terrain, "Levels the terrain below the road. The sculpted terrain isn't changed."));
            if !self.has_terrain {
                lines.push(Line::Note("There is no terrain below this path.".into()));
            }
            if let Some(said) = ways::crosses(&self.waters) {
                lines.push(Line::Said(PAVED, said, ""));
            }
        }
        lines.push(Line::Switch(FENCED, "Fence", self.fence.is_some(), "Repeats a model along the path"));
        if let Some(fence) = &self.fence {
            let model = fence.model.as_str();
            let name = if model.is_empty() { UNPAINTED } else { stem_of(model) };
            lines.push(Line::Menu(MODEL, "Model", name.to_owned(), "Model of one section or post"));
            let side = match fence.side {
                PathSide3D::Center => 0,
                PathSide3D::Left => 1,
                PathSide3D::Right => 2,
                PathSide3D::Both => 3,
            };
            lines.push(Line::Pick(SIDE, &SIDES, side, "Position, in the direction of the points"));
            if model.is_empty() {
                lines.push(Line::Note("Select a model for the fence.".into()));
            }
        }
        lines
    }
}

/// The number of a component among those of an entity.
fn part_of(document: &Document, index: usize, kind: &str) -> Option<usize> {
    document.entities[index].components.iter().position(|part| part.kind == kind)
}

impl EngineWorkspaceView {
    /// The only chosen entity, if it has a path that isn't a river.
    fn chosen_way(&self) -> Option<usize> {
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = document.entities.get(index)?;
        let is_way = node.component(path3d::PATH).is_some() && node.component("River3D").is_none();
        (is_way && self.chosen().len() == 1 && document.is_3d() && !self.running && !node.locked(&document.source)).then_some(index)
    }

    /// Has the panel of the path that is chosen, with what the text says now.
    pub(super) fn follow_way(&mut self) {
        let chosen = self.chosen_way();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let Some(index) = chosen else { return view.wayside = None };
        let heights = view.scene.world.resources.get::<TerrainHeights3D>().map_or(0, TerrainHeights3D::version);
        let (of, seen) = (pipeline::path(document, index), (document.revision(), heights));
        if view.wayside.as_ref().is_some_and(|open| open.of == of && open.seen == seen) {
            return;
        }
        let Some(path) = path3d::Path::of(document, index) else { return view.wayside = None };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let old = view.wayside.take().filter(|old| old.of == of);
        let world = &view.scene.world;
        let id = view.scene.id_of(index);
        let road = id.and_then(|id| world.get::<Road3D>(id)).cloned();
        let fence = id.and_then(|id| world.get::<PathMesh3D>(id)).cloned();
        let line = path.line().filter(|_| road.is_some());
        let below = line.as_ref().map_or(vec![], |line| ways::below(&view.scene, line));
        let mut layers: Vec<String> = vec![];
        for name in below.iter().flat_map(|terrain| ways::layers(document, *terrain)) {
            if !layers.contains(&name) {
                layers.push(name);
            }
        }
        let waters = line.as_ref().map_or(vec![], |line| ways::waters(&view.scene, line));
        let waters = waters.into_iter().map(|water| document.entities[water].name.clone()).collect();
        let (before, tracks) = old.map_or((None, vec![]), |old| (old.before, old.tracks));
        let (width, has_terrain) = (path.width(), !below.is_empty());
        view.wayside = Some(Wayside { of, seen, width, road, fence, has_terrain, layers, waters, before, tracks });
    }

    fn way_now(&mut self) -> Option<usize> {
        let of = &self.view3d.get_mut().as_ref()?.wayside.as_ref()?.of;
        self.document.as_ref()?.at_path(of)
    }

    /// Does several edits of the path that is chosen as one step, or none of them.
    fn change_way(&mut self, edits: impl FnOnce(&mut Document, &mut Viewport3D, usize) -> Result<(), String>) {
        self.end_way(true);
        let Some(index) = self.way_now() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let before = document.source.clone();
        let result = edits(document, view, index);
        match &result {
            Ok(()) => document.finish_edit(before),
            Err(_) => document.cancel_edit(before),
        }
        self.result(result);
    }

    pub(super) fn press_way(&mut self, part: Part) {
        match part {
            Part::Press(PAVED) => {
                let Some(index) = self.way_now() else { return };
                let is_road = self.document.as_ref().is_some_and(|document| part_of(document, index, ROAD).is_some());
                if is_road {
                    self.take_from_way(ROAD);
                } else {
                    self.change_way(|document, view, index| pave(document, view, index, true));
                }
            }
            Part::Press(FENCED) => {
                let Some(index) = self.way_now() else { return };
                let Some(document) = &self.document else { return };
                if part_of(document, index, FENCE).is_some() {
                    return self.take_from_way(FENCE);
                }
                let model = self.project.as_deref().and_then(ways::a_fence);
                let is_road = part_of(document, index, ROAD).is_some();
                let has_model = model.is_some();
                self.change_way(|document, _, index| {
                    let model = model.map(|model| super::super::document::quoted(&model));
                    let side = is_road.then_some(("side", "right"));
                    let fields: Vec<(&str, &str)> = model.iter().map(|model| ("model", &**model)).chain(side).collect();
                    document.bring_component(index, FENCE, &fields, false)
                });
                if !has_model {
                    self.follow_way();
                    self.offer(Offers::Fences);
                }
            }
            Part::Press(LAYER) => self.offer(Offers::Layers),
            Part::Press(MODEL) => self.offer(Offers::Fences),
            Part::Press(SHAPES) => self.write_way(ROAD, "shapes_terrain", |way| (!way.road.as_ref()?.shapes_terrain).to_string().into()),
            Part::Pick(SIDE, at) => self.write_way(FENCE, "side", |_| Some(SIDES[usize::from(at).min(3)].to_lowercase())),
            _ => {}
        }
    }

    fn take_from_way(&mut self, kind: &str) {
        self.change_way(|document, _, index| {
            let Some(component) = part_of(document, index, kind) else { return Ok(()) };
            document.write_all(vec![(index, Write::NoComponent(component))], false)
        });
    }

    fn write_way(&mut self, kind: &str, field: &str, value: impl FnOnce(&Wayside) -> Option<String>) {
        let value = self.view3d.get_mut().as_ref().and_then(|view| view.wayside.as_ref()).and_then(value);
        let Some(value) = value else { return };
        self.change_way(|document, _, index| {
            let component = part_of(document, index, kind).ok_or("Can't find the component")?;
            document.preview_field(index, Some(component), field, value)
        });
    }

    pub(super) fn slide_way(&mut self, which: u8, x: f32) {
        let Some(index) = self.way_now() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(open) = &mut view.wayside else { return };
        let Some((_, track)) = open.tracks.iter().find(|(known, _)| *known == which) else { return };
        let share = parts::share_at(*track, x);
        let was = open.before.get_or_insert_with(|| document.source.clone()).clone();
        let result = match which {
            WIDE => path3d::widen(document, index, stepped(grown(WIDTH, share)).max(WIDTH.0)),
            AWAY => match part_of(document, index, ROAD) {
                Some(road) => document.preview_field(index, Some(road), "shoulder", metres(stepped(share * share * SHOULDER))),
                None => Ok(()),
            },
            _ => Ok(()),
        };
        if result.is_err() {
            open.before = None;
            document.cancel_edit(was);
        }
        self.result(result);
    }

    /// A slider is let go.
    pub(super) fn end_way(&mut self, keep: bool) {
        let before = self.view3d.get_mut().as_mut().and_then(|view| view.wayside.as_mut()).and_then(|open| open.before.take());
        let (Some(before), Some(document)) = (before, &mut self.document) else { return };
        if keep {
            document.finish_edit(before);
        } else {
            document.cancel_edit(before);
        }
        self.result(Ok(()));
    }

    /// What the lists of the panel have.
    pub(super) fn offers_of_way(&self, offers: Offers) -> Vec<(String, String)> {
        let entry = |name: String| (name.clone(), name);
        if offers == Offers::Fences {
            let dock = self.dock();
            let is_model = |path: &&PathBuf| Category::path(path) == Some(Category::Models) && !dock.is_animation(path);
            return dock.files.iter().filter(is_model).map(|path| entry(self.reference(path))).collect();
        }
        let view = self.view3d.borrow();
        let Some(open) = view.as_ref().and_then(|view| view.wayside.as_ref()) else { return vec![] };
        open.layers.iter().cloned().map(entry).chain([(UNPAINTED.to_owned(), String::new())]).collect()
    }

    pub(super) fn take_offer_of_way(&mut self, offers: Offers, name: &str) {
        let value = super::super::document::quoted(name);
        if offers == Offers::Fences {
            return self.write_way(FENCE, "model", |_| Some(value));
        }
        let name = name.to_owned();
        self.change_way(move |document, view, index| {
            let line = path3d::Path::of(document, index).and_then(|path| path.line());
            if let Some(line) = line.filter(|_| !name.is_empty()) {
                let root = view.library.root.clone();
                ways::pave_below(document, &view.scene, &root, &line, Paves::Same(&name))?;
            }
            let road = part_of(document, index, ROAD).ok_or("Can't find the component")?;
            document.preview_field(index, Some(road), "terrain_layer", value)
        });
    }

    /// A road that was just added gets what it needs of the terrain, as a part of the same step.
    pub(super) fn pave_new(&mut self, index: usize) {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        view.scene.read(document);
        let result = pave(document, view, index, false);
        self.result(result);
    }
}

/// Makes a road of a path, with a surface that the terrain below it has or gets.
fn pave(document: &mut Document, view: &mut Viewport3D, index: usize, adds: bool) -> Result<(), String> {
    let line = path3d::Path::of(document, index).and_then(|path| path.line()).ok_or("The points of the path don't form a curve")?;
    let root = view.library.root.clone();
    let layer = ways::pave_below(document, &view.scene, &root, &line, Paves::Any)?;
    let layer = super::super::document::quoted(&layer);
    if adds {
        return document.bring_component(index, ROAD, &[("terrain_layer", &layer)], false);
    }
    let road = part_of(document, index, ROAD).ok_or("Can't find the component")?;
    document.preview_field(index, Some(road), "terrain_layer", layer)
}

#[cfg(test)]
mod tests {
    use super::super::super::script_saved_tests::Shown;
    use super::super::super::{Hit, Popup};
    use super::super::Chip;
    use super::*;

    const LAND: &str = "scene 3d\n\nentity Land {\n    Terrain3D ground { size: (128, 128) },\n    TerrainLayer3D grass { base_color: 0x4a7a3a },\n}\n\n\
        entity Way {\n    Path3D path {\n        points: [(-20, 0, 0), (20, 0, 0)],\n    },\n}\n";

    fn way() -> (tempfile::TempDir, Shown) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("models")).unwrap();
        std::fs::write(folder.path().join("models/fence_wood.glb"), "").unwrap();
        let mut shown = Shown::new(LAND);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![1]);
        shown.frame();
        shown.frame();
        (folder, shown)
    }

    fn press(shown: &mut Shown, part: Part) {
        let area = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(part)));
        shown.click(area.center());
        shown.frame();
        shown.frame();
    }

    #[test]
    fn a_path_becomes_a_road_and_is_a_path_again() {
        let (_folder, mut shown) = way();
        press(&mut shown, Part::Press(PAVED));
        let source = shown.source();
        for says in ["Road3D road", "terrain_layer: \"earth\"", "TerrainLayer3D earth", "paint: green", "mask: \"paint/", "heights: \"terrain/"] {
            assert!(source.contains(says), "{says}\n{source}");
        }
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), LAND, "one step for all of it");
        shown.view_mut().document.as_mut().unwrap().redo();
        shown.frame();
        shown.frame();
        press(&mut shown, Part::Press(SHAPES));
        assert!(shown.source().contains("shapes_terrain: false"), "{}", shown.source());
        press(&mut shown, Part::Press(PAVED));
        assert!(!shown.source().contains(ROAD), "{}", shown.source());
    }

    #[test]
    fn a_fence_needs_no_road_and_goes_along_one_on_both_sides() {
        let (_folder, mut shown) = way();
        press(&mut shown, Part::Press(FENCED));
        assert!(shown.source().contains(FENCE) && !shown.source().contains(ROAD), "{}", shown.source());
        if matches!(shown.view().popup, Some(Popup::Scatter(Offers::Fences, _))) {
            shown.view_mut().take_offer(Offers::Fences, "models/fence_wood.glb");
            shown.frame();
        }
        press(&mut shown, Part::Pick(SIDE, 3));
        let source = shown.source();
        assert!(source.contains("side: both") && source.contains("fence_wood.glb"), "{source}");
    }

    #[test]
    fn a_slider_is_one_step_from_the_press_to_the_release() {
        let (_folder, mut shown) = way();
        let area = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(Part::Slide(WIDE))));
        for share in [0.3, 0.6, 0.9] {
            shown.view_mut().slide_way(WIDE, area.x + area.width * share);
            shown.frame();
        }
        shown.view_mut().end_way(true);
        assert!(shown.source().contains("width: "), "{}", shown.source());
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), LAND);
    }
}
