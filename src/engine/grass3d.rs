//! Paints grass and other plants on the ground in the 3D view, and lets them grow there. The tool that pulls the faces of
//! blocks is a brush where a field of plants, a [ground of layers](super::ground3d) or [land](super::sculpt3d) is chosen.
//!
//! While the brush is down the view shows its paint without a word in the document, which gets the text once at the end.

use std::path::Path;
use std::sync::Arc;

use glam::{Affine3, Vec2, Vec3, Vec3Swizzles};
use horizon::components3d::{
    AssetPath, Collider3D, ColliderShape3D, Terrain3D, GroundPart3D, Mesh3D, PlantField3D, PlantKind3D, PlantPaint,
    Landscape3D, Plants3D,
};
use horizon::core::diagnostics::SlowRender;
use horizon::physics3d::{Filter, Physics3D};
use horizon::scene::{ComponentId, EntityId, Spatial, Transform3D, World};
use horizon::scene3d::streaming::{Streaming3D, landscape};
use horizon::terrain::{self, HeightMap, Reach};
use horizon_core::Rect;
use horizon_input::{InputEvent, Key};
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Shape};

use super::document::{self, Document};
use super::gizmos::Tool;
use super::ground3d::{self, GROUND};
use super::landscape_brush::{self, LANDSCAPE, Target};
use super::nature_set::Offer;
use super::sculpt3d::{self, Lies, Work};
use super::world3d::DocumentWorld3D;
use super::{EngineWorkspaceView, biomes3d};

pub(super) const GRASS: &str = "PlantField3D";
pub(super) const KIND: &str = "PlantKind3D";

/// How far away the ground may be that is painted on, in metres.
const FAR: f32 = 1_000.0;
/// The smallest and the largest brush, in metres.
pub(super) const RADIUS: (f32, f32) = (0.5, 50.0);
/// The same of a stamp, and how high it can be.
const VAST: (f32, f32) = (5.0, 500.0);
const TALL: (f32, f32) = (0.5, 500.0);
const STEP: (f32, f32) = (0.25, 25.0);
/// The most that the end of a ramp is above or below the ground, in metres.
const HIGHER: f32 = 20.0;

/// What the brush changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Paints {
    /// How much there is of the blades and of every kind of plant beside them, each by its own share.
    Everything,
    /// How much grass there is.
    Density,
    /// How much there is of one kind of plant, by its place among those of the entity.
    Kind(usize),
    /// How tall it is.
    Height,
    /// Where a layer of the ground lies.
    Layer(GroundPart3D),
    /// How high the land is.
    Land(terrain::Tool),
    /// All that belongs to a kind of place, by its place among [`BIOMES`](biomes3d::BIOMES).
    Biome(usize),
    /// An even slope from where the button goes down to where it is let go.
    Ramp,
    /// A landform in one go, by its place among [`FORMS`](sculpt3d::FORMS). The one after them is a height map.
    Stamp(usize),
    Streamed(Target),
}

impl Paints {
    /// Whether it is about the ground itself, and not only about what stands on it.
    pub fn is_ground(self) -> bool {
        matches!(self, Self::Layer(_) | Self::Land(_) | Self::Biome(_) | Self::Streamed(Target::Layer(_))) || self.is_placed()
    }

    /// Whether a press places one thing, and doesn't go on for as long as it is held.
    pub fn is_placed(self) -> bool {
        matches!(self, Self::Ramp | Self::Stamp(_))
    }

    pub fn mode(self) -> Mode {
        match self {
            Self::Biome(_) => Mode::Biomes,
            Self::Land(_) | Self::Ramp | Self::Stamp(_) => Mode::Sculpt,
            Self::Layer(_) | Self::Streamed(Target::Layer(_)) => Mode::Paint,
            Self::Everything | Self::Density | Self::Kind(_) | Self::Height | Self::Streamed(_) => Mode::Foliage,
        }
    }
}

/// What somebody is asked a file for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapAsked {
    /// A height map to read.
    Take,
    /// A height map to preview for an edit layer.
    Layer,
    /// Where the terrain is written to as one.
    Give,
}

/// What the brush is out for, a tab each at the top of its panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Biomes,
    Sculpt,
    Paint,
    Foliage,
}

impl Mode {
    pub const ALL: [(Self, &str, &str); 4] = [
        (Self::Biomes, "Biomes", "Paint ground, vegetation and props of a biome"),
        (Self::Sculpt, "Sculpt", "Raise, lower and smooth the terrain"),
        (Self::Paint, "Paint", "Paint the terrain layers, for example paths"),
        (Self::Foliage, "Foliage", "Paint grass and single plant types"),
    ];
    /// The first one of these that there is something for is open until somebody has chosen one.
    const FIRST: [Self; 4] = [Self::Biomes, Self::Foliage, Self::Sculpt, Self::Paint];
}

/// Something the brush can paint on what is chosen.
pub(super) struct Tab {
    pub paints: Paints,
    pub name: String,
    pub says: String,
}

pub(super) struct Brush {
    /// The mode that somebody has chosen, and what they last painted in each.
    mode: Option<Mode>,
    chosen: [Option<Paints>; 4],
    /// The page of the single plants that is open. There can be dozens of them, so they are closed at first.
    pub kinds: Option<usize>,
    /// Metres. Terrain and whole places have another one, because hills and woods are larger than a patch of flowers.
    radius: f32,
    wide: f32,
    /// How much of the way to its density it goes at each place of the pointer.
    strength: f32,
    /// How dense the plants get that it paints, from 0 to 1.
    density: f32,
    /// How tall it gets, from 0 to 1, where 1 is as tall as the field lets it grow.
    height: f32,
    /// How much of the layer there is in the end where it paints one, from 0 to 1.
    amount: f32,
    /// How it gets weaker towards its edge where it sculpts, by its place among [`EDGES`](sculpt3d::EDGES).
    edge: usize,
    /// Metres from the middle of a stamp to its edge, how high it is and its share of a whole turn.
    vast: f32,
    tall: f32,
    turn: f32,
    /// Metres of a step.
    step: f32,
    /// The angle a scree slope settles at, in degrees.
    talus: f32,
    /// How far a ramp runs out to its sides, as a share of its width, and how much higher its end is than the ground.
    shoulder: f32,
    higher: f32,
    /// The height map that was chosen last, with its name.
    map: Option<(String, Arc<HeightMap>)>,
    pub edit_layer: Option<AssetPath>,
    pub shows_edit_layers: bool,
    pub layer_menu: Option<usize>,
    pub layer_strength: Option<sculpt3d::layers::StrengthDrag>,
    pub erosion: Option<sculpt3d::weather::Erosion>,
    pub height_import: Option<sculpt3d::height_maps::Import>,
    pub height_export: Option<sculpt3d::height_maps::Export>,
    stroke: Option<Stroke>,
    pub canvas: Canvas3D,
    /// What the project can't give the biome that was chosen last. The panel says so below the tiles.
    pub lacks: Vec<String>,
    /// The models that it can have instead.
    pub offer: Offer,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            mode: None,
            chosen: [None; 4],
            kinds: None,
            radius: 2.0,
            wide: 8.0,
            strength: 0.35,
            density: 1.0,
            height: 0.3,
            amount: 1.0,
            edge: 0,
            vast: 40.0,
            tall: 20.0,
            turn: 0.0,
            step: 2.0,
            talus: 35.0,
            shoulder: 0.5,
            higher: 0.0,
            map: None,
            edit_layer: None,
            shows_edit_layers: false,
            layer_menu: None,
            layer_strength: None,
            erosion: None,
            height_import: None,
            height_export: None,
            stroke: None,
            canvas: Canvas3D::default(),
            lacks: vec![],
            offer: Offer::default(),
        }
    }
}

/// What is painted while the button is held. All of it is one step of undo.
struct Stroke {
    on: On,
    erase: bool,
    strength: f32,
    /// The density, the height or the amount it goes to.
    wanted: f32,
    last: Option<Vec3>,
    before: String,
}

enum On {
    Plants { index: usize, size: Vec3, middle: Vec3, height: bool, painted: Vec<Painted> },
    Ground(ground3d::Stroke),
    Land(Box<sculpt3d::Stroke>),
    Placed(Box<sculpt3d::Placed>),
    Biome(Box<biomes3d::Stroke>),
    Landscape(Box<landscape_brush::Stroke>),
}

/// What a stroke changes in one component.
struct Painted {
    component: usize,
    /// The same component in the world of the view.
    id: ComponentId,
    paint: Arc<PlantPaint>,
    /// How dense it is where nobody has painted.
    usual: f32,
}

impl Brush {
    pub fn is_painting(&self) -> bool {
        self.stroke.is_some()
    }

    /// How large it is for what it paints, in metres.
    pub fn radius(&self, paints: Paints) -> f32 {
        match paints {
            Paints::Land(_) | Paints::Biome(_) | Paints::Ramp => self.wide,
            Paints::Stamp(_) => self.vast,
            _ => self.radius,
        }
    }

    fn radius_mut(&mut self, paints: Paints) -> &mut f32 {
        match paints {
            Paints::Land(_) | Paints::Biome(_) | Paints::Ramp => &mut self.wide,
            Paints::Stamp(_) => &mut self.vast,
            _ => &mut self.radius,
        }
    }

    /// The smallest and the largest it can be, in metres. A mountain is larger than what one paints.
    fn sizes(paints: Paints) -> (f32, f32) {
        if matches!(paints, Paints::Stamp(_)) { VAST } else { RADIUS }
    }

    /// Takes a height map to stamp.
    pub fn take_map(&mut self, name: String, map: HeightMap) {
        self.map = Some((name, Arc::new(map)));
        self.choose(Paints::Stamp(sculpt3d::MAP));
    }

    /// What a stamp shows. Each press is another mountain. `None` if no height map was chosen.
    fn map(&self, which: usize) -> Option<Arc<HeightMap>> {
        match sculpt3d::FORMS.get(which) {
            Some((form, _)) => Some(Arc::new(form.map(document::next_revision() as i32))),
            None => self.map.as_ref().map(|(_, map)| map.clone()),
        }
    }

    /// Whether it is to stamp a height map and nobody has chosen one.
    pub fn lacks_map(&self, paints: Paints) -> bool {
        paints == Paints::Stamp(sculpt3d::MAP) && self.map.is_none()
    }

    /// The name of the height map, if that is what it stamps.
    pub fn map_name(&self, paints: Option<Paints>) -> Option<&str> {
        self.map.as_ref().filter(|_| paints == Some(Paints::Stamp(sculpt3d::MAP))).map(|(name, _)| name.as_str())
    }

    fn resize(&mut self, paints: Paints, larger: bool) {
        let radius = self.radius(paints) * if larger { 1.25 } else { 0.8 };
        let (least, most) = Self::sizes(paints);
        *self.radius_mut(paints) = radius.clamp(least, most);
        if let Some(Stroke { on: On::Land(land), .. }) = &mut self.stroke {
            land.resize(self.wide);
        }
    }

    pub fn choose(&mut self, paints: Paints) {
        self.turn_to(paints.mode());
        self.chosen[paints.mode() as usize] = Some(paints);
    }

    pub fn turn_to(&mut self, mode: Mode) {
        self.mode = Some(mode);
    }

    /// Opens a page of the single plants. Closing them gives the brush back to all plants, since nobody would see what it paints.
    pub fn show_kinds(&mut self, page: Option<usize>) {
        self.kinds = page;
        let chosen = &mut self.chosen[Mode::Foliage as usize];
        if page.is_none() && matches!(chosen, Some(Paints::Kind(_))) {
            *chosen = Some(Paints::Everything);
        }
    }

    /// The biome that was chosen last.
    pub fn biome(&self) -> Option<usize> {
        self.chosen[Mode::Biomes as usize].and_then(|paints| if let Paints::Biome(which) = paints { Some(which) } else { None })
    }

    /// The mode it is in for what there is to paint.
    pub fn mode(&self, rows: &[Vec<Tab>]) -> Option<Mode> {
        let has = |mode: &Mode| rows.iter().flatten().any(|tab| tab.paints.mode() == *mode);
        self.mode.filter(has).or_else(|| Mode::FIRST.into_iter().find(has))
    }

    /// What it paints of all that it could. The base lies everywhere already, so it is not what one begins with, and a whole place is
    /// painted only by somebody who has chosen one.
    pub fn active(&self, rows: &[Vec<Tab>]) -> Option<Paints> {
        let mode = self.mode(rows)?;
        let all = || rows.iter().flatten().map(|tab| tab.paints).filter(|paints| paints.mode() == mode);
        let base = |paints| matches!(paints, Paints::Layer(GroundPart3D::Base) | Paints::Streamed(Target::Layer(GroundPart3D::Base)));
        let first = || all().find(|paints| !base(*paints)).or_else(|| all().next()).filter(|_| mode != Mode::Biomes);
        all().find(|paints| self.chosen[mode as usize] == Some(*paints)).or_else(first)
    }

    /// Where its three sliders stand, from 0 to 1, and what they say.
    pub fn sliders(&self, paints: Paints) -> [(f32, String); 3] {
        let radius = self.radius(paints);
        let (least, most) = Self::sizes(paints);
        let size = (radius / least).ln() / (most / least).ln();
        let second = match paints {
            Paints::Stamp(_) => (self.turn, format!("Rotation  {:.0}\u{b0}", self.turn * 360.0)),
            Paints::Ramp => (self.shoulder, format!("Shoulder  {:.1} m", self.shoulder * radius)),
            _ => (self.strength, format!("Strength  {:.0} %", self.strength * 100.0)),
        };
        [
            (size, format!("Size  {radius:.1} m")),
            second,
            match paints {
                Paints::Layer(_) | Paints::Streamed(Target::Layer(_)) => (self.amount, format!("Amount  {:.0} %", self.amount * 100.0)),
                Paints::Density | Paints::Everything | Paints::Kind(_) | Paints::Biome(_) | Paints::Streamed(_) => {
                    (self.density, format!("Density  {:.0} %", self.density * 100.0))
                }
                Paints::Height => (self.height, format!("Height  {:.0} %", self.height * 100.0)),
                Paints::Stamp(_) => ((self.tall / TALL.0).ln() / (TALL.1 / TALL.0).ln(), format!("Height  {:.1} m", self.tall)),
                Paints::Ramp => (self.higher / HIGHER * 0.5 + 0.5, format!("End height  {:+.1} m", self.higher)),
                Paints::Land(terrain::Tool::Terrace) => {
                    ((self.step / STEP.0).ln() / (STEP.1 / STEP.0).ln(), format!("Step height  {:.1} m", self.step))
                }
                Paints::Land(terrain::Tool::Thermal) => ((self.talus - 5.0) / 80.0, format!("Talus angle  {:.0}°", self.talus)),
                Paints::Land(_) => (self.edge as f32 / 2.0, format!("Edge  {}", sculpt3d::EDGES[self.edge].1)),
            },
        ]
    }

    /// Moves one of the sliders.
    pub fn slide(&mut self, paints: Paints, which: usize, share: f32) {
        let share = share.clamp(0.0, 1.0);
        match which {
            0 => {
                let (least, most) = Self::sizes(paints);
                *self.radius_mut(paints) = least * (most / least).powf(share);
            }
            1 if matches!(paints, Paints::Stamp(_)) => self.turn = (share * 72.0).round() / 72.0,
            1 if paints == Paints::Ramp => self.shoulder = share,
            // One without any strength would seem broken.
            1 => self.strength = share.max(0.05),
            _ => match paints {
                Paints::Height => self.height = share,
                Paints::Layer(_) | Paints::Streamed(Target::Layer(_)) => self.amount = share,
                Paints::Density | Paints::Everything | Paints::Kind(_) | Paints::Biome(_) | Paints::Streamed(_) => self.density = share,
                Paints::Stamp(_) => self.tall = TALL.0 * (TALL.1 / TALL.0).powf(share),
                Paints::Ramp => self.higher = ((share * 2.0 - 1.0) * HIGHER * 2.0).round() * 0.5,
                Paints::Land(terrain::Tool::Terrace) => self.step = STEP.0 * (STEP.1 / STEP.0).powf(share),
                Paints::Land(terrain::Tool::Thermal) => self.talus = (5.0 + 80.0 * share).round(),
                Paints::Land(_) => self.edge = (share * 2.0).round() as usize,
            },
        }
    }

    /// What Ctrl does with it.
    pub fn undoes(paints: Paints) -> &'static str {
        match paints {
            Paints::Layer(_) | Paints::Streamed(Target::Layer(_)) => "restores the base layer",
            Paints::Density | Paints::Streamed(Target::Grass) => "removes grass",
            Paints::Everything | Paints::Kind(_) | Paints::Streamed(Target::Trees(_)) => "removes plants",
            Paints::Height => "restores the height",
            Paints::Land(tool) => sculpt3d::undoes(tool),
            Paints::Biome(_) => "clears the area",
            Paints::Ramp => "has no effect",
            Paints::Stamp(_) => "digs it out",
        }
    }
}

/// What the brush can paint on an entity. First whole places if it is a terrain, then all of its plants at once, then its blades and each kind of plant, and then its
/// ground. Names need room, so there are two in a row.
pub(super) fn rows(document: &Document, index: usize, scene: &DocumentWorld3D) -> Vec<Vec<Tab>> {
    let node = &document.entities[index];
    let has = |kind: &str| node.components.iter().any(|component| component.kind == kind);
    let tab = |paints, name: &str| Tab { paints, name: name.into(), says: "Paint target".into() };
    let mut rows = vec![];
    if has(LANDSCAPE) && let Some(stream) = scene.world.resources.get::<Streaming3D>() {
        let kind = |target, name| tab(Paints::Streamed(target), name);
        rows.push(vec![kind(Target::Grass, "Grass")]);
        let mut models: Vec<_> = stream.source.plant_groups().iter().flat_map(|group| group.members.iter().map(|member| member.template)).collect();
        models.sort_unstable();
        models.dedup();
        let named: Vec<(usize, String, String)> = models
            .into_iter()
            .filter_map(|model| {
                let raw = stream.names.get(model)?;
                let clean = raw.strip_prefix("landscape:").unwrap_or(raw);
                Some((model, landscape_tree_name(raw), clean.to_owned()))
            })
            .collect();
        for chunk in named.chunks(2) {
            rows.push(
                chunk
                    .iter()
                    .map(|(model, label, full)| Tab {
                        paints: Paints::Streamed(Target::Trees(*model)),
                        name: label.clone(),
                        says: full.clone(),
                    })
                    .collect(),
            );
        }
        use GroundPart3D::{Base, Blue, Green, Red};
        rows.push(vec![kind(Target::Layer(Base), "Base"), kind(Target::Layer(Red), "Red Layer")]);
        rows.push(vec![kind(Target::Layer(Green), "Green Layer"), kind(Target::Layer(Blue), "Blue Layer")]);
        return rows;
    }
    let terrain = scene.id_of(index).and_then(|id| scene.world.get::<Terrain3D>(id));
    if has(GROUND) && terrain.is_some_and(|terrain| !terrain.heights.is_empty() && !terrain.vertex_colors) {
        rows.push(biomes3d::tabs());
    }
    if has(GRASS) {
        let models = node.components.iter().filter(|component| component.kind == KIND).map(|component| {
            let asset = document::field_value(&component.fields, &document.source, &["asset"]).map(document::unquote);
            (name_of(&asset.unwrap_or_default()), &component.name)
        });
        let models: Vec<_> = models.collect();
        // Two of the same model are told apart by what the scene calls them.
        let is_twice = |model: &String| models.iter().filter(|(name, _)| name == model).count() > 1;
        let named = models.iter().map(|(model, own)| if is_twice(model) && !own.is_empty() { own.as_str() } else { model.as_str() });
        let kinds: Vec<Tab> = named.enumerate().map(|(at, name)| tab(Paints::Kind(at), name)).collect();
        if !kinds.is_empty() {
            let says = "Grass blades and all plant types together, in their relative density".into();
            rows.push(vec![Tab { paints: Paints::Everything, name: "All Plants".into(), says }]);
        }
        rows.push(vec![tab(Paints::Density, "Blades"), tab(Paints::Height, "Height")]);
        let mut kinds = kinds.into_iter().peekable();
        while kinds.peek().is_some() {
            rows.push(kinds.by_ref().take(2).collect());
        }
    }
    if has(GROUND)
        && let Some(entity) = scene.id_of(index).and_then(|id| scene.world.entity(id))
    {
        if entity.components::<Terrain3D>().next().is_some_and(|ground| !ground.heights.is_empty()) {
            rows.extend(sculpt3d::tabs());
        }
        // A layer without a picture is known by the name it has in the scene.
        let named = |paint: GroundPart3D| {
            let mut layers = node.components.iter().filter(|component| component.kind == "TerrainLayer3D");
            layers.find(|layer| {
                let own = document::field_value(&layer.fields, &document.source, &["paint"]).unwrap_or("base");
                own.trim_matches('"').eq_ignore_ascii_case(&format!("{paint:?}"))
            })
        };
        let mut tabs = ground3d::tabs(entity, |paint| Some(named(paint)?.name.clone())).into_iter().peekable();
        while tabs.peek().is_some() {
            rows.push(tabs.by_ref().take(2).collect());
        }
    }
    rows
}

/// What a tab calls a model: its part, or the file it is.
fn name_of(asset: &str) -> String {
    let name = asset.rsplit(['/', '#']).next().unwrap_or_default();
    let name = name.split_once('.').filter(|_| !asset.contains('#')).map_or(name, |(name, _)| name);
    if name.is_empty() { "No Model".into() } else { name.into() }
}

fn landscape_tree_name(raw: &str) -> String {
    name_of(raw.strip_prefix("landscape:").unwrap_or(raw))
}

/// Brings the ground up to date when something in the scene has changed, and lets the plants on it grow by a frame.
/// Whether there is more to come. `provide` hands the shapes of the models to physics.
pub(super) fn grow(
    scene: &mut DocumentWorld3D,
    fields: &[(horizon::scene::ComponentId, Vec3)],
    changed: bool,
    provide: impl FnOnce(&mut horizon::scene::World),
) -> bool {
    let _slow = SlowRender::scope("plants of the scene", "grow");
    let world = &mut scene.world;
    if changed || !world.resources.contains::<Physics3D>() {
        provide(world);
        Plants3D::find_ground(world);
    }
    Plants3D::grow(world, fields) || world.resources.get::<Plants3D>().is_some_and(Plants3D::is_growing)
}

/// The model whose ground is painted, alone in a world where it can be touched. In the scene it may have no collider, or
/// something may stand on it.
#[derive(Default)]
pub(super) struct Canvas3D {
    world: World,
    is: Option<(AssetPath, EntityId)>,
    /// Where the model stands in the scene.
    place: Affine3,
    /// Land is touched where its heights are, which are there a frame before anything collides with them.
    pub land: Option<Lies>,
}

impl Canvas3D {
    /// Takes the model of the chosen entity. An entity without one is touched where the scene collides.
    pub fn take(&mut self, scene: &World, chosen: Option<EntityId>, provide: impl FnOnce(&mut World)) {
        self.land = chosen.and_then(|id| Lies::of(scene, id, scene.get::<Terrain3D>(id)?, scene.world_matrix(id)?));
        let model = chosen.and_then(|id| {
            scene.get::<Terrain3D>(id)?;
            Some((scene.get::<Mesh3D>(id)?.asset.clone(), scene.world_matrix(id)?))
        });
        let Some((asset, place)) = model else {
            if self.is.is_some() {
                *self = Self { land: self.land.take(), ..Self::default() };
            }
            return;
        };
        self.place = place;
        if self.is.as_ref().is_none_or(|(known, _)| *known != asset) {
            self.world = World::new();
            let id = self.world.spawn("Ground");
            self.world.set_spatial(id, Spatial::D3(Transform3D::default()));
            self.world.add(id, Mesh3D { asset: asset.clone(), ..Default::default() });
            self.world.add(id, Collider3D { shape: ColliderShape3D::Mesh, ..Default::default() });
            self.is = Some((asset, id));
        }
        provide(&mut self.world);
        Plants3D::find_ground(&mut self.world);
    }

    /// Whether another entity has been chosen since, or its model is another one.
    pub fn is_of_another(&self, scene: &World, chosen: Option<EntityId>) -> bool {
        let land = chosen.and_then(|id| Some((id, scene.get::<Terrain3D>(id)?, scene.world_matrix(id)?)));
        let land = land.filter(|(_, terrain, _)| !terrain.heights.is_empty());
        // Until its heights are read it is asked for in every frame.
        let same = self.land.as_ref().zip(land).is_some_and(|(own, (id, terrain, place))| own.is_of(id, terrain, place));
        if !same && (self.land.is_some() || land.is_some()) {
            return true;
        }
        let model = chosen.filter(|id| scene.get::<Terrain3D>(*id).is_some()).and_then(|id| scene.get::<Mesh3D>(id));
        model.map(|model| &model.asset) != self.is.as_ref().map(|(asset, _)| asset)
    }

    fn touch(&self, (from, along): (Vec3, Vec3)) -> Option<Vec3> {
        let physics = self.world.resources.get::<Physics3D>()?;
        let back = self.place.inverse();
        let along = back.transform_vector3(along.normalize_or_zero());
        let hit = physics.raycast(back.transform_point3(from), along, FAR * along.length(), Filter::default())?;
        Some(self.place.transform_point3(hit.point))
    }
}

/// The ground that a ray meets first. Plants grow only where the scene collides, so their brush paints nowhere else.
fn ground(scene: &DocumentWorld3D, own: &Canvas3D, layer: bool, ray: (Vec3, Vec3)) -> Option<Vec3> {
    if layer && let Some(land) = &own.land {
        return land.touch(&scene.world, ray, FAR);
    }
    if layer && own.is.is_some() {
        return own.touch(ray);
    }
    let physics = scene.world.resources.get::<Physics3D>()?;
    physics.raycast(ray.0, ray.1, FAR, Filter::default()).map(|hit| hit.point)
}

/// Whether a place is outside of the box around `middle` that a field of plants has. Nothing grows there, whatever is painted.
fn ends_before(size: Vec3, middle: Vec3, at: Vec3) -> bool {
    (at - middle).abs().cmpgt(size * 0.5).any()
}

/// How large a field has to be so that a brush paints in it all around a place. It keeps its middle, and with that what was
/// painted stays where it is.
fn as_far_as(size: Vec3, middle: Vec3, at: Vec3, radius: f32) -> Vec3 {
    // Hills go on a little higher than the place itself.
    let room = Vec3::new(radius, 2.0, radius);
    let wanted = (((at - middle).abs() + room) * 2.0).ceil();
    let grown = |axis: usize| if (at - middle)[axis].abs() > size[axis] * 0.5 { wanted[axis] } else { size[axis] };
    Vec3::new(grown(0), grown(1), grown(2))
}

/// What the brush says at a place where the field ends, `None` inside of it. A press there makes the field larger, when it is
/// to paint plants.
pub(super) fn says_at(scene: &DocumentWorld3D, index: usize, brush: &Brush, paints: Paints, at: Vec3) -> Option<&'static str> {
    let id = scene.id_of(index).filter(|_| !paints.is_ground())?;
    let field = scene.world.get::<PlantField3D>(id)?;
    let ends = ends_before(field.size, scene.world.world_matrix(id)?.translation.into(), at);
    ends.then_some(if brush.is_painting() || paints == Paints::Height {
        "End of the plant field"
    } else {
        "End of the plant field. Click to extend it."
    })
}

/// The place that the brush would paint around with the pointer looking along `ray`, and the ring there. It is a little above the
/// ground, so that it is seen on it. `None` without any ground.
pub(super) fn ring(theme: &Theme, ray: (Vec3, Vec3), scene: &DocumentWorld3D, brush: &Brush, paints: Paints) -> Option<(Vec3, Shape)> {
    let (layer, radius) = (paints.is_ground(), brush.radius(paints));
    let landscape = if matches!(paints, Paints::Streamed(_)) { scene.world.resources.get::<Streaming3D>() } else { None };
    let middle = if let Some(stream) = landscape { landscape_brush::touch(stream, ray, FAR) } else { ground(scene, &brush.canvas, layer, ray) }?;
    let around = (0..48).map(|step| {
        let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
        middle + Vec3::new(cos, 0.0, sin) * radius
    });
    // It goes up and down with the land.
    let mut places = match (&brush.canvas.land, landscape) {
        (_, Some(stream)) => around.map(|mut at| {
            if let Some((height, _)) = stream.active.surface(at.xz()) {
                at.y = height;
            }
            at
        }).collect(),
        (Some(land), _) if layer => land.below(&scene.world, around),
        _ => around
            .map(|from| {
                let on = ground(scene, &brush.canvas, layer, (from + Vec3::Y * radius, Vec3::NEG_Y));
                on.filter(|on| (on.y - middle.y).abs() < radius).unwrap_or(from)
            })
            .collect(),
    };
    places.iter_mut().for_each(|place| place.y += 0.02);
    let erases = brush.stroke.as_ref().is_some_and(|stroke| stroke.erase);
    let ink = if erases { theme.danger } else { theme.accent };
    Some((middle, Shape::new(Form::Line { places, is_closed: true }).lined(2.0, ink)))
}

impl EngineWorkspaceView {
    /// The chosen entity with a field of plants or a ground on it, while the brush is out.
    pub(super) fn chosen_to_paint(&self) -> Option<usize> {
        self.paintable().filter(|_| self.viewport.tool == Tool::Rect)
    }

    /// The same whatever tool there is.
    pub(super) fn paintable(&self) -> Option<usize> {
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = &document.entities[index];
        let paintable = node.components.iter().any(|component| matches!(component.kind.as_str(), GRASS | GROUND | LANDSCAPE));
        (paintable && !node.locked(&document.source)).then_some(index)
    }

    fn begin_landscape(&mut self, index: usize, target: Target, point: Vec2, area: Rect, erase: bool) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        if view.landscape_owner(document).is_some() {
            return true;
        }
        let Some(component) = document.entities[index].components.iter().position(|part| part.kind == LANDSCAPE) else { return false };
        let scene = &view.scene;
        let world = &scene.world;
        let Some(land) = scene.id_of(index).and_then(|id| world.get::<Landscape3D>(id)) else { return true };
        if !landscape::wanted(world).is_some_and(|wanted| std::ptr::eq(wanted, land)) {
            return true;
        }
        let Some(stream) = world.resources.get::<Streaming3D>() else { return true };
        let ray = view.stage.camera.ray(point - area.min(), area.size());
        if landscape_brush::touch(stream, ray, FAR).is_none() {
            return true;
        }
        let before = document.source.clone();
        match landscape_brush::Stroke::begin(document, &view.library.root, (index, component), land, stream, target) {
            Ok(stroke) => {
                let Brush { strength, density, amount, .. } = view.brush;
                let wanted = if matches!(target, Target::Layer(_)) { amount } else { density };
                view.brush.stroke = Some(Stroke { on: On::Landscape(Box::new(stroke)), erase, strength, wanted, last: None, before });
                self.stroke(point, area);
            }
            Err(error) => self.push_console(error, true),
        }
        true
    }

    /// The chosen field of plants, while the brush is out.
    pub(super) fn field_to_paint(&self) -> Option<usize> {
        let index = self.chosen_to_paint()?;
        self.document.as_ref()?.entities[index].component(GRASS).map(|_| index)
    }

    /// Gives a field one more kind of plant, and the brush paints it from then on. None of them stand anywhere until then, or
    /// they would be all over the field.
    pub(super) fn add_plants(&mut self, index: usize, model: Option<&str>) {
        let Some(document) = &mut self.document else { return };
        let count = document.entities[index].components.iter().filter(|component| component.kind == KIND).count();
        let asset = model.map(document::quoted);
        let fields = asset.iter().map(|asset| ("asset", &**asset)).chain([("density", "0")]);
        let result = document.add_component_with_fields(index, KIND, &fields.collect::<Vec<_>>());
        if let (Ok(()), Some(view)) = (&result, self.view3d.get_mut()) {
            view.brush.choose(Paints::Kind(count));
        }
        self.result(result);
    }

    /// What the brush paints there. `None` for a ground without layers.
    pub(super) fn paints(&mut self) -> Option<Paints> {
        let index = self.chosen_to_paint()?;
        let (document, view) = (self.document.as_ref()?, self.view3d.get_mut().as_ref()?);
        view.brush.active(&rows(document, index, &view.scene))
    }

    /// Whether the brush sculpts, so that Shift is a tool of it.
    pub(super) fn sculpts(&mut self) -> bool {
        matches!(self.paints(), Some(Paints::Land(_)))
    }

    /// Begins a stroke on the land. A press beside it does nothing, as whoever holds a brush doesn't want to lose it there.
    fn begin_sculpting(&mut self, tool: terrain::Tool, point: Vec2, area: Rect, erase: bool) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        if view.brush.erosion.is_some() || view.brush.height_import.is_some() { return true; }
        let ray = view.stage.camera.ray(point - area.min(), area.size());
        let Some(at) = ground(&view.scene, &view.brush.canvas, true, ray) else { return true };
        let Some(lies) = view.brush.canvas.land.clone() else { return true };
        let Brush { wide: radius, strength, edge, step, talus, .. } = view.brush;
        let brush = terrain::Brush { tool, radius, strength, step, talus, falloff: sculpt3d::EDGES[edge].0, ..Default::default() };
        let before = document.source.clone();
        let lies = lies.brush_layer(&view.scene.world, view.brush.edit_layer.as_ref());
        match sculpt3d::begin(document, &view.library.root, &view.scene.world, lies, brush, at) {
            Ok(land) => {
                let on = On::Land(Box::new(land));
                view.brush.stroke = Some(Stroke { on, erase, strength, wanted: 0.0, last: Some(at), before });
            }
            Err(error) => self.push_console(error, true),
        }
        true
    }

    /// Places a landform or begins a ramp. Until the button is let go it follows the pointer.
    fn begin_placing(&mut self, paints: Paints, point: Vec2, area: Rect, digs: bool) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        if view.brush.erosion.is_some() || view.brush.height_import.is_some() { return true; }
        let ray = view.stage.camera.ray(point - area.min(), area.size());
        let Some(at) = ground(&view.scene, &view.brush.canvas, true, ray) else { return true };
        let Some(lies) = view.brush.canvas.land.clone() else { return true };
        let brush = &view.brush;
        let what = if let Paints::Stamp(which) = paints {
            let Some(map) = brush.map(which) else {
                self.asks_map = Some(MapAsked::Take);
                return true;
            };
            sculpt3d::Places::Stamp { map, stamp: sculpt3d::stamp_of(brush.vast, brush.tall, brush.turn, digs) }
        } else {
            let reach = Reach { full: brush.wide, fade: brush.wide * brush.shoulder };
            sculpt3d::Places::Ramp { from: at, higher: brush.higher, reach }
        };
        let before = document.source.clone();
        let lies = lies.brush_layer(&view.scene.world, view.brush.edit_layer.as_ref());
        match sculpt3d::Placed::begin(document, &view.library.root, &view.scene.world, lies, what) {
            Ok(mut placed) => {
                placed.show(document, at);
                view.brush.stroke = Some(Stroke { on: On::Placed(Box::new(placed)), erase: digs, strength: 1.0, wanted: 0.0, last: Some(at), before });
            }
            Err(error) => self.push_console(error, true),
        }
        true
    }

    /// Whether what the brush does can be done to the whole terrain at once.
    pub(super) fn works_everywhere(paints: Paints) -> bool {
        use terrain::Tool::{Erode, Smooth, Terrace, Thermal};
        matches!(paints, Paints::Stamp(sculpt3d::MAP) | Paints::Land(Erode | Smooth | Terrace | Thermal))
    }

    /// Does what the brush is set to on the whole terrain, as one step of undo.
    pub(super) fn work_everywhere(&mut self) {
        let Some(paints) = self.paints().filter(|paints| Self::works_everywhere(*paints)) else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if view.brush.erosion.is_some() || view.brush.height_import.is_some() { return; }
        let Some(lies) = view.brush.canvas.land.clone() else { return };
        let Brush { strength, step, tall, talus, .. } = view.brush;
        let map = if let Paints::Stamp(which) = paints { view.brush.map(which) } else { None };
        let work = match (paints, &map) {
            (Paints::Land(terrain::Tool::Erode), _) => Work::Everywhere(terrain::Shape::Erode(strength, document::next_revision())),
            (Paints::Land(terrain::Tool::Thermal), _) => Work::Everywhere(terrain::Shape::Thermal { amount: strength, talus }),
            (Paints::Land(terrain::Tool::Terrace), _) => Work::Everywhere(terrain::Shape::Terrace(step)),
            (Paints::Land(terrain::Tool::Smooth), _) => Work::Everywhere(terrain::Shape::Smooth(strength)),
            (_, Some(map)) => Work::Map(map, [0.0, tall]),
            _ => {
                self.asks_map = Some(MapAsked::Take);
                return;
            }
        };
        let before = document.source.clone();
        let lies = lies.brush_layer(&view.scene.world, view.brush.edit_layer.as_ref());
        if let Work::Everywhere(shape @ (terrain::Shape::Erode(..) | terrain::Shape::Thermal { .. })) = work {
            let result = sculpt3d::weather::Erosion::start(document, &view.library.root, &view.scene.world, lies, shape)
                .map(|job| view.brush.erosion = Some(job));
            self.result(result);
            return;
        }
        let result = sculpt3d::work(document, &view.library.root, &view.scene.world, &lies, work, before);
        self.result(result.map(|_| ()));
    }

    /// What the window has to ask the person for a height map.
    pub(crate) fn take_asked_map(&mut self) -> Option<MapAsked> {
        self.asks_map.take()
    }

    pub(super) fn ask_for_map(&mut self, asked: MapAsked) {
        self.asks_map = Some(asked);
    }

    /// Reads a height map for the stamp, or writes the chosen terrain into one.
    pub(crate) fn with_map(&mut self, asked: MapAsked, file: &Path) {
        if asked == MapAsked::Layer {
            let result = self.prepare_height_map(file);
            self.result(result);
            return;
        }
        if asked == MapAsked::Give {
            let result = self.export_height_map(file);
            self.result(result);
            return;
        }
        let done = match asked {
            MapAsked::Take => sculpt3d::read_map(file).map(|map| {
                let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let [wide, deep] = map.size;
                if let Some(view) = self.view3d.get_mut() {
                    view.brush.take_map(name.clone(), map);
                }
                format!("Loaded {name}, {wide} x {deep} pixels. Click the terrain to place it.")
            }),
            MapAsked::Give | MapAsked::Layer => unreachable!(),
        };
        match done {
            Ok(said) => self.push_console(said, false),
            Err(error) => self.push_console(error, true),
        }
    }

    /// Goes on sculpting for the time of a frame, also where the pointer rests. Whether anything is sculpted.
    pub(super) fn sculpt(&mut self, area: Rect, seconds: f32) -> bool {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let Some(point) = self.hover else { return false };
        if !matches!(&view.brush.stroke, Some(Stroke { on: On::Land(_), .. })) {
            return false;
        }
        let ray = view.stage.camera.ray(point - area.min(), area.size());
        let at = ground(&view.scene, &view.brush.canvas, true, ray);
        if let Some((Stroke { on: On::Land(land), last, .. }, at)) = view.brush.stroke.as_mut().zip(at) {
            land.go(document, at, seconds);
            *last = Some(at);
        }
        true
    }

    /// Begins a stroke at a point of the window. With `erase` it takes plants away, lets them grow again, brings the base
    /// of the ground back, or does the opposite to the land. `smooth` is for land only.
    pub(super) fn begin_stroke(&mut self, point: Vec2, area: Rect, erase: bool, smooth: bool) -> bool {
        let Some(index) = self.chosen_to_paint() else { return false };
        let Some(paints) = self.paints() else {
            // A click before a biome is chosen shouldn't choose what stands there instead of the terrain.
            let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return false };
            return view.brush.mode(&rows(document, index, &view.scene)).is_some();
        };
        if let Paints::Land(tool) = paints {
            let tool = if smooth { terrain::Tool::Smooth } else if erase { tool.opposite() } else { tool };
            self.hover = Some(point);
            return self.begin_sculpting(tool, point, area, erase);
        }
        if paints.is_placed() {
            self.hover = Some(point);
            return self.begin_placing(paints, point, area, erase);
        }
        if let Paints::Biome(which) = paints {
            return self.begin_place(index, which, point, area, erase);
        }
        if let Paints::Streamed(target) = paints {
            return self.begin_landscape(index, target, point, area, erase);
        }
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let of = |kind: &str| {
            let all = document.entities[index].components.iter().enumerate();
            all.filter(|(_, component)| component.kind == kind).map(|(at, _)| at).collect::<Vec<_>>()
        };
        let components = match paints {
            Paints::Ramp | Paints::Stamp(_) => vec![],
            Paints::Layer(_) | Paints::Land(_) => of(GROUND).into_iter().take(1).collect(),
            Paints::Density | Paints::Height => of(GRASS).into_iter().take(1).collect(),
            Paints::Kind(at) => of(KIND).into_iter().skip(at).take(1).collect(),
            Paints::Everything => [of(GRASS).into_iter().take(1).collect(), of(KIND)].concat(),
            Paints::Biome(_) | Paints::Streamed(_) => vec![],
        };
        view.read_now(document);
        let (Some(component), Some(id)) = (components.first().copied(), view.scene.id_of(index)) else { return false };
        let world = &view.scene.world;
        let Some(place) = world.world_matrix(id) else { return false };
        let before = document.source.clone();
        let on = if let Paints::Layer(layer) = paints {
            let Some(ground) = world.get::<Terrain3D>(id) else { return false };
            let begun = ground3d::begin(document, (index, component), &view.library.root, ground, ground.frame(&place), layer);
            begun.map(On::Ground)
        } else {
            let Some(field) = world.get::<PlantField3D>(id) else { return false };
            let (middle, height, mut size) = (place.translation.into(), paints == Paints::Height, field.size);
            let ray = view.stage.camera.ray(point - area.min(), area.size());
            // The view doesn't know them any more once the document has another size.
            let known = view.scene.components_of(document, index);
            // The hint at the brush says that a press outside of it does this.
            if !(erase || height)
                && let Some(at) = ground(&view.scene, &view.brush.canvas, false, ray).filter(|at| ends_before(size, middle, *at))
                && let Some(grass) = of(GRASS).first()
            {
                size = as_far_as(size, middle, at, view.brush.radius);
                if let Err(error) = document.preview_field(index, Some(*grass), "size", document::triple(size)) {
                    self.push_console(error, true);
                    return true;
                }
            }
            let read = |component: usize| {
                let fields = &document.entities[index].components[component].fields;
                let painted = document::field_value(fields, &document.source, &["painted"]).map(document::unquote);
                let text = painted.unwrap_or_default();
                let shown = world.resources.get::<Plants3D>();
                let paint = shown.map_or_else(|| PlantPaint::read(&text).map(Arc::new), |shown| shown.read(&text));
                let paint = paint.ok_or("Can't read the painted data of this field. It isn't overwritten.".to_owned())?;
                let id = known[component].ok_or("These plants aren't visible in this view")?;
                let usual = world.component::<PlantKind3D>(id).map_or(field.density, |kind| kind.density);
                Ok::<_, String>(Painted { component, id, paint, usual })
            };
            let painted: Result<Vec<_>, _> = components.iter().map(|component| read(*component)).collect();
            painted.map(|painted| On::Plants { index, size, middle, height, painted })
        };
        let on = match on {
            Ok(on) => on,
            Err(error) => {
                // A field that isn't painted doesn't get larger either.
                document.cancel_edit(before);
                self.push_console(error, true);
                return true;
            }
        };
        let Brush { strength, density, height, amount, .. } = view.brush;
        let wanted = match paints {
            Paints::Density | Paints::Everything | Paints::Kind(_) if erase => 0.0,
            Paints::Density | Paints::Everything | Paints::Kind(_) => density,
            Paints::Height if erase => 1.0,
            Paints::Height => height,
            Paints::Layer(_) | Paints::Land(_) | Paints::Biome(_) | Paints::Ramp | Paints::Stamp(_) | Paints::Streamed(_) => amount,
        };
        view.brush.stroke = Some(Stroke { on, erase, strength, wanted, last: None, before });
        self.stroke(point, area);
        true
    }

    /// Begins a stroke with a whole kind of place. What the terrain lacks for it comes first, if somebody has taken it away again.
    fn begin_place(&mut self, index: usize, which: usize, point: Vec2, area: Rect, erase: bool) -> bool {
        self.prepare_biome(which, false);
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        view.read_now(document);
        let world = &view.scene.world;
        let Some(id) = view.scene.id_of(index) else { return false };
        let Some(terrain) = world.get::<Terrain3D>(id).zip(world.world_matrix(id)) else { return false };
        let before = document.source.clone();
        let Brush { strength, density, .. } = view.brush;
        match biomes3d::begin(document, index, which, density, (&view.library.root, &view.scene, terrain)) {
            Ok(place) => {
                let on = On::Biome(Box::new(place));
                view.brush.stroke = Some(Stroke { on, erase, strength, wanted: 1.0, last: None, before });
                self.stroke(point, area);
            }
            Err(error) => {
                document.cancel_edit(before);
                self.push_console(error, true);
            }
        }
        true
    }

    /// Paints from where the stroke was last to a point of the window.
    pub(super) fn stroke(&mut self, point: Vec2, area: Rect) {
        self.hover = Some(point);
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        // Land goes by time, see `sculpt`.
        if matches!(&view.brush.stroke, Some(Stroke { on: On::Land(_), .. })) {
            return;
        }
        let layer = view.brush.stroke.as_ref().is_some_and(|stroke| matches!(stroke.on, On::Ground(_) | On::Biome(_)));
        let ray = view.stage.camera.ray(point - area.min(), area.size());
        if let Some(Stroke { on: On::Placed(placed), last, .. }) = &mut view.brush.stroke {
            // It is done anew only where the pointer has moved by more than a hair.
            if let Some(at) = placed.touch(ray, FAR).filter(|at| last.is_none_or(|last| last.distance(*at) > 0.02)) {
                placed.show(document, at);
                *last = Some(at);
            }
            return;
        }
        let stream = view.brush.stroke.as_ref().filter(|stroke| matches!(stroke.on, On::Landscape(_)))
            .and_then(|_| view.scene.world.resources.get::<Streaming3D>());
        let _time = stream.is_some().then(|| SlowRender::scope("landscape brush", "viewport stroke"));
        let at = if let Some(stream) = stream { landscape_brush::touch(stream, ray, FAR) } else { ground(&view.scene, &view.brush.canvas, layer, ray) };
        let Some(at) = at else { return };
        let Brush { stroke, canvas, radius, wide, .. } = &mut view.brush;
        let Some(stroke) = stroke else { return };
        let radius = if matches!(stroke.on, On::Biome(_)) { *wide } else { *radius };
        let places = stroke.along(at, radius);
        let (wanted, strength) = (stroke.wanted, stroke.strength);
        match &mut stroke.on {
            On::Ground(on) => on.dab(document, &places, radius, wanted, strength, stroke.erase),
            On::Landscape(on) => {
                if let Some(stream) = stream && let Err(error) = on.dab(stream, &places, radius, wanted, strength, stroke.erase) {
                    self.push_console(error, true);
                }
            }
            On::Land(_) | On::Placed(_) => {}
            On::Biome(place) => {
                place.dab(document, (&mut view.scene.world, canvas), &places, (radius, strength), stroke.erase);
            }
            On::Plants { size, middle, height, painted, .. } => {
                for Painted { id, paint, usual, .. } in painted {
                    let mut changed = false;
                    let shown = Arc::make_mut(paint);
                    for place in &places {
                        let place = Vec2::new(place.x - middle.x, place.z - middle.z);
                        changed |= if *height {
                            shown.trim(*size, place, radius, wanted, strength)
                        } else {
                            shown.dab(*size, *usual, place, radius, wanted, strength)
                        };
                    }
                    if changed {
                        view.scene.world.resources.get_or_default::<Plants3D>().paint(*id, paint.clone());
                    }
                }
            }
        }
    }

    /// Lets go of the brush. Whether something was painted with it.
    pub(super) fn end_stroke(&mut self, keep: bool) -> bool {
        let Some(view) = self.view3d.get_mut() else { return false };
        let (Some(stroke), Some(document)) = (view.brush.stroke.take(), &mut self.document) else { return false };
        let mut result = Ok(());
        match stroke.on {
            On::Ground(on) => on.end(document, stroke.before, keep),
            On::Land(land) => land.end(document, stroke.before, keep),
            On::Placed(placed) => placed.end(document, stroke.before, keep),
            On::Biome(place) => result = place.end(document, &mut view.scene.world, stroke.before, keep),
            On::Landscape(on) => result = on.finish(document, stroke.before, keep),
            On::Plants { index, painted, .. } if keep => {
                let painted = painted.into_iter().map(|painted| (painted.paint, vec![painted.component])).collect();
                result = write(document, &mut view.scene.world, index, painted);
                document.finish_edit(stroke.before);
            }
            On::Plants { .. } => document.cancel_edit(stroke.before),
        }
        self.result(result);
        true
    }

    /// A key for the brush, which `[` and `]` make smaller and larger.
    pub(super) fn brush_key(&mut self, event: &InputEvent) -> bool {
        let InputEvent::Key { key: key @ (Key::LeftBracket | Key::RightBracket), down: true, .. } = event else {
            return false;
        };
        let Some(paints) = self.paints() else { return false };
        let Some(view) = self.view3d.get_mut() else { return false };
        view.brush.resize(paints, *key == Key::RightBracket);
        true
    }
}

/// Writes what is painted into the components of an entity that have it. Those whose text is the same already stay as they are. The world
/// of the view keeps what the texts say, so that nobody reads them again.
pub(super) fn write(
    document: &mut Document,
    world: &mut World,
    index: usize,
    painted: Vec<(Arc<PlantPaint>, Vec<usize>)>,
) -> Result<(), String> {
    let _slow = SlowRender::scope("what was painted", "write as text");
    // Each of them takes milliseconds, and a wood has dozens of kinds.
    let texts: Vec<_> = std::thread::scope(|scope| {
        let all: Vec<_> = painted.iter().map(|(paint, _)| scope.spawn(|| paint.text())).collect();
        all.into_iter().map(|one| one.join().unwrap_or_default()).collect()
    });
    let is_there = |component: usize, text: &str| {
        let fields = &document.entities[index].components[component].fields;
        document::field_value(fields, &document.source, &["painted"]).map(document::unquote).unwrap_or_default() == text
    };
    let mut new = vec![];
    let shown = world.resources.get_or_default::<Plants3D>();
    for ((paint, components), text) in painted.into_iter().zip(texts) {
        let others = components.into_iter().filter(|component| !is_there(*component, &text));
        new.extend(others.map(|component| (component, format!("\"{text}\""))));
        shown.is_written(text, paint);
    }
    if new.is_empty() { Ok(()) } else { document.preview_fields(index, "painted", new) }
}

impl Stroke {
    /// The places from the last one to this one, close enough to be a line.
    fn along(&mut self, at: Vec3, radius: f32) -> Vec<Vec3> {
        let from = self.last.unwrap_or(at);
        let step = (radius * 0.3).max(0.1);
        let count = (from.distance(at) / step).floor() as u32;
        if self.last.is_some() && count == 0 {
            return vec![];
        }
        self.last = Some(at);
        // A pointer that jumps over a hill doesn't paint for seconds.
        let count = count.clamp(1, 200);
        (1..=count).map(|number| from.lerp(at, number as f32 / count as f32)).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use horizon::components3d::provide_collision;
    use horizon::render3d::nanite::CollisionMesh;

    use super::super::viewport3d::Viewport3D;
    use horizon::scene_view::ViewCamera;

    use super::*;

    #[test]
    fn a_kind_of_plant_is_called_after_its_model() {
        assert_eq!(name_of("assets/plants/fern.glb"), "fern");
        assert_eq!(name_of("plants.glb#Fern.001"), "Fern.001");
        assert_eq!(name_of(""), "No Model");
    }

    /// Whole places come first and wait until somebody chooses one. Each mode knows what was painted in it last, and one that there is
    /// nothing for falls back to the first that there is.
    #[test]
    fn a_brush_has_modes() {
        let row = |all: &[Paints]| all.iter().map(|paints| Tab { paints: *paints, name: String::new(), says: String::new() }).collect::<Vec<_>>();
        let (raise, smooth) = (Paints::Land(terrain::Tool::Raise), Paints::Land(terrain::Tool::Smooth));
        let (base, path) = (Paints::Layer(GroundPart3D::Base), Paints::Layer(GroundPart3D::Red));
        let plants = [row(&[Paints::Everything]), row(&[Paints::Density, Paints::Height]), row(&[Paints::Kind(0), Paints::Kind(1)])];
        let mut land = vec![row(&[Paints::Biome(0), Paints::Biome(1)])];
        land.extend(plants);
        land.extend([row(&[raise, smooth]), row(&[base, path])]);
        let mut brush = Brush::default();
        assert_eq!((brush.mode(&land), brush.active(&land)), (Some(Mode::Biomes), None));
        brush.choose(Paints::Biome(1));
        brush.choose(smooth);
        brush.turn_to(Mode::Paint);
        assert_eq!(brush.active(&land), Some(path), "nobody begins with the base");
        brush.turn_to(Mode::Sculpt);
        assert_eq!(brush.active(&land), Some(smooth));
        brush.turn_to(Mode::Biomes);
        assert_eq!(brush.active(&land), Some(Paints::Biome(1)));
        assert_eq!((brush.mode(&land[1..4]), brush.active(&land[1..4])), (Some(Mode::Foliage), Some(Paints::Everything)));
        assert_eq!(brush.active(&[]), None);
        brush.choose(Paints::Kind(1));
        brush.show_kinds(Some(0));
        assert_eq!(brush.active(&land), Some(Paints::Kind(1)));
        brush.show_kinds(None);
        assert_eq!(brush.active(&land), Some(Paints::Everything), "nobody would see which one it paints");
    }

    /// A floor with a field on it, in which nothing grows yet, two kinds of plants, and the brush out for it.
    fn meadow() -> EngineWorkspaceView {
        let source = "scene 3d\nentity Ground {\n  position: (0, -0.5, 0),\n  PrototypeBlock3D block { size: (20, 1, 20) },\n}\n\
                      entity Meadow {\n  PlantField3D grass { size: (16, 4, 16), density: 0 },\n}\n";
        let mut view = EngineWorkspaceView::new();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        let library = view.library_3d(Path::new(""));
        *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, Path::new("Test.scene.hor"))));
        view.viewport.tool = Tool::Rect;
        view.select(Some(1));
        view.spawn_3d(Path::new("fern.glb"), None, Some(Vec3::ZERO));
        assert_eq!(view.view3d.get_mut().as_ref().unwrap().brush.chosen[Mode::Foliage as usize], Some(Paints::Kind(0)));
        view.spawn_3d(Path::new("stone.glb"), None, Some(Vec3::ZERO));
        view
    }

    /// Looks down at the middle of the field with this brush.
    fn take(view: &mut EngineWorkspaceView, paints: Paints) {
        let held = view.view3d.get_mut().as_mut().unwrap();
        held.read_now(view.document.as_ref().unwrap());
        grow(&mut held.scene, &[], true, |_| {});
        held.stage.camera = ViewCamera::towards(Vec3::new(0.0, 12.0, 8.0), Vec3::ZERO);
        held.brush.choose(paints);
        held.brush.strength = 1.0;
    }

    /// A click beside the land takes the brush from nobody, and what a biome has no models for stands below its tiles.
    #[test]
    fn a_click_beside_the_terrain_leaves_the_brush_and_the_panel_says_what_a_biome_lacks() {
        use super::super::Hit;
        use super::super::script_saved_tests::Shown;
        use super::super::viewport3d::Chip;
        const LAND: &str = "scene 3d\n\nentity Land {\n    Terrain3D ground { size: (32, 32), heights: \"terrain/Land\" },\n}\n\n\
            entity Rock {\n    position: (0, 1, -60),\n    PrototypeBlock3D block { size: (60, 60, 1) },\n}\n";
        let project = tempfile::tempdir().unwrap();
        let mut shown = Shown::new(LAND);
        shown.view_mut().project = Some(project.path().to_path_buf());
        shown.look();
        shown.view_mut().viewport.tool = Tool::Rect;
        let view = shown.view_mut();
        let document = view.document.as_ref().unwrap();
        let held = view.view3d.get_mut().as_mut().unwrap();
        held.read_now(document);
        held.stage.camera = ViewCamera::towards(Vec3::new(0.0, 12.0, 30.0), Vec3::ZERO);
        held.brush.choose(Paints::Land(terrain::Tool::Raise));
        shown.frame();
        let area = shown.view().view_area.get();
        for beside in [Vec2::new(area.center().x, area.y + area.height * 0.3), area.max() - Vec2::splat(4.0)] {
            shown.click(beside);
            assert_eq!(shown.view().selected(), Some(0), "{beside} chose something else");
            assert_eq!(shown.source(), LAND);
        }

        let high = |shown: &Shown| shown.area(|hit| matches!(hit, Hit::View3D(Chip::Panel))).height;
        shown.view_mut().view3d.get_mut().as_mut().unwrap().brush.choose(Paints::Biome(1));
        shown.frame();
        let without = high(&shown);
        shown.view_mut().prepare_biome(1, false);
        shown.frame();
        let lacks = &shown.view().view3d.borrow().as_ref().unwrap().brush.lacks.clone();
        assert!(lacks.len() == 1 && lacks[0].starts_with("No models for Fir Forest"), "{lacks:?}");
        assert!(high(&shown) > without + 20.0);

        // The forest sample has some, and one button copies them and gives them to the terrain.
        let home = tempfile::tempdir().unwrap();
        let sample = super::super::nature_set::tests::sample(home.path());
        let held = shown.view_mut().view3d.get_mut().as_mut().unwrap();
        held.brush.offer = Offer::from_sample(&sample, &held.library.root);
        let root = held.library.root.clone();
        shown.frame();
        shown.click(shown.area(|hit| matches!(hit, Hit::View3D(Chip::CopyModels))).center());
        let started = std::time::Instant::now();
        while shown.view().is_taking_files() {
            shown.view_mut().follow_incoming(Rect::new(0.0, 0.0, 1600.0, 900.0));
            assert!(started.elapsed().as_secs() < 20, "they never came");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(root.join("models/forest/fir_young.bin").is_file());
        assert!(shown.source().contains("asset: \"models/forest/fir_young.gltf#Young1\""), "{}", shown.source());
        let held = shown.view();
        let held = held.view3d.borrow();
        let brush = &held.as_ref().unwrap().brush;
        assert_eq!(brush.offer, Offer::Nothing);
        // This sample is a small one, so the panel names what is still missing and no longer says that there is nothing.
        assert!(brush.lacks.iter().all(|lack| lack.starts_with("Fir Forest: no models for")), "{:?}", brush.lacks);
    }

    /// What the brush paints is seen while it is down, without a word in the document. That gets the text once at the end, and then nothing
    /// grows anew, because each kind of plant stays the component it was.
    #[test]
    fn a_stroke_is_seen_before_the_document_has_it() {
        let mut view = meadow();
        let area = Rect::new(0.0, 0.0, 640.0, 480.0);
        let ids = |view: &mut EngineWorkspaceView| {
            let scene = &view.view3d.get_mut().as_ref().unwrap().scene;
            scene.components_of(view.document.as_ref().unwrap(), 1).into_iter().map(Option::unwrap).collect::<Vec<_>>()
        };
        let shown = |view: &mut EngineWorkspaceView, field| {
            let scene = &mut view.view3d.get_mut().as_mut().unwrap().scene;
            let mut frames = 0;
            while grow(scene, &[(field, Vec3::ZERO)], false, |_| {}) {
                frames += 1;
            }
            frames
        };
        let sown = |view: &mut EngineWorkspaceView, id| {
            let plants = view.view3d.get_mut().as_ref().unwrap().scene.world.resources.get::<Plants3D>().unwrap();
            plants.sown(id).unwrap().clone()
        };
        let let_go = |view: &mut EngineWorkspaceView| {
            view.view3d.get_mut().as_mut().unwrap().read_now(view.document.as_ref().unwrap());
        };
        take(&mut view, Paints::Everything);
        let (bare, own) = (view.document.as_ref().unwrap().source.clone(), ids(&mut view));
        shown(&mut view, own[0]);
        assert!(sown(&mut view, own[1]).places.is_empty());

        assert!(view.begin_stroke(area.center(), area, false, false));
        assert_eq!(view.document.as_ref().unwrap().source, bare);
        assert_eq!(shown(&mut view, own[0]), 1);
        let painted = sown(&mut view, own[1]);
        assert!(!painted.places.is_empty());
        view.end_stroke(true);
        assert_eq!(view.document.as_ref().unwrap().source.matches("painted: \"").count(), 3);
        let_go(&mut view);
        assert_eq!((ids(&mut view), shown(&mut view, own[0])), (own.clone(), 0));
        assert!(Arc::ptr_eq(&painted, &sown(&mut view, own[1])));

        // One that is broken off goes back to what the document says.
        assert!(view.begin_stroke(area.center(), area, true, false));
        shown(&mut view, own[0]);
        assert!(sown(&mut view, own[1]).places.len() < painted.places.len());
        view.end_stroke(false);
        let_go(&mut view);
        shown(&mut view, own[0]);
        assert_eq!(sown(&mut view, own[1]), painted);
        // And so does a step back, where the text goes away as a whole.
        view.document.as_mut().unwrap().undo();
        let_go(&mut view);
        shown(&mut view, own[0]);
        assert!(ids(&mut view) == own && sown(&mut view, own[1]).places.is_empty());
    }

    /// All kinds at once are painted in one stroke, and one step back takes all of it away. The brush for one of them leaves the
    /// others as they are, and with Ctrl it takes them away.
    #[test]
    fn a_stroke_paints_the_blades_and_every_kind_of_plant() {
        let mut view = meadow();
        let bare = view.document.as_ref().unwrap().source.clone();
        assert_eq!(view.document.as_ref().unwrap().entities.len(), 2, "they are kinds of plants and no entities");

        let area = Rect::new(0.0, 0.0, 640.0, 480.0);
        let paint = |view: &mut EngineWorkspaceView, paints, erase| {
            take(view, paints);
            assert!(view.begin_stroke(area.center(), area, erase, false));
            view.end_stroke(true);
            let document = view.document.as_ref().unwrap();
            let painted = document.entities[1].components.iter().map(|component| {
                let text = document::field_value(&component.fields, &document.source, &["painted"]).map(document::unquote);
                PlantPaint::read(&text.unwrap_or_default()).unwrap().at(Vec2::ZERO).unwrap_or(0.0)
            });
            painted.collect::<Vec<_>>()
        };
        let all = paint(&mut view, Paints::Everything, false);
        assert!(all.len() == 3 && all.iter().all(|share| *share > 0.9), "{all:?}");
        let less = paint(&mut view, Paints::Kind(1), true);
        assert!(less[0] > 0.9 && less[1] > 0.9 && less[2] < 0.1, "{less:?}");
        view.document.as_mut().unwrap().undo();
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, bare);
    }

    #[test]
    fn a_ground_without_a_collider_can_be_painted() {
        let (asset, other) = (AssetPath::new("ground.glb"), AssetPath::new("other.glb"));
        let provide = |world: &mut World| {
            for (asset, height) in [(&asset, 0.5), (&other, 1.5)] {
                let positions = [[-1.0, height, -1.0], [1.0, height, -1.0], [-1.0, height, 1.0], [1.0, height, 1.0]].into();
                let indices = [[0, 2, 1], [1, 2, 3]].into();
                let mesh = CollisionMesh { positions, indices, ..Default::default() };
                provide_collision(world, asset, &mesh);
            }
        };
        let mut scene = World::new();
        let id = scene.spawn("Ground");
        scene.set_spatial(id, Spatial::D3(Transform3D { scale: Vec3::splat(4.0), ..Transform3D::at(Vec3::new(10.0, 1.0, 0.0)) }));
        scene.add(id, Mesh3D { asset: asset.clone(), ..Default::default() });
        let mut canvas = Canvas3D::default();
        let down = |x: f32| (Vec3::new(x, 50.0, 0.5), Vec3::NEG_Y);

        canvas.take(&scene, Some(id), provide);
        assert!(canvas.touch(down(12.0)).is_none() && !canvas.is_of_another(&scene, Some(id)), "it is no ground yet");
        scene.add(id, Terrain3D::default());
        assert!(canvas.is_of_another(&scene, Some(id)));
        canvas.take(&scene, Some(id), provide);
        let at = canvas.touch(down(12.0)).expect("the ground");
        assert!(at.abs_diff_eq(Vec3::new(12.0, 3.0, 0.5), 1e-3), "{at}");
        assert_eq!(canvas.touch(down(15.0)), None, "beside it");

        scene.get_mut::<Mesh3D>(id).expect("the model").asset = other.clone();
        assert!(canvas.is_of_another(&scene, Some(id)));
        canvas.take(&scene, Some(id), provide);
        assert!((canvas.touch(down(12.0)).expect("the other one").y - 7.0).abs() < 1e-3);
        canvas.take(&scene, None, provide);
        assert!(canvas.is.is_none() && canvas.touch(down(12.0)).is_none());
    }

    #[test]
    fn landscape_tree_names_strip_prefix_folder_and_extension() {
        assert_eq!(landscape_tree_name("landscape:models/spruce_a.glb"), "spruce_a");
        assert_eq!(landscape_tree_name("landscape:birch.gltf"), "birch");
        assert_eq!(landscape_tree_name("landscape:models/forest.glb#Oak"), "Oak");
        assert_eq!(landscape_tree_name("models/pine_tall.obj"), "pine_tall");
    }
}
