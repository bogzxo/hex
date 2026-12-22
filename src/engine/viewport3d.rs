//! The view of a 3D document: a world made from its text, drawn by the engine's own renderer into a layer that
//! the canvas shows. Nothing of it exists until such a document is on show.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use horizon::assets3d::CookService;
use horizon::core::threading::WorkScheduler;
use horizon::Frame;
use horizon::render3d::{DebugView, GpuLayer, PickAnswer, PickTicket, Settings3D, Stats3D};
use horizon::scene::{EntityId, World};
use horizon::scene3d::{Extractor3D, Meshes3D, ViewRequest3D};
use horizon_core::{Color, Rect};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::{EventCtx, Paint};

use super::EngineWorkspaceView;
use super::camera3d::{Eye, Flight};
use super::document::Document;
use super::scene_tree::ROW;
use super::world3d::{DocumentWorld3D, Light};
use super::{Button, Hit, Region, icon_button, label};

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

/// The buttons over the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Chip {
    Light,
    Clusters,
    Wire,
    Counts,
    Detail,
    /// One of the three sliders of the detail.
    Slide(usize),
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

    fn apply(self, settings: &mut Settings3D) {
        let or_off = |ends, share: f32| if share < OFF { Self::value(ends, share) } else { 0.0 };
        settings.threshold_px = Self::value(ERROR, 1.0 - self.0[0]);
        settings.triangle_budget = or_off(BUDGET, self.0[1]) as u32;
        settings.detail_distance = or_off(DISTANCE, self.0[2]);
    }

    fn says(self, which: usize) -> String {
        let mut settings = Settings3D::default();
        self.apply(&mut settings);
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
    Rect::new(area.right() - PANEL.x - 8.0, area.y + 38.0, PANEL.x, PANEL.y)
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
    /// Moves a slider.
    Slide(usize),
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
    /// Pixels of the picture, which picks count in.
    extent: [u32; 2],
    pick: Option<PickTicket>,
    /// The selection that has its line, and the text it was found in.
    marked: Option<(usize, u64)>,
    debug: DebugView,
    detail: Detail,
    /// Whether the sliders are open, and whether the counts are shown.
    sliders: bool,
    counts: bool,
    stats: Stats3D,
}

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
            extent: [1, 1],
            pick: None,
            marked: None,
            debug: DebugView::Lit,
            detail: Detail::default(),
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
        (self.pick, self.marked) = (None, None);
        self.extractor.mark([]);
        self.let_go();
    }

    fn draw(&mut self, document: &Document, selected: Option<usize>, area: Rect, frame: &mut Frame) {
        self.scene.read(document);
        let marked = selected.map(|index| (index, document.revision()));
        if self.marked != marked {
            self.marked = marked;
            self.extractor.mark(selected.map(|index| self.scene.family(index)).unwrap_or_default());
        }
        let extent = (area.size() * frame.scale_factor).round().max(Vec2::ONE).as_uvec2().to_array();
        self.extent = extent;
        let mut settings = Settings3D::default();
        self.detail.apply(&mut settings);
        let view = ViewRequest3D {
            layer: LAYER,
            extent,
            camera: Some(self.eye.camera()),
            settings,
            debug: self.debug,
            outline: Some(OUTLINE),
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

    fn slide(&mut self, which: usize, x: f32, area: Rect) {
        let track = track(area, which);
        self.detail.0[which] = ((x - track.x) / track.width).clamp(0.0, 1.0);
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
        for (name, chip, on, hint) in [
            (light, Chip::Light, view.scene.light() != Light::Scene, "The scene's own light, a day or an evening to work in"),
            ("Clusters", Chip::Clusters, view.debug == DebugView::Clusters, "A colour for each cluster of triangles"),
            ("Wireframe", Chip::Wire, view.debug == DebugView::Triangles, "The edges of the triangles that are drawn"),
            ("Counts", Chip::Counts, view.counts, "What the renderer draws"),
            ("Detail", Chip::Detail, view.sliders, "How fine the picture is, for this view only"),
        ] {
            let width = ctx.font.measure(name, 13.0).x + 33.0;
            let rect = Rect::new(x, area.y + 8.0, width, 23.0);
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
        let turn = |now: DebugView, to| if now == to { DebugView::Lit } else { to };
        match chip {
            Chip::Light => view.scene.set_light(match view.scene.light() {
                Light::Scene => Light::Day,
                Light::Day => Light::Evening,
                Light::Evening => Light::Scene,
            }),
            Chip::Clusters => view.debug = turn(view.debug, DebugView::Clusters),
            Chip::Wire => view.debug = turn(view.debug, DebugView::Triangles),
            Chip::Counts => view.counts = !view.counts,
            Chip::Detail => view.sliders = !view.sliders,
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
        view.draw(document, self.selected(), area, frame);
    }

    pub(super) fn tick_3d(&mut self, ctx: &mut EventCtx, dt: f32) {
        let Some(view) = self.view3d.get_mut() else { return };
        let problems = std::mem::take(&mut view.scene.problems);
        if view.step(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        let picked = view.picked();
        if view.pick.is_some() {
            // The answer comes a few frames after the question.
            ctx.redraw();
        }
        if let Some(found) = picked {
            self.select(found);
            if let Some(id) = found {
                self.reveal(id);
            }
            ctx.redraw();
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
                let (bare, hit) = (bare(self, p.position), self.hit(p.position));
                let hand = self.space || tool == super::Tool::Hand;
                let Some(view) = self.view3d.get_mut() else { return false };
                let hold = match p.button {
                    _ if view.hold.is_some() => return true,
                    MouseButton::Left if let (false, Some(Hit::View3D(Chip::Slide(which)))) = (open, &hit) => {
                        view.slide(*which, p.position.x, area);
                        Hold::Slide(*which)
                    }
                    _ if !bare => return false,
                    MouseButton::Right => Hold::Look,
                    MouseButton::Middle => Hold::Pan,
                    MouseButton::Left if event.modifiers.alt => Hold::Orbit(view.pivot(selected)),
                    MouseButton::Left if hand => Hold::Pan,
                    MouseButton::Left => {
                        let share = (p.position - area.min()) / area.size();
                        let [x, y] = view.extent;
                        let pixel = [(share.x * x as f32) as u32, (share.y * y as f32) as u32];
                        view.pick = Some(view.extractor.pick(0, pixel));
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

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_input::Modifiers;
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
    fn the_sliders_start_at_the_engines_own_settings() {
        let mut settings = Settings3D::default();
        Detail::default().apply(&mut settings);
        let own = Settings3D::default();
        assert!((settings.threshold_px - own.threshold_px).abs() < 1e-3);
        assert!(settings.triangle_budget.abs_diff(own.triangle_budget) < 10);
        assert!((settings.detail_distance - own.detail_distance).abs() < 0.1);
    }
}
