//! The Material Editor: a material file in the place of the scene, on a shape under a light, with its variants, its wear and its values.
//! It has the bars and panels of the Character Editor, and the same [`Bench`] as the page Outfit there.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;
use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};
use horizon::Frame;
use horizon::assets3d::AssetPath;
use horizon::components3d::{BlockKind3D, DirectionalLight3D, Environment3D, GarmentFile, Material3D, Mesh3D, PrototypeBlock3D};
use horizon::graphics::Card;
use horizon::scene::{ComponentId, EntityId, Spatial, Transform3D, World};
use horizon::scene_view::{LOADING, SceneView, Steering, ViewCamera};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Key, Modifiers};
use horizon_ui::lists::{Landing, Taken};
use horizon_ui::look::parts::empty_view;
use horizon_ui::pane::{Pane, Panes};
use horizon_ui::view::{Parts, Said};
use horizon_ui::{Action, Cursor, EventCtx, Paint};

use super::super::EngineWorkspaceView;
use super::super::file_editor::{ProjectSave, FileEditor, TextSaveResult, TextSaves};
use super::super::library3d::Library3D;
use super::super::material3d::file::{ENDING, Texts, name_of};
use super::super::material3d::shots::Shots;
use super::super::material3d::{Bench, Done, PreviewOn, User};
use super::super::project_names::{Index, Looks, MaterialScenes};
use super::super::thumbs::kept;
use super::desk::{BarNow, Desk, MotionNow, Room, ViewNow, Want, is_plain};
use super::motion::{HEAVY_RAIN, Motion, RAINS};
use super::outfit::{GARMENTS, spoken};
use super::page::{PageModel, Paged, Side};
use super::panel::{Layout, Needs, layout, paint_lines};
use crate::words::counted;

const MOST_STEPS: usize = 200;
/// The size of what has the material on it, in metres.
const PREVIEW_DIAMETER: f32 = 0.5;
const FIELD: f32 = 32.0;
/// How much of the viewport's height it fills.
const FILLS: f32 = 0.72;
/// From where one looks at it: half aside and a little from above.
const ANGLES: Vec2 = Vec2::new(0.45, -0.18);
/// Seconds of a round.
const ROUND: f32 = 12.0;

/// What a step changes, and which material was in front then.
#[derive(Clone, Default)]
struct State {
    texts: Texts,
    chosen: Option<AssetPath>,
}

struct MaterialPage {
    root: PathBuf,
    bench: Bench,
    now: Texts,
    back: Vec<State>,
    forth: Vec<State>,
    about: Option<(AssetPath, String)>,
    looks: Option<Looks>,
    garments: BTreeMap<AssetPath, GarmentFile>,
    scenes: MaterialScenes,
    shots: Rc<Shots>,
    writes: TextSaves,
    shows_saved: bool,
    said: Option<(String, bool)>,
    /// The file that it was opened for, until the files of the project are known.
    opens: Option<AssetPath>,
    open_source: Option<PathBuf>,
    preview_garment: Option<AssetPath>,
    revision: u64,
}

impl MaterialPage {
    fn new(root: PathBuf, material: AssetPath) -> Self {
        let shots = Rc::new(Shots::new(root.clone(), kept()));
        Self {
            bench: Bench::new(root.clone(), shots.clone()),
            root,
            now: Texts::new(),
            back: vec![],
            forth: vec![],
            about: None,
            looks: None,
            garments: BTreeMap::new(),
            scenes: MaterialScenes::default(),
            shots,
            writes: TextSaves::default(),
            shows_saved: false,
            said: None,
            opens: Some(material),
            open_source: None,
            preview_garment: None,
            revision: 0,
        }
    }

    fn changed(&mut self) {
        (self.shows_saved, self.said) = (false, None);
        self.revision += 1;
    }

    fn state(&self) -> State {
        State { texts: self.now.clone(), chosen: self.bench.chosen().cloned() }
    }

    fn keep(&mut self, before: State, about: Option<(AssetPath, String)>) {
        if about.is_none() || self.about != about {
            self.back.push(before);
            if self.back.len() > MOST_STEPS {
                self.back.remove(0);
            }
        }
        self.forth.clear();
        self.about = about;
    }

    fn done(&mut self, before: State, done: Done) {
        match done {
            Done::Changed(word) if before.texts != self.now => {
                let about = word.and_then(|word| Some((self.bench.chosen()?.clone(), word)));
                self.keep(before, about);
            }
            Done::Made(_) => self.keep(before, None),
            // The next change is a step of its own.
            Done::Changed(_) | Done::Looked => self.about = None,
            Done::Shows(user, Taken::Twice | Taken::Entered) => {
                let users = self.users();
                self.open_source = if let Some((path, _)) = users.get(user) {
                    Some(self.root.join(path.as_str()))
                } else {
                    self.scene_users().get(user.saturating_sub(users.len())).cloned()
                };
                return;
            }
            Done::Shows(user, Taken::Pressed) => {
                let Some((garment, _)) = self.users().get(user).copied() else { return };
                self.preview_garment = Some(garment.clone());
                self.bench.set_preview_on(PreviewOn::Garment);
            }
            Done::Shows(_, _) => return,
            Done::OpenSource(path) => {
                self.open_source = Some(self.root.join(path.as_str()));
                return;
            }
        }
        self.changed();
    }

    fn users(&self) -> Vec<(&AssetPath, &GarmentFile)> {
        let of = self.bench.chosen();
        self.garments.iter().filter(|(_, file)| of == Some(&file.fabric)).collect()
    }

    fn garment(&self) -> Option<&GarmentFile> {
        self.preview_garment.as_ref().and_then(|path| self.garments.get(path))
            .or_else(|| self.garments.values().find(|file| self.bench.chosen() == Some(&file.fabric)))
            .or_else(|| self.garments.values().next())
    }

    fn scene_users(&self) -> &[PathBuf] {
        self.bench.chosen().and_then(|material| self.scenes.get(material)).map_or(&[], Vec::as_slice)
    }

    fn material_in(&self, file: &Path) -> Result<AssetPath, String> {
        self.bench.material_in(&self.now, file).ok_or_else(|| format!("{} is no material of this project", file.display()))
    }
}

impl PageModel for MaterialPage {
    fn build(&self, side: Side, parts: &mut Parts<'_>) {
        match side {
            Side::Left => {
                let user = |(path, file): (&AssetPath, &GarmentFile)| User {
                    name: spoken(path),
                    says: file.slot.name().to_owned(),
                    shot: self.shots.garment(path, file, self.bench.materials(false)).shot,
                    is_scene: false,
                };
                let users: Vec<_> = self.users().into_iter().map(user).chain(self.scene_users().iter().map(|path| User::scene(path))).collect();
                let uses = |material: &AssetPath| self.garments.values().filter(|file| file.fabric == *material).count()
                    + self.scenes.get(material).map_or(0, Vec::len);
                self.bench.build_family(&self.now, &users, uses, parts);
            }
            Side::Cards => {
                self.bench.build_samples(parts);
                self.bench.build_wear(parts);
            }
            Side::Right => self.bench.build_values(&self.now, parts),
        }
    }

    fn heard(&mut self, _: Side, part: &'static str, said: Said) {
        let before = self.state();
        let done = self.bench.heard(&mut self.now, part, said);
        self.done(before, done);
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        self.bench.tip(&self.now, list, line, "Double-click to open the garment as text")
    }

    fn has_cards(&self) -> bool {
        true
    }

    fn carries(&self, list: &'static str, line: usize) -> Option<String> {
        self.bench.carries(list, line)
    }

    fn lands(&self, list: &'static str, over: Option<(usize, f32)>) -> Option<Landing> {
        self.bench.lands(list, over)
    }

    fn compares(&self) -> Option<bool> {
        self.preview_problem().is_none().then_some(self.shows_saved)
    }

    fn compare(&mut self, shows_saved: bool) {
        if std::mem::replace(&mut self.shows_saved, shows_saved) != shows_saved {
            self.revision += 1;
        }
    }

    fn preview_problem(&self) -> Option<&'static str> {
        self.bench.preview_problem()
    }

    fn preview_on(&self) -> Option<(PreviewOn, bool)> {
        Some(self.bench.preview_on(!self.garments.is_empty()))
    }

    fn set_preview_on(&mut self, on: PreviewOn) {
        self.bench.set_preview_on(on);
        self.revision += 1;
    }

    fn preview_asset(&self) -> Option<AssetPath> {
        let (on, _) = self.preview_on()?;
        if on == PreviewOn::Garment { Some(self.garment()?.model.clone()) } else { None }
    }

    fn take_preview_rain(&mut self) -> Option<bool> {
        self.bench.take_preview_rain()
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn learn(&mut self, names: &Index) {
        if !Arc::ptr_eq(&self.scenes, &names.material_scenes) {
            self.scenes = names.material_scenes.clone();
            self.revision += 1;
        }
        if self.writes.is_pending() || self.looks.as_ref().is_some_and(|known| known.is(&names.looks)) {
            return;
        }
        let texts = names.looks.texts();
        let garment = |(path, text): (&String, &String)| Some((AssetPath::new(path), GarmentFile::read(text).ok()?));
        self.garments = texts.iter().filter(|(path, _)| path.ends_with(GARMENTS)).filter_map(garment).collect();
        let materials: Texts = texts.iter().filter(|(path, _)| path.ends_with(ENDING)).map(|(path, text)| (AssetPath::new(path), Rc::from(&**text))).collect();
        self.looks = Some(names.looks.clone());
        self.revision += 1;
        if !self.bench.knows(&materials) {
            self.bench.learn(materials, &mut self.now);
            // The steps before know the old files.
            (self.back, self.forth, self.about) = (vec![], vec![], None);
        }
        if let Some(material) = self.opens.take_if(|material| self.now.contains_key(material)) {
            self.bench.choose(material);
        }
    }

    fn show(&mut self, world: &mut World, figure: EntityId, _: bool) {
        self.bench.sampled_materials(self.shows_saved).provide(world);
        let material = self.bench.sampled_material(self.shows_saved).unwrap_or_default();
        match world.get_mut::<Material3D>(figure) {
            Some(there) => *there = material,
            None => { world.add(figure, material); }
        }
    }

    fn status(&self) -> (String, bool) {
        if let Some(why) = self.bench.problem() {
            return (why.to_owned(), true);
        }
        if let Some(said) = &self.said {
            return said.clone();
        }
        let count = self.unsaved().len();
        (if count == 0 { "No changes".to_owned() } else { format!("{} changed", counted(count, "material")) }, false)
    }

    fn title(&self) -> String {
        self.bench.chosen().map_or(String::new(), |material| format!("{}{ENDING}", name_of(material)))
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        self.bench.unsaved(&self.now)
    }

    fn steps(&self) -> [bool; 2] {
        [!self.back.is_empty(), !self.forth.is_empty()]
    }

    fn history(&mut self, redo: bool) {
        let before = self.state();
        let (from, to) = if redo { (&mut self.forth, &mut self.back) } else { (&mut self.back, &mut self.forth) };
        let Some(state) = from.pop() else { return };
        to.push(before);
        self.now = state.texts;
        self.bench.read_again(&self.now);
        if let Some(chosen) = state.chosen {
            self.bench.choose(chosen);
        }
        self.about = None;
        self.changed();
        self.said = Some((if redo { "Redo" } else { "Undo" }.to_owned(), false));
    }

    fn take_source_request(&mut self) -> Option<PathBuf> {
        self.open_source.take()
    }

    fn save(&mut self) -> Result<(), String> {
        let writes = self.bench.save_plans(&self.now, |path| self.writes.writing(path));
        self.writes.writes(self.root.clone(), writes)?;
        self.about = None;
        Ok(())
    }

    fn saves_pending(&self) -> bool {
        self.writes.is_pending()
    }

    fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        let mut results = Vec::new();
        while let Some(answer) = self.writes.finish(until) {
            let is_copy = matches!(&answer, Ok(TextSaveResult::Copy { .. }));
            let complete = match &answer {
                Ok(TextSaveResult::Update(writes)) => writes.iter().all(|write| matches!(write.result, Ok(ProjectSave::Written))),
                _ => false,
            };
            let done = match answer {
                Ok(TextSaveResult::Update(writes)) => {
                    let done: Vec<_> = writes.into_iter().filter_map(|write| self.bench.finish_write(write).transpose()).collect();
                    let count = done.iter().filter(|result| result.is_ok()).count();
                    if count > 0 {
                        self.changed();
                        self.said = Some((format!("Saved {}", counted(count, "file")), false));
                    }
                    done
                }
                Ok(TextSaveResult::Copy { source, target, text, keep_source, result }) => {
                    let done = result.and_then(|()| {
                        if !keep_source && self.material_in(&source).ok().is_some_and(|material| &*self.now[&material] == text.as_str()) {
                            self.take_other(&source)?;
                        }
                        Ok(target)
                    });
                    vec![done]
                }
                Err(why) => vec![Err(why)],
            };
            let succeeded = complete && done.iter().all(Result::is_ok);
            results.extend(done);
            if !is_copy && !succeeded {
                self.writes.keep_copies();
            }
            if let Err(why) = self.writes.resume(self.root.clone(), |path| {
                self.bench.saved_bytes(path)
            }) {
                self.writes.discard_waiting();
                results.push(Err(why));
                break;
            }
        }
        results
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        self.bench.asks()
    }

    fn keep_mine(&mut self, file: &Path) -> Result<(), String> {
        let material = self.material_in(file)?;
        self.writes.writes(self.root.clone(), vec![self.bench.plan(&self.now, &material, true)])
    }

    fn take_other(&mut self, file: &Path) -> Result<(), String> {
        let material = self.material_in(file)?;
        self.keep(self.state(), None);
        self.changed();
        self.bench.take_other(&mut self.now, &material)
    }

    fn save_as(&mut self, file: &Path, target: &Path) -> Result<(), String> {
        let material = self.material_in(file)?;
        self.writes.copy(self.root.clone(), file.to_owned(), target.to_owned(), self.now[&material].to_string())
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        self.bench.files_changed(files);
        if Shots::affected_by(files) {
            self.shots.forget();
        }
        self.revision += 1;
    }

    fn poll(&mut self) -> bool {
        let (has_images, finds_images) = self.bench.poll();
        self.revision += u64::from(has_images) + u64::from(self.shots.poll());
        finds_images || self.shots.is_busy()
    }

    fn key(&mut self, key: Key, held: Modifiers) -> bool {
        if key != Key::Delete || held != Modifiers::default() {
            return false;
        }
        let before = self.state();
        let done = self.bench.remove_effect(&mut self.now);
        self.done(before, done);
        true
    }
}

pub(in super::super) struct MaterialTab {
    path: PathBuf,
    library: Rc<Library3D>,
    page: Paged,
    desk: Desk,
    keys: Panes,
    /// The light and the rain, of what a figure has there.
    motion: Motion,
    lit: Option<(super::motion::Light, usize)>,
    weather: Option<ComponentId>,
    stage: SceneView,
    world: World,
    shape: BlockKind3D,
    body: EntityId,
    garment: EntityId,
    garment_mesh: ComponentId,
    shown_garment: Option<AssetPath>,
    sun: EntityId,
    sky: EntityId,
    /// How far it has turned, in radians, while it does.
    turned: Option<f32>,
    /// The camera was put for the size of the viewport.
    is_set_up: bool,
    holds_compare: bool,
    area: Rect,
    window_in_front: bool,
}

/// The block that shows the material. A plane stands upright, as thin as a sheet.
pub(super) fn block(shape: BlockKind3D, diameter: f32) -> PrototypeBlock3D {
    let size = if shape == BlockKind3D::Box { Vec3::splat(diameter * 0.8) } else { Vec3::splat(diameter) };
    PrototypeBlock3D { shape, size, sides: 64, collision: false, ..PrototypeBlock3D::default() }
}

fn panes<'a>(desk: &'a mut Desk, page: &'a mut Paged) -> Vec<&'a mut Pane> {
    let ([bar, sides, looks, motion], [left, cards, right]) = (desk.panes(), page.panes());
    vec![bar, left, sides, looks, motion, cards, right]
}

impl MaterialTab {
    pub fn new(library: Rc<Library3D>, path: &Path) -> Result<Self, String> {
        let inside = path.strip_prefix(&library.root).map_err(|_| "the material is outside the project")?;
        let material = AssetPath::new(&inside.to_string_lossy().replace('\\', "/"));
        let mut world = World::new();
        let mut spawn = |name: &str, at: Vec3| {
            let entity = world.spawn(name);
            world.set_spatial(entity, Spatial::D3(Transform3D::at(at)));
            entity
        };
        let (sun, sky, body) = (spawn("Sun", Vec3::ZERO), spawn("Sky", Vec3::ZERO), spawn("Material", Vec3::ZERO));
        let garment = spawn("Garment", Vec3::ZERO);
        let floor = spawn("Floor", Vec3::NEG_Y * (PREVIEW_DIAMETER * 0.5 + 0.01));
        world.add(sun, DirectionalLight3D::default());
        world.add(sky, Environment3D::default());
        let shape = BlockKind3D::Sphere;
        world.add(body, block(shape, PREVIEW_DIAMETER));
        let garment_mesh = world.add(garment, Mesh3D::default()).expect("Garment preview entity exists");
        world.set_entity_enabled(garment, false);
        let size = Vec3::new(PREVIEW_DIAMETER * 8.0, 0.02, PREVIEW_DIAMETER * 8.0);
        world.add(floor, PrototypeBlock3D { size, material: "slate".into(), collision: false, ..PrototypeBlock3D::default() });
        let mut stage = SceneView::new(&library.meshes).with_steering(Steering::EXPLORE);
        stage.camera = eye(Vec2::ONE);
        Ok(Self {
            path: path.to_owned(),
            page: Paged::new(Rc::new(RefCell::new(MaterialPage::new(library.root.clone(), material)))),
            library,
            desk: Desk::default(),
            keys: Panes::new(),
            motion: Motion::default(),
            lit: None,
            weather: None,
            stage,
            world,
            shape,
            body,
            garment,
            garment_mesh,
            shown_garment: None,
            sun,
            sky,
            turned: None,
            is_set_up: false,
            holds_compare: false,
            area: Rect::default(),
            window_in_front: true,
        })
    }

    fn all_panes(&self) -> Vec<&Pane> {
        let ([bar, sides, looks, motion], [left, cards, right]) = (self.desk.all(), self.page.all());
        vec![bar, left, sides, looks, motion, cards, right]
    }

    fn room(area: Rect) -> Layout {
        layout(area, Needs::Cards)
    }

    fn compare(&mut self, shows_saved: bool) {
        self.holds_compare = false;
        self.page.page.borrow_mut().compare(shows_saved);
    }

    fn put(&mut self, shape: BlockKind3D) {
        self.shape = shape;
        if let Some(there) = self.world.get_mut::<PrototypeBlock3D>(self.body) {
            *there = block(shape, PREVIEW_DIAMETER);
        }
    }

    fn grant(&mut self, ctx: &mut EventCtx) {
        for want in self.desk.take() {
            ctx.redraw();
            match want {
                Want::Undo | Want::Redo => self.page.page.borrow_mut().history(want == Want::Redo),
                Want::Compare => {
                    let is_on = self.page.page.borrow().compares();
                    self.compare(is_on == Some(false));
                }
                Want::Save => ctx.emit(Action::Custom("engine:shortcut-save".into())),
                Want::Shape(shape) => self.put(shape),
                Want::PreviewOn(on) => self.page.page.borrow_mut().set_preview_on(on),
                Want::Turn => self.turned = if self.turned.is_some() { None } else { Some(0.0) },
                Want::View(view) => self.stage.debug = view,
                Want::Quality(quality) => self.stage.quality = quality,
                Want::Light(light) => self.motion.light = light,
                Want::Rain(at) => self.motion.rain = at,
                Want::Distance(away) => {
                    let middle = self.middle();
                    let eye = &mut self.stage.camera;
                    eye.position = middle - eye.ahead() * away;
                    self.stage.extractor.cut();
                }
                // Those of a figure have no button here.
                _ => {}
            }
        }
    }

    fn tell(&mut self) {
        let page = self.page.page.borrow();
        let bar = BarNow {
            is_alone: true,
            title: page.title(),
            steps: page.steps(),
            compares: page.compares(),
            is_changed: page.is_changed(),
            ..BarNow::default()
        };
        let preview = page.preview_on();
        drop(page);
        let shape = self.shown_garment.is_none().then_some(self.shape);
        let view = ViewNow { shape, preview, turns: self.turned.is_some(), view: self.stage.debug, quality: self.stage.quality, ..ViewNow::default() };
        let distance = (self.stage.camera.position.distance(self.middle()) * 10.0).round() as u32;
        let motion = MotionNow { is_still: true, light: self.motion.light, rain: self.motion.rain, distance, ..MotionNow::default() };
        self.desk.tell(bar, view, motion);
    }

    fn middle(&self) -> Vec3 {
        if self.shown_garment.is_some()
            && let Some((low, high)) = self.stage.bounds(&self.world, self.garment)
        {
            return (low + high) * 0.5;
        }
        Vec3::ZERO
    }

    /// The light and the rain that the bar has, and the turn. Whether something moves.
    fn go_on(&mut self, dt: f32) -> bool {
        if let Some(rain) = self.page.page.borrow_mut().take_preview_rain() {
            self.motion.rain = if rain { HEAVY_RAIN } else { 0 };
        }
        let lit = (self.motion.light, self.motion.rain);
        if self.lit.replace(lit) != Some(lit) {
            let (rotation, sun) = lit.0.sun(Vec3::Z);
            self.world.set_spatial(self.sun, Spatial::D3(Transform3D { rotation, ..Transform3D::default() }));
            if let Some(own) = self.world.get_mut::<DirectionalLight3D>(self.sun) {
                *own = sun;
            }
            if let Some(before) = self.weather.take() {
                self.world.remove(before);
            }
            self.weather = self.motion.weather().and_then(|weather| self.world.add(self.sky, weather));
        }
        let rains = RAINS.get(self.motion.rain).is_some_and(|(_, rain)| *rain > 0.0);
        if !self.window_in_front || (self.turned.is_none() && !rains) {
            return false;
        }
        let dt = dt.min(0.1);
        if let Some(turned) = &mut self.turned {
            *turned = (*turned + dt * std::f32::consts::TAU / ROUND) % std::f32::consts::TAU;
            let rotation = Quat::from_rotation_y(*turned);
            let subject = if self.shown_garment.is_some() { self.garment } else { self.body };
            self.world.set_spatial(subject, Spatial::D3(Transform3D { rotation, ..Transform3D::default() }));
        }
        self.world.fixed_update(dt);
        true
    }

    fn key_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let InputEvent::Key { key, down, .. } = event.event else { return false };
        if key == Key::C && !down && self.holds_compare {
            self.compare(false);
            return true;
        }
        if self.accepts_text() && is_plain(event.modifiers) {
            return false;
        }
        if key == Key::Space {
            self.stage.hand = down;
            return true;
        }
        if !down || self.stage.looks_around() {
            return false;
        }
        let held = event.modifiers;
        match key {
            Key::Z | Key::Y if held.primary() => self.page.page.borrow_mut().history(key == Key::Y || held.shift),
            Key::S if held.primary() => ctx.emit(Action::Custom("engine:shortcut-save".into())),
            Key::C if is_plain(held) => {
                if self.page.page.borrow().compares() == Some(false) {
                    self.compare(true);
                    self.holds_compare = true;
                }
            }
            Key::F if is_plain(held) => {
                self.is_set_up = false;
            }
            Key::Tab if !held.primary() && !held.alt => {
                let mut panes = panes(&mut self.desk, &mut self.page);
                let count = panes.len();
                let order = (0..count).map(|at| if held.shift { count - 1 - at } else { at });
                let next = order.into_iter().find(|&at| panes[at].is_shown() && panes[at].ui().enter_tab(held.shift));
                self.keys.go(ctx, next, &mut panes);
            }
            Key::Escape if self.keys.keyboard().is_some() => self.keys.go(ctx, None, &mut panes(&mut self.desk, &mut self.page)),
            _ => return self.page.page.borrow_mut().key(key, held),
        }
        true
    }
}

/// The eye that sees the whole shape in a viewport of this size.
fn eye(size: Vec2) -> ViewCamera {
    let half = (FIELD.to_radians() * 0.5).tan() * FILLS;
    let away = PREVIEW_DIAMETER * 0.5 / (half * (size.x / size.y.max(1.0)).clamp(0.1, 1.0));
    let mut eye = ViewCamera::towards(Vec3::Z * away, Vec3::ZERO);
    (eye.angles, eye.fov, eye.speed) = (ANGLES, FIELD, PREVIEW_DIAMETER);
    eye.position = -eye.ahead() * away;
    eye
}

impl FileEditor for MaterialTab {
    fn path(&self) -> &Path {
        &self.path
    }

    fn is_unsaved(&self) -> bool {
        self.page.page.borrow().is_changed()
    }

    fn has_save_button(&self) -> bool { true }

    fn set_save_shortcut(&mut self, keys: &str) { self.desk.set_save_shortcut(keys); }

    fn files(&self) -> Vec<PathBuf> {
        // A variant that is only there since then has its changes here too.
        std::iter::once(self.path.clone()).chain(self.page.page.borrow().unsaved().into_iter().filter(|file| *file != self.path)).collect()
    }

    fn has_changes_for(&self, file: &Path) -> bool {
        self.page.page.borrow().unsaved().iter().any(|own| own == file)
    }

    fn save(&mut self) -> Result<(), String> {
        self.page.page.borrow_mut().save()
    }

    fn saves_pending(&self) -> bool {
        self.page.page.borrow().saves_pending()
    }

    fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        self.page.page.borrow_mut().finished_saves(until)
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        self.page.page.borrow_mut().asks()
    }

    fn keep_mine(&mut self, file: &Path) -> Result<(), String> {
        self.page.page.borrow_mut().keep_mine(file)
    }

    fn take_other(&mut self, file: &Path) -> Result<(), String> {
        self.page.page.borrow_mut().take_other(file)
    }

    fn save_as(&mut self, file: &Path, target: &Path) -> Result<(), String> {
        self.page.page.borrow_mut().save_as(file, target)
    }

    fn history(&mut self, redo: bool) {
        self.page.page.borrow_mut().history(redo);
    }

    fn learn(&mut self, names: &Index) {
        self.page.page.borrow_mut().learn(names);
    }

    fn accepts_text(&self) -> bool {
        self.keys.accepts_text(&self.all_panes())
    }

    fn take_source_request(&mut self) -> Option<PathBuf> {
        self.page.page.borrow_mut().take_source_request()
    }

    fn wants_tab(&self) -> bool {
        true
    }

    fn hides_dock(&self) -> bool {
        true
    }

    fn cursor(&self) -> Option<Cursor> {
        self.keys.cursor(&self.all_panes())
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        self.page.page.borrow_mut().files_changed(files);
    }

    fn window_in_front(&mut self, yes: bool) {
        self.window_in_front = yes;
        self.stage.wind.in_front = yes;
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) -> Vec<String> {
        self.library.provide(&mut self.world);
        if self.page.page.borrow_mut().poll() {
            ctx.redraw_after(LOADING);
        }
        let room = Self::room(self.area);
        self.page.refresh();
        self.page.place(&room);
        let garment = self.page.page.borrow().preview_asset();
        if self.shown_garment != garment {
            let shows_garment = garment.is_some();
            self.world.set_entity_enabled(self.body, !shows_garment);
            self.world.set_entity_enabled(self.garment, shows_garment);
            if let Some(mesh) = self.world.component_mut::<Mesh3D>(self.garment_mesh) {
                mesh.asset = garment.clone().unwrap_or_default();
            }
            self.shown_garment = garment;
            self.is_set_up = false;
        }
        let subject = if self.shown_garment.is_some() { self.garment } else { self.body };
        self.page.show(ctx, &mut self.world, subject);
        if self.go_on(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        self.tell();
        self.desk.place(Room { bar: room.bar, view: room.view, motion: room.motion });
        self.keys.tick(ctx, dt, &mut panes(&mut self.desk, &mut self.page));
        self.grant(ctx);
        self.stage.advance(ctx, dt);
        vec![]
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) {
        if matches!(event.event, InputEvent::Focus(false)) {
            if self.holds_compare {
                self.compare(false);
            }
            self.stage.let_go();
        }
        ctx.redraw();
        if !self.stage.is_held() {
            let had = self.keys.event(ctx, event, &mut panes(&mut self.desk, &mut self.page));
            self.grant(ctx);
            if had.is_some() {
                return;
            }
        }
        if self.key_event(ctx, event) {
            return ctx.consume();
        }
        self.stage.event_in(ctx, event, Self::room(area).view, |_| Some(Vec3::ZERO));
    }

    fn tooltip_at(&self, _: Rect, point: Vec2) -> Option<String> {
        self.keys.tooltip_at(point, &self.all_panes())
    }

    fn paint(&mut self, ctx: &mut Paint<'_>, area: Rect) {
        self.area = area;
        let room = Self::room(area);
        if let Some(why) = self.page.page.borrow().preview_problem() {
            empty_view(ctx, room.view, why);
        } else {
            self.stage.paint_in(ctx, room.view);
        }
        paint_lines(ctx, &room);
        self.keys.paint(ctx, &self.all_panes());
    }

    fn draw(&mut self, area: Rect, card: Option<&Card>, frame: &mut Frame) {
        let view = Self::room(area).view;
        if view.width < 1.0 || view.height < 1.0 || self.page.page.borrow().preview_problem().is_some() {
            return;
        }
        if !self.is_set_up {
            if self.shown_garment.is_none() {
                self.stage.camera = eye(view.size());
                self.is_set_up = true;
            } else if let Some((low, high)) = self.stage.bounds(&self.world, self.garment) {
                self.stage.camera.frame(low, high, view.size());
                self.is_set_up = true;
            }
            if self.is_set_up {
                self.stage.extractor.cut();
            }
        }
        self.stage.draw(&self.world, view, &[], card, frame);
    }
}

impl EngineWorkspaceView {
    /// Opens a material file of the project in place of the scene.
    pub(in super::super) fn open_material(&mut self, file: &Path) {
        self.open_editor(file, |library| Ok(Box::new(MaterialTab::new(library, file)?)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_a_new_material_edit_while_another_write_is_pending() {
        let root = tempfile::tempdir().unwrap();
        let material = AssetPath::new("brick.material.hor");
        let file = root.path().join(material.as_str());
        let original = "material Brick { roughness: 0.8 }";
        std::fs::write(&file, original).unwrap();
        let mut page = MaterialPage::new(root.path().to_owned(), material.clone());
        page.bench.learn(Texts::from([(material.clone(), original.into())]), &mut page.now);

        let first = "material Brick { roughness: 0.4 }";
        let second = "material Brick { roughness: 0.2 }";
        let disk = EngineWorkspaceView::hold_project_writer();
        page.now.insert(material.clone(), first.into());
        page.save().unwrap();
        page.save().unwrap();
        page.now.insert(material.clone(), second.into());
        page.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        drop(disk);
        assert_eq!(page.finished_saves(None), [Ok(file.clone()), Ok(file.clone())]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), second);
        assert!(page.asks().is_empty() && !page.is_changed());

        // A conflict cancels the queued follow-up and keeps both versions for the question.
        let other = "material Brick { roughness: 0.6 }";
        let disk = EngineWorkspaceView::hold_project_writer();
        page.now.insert(material.clone(), first.into());
        page.save().unwrap();
        page.now.insert(material.clone(), original.into());
        page.save().unwrap();
        std::fs::write(&file, other).unwrap();
        drop(disk);
        assert!(page.finished_saves(None).is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), other);
        assert_eq!(page.asks(), [file]);
        assert!(page.asks().is_empty() && page.is_changed());
        assert_eq!(&*page.now[&material], original);
    }

    #[test]
    fn a_queued_copy_is_written_after_a_material_conflict() {
        let root = tempfile::tempdir().unwrap();
        let material = AssetPath::new("brick.material.hor");
        let file = root.path().join(material.as_str());
        let copy = root.path().join("copy.material.hor");
        let original = "material Brick { roughness: 0.8 }";
        let mine = "material Brick { roughness: 0.4 }";
        let other = "material Brick { roughness: 0.2 }";
        std::fs::write(&file, other).unwrap();
        let mut page = MaterialPage::new(root.path().to_owned(), material.clone());
        page.bench.learn(Texts::from([(material.clone(), original.into())]), &mut page.now);
        page.now.insert(material, mine.into());

        let disk = EngineWorkspaceView::hold_project_writer();
        page.save().unwrap();
        page.save_as(&file, &copy).unwrap();
        drop(disk);
        assert_eq!(page.finished_saves(None), [Ok(copy.clone())]);
        assert_eq!(page.asks(), [file.clone()]);
        assert_eq!(std::fs::read_to_string(file).unwrap(), other);
        assert_eq!(std::fs::read_to_string(copy).unwrap(), mine);
        assert!(page.is_changed());
    }

    #[test]
    fn undo_restores_a_material_after_accepting_its_deletion() {
        let root = tempfile::tempdir().unwrap();
        let material = AssetPath::new("brick.material.hor");
        let file = root.path().join(material.as_str());
        let mut page = MaterialPage::new(root.path().to_owned(), material.clone());
        page.bench.learn(Texts::from([(material.clone(), "material Brick {}".into())]), &mut page.now);
        page.bench.choose(material.clone());
        page.now.insert(material.clone(), "material Brick { roughness: 0.4 }".into());
        page.save().unwrap();
        assert!(page.finished_saves(None).is_empty());
        assert_eq!(page.asks(), [file.clone()]);
        page.take_other(&file).unwrap();
        assert!(!page.now.contains_key(&material));
        page.history(false);
        page.save().unwrap();
        assert_eq!(page.finished_saves(None), [Ok(file.clone())]);
        assert!(std::fs::read_to_string(file).unwrap().contains("roughness: 0.4"));
    }

    #[test]
    fn save_as_from_the_material_editor_writes_a_copy() {
        let root = tempfile::tempdir().unwrap();
        let material = AssetPath::new("brick.material.hor");
        let file = root.path().join(material.as_str());
        let original = "material Brick { roughness: 0.8 }";
        let changed = "material Brick { roughness: 0.4 }";
        std::fs::write(&file, original).unwrap();

        let mut view = EngineWorkspaceView::new();
        view.project = Some(root.path().to_owned());
        view.open_editor(&file, |library| {
            let mut tab = MaterialTab::new(library, &file)?;
            let mut page = MaterialPage::new(root.path().to_owned(), material.clone());
            page.bench.learn(Texts::from([(material.clone(), original.into())]), &mut page.now);
            page.bench.choose(material.clone());
            page.now.insert(material, changed.into());
            tab.page = Paged::new(Rc::new(RefCell::new(page)));
            Ok(Box::new(tab))
        });

        let copy = root.path().join("brick_copy.material.hor");
        assert!(view.is_unsaved(&file) && view.save_as(&file, &copy));
        let _ = view.finish_saves();
        assert_eq!(std::fs::read_to_string(file).unwrap(), original);
        assert_eq!(std::fs::read_to_string(copy).unwrap(), changed);
    }

    #[test]
    fn only_activating_a_used_by_row_opens_the_garment_as_text() {
        let root = tempfile::tempdir().unwrap();
        let material = AssetPath::new("brick.material.hor");
        let garment = AssetPath::new("coat.garment.hor");
        let mut page = MaterialPage::new(root.path().to_owned(), material.clone());
        page.bench.learn(Texts::from([(material.clone(), Rc::from("material Brick {}"))]), &mut page.now);
        page.bench.choose(material.clone());
        let file = GarmentFile::read(r#"let garment = { slot: "top", model: "coat.glb", fabric: "brick.material.hor" };"#).unwrap();
        page.garments.insert(garment.clone(), file);

        page.heard(Side::Left, "users", Said::Took(0, Taken::Pressed));
        assert_eq!(page.take_source_request(), None);
        assert_eq!(page.preview_asset(), Some(AssetPath::new("coat.glb")));
        page.set_preview_on(PreviewOn::Object);
        assert_eq!(page.preview_asset(), None);
        for taken in [Taken::Twice, Taken::Entered] {
            page.heard(Side::Left, "users", Said::Took(0, taken));
            assert_eq!(page.take_source_request(), Some(root.path().join(garment.as_str())));
            assert_eq!(page.take_source_request(), None);
        }
    }

    #[test]
    fn a_broken_material_tab_draws_and_offers_its_source_once() {
        use crate::engine::project_names::ProjectNames;
        use horizon::graphics::{Canvas, Font};
        use horizon_input::MouseButton;
        use horizon_ui::Theme;

        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("broken.material.hor");
        std::fs::write(&file, "material Broken {").unwrap();
        let mut names = ProjectNames::default();
        names.read_now(root.path(), std::slice::from_ref(&file));
        let mut tab = MaterialTab::new(Library3D::new(root.path()), &file).unwrap();
        tab.learn(&names.index);

        let area = Rect::new(0.0, 0.0, 1280.0, 760.0);
        let (mut canvas, font, theme) = (Canvas::new(), Font::default(), Theme::default());
        let mut event_ctx = EventCtx::new(area, area, true, true, false, true, Font::default());
        let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
        let mut paint = Paint {
            canvas: &mut canvas, font: &font, theme: &theme, bounds: area, viewport: area, scale: 1.0,
            focused: true, hovered: false, pressed: false, enabled: true,
        };
        tab.paint(&mut paint, area);
        tab.tick(&mut event_ctx, 1.0 / 60.0);
        tab.paint(&mut paint, area);
        tab.draw(area, None, &mut frame);
        assert_eq!(tab.page.page.borrow().preview_problem(), Some("This material can't be shown."));
        assert!(frame.world3d.as_ref().is_none_or(|world| world.views.is_empty()));

        let nodes = tab.page.all()[2].access_nodes();
        fn source_button(nodes: &[horizon_ui::accessibility::AccessNode]) -> Option<Rect> {
            nodes.iter().find_map(|node| {
                if node.name == "Open as Text" { Some(node.bounds) } else { source_button(&node.children) }
            })
        }
        let mouse = source_button(&nodes).expect("Open as Text in the broken material panel").center();
        for down in [true, false] {
            let event = Event { time: 0.0, event: InputEvent::mouse(MouseButton::Left, down, mouse), modifiers: Modifiers::default(), mouse };
            tab.event(&mut event_ctx, &event, area);
        }
        assert_eq!(tab.take_source_request(), Some(file));
        assert_eq!(tab.take_source_request(), None);
    }

    #[test]
    fn a_step_back_brings_the_material_that_was_in_front_then() {
        let brick = AssetPath::new("materials/brick.material.hor");
        let mut page = MaterialPage::new(std::env::temp_dir().join("hex-no-materials"), brick.clone());
        page.bench.learn(Texts::from([(brick.clone(), Rc::from("material Brick {\n    roughness: 0.8,\n}\n"))]), &mut page.now);
        page.bench.choose(brick.clone());
        page.heard(Side::Left, "makes", Said::Pressed("new".into()));
        page.heard(Side::Left, "name", Said::Typed("brick_red".into()));
        assert_eq!(page.steps(), [false, false], "a name that is typed is no step");
        page.heard(Side::Left, "name", Said::Entered);
        assert_eq!((page.title().as_str(), page.unsaved().len()), ("brick_red.material.hor", 1));
        page.history(false);
        assert_eq!((page.bench.chosen(), page.is_changed()), (Some(&brick), false));
        page.history(true);
        assert_eq!(page.title(), "brick_red.material.hor");
    }

    #[test]
    fn the_shape_is_seen_whole_in_every_viewport() {
        for size in [Vec2::new(900.0, 600.0), Vec2::new(300.0, 700.0)] {
            let view = Rect::from_min_size(Vec2::ZERO, size);
            let sight = eye(size).sight(view);
            for side in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y] {
                let at = sight.on_screen(side * PREVIEW_DIAMETER * 0.5).unwrap();
                assert!(view.contains(at), "{side} at {at} in {size}");
            }
        }
    }
}
