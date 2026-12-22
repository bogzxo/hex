//! The view of a 3D document: a world made from its text, drawn by the engine's own renderer into a layer that
//! the canvas shows. Nothing of it exists until such a document is on show.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use horizon::assets3d::CookService;
use horizon::core::threading::WorkScheduler;
use horizon::Frame;
use horizon::render3d::{GpuLayer, Settings3D};
use horizon::scene::{EntityId, World};
use horizon::scene3d::{Extractor3D, Meshes3D, ViewRequest3D};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::{EventCtx, Paint};

use super::EngineWorkspaceView;
use super::camera3d::{Eye, Flight};
use super::document::Document;
use super::scene_tree::ROW;
use super::world3d::DocumentWorld3D;

/// Beside [`GAME_LAYER`](horizon::scene3d::GAME_LAYER), which a scene of Hex itself may have.
const LAYER: GpuLayer = GpuLayer(1);
/// How soon it looks again whether a mesh or texture is ready.
const LOADING: f32 = 0.05;
/// The first step after a rest: how long the rest was says nothing about the movement.
const FIRST_STEP: f32 = 1.0 / 60.0;

/// What the pointer does while a button is held in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// Looks around, and the keys fly.
    Look,
    /// Turns about a place.
    Orbit(Vec3),
    Pan,
}

/// What a document was seen as when another one took its place.
struct Kept {
    eye: Eye,
    scene: DocumentWorld3D,
    extractor: Extractor3D,
}

pub(super) struct Viewport3D {
    /// The folder of the project, which its meshes come from.
    root: PathBuf,
    meshes: Meshes3D,
    path: PathBuf,
    scene: DocumentWorld3D,
    extractor: Extractor3D,
    pub eye: Eye,
    /// The last documents, so that going back to one shows it at once.
    kept: HashMap<PathBuf, Kept>,
    /// It has not been seen whole yet, and is shown from where it can be once its meshes are there.
    fresh: bool,
    hold: Option<(Hold, Vec2)>,
    flight: Flight,
    moving: bool,
}

/// Documents beside the one on show whose worlds are kept.
const MOST_KEPT: usize = 4;

fn extractor(meshes: &Meshes3D) -> Extractor3D {
    let mut extractor = Extractor3D::default();
    extractor.set_library(Some(meshes));
    extractor.rest_when_still(true);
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
        let meshes = Meshes3D::new(CookService::new(root, WorkScheduler::new(workers)));
        Self {
            root: root.to_owned(),
            path: path.to_owned(),
            scene: DocumentWorld3D::new(root),
            extractor: extractor(&meshes),
            meshes,
            eye: Eye::default(),
            kept: HashMap::new(),
            fresh: true,
            hold: None,
            flight: Flight::default(),
            moving: false,
        }
    }

    /// Goes to another document of the same project, and keeps what there is of the one before.
    fn turn_to(&mut self, path: &Path) {
        if self.path == path {
            return;
        }
        let next = self.kept.remove(path);
        self.fresh = next.is_none();
        let next = next.unwrap_or_else(|| Kept {
            eye: Eye::default(),
            scene: DocumentWorld3D::new(&self.root),
            extractor: extractor(&self.meshes),
        });
        let before = Kept {
            eye: std::mem::replace(&mut self.eye, next.eye),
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
        self.let_go();
    }

    fn draw(&mut self, document: &Document, area: Rect, frame: &mut Frame) {
        self.scene.read(document);
        let extent = (area.size() * frame.scale_factor).round().max(Vec2::ONE).as_uvec2().to_array();
        let view = ViewRequest3D {
            layer: LAYER,
            extent,
            camera: Some(self.eye.camera()),
            settings: Settings3D::default(),
            ..ViewRequest3D::default()
        };
        let mut world = self.extractor.extract(&self.scene.world, 1.0, std::slice::from_ref(&view));
        if self.fresh && !self.extractor.is_loading() {
            self.fresh = false;
            if self.look_at_all(area.size()) {
                self.extractor.cut();
                let view = ViewRequest3D { camera: Some(self.eye.camera()), ..view };
                world = self.extractor.extract(&self.scene.world, 1.0, &[view]);
            }
        }
        frame.world3d = Some(world);
        if self.extractor.is_loading() {
            frame.wake_after = Some(frame.wake_after.map_or(LOADING, |after| after.min(LOADING)));
        }
    }

    /// Jumps to where the scene's own camera is, or else to where everything is seen.
    fn look_at_all(&mut self, size: Vec2) -> bool {
        let world = &self.scene.world;
        let roots = world.iter().filter(|(_, entity)| entity.parent().is_none());
        let all = join(roots.filter_map(|(id, _)| bounds_of(world, &self.extractor, id)));
        let own = self.extractor.active_camera(world).and_then(|id| world.world_matrix(id));
        if let Some(place) = own {
            let at: Vec3 = place.translation;
            let ahead = place.matrix3 * Vec3::NEG_Z;
            let reach = all.map_or(5.0, |(low, high)| at.distance((low + high) * 0.5));
            let speed = self.eye.speed;
            self.eye = Eye::towards(at, at + ahead.normalize_or(Vec3::NEG_Z) * reach.max(1.0));
            self.eye.speed = speed;
            return true;
        }
        let Some((low, high)) = all else { return false };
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
    /// Whether the open document is a 3D one.
    pub(super) fn is_3d(&self) -> bool {
        self.document.as_ref().is_some_and(Document::is_3d)
    }

    /// Shows the layer that [`draw_3d`](Self::draw_3d) has filled by the time the canvas is drawn.
    pub(super) fn paint_3d(&self, ctx: &mut Paint<'_>, area: Rect) {
        ctx.canvas.fill_rect(area, ctx.theme.sunken());
        ctx.canvas.gpu_layer(LAYER, area);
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
        view.draw(document, area, frame);
    }

    pub(super) fn tick_3d(&mut self, ctx: &mut EventCtx, dt: f32) {
        let Some(view) = self.view3d.get_mut() else { return };
        let problems = std::mem::take(&mut view.scene.problems);
        if view.step(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        for problem in problems {
            self.push_console(problem, true);
            ctx.redraw();
        }
    }

    /// Adds an entity where the view looks, or right on its parent, and picks it.
    pub(super) fn create_3d(&mut self, parent: Option<usize>, kind: Option<&str>, reference: Option<(&str, &str)>) {
        let ahead = self.view3d.get_mut().as_ref().map_or(Vec3::ZERO, |view| view.eye.at + view.eye.ahead() * view.eye.reach);
        // Half a metre is as fine as one wants to see in the text.
        let place = if parent.is_none() { (ahead * 2.0).round() * 0.5 } else { Vec3::ZERO };
        let Some(document) = &mut self.document else { return };
        let name = match (kind, reference) {
            (Some("PrototypeBlock3D"), _) => "Block".to_owned(),
            (Some(kind), _) => kind.trim_end_matches("3D").to_owned(),
            (None, Some((_, path))) => {
                let file = path.rsplit('/').next().unwrap_or(path);
                file.split('.').next().unwrap_or(file).to_owned()
            }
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
                let bare = bare(self, p.position);
                let hand = self.space || tool == super::Tool::Hand;
                let Some(view) = self.view3d.get_mut() else { return false };
                let hold = match p.button {
                    _ if view.hold.is_some() => return true,
                    _ if !bare => return false,
                    MouseButton::Right => Hold::Look,
                    MouseButton::Middle => Hold::Pan,
                    MouseButton::Left if event.modifiers.alt => Hold::Orbit(view.pivot(selected)),
                    MouseButton::Left if hand => Hold::Pan,
                    MouseButton::Left => {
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
                }
                ctx.request_smooth();
                true
            }
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel) => {
                let Some(view) = self.view3d.get_mut().as_mut().filter(|view| view.hold.is_some()) else {
                    return false;
                };
                view.let_go();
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
                } else if *key == Key::F && *down && !open && !event.modifiers.primary() {
                    view.frame(selected.filter(|_| !event.modifiers.shift), area.size());
                    ctx.request_smooth();
                    true
                } else {
                    false
                }
            }
            InputEvent::Focus(false) => {
                if let Some(view) = self.view3d.get_mut() {
                    view.let_go();
                }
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
