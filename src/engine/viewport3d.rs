//! The view of a 3D document: a world made from its text, drawn by the engine's own renderer into a layer that
//! the canvas shows. Nothing of it exists until such a document is on show.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use glam::{Quat, Vec2, Vec3};
use horizon::assets3d::CookService;
use horizon::components3d::{BlockCsg3D, BlockKind3D, PrototypeBlock3D};
use horizon::core::threading::WorkScheduler;
use horizon::Frame;
use horizon::render3d::{DebugView, GpuLayer, PickAnswer, PickTicket, Settings3D, Stats3D};
use horizon::scene::{EntityId, World};
use horizon::scene3d::{Detail3D, Extractor3D, Meshes3D, ViewRequest3D};
use horizon_core::{Color, Rect};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase, ScrollUnit};
use horizon_ui::{EventCtx, Paint};

use super::EngineWorkspaceView;
use super::assets_dock::Category;
use super::camera3d::{Eye, Flight};
use super::blockout;
use super::document::{self, Document, Place3};
use super::gizmos::Tool;
use super::models::{Models, News};
use super::gizmos3d::{self, Grip, Pull, Stand};
use super::grass3d::{self, Brush};
use super::play::LivePoses;
use super::scene_tree::ROW;
use super::selection::{self, Along};
use super::world3d::{DocumentWorld3D, Light};
use super::{Button, Hit, Region, icon, icon_button, label, pill};

/// Beside [`GAME_LAYER`](horizon::scene3d::GAME_LAYER), which a scene of Hex itself may have.
const LAYER: GpuLayer = GpuLayer(1);
/// How soon it looks again whether a mesh or texture is ready.
const LOADING: f32 = 0.05;
/// The first step after a rest: how long the rest was says nothing about the movement.
const FIRST_STEP: f32 = 1.0 / 60.0;
/// The line round the selection. It has to be seen on every ground, so it is the same in every theme.
const OUTLINE: [f32; 3] = [1.0, 0.6, 0.12];
/// The panel with the sliders, and each of its rows.
const PANEL: Vec2 = Vec2::new(236.0, 126.0);
const SLIDE: f32 = 38.0;

/// What the view can show, as its menu has it.
const VIEWS: &[(DebugView, &str)] = &[
    (DebugView::Lit, "Finished"),
    (DebugView::Triangles, "Wireframe"),
    (DebugView::Clusters, "Clusters"),
    (DebugView::Lod, "Level of detail"),
    (DebugView::Overdraw, "Overdraw"),
    (DebugView::Normals, "Normals"),
    (DebugView::RoughnessMetallic, "Roughness and metal"),
    (DebugView::Lighting, "Light only"),
];

/// The buttons over the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Chip {
    Light,
    /// The menu of what to show in place of the finished picture, and one entry of it.
    Views,
    View(DebugView),
    /// What is culled stays as it is while the camera moves on.
    Freeze,
    Counts,
    Detail,
    /// The steps that things are moved in, and whose axes they are moved along.
    Grid,
    Axes,
    /// One of the three sliders of the detail.
    Slide(usize),
    /// Gives the detail back to the scene.
    AsTheScene,
    /// Between the sliders, where a click is not meant for the scene.
    Panel,
}

/// How fine the picture is, as the sliders have it. They follow [`Settings3D`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Detail([f32; 3]);

impl Default for Detail {
    fn default() -> Self {
        Self::of(&Settings3D::default())
    }
}

/// The ends of each slider. The ends that switch a budget or the distance off lie on the side of more detail.
const ERROR: (f32, f32) = (0.5, 16.0);
const BUDGET: (f32, f32) = (100_000.0, 20_000_000.0);
const DISTANCE: (f32, f32) = (2.0, 1000.0);
/// From here on a slider says there is no limit.
const OFF: f32 = 0.98;

impl Detail {
    fn of(settings: &Settings3D) -> Self {
        let share = |(low, high): (f32, f32), value: f32| (value / low).ln() / (high / low).ln();
        let or_off = |ends, value: f32| if value > 0.0 { share(ends, value) } else { 1.0 };
        Self([
            1.0 - share(ERROR, settings.threshold_px),
            or_off(BUDGET, settings.triangle_budget as f32),
            or_off(DISTANCE, settings.detail_distance),
        ])
    }

    fn value((low, high): (f32, f32), share: f32) -> f32 {
        low * (high / low).powf(share.clamp(0.0, 1.0))
    }

    fn chosen(self) -> Detail3D {
        let or_off = |ends, share: f32| if share < OFF { Self::value(ends, share) } else { 0.0 };
        Detail3D {
            threshold_px: Self::value(ERROR, 1.0 - self.0[0]),
            triangle_budget: or_off(BUDGET, self.0[1]) as u32,
            detail_distance: or_off(DISTANCE, self.0[2]),
        }
    }

    fn says(self, which: usize) -> String {
        let settings = self.chosen();
        match which {
            0 => format!("Pixel error  {:.1} px", settings.threshold_px),
            1 if settings.triangle_budget == 0 => "Triangle budget  none".into(),
            1 => format!("Triangle budget  {}", short(settings.triangle_budget)),
            _ if settings.detail_distance == 0.0 => "Full detail  everywhere".into(),
            _ => format!("Full detail up to  {:.0} m", settings.detail_distance),
        }
    }
}

/// A count in three digits: 12.3 M.
fn short(count: u32) -> String {
    match count as f32 {
        n if n >= 1e6 => format!("{:.1} M", n / 1e6),
        n if n >= 1e4 => format!("{:.0} k", n / 1e3),
        _ => count.to_string(),
    }
}

fn panel(area: Rect) -> Rect {
    Rect::new(area.right() - PANEL.x - 8.0, area.y + 68.0, PANEL.x, PANEL.y)
}

/// The track of a slider.
fn track(area: Rect, which: usize) -> Rect {
    let panel = panel(area);
    Rect::new(panel.x + 12.0, panel.y + 28.0 + which as f32 * SLIDE, panel.width - 24.0, 4.0)
}

/// What the pointer does while a button is held in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// Looks around, and the keys fly.
    Look,
    /// Turns about a place.
    Orbit(Vec3),
    Pan,
    /// Drags a handle of the selection.
    Grip,
    /// Draws a frame round what is to be chosen, from this point of the window.
    Frame(Vec2),
    /// Moves a slider.
    Slide(usize),
    /// Paints grass.
    Brush,
}

/// A handle that is dragged, and what for.
struct Dragged {
    index: usize,
    /// Which component of the entity is the block, for its faces.
    block: Option<usize>,
    pull: Pull,
    along: Along,
    /// The text before, which one undo brings back.
    before: String,
    says: String,
}

/// Something let go over the picture, until it is known what is under it.
struct Dropped {
    path: PathBuf,
    ticket: PickTicket,
    /// Where it looked from there.
    ray: (Vec3, Vec3),
    /// Shift was held, so its up is the surface's normal.
    aligned: bool,
    /// Ctrl was held, so it stays where the pointer was and not on the grid.
    free: bool,
}

/// Something from the assets while it is held over the picture.
#[derive(Default)]
struct Carried {
    /// What is asked about right now, and where the pointer went since. One question at a time, as the answer
    /// takes some frames.
    asked: Option<Dropped>,
    next: Option<(Vec2, Modifiers)>,
    /// Where it would stand if it was let go now, and how it would be turned.
    spot: Option<(Vec3, Quat)>,
}

/// A model that was let go, until its mesh is there and says how far below its origin it reaches.
struct Landing {
    index: usize,
    name: String,
    /// Where it was put.
    at: Vec3,
    /// How the surface there turns it.
    turn: Quat,
}

/// How something stands on a surface: upright, or with its up along the normal.
fn standing(normal: Vec3, aligned: bool) -> Quat {
    if aligned && normal.is_normalized() { Quat::from_rotation_arc(Vec3::Y, normal) } else { Quat::IDENTITY }
}

const BLOCK: &str = "PrototypeBlock3D";
/// The entry of the menu for new entities that makes a player.
const PLAYER: &str = "Player with its own script";

/// What a document was seen as when another one took its place.
struct Kept {
    eye: Eye,
    first: Option<Eye>,
    scene: DocumentWorld3D,
    extractor: Extractor3D,
}

pub(super) struct Viewport3D {
    /// The folder of the project, which its meshes come from.
    root: PathBuf,
    meshes: Meshes3D,
    library: Arc<Mutex<CookService>>,
    pub(super) brush: Brush,
    /// Physics knows the colliders of the scene as they are, with the shapes of all models.
    ground_known: bool,
    models: Models,
    path: PathBuf,
    pub(super) scene: DocumentWorld3D,
    extractor: Extractor3D,
    pub eye: Eye,
    /// The last documents, so that going back to one shows it at once.
    kept: HashMap<PathBuf, Kept>,
    /// Where it was put to look at a document for the first time, until the meshes are there and say how large
    /// everything is. Somebody who has moved it since isn't taken back.
    first: Option<Eye>,
    hold: Option<(Hold, Vec2)>,
    flight: Flight,
    moving: bool,
    /// Pixels of the picture, which picks count in.
    extent: [u32; 2],
    pick: Option<PickTicket>,
    /// What is clicked is added to the selection, or taken out of it.
    picks_also: bool,
    /// The poses of the running game that are on show, by their version, and what was held then.
    followed: Option<(u64, Option<usize>)>,
    dragged: Option<Dragged>,
    dropped: Option<Dropped>,
    carried: Option<Carried>,
    landing: Option<Landing>,
    /// Metres.
    grid: Option<f32>,
    /// Whether handles follow the axes of the entity and not the world's.
    own_axes: bool,
    /// The selection that has its line, and the text it was found in.
    marked: Option<(Vec<usize>, u64)>,
    debug: DebugView,
    frozen: bool,
    /// What the picture is drawn with, and whether that was chosen here. Otherwise it is what the scene asks for, and the
    /// game shows the same.
    detail: Detail,
    own_detail: bool,
    /// Whether the sliders are open, and whether the counts are shown.
    sliders: bool,
    counts: bool,
    stats: Stats3D,
}

/// Logical pixels that the pointer may move while a button is held and still have clicked.
const CLICK: f32 = 4.0;

/// Documents beside the one on show whose worlds are kept.
const MOST_KEPT: usize = 4;

fn extractor(meshes: &Meshes3D) -> Extractor3D {
    let mut extractor = Extractor3D::default();
    extractor.set_library(Some(meshes));
    extractor.rest_when_still(true);
    extractor.wait_for_renderer(true);
    extractor
}

/// The box round an entity and everything below it.
fn bounds_of(world: &World, extractor: &Extractor3D, id: EntityId) -> Option<(Vec3, Vec3)> {
    let own = extractor.bounds(id);
    let below = world.children_of(id).unwrap_or_default().iter();
    join(own.into_iter().chain(below.filter_map(|child| bounds_of(world, extractor, *child))))
}

fn join(boxes: impl Iterator<Item = (Vec3, Vec3)>) -> Option<(Vec3, Vec3)> {
    boxes.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

impl Viewport3D {
    fn new(root: &Path, path: &Path) -> Self {
        // Two for the files, and what the machine has to spare for the meshes.
        let workers = std::thread::available_parallelism().map_or(4, |count| (count.get() / 2).clamp(2, 6));
        let library = Arc::new(Mutex::new(CookService::new(root, WorkScheduler::new(workers))));
        let models = Models::new(library.clone(), root);
        let meshes = Meshes3D::shared(library.clone());
        Self {
            root: root.to_owned(),
            path: path.to_owned(),
            scene: DocumentWorld3D::new(root),
            extractor: extractor(&meshes),
            meshes,
            models,
            library,
            brush: Brush::default(),
            ground_known: false,
            eye: Eye::default(),
            kept: HashMap::new(),
            first: Some(Eye::default()),
            hold: None,
            flight: Flight::default(),
            moving: false,
            extent: [1, 1],
            pick: None,
            picks_also: false,
            followed: None,
            dragged: None,
            dropped: None,
            carried: None,
            landing: None,
            grid: Some(0.25),
            own_axes: false,
            marked: None,
            debug: DebugView::Lit,
            frozen: false,
            detail: Detail::default(),
            own_detail: false,
            sliders: false,
            counts: false,
            stats: Stats3D::default(),
        }
    }

    /// Goes to another document of the same project, and keeps what there is of the one before.
    fn turn_to(&mut self, path: &Path) {
        if self.path == path {
            return;
        }
        // The game may be over by the time somebody comes back.
        self.followed = None;
        self.scene.follow(&BTreeMap::new(), None);
        let next = self.kept.remove(path);
        let next = next.unwrap_or_else(|| Kept {
            eye: Eye::default(),
            first: Some(Eye::default()),
            scene: DocumentWorld3D::new(&self.root),
            extractor: extractor(&self.meshes),
        });
        let before = Kept {
            eye: std::mem::replace(&mut self.eye, next.eye),
            first: std::mem::replace(&mut self.first, next.first),
            scene: std::mem::replace(&mut self.scene, next.scene),
            extractor: std::mem::replace(&mut self.extractor, next.extractor),
        };
        let light = before.scene.light();
        self.scene.set_light(light);
        self.extractor.cut();
        let before_path = std::mem::replace(&mut self.path, path.to_owned());
        if self.kept.len() >= MOST_KEPT
            && let Some(any) = self.kept.keys().next().cloned()
        {
            self.kept.remove(&any);
        }
        self.kept.insert(before_path, before);
        (self.pick, self.marked) = (None, None);
        (self.dragged, self.dropped, self.landing, self.carried) = (None, None, None, None);
        self.extractor.mark([]);
        self.let_go();
    }

    fn draw(
        &mut self,
        document: &Document,
        game: Option<&LivePoses>,
        chosen: Vec<usize>,
        area: Rect,
        frame: &mut Frame,
    ) {
        let read = self.scene.read(document);
        let held = self.dragged.as_ref().map(|dragged| dragged.index);
        let followed = game.map(|game| (game.solid_version, held));
        if self.followed != followed || read && followed.is_some() {
            self.followed = followed;
            self.scene.follow(game.map_or(&BTreeMap::new(), |game| &game.solid), held);
            self.ground_known = false;
        }
        self.ground_known &= !read;
        self.models.read(document);
        self.look_as_the_game();
        if self.marked.as_ref().is_none_or(|(old, revision)| *old != chosen || *revision != document.revision()) {
            self.extractor.mark(chosen.iter().flat_map(|index| self.scene.family(*index)));
            self.marked = Some((chosen, document.revision()));
        }
        let extent = (area.size() * frame.scale_factor).round().max(Vec2::ONE).as_uvec2().to_array();
        self.extent = extent;
        let view = ViewRequest3D {
            layer: LAYER,
            extent,
            camera: Some(self.eye.camera()),
            detail: self.own_detail.then(|| self.detail.chosen()),
            debug: self.debug,
            freeze_culling: self.frozen,
            outline: Some(OUTLINE),
            ..ViewRequest3D::default()
        };
        let mut world = self.extractor.extract(&self.scene.world, 1.0, std::slice::from_ref(&view));
        if !self.extractor.is_loading() && self.look_at_all(area.size()) {
            self.extractor.cut();
            let view = ViewRequest3D { camera: Some(self.eye.camera()), ..view };
            world = self.extractor.extract(&self.scene.world, 1.0, &[view]);
        }
        if let (false, Some(shown)) = (self.own_detail, world.views.first()) {
            self.detail = Detail::of(&shown.settings);
        }
        frame.world3d = Some(world);
        let provide = |world: &mut World| {
            if let Ok(mut library) = self.library.lock() {
                library.provide_collisions(world);
            }
        };
        let changed = !self.ground_known;
        // The shape of a model is there with its mesh.
        self.ground_known = !self.extractor.is_loading();
        if grass3d::grow(&mut self.scene, self.extractor.grass(), changed, provide) {
            frame.wake_after = Some(0.0);
        }
        if self.extractor.is_loading() {
            frame.wake_after = Some(frame.wake_after.map_or(LOADING, |after| after.min(LOADING)));
        }
    }

    /// Whether it still stands where it was put when the document was opened.
    fn is_untouched(&self) -> bool {
        self.hold.is_none() && self.first.as_ref() == Some(&self.eye)
    }

    /// Starts where the scene's own camera is. That is known before any mesh is there.
    fn look_as_the_game(&mut self) {
        if !self.is_untouched() {
            return;
        }
        let Some((_, camera)) = self.extractor.own_camera(&self.scene.world, 1.0) else { return };
        let ahead = camera.rotation * Vec3::NEG_Z;
        let mut eye = Eye::towards(camera.position, camera.position + ahead);
        (eye.speed, eye.reach) = (self.eye.speed, self.eye.reach);
        if eye != self.eye {
            self.extractor.cut();
        }
        self.first = Some(eye.clone());
        self.eye = eye;
    }

    /// All meshes are there, so a scene without a camera can be shown whole, and one with a camera is turned about its
    /// middle from now on. Whether it jumped.
    fn look_at_all(&mut self, size: Vec2) -> bool {
        let untouched = self.is_untouched();
        if self.first.take().is_none() || !untouched {
            return false;
        }
        let world = &self.scene.world;
        let roots = world.iter().filter(|(_, entity)| entity.parent().is_none());
        let all = join(roots.filter_map(|(id, _)| bounds_of(world, &self.extractor, id)));
        let Some((low, high)) = all else { return false };
        if self.extractor.active_camera(world).is_some() {
            self.eye.reach = self.eye.at.distance((low + high) * 0.5).max(1.0);
            return false;
        }
        self.eye.frame(low, high, size);
        self.eye.arrive();
        // So that a hall and a cup are both crossed in some seconds.
        self.eye.speed = ((high - low).length() * 0.25).clamp(0.5, 20.0);
        true
    }

    /// Glides to where an entity of the document fills the view, or everything without one.
    pub fn frame(&mut self, index: Option<usize>, size: Vec2) {
        let world = &self.scene.world;
        let boxed = match index.and_then(|index| self.scene.id_of(index)) {
            Some(id) => bounds_of(world, &self.extractor, id).or_else(|| {
                // A lamp or an empty has a place and no size.
                let at: Vec3 = world.world_matrix(id)?.translation;
                Some((at - Vec3::splat(0.5), at + Vec3::splat(0.5)))
            }),
            None => {
                let roots = world.iter().filter(|(_, entity)| entity.parent().is_none());
                join(roots.filter_map(|(id, _)| bounds_of(world, &self.extractor, id)))
            }
        };
        if let Some((low, high)) = boxed {
            self.eye.frame(low, high, size);
        }
    }

    /// Where a model that was let go belongs, so that it stands on the surface and isn't half inside it. Nothing
    /// while its mesh isn't ready, and nothing any more once somebody moved it.
    fn landed(&mut self, document: &Document) -> Option<(usize, Place3)> {
        let landing = self.landing.as_ref()?;
        let node = document.entities.get(landing.index).filter(|node| node.name == landing.name);
        let place = node.map(|node| node.place(&document.source));
        let Some(place) = place.filter(|place| place.position.distance(landing.at) < 1e-3 && self.dragged.is_none()) else {
            self.landing = None;
            return None;
        };
        if !self.scene.is_up_to_date(document) {
            return None;
        }
        let id = self.scene.id_of(landing.index)?;
        let (low, _) = bounds_of(&self.scene.world, &self.extractor, id)?;
        let landing = self.landing.take()?;
        // It still stands upright, so this is how far it reaches down along its own up.
        let lift = landing.at.y - low.y;
        let turned = !landing.turn.abs_diff_eq(Quat::IDENTITY, 1e-4);
        let position = landing.at + landing.turn * Vec3::Y * lift;
        let rotation = if turned { Place3::angles(landing.turn * place.turn()) } else { place.rotation };
        (turned || lift.abs() > 1e-3).then_some((landing.index, Place3 { position, rotation, ..place }))
    }

    /// Where the handles of an entity stand.
    fn stand(&self, document: &Document, index: usize) -> Stand {
        let world = document.world3(index);
        let (_, own, _) = world.to_scale_rotation_translation();
        let own_block = document.entities[index].component(BLOCK);
        let shape = own_block.and_then(|block| document::field_value(&block.fields, &document.source, &["shape"]));
        let shape = shape.map_or("box", str::trim);
        let middle = blockout::middle(shape);
        // Curved stairs have no box to pull at, their size is that of a step.
        let block = own_block.filter(|_| shape != "curved_stairs").map(|block| {
            let size = document::field_value(&block.fields, &document.source, &["size"]).and_then(document::vector3);
            let half = size.unwrap_or(Vec3::ONE) * 0.5;
            (world * glam::Affine3A::from_translation(middle * half), half)
        });
        let hole = own_block.and_then(|block| {
            let value = |key| document::field_value(&block.fields, &document.source, &[key]);
            let sill = match value("shape")?.trim() {
                "doorway_wall" => false,
                "window_wall" => true,
                _ => return None,
            };
            let opening = value("opening").map_or(Some(PrototypeBlock3D::default().opening), document::vector4)?;
            Some(gizmos3d::Hole { opening, sill })
        });
        let axes = if self.own_axes { own } else { glam::Quat::IDENTITY };
        Stand { at: world.translation.into(), own, axes, block, middle, hole }
    }

    /// The pixel of the picture under a point of the window.
    fn pixel(&self, point: Vec2, area: Rect) -> [u32; 2] {
        let share = (point - area.min()) / area.size();
        let [x, y] = self.extent;
        [(share.x * x as f32) as u32, (share.y * y as f32) as u32]
    }

    fn ray(&self, point: Vec2, area: Rect) -> (Vec3, Vec3) {
        self.eye.ray(point - area.min(), area.size())
    }

    /// Asks what is under the pointer, for something that is let go there.
    fn ask_place(&self, path: PathBuf, at: Vec2, area: Rect, held: Modifiers) -> Dropped {
        let (ticket, ray) = (self.extractor.pick(0, self.pixel(at, area)), self.ray(at, area));
        Dropped { path, ticket, ray, aligned: held.shift, free: held.primary() }
    }

    /// Where it stands and how it is turned, once it is known what is under it.
    fn answer(&self, dropped: &Dropped) -> Option<(Vec3, Quat)> {
        let (at, normal) = match self.extractor.picked(dropped.ticket) {
            PickAnswer::Pending => return None,
            PickAnswer::Hit(hit) => (hit.position, hit.normal),
            PickAnswer::Nothing => {
                let ground = gizmos3d::meets(dropped.ray, Vec3::ZERO, Vec3::Y);
                let near = |place: &Vec3| place.distance(self.eye.at) < 200.0;
                (ground.filter(near).unwrap_or(self.eye.at + dropped.ray.1 * self.eye.reach), Vec3::Y)
            }
        };
        // The height is the surface's own. On a slope it is another one a step of the grid further.
        let grid = self.grid.filter(|_| !dropped.free && (normal.y > 0.999 || !dropped.aligned));
        let at = Vec3::new(gizmos3d::snapped(at.x, grid), at.y, gizmos3d::snapped(at.z, grid));
        Some((at, standing(normal, dropped.aligned)))
    }

    /// Follows something that is held over the picture. Whether an answer is still to come.
    fn follow(&mut self, area: Rect) -> bool {
        let Some(mut carried) = self.carried.take() else { return false };
        if let Some(asked) = &carried.asked
            && let Some(spot) = self.answer(asked)
        {
            (carried.spot, carried.asked) = (Some(spot), None);
        }
        if carried.asked.is_none()
            && let Some((at, held)) = carried.next.take()
        {
            carried.asked = Some(self.ask_place(PathBuf::new(), at, area, held));
        }
        let open = carried.asked.is_some();
        self.carried = Some(carried);
        open
    }

    /// Where something new is put: on the ground in the middle of the picture, or else ahead.
    fn free_place(&self) -> Vec3 {
        let ahead = (self.eye.at, self.eye.ahead());
        let ground = gizmos3d::meets(ahead, Vec3::ZERO, Vec3::Y).filter(|place| place.distance(self.eye.at) < 60.0);
        let place = ground.unwrap_or(self.eye.at + ahead.1 * self.eye.reach);
        // Half a metre is as fine as one wants to see in the text.
        (place * 2.0).round() * 0.5
    }

    /// How far a new block that would go to `low` and `high` has to be moved so that it stands beside the blocks that
    /// are there, not in them. A floor below it and a hall that has room for it are no reason to move.
    fn beside(&self, low: Vec3, high: Vec3) -> Vec3 {
        const GAP: f32 = 0.5;
        const FLOOR: f32 = 0.25;
        let there: Vec<(Vec3, Vec3)> = (self.scene.world.query::<PrototypeBlock3D>())
            .filter(|(_, block)| block.csg == BlockCsg3D::None)
            .filter_map(|(id, block)| {
                let place = self.scene.world.world_matrix(id)?;
                let half = Vec3::from(block.spec().size) * 0.5;
                let middle = place.transform_point3(blockout::middle_of(block.shape) * half);
                let turned = place.matrix3;
                let reach = turned.x_axis.abs() * half.x + turned.y_axis.abs() * half.y + turned.z_axis.abs() * half.z;
                let (from, to) = (middle - reach, middle + reach);
                let hall = matches!(block.shape, BlockKind3D::HollowRoom | BlockKind3D::Corridor);
                let holds = from.x < low.x && from.z < low.z && to.x > high.x && to.z > high.z;
                (!(hall && holds) && to.y > low.y + FLOOR).then_some((from, to))
            })
            .collect();
        // Along the axis that goes to the right in the picture, so that the row can be seen.
        let right = self.eye.ahead().cross(Vec3::Y);
        let way = if right.x.abs() >= right.z.abs() { Vec3::X * right.x.signum() } else { Vec3::Z * right.z.signum() };
        let mut moved = Vec3::ZERO;
        // Each step leaves one block behind, so it ends.
        for _ in 0..=there.len() {
            let (low, high) = (low + moved, high + moved);
            let meets = |(from, to): &&(Vec3, Vec3)| (low + 1e-3).cmplt(*to).all() && (high - 1e-3).cmpgt(*from).all();
            let in_the_way = there.iter().find(meets);
            let Some((from, to)) = in_the_way else { break };
            let on = (*to - low).max(Vec3::ZERO) * way.max(Vec3::ZERO) + (high - *from) * (-way).max(Vec3::ZERO);
            // Half a metre is as fine as one wants to see in the text.
            moved += way * (((on.x + on.z + GAP) * 2.0).ceil() * 0.5);
        }
        moved
    }

    /// What an orbit turns about: the selection, or what is ahead.
    fn pivot(&self, index: Option<usize>) -> Vec3 {
        let id = index.and_then(|index| self.scene.id_of(index));
        id.and_then(|id| {
            bounds_of(&self.scene.world, &self.extractor, id)
                .map(|(low, high)| (low + high) * 0.5)
                .or_else(|| self.scene.world.world_matrix(id).map(|place| place.translation))
        })
        // Something behind the eye would make the view jump.
        .filter(|place| (*place - self.eye.at).dot(self.eye.ahead()) > 0.05)
        .unwrap_or(self.eye.at + self.eye.ahead() * self.eye.reach)
    }

    /// What was clicked, once the renderer has said it: an entity of the document, or nothing.
    fn picked(&mut self) -> Option<Option<usize>> {
        let answer = self.extractor.picked(self.pick?);
        let found = match answer {
            PickAnswer::Pending => return None,
            PickAnswer::Nothing => None,
            PickAnswer::Hit(hit) => self.extractor.entity_at(&hit).and_then(|id| self.scene.index_of(id)),
        };
        self.pick = None;
        Some(found)
    }

    /// The entities of the document whose middle is seen in a frame, which is counted from the corner of the view.
    /// What only holds others together isn't one of them, because its parts are.
    fn within(&self, document: &Document, frame: Rect, size: Vec2) -> Vec<usize> {
        let world = &self.scene.world;
        let own = |id: EntityId| {
            // What comes from a prefab belongs to its instance.
            let parts = world.children_of(id).unwrap_or_default().iter();
            let parts = parts.filter(|part| !self.scene.is_of_the_document(**part));
            let parts = parts.filter_map(|part| bounds_of(world, &self.extractor, *part));
            join(self.extractor.bounds(id).into_iter().chain(parts))
        };
        let middle = |index: usize, id: EntityId| match own(id) {
            Some((low, high)) => Some((low + high) * 0.5),
            // A lamp or a camera has a place only.
            None if !document.entities[index].components.is_empty() => Some(world.world_matrix(id)?.translation),
            None => None,
        };
        let is_in = |index: &usize| {
            let node = &document.entities[*index];
            !node.locked(&document.source)
                && self.scene.id_of(*index).filter(|id| world.hierarchy_enabled(*id)).is_some_and(|id| {
                    let at = middle(*index, id).and_then(|at| self.eye.on_screen(at, size));
                    at.is_some_and(|at| frame.contains(at))
                })
        };
        (0..document.entities.len()).filter(is_in).collect()
    }

    fn slide(&mut self, which: usize, x: f32, area: Rect) {
        let track = track(area, which);
        self.detail.0[which] = ((x - track.x) / track.width).clamp(0.0, 1.0);
        self.own_detail = true;
    }

    fn let_go(&mut self) {
        (self.hold, self.flight) = (None, Flight::default());
    }

    /// Whether something in it moves, and it needs another frame soon.
    fn step(&mut self, dt: f32) -> bool {
        let dt = if self.moving { dt } else { dt.min(FIRST_STEP) };
        self.moving = self.eye.step(self.flight, dt);
        self.moving
    }

    fn press(&mut self, key: Key, down: bool) {
        let flight = &mut self.flight;
        let held = match key {
            Key::W | Key::Up => &mut flight.forward,
            Key::S | Key::Down => &mut flight.back,
            Key::A | Key::Left => &mut flight.left,
            Key::D | Key::Right => &mut flight.right,
            Key::E => &mut flight.up,
            Key::Q => &mut flight.down,
            _ => return,
        };
        *held = down;
    }
}

impl EngineWorkspaceView {
    /// About where an entity of a 3D document is in the view, as far as it is in sight.
    pub(super) fn place_3d(&self, view: Rect, document: &Document, index: usize) -> Option<Rect> {
        let held = self.view3d.borrow();
        let at = held.as_ref()?.eye.on_screen(document.world3(index).translation.into(), view.size())?;
        Some(Rect::from_min_size(view.min() + at - Vec2::splat(32.0), Vec2::splat(64.0)))
    }

    /// Whether the open document is a 3D one.
    pub(super) fn is_3d(&self) -> bool {
        self.document.as_ref().is_some_and(Document::is_3d)
    }

    /// Shows the layer that [`draw_3d`](Self::draw_3d) has filled by the time the canvas is drawn.
    pub(super) fn paint_3d(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        ctx.canvas.fill_rect(area, ctx.theme.sunken());
        ctx.canvas.gpu_layer(LAYER, area);
        // What the renderer did comes over the link that drawing uses too, so it is read here and not in a tick.
        let mut held = self.view3d.borrow_mut();
        let Some(view) = &mut *held else { return };
        if !view.extractor.was_drawn() {
            let text = "Preparing the 3D view";
            let at = area.center() - Vec2::new(ctx.font.measure(text, 13.0).x * 0.5, 8.0);
            label(ctx.canvas, ctx.font, text, at.x, at.y, ctx.theme.text_dim());
        }
        let light = match view.scene.light() {
            Light::Scene => "Scene light",
            Light::Day => "Day",
            Light::Evening => "Evening",
        };
        let mut x = area.x + 8.0;
        for (tool, _, _) in Tool::ALL {
            let (name, key, hint) = match tool {
                Tool::Hand => ("grabber", "Q", "Hand / Pan (Q)"),
                Tool::Move => ("move", "W", "Move (W)"),
                Tool::Rotate => ("sync", "E", "Rotate (E)"),
                Tool::Scale => ("screen-full", "R", "Scale (R)"),
                Tool::Rect => ("symbol-ruler", "T", "Push and pull the faces of a block, or paint a field of grass (T)"),
                Tool::Transform => ("target", "Y", "Move and rotate (Y)"),
            };
            let rect = Rect::new(x, area.y + 7.0, 26.0, 26.0);
            pill(ctx, rect, "", self.viewport.tool == tool);
            icon(ctx.canvas, ctx.font, rect, name, key, ctx.theme.text);
            hits.push(Region::new(rect, Hit::Tool(tool), hint));
            x += 29.0;
        }
        let grid = view.grid.map_or("No grid".to_owned(), |step| format!("{step} m"));
        let axes = if view.own_axes { "Own axes" } else { "World axes" };
        let shown = VIEWS.iter().find(|(shown, _)| *shown == view.debug).map_or("Finished", |(_, name)| name);
        x = area.x + 8.0;
        for (name, chip, on, hint) in [
            (&*grid, Chip::Grid, view.grid.is_some(), "The steps things are moved in (G). Hold the primary modifier to invert."),
            (axes, Chip::Axes, view.own_axes, "Whose axes the handles follow (X)"),
            (light, Chip::Light, view.scene.light() != Light::Scene, "The scene's own light, a day or an evening to work in"),
            (shown, Chip::Views, view.debug != DebugView::Lit || view.frozen, "What the view shows in place of the finished picture"),
            ("Counts", Chip::Counts, view.counts, "What the renderer draws"),
        ] {
            let width = ctx.font.measure(name, 13.0).x + 33.0;
            let rect = Rect::new(x, area.y + 38.0, width, 23.0);
            if rect.right() > area.right() - 8.0 {
                break;
            }
            ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.raised());
            let over = self.hover.is_some_and(|point| rect.contains(point));
            let look = if on { Button::On } else { Button::Plain };
            icon_button(ctx, rect, on.then_some(("check", "\u{2713}")), name, look, over);
            hits.push(Region::new(rect, Hit::View3D(chip), hint));
            x += width + 4.0;
        }
        if let Some((at, turn)) = view.carried.as_ref().and_then(|carried| carried.spot) {
            let eye = &view.eye;
            ctx.canvas.clipped(area, |canvas| gizmos3d::paint_spot(canvas, ctx.theme, eye, area, at, turn));
        }
        // A cut is only the hole it makes, so the renderer has nothing to put an outline around.
        for cut in self.chosen_cuts(view) {
            ctx.canvas.clipped(area, |canvas| gizmos3d::paint_box(canvas, ctx.theme, &view.eye, area, cut));
        }
        if let (Some(document), Some(index)) = (&self.document, self.selected())
            && !document.entities[index].locked(&document.source)
            && matches!(view.hold, None | Some((Hold::Grip, _)))
        {
            let (tool, stand) = (self.viewport.tool, view.stand(document, index));
            let hot = match &view.dragged {
                Some(dragged) => Some(dragged.pull.grip),
                None => self
                    .hover
                    .filter(|point| area.contains(*point) && !hits.iter().any(|region| region.area.contains(*point)))
                    .and_then(|point| gizmos3d::pick(tool, &view.eye, area.size(), &stand, point - area.min())),
            };
            let eye = &view.eye;
            ctx.canvas.clipped(area, |canvas| gizmos3d::paint(canvas, ctx.theme, tool, eye, area, &stand, hot));
            if let (Some(dragged), Some(point)) = (&view.dragged, self.hover) {
                let width = ctx.font.measure(&dragged.says, 13.0).x + 16.0;
                let rect = Rect::new(point.x + 14.0, point.y + 12.0, width, 24.0);
                ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.floating());
                label(ctx.canvas, ctx.font, &dragged.says, rect.x + 8.0, rect.y + 4.0, ctx.theme.text);
            }
        }
        if let Some(point) = self.hover
            && self.chosen_grass().is_some()
            && area.contains(point)
            && !hits.iter().any(|region| region.area.contains(point))
        {
            let eye = &view.eye;
            ctx.canvas.clipped(area, |canvas| {
                grass3d::paint_ring(canvas, ctx.theme, eye, area, &view.scene, &view.brush, point);
            });
            if !view.brush.is_painting() {
                let says = format!("{:.1} m, larger with ] and smaller with [. Ctrl takes grass away.", view.brush.radius);
                let rect = Rect::new(area.x + 8.0, area.bottom() - 66.0, ctx.font.measure(&says, 13.0).x + 20.0, 26.0);
                ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.floating());
                label(ctx.canvas, ctx.font, &says, rect.x + 10.0, rect.y + 5.0, ctx.theme.text);
            }
        }
        if let Some((Hold::Frame(from), to)) = view.hold {
            let frame = selection::frame(from, to);
            ctx.canvas.clipped(area, |canvas| {
                canvas.fill_rect(frame, ctx.theme.accent.with_alpha(0.12));
                canvas.stroke_rect(frame, 0.0, 1.0, ctx.theme.accent);
            });
        }
        if view.sliders && panel(area).x > area.x {
            let panel = panel(area);
            ctx.canvas.rounded_rect(panel, 6.0, ctx.theme.floating());
            ctx.canvas.stroke_rect(panel, 6.0, 1.0, ctx.theme.hairline());
            hits.push(Region::new(panel, Hit::View3D(Chip::Panel), ""));
            for which in 0..3 {
                let track = track(area, which);
                let share = view.detail.0[which];
                label(ctx.canvas, ctx.font, &view.detail.says(which), track.x, track.y - 20.0, ctx.theme.text);
                ctx.canvas.rounded_rect(track, 2.0, ctx.theme.raised());
                let filled = Rect::new(track.x, track.y, track.width * share, track.height);
                ctx.canvas.rounded_rect(filled, 2.0, ctx.theme.accent);
                ctx.canvas.circle(Vec2::new(filled.right(), track.center().y), 6.0, ctx.theme.accent);
                let grip = Rect::new(track.x - 8.0, track.y - 9.0, track.width + 16.0, 22.0);
                hits.push(Region::new(grip, Hit::View3D(Chip::Slide(which)), "Drag to adjust"));
            }
            if view.own_detail {
                let back = Rect::new(panel.x, panel.bottom() + 6.0, panel.width, 26.0);
                pill(ctx, back, "Only in this view  ·  as the scene has it", false);
                hits.push(Region::new(back, Hit::View3D(Chip::AsTheScene), "Go back to the quality of the scene's environment, which the game has too"));
            }
        }
        if view.counts {
            view.extractor.read_stats(&mut view.stats);
            let stats = &view.stats;
            let clusters = stats.clusters_hardware + stats.clusters_software;
            let text = format!(
                "{} meshes    {} triangles    {} clusters    {:.1} px error    {} pages",
                stats.instances,
                short(stats.triangles),
                short(clusters),
                stats.error_px,
                stats.pages_resident
            );
            let width = ctx.font.measure(&text, 13.0).x + 20.0;
            let rect = Rect::new(area.x + 8.0, area.bottom() - 34.0, width, 26.0);
            ctx.canvas.rounded_rect(rect, 5.0, Color::rgba(0.0, 0.0, 0.0, 0.62));
            label(ctx.canvas, ctx.font, &text, rect.x + 10.0, rect.y + 5.0, Color::WHITE);
        }
    }

    /// A button over the picture was clicked.
    pub(super) fn press_3d(&mut self, chip: Chip) {
        let Some(view) = self.view3d.get_mut() else { return };
        match chip {
            Chip::Light => view.scene.set_light(match view.scene.light() {
                Light::Scene => Light::Day,
                Light::Day => Light::Evening,
                Light::Evening => Light::Scene,
            }),
            Chip::Views => {
                self.popup = match self.popup {
                    Some(super::Popup::Views) => None,
                    _ => Some(super::Popup::Views),
                };
            }
            Chip::View(shown) => {
                view.debug = shown;
                self.popup = None;
            }
            Chip::Freeze => {
                view.frozen = !view.frozen;
                self.popup = None;
            }
            Chip::Counts => view.counts = !view.counts,
            Chip::Detail => view.sliders = !view.sliders,
            Chip::AsTheScene => view.own_detail = false,
            Chip::Grid => {
                view.grid = match view.grid {
                    Some(1.0) => Some(0.5),
                    Some(0.5) => Some(0.25),
                    Some(_) => None,
                    None => Some(1.0),
                }
            }
            Chip::Axes => view.own_axes = !view.own_axes,
            Chip::Slide(_) | Chip::Panel => {}
        }
    }

    /// Puts the open document's world into the frame, for the renderer. Does nothing for a 2D one.
    pub(crate) fn draw_3d(&self, frame: &mut Frame) {
        let Some(document) = self.document.as_ref().filter(|document| document.is_3d()) else { return };
        let area = self.view_area.get();
        if area.width < 1.0 || area.height < 1.0 {
            return;
        }
        let root = self.project.as_deref().or(document.path.parent()).unwrap_or(Path::new("."));
        let mut held = self.view3d.borrow_mut();
        let view = match &mut *held {
            Some(view) if view.root == root => view,
            other => other.insert(Box::new(Viewport3D::new(root, &document.path))),
        };
        view.turn_to(&document.path);
        // Another scene than the one that is played may have the same names in it.
        let plays = self.running && self.live.as_ref().is_some_and(|live| live.path == document.path);
        view.draw(document, plays.then_some(&self.play.live), self.chosen(), area, frame);
    }

    pub(super) fn tick_3d(&mut self, ctx: &mut EventCtx, dt: f32) {
        let Some(view) = self.view3d.get_mut() else { return };
        let mut problems = std::mem::take(&mut view.scene.problems);
        let mut news = Vec::new();
        if view.models.poll(&mut news) {
            ctx.redraw_after(LOADING);
        }
        for news in news {
            match news {
                News::Says(file, text) => self.dock.say(file, &text),
                News::Picture(file, picture) => self.thumbs.give(file, picture),
                News::Problem(problem) => problems.push(problem),
            }
            ctx.redraw();
        }
        if view.step(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        let (picked, also) = (view.picked(), view.picks_also);
        if view.pick.is_some() {
            // The answer comes a few frames after the question.
            ctx.redraw();
        }
        if let Some(found) = picked {
            match found {
                Some(id) if also => self.choose_also(id),
                // Beside everything with Shift held is a miss, and the selection stays.
                None if also => {}
                found => self.select(found),
            }
            if let Some(id) = found {
                self.reveal(id);
            }
            ctx.redraw();
        }
        let area = self.view_area.get();
        if self.view3d.get_mut().as_mut().is_some_and(|view| view.follow(area)) {
            ctx.redraw();
        }
        let landed = self.view3d.get_mut().as_mut().and_then(|view| {
            let dropped = view.dropped.as_ref()?;
            let (at, turn) = view.answer(dropped)?;
            Some((view.dropped.take()?.path, at, turn))
        });
        if let Some((path, at, turn)) = landed {
            let before = self.selected();
            self.spawn_3d(&path, None, Some(at));
            // The origin of a prefab is where whoever made it wants it to stand.
            if let Some(index) = self.selected().filter(|index| before != Some(*index))
                && let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut())
            {
                let place = document.entities[index].place(&document.source);
                if Category::path(&path) == Some(Category::Models) {
                    let name = document.entities[index].name.clone();
                    view.landing = Some(Landing { index, name, at: place.position, turn });
                } else if !turn.abs_diff_eq(Quat::IDENTITY, 1e-4) {
                    let place = Place3 { rotation: Place3::angles(turn * place.turn()), ..place };
                    let result = document.set_place(index, place, false);
                    self.result(result);
                }
            }
            ctx.redraw();
        } else if self.view3d.get_mut().as_ref().is_some_and(|view| view.dropped.is_some()) {
            ctx.redraw();
        }
        if let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut())
            && let Some((index, place)) = view.landed(document)
        {
            // It belongs to the drop, so one undo takes back both.
            let result = document.set_place(index, place, false);
            self.result(result);
            ctx.redraw();
        }
        if self.view3d.get_mut().as_ref().is_some_and(|view| view.landing.is_some()) {
            ctx.redraw_after(LOADING);
        }
        for problem in problems {
            self.push_console(problem, true);
            ctx.redraw();
        }
    }

    /// A 3D game without a camera shows nothing, which looks like a fault.
    pub(crate) fn warn_before_play(&mut self) {
        let Some(document) = self.document.as_ref().filter(|document| document.is_3d()) else { return };
        let on = |field: Option<&str>| field != Some("false");
        let active = document.entities.iter().any(|node| {
            node.component("Camera3D").is_some_and(|camera| {
                on(document::field_value(&camera.fields, &document.source, &["active"]))
            })
        });
        // A prefab in the scene may bring one along.
        if !active && !document.entities.iter().any(|node| node.base.is_some()) {
            self.push_console("The scene has no Camera3D, so the game shows nothing".into(), true);
        }
    }

    /// The files of the project were read again.
    pub(super) fn models_changed(&mut self) {
        if let Some(view) = self.view3d.get_mut() {
            view.models.changed();
        }
    }

    /// Prefabs or the names of the project's layers are others now, and the scenes are read again with them.
    pub(super) fn scene_files_changed_3d(&mut self, prefabs: &[PathBuf], layers: bool) {
        if prefabs.is_empty() && !layers {
            return;
        }
        if let Some(view) = self.view3d.get_mut() {
            for scene in view.kept.values_mut().map(|kept| &mut kept.scene).chain([&mut view.scene]) {
                scene.files_changed(prefabs, layers);
            }
        }
    }

    /// The boxes of the chosen entities that are cut out of a block.
    fn chosen_cuts(&self, view: &Viewport3D) -> Vec<(glam::Affine3A, Vec3)> {
        let Some(document) = &self.document else { return Vec::new() };
        let cut = |index: &usize| {
            let Some(block) = document.entities.get(*index).and_then(|node| node.component(BLOCK)) else { return false };
            document::field_value(&block.fields, &document.source, &["csg"]).is_some_and(|csg| csg.trim() == "subtract")
        };
        self.chosen().into_iter().filter(cut).filter_map(|index| view.stand(document, index).block).collect()
    }

    /// What the model of an entity is made of, as the fields of a component, and whether it has pictures of its own.
    pub(super) fn material_of(&self, id: usize) -> Option<(Vec<(String, String)>, bool)> {
        let document = self.document.as_ref()?;
        let mesh = document.entities.get(id)?.component("NaniteMesh3D")?;
        let asset = document::unquote(document::field_value(&mesh.fields, &document.source, &["asset"])?);
        let (material, maps) = self.view3d.borrow().as_ref()?.models.material(&asset)?;
        Some((super::schema3d::changed("Material3D", material), maps))
    }

    /// Whether the sliders of the detail are open.
    pub(super) fn shows_detail_3d(&self) -> bool {
        self.view3d.borrow().as_ref().is_some_and(|view| view.sliders)
    }

    pub(super) fn view_menu(&self) -> Vec<(String, Hit)> {
        let frozen = self.view3d.borrow().as_ref().is_some_and(|view| view.frozen);
        let freeze = if frozen { "Cull for this camera again" } else { "Freeze what is culled" };
        let views = VIEWS.iter().map(|(shown, name)| ((*name).to_owned(), Hit::View3D(Chip::View(*shown))));
        views.chain([(freeze.to_owned(), Hit::View3D(Chip::Freeze))]).collect()
    }

    /// What the menu for new entities offers in a 3D document: blocks, and starting points made of them.
    pub(super) fn block_menu(&self) -> Vec<(String, Hit)> {
        if !self.is_3d() {
            return Vec::new();
        }
        let shapes = blockout::SHAPES.iter().map(|(name, ..)| format!("Block: {name}"));
        let seeds = blockout::SEEDS.iter().map(|seed| format!("Blockout: {}", seed.name));
        let all = shapes.chain(seeds).chain([PLAYER.to_owned()]);
        all.map(|name| (name.clone(), Hit::Create(Some(name)))).collect()
    }

    /// Makes what an entry of [`block_menu`](Self::block_menu) stands for. `false` when it is none.
    pub(super) fn create_blocks(&mut self, entry: &str) -> bool {
        if entry == PLAYER {
            self.add_character();
            return true;
        }
        let Some((what, name)) = entry.split_once(": ") else { return false };
        let place = self.view3d.get_mut().as_ref().map_or(Vec3::ZERO, |view| view.free_place());
        let Some(document) = &mut self.document else { return false };
        let made = document.entities.len();
        let result = if what == "Block" {
            let Some((name, shape, size, more)) = blockout::SHAPES.iter().find(|(known, ..)| *known == name) else {
                return false;
            };
            let [x, y, z] = size;
            let middle = blockout::middle(shape);
            let on_the_ground = place + Vec3::new(0.0, 1.0 - middle.y, -middle.z) * Vec3::from(*size) * 0.5;
            let fields = format!("shape: {shape}\nsize: ({x}, {y}, {z})\n{more}");
            if more.contains("csg: subtract") {
                return self.create_cut(name, &fields, Vec3::from(*size), on_the_ground);
            }
            let half = Vec3::from(*size) * 0.5;
            let centre = on_the_ground + middle * half;
            let beside = |view: &Box<Viewport3D>| view.beside(centre - half, centre + half);
            let at = on_the_ground + self.view3d.get_mut().as_ref().map_or(Vec3::ZERO, beside);
            document.create_3d(None, name, Some((BLOCK, &fields)), at, None)
        } else {
            let Some(seed) = blockout::SEEDS.iter().find(|seed| seed.name == name) else { return false };
            document.create_group(name, place, seed.children())
        };
        let added = (document.entities.len() > made)
            .then(|| document.entities.iter().rposition(|node| node.parent.is_none()))
            .flatten();
        self.result(result);
        if added.is_some() {
            self.select(added);
        }
        true
    }

    /// A cut works on the block that is its parent, so it goes into the chosen one, through its wall and down to its
    /// floor like a door.
    fn create_cut(&mut self, name: &str, fields: &str, size: Vec3, alone: Vec3) -> bool {
        let Some(document) = &mut self.document else { return false };
        let value = |index: usize, key: &str| {
            let block = document.entities[index].component(BLOCK)?;
            document::field_value(&block.fields, &document.source, &[key]).map(str::trim)
        };
        let whole = |index: &usize| {
            document.entities[*index].component(BLOCK).is_some() && !matches!(value(*index, "csg"), Some("subtract"))
        };
        // What stands in the chosen block, another cut above all, is there to be cut around.
        let mut block = self.selected.filter(|index| *index < document.entities.len());
        while let Some(index) = block.filter(|index| !whole(index)) {
            block = document.entities[index].parent;
        }
        let (at, hint) = match block {
            Some(index) => {
                let shape = value(index, "shape").unwrap_or("box");
                let half = value(index, "size").and_then(document::vector3).unwrap_or(Vec3::ONE) * 0.5;
                let wall = match shape {
                    "hollow_room" => Vec3::Z * half.z,
                    "corridor" => Vec3::X * half.x,
                    _ => Vec3::ZERO,
                };
                let floor = Vec3::Y * (size.y * 0.5 - half.y);
                (blockout::middle(shape) * half + wall + floor, false)
            }
            None => (alone, true),
        };
        let name = document.free_name(block, name);
        let result = document.create_3d(block, &name, Some((BLOCK, fields)), at, None);
        let added = document.entities.iter().rposition(|node| node.parent == block && node.name == name);
        self.result(result);
        if hint {
            let text = "A cut takes its shape out of the block that is its parent. Drag it onto one in the scene tree.";
            self.push_console(text.into(), false);
        }
        if added.is_some() {
            self.select(added);
        }
        true
    }

    /// Copies the default character into the project and puts it into the open 3D scene, or into a new one.
    pub(crate) fn add_character(&mut self) {
        if self.running {
            self.push_console("Stop the preview before adding a player.".into(), true);
            return;
        }
        let Some(root) = self.project.clone().or_else(|| self.root.clone()) else {
            self.push_console("Open a project first".into(), true);
            return;
        };
        let made = match super::character::duplicate(&root) {
            Ok(made) => made,
            Err(error) => return self.push_console(error, true),
        };
        let mut at = None;
        if !self.is_3d() {
            self.create_document(false, true);
            if !self.is_3d() {
                return;
            }
            self.create_blocks("Blockout: Courtyard");
            at = Some(Vec3::new(0.0, 0.05, 5.0));
        }
        self.refresh_files();
        // The player brings a camera, and the first active one of a scene counts.
        if let Some(document) = &mut self.document {
            for index in 0..document.entities.len() {
                let camera = document.entities[index].components.iter().position(|part| part.kind == "Camera3D");
                if let Some(camera) = camera {
                    let _ = document.write_field(index, Some(camera), "active", "false".into());
                }
            }
        }
        // The scene stays in front, since it is what has changed and is to be saved.
        let script = self.reference(&made.script);
        self.push_console(format!("The player's script is {script}. A double click on it in Assets opens it."), false);
        let area = self.view_area.get();
        match at {
            None if self.view3d.get_mut().is_some() => self.drop_3d(made.prefab, area.center(), area, Modifiers::default()),
            _ => self.spawn_3d(&made.prefab, None, Some(at.unwrap_or(Vec3::Y * 0.05))),
        }
    }

    /// Something from the assets was let go over the picture. It lands on the surface there, on the grid. Shift
    /// aligns it to the surface, Ctrl leaves the grid.
    pub(super) fn drop_3d(&mut self, path: PathBuf, at: Vec2, area: Rect, held: Modifiers) {
        if let Some(view) = self.view3d.get_mut() {
            view.dropped = Some(view.ask_place(path, at, area, held));
        }
    }

    /// Shows where something from the assets would stand if it was let go there. Nothing once it is no longer held
    /// over the picture, or is nothing a scene can show.
    pub(super) fn carry_3d(&mut self, path: Option<&Path>, at: Vec2, area: Rect, held: Modifiers) {
        let shows = path.is_some_and(|path| matches!(Category::path(path), Some(Category::Models | Category::Prefabs)));
        let Some(view) = self.view3d.get_mut() else { return };
        if shows && area.contains(at) {
            view.carried.get_or_insert_default().next = Some((at, held));
        } else {
            view.carried = None;
        }
    }

    /// Adds what a file holds, as far as it is something for a 3D scene.
    pub(super) fn spawn_3d(&mut self, path: &Path, parent: Option<usize>, at: Option<Vec3>) {
        let relative = self.reference(path);
        match Category::path(path) {
            Some(Category::Prefabs) => self.create_3d(parent, None, Some(("prefab", &relative)), at),
            Some(Category::Models) => self.create_3d(parent, Some("NaniteMesh3D"), Some(("asset", &relative)), at),
            // A picture or a sound is nothing by itself there.
            _ => self.push_console(format!("{relative} is nothing a 3D scene can show by itself"), true),
        }
    }

    /// Takes hold of a handle of the selection, if one is under the pointer. With `copy` a copy goes with it and
    /// the entity stays.
    fn grab_3d(&mut self, point: Vec2, area: Rect, copy: bool) -> bool {
        let Some(mut index) = self.selected() else { return false };
        let mut chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let node = &document.entities[index];
        if node.locked(&document.source) {
            return false;
        }
        let stand = view.stand(document, index);
        let tool = self.viewport.tool;
        let Some(grip) = gizmos3d::pick(tool, &view.eye, area.size(), &stand, point - area.min()) else {
            return false;
        };
        let parent = node.parent.map_or(glam::Affine3A::IDENTITY, |parent| document.world3(parent));
        if parent.matrix3.determinant().abs() < 1e-9 {
            return false;
        }
        let place = node.place(&document.source);
        let before = document.source.clone();
        if copy {
            // Only what is moved leaves something behind. The other handles let the view turn.
            if !matches!(grip, Grip::Move(_) | Grip::Plane(_)) {
                return false;
            }
            // One of a group that is copied as a whole has no copy of its own that could be moved.
            let whole = document.copy_all(&chosen).and_then(|copies| {
                let last = copies.last().copied().ok_or("There is nothing to copy")?;
                Ok((copies, last))
            });
            match whole {
                Ok((copies, last)) => (chosen, index) = (copies, last),
                Err(error) => {
                    document.cancel_edit(before);
                    self.push_console(error, true);
                    return true;
                }
            }
        }
        let node = &document.entities[index];
        view.dragged = Some(Dragged {
            index,
            along: Along::new(document, index, &chosen),
            block: node.components.iter().position(|component| component.kind == BLOCK),
            pull: Pull {
                grip,
                stand,
                ray: view.ray(point, area),
                place,
                parent,
                size: stand.block.map_or(Vec3::ONE, |(_, half)| half * 2.0),
            },
            before,
            says: String::new(),
        });
        if copy {
            self.choose(chosen);
        }
        true
    }

    fn pull_3d(&mut self, point: Vec2, area: Rect, free: bool, both: bool) {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let ray = view.ray(point, area);
        let grid = if free { view.grid.is_none().then_some(0.25) } else { view.grid };
        let Some(dragged) = &mut view.dragged else { return };
        let Some(pulled) = dragged.pull.to(ray, grid, both) else { return };
        let now = dragged.pull.parent * pulled.place.matrix();
        let mut places = vec![(dragged.index, pulled.place)];
        places.extend(dragged.along.places(dragged.pull.grip, now));
        let mut result = document.set_places(&places, false);
        if let (Grip::Face(..), Some(block)) = (dragged.pull.grip, dragged.block) {
            let size = document::triple(pulled.size);
            result = result.and(document.preview_field(dragged.index, Some(block), "size", size));
        }
        if let (Some(opening), Some(block)) = (pulled.opening, dragged.block) {
            result = result.and(document.preview_field(dragged.index, Some(block), "opening", document::quadruple(opening)));
        }
        dragged.says = pulled.says;
        self.hover = Some(point);
        self.result(result);
    }

    /// The frame that was drawn is done, and what is in it is chosen too. One without a size is a click.
    fn choose_within(&mut self, to: Vec2, area: Rect) {
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let Some((Hold::Frame(from), _)) = view.hold else { return };
        if from.distance(to) < CLICK {
            view.picks_also = true;
            view.pick = Some(view.extractor.pick(0, view.pixel(from, area)));
            return;
        }
        let frame = selection::frame(from - area.min(), to - area.min());
        let found = view.within(document, frame, area.size());
        let mut chosen = self.chosen();
        chosen.retain(|id| !found.contains(id));
        chosen.extend(found);
        self.choose(chosen);
    }

    /// Lets go of a handle. The whole drag is one step of undo, or nothing if it is not kept.
    fn release_3d(&mut self, keep: bool) {
        let Some(view) = self.view3d.get_mut() else { return };
        view.let_go();
        if self.end_stroke(keep) {
            return;
        }
        let Some(view) = self.view3d.get_mut() else { return };
        if let (Some(dragged), Some(document)) = (view.dragged.take(), &mut self.document) {
            if keep {
                document.finish_edit(dragged.before);
            } else {
                document.cancel_edit(dragged.before);
            }
            self.result(Ok(()));
        }
    }

    /// Adds an entity at a place, where the view looks, or right on its parent, and picks it.
    pub(super) fn create_3d(
        &mut self,
        parent: Option<usize>,
        kind: Option<&str>,
        reference: Option<(&str, &str)>,
        at: Option<Vec3>,
    ) {
        let free = self.view3d.get_mut().as_ref().map_or(Vec3::ZERO, |view| view.free_place());
        let place = at.unwrap_or(if parent.is_none() { free } else { Vec3::ZERO });
        let Some(document) = &mut self.document else { return };
        let name = match (kind, reference) {
            (Some(BLOCK), _) => "Block".to_owned(),
            (_, Some((_, path))) => {
                let file = path.rsplit('/').next().unwrap_or(path);
                file.split('.').next().unwrap_or(file).to_owned()
            }
            (Some(kind), None) => kind.trim_end_matches("3D").to_owned(),
            (None, None) => "Entity".to_owned(),
        };
        let name = document.free_name(parent, &name);
        let result = document.create_3d(parent, &name, kind.map(|kind| (kind, "")), place, reference);
        let added = document.entities.iter().position(|node| node.parent == parent && node.name == name);
        self.result(result);
        if added.is_some() {
            self.select(added);
        }
    }

    /// The part of an event that is for the 3D view. `true` when nothing else may have it.
    pub(super) fn event_3d(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) -> bool {
        let selected = self.selected();
        let tool = self.viewport.tool;
        let open = self.popup.is_some() || self.edit.is_some();
        let bare = |view: &Self, point: Vec2| area.contains(point) && view.hit(point).is_none() && !open;
        let taken = match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                let (bare, hit) = (bare(self, p.position), self.hit(p.position));
                let free = self.view3d.get_mut().as_ref().is_some_and(|view| view.hold.is_none());
                let grabbed = bare
                    && free
                    && p.button == MouseButton::Left
                    && !self.space
                    && self.grab_3d(p.position, area, event.modifiers.alt);
                let painting = bare
                    && free
                    && !grabbed
                    && p.button == MouseButton::Left
                    && !self.space
                    && !event.modifiers.alt
                    && !event.modifiers.shift
                    && self.begin_stroke(p.position, area, event.modifiers.primary());
                let hand = self.space || tool == super::Tool::Hand;
                let Some(view) = self.view3d.get_mut() else { return false };
                let hold = match p.button {
                    _ if view.hold.is_some() => return true,
                    MouseButton::Left if let (false, Some(Hit::View3D(Chip::Slide(which)))) = (open, &hit) => {
                        view.slide(*which, p.position.x, area);
                        Hold::Slide(*which)
                    }
                    _ if !bare => return false,
                    _ if grabbed => Hold::Grip,
                    _ if painting => Hold::Brush,
                    MouseButton::Right => Hold::Look,
                    MouseButton::Middle => Hold::Pan,
                    MouseButton::Left if event.modifiers.alt => Hold::Orbit(view.pivot(selected)),
                    MouseButton::Left if hand => Hold::Pan,
                    // What it is depends on whether the pointer moves before it is let go.
                    MouseButton::Left if event.modifiers.shift => Hold::Frame(p.position),
                    MouseButton::Left => {
                        view.picks_also = event.modifiers.primary();
                        view.pick = Some(view.extractor.pick(0, view.pixel(p.position, area)));
                        self.popover = None;
                        ctx.focus();
                        ctx.consume();
                        ctx.redraw();
                        return true;
                    }
                    _ => return false,
                };
                view.hold = Some((hold, p.position));
                view.flight.fast = event.modifiers.shift;
                self.popover = None;
                ctx.focus();
                ctx.capture();
                true
            }
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let Some(view) = self.view3d.get_mut() else { return false };
                let Some((hold, last)) = &mut view.hold else { return false };
                let by = p.position - std::mem::replace(last, p.position);
                match *hold {
                    Hold::Look => view.eye.look(by),
                    Hold::Orbit(about) => view.eye.orbit(by, about),
                    Hold::Pan => view.eye.pan(by, area.height),
                    Hold::Slide(which) => view.slide(which, p.position.x, area),
                    Hold::Frame(_) => {}
                    Hold::Brush => self.stroke(p.position, area),
                    Hold::Grip => self.pull_3d(p.position, area, event.modifiers.primary(), event.modifiers.shift),
                }
                ctx.request_smooth();
                true
            }
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel) => {
                if self.view3d.get_mut().as_ref().is_none_or(|view| view.hold.is_none()) {
                    return false;
                }
                if p.phase == Phase::Up {
                    self.choose_within(p.position, area);
                }
                self.release_3d(p.phase == Phase::Up);
                ctx.release();
                // What it flew with comes to rest softly.
                ctx.request_smooth();
                true
            }
            InputEvent::Scroll(scroll) => {
                let looking = self.view3d.get_mut().as_ref().is_some_and(|view| view.hold.is_some());
                if !looking && (open || !area.contains(event.mouse)) {
                    return false;
                }
                let Some(view) = self.view3d.get_mut() else { return false };
                let steps = match scroll.unit {
                    ScrollUnit::Lines => scroll.delta.y,
                    _ => scroll.pixels(area.size()).y / (ROW * 3.0),
                };
                if looking {
                    view.eye.change_speed(steps);
                } else {
                    view.eye.zoom(steps, event.mouse - area.min(), area.size());
                }
                ctx.request_smooth();
                true
            }
            InputEvent::Key { key, down, .. } => {
                let Some(view) = self.view3d.get_mut() else { return false };
                if matches!(view.hold, Some((Hold::Look, _))) {
                    view.flight.fast = event.modifiers.shift;
                    view.press(*key, *down);
                    ctx.request_smooth();
                    true
                } else if *key == Key::Escape && *down && (view.dragged.is_some() || view.brush.is_painting()) {
                    self.release_3d(false);
                    ctx.release();
                    true
                } else if *key == Key::Escape && *down && !open && view.sliders {
                    view.sliders = false;
                    true
                } else if *down
                    && !open
                    && !event.modifiers.primary()
                    && let Some(turn) = match key {
                        Key::Keypad1 => Some(Vec2::ZERO),
                        Key::Keypad3 => Some(Vec2::new(std::f32::consts::FRAC_PI_2, 0.0)),
                        Key::Keypad7 => Some(Vec2::new(0.0, -1.55)),
                        _ => None,
                    }
                {
                    view.eye.look_along(turn);
                    true
                } else if *down && !open && !event.modifiers.primary() && *key == Key::Keypad5 {
                    view.eye.flat = !view.eye.flat;
                    true
                } else if *down && !open && !event.modifiers.primary() && matches!(key, Key::G | Key::X) {
                    self.press_3d(if *key == Key::G { Chip::Grid } else { Chip::Axes });
                    true
                } else if *key == Key::F && *down && !open && !event.modifiers.primary() {
                    view.frame(selected.filter(|_| !event.modifiers.shift), area.size());
                    ctx.request_smooth();
                    true
                } else if !open && self.brush_key(&event.event) {
                    true
                } else {
                    false
                }
            }
            InputEvent::Focus(false) => {
                self.release_3d(false);
                false
            }
            _ => false,
        };
        if taken {
            ctx.consume();
            ctx.redraw();
        }
        taken
    }
}

/// The place of a [`Viewport3D`] in the view, empty until it is needed. Drawing has only a shared hold of the view.
pub(super) type Held = RefCell<Option<Box<Viewport3D>>>;

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_graphics::Font;
    use horizon_ui::Widget;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 1600.0, 900.0);

    /// The view with a 3D document open, as it is once it was drawn. No GPU is needed for it.
    fn view() -> EngineWorkspaceView {
        let mut view = EngineWorkspaceView::new();
        let source = "scene 3d\nentity Box {\n  at: (0, 0, -5)\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(Path::new("."), Path::new("Test.scene.hor"))));
        view
    }

    fn context() -> EventCtx {
        EventCtx::new(BOUNDS, BOUNDS, true, true, false, true, Font::default())
    }

    fn send(view: &mut EngineWorkspaceView, event: InputEvent, mouse: Vec2) {
        let event = Event { time: 0.0, event, modifiers: Modifiers::default(), mouse };
        Widget::event(view, &mut context(), &event);
    }

    #[test]
    fn fly_keys_do_not_switch_tools() {
        let mut view = view();
        let middle = view.layout(BOUNDS).view.center();
        let tool = view.viewport.tool;
        send(&mut view, InputEvent::mouse(MouseButton::Right, true, middle), middle);
        for key in [Key::W, Key::E, Key::Q, Key::D] {
            send(&mut view, InputEvent::key(key, true), middle);
        }
        assert!(view.viewport.tool == tool);
        let from = view.view3d.get_mut().as_ref().unwrap().eye.at;
        let mut ctx = context();
        for _ in 0..30 {
            view.tick_3d(&mut ctx, 1.0 / 60.0);
        }
        let held = view.view3d.get_mut().as_ref().unwrap();
        assert!(held.eye.at.distance(from) > 0.1);
        // Up and down were both held, so it goes ahead and to the right.
        assert!((held.eye.at - from).dot(held.eye.ahead()) > 0.0);
        send(&mut view, InputEvent::mouse(MouseButton::Right, false, middle), middle);
        assert_eq!(view.view3d.get_mut().as_ref().unwrap().flight, Flight::default());
    }

    #[test]
    fn one_drag_is_one_undo_step() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let before = view.document.as_ref().unwrap().source.clone();
        let on = |view: &mut EngineWorkspaceView, x: f32| {
            let eye = &view.view3d.get_mut().as_ref().unwrap().eye;
            area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap()
        };
        let (from, to) = (on(&mut view, 0.8), on(&mut view, 2.8));
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, from), from);
        for step in 1..=10 {
            let at = from.lerp(to, step as f32 / 10.0);
            let moved = horizon_input::Pointer::mouse(Phase::Move, at, MouseButton::Left);
            send(&mut view, InputEvent::Pointer(moved), at);
        }
        send(&mut view, InputEvent::mouse(MouseButton::Left, false, to), to);
        let document = view.document.as_mut().unwrap();
        let place = document.entities[0].place(&document.source).position;
        assert!(place.distance(Vec3::new(2.0, 0.0, -5.0)) < 1e-3, "{place}");
        document.undo();
        assert_eq!(document.source, before);
    }

    #[test]
    fn a_window_is_made_wider_in_the_view() {
        let mut view = view();
        let source = "scene 3d\nentity Wall {\n  at: (0, 0, -5),\n  PrototypeBlock3D block {\n    shape: window_wall,\n    size: (4, 3, 0.2),\n    opening: (0, 1, 1, 1)\n  }\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Rect;
        let on = |view: &mut EngineWorkspaceView, x: f32| {
            let eye = &view.view3d.get_mut().as_ref().unwrap().eye;
            area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap()
        };
        let (from, to) = (on(&mut view, 0.5), on(&mut view, 1.0));
        assert!(view.grab_3d(from, area, false));
        view.pull_3d(to, area, false, false);
        view.release_3d(true);
        let document = view.document.as_mut().unwrap();
        assert!(document.source.contains("opening: (0.25, 1, 1.5, 1)"), "{}", document.source);
        assert!(document.source.contains("size: (4, 3, 0.2)"));
        document.undo();
        assert_eq!(document.source, source);
    }

    #[test]
    fn a_drag_with_alt_leaves_the_original() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let (before, count) = (view.document.as_ref().unwrap().source.clone(), view.document.as_ref().unwrap().entities.len());
        let handle = {
            let eye = &view.view3d.get_mut().as_ref().unwrap().eye;
            area.min() + eye.on_screen(Vec3::new(0.8, 0.0, -5.0), area.size()).unwrap()
        };
        let to = {
            let eye = &view.view3d.get_mut().as_ref().unwrap().eye;
            area.min() + eye.on_screen(Vec3::new(2.8, 0.0, -5.0), area.size()).unwrap()
        };
        assert!(view.grab_3d(handle, area, true));
        view.pull_3d(to, area, false, false);
        view.release_3d(true);
        let copy = view.selected().unwrap();
        let document = view.document.as_mut().unwrap();
        assert_eq!(document.entities.len(), count + 1);
        assert_ne!(copy, 0);
        let place = |index: usize| document.entities[index].place(&document.source).position;
        assert!(place(0).distance(Vec3::new(0.0, 0.0, -5.0)) < 1e-3, "{}", place(0));
        assert!(place(copy).distance(Vec3::new(2.0, 0.0, -5.0)) < 1e-3, "{}", place(copy));
        document.undo();
        assert_eq!(document.source, before);
    }

    #[test]
    fn a_dropped_model_appears_without_setup() {
        let root = std::env::temp_dir().join(format!("hex-model-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        // One triangle, written by hand.
        let bytes: Vec<u8> = [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(root.join("models/leaf.bin"), bytes).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36,"uri":"leaf.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,2,0]}]}"#;
        let file = root.join("models/leaf.gltf");
        std::fs::write(&file, text).unwrap();

        let mut view = view();
        view.project = Some(root.clone());
        view.spawn_3d(&file, None, Some(Vec3::X));
        let document = view.document.as_ref().unwrap();
        let index = view.selected().unwrap();
        assert_eq!(document.entities[index].name, "leaf");
        let mut seen = Viewport3D::new(&root, Path::new("Test.scene.hor"));
        seen.scene.read(document);
        assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
        let id = seen.scene.id_of(index).unwrap();
        let look = ViewRequest3D { camera: Some(seen.eye.camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let started = std::time::Instant::now();
        let (low, high) = loop {
            seen.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&look));
            if let Some(bounds) = seen.extractor.bounds(id) {
                break bounds;
            }
            assert!(started.elapsed().as_secs() < 20, "the model never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(low.distance(Vec3::X) < 0.05 && high.distance(Vec3::new(2.0, 2.0, 0.0)) < 0.05, "{low} {high}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dropped_model_stands_on_the_surface() {
        let root = std::env::temp_dir().join(format!("hex-landing-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        // One triangle that reaches a metre below its origin.
        let bytes: Vec<u8> = [0.0_f32, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(root.join("models/low.bin"), bytes).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36,"uri":"low.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,-1,0],"max":[1,1,0]}]}"#;
        let file = root.join("models/low.gltf");
        std::fs::write(&file, text).unwrap();

        let mut view = view();
        view.project = Some(root.clone());
        view.spawn_3d(&file, None, Some(Vec3::Y * 2.0));
        let index = view.selected().unwrap();
        let document = view.document.as_ref().unwrap();
        let mut seen = Viewport3D::new(&root, Path::new("Test.scene.hor"));
        seen.landing = Some(Landing { index, name: "low".into(), at: Vec3::Y * 2.0, turn: Quat::IDENTITY });
        seen.scene.read(document);
        let look = ViewRequest3D { camera: Some(seen.eye.camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let started = std::time::Instant::now();
        let at = loop {
            seen.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&look));
            if let Some((_, at)) = seen.landed(document) {
                break at;
            }
            assert!(started.elapsed().as_secs() < 20, "the model never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(at.position.distance(Vec3::Y * 3.0) < 0.05, "{}", at.position);
        assert!(seen.landing.is_none());

        // On a wall that looks along x it stands out from it, and reaches it with its lower end.
        let turn = standing(Vec3::X, true);
        assert!(standing(Vec3::X, false) == Quat::IDENTITY);
        seen.landing = Some(Landing { index, name: "low".into(), at: Vec3::Y * 2.0, turn });
        let (_, wall) = seen.landed(document).unwrap();
        assert!(wall.position.distance(Vec3::new(1.0, 2.0, 0.0)) < 0.05, "{}", wall.position);
        assert!((wall.turn() * Vec3::Y).distance(Vec3::X) < 1e-3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_held_over_the_view_shows_its_spot() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        let (at, held) = (area.center(), Modifiers::default());
        let asks = |view: &mut EngineWorkspaceView| {
            let view = view.view3d.get_mut().as_mut().unwrap();
            view.follow(area);
            view.carried.as_ref().map(|carried| (carried.asked.is_some(), carried.next.is_some()))
        };
        view.carry_3d(Some(Path::new("models/chair.glb")), at, area, held);
        assert_eq!(asks(&mut view), Some((true, false)));
        // The next place waits until there is an answer about the last one.
        view.carry_3d(Some(Path::new("models/chair.glb")), at + Vec2::ONE, area, held);
        assert_eq!(asks(&mut view), Some((true, true)));
        view.carry_3d(Some(Path::new("models/chair.glb")), area.min() - Vec2::ONE, area, held);
        assert_eq!(asks(&mut view), None);
        view.carry_3d(Some(Path::new("sounds/step.wav")), at, area, held);
        assert_eq!(asks(&mut view), None);
    }

    #[test]
    fn every_starting_point_can_be_read() {
        let mut view = view();
        for (name, _) in view.block_menu().into_iter().filter(|(name, _)| name != PLAYER) {
            assert!(view.create_blocks(&name), "{name}");
        }
        let document = view.document.as_ref().unwrap();
        let mut world = DocumentWorld3D::new(Path::new("."));
        world.read(document);
        assert!(world.problems.is_empty(), "{:?}", world.problems);
        assert_eq!(document.entities.iter().filter(|node| node.parent.is_none()).count(), 18);
    }

    #[test]
    fn a_new_player_leaves_the_scene_in_front() {
        let root = std::env::temp_dir().join(format!("hex-player-in-scene-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let project = "project {\n  name: \"Mine\",\n  namespace: Mine.Game,\n  layers: [world],\n}\n";
        std::fs::write(root.join("project.hor"), project).unwrap();
        let mut view = view();
        view.project = Some(root.clone());
        view.document = Some(Document::parse(root.join("Test.scene.hor"), "scene 3d\n".into()).unwrap());
        view.add_character();
        assert!(view.files_to_open.is_empty(), "Ctrl+S would mean the script and the scene would stay unsaved");
        let said = view.dock.console.iter().any(|line| line.text.contains("script is scripts/PlayerController.hor."));
        assert!(said && root.join("scripts/PlayerController.hor").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_new_block_stands_beside_the_one_before() {
        // The floor is thick enough to reach into them all, and moves none of them.
        let source = "scene 3d\nentity Floor {\n  PrototypeBlock3D block {\n    size: (80, 0.2, 80)\n  }\n}\n";
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.view3d.get_mut().as_mut().unwrap().scene.read(view.document.as_ref().unwrap());
        let mut places = Vec::new();
        for name in ["Block: Box", "Block: Box", "Block: Pillar", "Block: Stairs"] {
            assert!(view.create_blocks(name), "{name}");
            let document = view.document.as_ref().unwrap();
            view.view3d.get_mut().as_mut().unwrap().scene.read(document);
            places.push(document.world3(view.selected.unwrap()).translation);
        }
        let view3d = view.view3d.get_mut().as_ref().unwrap();
        let free = view3d.free_place();
        assert_eq!((places[0].x, places[0].z), (free.x, free.z), "{places:?}");
        let boxes: Vec<(Vec3, Vec3)> = (view3d.scene.world.query::<PrototypeBlock3D>())
            .filter(|(_, block)| block.size.x < 80.0)
            .map(|(id, block)| {
                let place = view3d.scene.world.world_matrix(id).unwrap();
                let points = block.spec().mesh().positions.into_iter().map(|point| place.transform_point3(point));
                join(points.map(|point| (point, point))).unwrap()
            })
            .collect();
        assert_eq!(boxes.len(), 4);
        for (index, one) in boxes.iter().enumerate() {
            for other in &boxes[..index] {
                let meets = (one.0 + 1e-3).cmplt(other.1).all() && (one.1 - 1e-3).cmpgt(other.0).all();
                assert!(!meets, "{one:?} {other:?}");
            }
        }
    }

    #[test]
    fn a_cut_goes_into_the_chosen_block() {
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
        assert!(view.create_blocks("Block: Room"));
        let room = view.selected;
        assert!(view.create_blocks("Block: Cut"));
        // With the first cut chosen the second one goes into the room as well.
        assert!(view.create_blocks("Block: Cut"));
        let document = view.document.as_ref().unwrap();
        let cuts: Vec<_> = document.entities.iter().filter(|node| node.name.starts_with("Cut")).collect();
        assert_eq!(cuts.iter().map(|cut| (&*cut.name, cut.parent)).collect::<Vec<_>>(), [("Cut", room), ("Cut2", room)]);
        assert_eq!(view.selected.map(|index| &*document.entities[index].name), Some("Cut2"));

        // It really takes something away, in the wall and not in the air of the room.
        let mut scene = DocumentWorld3D::new(Path::new("."));
        scene.read(document);
        assert!(scene.problems.is_empty(), "{:?}", scene.problems);
        let place = scene.world.get::<PrototypeBlock3D>(scene.id_of(room.unwrap()).unwrap()).unwrap().spec().size;
        let cut = document.world3(document.entities.iter().position(|node| node.name == "Cut").unwrap()).translation;
        let home = document.world3(room.unwrap()).translation;
        assert_eq!((cut - home).z, place[2] * 0.5);

        // It is chosen and can be seen, which the room isn't by these lines.
        let view3d = view.view3d.borrow();
        let boxes = view.chosen_cuts(view3d.as_ref().unwrap());
        assert_eq!(boxes.iter().map(|cut| cut.1 * 2.0).collect::<Vec<_>>(), [Vec3::new(1.2, 2.2, 1.0)]);
        assert_eq!(gizmos3d::edges(&Eye::towards(Vec3::ONE * 30.0, Vec3::ZERO), Vec2::new(1280.0, 720.0), boxes[0]).len(), 12);
        drop(view3d);
        view.select(room);
        assert!(view.chosen_cuts(view.view3d.borrow().as_ref().unwrap()).is_empty());

        // Without a block to cut it stands alone and says what is missing.
        view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
        view.selected = None;
        assert!(view.create_blocks("Block: Cut"));
        assert_eq!(view.document.as_ref().unwrap().entities[0].parent, None);
        assert!(view.dock.console.back().is_some_and(|line| line.text.contains("Drag it onto one")));
    }

    #[test]
    fn every_block_is_whole_and_stands_on_the_ground() {
        let shapes = blockout::SHAPES.iter().map(|(name, ..)| format!("Block: {name}"));
        let seeds = blockout::SEEDS.iter().map(|seed| format!("Blockout: {}", seed.name));
        for name in shapes.chain(seeds) {
            let mut view = view();
            view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
            let ground = view.view3d.get_mut().as_ref().unwrap().free_place().y;
            assert!(view.create_blocks(&name), "{name}");
            let mut scene = DocumentWorld3D::new(Path::new("."));
            scene.read(view.document.as_ref().unwrap());
            let mut lowest = f32::MAX;
            for (id, block) in scene.world.query::<PrototypeBlock3D>() {
                let spec = block.spec();
                horizon::blockout3d::shape::check(&spec).unwrap_or_else(|error| panic!("{name}: {error}"));
                let place = scene.world.world_matrix(id).unwrap();
                let points = spec.mesh().positions.into_iter().map(|point| place.transform_point3(point).y - ground);
                let low = points.fold(f32::MAX, f32::min);
                // The top of a floor is the ground of a starting point.
                let floats = matches!(block.shape, BlockKind3D::Pillar | BlockKind3D::LinearStairs) && low.abs() > 1e-3;
                assert!(!floats, "{name}: {low}");
                lowest = lowest.min(low);
            }
            let foot = if name.starts_with("Block:") { 0.0 } else { -0.2 };
            assert!((lowest - foot).abs() < 1e-3, "{name}: {lowest}");
        }
    }

    #[test]
    fn a_scene_opens_where_its_game_looks_from() {
        let source = "scene 3d\nentity Player {\n  at: (0, 1, 0),\n  SpringArm3D arm {\n    length: 4\n  },\n  entity Eyes {\n    Camera3D camera {\n      active: true\n    }\n  }\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let mut view = Viewport3D::new(Path::new("."), Path::new("Test.scene.hor"));
        view.scene.read(&document);
        assert!(view.scene.problems.is_empty(), "{:?}", view.scene.problems);
        // No mesh was asked for yet.
        view.look_as_the_game();
        assert!(view.eye.at.distance(Vec3::new(0.0, 1.0, 4.0)) < 1e-3, "{}", view.eye.at);
        assert!(view.eye.ahead().distance(Vec3::NEG_Z) < 1e-3);

        // Whoever has flown on meanwhile stays there.
        view.eye.at = Vec3::splat(9.0);
        view.look_as_the_game();
        assert!(!view.look_at_all(BOUNDS.size()));
        assert_eq!(view.eye.at, Vec3::splat(9.0));
        assert!(view.first.is_none());
    }

    #[test]
    fn a_scene_without_a_camera_is_seen_whole_unless_somebody_moved() {
        let source = "scene 3d\nentity Wall {\n  at: (50, 0, 0),\n  PrototypeBlock3D block {\n    size: (4, 3, 0.2)\n  }\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        for moved in [false, true] {
            let mut view = Viewport3D::new(Path::new("."), Path::new("Test.scene.hor"));
            view.scene.read(&document);
            let look = ViewRequest3D { camera: Some(view.eye.camera()), extent: [64, 64], ..ViewRequest3D::default() };
            // The wall is cooked on another thread.
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                view.extractor.extract(&view.scene.world, 1.0, std::slice::from_ref(&look));
                if !view.extractor.is_loading() {
                    break;
                }
                assert!(std::time::Instant::now() < until, "the wall never comes");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            view.look_as_the_game();
            assert_eq!(view.eye, Eye::default());
            if moved {
                view.eye.look(Vec2::ONE);
            }
            assert_eq!(view.look_at_all(BOUNDS.size()), !moved);
            assert_eq!(view.eye.at.distance(Vec3::X * 50.0) < 10.0, !moved, "{}", view.eye.at);
        }
    }

    #[test]
    fn grass_grows_in_the_view_and_a_stroke_is_one_step() {
        let source = "scene 3d\nentity Ground {\n  at: (0, -0.5, 0),\n  PrototypeBlock3D block {\n    size: (20, 1, 20)\n  }\n}\nentity Meadow {\n  GrassField3D grass {\n    size: (16, 4, 16)\n  }\n}\n";
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.viewport.tool = Tool::Rect;
        view.select(Some(1));
        // What the view does with each picture, without a window.
        let show = |view: &mut EngineWorkspaceView| {
            let document = view.document.as_ref().unwrap();
            let held = view.view3d.get_mut().as_mut().unwrap();
            held.scene.read(document);
            let look = ViewRequest3D { camera: Some(held.eye.camera()), extent: [64, 64], ..ViewRequest3D::default() };
            let mut changed = true;
            for _ in 0..50 {
                let grass = held.extractor.extract(&held.scene.world, 1.0, std::slice::from_ref(&look)).grass.clone();
                if !grass3d::grow(&mut held.scene, held.extractor.grass(), changed, |_| {}) {
                    return grass;
                }
                changed = false;
            }
            panic!("it never ends");
        };
        let full = |grass: &[horizon::render3d::grass::GrassField]| {
            assert_eq!(grass.len(), 1);
            grass[0].samples.iter().filter(|sample| *sample >> 16 & 255 == 255).count()
        };
        let before = full(&show(&mut view));
        assert_eq!(before, 33 * 33);

        let area = view.layout(BOUNDS).view;
        let held = view.view3d.get_mut().as_mut().unwrap();
        held.eye = Eye::towards(Vec3::new(0.0, 12.0, 8.0), Vec3::ZERO);
        let (from, to) = (area.center(), area.center() + Vec2::new(90.0, 0.0));
        let ctrl = Modifiers { control: true, super_key: true, ..Modifiers::default() };
        for event in [
            InputEvent::mouse(MouseButton::Left, true, from),
            InputEvent::Pointer(horizon_input::Pointer::mouse(Phase::Move, to, MouseButton::Left)),
            InputEvent::mouse(MouseButton::Left, false, to),
        ] {
            let event = Event { time: 0.0, event, modifiers: ctrl, mouse: to };
            Widget::event(&mut view, &mut context(), &event);
        }
        assert!(view.document.as_ref().unwrap().source.contains("painted: \""));
        let after = full(&show(&mut view));
        assert!(after < before - 20, "{after} of {before}");
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, source);
        assert_eq!(full(&show(&mut view)), before);
    }

    #[test]
    fn idle_viewport_requests_no_frames() {
        let mut view = view();
        let middle = view.layout(BOUNDS).view.center();
        let held = view.view3d.get_mut().as_mut().unwrap();
        assert!(!held.step(1.0 / 60.0), "it moves on its own");
        send(&mut view, InputEvent::mouse(MouseButton::Right, true, middle), middle);
        send(&mut view, InputEvent::key(Key::W, true), middle);
        assert!(view.view3d.get_mut().as_mut().unwrap().step(1.0 / 60.0));
        send(&mut view, InputEvent::mouse(MouseButton::Right, false, middle), middle);
        let held = view.view3d.get_mut().as_mut().unwrap();
        let frames = (0..240).take_while(|_| held.step(1.0 / 60.0)).count();
        assert!(frames < 120, "it still moves after {frames} frames");
        let at = held.eye.at;
        assert!(!held.step(1.0 / 60.0));
        assert_eq!(held.eye.at, at);
    }

    #[test]
    fn escape_closes_the_sliders() {
        let mut view = view();
        view.press_3d(Chip::Detail);
        assert!(view.shows_detail_3d());
        let middle = view.layout(BOUNDS).view.center();
        send(&mut view, InputEvent::key(Key::Escape, true), middle);
        assert!(!view.shows_detail_3d());
    }

    #[test]
    fn the_sliders_show_the_engines_settings_and_those_of_a_scene() {
        for settings in [Settings3D::default(), Settings3D::low(), Settings3D::balanced(), Settings3D::high()] {
            let shown = Detail::of(&settings).chosen();
            assert!((shown.threshold_px - settings.threshold_px).abs() < 1e-3);
            assert!(shown.triangle_budget.abs_diff(settings.triangle_budget) < 100, "{shown:?}");
            assert!((shown.detail_distance - settings.detail_distance).abs() < 0.1);
        }
    }
}
