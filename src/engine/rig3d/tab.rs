//! The Rig Editor in the place of the scene: a world of its own with the model in it, the camera, and which click is for whom.
//! What there is to edit is in [`RigEditor`].

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glam::{Affine3A, Vec2, Vec3};
use horizon::Frame;
use horizon::assets3d::AssetPath;
use horizon::components3d::{Anatomy, Animator3D, Collider3D, DirectionalLight3D, Environment3D, Mesh3D, PrototypeBlock3D, Quality3D, Ragdoll3D, RagdollState3D};
use horizon::graphics::{Card, GpuLayer};
use horizon::scene::{EntityId, Spatial, Transform3D, World};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::{Action, EventCtx, Paint};

use super::super::camera3d::Eye;
use super::super::file_editor::FileEditor;
use super::super::library3d::Library3D;
use super::super::scene_tree::ROW;
use super::super::stage3d::{CLICK, Inset, LOADING, SWAYING, Stage3D, wake};
use super::super::{EngineWorkspaceView, label};
use super::panel::layout;
use super::preview::{self, Preview};
use super::{Press, RigEditor, Spot, Stage};

const LAYER: GpuLayer = GpuLayer(2);
/// Where the one that walks is. So far away it is smaller than a pixel in the viewport, and still stands exactly.
const ASIDE: Vec3 = Vec3::new(2000.0, 0.0, 0.0);
/// How high a ragdoll falls from, against the height of the model, and how fast it goes to the front, in metres a second.
const DROP: f32 = 0.3;
const SHOVE: f32 = 0.6;
/// Seconds of a tick of the world, as in a game.
const TICK: f32 = 1.0 / 60.0;

pub(in super::super) struct RigTab {
    /// The file of the model, and its path in the project.
    path: PathBuf,
    model: String,
    asset: AssetPath,
    pub(super) library: Rc<Library3D>,
    pub(super) editor: RigEditor,
    pub(super) stage: Stage3D,
    pub(super) world: World,
    figure: EntityId,
    walker: Option<EntityId>,
    /// The one that falls in place of the model, and the seconds that no tick had yet.
    pub(super) falls: Option<(EntityId, f32)>,
    pub(super) preview: Preview,
    /// How large the model is, once it is there.
    room: Option<(Vec3, Vec3)>,
    /// What the ragdolls and IK of the world go by.
    shown: Option<Arc<Anatomy>>,
    pub(super) spots: Vec<Spot>,
    pointer: Option<Vec2>,
    /// Where the left button went down in the viewport, as long as the pointer hasn't left the place.
    pressed: Option<Vec2>,
    is_waiting: bool,
    window_in_front: bool,
}

impl RigTab {
    pub fn new(library: Rc<Library3D>, path: &Path) -> Result<Self, String> {
        let inside = path.strip_prefix(&library.root).map_err(|_| "the model is outside of the project")?;
        let model = inside.to_string_lossy().replace('\\', "/");
        let asset = AssetPath::new(&model);
        let mut world = World::new();
        let sun = world.spawn("Sun");
        let rotation = Transform3D::rotation_from_euler(Vec3::new(-48.0, 38.0, 0.0));
        world.set_spatial(sun, Spatial::D3(Transform3D { rotation, ..Transform3D::default() }));
        world.add(sun, DirectionalLight3D::default());
        let sky = world.spawn("Sky");
        world.set_spatial(sky, Spatial::D3(Transform3D::default()));
        world.add(sky, Environment3D::default());
        let figure = world.spawn("Model");
        world.set_spatial(figure, Spatial::D3(Transform3D::default()));
        world.add(figure, Mesh3D { asset: asset.clone(), ..Mesh3D::default() });
        library.models.borrow_mut().need(LAYER, vec![model.clone()]);
        let mut stage = Stage3D::new(&library.meshes, LAYER);
        // It goes to where the front of the model is seen, which only the bones say.
        stage.eye = Eye::towards(Vec3::new(1.5, 1.6, 3.0), Vec3::Y);
        Ok(Self {
            path: path.to_owned(),
            editor: RigEditor::new(&library.root, &model),
            model,
            asset,
            library,
            stage,
            world,
            figure,
            walker: None,
            falls: None,
            preview: Preview::default(),
            room: None,
            shown: None,
            spots: vec![],
            pointer: None,
            pressed: None,
            is_waiting: true,
            window_in_front: true,
        })
    }

    fn place(&self) -> Affine3A {
        self.world.world_matrix(self.figure).map_or(Affine3A::IDENTITY, Affine3A::from)
    }

    /// An eye that sees the front of a box of the model's size from half aside.
    fn from_the_front(&self, (low, high): (Vec3, Vec3), size: Vec2) -> Eye {
        let front = self.front();
        let middle = (low + high) * 0.5;
        let way = front + front.cross(Vec3::Y) * -0.5 + Vec3::Y * 0.15;
        let mut eye = Eye::towards(middle + way * (high - low).length(), middle);
        eye.frame(low, high, size);
        eye.arrive();
        eye.speed = ((high - low).length() * 0.25).clamp(0.05, 20.0);
        eye
    }

    /// The model is there for the first time: puts a floor below it, and the camera before it.
    fn set_up(&mut self, room: (Vec3, Vec3), size: Vec2) {
        let (low, high) = room;
        self.room = Some(room);
        self.stage.eye = self.from_the_front(room, size);
        self.stage.extractor.cut();
        let wide = (high - low).max_element() * 3.0;
        let thick = wide * 0.01;
        for aside in [Vec3::ZERO, ASIDE] {
            let floor = self.world.spawn("Floor");
            let at = Vec3::new((low.x + high.x) * 0.5, low.y - thick * 0.5, (low.z + high.z) * 0.5) + aside;
            self.world.set_spatial(floor, Spatial::D3(Transform3D::at(at)));
            let size = Vec3::new(wide, thick, wide);
            self.world.add(floor, PrototypeBlock3D { size, material: "slate".into(), collision: false, ..PrototypeBlock3D::default() });
            self.world.add(floor, Collider3D { size, ..Collider3D::default() });
        }
    }

    fn front(&self) -> Vec3 {
        let front = self.editor.edit().zip(self.editor.rig.as_ref()).and_then(|(edit, rig)| edit.mapping().body.front(rig));
        front.unwrap_or(Vec3::Z)
    }

    /// Drops the model or puts it up again, as the editor says, and lets the world go on while it falls. Whether something moves.
    fn simulate(&mut self, dt: f32) -> bool {
        match (self.falls, self.room.filter(|_| self.editor.is_simulating())) {
            (None, None) => return false,
            (Some((doll, _)), None) => {
                self.world.destroy(doll);
                self.world.set_entity_enabled(self.figure, true);
                self.falls = None;
            }
            (None, Some((low, high))) => {
                let doll = self.world.spawn("Ragdoll");
                let up = Vec3::Y * (high.y - low.y) * DROP;
                self.world.set_spatial(doll, Spatial::D3(Transform3D::at(up)));
                self.world.add(doll, Mesh3D { asset: self.asset.clone(), ..Mesh3D::default() });
                self.world.add(doll, Animator3D::default());
                let mut ragdoll = Ragdoll3D::default();
                ragdoll.active = true;
                ragdoll.apply_impulse(self.front() * ragdoll.mass * SHOVE, None);
                self.world.add(doll, ragdoll);
                self.world.set_entity_enabled(self.figure, false);
                self.falls = Some((doll, 0.0));
            }
            (Some((doll, left)), Some(_)) => {
                if self.world.get::<Ragdoll3D>(doll).is_some_and(|ragdoll| ragdoll.state() == RagdollState3D::Lying) {
                    return false;
                }
                let mut left = left + dt.min(0.1);
                while left >= TICK {
                    self.world.fixed_update(TICK);
                    left -= TICK;
                }
                self.falls = Some((doll, left));
            }
        }
        true
    }

    /// Lets the one that walks do so as the preview says.
    fn walk(&mut self) {
        let Some((clip, seconds)) = self.preview.clip().filter(|_| self.room.is_some()) else { return };
        let walker = *self.walker.get_or_insert_with(|| {
            let walker = self.world.spawn("Walker");
            self.world.set_spatial(walker, Spatial::D3(Transform3D::at(ASIDE)));
            self.world.add(walker, Mesh3D { asset: self.asset.clone(), ..Mesh3D::default() });
            self.world.add(walker, Animator3D::default());
            walker
        });
        if let Some(animator) = self.world.get_mut::<Animator3D>(walker) {
            animator.try_on(Some(clip.clone()));
            animator.set_time(seconds);
        }
    }

    fn inset(&self, view: Rect) -> Option<Inset> {
        let (low, high) = self.room.filter(|_| self.walker.is_some())?;
        let area = self.preview.area(view)?;
        // Arms and legs swing out of the box that the model has at rest.
        let more = (high - low) * 0.08;
        let eye = self.from_the_front((low - more + ASIDE, high + more + ASIDE), area.size());
        Some(Inset { layer: preview::LAYER, area, camera: eye.camera(), quality: Quality3D::Performance })
    }

    /// Glides to what is selected, or to all of the model.
    fn frame(&mut self, size: Vec2) {
        if let Some((low, high)) = self.editor.bounds(&self.place()).or(self.room) {
            // Of a finger there is still some of the hand to be seen.
            let more = Vec3::splat((high - low).max_element() * 0.5);
            self.stage.eye.frame(low - more, high + more, size);
        }
    }

    fn press(&mut self, ctx: &mut EventCtx, press: Press, track: Rect, x: f32) {
        if press == Press::Save {
            return ctx.emit(Action::Custom("engine:shortcut-save".into()));
        }
        self.editor.press(press, track, x);
        if self.editor.is_sliding() {
            self.stage.hold();
            ctx.capture();
        }
    }

    fn let_go(&mut self, ctx: &mut EventCtx) {
        self.editor.let_go();
        self.stage.let_go();
        self.pressed = None;
        ctx.release();
    }

    /// What the pointer does with the panels, the preview and the bones. Whether the event was for them.
    fn pointer_event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) -> bool {
        let view = layout(area).view;
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                if let Some(spot) = self.spots.iter().rfind(|spot| spot.area.contains(p.position)) {
                    let (press, track) = (spot.press, spot.area);
                    self.press(ctx, press, track, p.position.x);
                } else if self.preview.area(view).is_some_and(|area| area.contains(p.position)) {
                    self.preview.press();
                } else if view.contains(p.position) && !event.modifiers.alt && !self.stage.hand && !self.stage.is_held() {
                    self.pressed = Some(p.position);
                    ctx.capture();
                } else {
                    return false;
                }
                ctx.focus();
            }
            InputEvent::Pointer(p) if p.phase == Phase::Move && self.editor.is_sliding() => self.editor.slide(p.position.x),
            InputEvent::Pointer(p) if p.phase == Phase::Move && self.pressed.is_some() => {
                self.pressed = self.pressed.filter(|from| from.distance(p.position) < CLICK);
            }
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel) && p.button == MouseButton::Left => {
                if self.editor.is_sliding() {
                    self.let_go(ctx);
                } else if let Some(at) = self.pressed.take() {
                    ctx.release();
                    if p.phase == Phase::Up && self.falls.is_none() {
                        let place = self.place();
                        self.editor.click_at(at - view.min(), view.size(), &self.stage.eye, &place);
                    }
                } else {
                    return false;
                }
            }
            InputEvent::Scroll(scroll) if !view.contains(event.mouse) && !self.stage.is_held() => {
                let pixels = match scroll.unit {
                    ScrollUnit::Lines => scroll.delta.y * ROW * 3.0,
                    _ => scroll.pixels(area.size()).y,
                };
                return self.editor.wheel(area, event.mouse, -pixels);
            }
            _ => return false,
        }
        true
    }

    fn key_event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) -> bool {
        let InputEvent::Key { key, down, repeat, .. } = event.event else { return false };
        if key == Key::Space {
            // It holds the hand elsewhere, and starts the ragdoll where there is one.
            self.stage.hand = down && self.editor.stage != Stage::Ragdoll;
            // One that is held says so over and over.
            if down && !repeat && self.editor.stage == Stage::Ragdoll {
                self.editor.press(Press::Simulate, Rect::default(), 0.0);
            }
            return true;
        }
        if !down || self.stage.looks_around() {
            return false;
        }
        match key {
            Key::S if event.modifiers.primary() => {
                if self.editor.is_sliding() {
                    self.let_go(ctx);
                }
                ctx.emit(Action::Custom("engine:shortcut-save".into()));
            }
            Key::F if !event.modifiers.primary() => {
                self.frame(layout(area).view.size());
                ctx.request_smooth();
            }
            _ => {
                let was_sliding = self.editor.is_sliding();
                if !self.editor.key(key, event.modifiers) {
                    return false;
                }
                if was_sliding && !self.editor.is_sliding() {
                    self.let_go(ctx);
                }
            }
        }
        true
    }

    /// The name of the bone under the pointer, beside it.
    fn paint_name(&self, ctx: &mut Paint<'_>, view: Rect, at: Vec2) {
        let Some(name) = self.editor.hint_at(at - view.min(), view.size(), &self.stage.eye, &self.place()) else { return };
        let size = ctx.font.measure(&name, 13.0) + Vec2::new(14.0, 10.0);
        let corner = (at + Vec2::new(14.0, 16.0)).min(view.max() - size).max(view.min());
        let theme = *ctx.theme;
        ctx.canvas.rounded_rect(Rect::new(corner.x, corner.y, size.x, size.y), 4.0, theme.raised());
        label(ctx.canvas, ctx.font, &name, corner.x + 7.0, corner.y + 5.0, theme.text);
    }
}

impl Drop for RigTab {
    fn drop(&mut self) {
        // Another one on the same layer has said what it needs by then, or says it again in its next tick.
        self.library.models.borrow_mut().need(LAYER, vec![]);
    }
}

impl RigTab {
    /// The model is cooked anew, since its retargeted clips go by the mapping.
    fn written(&self, files: &[PathBuf]) {
        if !files.is_empty() {
            self.library.models.borrow_mut().changed(files);
        }
    }
}

impl FileEditor for RigTab {
    fn path(&self) -> &Path {
        &self.path
    }

    fn is_unsaved(&self) -> bool {
        self.editor.is_changed()
    }

    fn file(&self) -> PathBuf {
        self.editor.path()
    }

    fn save(&mut self) -> Result<(), String> {
        let files = self.editor.save()?;
        self.written(&files);
        Ok(())
    }

    fn asks(&mut self) -> bool {
        self.editor.asks()
    }

    fn keep_mine(&mut self) -> Result<(), String> {
        let files = self.editor.keep_mine()?;
        self.written(&files);
        Ok(())
    }

    fn take_other(&mut self) -> Result<(), String> {
        self.editor.take_other()
    }

    fn save_as(&mut self, target: &Path) -> Result<(), String> {
        self.editor.save_as(target)
    }

    fn history(&mut self, redo: bool) {
        self.editor.press(if redo { Press::Redo } else { Press::Undo }, Rect::default(), 0.0);
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        self.editor.changed(files);
    }

    fn tooltip_at(&self, _area: Rect, point: Vec2) -> Option<String> {
        // A value that is dragged stands in the panel already. The names of bones in the viewport are painted beside the pointer.
        let spot = self.spots.iter().rfind(|spot| spot.area.contains(point)).filter(|_| !self.editor.is_sliding())?;
        Some(spot.hint.clone())
    }

    fn window_in_front(&mut self, yes: bool) {
        self.window_in_front = yes;
        self.stage.wind.in_front = yes;
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) -> Vec<String> {
        let (is_ready, rig) = {
            let mut models = self.library.models.borrow_mut();
            let is_ready = models.mesh(&self.model).is_some();
            if !is_ready {
                models.need(LAYER, vec![self.model.clone()]);
            }
            (is_ready, models.rig(&self.model))
        };
        let waits = self.editor.poll(is_ready.then_some(rig.as_ref()));
        if waits {
            ctx.redraw_after(LOADING);
        }
        if std::mem::replace(&mut self.is_waiting, waits) != waits {
            ctx.redraw();
        }
        self.library.provide(&mut self.world);
        if let Some(edit) = self.editor.edit() {
            if self.shown.as_ref().is_none_or(|shown| !Arc::ptr_eq(shown, edit.anatomy())) {
                edit.show(&mut self.world, &self.asset);
                self.shown = Some(edit.anatomy().clone());
                ctx.redraw();
            }
            let (cooked, now) = (&self.editor.cooked, &edit.file().bones);
            if self.preview.tick(&self.library.root, &self.model, cooked, now, self.window_in_front) {
                ctx.redraw();
            }
            if self.preview.is_busy() {
                ctx.redraw_after(LOADING);
            }
        }
        if self.simulate(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        self.walk();
        if self.stage.step(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        vec![]
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) {
        match &event.event {
            InputEvent::MouseMotion(_) => self.pointer = Some(event.mouse),
            InputEvent::Pointer(p) => self.pointer = Some(p.position),
            InputEvent::Focus(false) => {
                self.pointer = None;
                self.let_go(ctx);
            }
            _ => {}
        }
        ctx.redraw();
        if self.pointer_event(ctx, event, area) || self.key_event(ctx, event, area) {
            return ctx.consume();
        }
        let about = self.editor.bounds(&self.place()).or(self.room).map(|(low, high)| (low + high) * 0.5);
        self.stage.camera_event(ctx, event, layout(area).view, |_| about);
    }

    fn paint(&mut self, ctx: &mut Paint<'_>, area: Rect) {
        let view = layout(area).view;
        self.stage.paint(ctx, view);
        let in_corner = |at: &Vec2| self.preview.area(view).is_some_and(|area| area.contains(*at));
        // The bones and colliders are where the model stands, not where it lies.
        let is_up = self.room.is_some() && self.falls.is_none();
        let pointer = self.pointer.filter(|at| is_up && view.contains(*at) && !in_corner(at) && !self.stage.is_held());
        if is_up {
            self.editor.paint_view(ctx, view, &self.stage.eye, &self.place(), pointer);
        }
        self.preview.paint(ctx, view);
        if let Some(at) = pointer {
            self.paint_name(ctx, view, at);
        }
        self.spots.clear();
        self.editor.paint(ctx, area, &mut self.spots);
    }

    fn draw(&mut self, area: Rect, card: Option<&Card>, frame: &mut Frame) {
        let view = layout(area).view;
        if view.width < 1.0 || view.height < 1.0 {
            return;
        }
        // The rig says where the front is, and comes with the mesh.
        if self.room.is_none()
            && !self.is_waiting
            && let Some(room) = self.stage.bounds(&self.world, self.figure)
        {
            self.set_up(room, view.size());
        }
        let inset = self.inset(view);
        self.stage.draw(&self.world, view, inset.as_slice(), card, frame);
        if inset.is_some() && self.preview.plays() && self.window_in_front {
            wake(frame, SWAYING);
        }
    }
}

impl EngineWorkspaceView {
    /// Opens the rig of a model of the project in place of the scene.
    pub(in super::super) fn open_rig(&mut self, model: &Path) {
        self.open_editor(model, |library| Ok(Box::new(RigTab::new(library, model)?)));
    }
}
