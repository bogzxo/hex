//! Changes that an agent makes to the land: hills, slopes, what lies and grows on it, rivers and lakes. All of one call is one
//! step of undo, and the numbers of a call are metres.

use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use horizon::components3d::{Terrain3D, TerrainHeights3D};
use horizon::terrain::{ElevationMap, Form, HeightImport, HeightMap, Reach, Shape};
use serde::Deserialize;

use super::super::document::Document;
use super::super::grass3d::{self, Canvas3D, Paints};
use super::super::ground3d::{self, GROUND, Kept, free_path};
use super::super::library3d::Library3D;
use super::super::nature_set::{self, Offer};
use super::super::sculpt3d::{self, Lies, Work};
use super::super::viewport3d::Viewport3D;
use super::super::ways::{self, PATH_MESH, Paves, ROAD, TUBE, TubePreset};
use super::super::{biomes3d, document, path3d};

mod landscape;

/// The most points of a line.
const MOST_POINTS: usize = 200;
/// Metres from the shore down to the water of a lake, so that it doesn't run over.
const SHORE: f32 = 0.2;
/// How much farther than its radius flat ground runs out into the land around it.
const RUNS_OUT: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum What {
    Raise,
    Lower,
    Flatten,
    Smooth,
    Slope,
    Paint,
    River,
    Lake,
    Road,
    PathMesh,
    Cable,
    Pipe,
    Terrace,
    Erode,
    Stamp,
    HeightMap,
    Export,
    AddModels,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MapMode { Add, Replace }

/// A change of the land, as a call has it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shaping {
    pub scene: Option<String>,
    #[serde(rename = "do")]
    pub what: What,
    pub points: Vec<Vec<f32>>,
    pub radius: Option<f32>,
    pub amount: Option<f32>,
    pub talus: Option<f32>,
    pub with: Option<String>,
    pub layer: Option<String>,
    pub map_mode: Option<MapMode>,
    pub height_range: Option<[f32; 2]>,
    pub map_size: Option<[f32; 2]>,
    pub map_position: Option<[f32; 2]>,
    pub target: Option<String>,
    pub surface: Option<String>,
    pub fit: Option<String>,
    pub side: Option<String>,
    pub at_points: Option<String>,
    pub height: Option<f32>,
    pub sag: Option<f32>,
    pub count: Option<u32>,
    pub spacing: Option<f32>,
    pub bend_radius: Option<f32>,
    pub collision: Option<bool>,
}

impl Shaping {
    pub(crate) fn paints(&self) -> bool {
        self.what == What::Paint
    }
}

/// An open document with its steps and everything that was painted in it, to be changed outside of the window.
pub(crate) struct Lent {
    pub(in crate::engine) document: Document,
    /// What the window had when it was lent.
    pub(in crate::engine) state: u64,
    /// Whether its files had all of it.
    pub(in crate::engine) was_saved: bool,
    landscape: Option<super::super::landscape_brush::Prepared>,
}

impl Lent {
    pub(in crate::engine) fn of(document: Document) -> Self {
        Self { state: document.state(), was_saved: !document.dirty(), document, landscape: None }
    }

    pub(in crate::engine) fn apply_landscape(&mut self, is_open: bool) -> Result<(), String> {
        if let Some(stroke) = self.landscape.take() {
            if !is_open && (!self.was_saved || std::fs::read_to_string(&self.document.path).as_deref().ok() != Some(self.document.saved())) {
                return Err(super::super::saves::CHANGED_MEANWHILE.into());
            }
            stroke.apply(&mut self.document)?;
        }
        Ok(())
    }

    /// A document that nobody has open.
    pub(crate) fn from_file(path: &Path) -> Result<Self, String> {
        Document::load(path).map(Self::of)
    }

    /// What is changed in it from here on belongs to this request of an agent.
    pub(crate) fn works_for(&mut self, request: Option<u64>) {
        self.document.works_for(request);
    }

    pub(crate) fn text(&self) -> &str {
        &self.document.source
    }

    pub(crate) fn is_saved(&self) -> bool {
        self.was_saved
    }

    pub(crate) fn has_landscape_stroke(&self) -> bool {
        self.landscape.is_some()
    }
}

/// A place of a call. Without a height it is on the land.
struct Spot {
    at: Vec3,
    is_high: bool,
}

fn spot(numbers: &[f32]) -> Result<Spot, String> {
    match *numbers {
        [x, z] if x.is_finite() && z.is_finite() => Ok(Spot { at: Vec3::new(x, 0.0, z), is_high: false }),
        [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() => Ok(Spot { at: Vec3::new(x, y, z), is_high: true }),
        _ => Err(format!("{numbers:?} is no point. One is [x, z] or [x, y, z].")),
    }
}

/// Centimetres are enough for whoever reads it.
fn metres(number: f32) -> String {
    let rounded = (number * 100.0).round() / 100.0;
    format!("{}", if rounded == 0.0 { 0.0 } else { rounded })
}

fn flat(at: Vec3) -> String {
    format!("({}, {})", metres(at.x), metres(at.z))
}

/// Changes the land of a document and answers with what was done. `folder` is that of the game.
pub(crate) fn shape(folder: &Path, lent: &mut Lent, asked: &Shaping, goes_on: &dyn Fn() -> bool) -> Result<String, String> {
    if asked.layer.is_some() && !matches!(asked.what, What::Raise | What::Lower | What::Flatten | What::Slope | What::Smooth | What::Terrace | What::Erode | What::Stamp | What::HeightMap) {
        return Err("The layer field applies to sculpting and height maps.".into());
    }
    if asked.talus.is_some() && asked.what != What::Erode {
        return Err("The talus field applies only to erode.".into());
    }
    if (asked.map_mode.is_some() || asked.height_range.is_some() || asked.map_size.is_some() || asked.map_position.is_some()) && asked.what != What::HeightMap {
        return Err("The map_mode, height_range, map_size, and map_position fields apply only to height_map.".into());
    }
    if asked.what == What::AddModels {
        return nature_set::add(folder);
    }
    let path_part_request = matches!(asked.what, What::PathMesh | What::Cable | What::Pipe);
    if path_part_request && !lent.document.is_3d() {
        return Err("Paths need a 3D scene.".into());
    }
    if let Some(target) = asked.target.as_deref()
        && path_part_request
    {
        let path: Vec<_> = target.split('/').map(str::to_owned).collect();
        let index = lent.document.at_path(&path).ok_or_else(|| format!("Path {target} not found."))?;
        let path = lent.document.entities[index].components.iter().position(|part| part.kind == path3d::PATH)
            .ok_or_else(|| format!("{target} needs a Path3D."))?;
        let (name, kind, mut fields) = path_part(folder, asked)?;
        if kind == PATH_MESH
            && let Some(offset) = asked.fit.as_deref().and_then(|fit| ways::curb_offset(&lent.document, index, fit))
        {
            fields.push(("edge_distance", offset.to_owned()));
        }
        let fields: Vec<_> = fields.iter().map(|(field, value)| (*field, value.as_str())).collect();
        let before = lent.document.source.clone();
        let edit = (|| {
            if asked.what == What::Pipe {
                lent.document.preview_field(index, Some(path), "corners", "sharp".into())?;
            }
            lent.document.bring_component(index, kind, &fields, false)
        })();
        if let Err(why) = edit {
            lent.document.cancel_edit(before);
            return Err(why);
        }
        lent.document.finish_edit(before);
        let ground = if asked.what == What::PathMesh { " Models follow any terrain below the path." } else { "" };
        return Ok(format!("Added {name} to {target}.{ground}"));
    }
    // A height map is of the whole terrain.
    let is_whole = matches!(asked.what, What::HeightMap | What::Export);
    if asked.points.is_empty() && !is_whole || asked.points.len() > MOST_POINTS {
        return Err(format!("Where? Give 1 to {MOST_POINTS} points, one center or a line."));
    }
    if let Some(wrong) = [asked.radius, asked.amount].into_iter().flatten().find(|number| !number.is_finite() || *number <= 0.0) {
        return Err(format!("{wrong} is too little. radius and amount are more than 0."));
    }
    let spots = asked.points.iter().map(|numbers| spot(numbers)).collect::<Result<Vec<_>, _>>()?;
    if path_part_request && spots.iter().all(|spot| spot.is_high) {
        let line = spots.iter().map(|spot| spot.at).collect::<Vec<_>>();
        let before = lent.document.source.clone();
        return place_path_part(&mut lent.document, folder, asked, &line, true, before);
    }
    if asked.what == What::Paint
        && let Some(said) = landscape::paint(folder, lent, asked, &spots, goes_on)?
    {
        return Ok(said);
    }
    let mut land = Land::find(folder, &mut lent.document, &spots, goes_on)?;
    let before = land.before.clone();
    let done = (|| {
        if let Some(choice) = &asked.layer {
            let rows = sculpt3d::layers::rows(land.document, land.index).ok_or("This terrain has no edit layers.")?;
            let part = rows.into_iter().find(|row| row.name.eq_ignore_ascii_case(choice)
                || land.document.entities[land.index].components[row.component].name == *choice
                || row.asset.as_ref().is_some_and(|path| path.as_str() == choice))
                .ok_or_else(|| format!("{} has no edit layer named {choice}.", land.name))?;
            if !part.is_base && part.asset.is_none() { return Err(format!("The edit layer {choice} needs a heights folder.")); }
            land.lies = land.lies.clone().edit_layer(part.asset);
        }
        match asked.what {
        What::Raise | What::Lower => land.raise(asked, &spots),
        What::Flatten | What::Slope => land.even(asked, &spots),
        What::Smooth => land.smooth(asked, &spots),
        What::Paint => land.paint(asked, &spots, goes_on),
        What::River => land.river(asked, &spots),
        What::Lake => land.lake(asked, &spots),
        What::Road => land.road(asked, &spots),
        What::PathMesh | What::Cable | What::Pipe => land.path_part(asked, &spots),
        What::Terrace | What::Erode => land.wear(asked, &spots),
        What::Stamp => land.stamp(asked, &spots),
        What::HeightMap => land.take_map(asked, goes_on),
        What::Export => land.give_map(asked),
        What::AddModels => unreachable!("it needs no land"),
        }
    })();
    if done.is_err() {
        // A field that was written for this goes too.
        lent.document.cancel_edit(before);
    }
    done
}

type Fields = Vec<(&'static str, String)>;

fn path_part(root: &Path, asked: &Shaping) -> Result<(&'static str, &'static str, Fields), String> {
    if asked.what == What::PathMesh {
        let fit = asked.fit.as_deref().unwrap_or("repeat");
        let side = asked.side.as_deref().unwrap_or("center");
        if !["repeat", "bend"].contains(&fit) || !["center", "left", "right", "both"].contains(&side) {
            return Err("Use repeat or bend for fit and center, left, right or both for side.".into());
        }
        let mut fields = vec![("fit", fit.to_owned()), ("side", side.to_owned())];
        let model = asked.with.as_deref().map(str::to_owned).or_else(|| {
            asked.at_points.is_none().then(|| ways::a_fence(root)).flatten()
        });
        if let Some(model) = model {
            fields.push(("model", asset_reference(root, &model)?));
        }
        if let Some(pole) = asked.at_points.as_deref() {
            fields.push(("at_points", asset_reference(root, pole)?));
        }
        if fields.len() == 2 {
            return Err("Select a model using the with or at_points field.".into());
        }
        if let Some(spacing) = asked.spacing {
            if !spacing.is_finite() || spacing < 0.0 {
                return Err("Spacing must be zero or greater.".into());
            }
            fields.push(("spacing", spacing.to_string()));
        }
        if let Some(collision) = asked.collision {
            fields.push(("collision", collision.to_string()));
        }
        return Ok(("Path Mesh", PATH_MESH, fields));
    }

    let preset = if asked.what == What::Cable { TubePreset::Cable } else { TubePreset::Pipe };
    let mut fields = preset.fields();
    for (field, value, limits) in [
        ("radius", asked.radius, 0.001..=10.0),
        ("spacing", asked.spacing, 0.0..=100.0),
        ("sag", asked.sag, 0.0..=0.3),
        ("height", asked.height, -100.0..=100.0),
        ("bend_radius", asked.bend_radius, 0.0..=100.0),
    ] {
        if let Some(value) = value {
            if !limits.contains(&value) {
                return Err(format!("{field} must be between {} and {}.", limits.start(), limits.end()));
            }
            ways::replace_field(&mut fields, field, value.to_string());
        }
    }
    if let Some(count) = asked.count {
        if !(1..=32).contains(&count) {
            return Err("Tube count must be between 1 and 32.".into());
        }
        ways::replace_field(&mut fields, "count", count.to_string());
    }
    if let Some(collision) = asked.collision {
        ways::replace_field(&mut fields, "collision", collision.to_string());
    }
    if let Some(material) = asked.surface.as_deref() {
        fields.push(("material", material_reference(root, material)?));
    }
    Ok((preset.name(), TUBE, fields))
}

fn asset_reference(root: &Path, path: &str) -> Result<String, String> {
    let file = Path::new(path.split('#').next().unwrap_or_default());
    let local = file.components().all(|part| matches!(part, std::path::Component::Normal(_)));
    if !local || !root.join(file).is_file() {
        return Err(format!("File {path} was not found in the project."));
    }
    Ok(document::quoted(path))
}

fn material_reference(root: &Path, material: &str) -> Result<String, String> {
    if !material.ends_with(".material.hor") {
        return Err(format!("{material} must name a .material.hor file."));
    }
    asset_reference(root, material)
}

fn place_path_part(document: &mut Document, root: &Path, asked: &Shaping, line: &[Vec3], exact_heights: bool, before: String) -> Result<String, String> {
    if line.len() < 2 || line.iter().all(|point| point.abs_diff_eq(line[0], 1e-5)) {
        return Err("Give at least two distinct points.".into());
    }
    let (label, kind, mut fields) = path_part(root, asked)?;
    let name = document.free_name(document.root_of_prefab(), label);
    let mut path = vec![ways::points(line)];
    if asked.what == What::Pipe {
        path.push("corners: sharp".to_owned());
    }
    if exact_heights && kind == TUBE {
        ways::replace_field(&mut fields, "follows_terrain", "false".into());
        if asked.what == What::Cable && asked.height.is_none() {
            ways::replace_field(&mut fields, "height", "0".into());
        }
    }
    let fields = fields.into_iter().map(|(field, value)| format!("{field}: {value}")).collect();
    if let Err(why) = document.preview_with(&name, line[0], None, &[("Path3D", path), (kind, fields)]) {
        document.cancel_edit(before);
        return Err(why);
    }
    document.finish_edit(before);
    let ground = if asked.what == What::PathMesh { " Models follow any terrain below the path." } else { "" };
    Ok(format!("Added {name} along a {} m path.{ground}", metres(line.windows(2).map(|pair| pair[0].distance(pair[1])).sum())))
}

/// A terrain that is worked on.
struct Land<'a> {
    document: &'a mut Document,
    view: Viewport3D,
    root: PathBuf,
    index: usize,
    lies: Lies,
    name: String,
    /// The text before anything was changed.
    before: String,
}

impl<'a> Land<'a> {
    /// Reads the scene and finds the terrain at the first of these places.
    fn find(root: &Path, document: &'a mut Document, spots: &[Spot], goes_on: &dyn Fn() -> bool) -> Result<Self, String> {
        if !document.is_3d() {
            return Err("Only 3D scenes have land.".to_owned());
        }
        let grounds: Vec<(usize, usize)> = document.entities.iter().enumerate().filter_map(|(index, entity)| Some((index, entity.components.iter().position(|part| part.kind == GROUND)?))).collect();
        if grounds.is_empty() {
            return Err("This scene has no terrain. scene_edit adds one: do add, name Land, component Terrain3D, fields {\"size\": [128, 128]}. Its layers are components TerrainLayer3D.".to_owned());
        }
        let before = document.source.clone();
        // One that was level so far has no files. It gets a folder for them.
        for (index, component) in &grounds {
            let fields = &document.entities[*index].components[*component].fields;
            let named = document::field_value(fields, &document.source, &["heights"]).map(document::unquote).unwrap_or_default();
            if named.is_empty() {
                let name = document.entities[*index].name.clone();
                let folder = free_path(document, Kept::Land, &name, root);
                document.preview_field(*index, Some(*component), "heights", document::quoted(&folder))?;
            }
        }
        let mut view = Viewport3D::new(Library3D::new(root), &document.path);
        view.settle(document, false, goes_on);
        let world = &view.scene.world;
        let mut lands = Vec::new();
        for (index, _) in &grounds {
            let lies = view.scene.id_of(*index).and_then(|id| Lies::of(world, id, world.get::<Terrain3D>(id)?, world.world_matrix(id)?));
            let name = document.entities[*index].name.clone();
            match lies {
                Some(lies) => lands.push((*index, name, lies)),
                None => return Err(format!("The heights of {name} can't be read. problems of the scene may say why.")),
            }
        }
        let first = spots.first().map(|spot| spot.at);
        let found = match first {
            Some(first) => lands.iter().position(|(_, _, lies)| lies.uncut(world, first).is_some()),
            None => (lands.len() == 1).then_some(0),
        };
        let Some(found) = found else {
            let all: Vec<String> = lands.iter().map(|(_, name, lies)| { let (low, high) = lies.reaches(); format!("{name} from {} to {}", flat(low), flat(high)) }).collect();
            document.cancel_edit(before);
            let why = first.map_or("Which terrain? Give a point on it.".to_owned(), |first| format!("There is no terrain at {}.", flat(first)));
            return Err(format!("{why} There is {}.", all.join(", ")));
        };
        let (index, name, lies) = lands.swap_remove(found);
        // The others stay as they were in the file.
        if grounds.len() > 1 {
            Self::only(document, &before, index)?;
            view.settle(document, false, goes_on);
        }
        Ok(Self { document, view, root: root.to_path_buf(), index, lies, name, before })
    }

    /// Takes back the folders of terrains that nobody shapes now.
    fn only(document: &mut Document, before: &str, index: usize) -> Result<(), String> {
        let part = |document: &Document| document.entities[index].components.iter().position(|part| part.kind == GROUND);
        let Some(component) = part(document) else { return Ok(()) };
        let folder = document::field_value(&document.entities[index].components[component].fields, &document.source, &["heights"]).map(str::to_owned);
        document.cancel_edit(before.to_owned());
        if let (Some(folder), Some(component)) = (folder, part(document)) {
            document.preview_field(index, Some(component), "heights", folder)?;
        }
        Ok(())
    }

    /// How high the land is at a place.
    fn height(&self, at: Vec3) -> Option<f32> {
        self.lies.at(&self.view.scene.world, at).map(|at| at.y)
    }

    /// The places of a call on the land, or as high as the call says.
    fn line(&self, spots: &[Spot]) -> Result<Vec<Vec3>, String> {
        let on = |spot: &Spot| {
            if spot.is_high {
                return Ok(spot.at);
            }
            let height = self.height(spot.at).ok_or_else(|| format!("{} is beyond the edge of {}.", flat(spot.at), self.name))?;
            Ok(spot.at.with_y(height))
        };
        spots.iter().map(on).collect()
    }

    /// Changes the heights and says how high it is now at some of the places.
    fn change(&mut self, shape: Shape, line: &[Vec3], reach: Reach) -> Result<String, String> {
        self.work(Work::Shape(shape, line, reach), line)
    }

    /// Does something to the land and says how high it is now at some places.
    fn work(&mut self, work: Work<'_>, line: &[Vec3]) -> Result<String, String> {
        let old: Vec<Option<f32>> = line.iter().map(|at| self.height(*at)).collect();
        let is_changed = sculpt3d::work(self.document, &self.root, &self.view.scene.world, &self.lies, work, self.before.clone())?;
        if !is_changed {
            return Err("The land is like that already, so nothing was changed.".to_owned());
        }
        self.document.lands.show(&mut self.view.scene.world);
        TerrainHeights3D::refresh(&mut self.view.scene.world);
        let shown = line.iter().zip(old).filter_map(|(at, old)| Some(format!("{} from {} to {}", flat(*at), metres(old?), metres(self.height(*at)?))));
        let shown: Vec<String> = shown.collect();
        let more = shown.len().saturating_sub(6);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        Ok(format!("Heights: {}{more}.", shown[..shown.len().min(6)].join(", ")))
    }

    fn raise(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let (radius, amount) = (asked.radius.unwrap_or(10.0), asked.amount.unwrap_or(1.0));
        let is_down = asked.what == What::Lower;
        let line: Vec<Vec3> = spots.iter().map(|spot| spot.at).collect();
        let heights = self.change(Shape::Raise(if is_down { -amount } else { amount }), &line, Reach { full: 0.0, fade: radius })?;
        Ok(format!("{} {} by {} m, with {} m to the edge. {heights}", if is_down { "Lowered" } else { "Raised" }, self.name, metres(amount), metres(radius)))
    }

    /// A floor at one level, or a slope through the heights of its points.
    fn even(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let radius = asked.radius.unwrap_or(4.0);
        let mut line = self.line(spots)?;
        let reach = Reach { full: radius, fade: radius * RUNS_OUT };
        let runs = format!("{} m to each side, and it runs out over {} m more", metres(reach.full), metres(reach.fade));
        if asked.what == What::Flatten {
            let level = line[0].y;
            line.iter_mut().for_each(|at| at.y = level);
            let heights = self.change(Shape::Reach, &line, reach)?;
            return Ok(format!("Flattened {} at {} m, {runs}. {heights}", self.name, metres(level)));
        }
        let [first, .., last] = line[..] else { return Err("A slope goes from one point to another. Give two or more.".to_owned()) };
        // Points between without a height of their own lie on the slope and not on the ground that was there.
        let way: Vec<f32> = std::iter::once(0.0).chain(line.windows(2).scan(0.0, |way, ends| { *way += ends[0].with_y(0.0).distance(ends[1].with_y(0.0)); Some(*way) })).collect();
        let whole = way.last().copied().filter(|whole| *whole > 0.1).ok_or("The points of a slope are at the same place.")?;
        for (number, at) in line.iter_mut().enumerate().filter(|(number, _)| !spots[*number].is_high) {
            at.y = first.y + (last.y - first.y) * way[number] / whole;
        }
        let steepest = line.windows(2).map(|ends| ((ends[1].y - ends[0].y).abs() / ends[0].with_y(0.0).distance(ends[1].with_y(0.0)).max(0.01)).atan().to_degrees()).fold(0.0, f32::max);
        let heights = self.change(Shape::Reach, &line, reach)?;
        Ok(format!("Made a slope on {} from {} m to {} m, {steepest:.0} degrees at its steepest, {runs}. {heights}", self.name, metres(first.y), metres(last.y)))
    }

    fn smooth(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let radius = asked.radius.unwrap_or(10.0);
        let line: Vec<Vec3> = spots.iter().map(|spot| spot.at).collect();
        let heights = self.change(Shape::Smooth(asked.amount.unwrap_or(0.5)), &line, Reach { full: 0.0, fade: radius })?;
        Ok(format!("Smoothed {} within {} m. {heights}", self.name, metres(radius)))
    }

    /// Steps, or what rain leaves.
    fn wear(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let radius = asked.radius.unwrap_or(20.0);
        let line: Vec<Vec3> = spots.iter().map(|spot| spot.at).collect();
        let reach = Reach { full: radius * 0.7, fade: radius * 0.3 };
        if asked.what == What::Terrace {
            let step = asked.amount.unwrap_or(2.0);
            let heights = self.change(Shape::Terrace(step), &line, reach)?;
            return Ok(format!("Made steps of {} m on {} within {} m. {heights}", metres(step), self.name, metres(radius)));
        }
        let amount = asked.amount.unwrap_or(0.5).min(1.0);
        if let Some(talus) = asked.talus {
            if !(0.0..90.0).contains(&talus) { return Err("The talus angle must be at least 0 and below 90 degrees.".into()); }
            let heights = self.change(Shape::Thermal { amount, talus }, &line, reach)?;
            return Ok(format!("Eroded scree on {} within {} m to a talus angle of {} degrees. {heights}", self.name, metres(radius), metres(talus)));
        }
        let heights = self.change(Shape::Erode(amount, document::next_revision()), &line, reach)?;
        Ok(format!("Eroded {} within {} m. {heights}", self.name, metres(radius)))
    }

    /// A landform or a height map of the project, around the first point. A second one says where its x goes.
    fn stamp(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let (radius, height) = (asked.radius.unwrap_or(40.0), asked.amount.unwrap_or(20.0));
        let name = asked.with.as_deref().map(str::trim).filter(|with| !with.is_empty()).unwrap_or("mountain");
        let form = sculpt3d::FORMS.iter().find(|(_, known)| known.eq_ignore_ascii_case(name));
        let map = match form {
            Some((form, _)) => Form::map(*form, document::next_revision() as i32),
            None if HeightMap::is_name(name) => sculpt3d::read_map(&self.file(name)?)?,
            None => {
                let known: Vec<String> = sculpt3d::FORMS.iter().map(|(_, name)| name.to_lowercase()).collect();
                return Err(format!("There is no landform {name}. with is {}, or a height map of the project as .png, .raw or .r16.", known.join(", ")));
            }
        };
        let at = spots[0].at;
        let turn = spots.get(1).map_or(0.0, |to| (to.at.z - at.z).atan2(to.at.x - at.x));
        let mut stamp = sculpt3d::stamp_of(radius, height, 0.0, false);
        (stamp.at, stamp.turn) = (glam::Vec2::new(at.x, at.z), turn);
        let heights = self.work(Work::Stamp(&map, stamp), &[at])?;
        Ok(format!("Stamped {name} on {}, {} m high and {} m to each side. {heights}", self.name, metres(height), metres(radius)))
    }

    /// A file of the project. A call reaches nothing outside of it.
    fn file(&self, name: &str) -> Result<PathBuf, String> {
        if super::stays_inside(name) { Ok(self.root.join(name)) } else { Err(format!("{name} isn't a path inside of the project, such as terrain/hills.png.")) }
    }

    fn map_file(&self, asked: &Shaping) -> Result<(String, PathBuf), String> {
        let name = asked.with.as_deref().map(str::trim).filter(|with| ElevationMap::is_name(with)).ok_or("with is the height map, an .exr, .png, .raw or .r16 file of the project.")?;
        Ok((name.to_owned(), self.file(name)?))
    }

    /// The whole terrain becomes what a file shows.
    fn take_map(&mut self, asked: &Shaping, goes_on: &dyn Fn() -> bool) -> Result<String, String> {
        let (name, file) = self.map_file(asked)?;
        if ElevationMap::is_exr(&name) || asked.map_mode.is_some() || asked.height_range.is_some() || asked.map_size.is_some() || asked.map_position.is_some() {
            return self.import_map_layer(asked, &name, &file, goes_on);
        }
        let (map, height) = (sculpt3d::read_map(&file)?, asked.amount.unwrap_or(50.0));
        let (low, high) = self.lies.reaches();
        let places = [low.lerp(high, 0.25), low.lerp(high, 0.5), low.lerp(high, 0.75)];
        let heights = self.work(Work::Map(&map, [0.0, height]), &places)?;
        Ok(format!("{} has the heights of {name} now, black at 0 m and white at {} m. {heights}", self.name, metres(height)))
    }

    fn import_map_layer(&mut self, asked: &Shaping, name: &str, file: &Path, goes_on: &dyn Fn() -> bool) -> Result<String, String> {
        if asked.layer.is_some() { return Err("Use a new edit layer for this import. Leave layer empty.".into()); }
        let bytes = std::fs::read(file).map_err(|why| format!("Can't read {name}: {why}"))?;
        let map = ElevationMap::read(name, &bytes).map_err(|why| format!("Can't read {name}: {why}"))?;
        let levels = asked.height_range.or(map.metres).unwrap_or([0.0, asked.amount.unwrap_or(50.0)]);
        if !levels.iter().all(|height| height.is_finite()) || levels[1] < levels[0] { return Err("Give a finite height range from lowest to highest in meters.".into()); }
        let area = self.lies.map_area();
        let target = match asked.map_size.map(Vec2::from_array) {
            Some(size) if size.is_finite() && size.min_element() > 0.0 => {
                let center = asked.map_position.map(Vec2::from_array).unwrap_or_default();
                if !center.is_finite() { return Err("Give a finite map position in meters.".into()); }
                self.lies.map_coverage(size, center)
            }
            None if asked.map_position.is_none() => area,
            _ => return Err("Give a positive map size in meters when specifying coverage.".into()),
        };
        if target.overlap(&area).is_empty() { return Err("The map coverage is outside the terrain.".into()); }
        let base = self.lies.map_base(&self.view.scene.world).ok_or("The terrain heights are still loading.")?;
        let mode = match asked.map_mode.unwrap_or(MapMode::Replace) { MapMode::Add => HeightImport::Add, MapMode::Replace => HeightImport::Replace };
        let local = levels.map(|height| height / self.lies.map_height_scale());
        let delta = map.differences(&base, target, area, local, mode, &mut |_| goes_on());
        let delta = delta.ok_or("The height map import did not finish.")?;
        let path = sculpt3d::layers::import_path(self.document, self.index, &self.root)?;
        sculpt3d::layers::import(self.document, self.index, &self.root, &path, delta, self.before.clone())?;
        Ok(format!("Imported {name} on {} as an edit layer with heights from {} to {} m.", self.name, metres(levels[0]), metres(levels[1])))
    }

    fn give_map(&mut self, asked: &Shaping) -> Result<String, String> {
        let (name, file) = self.map_file(asked)?;
        if file.exists() {
            return Err(format!("{name} is there already. Give another name."));
        }
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|error| format!("Can't create the folder of {name}: {error}"))?;
        }
        let [low, high] = sculpt3d::write_map(self.document, &self.view.scene.world, &self.lies, &file)?;
        // A field that was written for looking at it goes again.
        self.document.cancel_edit(self.before.clone());
        if ElevationMap::is_exr(&name) { return Ok(format!("Wrote {} to {name} with heights from {} to {} m.", self.name, metres(low), metres(high))); }
        Ok(format!("Wrote {} to {name}. Black is {} m, white is {} m.", self.name, metres(low), metres(high)))
    }

    /// Paints with a layer of the ground or a whole biome, by the names that its tiles have.
    fn paint(&mut self, asked: &Shaping, spots: &[Spot], goes_on: &dyn Fn() -> bool) -> Result<String, String> {
        let (radius, amount) = (asked.radius.unwrap_or(5.0), asked.amount.unwrap_or(1.0).min(1.0));
        let tabs = grass3d::rows(self.document, self.index, &self.view.scene).into_iter().flatten();
        let tabs: Vec<(String, Paints)> = tabs.filter(|tab| matches!(tab.paints, Paints::Layer(_) | Paints::Biome(_))).map(|tab| (tab.name.to_string(), tab.paints)).collect();
        let known = || tabs.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
        let wanted = asked.with.as_deref().map(str::trim).filter(|with| !with.is_empty()).ok_or_else(|| format!("With what? {} has {}.", self.name, known()))?;
        let is = |name: &str| name.to_lowercase().replace(['_', ' '], "") == wanted.to_lowercase().replace(['_', ' '], "");
        let (name, paints) = tabs.iter().find(|(name, _)| is(name)).cloned().ok_or_else(|| format!("{} has no {wanted}. It has {}. scene_edit attaches a TerrainLayer3D for another one.", self.name, known()))?;
        let line = self.line(spots)?;
        let mut lacks = Vec::new();
        if let Paints::Biome(which) = paints {
            lacks = biomes3d::prepare(self.document, self.index, which, &self.root, &self.view.scene)?;
            // Trunks and bridges keep plants off, so their models have to be there.
            self.view.settle(self.document, true, goes_on);
        }
        let on = self.places(&line, radius);
        let world = &self.view.scene.world;
        let id = self.view.scene.id_of(self.index).ok_or("The terrain can't be read.")?;
        let (Some(terrain), Some(place)) = (world.get::<Terrain3D>(id), world.world_matrix(id)) else { return Err("The terrain can't be read.".to_owned()) };
        match paints {
            Paints::Layer(layer) => {
                let component = self.document.entities[self.index].components.iter().position(|part| part.kind == GROUND).ok_or("The terrain can't be read.")?;
                let mut stroke = ground3d::begin(self.document, (self.index, component), &self.root, terrain, terrain.frame(&place), layer)?;
                stroke.dab(self.document, &on, radius, amount, 1.0, false);
                if !stroke.has_changed() {
                    stroke.end(self.document, self.before.clone(), false);
                    return Err(format!("There is {name} already, so nothing was changed."));
                }
                stroke.end(self.document, self.before.clone(), true);
            }
            Paints::Biome(which) => {
                let mut board = Canvas3D::default();
                board.take(world, Some(id), |world| self.view.library.provide(world));
                let mut stroke = biomes3d::begin(self.document, self.index, which, amount, (&self.root, &self.view.scene, (terrain, place)))?;
                stroke.dab(self.document, (&mut self.view.scene.world, &board), &on, (radius, 1.0), false);
                stroke.end(self.document, &mut self.view.scene.world, self.before.clone(), true)?;
            }
            _ => unreachable!("only layers and biomes are offered"),
        }
        let where_to = if line.len() > 1 { "along the line" } else { "around the point" };
        let offer = if lacks.is_empty() { String::new() } else { Offer::of(&self.root).tells() };
        let lacks: String = lacks.iter().map(|lack| format!(" {lack}")).chain([offer]).collect();
        Ok(format!("Painted {name} on {}, {} m {where_to}.{lacks}", self.name, metres(radius)))
    }

    /// Places on the land from one end of a line to the other, close enough together to be one stroke.
    fn places(&self, line: &[Vec3], radius: f32) -> Vec<Vec3> {
        let mut all = vec![line[0]];
        for ends in line.windows(2) {
            let count = (ends[0].distance(ends[1]) / (radius * 0.25).max(0.1)).ceil().clamp(1.0, 2000.0) as u32;
            all.extend((1..=count).map(|number| ends[0].lerp(ends[1], number as f32 / count as f32)));
        }
        self.lies.below(&self.view.scene.world, all.into_iter())
    }

    /// A river digs its bed itself. Its path is its surface, so it goes down all the way.
    fn river(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let (width, depth) = (asked.radius.unwrap_or(2.0) * 2.0, asked.amount.unwrap_or(1.0));
        let mut line = self.line(spots)?;
        if line.len() < 2 {
            return Err("A river flows from its first point to its last. Give two or more.".to_owned());
        }
        for at in 1..line.len() {
            line[at].y = line[at].y.min(line[at - 1].y - 0.02);
        }
        let start = line[0];
        let path = vec![ways::points(&line), format!("width: {}", metres(width))];
        let name = self.document.free_name(self.document.root_of_prefab(), "River");
        self.document.preview_with(&name, start, None, &[("Path3D", path), ("River3D", vec![format!("depth: {}", metres(depth))])])?;
        self.document.finish_edit(self.before.clone());
        // Where the land is lower than the water there is no bank to hold it.
        let way = self.places(&line, 4.0);
        let surface = |at: Vec3| line.windows(2).map(|ends| near_line(ends, at)).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(at.y, |(_, height)| height);
        let worst = way.iter().map(|at| (surface(*at) - at.y, *at)).max_by(|a, b| a.0.total_cmp(&b.0)).filter(|(over, _)| *over > 0.3);
        let warns = worst.map_or(String::new(), |(over, at)| format!(" The land at {} is {} m lower than the water, so the river stands out there. Add a point there, or raise the land.", flat(at), metres(over)));
        Ok(format!("Added the river {name}, {} m wide and {} m deep, from {} m down to {} m. It digs its bed itself.{warns}", metres(width), metres(depth), metres(start.y), metres(line[line.len() - 1].y)))
    }

    /// A road levels and paints the ground below it by itself, so its path is all that is written.
    fn road(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let width = asked.radius.unwrap_or(2.0) * 2.0;
        let line = self.way(spots)?;
        let name = self.document.free_name(self.document.root_of_prefab(), "Road");
        let path = vec![ways::points(&line), format!("width: {}", metres(width))];
        let mut road_fields = Vec::new();
        if let Some(surface) = asked.surface.as_deref() {
            road_fields.push(format!("surface: {}", material_reference(&self.root, surface)?));
        }
        self.document.preview_with(&name, line[0], None, &[("Path3D", path), (ROAD, road_fields)])?;
        let parent = self.document.root_of_prefab();
        let find = |document: &Document| document.entities.iter().position(|node| node.parent == parent && node.name == name);
        let index = find(self.document).ok_or("The road can't be read.")?;
        let course = path3d::Path::of(self.document, index).and_then(|path| path.line()).ok_or("The points don't form a curve.")?;
        let wanted = asked.with.as_deref().map(str::trim).filter(|with| !with.is_empty());
        let paves = wanted.map_or(Paves::Any, Paves::Named);
        // The numbers of the entities in the scene are those before the road, which is the last one.
        let layer = ways::pave_below(self.document, &self.view.scene, &self.root, &course, paves)?;
        let index = find(self.document).ok_or("The road can't be read.")?;
        let part = self.document.entities[index].components.iter().position(|part| part.kind == ROAD);
        self.document.preview_field(index, part, "terrain_layer", document::quoted(&layer))?;
        self.view.scene.read(self.document);
        horizon::components3d::show_path_geometry(&mut self.view.scene.world);
        let others = self.view.scene.id_of(index).map_or_else(Vec::new, |id| {
            horizon::components3d::road_junctions(&self.view.scene.world, id).iter()
                .filter_map(|id| self.view.scene.index_of(*id))
                .map(|index| self.document.entities[index].name.clone()).collect()
        });
        self.document.finish_edit(self.before.clone());
        let waters: Vec<String> = ways::waters(&self.view.scene, &course).into_iter().map(|water| self.document.entities[water].name.clone()).collect();
        let crosses = ways::crosses(&waters).map_or(String::new(), |said| format!(" {said} There is no bridge."));
        let junctions = if others.is_empty() { String::new() } else { format!(" Junctions with {}.", others.join(", ")) };
        Ok(format!("Added the road {name}, {} m wide and {} m long, painted with {layer}.{junctions}{crosses}", metres(width), metres(course.length().round())))
    }

    fn path_part(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let line = self.way(spots)?;
        place_path_part(self.document, &self.root, asked, &line, false, self.before.clone())
    }

    /// The points of something that goes from one place to another.
    fn way(&self, spots: &[Spot]) -> Result<Vec<Vec3>, String> {
        let line = self.line(spots)?;
        if line.len() < 2 {
            return Err("It goes from one point to another. Give two or more.".to_owned());
        }
        Ok(line)
    }

    /// Digs a basin and fills it up to a little below the lowest place of its shore.
    fn lake(&mut self, asked: &Shaping, spots: &[Spot]) -> Result<String, String> {
        let (radius, depth) = (asked.radius.unwrap_or(10.0), asked.amount.unwrap_or(2.0));
        let [spot] = spots else { return Err("A lake has one point, its middle.".to_owned()) };
        let shore = (0..64).filter_map(|number| {
            let (sin, cos) = (number as f32 / 64.0 * std::f32::consts::TAU).sin_cos();
            self.height(spot.at + Vec3::new(cos, 0.0, sin) * radius)
        });
        let (low, high) = shore.fold((f32::MAX, f32::MIN), |(low, high), height| (low.min(height), high.max(height)));
        if low > high {
            return Err(format!("A lake of {} m around {} is larger than {}.", metres(radius), flat(spot.at), self.name));
        }
        let level = if spot.is_high { spot.at.y } else { ((low - SHORE) * 100.0).round() / 100.0 };
        let middle = spot.at.with_y(level);
        let size = format!("size: ({0}, {1}, {0})", metres(radius * 2.0), metres(depth + 0.5));
        let name = self.document.free_name(self.document.root_of_prefab(), "Lake");
        self.document.preview_with(&name, middle, None, &[("Water3D", vec![size, "shape: disc".into()])])?;
        let reach = Reach { full: radius * 0.5, fade: radius * 0.5 };
        let heights = self.change(Shape::Reach, &[middle.with_y(level - depth)], reach)?;
        let warns = if spot.is_high && level > low { format!(" The shore is only {} m high at its lowest, so the water stands out there.", metres(low)) } else { String::new() };
        Ok(format!("Added the lake {name}, {} m across and {} m deep, with its water at {} m. {heights}{warns}", metres(radius * 2.0), metres(depth), metres(level)))
    }
}

/// How far a place is from a part of a line seen from above, and how high the line is there.
fn near_line(ends: &[Vec3], at: Vec3) -> (f32, f32) {
    let (from, along, at) = (ends[0].with_y(0.0), (ends[1] - ends[0]).with_y(0.0), at.with_y(0.0));
    let share = ((at - from).dot(along) / along.length_squared().max(1e-9)).clamp(0.0, 1.0);
    ((from + along * share).distance(at), ends[0].y + (ends[1].y - ends[0].y) * share)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const YARD: &str = "scene 3d\n\nentity Land {\n    Terrain3D ground { size: (128, 128) },\n    TerrainLayer3D grass { base_color: 0x4a7a3a },\n    TerrainLayer3D earth { paint: red, base_color: 0x6a5038 },\n}\n";

    fn yard() -> (tempfile::TempDir, Lent) {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::write(folder.path().join("project.hor"), "").expect("a project");
        let path = folder.path().join("Yard.scene.hor");
        std::fs::write(&path, YARD).expect("a scene");
        let lent = Lent::from_file(&path).expect("a scene");
        (folder, lent)
    }

    fn doing(root: &Path, lent: &mut Lent, asked: serde_json::Value) -> Result<String, String> {
        shape(root, lent, &serde_json::from_value(asked).expect("a call"), &|| true)
    }

    #[test]
    fn a_hill_is_as_high_as_asked_and_goes_with_one_step_of_undo() {
        let (folder, mut lent) = yard();
        let said = doing(folder.path(), &mut lent, json!({"do": "raise", "points": [[10, -5]], "radius": 20, "amount": 4})).expect("a hill");
        assert_eq!(said, "Raised Land by 4 m, with 20 m to the edge. Heights: (10, -5) from 0 to 4.");
        assert!(lent.text().contains("heights: \"terrain/Yard_Land\""), "{}", lent.text());
        assert_eq!(lent.document.unsaved_lands().count(), 1);
        let said = doing(folder.path(), &mut lent, json!({"do": "lower", "points": [[10, -5]], "radius": 20, "amount": 1})).expect("lower");
        assert!(said.ends_with("(10, -5) from 4 to 3."), "{said}");
        lent.document.undo();
        lent.document.undo();
        assert_eq!(lent.text(), YARD);
        assert!(!lent.document.dirty());
    }

    #[test]
    fn a_named_edit_layer_keeps_the_base_locked_and_undoes_its_own_differences() {
        let (folder, mut lent) = yard();
        let source = YARD.replace("size: (128, 128) }", "size: (128, 128), heights: \"terrain/base\", base_locked: true }")
            .replace("    TerrainLayer3D grass", "    TerrainEditLayer3D crater { heights: \"terrain/crater\", strength: 0.5 },\n    TerrainLayer3D grass");
        std::fs::write(&lent.document.path, &source).unwrap();
        lent = Lent::from_file(&lent.document.path).unwrap();
        let mut request = json!({"do": "lower", "points": [[0, 0]], "radius": 8, "amount": 2});
        assert!(doing(folder.path(), &mut lent, request.clone()).unwrap_err().contains("base is locked"));
        assert_eq!(lent.text(), source);
        request["layer"] = json!("crater");
        let said = doing(folder.path(), &mut lent, request).unwrap();
        assert!(said.ends_with("(0, 0) from 0 to -2."), "{said}");
        let height = |lent: &Lent| lent.document.lands.get("terrain/crater").unwrap().heights.height_at(glam::Vec2::ZERO);
        assert_eq!(height(&lent), -4.0);
        assert!(lent.document.lands.get("terrain/base").is_none());
        lent.document.undo();
        assert_eq!(height(&lent), 0.0);
        lent.document.redo();
        assert_eq!(height(&lent), -4.0);
    }

    #[test]
    fn importing_an_exr_creates_one_edit_and_keeps_its_absolute_height() {
        use glam::IVec2;
        use horizon::terrain::{Area, Heights};

        let (folder, mut lent) = yard();
        let patch = Area::new(IVec2::ZERO, IVec2::splat(2));
        let mut source = Heights::new(0.5);
        source.write(patch, &[-1.5, 4.25, -1.5, 4.25]);
        let (bytes, _) = source.to_elevation_exr(patch).unwrap();
        std::fs::write(folder.path().join("patch.exr"), bytes).unwrap();
        doing(folder.path(), &mut lent, json!({"do": "height_map", "points": [], "with": "patch.exr", "map_size": [2, 3]})).unwrap();
        let (_, imported) = lent.document.unsaved_lands().next().unwrap();
        assert_eq!(imported.heights.at(IVec2::new(-2, 0)), -1.5);
        assert_eq!(imported.heights.at(IVec2::new(2, 0)), 4.25);
        assert_eq!(imported.heights.at(IVec2::new(3, 0)), 0.0);
        lent.document.undo();
        assert_eq!(lent.text(), YARD);
        assert!(lent.document.unsaved_lands().next().is_none());
    }

    #[test]
    fn all_of_one_request_goes_and_comes_back_together() {
        let (folder, mut lent) = yard();
        let hill = |at: i32| json!({"do": "raise", "points": [[at, 0]], "radius": 10, "amount": 2});
        doing(folder.path(), &mut lent, hill(-40)).expect("the hill of the person");
        let of_the_person = lent.text().to_owned();
        lent.works_for(Some(7));
        doing(folder.path(), &mut lent, hill(0)).expect("a hill");
        doing(folder.path(), &mut lent, hill(30)).expect("another hill");
        for name in ["Camp", "Fire"] {
            let more = format!("{}\nentity {name} {{\n}}\n", lent.text());
            lent.document.change_text(more).expect("an entity");
        }
        doing(folder.path(), &mut lent, json!({"do": "paint", "points": [[0, 0]], "with": "earth"})).expect("a path");
        lent.works_for(None);
        let whole = lent.text().to_owned();
        lent.document.undo();
        assert_eq!(lent.text(), of_the_person);
        assert_eq!(lent.document.steps(), [true, true]);
        lent.document.redo();
        assert_eq!((lent.text(), lent.document.steps()), (whole.as_str(), [true, false]));
        lent.works_for(Some(8));
        doing(folder.path(), &mut lent, hill(45)).expect("the next request");
        lent.document.undo();
        assert_eq!(lent.text(), whole, "the request before it stays");
        lent.document.undo();
        lent.document.undo();
        assert_eq!(lent.text(), YARD);
    }

    #[test]
    fn a_slope_goes_from_the_ground_to_the_height_that_was_said() {
        let (folder, mut lent) = yard();
        let asked = json!({"do": "slope", "points": [[0, 0], [10, 0], [20, 10, 0]], "radius": 3});
        let said = doing(folder.path(), &mut lent, asked).expect("a slope");
        assert!(said.starts_with("Made a slope on Land from 0 m to 10 m, 27 degrees at its steepest, 3 m to each side"), "{said}");
        assert!(said.ends_with("Heights: (0, 0) from 0 to 0, (10, 0) from 0 to 5, (20, 0) from 0 to 10."), "{said}");
        assert!(doing(folder.path(), &mut lent, json!({"do": "slope", "points": [[0, 0]]})).expect_err("one point").contains("two or more"));
    }

    #[test]
    fn landforms_steps_and_rain_are_one_step_each() {
        let (folder, mut lent) = yard();
        let said = doing(folder.path(), &mut lent, json!({"do": "stamp", "points": [[0, 0], [0, 10]], "with": "plateau", "amount": 12, "radius": 40})).expect("a plateau");
        assert!(said.starts_with("Stamped plateau on Land, 12 m high and 40 m to each side. Heights: (0, 0) from 0 to 1"), "{said}");
        let said = doing(folder.path(), &mut lent, json!({"do": "terrace", "points": [[0, 0]], "amount": 3, "radius": 60})).expect("steps");
        assert!(said.starts_with("Made steps of 3 m on Land within 60 m."), "{said}");
        doing(folder.path(), &mut lent, json!({"do": "erode", "points": [[0, 0]], "amount": 0.4, "radius": 60})).expect("valleys");
        (0..3).for_each(|_| lent.document.undo());
        assert_eq!(lent.text(), YARD);
        let why = doing(folder.path(), &mut lent, json!({"do": "stamp", "points": [[0, 0]], "with": "volcano"})).expect_err("no volcano");
        assert!(why.starts_with("There is no landform volcano. with is mountain, ridge, plateau, crater, dunes, or"), "{why}");
        assert_eq!(lent.text(), YARD);
    }

    #[test]
    fn the_land_goes_into_a_height_map_and_comes_back() {
        let (folder, mut lent) = yard();
        doing(folder.path(), &mut lent, json!({"do": "raise", "points": [[0, 0]], "radius": 50, "amount": 10})).expect("a hill");
        let text = lent.text().to_owned();
        let said = doing(folder.path(), &mut lent, json!({"do": "export", "points": [[0, 0]], "with": "maps/hill.png"})).expect("a file");
        assert_eq!(said, "Wrote Land to maps/hill.png. Black is 0 m, white is 10 m.");
        assert_eq!(lent.text(), text);
        lent.document.undo();
        let said = doing(folder.path(), &mut lent, json!({"do": "height_map", "points": [[0, 0]], "with": "maps/hill.png", "amount": 20})).expect("the hill");
        assert!(said.contains("(0, 0) from 0 to 20"), "{said}");
        for outside in ["../hill.png", "C:/hill.png", "/hill.png"] {
            assert!(doing(folder.path(), &mut lent, json!({"do": "export", "points": [[0, 0]], "with": outside})).is_err(), "{outside}");
        }
        assert!(doing(folder.path(), &mut lent, json!({"do": "export", "points": [[0, 0]], "with": "maps/hill.png"})).is_err(), "it is there already");
        doing(folder.path(), &mut lent, json!({"do": "export", "points": [], "with": "maps/whole.png"})).expect("it is of the only terrain");
    }

    #[test]
    fn a_layer_is_painted_by_its_name_and_an_unknown_one_changes_nothing() {
        let (folder, mut lent) = yard();
        let why = doing(folder.path(), &mut lent, json!({"do": "paint", "points": [[0, 0]], "with": "lava"})).expect_err("no lava");
        assert!(why.starts_with("Land has no lava. It has ") && why.contains("earth") && why.contains("Fir Forest"), "{why}");
        assert_eq!(lent.text(), YARD);
        let said = doing(folder.path(), &mut lent, json!({"do": "paint", "points": [[-20, 0], [20, 0]], "with": "Earth", "radius": 3})).expect("a path");
        assert_eq!(said, "Painted earth on Land, 3 m along the line.");
        assert!(lent.text().contains("mask: ") && lent.document.unsaved_masks().count() == 1, "{}", lent.text());
        lent.document.undo();
        assert_eq!(lent.text(), YARD);
    }

    #[test]
    fn a_biome_brings_what_it_needs_in_the_same_step() {
        let (folder, mut lent) = yard();
        let said = doing(folder.path(), &mut lent, json!({"do": "paint", "points": [[0, 0]], "with": "meadow", "radius": 8})).expect("a meadow");
        assert!(said.starts_with("Painted Meadow on Land, 8 m around the point. No models for Meadow in this project"), "{said}");
        assert!(said.contains("The module Forest Sample contains models for all biomes."), "{said}");
        assert!(lent.text().contains("painted: "), "{}", lent.text());
        lent.document.undo();
        assert_eq!(lent.text(), YARD);
        let why = doing(folder.path(), &mut lent, json!({"do": "add_models", "points": []})).expect_err("no sample here");
        assert!(why.starts_with("The module Forest Sample"), "{why}");
    }

    #[test]
    fn a_river_goes_down_and_a_lake_lies_below_its_shore() {
        let (folder, mut lent) = yard();
        let hill = json!({"do": "raise", "points": [[-40, 0]], "radius": 30, "amount": 6});
        doing(folder.path(), &mut lent, hill).expect("a hill");
        let said = doing(folder.path(), &mut lent, json!({"do": "river", "points": [[-40, 0], [-20, 5], [0, 0], [30, 2]], "radius": 1.5})).expect("a river");
        assert!(said.starts_with("Added the river River, 3 m wide and 1 m deep, from 6 m down to "), "{said}");
        assert!(lent.text().contains("River3D") && lent.text().contains("points: [(0, 0, 0), (20, "), "{}", lent.text());
        let said = doing(folder.path(), &mut lent, json!({"do": "lake", "points": [[35, 35]], "radius": 10, "amount": 2})).expect("a lake");
        assert!(said.starts_with("Added the lake Lake, 20 m across and 2 m deep, with its water at -0.2 m. Heights: (35, 35) from 0 to -2.2."), "{said}");
        lent.document.undo();
        assert!(!lent.text().contains("Water3D") && lent.text().contains("River3D"));
    }

    #[test]
    fn a_road_has_what_it_needs_and_says_which_water_it_crosses() {
        let (folder, mut lent) = yard();
        doing(folder.path(), &mut lent, json!({"do": "river", "points": [[0, -40], [0, 40]]})).expect("a river");
        let before = lent.text().to_owned();
        let said = doing(folder.path(), &mut lent, json!({"do": "road", "points": [[-30, 0], [30, 0]], "radius": 1.5})).expect("a road");
        assert!(said.starts_with("Added the road Road, 3 m wide and 60 m long, painted with earth."), "{said}");
        assert!(said.contains("Crosses River."), "{said}");
        for says in ["Road3D", "terrain_layer: \"earth\"", "mask: \"paint/"] {
            assert!(lent.text().contains(says), "{says}\n{}", lent.text());
        }
        lent.document.undo();
        assert_eq!(lent.text(), before, "one step for all of it");
        let why = doing(folder.path(), &mut lent, json!({"do": "road", "points": [[-30, 0], [30, 0]], "with": "lava"})).expect_err("no lava");
        assert!(why.contains("has no layer lava. It has earth."), "{why}");
        assert_eq!(lent.text(), before);
    }

    #[test]
    fn a_path_mesh_uses_a_project_model_and_can_be_added_to_a_path() {
        let (folder, mut lent) = yard();
        let asked = json!({"do": "path_mesh", "points": [[-30, 0], [30, 0]], "spacing": 4});
        assert!(doing(folder.path(), &mut lent, asked.clone()).expect_err("no model").contains("Select a model"));
        std::fs::create_dir(folder.path().join("models")).expect("a folder");
        std::fs::write(folder.path().join("models/wood_fence.glb"), "").expect("a model");
        let said = doing(folder.path(), &mut lent, asked).expect("a path mesh");
        assert!(said.contains("60 m"), "{said}");
        assert!(lent.text().contains("PathMesh3D") && lent.text().contains("spacing: 4"), "{}", lent.text());
        let name = lent.document.entities.iter().find(|entity| entity.component(PATH_MESH).is_some()).unwrap().name.clone();
        let before = lent.text().to_owned();
        doing(folder.path(), &mut lent, json!({"do": "path_mesh", "target": name, "points": [], "side": "left", "fit": "bend", "with": "models/wood_fence.glb"})).unwrap();
        assert_eq!(lent.text().matches("PathMesh3D").count(), 2);
        assert!(lent.text().contains("fit: bend") && lent.text().contains("side: left"));
        lent.document.undo();
        assert_eq!(lent.text(), before);
        let cable = json!({"do": "cable", "target": name, "points": [], "count": 3});
        doing(folder.path(), &mut lent, cable).unwrap();
        assert!(lent.text().contains("Tube3D") && lent.text().contains("count: 3"));
        lent.document.undo();
        lent.document.undo();
        assert_eq!(lent.text(), YARD);
    }

    #[test]
    fn a_bent_model_added_to_a_road_starts_at_its_edge() {
        let (folder, mut lent) = yard();
        std::fs::write(folder.path().join("curb.glb"), "").unwrap();
        doing(folder.path(), &mut lent, json!({"do": "road", "points": [[-30, 0], [30, 0]]})).unwrap();
        let before = lent.text().to_owned();
        doing(folder.path(), &mut lent, json!({
            "do": "path_mesh", "target": "Road", "points": [], "side": "right", "fit": "bend", "with": "curb.glb"
        })).unwrap();
        let road = lent.document.at_path(&["Road".to_owned()]).unwrap();
        let mesh = lent.document.entities[road].component(PATH_MESH).unwrap();
        assert_eq!(document::field_value(&mesh.fields, lent.text(), &["edge_distance"]), Some("0"));
        lent.document.undo();
        assert_eq!(lent.text(), before);
    }

    #[test]
    fn airborne_paths_keep_their_heights_without_terrain() {
        let (folder, mut lent) = yard();
        let original = "scene 3d
";
        lent.document = Document::parse(lent.document.path.clone(), original.into()).unwrap();
        std::fs::write(folder.path().join("rail.glb"), "").unwrap();
        for (what, reference) in [("cable", None), ("pipe", None), ("path_mesh", Some("rail.glb"))] {
            let asked = json!({"do": what, "points": [[1, 5, 2], [4, 7, 6]], "with": reference});
            doing(folder.path(), &mut lent, asked).unwrap();
            assert!(lent.text().contains("(3, 2, 4)"), "{}", lent.text());
            assert_eq!(lent.document.unsaved_lands().count(), 0);
            lent.document.undo();
            assert_eq!(lent.text(), original);
        }
    }

    #[test]
    fn attaching_a_pipe_sets_sharp_corners_in_the_same_edit() {
        let (folder, mut lent) = yard();
        let original = "scene 3d

entity Span { Path3D path {} }
";
        lent.document = Document::parse(lent.document.path.clone(), original.into()).unwrap();
        std::fs::write(folder.path().join("wrong.glb"), "").unwrap();
        assert!(doing(folder.path(), &mut lent, json!({"do": "pipe", "target": "Span", "points": [], "surface": "wrong.glb"}))
            .unwrap_err().contains(".material.hor"));
        assert_eq!(lent.text(), original);
        doing(folder.path(), &mut lent, json!({"do": "pipe", "target": "Span", "points": []})).unwrap();
        assert!(lent.text().contains("corners: sharp") && lent.text().contains("Tube3D"));
        lent.document.undo();
        assert_eq!(lent.text(), original);
    }

    /// The ground that a hole takes away is where it lies.
    #[test]
    fn a_hole_is_put_on_the_ground() {
        let (folder, mut lent) = yard();
        doing(folder.path(), &mut lent, json!({"do": "raise", "points": [[0, 0]], "radius": 30, "amount": 4})).expect("a hill");
        let text = format!("{}\nentity Shaft {{\n    position: (0, 0, 0),\n    TerrainHole3D hole {{ size: (6, 6) }},\n}}\n", lent.text());
        let mut document = Document::parse(lent.document.path.clone(), text).expect("a scene");
        document.lands = lent.document.lands.clone();
        let hole = document.entities.iter().position(|entity| entity.name == "Shaft").expect("the hole");
        let measurer = super::super::super::viewport3d::measure::Measurer::new(Library3D::new(folder.path()), &document, &|| true);
        let moved = measurer.set_down(&document, &[(hole, vec![])], &[hole]).expect("the hill");
        assert!((moved[0].1 - 4.0).abs() < 0.1, "{moved:?}");
    }

    #[test]
    fn who_asks_for_another_place_hears_where_the_land_is() {
        let (folder, mut lent) = yard();
        let why = doing(folder.path(), &mut lent, json!({"do": "raise", "points": [[500, 0]]})).expect_err("nothing there");
        assert_eq!(why, "There is no terrain at (500, 0). There is Land from (-64, -64) to (64, 64).");
        assert_eq!(lent.text(), YARD);
    }

    #[test]
    fn thermal_erosion_erodes_slopes_and_refuses_invalid_talus() {
        let (folder, mut lent) = yard();
        doing(folder.path(), &mut lent, json!({"do": "raise", "points": [[0, 0]], "radius": 8, "amount": 12})).expect("a steep peak");
        let before_erode = lent.text().to_owned();
        for bad in [90.0, 95.0, -5.0] {
            let why = doing(folder.path(), &mut lent, json!({"do": "erode", "points": [[0, 0]], "radius": 16, "amount": 0.8, "talus": bad}))
                .expect_err("invalid talus must be refused");
            assert!(why.contains("below 90"), "{bad}: {why}");
            assert_eq!(lent.text(), before_erode);
        }
        let peak_before = lent.document.lands.get(
            lent.document.unsaved_lands().next().unwrap().0
        ).unwrap().heights.height_at(Vec2::ZERO);
        let said = doing(folder.path(), &mut lent, json!({"do": "erode", "points": [[0, 0]], "radius": 16, "amount": 1.0, "talus": 25})).expect("thermal erosion");
        assert!(said.contains("Eroded scree on Land") && said.contains("25 degrees"), "{said}");
        let peak_after = lent.document.lands.get(
            lent.document.unsaved_lands().next().unwrap().0
        ).unwrap().heights.height_at(Vec2::ZERO);
        assert!(peak_after < peak_before, "thermal erosion should lower steep peak: {peak_before} -> {peak_after}");
        lent.document.undo();
        let peak_undone = lent.document.lands.get(
            lent.document.unsaved_lands().next().unwrap().0
        ).unwrap().heights.height_at(Vec2::ZERO);
        assert!((peak_undone - peak_before).abs() < 1e-4, "undo restores peak: {peak_undone} vs {peak_before}");
    }

    #[test]
    fn terrain_refuses_erosion_and_height_map_fields_on_unrelated_actions() {
        let (folder, mut lent) = yard();
        let original = lent.text().to_owned();
        let cases = [
            (json!({"do": "smooth", "points": [[0, 0]], "talus": 30}), "talus"),
            (json!({"do": "raise", "points": [[0, 0]], "map_mode": "add"}), "map_mode"),
            (json!({"do": "raise", "points": [[0, 0]], "height_range": [0, 10]}), "height_range"),
            (json!({"do": "raise", "points": [[0, 0]], "map_size": [10, 10]}), "map_size"),
            (json!({"do": "raise", "points": [[0, 0]], "map_position": [2, 2]}), "map_position"),
        ];
        for (request, field) in cases {
            let why = doing(folder.path(), &mut lent, request).expect_err("mismatched field must be refused");
            assert!(why.contains(field), "error for {field} should name it: {why}");
            assert_eq!(lent.text(), original);
        }
    }
}
