//! Road, model and tube controls for the selected path.

use std::path::PathBuf;

use horizon::components3d::{PathMesh3D, PathMeshFit3D, PathSide3D, Road3D, TerrainHeights3D, Tube3D};
use horizon_ui::look::parts;

use super::super::document::{Document, Write, stem_of};
use super::super::ways::{self, FENCE, Paves, ROAD, TUBE, TubePreset};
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
const TAB: u8 = 48;
const CORNERS: u8 = 49;
const FIT: u8 = 50;
pub(super) const MODEL_LIST: u8 = 51;
const REMOVE_MODEL: u8 = 52;
const SURFACE: u8 = 53;
const JUNCTION_SURFACE: u8 = 54;
const TUBE_MATERIAL: u8 = 55;
const CABLE: u8 = 56;
const ROPE: u8 = 57;
const PIPE: u8 = 58;
const SURFACE_LENGTH: u8 = 59;
const CORNER_RADIUS: u8 = 60;
const EDGE_OFFSET: u8 = 61;
const PATH_SPACING: u8 = 62;
const PATH_COLLISION: u8 = 63;
const TUBE_RADIUS: u8 = 64;
const TUBE_SAG: u8 = 65;
const TUBE_COUNT: u8 = 66;
const TUBE_SPACING: u8 = 67;
const TUBE_HEIGHT: u8 = 68;
const TUBE_BEND: u8 = 69;
const TUBE_COLLISION: u8 = 70;
const REMOVE_TUBE: u8 = 71;
/// What the list of layers has for a road that isn't painted.
const UNPAINTED: &str = "None";

pub(super) struct Wayside {
    /// The names that lead to the path.
    of: Vec<String>,
    /// The revision of the text and the version of the heights that all of this was read from.
    seen: (u64, u64),
    width: f32,
    road: Option<Road3D>,
    models: Vec<(String, PathMesh3D)>,
    model: String,
    tube: Option<Tube3D>,
    tab: usize,
    sharp: bool,
    tight: bool,
    shallow_junction: bool,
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
    fn model(&self) -> Option<&PathMesh3D> {
        self.models.iter().find(|(name, _)| *name == self.model).map(|(_, mesh)| mesh)
    }

    pub fn lines(&self) -> Vec<Line> {
        let said = format!("Width  {} m", metres(self.width));
        let mut lines = vec![
            Line::Title("Path"),
            Line::Pick(TAB, &["Road", "Along Path", "Cable"], self.tab, "Path tools"),
            Line::Pick(CORNERS, &["Smooth", "Sharp"], usize::from(self.sharp), "Interpolation between control points"),
        ];
        match self.tab {
            0 => {
                lines.push(Line::Slide(WIDE, said, share_of(WIDTH, self.width.max(WIDTH.0)), "Width of the path"));
                self.road_lines(&mut lines);
            }
            1 => self.model_lines(&mut lines),
            _ => self.tube_lines(&mut lines),
        }
        lines
    }

    fn road_lines(&self, lines: &mut Vec<Line>) {
        lines.push(Line::Switch(PAVED, "Road", self.road.is_some(), "Levels and paints the terrain along the path"));
        if let Some(road) = &self.road {
            let share = (road.shoulder.max(0.0) / SHOULDER).sqrt();
            let said = format!("Shoulder  {} m", metres(road.shoulder));
            lines.push(Line::Slide(AWAY, said, share, "Width of the transition to the terrain"));
            let layer = if road.terrain_layer.is_empty() { UNPAINTED } else { &*road.terrain_layer };
            lines.push(Line::Menu(SURFACE, "Surface", asset_name(road.surface.as_str()), "Road surface material"));
            knob(lines, SURFACE_LENGTH, road.surface_length, "Surface Repeat", "m");
            lines.push(Line::Menu(LAYER, "Terrain Layer", layer.to_owned(), "Terrain layer beneath the road"));
            lines.push(Line::Switch(SHAPES, "Shape Terrain", road.shapes_terrain, "Grades the terrain below the road"));
            lines.push(Line::Menu(JUNCTION_SURFACE, "Junction", asset_name(road.junction_surface.as_str()), "Junction surface material"));
            knob(lines, CORNER_RADIUS, road.corner_radius, "Corner Radius", "m");
            if !self.has_terrain {
                lines.push(Line::Note("No terrain below the road.".into()));
            }
            if self.shallow_junction {
                lines.push(Line::Note("A crossing angle below 20° leaves the roads separate.".into()));
            }
            if let Some(said) = ways::crosses(&self.waters) {
                lines.push(Line::Said(PAVED, said, ""));
            }
        }
    }

    fn model_lines(&self, lines: &mut Vec<Line>) {
        if let Some(mesh) = self.model() {
            lines.push(Line::Menu(MODEL_LIST, "Path Mesh", self.model.clone(), "Select a path mesh"));
            let model = mesh.model.as_str();
            lines.push(Line::Menu(MODEL, "Model", asset_name(model), "Model of one section or post"));
            lines.push(Line::Pick(FIT, &["Repeat", "Bend"], usize::from(mesh.fit == PathMeshFit3D::Bend), "Fit along the path"));
            let side = match mesh.side {
                PathSide3D::Center => 0,
                PathSide3D::Left => 1,
                PathSide3D::Right => 2,
                PathSide3D::Both => 3,
            };
            lines.push(Line::Pick(SIDE, &SIDES, side, "Position, in the direction of the points"));
            knob(lines, EDGE_OFFSET, mesh.edge_distance, "Edge Offset", "m");
            if mesh.fit == PathMeshFit3D::Repeat {
                knob(lines, PATH_SPACING, mesh.spacing, "Spacing", "m");
            }
            lines.push(Line::Switch(PATH_COLLISION, "Collision", mesh.collision, "Enable collision for this model"));
            lines.push(Line::Said(REMOVE_MODEL, "Remove Model".into(), "Remove the selected path mesh"));
        }
        lines.push(Line::Add(FENCED, "Add Model", "Add a path mesh"));
        if self.tight {
            lines.push(Line::Note("A tight turn clips the inside offset. Reduce the offset or widen the bend.".into()));
        }
    }

    fn tube_lines(&self, lines: &mut Vec<Line>) {
        if let Some(tube) = &self.tube {
            knob(lines, TUBE_RADIUS, tube.radius, "Radius", "m");
            knob(lines, TUBE_SAG, tube.sag, "Sag", "%");
            knob(lines, TUBE_COUNT, tube.count as f32, "Count", "");
            knob(lines, TUBE_HEIGHT, tube.height, "Height", "m");
            if tube.count > 1 {
                knob(lines, TUBE_SPACING, tube.spacing, "Spacing", "m");
            }
            if self.sharp {
                knob(lines, TUBE_BEND, tube.bend_radius, "Bend Radius", "m");
            }
            lines.push(Line::Menu(TUBE_MATERIAL, "Material", asset_name(tube.material.as_str()), "Tube material"));
            lines.push(Line::Switch(TUBE_COLLISION, "Collision", tube.collision, "Enable triangle collision"));
            lines.push(Line::Said(REMOVE_TUBE, "Remove Tube".into(), "Remove the tube component"));
        } else {
            lines.push(Line::Buttons(vec![
                (CABLE, "Cable".into(), "Add a suspended cable"),
                (ROPE, "Rope".into(), "Add a flexible rope"),
                (PIPE, "Pipe".into(), "Add a pipe with rounded bends"),
            ]));
        }
    }
}

fn asset_name(path: &str) -> String {
    if path.is_empty() { UNPAINTED.into() } else { stem_of(path).into() }
}

fn range(which: u8) -> Option<(&'static str, (f32, f32))> {
    Some(match which {
        SURFACE_LENGTH => ("surface_length", (0.1, 20.0)),
        CORNER_RADIUS => ("corner_radius", (0.0, 10.0)),
        EDGE_OFFSET => ("edge_distance", (-5.0, 5.0)),
        PATH_SPACING => ("spacing", (0.0, 30.0)),
        TUBE_RADIUS => ("radius", (0.01, 0.5)),
        TUBE_SAG => ("sag", (0.0, 0.3)),
        TUBE_COUNT => ("count", (1.0, 32.0)),
        TUBE_SPACING => ("spacing", (0.0, 5.0)),
        TUBE_HEIGHT => ("height", (-5.0, 25.0)),
        TUBE_BEND => ("bend_radius", (0.0, 5.0)),
        _ => return None,
    })
}

fn knob(lines: &mut Vec<Line>, which: u8, value: f32, label: &'static str, units: &str) {
    let Some((_, (low, high))) = range(which) else { return };
    let share = ((value - low) / (high - low)).clamp(0.0, 1.0);
    let shown = if units == "%" { value * 100.0 } else { value };
    lines.push(Line::Slide(which, format!("{label}  {} {units}", metres(shown)).trim_end().to_owned(), share, label));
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
        let is_way = node.component(path3d::PATH).is_some() && node.component("River3D").is_none() && node.component("FloorPlan3D").is_none();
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
        horizon::components3d::show_path_geometry(&mut view.scene.world);
        let old = view.wayside.take().filter(|old| old.of == of);
        let world = &view.scene.world;
        let id = view.scene.id_of(index);
        let road = id.and_then(|id| world.get::<Road3D>(id)).cloned();
        let tube = id.and_then(|id| world.get::<Tube3D>(id)).cloned();
        let models: Vec<_> = document.entities[index].components.iter().zip(view.scene.components_of(document, index))
            .filter_map(|(part, id)| Some((part.name.to_string(), world.component::<PathMesh3D>(id?)?.clone())))
            .collect();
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
        let chosen = old.as_ref().map(|old| old.model.as_str()).unwrap_or_default();
        let model = models.iter().find(|(name, _)| name == chosen).or_else(|| models.first())
            .map(|(name, _)| name.clone()).unwrap_or_default();
        let default_tab = if tube.is_some() && road.is_none() && models.is_empty() { 2 } else { 0 };
        let (tab, before, tracks) = old.map_or((default_tab, None, vec![]), |old| (old.tab, old.before, old.tracks));
        let (width, has_terrain) = (path.width(), !below.is_empty());
        let sharp = path.corners() == horizon::nature::PathCorners3D::Sharp;
        let tight = id.is_some_and(|id| horizon::components3d::tight_path_meshes(world, id));
        let shallow_junction = id.is_some_and(|id| horizon::components3d::shallow_road_junction(world, id));
        view.wayside = Some(Wayside { of, seen, width, road, models, model, tube, tab, sharp, tight, shallow_junction, has_terrain, layers, waters, before, tracks });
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
                let model = self.project.as_deref().and_then(ways::a_fence);
                let is_road = part_of(document, index, ROAD).is_some();
                let has_model = model.is_some();
                self.change_way(|document, _, index| {
                    let model = model.map(|model| super::super::document::quoted(&model));
                    let side = is_road.then_some(("side", "right"));
                    let fields: Vec<(&str, &str)> = model.iter().map(|model| ("model", &**model)).chain(side).collect();
                    document.bring_component(index, FENCE, &fields, false)
                });
                self.follow_way();
                if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.wayside.as_mut())
                    && let Some((name, _)) = open.models.last()
                {
                    open.model.clone_from(name);
                }
                if !has_model {
                    self.offer(Offers::Fences);
                }
            }
            Part::Press(CABLE | ROPE | PIPE) => {
                let Part::Press(which) = part else { unreachable!() };
                let preset = match which { CABLE => TubePreset::Cable, ROPE => TubePreset::Rope, _ => TubePreset::Pipe };
                let fields = preset.fields();
                let fields: Vec<_> = fields.iter().map(|(field, value)| (*field, value.as_str())).collect();
                self.change_way(|document, _, index| {
                    if which == PIPE {
                        let path = part_of(document, index, path3d::PATH).ok_or("Can't find the path")?;
                        document.preview_field(index, Some(path), "corners", "sharp".into())?;
                    }
                    document.bring_component(index, TUBE, &fields, false)
                });
            }
            Part::Press(REMOVE_MODEL) => {
                let name = self.selected_path_mesh();
                self.change_way(|document, _, index| {
                    let Some(component) = path_mesh_part(document, index, &name) else { return Ok(()) };
                    document.write_all(vec![(index, Write::NoComponent(component))], false)
                });
            }
            Part::Press(REMOVE_TUBE) => self.take_from_way(TUBE),
            Part::Press(LAYER) => self.offer(Offers::Layers),
            Part::Press(MODEL) => self.offer(Offers::Fences),
            Part::Press(MODEL_LIST) => self.offer(Offers::WayModels),
            Part::Press(row @ (SURFACE | JUNCTION_SURFACE | TUBE_MATERIAL)) => self.offer(Offers::WayMaterials(row)),
            Part::Press(SHAPES) => self.write_way(ROAD, "shapes_terrain", |way| (!way.road.as_ref()?.shapes_terrain).to_string().into()),
            Part::Press(PATH_COLLISION) => self.write_way(FENCE, "collision", |way| Some((!way.model()?.collision).to_string())),
            Part::Press(TUBE_COLLISION) => self.write_way(TUBE, "collision", |way| Some((!way.tube.as_ref()?.collision).to_string())),
            Part::Pick(SIDE, at) => self.write_way(FENCE, "side", |_| Some(SIDES[usize::from(at).min(3)].to_lowercase())),
            Part::Pick(FIT, at) => self.write_way(FENCE, "fit", |_| Some(if at == 0 { "repeat" } else { "bend" }.into())),
            Part::Pick(CORNERS, at) => self.write_way(path3d::PATH, "corners", |_| Some(if at == 0 { "smooth" } else { "sharp" }.into())),
            Part::Pick(TAB, at) => {
                if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.wayside.as_mut()) {
                    open.tab = usize::from(at).min(2);
                }
            }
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
        let name = self.selected_path_mesh();
        self.change_way(|document, _, index| {
            let component = if kind == FENCE { path_mesh_part(document, index, &name) } else { part_of(document, index, kind) };
            let component = component.ok_or("Can't find the component")?;
            document.preview_field(index, Some(component), field, value)
        });
    }

    fn selected_path_mesh(&mut self) -> String {
        self.view3d.get_mut().as_ref().and_then(|view| view.wayside.as_ref()).map(|open| open.model.clone()).unwrap_or_default()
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
            _ => {
                let Some((field, (low, high))) = range(which) else { return };
                let component = match which {
                    SURFACE_LENGTH | CORNER_RADIUS => part_of(document, index, ROAD),
                    EDGE_OFFSET | PATH_SPACING => path_mesh_part(document, index, &open.model),
                    _ => part_of(document, index, TUBE),
                };
                let value = low + share * (high - low);
                let value = if which == TUBE_COUNT { value.round().to_string() } else { format!("{value:.3}") };
                component.map_or(Ok(()), |component| document.preview_field(index, Some(component), field, value))
            }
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
        if matches!(offers, Offers::WayMaterials(_)) {
            return std::iter::once((UNPAINTED.to_owned(), String::new()))
                .chain(self.dock().files.iter().filter(|path| Category::path(path) == Some(Category::Materials))
                    .map(|path| (stem_of(&self.reference(path)).into(), self.reference(path))))
                .collect();
        }
        let view = self.view3d.borrow();
        let Some(open) = view.as_ref().and_then(|view| view.wayside.as_ref()) else { return vec![] };
        if offers == Offers::WayModels {
            return open.models.iter().map(|(name, _)| entry(name.clone())).collect();
        }
        open.layers.iter().cloned().map(entry).chain([(UNPAINTED.to_owned(), String::new())]).collect()
    }

    pub(super) fn take_offer_of_way(&mut self, offers: Offers, name: &str) {
        let value = super::super::document::quoted(name);
        if offers == Offers::Fences {
            return self.write_way(FENCE, "model", |_| Some(value));
        }
        if offers == Offers::WayModels {
            if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.wayside.as_mut()) {
                open.model = name.to_owned();
            }
            return;
        }
        if let Offers::WayMaterials(row) = offers {
            let (kind, field) = match row {
                SURFACE => (ROAD, "surface"),
                JUNCTION_SURFACE => (ROAD, "junction_surface"),
                _ => (TUBE, "material"),
            };
            return self.write_way(kind, field, |_| Some(value));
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

fn path_mesh_part(document: &Document, index: usize, selected: &str) -> Option<usize> {
    document.entities[index].components.iter().position(|part| part.kind == FENCE && part.name == selected)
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
        press(&mut shown, Part::Pick(TAB, 1));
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
