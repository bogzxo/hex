//! The Character Editor in the place of the scene: a world of its own with the model in it, the camera, and which click is for whom.
//! What there is to edit is in [`RigEditor`] for the page Rig, and in a [`PageModel`](super::page::PageModel) for each of the others.

use std::cell::{RefCell, RefMut};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon::Frame;
use horizon::assets3d::AssetPath;
use horizon::components3d::{Anatomy, Animator3D, Collider3D, DirectionalLight3D, Environment3D, Mesh3D, PrototypeBlock3D, Quality3D, Ragdoll3D, RagdollState3D};
use horizon::graphics::Card;
use horizon::scene::{EntityId, Spatial, Transform3D, World};
use horizon::scene_view::{CLICK, LOADING, SWAYING, SceneView, SecondaryView, Steering, ViewCamera, wake};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::overlay::{Shapes, note_beside};
use horizon_ui::{Action, Cursor, EventCtx, Paint};

use super::super::file_editor::FileEditor;
use super::super::library3d::Library3D;
use super::super::ROW;
use super::super::EngineWorkspaceView;
use super::super::project_names::Index;
use super::hair::HairPage;
use super::outfit::Outfit;
use super::page::{Look, Page, PageModel, Paged};
use super::panel::{layout, paint_page};
use super::preview::Preview;
use super::{Press, RigEditor, Spot, Stage, Swap, Wearer};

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
    pub(super) page: Page,
    /// All pages but the one of the rig.
    pub(super) pages: Vec<(Page, Paged)>,
    /// The page in front has the drag in the viewport.
    drags: bool,
    /// The pointer was captured for it, and still is after a drag that ended before the button went up.
    is_captured: bool,
    /// Where it was painted last.
    area: Rect,
    pub(super) stage: SceneView,
    pub(super) world: World,
    figure: EntityId,
    pub(super) sun: EntityId,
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
        let inside = path.strip_prefix(&library.root).map_err(|_| "the model is outside the project")?;
        let model = inside.to_string_lossy().replace('\\', "/");
        let asset = AssetPath::new(&model);
        let mut world = World::new();
        let sun = world.spawn("Sun");
        world.set_spatial(sun, Spatial::D3(Transform3D::default()));
        world.add(sun, DirectionalLight3D::default());
        let sky = world.spawn("Sky");
        world.set_spatial(sky, Spatial::D3(Transform3D::default()));
        world.add(sky, Environment3D::default());
        let figure = world.spawn("Model");
        world.set_spatial(figure, Spatial::D3(Transform3D::default()));
        world.add(figure, Mesh3D { asset: asset.clone(), ..Mesh3D::default() });
        let mut stage = SceneView::new(&library.meshes).with_steering(Steering::EDIT);
        library.models.borrow_mut().need(stage.layer(), vec![model.clone()]);
        // It goes to where the front of the model is seen, which only the bones say.
        stage.camera = ViewCamera::towards(Vec3::new(1.5, 1.6, 3.0), Vec3::Y);
        Ok(Self {
            path: path.to_owned(),
            editor: RigEditor::new(&library.root, &model),
            page: Page::default(),
            pages: vec![
                (Page::Hair, Paged::new(Rc::new(RefCell::new(HairPage::new(library.root.clone(), &model))))),
                (Page::Outfit, Paged::new(Rc::new(RefCell::new(Outfit::new(library.root.clone(), library.cooks().clone(), asset.clone()))))),
            ],
            drags: false,
            is_captured: false,
            area: Rect::default(),
            model,
            asset,
            library,
            stage,
            world,
            figure,
            sun,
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

    /// The page in front, but for the one of the rig.
    fn paged(&mut self) -> Option<&mut Paged> {
        self.pages.iter_mut().find(|(page, _)| *page == self.page).map(|(_, paged)| paged)
    }

    fn seen_page(&self) -> Option<&Paged> {
        self.pages.iter().find(|(page, _)| *page == self.page).map(|(_, paged)| paged)
    }

    /// The one that writes this file.
    fn page_of(&self, file: &Path) -> Option<RefMut<'_, dyn PageModel + 'static>> {
        let mut pages = self.pages.iter().map(|(_, paged)| paged.page.borrow_mut());
        pages.find(|page| page.unsaved().iter().any(|own| own == file))
    }

    fn look(&self, at: Vec2, view: Rect) -> Look {
        Look { ray: self.stage.ray(at, view), ahead: self.stage.camera.ahead(), model: self.place() }
    }

    /// Ends what the page in front does with the pointer in the viewport. Without `keeps` it is taken back.
    fn end_drag(&mut self, keeps: bool) {
        if std::mem::take(&mut self.drags)
            && let Some(paged) = self.paged()
        {
            paged.page.borrow_mut().let_go(keeps);
        }
    }

    /// What the pointer does in the viewport of a page. Whether the event was for the page.
    fn page_event(&mut self, ctx: &mut EventCtx, event: &Event, view: Rect) -> bool {
        match &event.event {
            InputEvent::Pointer(p) if self.drags => match p.phase {
                Phase::Move => {
                    let look = self.look(p.position, view);
                    if let Some(paged) = self.paged() {
                        paged.page.borrow_mut().drag(&look);
                    }
                }
                Phase::Up | Phase::Cancel if p.button == MouseButton::Left => {
                    self.end_drag(p.phase == Phase::Up);
                    self.is_captured = false;
                    ctx.release();
                }
                // Another button does nothing meanwhile.
                _ => {}
            },
            InputEvent::Pointer(p) if self.is_captured && matches!(p.phase, Phase::Up | Phase::Cancel) && p.button == MouseButton::Left => {
                self.is_captured = false;
                ctx.release();
            }
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left && view.contains(p.position) => {
                if event.modifiers.alt || self.stage.hand || self.stage.is_held() || self.room.is_none() {
                    return false;
                }
                let look = self.look(p.position, view);
                if !self.paged().is_some_and(|paged| paged.page.borrow_mut().grab(&look, event.modifiers)) {
                    return false;
                }
                (self.drags, self.is_captured) = (true, true);
                ctx.capture();
                ctx.focus();
            }
            InputEvent::Key { key: Key::Escape, down: true, .. } if self.drags => self.end_drag(false),
            _ => return false,
        }
        true
    }

    /// Says to the page where the pointer is.
    fn hover(&mut self, view: Rect) {
        let is_free = !self.drags && !self.stage.is_held() && self.room.is_some() && self.seen_page().is_some_and(|page| !page.is_under_pointer());
        let look = self.pointer.filter(|at| is_free && view.contains(*at)).map(|at| self.look(at, view));
        if !self.drags
            && let Some(paged) = self.paged()
        {
            paged.page.borrow_mut().hover(look.as_ref());
        }
    }

    pub(super) fn turn_to(&mut self, ctx: &mut EventCtx, page: Page) {
        if self.page == page {
            return;
        }
        self.let_go(ctx);
        // It stands on every page but the one with the ragdoll.
        if self.editor.is_simulating() {
            self.editor.press(Press::Simulate, Rect::default(), 0.0);
        }
        if let Some((_, left)) = self.pages.iter_mut().find(|(page, _)| *page == self.page) {
            left.leave(ctx, &mut self.world, self.figure);
        }
        self.page = page;
        ctx.redraw();
    }

    fn place(&self) -> Affine3A {
        self.world.world_matrix(self.figure).map_or(Affine3A::IDENTITY, Affine3A::from)
    }

    /// An eye that sees the front of a box of the model's size from half aside.
    fn from_the_front(&self, (low, high): (Vec3, Vec3), size: Vec2) -> ViewCamera {
        let front = self.front();
        let middle = (low + high) * 0.5;
        let way = front + front.cross(Vec3::Y) * -0.5 + Vec3::Y * 0.15;
        let mut eye = ViewCamera::towards(middle + way * (high - low).length(), middle);
        eye.frame(low, high, size);
        eye.arrive();
        eye.speed = ((high - low).length() * 0.25).clamp(0.05, 20.0);
        eye
    }

    /// The model is there for the first time: puts a floor below it, the camera before it, and the sun behind the camera.
    fn set_up(&mut self, room: (Vec3, Vec3), size: Vec2) {
        let (low, high) = room;
        self.room = Some(room);
        self.stage.camera = self.from_the_front(room, size);
        self.stage.extractor.cut();
        // From the other side than the camera, so that folds and muscles have a shadow.
        let front = self.front();
        let to_sun = front + front.cross(Vec3::Y) * 0.6 + Vec3::Y * 1.1;
        let rotation = Quat::from_rotation_arc(Vec3::NEG_Z, -to_sun.normalize());
        self.world.set_spatial(self.sun, Spatial::D3(Transform3D { rotation, ..Transform3D::default() }));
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

    fn inset(&self, view: Rect) -> Option<SecondaryView> {
        let (low, high) = self.room.filter(|_| self.walker.is_some() && self.page == Page::Rig)?;
        let area = self.preview.area(view)?;
        // Arms and legs swing out of the box that the model has at rest.
        let more = (high - low) * 0.08;
        let eye = self.from_the_front((low - more + ASIDE, high + more + ASIDE), area.size());
        Some(SecondaryView { layer: self.preview.layer.get(), area, camera: eye.render_camera(), quality: Quality3D::Performance })
    }

    /// Glides to what is selected, or to all of the model.
    fn frame(&mut self, size: Vec2) {
        if let Some((low, high)) = self.editor.bounds(&self.place()).or(self.room) {
            // Of a finger there is still some of the hand to be seen.
            let more = Vec3::splat((high - low).max_element() * 0.5);
            self.stage.camera.frame(low - more, high + more, size);
        }
    }

    fn press(&mut self, ctx: &mut EventCtx, press: Press, track: Rect, x: f32) {
        if press == Press::Save {
            return ctx.emit(Action::Custom("engine:shortcut-save".into()));
        }
        if let Press::Page(page) = press {
            return self.turn_to(ctx, page);
        }
        if self.page != Page::Rig {
            return self.history(press == Press::Redo);
        }
        self.editor.press(press, track, x);
        if self.editor.is_sliding() {
            self.stage.hold();
            ctx.capture();
        }
    }

    fn let_go(&mut self, ctx: &mut EventCtx) {
        self.end_drag(false);
        self.is_captured = false;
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
                } else if self.page != Page::Rig {
                    return false;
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
                        let (place, sight) = (self.place(), self.stage.sight(view));
                        self.editor.click_at(at, &sight, &place);
                    }
                } else {
                    return false;
                }
            }
            InputEvent::Scroll(scroll) if self.page == Page::Rig && !view.contains(event.mouse) && !self.stage.is_held() => {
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
        if self.page != Page::Rig && down && event.modifiers.primary() && matches!(key, Key::Z | Key::Y) {
            self.history(key == Key::Y || event.modifiers.shift);
            return true;
        }
        if key == Key::Space && self.page != Page::Rig {
            self.stage.hand = down;
            return true;
        }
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
            _ if self.page != Page::Rig => return self.paged().is_some_and(|paged| paged.page.borrow_mut().key(key, event.modifiers)),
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

}

impl Drop for RigTab {
    fn drop(&mut self) {
        self.library.models.borrow_mut().need(self.stage.layer(), vec![]);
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
        self.editor.is_changed() || self.pages.iter().any(|(_, paged)| paged.page.borrow().is_changed())
    }

    fn files(&self) -> Vec<PathBuf> {
        let pages = self.pages.iter().flat_map(|(_, paged)| paged.page.borrow().unsaved());
        std::iter::once(self.editor.path()).chain(pages).collect()
    }

    fn has_changes_for(&self, file: &Path) -> bool {
        if self.editor.path() == file { self.editor.is_changed() } else { self.page_of(file).is_some() }
    }

    fn save(&mut self) -> Result<(), String> {
        self.end_drag(true);
        // One that can't be written doesn't keep the other from it.
        let pages = self.pages.iter().fold(Ok(()), |result, (_, paged)| result.and(paged.page.borrow_mut().save()));
        let files = self.editor.save()?;
        self.written(&files);
        pages
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        let mut files: Vec<_> = self.pages.iter().flat_map(|(_, paged)| paged.page.borrow_mut().asks()).collect();
        if self.editor.asks() {
            files.push(self.editor.path());
        }
        files
    }

    fn keep_mine(&mut self, file: &Path) -> Result<(), String> {
        if let Some(mut page) = self.page_of(file) {
            return page.keep_mine(file);
        }
        let files = self.editor.keep_mine()?;
        self.written(&files);
        Ok(())
    }

    fn take_other(&mut self, file: &Path) -> Result<(), String> {
        if let Some(mut page) = self.page_of(file) {
            return page.take_other(file);
        }
        self.editor.take_other()
    }

    fn save_as(&mut self, file: &Path, target: &Path) -> Result<(), String> {
        if let Some(mut page) = self.page_of(file) {
            return page.save_as(file, target);
        }
        self.editor.save_as(target)
    }

    fn history(&mut self, redo: bool) {
        self.end_drag(true);
        match self.paged() {
            Some(paged) => paged.page.borrow_mut().history(redo),
            None => self.editor.press(if redo { Press::Redo } else { Press::Undo }, Rect::default(), 0.0),
        }
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        self.editor.changed(files);
        self.pages.iter().for_each(|(_, paged)| paged.page.borrow_mut().files_changed(files));
    }

    fn learn(&mut self, names: &Index) {
        self.pages.iter().for_each(|(_, paged)| paged.page.borrow_mut().learn(names));
    }

    fn stands_for(&mut self, wearer: Option<&Wearer>) -> Option<Swap> {
        self.pages.iter().find_map(|(_, paged)| {
            let mut page = paged.page.borrow_mut();
            page.stands_for(wearer);
            page.take_swap()
        })
    }

    fn accepts_text(&self) -> bool {
        self.seen_page().is_some_and(Paged::accepts_text)
    }

    fn wants_tab(&self) -> bool {
        self.seen_page().is_some_and(Paged::has_keyboard)
    }

    fn cursor(&self) -> Option<Cursor> {
        self.seen_page()?.cursor()
    }

    fn tooltip_at(&self, _area: Rect, point: Vec2) -> Option<String> {
        if let Some(says) = self.seen_page().and_then(|page| page.tooltip_at(point)) {
            return Some(says);
        }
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
                models.need(self.stage.layer(), vec![self.model.clone()]);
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
        if self.pages.iter().fold(false, |waits, (_, paged)| paged.page.borrow_mut().poll() || waits) {
            ctx.redraw_after(LOADING);
        }
        let parts = layout(self.area);
        match self.pages.iter_mut().find(|(page, _)| *page == self.page) {
            Some((_, paged)) => paged.tick(ctx, dt, (&mut self.world, self.figure), [parts.left, parts.right]),
            None => self.walk(),
        }
        self.stage.advance(ctx, dt);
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
        // The panels have what they are pressed with or typed into, but not while the camera is moved.
        let view = layout(area).view;
        let is_free = !self.stage.is_held() && !self.drags;
        if is_free && self.paged().is_some_and(|paged| paged.event(ctx, event)) {
            return self.hover(view);
        }
        if self.page_event(ctx, event, view) {
            return ctx.consume();
        }
        self.hover(view);
        if self.pointer_event(ctx, event, area) || self.key_event(ctx, event, area) {
            return ctx.consume();
        }
        let about = self.editor.bounds(&self.place()).or(self.room).map(|(low, high)| (low + high) * 0.5);
        self.stage.event_in(ctx, event, layout(area).view, |_| about);
    }

    fn paint(&mut self, ctx: &mut Paint<'_>, area: Rect) {
        self.area = area;
        let view = layout(area).view;
        self.stage.paint_in(ctx, view);
        if let Some((_, paged)) = self.pages.iter().find(|(page, _)| *page == self.page) {
            let model = self.world.world_matrix(self.figure).map_or(Affine3A::IDENTITY, Affine3A::from);
            if self.room.is_some() {
                let shapes: Shapes = paged.page.borrow().shapes(ctx.theme, &model).into_iter().collect();
                shapes.paint_in(ctx.canvas, view, &self.stage.sight(view));
            }
            self.spots.clear();
            paint_page(ctx, area, self.page, &*paged.page.borrow(), &mut self.spots);
            return paged.paint(ctx);
        }
        let sight = self.stage.sight(view);
        let in_corner = |at: &Vec2| self.preview.area(view).is_some_and(|area| area.contains(*at));
        // The bones and colliders are where the model stands, not where it lies.
        let is_up = self.room.is_some() && self.falls.is_none();
        let pointer = self.pointer.filter(|at| is_up && view.contains(*at) && !in_corner(at) && !self.stage.is_held());
        if is_up {
            self.editor.paint_view(ctx, view, &sight, &self.place(), pointer);
        }
        self.preview.paint(ctx, view);
        if let Some((at, name)) = pointer.and_then(|at| Some((at, self.editor.hint_at(at, &sight, &self.place())?))) {
            note_beside(ctx.canvas, ctx.font, ctx.theme, at, &name, view);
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
