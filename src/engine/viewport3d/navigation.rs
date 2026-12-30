//! Preview the navigation surface and test a route without running the scene.

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use glam::{Vec2, Vec3};
use horizon::components3d::NavMesh3D;
use horizon::render3d::{PickAnswer, PickTicket};
use horizon::scene::EntityId;
use horizon::walk::Tile;
use horizon_agent::Cancel;
use horizon_core::Rect;
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Plate, PlateCorner, SceneSurface, Shape};

use super::super::document::Document;
use super::super::EngineWorkspaceView;
use super::super::library3d::Library3D;
use super::measure::{Measurer, OnFoot};
use super::{OverScene, Viewport3D};

const MOST_DRAWN: usize = 4_000;
const LIFT: Vec3 = Vec3::new(0.0, 0.03, 0.0);

type Request = (u64, Option<EntityId>);

struct Preview {
    ground: OnFoot,
    triangles: Arc<[[Vec3; 3]]>,
    tiles: usize,
    name: String,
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
    stop: Cancel,
    reply: Sender<Result<Preview, String>>,
}

impl Bake {
    fn run(self, library: Rc<Library3D>) {
        let Self { path, text, config, name, stop, reply } = self;
        let build = || {
            let document = Document::parse(path, text)?;
            let goes_on = || !stop.is_stopped();
            let measured = Measurer::new(library, &document, &goes_on);
            let ground = measured.navigation(config.as_ref(), &goes_on)?;
            let mut triangles = Vec::new();
            let mut tiles = BTreeSet::<Tile>::new();
            ground.surface(|tile, triangle| {
                tiles.insert(tile);
                triangles.push(triangle.map(|at| at + LIFT));
            });
            if triangles.is_empty() {
                return Err("The selected agent has no walkable surface here.".to_owned());
            }
            Ok(Preview { ground, triangles: triangles.into(), tiles: tiles.len(), name })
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
        let job = Bake { path, text, config, name, stop: stop.clone(), reply };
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
            over.surface = Some(SceneSurface { triangles: Arc::clone(&preview.triangles), ink: theme.info(), limit: MOST_DRAWN });
            plate = plate.line(format!("Navigation mesh · {} triangles in {} tiles", preview.triangles.len(), preview.tiles));
            if preview.triangles.len() > MOST_DRAWN {
                plate = plate.line(format!("Preview shows up to {MOST_DRAWN} visible triangles"));
            }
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
                    let places: Vec<_> = route.iter().map(|at| *at + LIFT).collect();
                    over.shapes.push(Shape::new(Form::Line { places, is_closed: false }).lined(3.0, ink));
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
    pub(super) fn navigation_agent(&self, selected: Option<usize>) -> Option<EntityId> {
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

impl EngineWorkspaceView {
    pub(super) fn inspect_navigation_agent(&mut self) {
        if self.running {
            return;
        }
        let selected = self.selected();
        let Some(view) = self.view3d.get_mut().as_ref() else { return };
        let Some(id) = view.navigation_agent(selected).and_then(|id| view.scene.index_of(id)) else { return };
        self.select(Some(id));
        self.environment.is_in_front = false;
        let also = self.also();
        if let Some(document) = &self.document
            && let Some(component) = document.entities.get(id).and_then(|entity| entity.components.iter().position(|component| component.kind == "NavMesh3D"))
        {
            self.inspector.show_component(document, id, &also, component, self.project.as_deref());
        }
    }
}
