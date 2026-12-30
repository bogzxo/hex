//! Preview the navigation surface and test a route without running the scene.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use glam::{Vec2, Vec3};
use horizon::components3d::NavMesh3D;
use horizon::render3d::{DebugDraw3D, DebugDrawing3D, DebugGeometry3D, DebugOcclusion3D, DebugVertex3D, PickAnswer, PickTicket, PreparedDebugGeometry3D};
use horizon::scene::{EntityId, World};
use horizon::walk::Tile;
use horizon_agent::Cancel;
use horizon_core::{Color, Rect};
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Plate, PlateCorner, Shape};

use super::super::document::Document;
use super::super::library3d::Library3D;
use super::measure::{Measurer, OnFoot};
use super::{OverScene, Viewport3D, tool_lines};

const LIFT: Vec3 = Vec3::new(0.0, 0.03, 0.0);
/// A 25,429-triangle preview is sent to the renderer across seven frames.
const TRIANGLES_PER_UPLOAD: usize = 4096;

fn preview_ink(ink: Color) -> (Color, Color) {
    (ink.with_alpha(ink.a * 0.24), ink.lerp(Color { a: ink.a, ..Color::WHITE }, 0.24))
}

type Request = (u64, Option<EntityId>);

struct Preview {
    ground: OnFoot,
    geometry: VecDeque<PreparedDebugGeometry3D>,
    shown: bool,
    triangles: usize,
    tiles: usize,
    name: String,
}

struct Drawing {
    handles: Vec<DebugDrawing3D>,
}

struct Working {
    request: Request,
    stop: Cancel,
    answer: Receiver<Result<Preview, String>>,
}

struct Bake {
    path: PathBuf,
    text: String,
    config: Option<(NavMesh3D, Vec3)>,
    name: String,
    ink: Color,
    stop: Cancel,
    reply: Sender<Result<Preview, String>>,
}

impl Bake {
    fn run(self, library: Rc<Library3D>) {
        let Self { path, text, config, name, ink, stop, reply } = self;
        let build = || {
            let document = Document::parse(path, text)?;
            let goes_on = || !stop.is_stopped();
            let measured = Measurer::new(library, &document, &goes_on);
            let ground = measured.navigation(config.as_ref(), &goes_on)?;
            let mut geometry = DebugGeometry3D::default();
            let mut chunks = VecDeque::new();
            let mut triangles = 0;
            let mut edges = HashSet::new();
            let mut tiles = BTreeSet::<Tile>::new();
            let (fill, edge) = preview_ink(ink);
            ground.surface(|tile, triangle| {
                if !goes_on() {
                    return;
                }
                tiles.insert(tile);
                triangles += 1;
                let points = triangle.map(|at| at + LIFT);
                geometry.triangle(points.map(|position| DebugVertex3D { position, color: fill }));
                for [a, b] in [[points[0], points[1]], [points[1], points[2]], [points[2], points[0]]] {
                    let mut key = [a, b].map(|point| point.to_array().map(f32::to_bits));
                    key.sort_unstable();
                    if edges.insert(key) {
                        geometry.line([a, b].map(|position| DebugVertex3D { position, color: edge }));
                    }
                }
                if triangles % TRIANGLES_PER_UPLOAD == 0 {
                    chunks.push_back(std::mem::take(&mut geometry).prepare(DebugOcclusion3D::Hidden));
                }
            });
            if !goes_on() {
                return Err("The navigation preview was cancelled.".to_owned());
            }
            if triangles == 0 {
                return Err("The selected agent has no walkable surface here.".to_owned());
            }
            if !geometry.is_empty() {
                chunks.push_back(geometry.prepare(DebugOcclusion3D::Hidden));
            }
            Ok(Preview { ground, geometry: chunks, shown: false, triangles, tiles: tiles.len(), name })
        };
        let _ = reply.send(build());
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) shows: bool,
    pub(super) tests_path: bool,
    wanted: Option<Request>,
    baker: Option<Sender<Bake>>,
    working: Option<Working>,
    preview: Option<Preview>,
    error: Option<String>,
    waiting: VecDeque<PickTicket>,
    points: Vec<Vec3>,
    route: Option<(Vec<Vec3>, bool)>,
    ink: Option<Color>,
}

impl Navigation {
    fn begin(&mut self, request: Request, root: PathBuf, path: PathBuf, text: String, config: Option<(NavMesh3D, Vec3)>, name: String) -> Result<(), String> {
        if self.baker.is_none() {
            let (baker, jobs) = channel::<Bake>();
            std::thread::Builder::new().name("hex-navigation".into()).spawn(move || {
                let library = Library3D::new(&root);
                for job in jobs {
                    job.run(Rc::clone(&library));
                }
            }).map_err(|why| why.to_string())?;
            self.baker = Some(baker);
        }
        let stop = Cancel::default();
        let (reply, answer) = channel();
        let ink = self.ink.unwrap_or_else(|| Theme::default().info());
        let job = Bake { path, text, config, name, ink, stop: stop.clone(), reply };
        self.baker.as_ref().ok_or("The navigation worker couldn't start.")?.send(job)
            .map_err(|_| "The navigation worker ended.".to_owned())?;
        self.working = Some(Working { request, stop, answer });
        Ok(())
    }

    pub(super) fn toggle(&mut self) {
        if self.shows {
            *self = Self::default();
        } else {
            self.shows = true;
        }
    }

    pub(super) fn set_ink(&mut self, ink: Color) {
        if self.ink.replace(ink).is_some_and(|before| before != ink) {
            self.invalidate();
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.wanted = None;
        self.preview = None;
        self.error = None;
        self.working = None;
        self.clear_path();
    }

    pub(super) fn models_changed(&mut self) {
        self.invalidate();
        self.baker = None;
    }

    /// Transfers one chunk this frame. Returns true while more of the preview needs a frame.
    pub(super) fn present(&mut self, world: &mut World, edit: bool) -> bool {
        if !edit && self.preview.is_some() {
            self.invalidate();
        }
        if self.preview.as_ref().is_none_or(|preview| !preview.shown)
            && let Some(drawing) = world.resources.remove::<Drawing>()
        {
            let draws = world.resources.get_or_default::<DebugDraw3D>();
            for handle in drawing.handles {
                draws.remove(handle);
            }
        }
        let Some(preview) = &mut self.preview else { return false };
        if let Some(geometry) = preview.geometry.pop_front() {
            preview.shown = true;
            let handle = world.resources.get_or_default::<DebugDraw3D>().keep_prepared(geometry);
            if let Some(drawing) = world.resources.get_mut::<Drawing>() {
                drawing.handles.push(handle);
            } else {
                world.resources.insert(Drawing { handles: vec![handle] });
            }
        }
        !preview.geometry.is_empty()
    }

    pub(super) fn clear_path(&mut self) -> bool {
        let had_path = !self.points.is_empty() || !self.waiting.is_empty();
        self.waiting.clear();
        self.points.clear();
        self.route = None;
        had_path
    }

    pub(super) fn draw(&self, over: &mut OverScene, theme: &Theme) {
        if !self.shows {
            return;
        }
        let mut plate = Plate::new(PlateCorner::BottomLeft);
        if let Some(preview) = &self.preview {
            if !preview.geometry.is_empty() {
                plate = plate.line("Showing navigation mesh…");
            }
            plate = plate.line(format!("Navigation mesh · {} triangles in {} tiles", preview.triangles, preview.tiles));
            plate = plate.line(format!("{} · {}", preview.name, preview.ground.says()));
        } else {
            plate = plate.line(self.error.as_deref().unwrap_or("Building navigation mesh…"));
        }
        if self.tests_path {
            let ink = theme.warning();
            for at in &self.points {
                over.shapes.push(Shape::new(Form::Dot { at: *at + LIFT, size: 5.0 }).filled(ink));
            }
            let how = match self.route.as_ref() {
                Some((route, complete)) => {
                    if !complete && let Some(end) = route.last() {
                        over.shapes.push(Shape::new(Form::Dot { at: *end + LIFT, size: 6.0 }).filled(ink));
                    }
                    if *complete { "Route found" } else { "The route ends short of the goal" }
                }
                None if self.points.len() > 1 && self.preview.is_some() => "Choose points on the navigation mesh",
                None => "Click a start and a destination. Escape clears the route.",
            };
            plate = plate.line(how);
        }
        over.plates.push(plate);
    }

    pub(super) fn lines(&self, drawing: &mut DebugGeometry3D, color: Color) {
        if self.shows && self.tests_path && let Some((route, _)) = &self.route {
            tool_lines::path(drawing, route.iter().map(|at| *at + LIFT), 3.0, color);
        }
    }

    fn poll(&mut self) {
        let Some(working) = self.working.as_ref() else { return };
        let answer = match working.answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Navigation preview ended before it was ready.".to_owned()),
        };
        if self.wanted == Some(working.request) {
            match answer {
                Ok(preview) => self.preview = Some(preview),
                Err(why) => self.error = Some(why),
            }
        }
        self.working = None;
    }

    fn find_path(&mut self) {
        self.route = match (&self.preview, self.points.as_slice()) {
            (Some(preview), [from, to]) => preview.ground.route(*from, *to),
            _ => None,
        };
    }
}

impl Viewport3D {
    pub(in crate::engine) fn pause_navigation(&mut self) {
        self.navigation.invalidate();
    }

    fn navigation_agent(&self, selected: Option<usize>) -> Option<EntityId> {
        let world = &self.scene.world;
        let selected = selected.and_then(|index| self.scene.id_of(index))
            .filter(|id| world.get::<NavMesh3D>(*id).is_some() && world.hierarchy_enabled(*id));
        selected.or_else(|| world.query::<NavMesh3D>().find(|(id, _)| world.hierarchy_enabled(*id)).map(|(id, _)| id))
    }

    pub(super) fn ask_route(&mut self, at: Vec2, area: Rect) -> bool {
        if !self.navigation.shows || !self.navigation.tests_path {
            return false;
        }
        self.navigation.waiting.push_back(self.stage.pick(at, area));
        true
    }

    pub(super) fn follow_navigation(&mut self, document: &Document, selected: Option<usize>) -> Option<bool> {
        if !self.navigation.shows || self.drags() || self.path != document.path || !self.scene.is_up_to_date(document) {
            return None;
        }
        let world = &self.scene.world;
        let area = self.navigation_agent(selected);
        let request = (document.state(), area);
        let nav = &mut self.navigation;
        let before = (nav.preview.is_some(), nav.error.is_some());
        if nav.wanted != Some(request) {
            nav.wanted = Some(request);
            nav.preview = None;
            nav.error = None;
            nav.route = None;
            if let Some(work) = &nav.working {
                work.stop.stop();
            }
        }
        nav.poll();
        if nav.working.is_none() && nav.preview.is_none() && nav.error.is_none() {
            let config = area.and_then(|id| {
                Some((world.get::<NavMesh3D>(id)?.clone(), Vec3::from(world.world_matrix(id)?.translation)))
            });
            let name = area.and_then(|id| world.entity(id)).map_or("Default agent".to_owned(), |node| node.name.clone());
            let (root, path, text) = (self.library.root.clone(), document.path.clone(), document.source.clone());
            if let Err(why) = nav.begin(request, root, path, text, config, name) {
                nav.error = Some(why);
            }
        }
        let mut changed = before != (nav.preview.is_some(), nav.error.is_some());
        while let Some(&ticket) = nav.waiting.front() {
            let hit = match self.stage.extractor.picked(ticket) {
                PickAnswer::Pending => break,
                PickAnswer::Hit(hit) => Some(hit.position),
                PickAnswer::Nothing => None,
            };
            nav.waiting.pop_front();
            if let Some(point) = hit.filter(|point| point.is_finite()) {
                if nav.points.len() == 2 {
                    nav.points.clear();
                }
                nav.points.push(point);
                changed = true;
            }
        }
        if changed {
            nav.find_path();
        }
        (changed || nav.working.is_some() || !nav.waiting.is_empty()).then_some(changed)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::engine::script_saved_tests::Shown;
    use crate::engine::viewport3d::Chip;

    fn displayed(shown: &Shown) -> Option<DebugDrawing3D> {
        let viewport = shown.view().view3d.borrow();
        let world = &viewport.as_ref().unwrap().scene.world;
        let drawings = world.resources.get::<DebugDraw3D>();
        let handle = world.resources.get::<Drawing>();
        match handle {
            Some(handle) => {
                assert!(drawings.is_some_and(|drawings| !drawings.is_empty()));
                handle.handles.first().copied()
            }
            None => {
                assert!(drawings.is_none_or(DebugDraw3D::is_empty), "an old navigation drawing was left behind");
                None
            }
        }
    }

    fn until_displayed(shown: &mut Shown, previous: Option<DebugDrawing3D>) -> DebugDrawing3D {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            shown.look();
            if let Some(handle) = displayed(shown).filter(|handle| Some(*handle) != previous) {
                return handle;
            }
            assert!(Instant::now() < deadline, "the navigation mesh did not reach the rendering world");
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn navigation_edges_stand_out_from_a_translucent_fill() {
        let ink = Theme::default().info();
        let (fill, edge) = preview_ink(ink);
        assert!(fill.a < 0.3, "the original surface stays visible");
        let dark = Color::rgb8(28, 36, 46).lerp(fill, fill.a);
        assert_eq!(edge.a, ink.a, "the theme decides the edge opacity");
        assert!(edge.luminance() > dark.luminance() * 3.0, "the edges still stand out on dark ground");
    }

    #[test]
    fn only_one_navigation_chunk_is_transferred_per_frame() {
        let source = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (18, 1, 18) },\n}\n";
        let mut shown = Shown::new(source);
        shown.look();
        shown.view_mut().view3d.get_mut().as_mut().unwrap().navigation.toggle();
        until_displayed(&mut shown, None);
        let view = shown.view_mut().view3d.get_mut().as_mut().unwrap();
        let preview = view.navigation.preview.as_mut().unwrap();
        let mut mesh = DebugGeometry3D::default();
        mesh.line([Vec3::ZERO, Vec3::X].map(|position| DebugVertex3D { position, color: Color::WHITE }));
        let chunk = mesh.prepare(DebugOcclusion3D::Hidden);
        preview.geometry.extend([chunk.clone(), chunk]);
        let count = |world: &World| world.resources.get::<Drawing>().unwrap().handles.len();
        assert_eq!(count(&view.scene.world), 1);
        assert!(view.navigation.present(&mut view.scene.world, true));
        assert_eq!(count(&view.scene.world), 2);
        assert!(!view.navigation.present(&mut view.scene.world, true));
        assert_eq!(count(&view.scene.world), 3);
        view.navigation.toggle();
        assert!(!view.navigation.present(&mut view.scene.world, true));
        assert!(view.scene.world.resources.get::<DebugDraw3D>().unwrap().is_empty());
    }

    #[test]
    fn the_navigation_drawing_follows_the_editor_scene() {
        let source = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (18, 1, 18) },\n}\n";
        let mut shown = Shown::new(source);
        shown.look();
        shown.view_mut().press_3d(Chip::Navigation);
        let first = until_displayed(&mut shown, None);

        shown.view_mut().document.as_mut().unwrap().write_field(0, Some(0), "size", "(24, 1, 24)".into()).unwrap();
        let second = until_displayed(&mut shown, Some(first));
        shown.view_mut().press_3d(Chip::Navigation);
        shown.look();
        assert_eq!(displayed(&shown), None);

        shown.view_mut().press_3d(Chip::Navigation);
        let third = until_displayed(&mut shown, Some(second));
        shown.view_mut().set_runtime(true, false);
        shown.look();
        assert_eq!(displayed(&shown), None);
        shown.view_mut().set_runtime(false, false);

        let fourth = until_displayed(&mut shown, Some(third));
        shown.view_mut().scene_files_changed_3d(&[PathBuf::from("Floor.prefab.hor")], false);
        shown.look();
        assert_eq!(displayed(&shown), None);
        until_displayed(&mut shown, Some(fourth));
    }
}
