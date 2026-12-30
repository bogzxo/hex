//! Preview the navigation surface and test a route without running the scene.

use std::collections::{BTreeSet, VecDeque};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Vec2, Vec3};
use horizon::components3d::NavMesh3D;
use horizon::render3d::{PickAnswer, PickTicket};
use horizon::scene::EntityId;
use horizon::scene_view::CameraSight;
use horizon::walk::Tile;
use horizon_agent::Cancel;
use horizon_core::{Color, Rect};
use horizon_ui::overlay::{Form, Plate, PlateCorner, Shape};

use super::super::document::Document;
use super::super::library3d::Library3D;
use super::measure::{Measurer, OnFoot};
use super::{OverScene, Viewport3D};

const FILL: Color = Color::rgba8(66, 163, 255, 85);
const EDGE: Color = Color::rgba8(80, 170, 255, 193);
const DARK: Color = Color::rgba8(18, 32, 57, 170);
const PATH: Color = Color::rgb8(255, 208, 101);
const MOST_DRAWN: usize = 16_000;
const LIFT: Vec3 = Vec3::new(0.0, 0.03, 0.0);

type Request = (u64, Option<EntityId>);

struct Preview {
    ground: OnFoot,
    triangles: Vec<[Vec3; 3]>,
    tiles: usize,
    name: String,
}

struct Working {
    request: Request,
    stop: Cancel,
    answer: Receiver<Result<Preview, String>>,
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
    working: Option<Working>,
    preview: Option<Preview>,
    error: Option<String>,
    waiting: VecDeque<PickTicket>,
    points: Vec<Vec3>,
    route: Option<(Vec<Vec3>, bool)>,
}

impl Navigation {
    pub(super) fn toggle(&mut self) {
        if self.shows {
            *self = Self::default();
        } else {
            self.shows = true;
        }
    }

    pub(super) fn clear_path(&mut self) {
        self.waiting.clear();
        self.points.clear();
        self.route = None;
    }

    pub(super) fn draw(&self, over: &mut OverScene, sight: &CameraSight) {
        if !self.shows {
            return;
        }
        let mut plate = Plate::new(PlateCorner::BottomLeft);
        if let Some(preview) = &self.preview {
            let room = sight.area();
            let visible = preview.triangles.iter().filter(|triangle| {
                let [min, max] = [Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)];
                let (min, max) = triangle.iter().filter_map(|at| sight.on_screen(*at))
                    .fold((min, max), |(min, max), at| (min.min(at), max.max(at)));
                min.cmple(room.max()).all() && max.cmpge(room.min()).all()
            });
            for triangle in visible.take(MOST_DRAWN) {
                over.shapes.push(Shape::new(Form::Area(triangle.to_vec())).filled(FILL).lined(1.8, DARK));
                over.shapes.push(Shape::new(Form::Line { places: triangle.to_vec(), is_closed: true }).lined(0.8, EDGE));
            }
            plate = plate.line(format!("Navigation mesh · {} triangles in {} tiles", preview.triangles.len(), preview.tiles));
            plate = plate.line(format!("{} · {}", preview.name, preview.ground.says()));
        } else {
            plate = plate.line(self.error.as_deref().unwrap_or("Building navigation mesh…"));
        }
        if self.tests_path {
            for at in &self.points {
                over.shapes.push(Shape::new(Form::Dot { at: *at + LIFT, size: 5.0 }).filled(PATH));
            }
            let how = match self.route.as_ref() {
                Some((route, complete)) => {
                    let places: Vec<_> = route.iter().map(|at| *at + LIFT).collect();
                    over.shapes.push(Shape::new(Form::Line { places, is_closed: false }).lined(3.0, PATH));
                    if !complete && let Some(end) = route.last() {
                        over.shapes.push(Shape::new(Form::Dot { at: *end + LIFT, size: 6.0 }).filled(PATH));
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
        let own = selected.and_then(|index| self.scene.id_of(index))
            .filter(|id| world.get::<NavMesh3D>(*id).is_some() && world.hierarchy_enabled(*id));
        let area = own.or_else(|| world.query::<NavMesh3D>().find(|(id, _)| world.hierarchy_enabled(*id)).map(|(id, _)| id));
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
            let stop = Cancel::default();
            let cancel = stop.clone();
            let (reply, answer) = channel();
            let started = std::thread::Builder::new().name("hex-navigation".into()).spawn(move || {
                let build = || {
                    let document = Document::parse(path, text)?;
                    let goes_on = || !cancel.is_stopped();
                    let measured = Measurer::new(Library3D::new(&root), &document, &goes_on);
                    let ground = measured.navigation(config.as_ref(), &goes_on).ok_or_else(|| {
                        "No navigation mesh here. Add a NavMesh3D around a walkable part of the scene.".to_owned()
                    })?;
                    let mut triangles = Vec::new();
                    let mut tiles = BTreeSet::<Tile>::new();
                    ground.surface(|tile, triangle| {
                        tiles.insert(tile);
                        triangles.push(triangle.map(|at| at + LIFT));
                    });
                    if triangles.is_empty() {
                        return Err("The selected agent has no walkable surface here.".to_owned());
                    }
                    Ok(Preview { ground, triangles, tiles: tiles.len(), name })
                };
                let _ = reply.send(build());
            });
            if let Err(why) = started {
                nav.error = Some(why.to_string());
            } else {
                nav.working = Some(Working { request, stop, answer });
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
