//! The Character Editor in the place of the scene: a world of its own with the model in it, the camera, and which click is for whom.
//! What there is to edit is in [`RigEditor`] for the page Rig, and in a [`PageModel`](super::page::PageModel) for each of the others.

use std::cell::{RefCell, RefMut};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glam::{Affine3A, Quat, Vec2, Vec3, vec2, vec3};
use horizon::Frame;
use horizon::assets3d::AssetPath;
use horizon::components3d::{Anatomy, Animator3D, BlockKind3D, Collider3D, DirectionalLight3D, Environment3D, Material3D, Mesh3D, PrototypeBlock3D, Quality3D, Ragdoll3D, RagdollState3D, worn};
use horizon::graphics::Card;
use horizon::nature::Weather;
use horizon::render3d::hair::HairRegion;
use horizon::render3d::{Pick3D, PickAnswer, PickTicket, Stats3D};
use horizon::scene::{ComponentId, EntityId, Spatial, Transform3D, World};
use horizon::scene_view::{CLICK, LOADING, SWAYING, SceneView, SecondaryView, Steering, ViewCamera, wake};
use horizon_core::Rect;
use horizon_core::diagnostics::SlowRender;
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase, ScrollUnit};
use horizon_ui::look::parts::empty_view;
use horizon_ui::overlay::{Form, Plate, PlateCorner, SceneOverlay, Shape, paint_reference};
use horizon_ui::pane::{Pane, Panes};
use horizon_ui::{Action, Cursor, EventCtx, Paint};

use super::super::file_editor::FileEditor;
use super::super::library3d::Library3D;
use super::super::material3d::PreviewOn;
use super::super::ROW;
use super::super::EngineWorkspaceView;
use super::super::project_names::Index;
use super::desk::{BarNow, Desk, Facing, MotionNow, RigTools, Room, ViewNow, Want, is_plain};
use super::hair::HairPage;
use super::material_tab::block;
use super::motion::{HEAVY_RAIN, Light, Motion};
use super::outfit::Outfit;
use super::page::{GuideHandle, Look, Page, PageModel, Paged, StrandLook};
use super::panel::{Layout, Needs, layout, paint_lines};
use super::preview::Preview;
use super::{Press, RigEditor, Spot, Stage, Swap, Wearer};

/// Where the one that walks is. So far away it is smaller than a pixel in the viewport, and still stands exactly.
const ASIDE: Vec3 = Vec3::new(2000.0, 0.0, 0.0);
/// How high a ragdoll falls from, against the height of the model, and how fast it goes to the front, in metres a second.
const DROP: f32 = 0.3;
const SHOVE: f32 = 0.6;
/// Seconds of a tick of the world, as in a game.
const TICK: f32 = 1.0 / 60.0;
/// Seconds in which hair and skirts come to rest after something was put on or moved.
const SETTLES: f32 = 1.5;
/// Seconds of a round of a figure that turns.
const ROUND: f32 = 12.0;
/// The field of view on the pages with a whole figure, in degrees. A wider one makes the head large and the legs short.
const FIELD: f32 = 32.0;
/// How much of the viewport's height a figure fills, and how wide one is at most with its arms down, against its height.
const FILLS: f32 = 0.88;
const ARMS_DOWN: f32 = 0.55;

#[derive(Clone, Copy)]
enum HairPickFor {
    Hover,
    Start(Modifiers),
    Drag,
}

struct AltOrbit {
    press: Event,
    movement: Option<Event>,
    release: Option<Event>,
}

#[derive(Default)]
struct HairPointer {
    next: Option<(Vec2, HairPickFor)>,
    waits: Option<(PickTicket, Vec2, HairPickFor)>,
    last_hover: Option<Vec2>,
    released: bool,
    release_at: Option<Vec2>,
    orbit: Option<AltOrbit>,
}

pub(in super::super) struct RigTab {
    /// The file of the model, and its path in the project.
    path: PathBuf,
    model: String,
    asset: AssetPath,
    pub(super) library: Rc<Library3D>,
    pub(super) editor: RigEditor,
    pub(super) page: Page,
    outfit_opened: bool,
    outfit_shell_frame: bool,
    /// All pages but the one of the rig.
    pub(super) pages: Vec<(Page, Paged)>,
    /// The bars that all pages have, and which of the panes has the keys.
    pub(super) desk: Desk,
    keys: Panes,
    pub(super) motion: Motion,
    /// The light and the weather that the world has.
    lit: Option<(Light, usize, usize)>,
    weather: Option<ComponentId>,
    /// What lets the figure move, on every page but the one of the rig.
    animator: Option<ComponentId>,
    /// How long the world goes on for what still swings, and the seconds that no tick had yet.
    settles: f32,
    rest: f32,
    /// How far the figure has turned, in radians, while it does.
    turned: Option<f32>,
    /// The side that somebody chose to look from, with the angles of the camera there.
    faces: Option<(Facing, Vec2)>,
    /// The camera of the page of the rig while another one is in front, and the one of the others meanwhile.
    other_eye: Option<(Page, ViewCamera)>,
    /// Reframes the Hair page when its groom first arrives.
    frames_hair: bool,
    /// The saved state is shown as long as the key is down.
    holds_compare: bool,
    /// The page in front has the drag in the viewport.
    drags: bool,
    /// The pointer was captured for it, and still is after a drag that ended before the button went up.
    is_captured: bool,
    /// Where it was painted last.
    area: Rect,
    pub(super) stage: SceneView,
    pub(super) world: World,
    figure: EntityId,
    object: EntityId,
    object_shape: BlockKind3D,
    shown_object: Option<(u64, BlockKind3D)>,
    pub(super) sun: EntityId,
    sky: EntityId,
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
    /// What the renderer was asked about the pointer and whether that was a click, and where it is to be asked next.
    asked: Option<(PickTicket, bool)>,
    asks_at: Option<(Vec2, bool)>,
    hair_pointer: HairPointer,
    hair_stats: Stats3D,
    is_waiting: bool,
    window_in_front: bool,
}

/// The panes of the page in front, in the order in which Tab goes through them.
fn panes<'a>(desk: &'a mut Desk, pages: &'a mut [(Page, Paged)], page: Page) -> Vec<&'a mut Pane> {
    let [bar, sides, looks, motion] = desk.panes();
    match pages.iter_mut().find(|(own, _)| *own == page).map(|(_, paged)| paged.panes()) {
        Some([left, cards, right]) => vec![bar, left, sides, looks, motion, cards, right],
        None => vec![bar, sides, looks, motion],
    }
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
        let object = world.spawn("Material preview");
        let object_shape = BlockKind3D::Sphere;
        world.add(object, block(object_shape, 0.5));
        world.set_entity_enabled(object, false);
        let mut stage = SceneView::new(&library.meshes).with_steering(Steering::EDIT);
        library.models.borrow_mut().need(stage.layer(), vec![model.clone()]);
        // It goes to where the front of the model is seen, which only the bones say.
        stage.camera = ViewCamera::towards(Vec3::new(1.5, 1.6, 3.0), Vec3::Y);
        Ok(Self {
            path: path.to_owned(),
            editor: RigEditor::new(&library.root, &model),
            page: Page::default(),
            outfit_opened: false,
            outfit_shell_frame: false,
            pages: vec![
                (Page::Hair, Paged::new(Rc::new(RefCell::new(HairPage::new(library.root.clone(), &model))))),
                (Page::Outfit, Paged::new(Rc::new(RefCell::new(Outfit::new(library.root.clone(), library.cooks().clone(), asset.clone()))))),
            ],
            desk: Desk::default(),
            keys: Panes::new(),
            motion: Motion::default(),
            lit: None,
            weather: None,
            animator: None,
            settles: 0.0,
            rest: 0.0,
            turned: None,
            faces: None,
            other_eye: None,
            frames_hair: false,
            holds_compare: false,
            drags: false,
            is_captured: false,
            area: Rect::default(),
            model,
            asset,
            library,
            stage,
            world,
            figure,
            object,
            object_shape,
            shown_object: None,
            sun,
            sky,
            walker: None,
            falls: None,
            preview: Preview::default(),
            room: None,
            shown: None,
            spots: vec![],
            pointer: None,
            pressed: None,
            asked: None,
            asks_at: None,
            hair_pointer: HairPointer::default(),
            hair_stats: Stats3D::default(),
            is_waiting: true,
            window_in_front: true,
        })
    }

    fn needs(&self) -> Needs {
        match self.seen_page() {
            None => Needs::Panels,
            Some(paged) if paged.page.borrow().has_cards() => Needs::Cards,
            Some(_) => Needs::Motion,
        }
    }

    pub(super) fn room(&self, area: Rect) -> Layout {
        layout(area, self.needs())
    }

    fn all_panes(&self) -> Vec<&Pane> {
        let [bar, sides, looks, motion] = self.desk.all();
        match self.seen_page().map(Paged::all) {
            Some([left, cards, right]) => vec![bar, left, sides, looks, motion, cards, right],
            None => vec![bar, sides, looks, motion],
        }
    }

    /// The page in front, but for the one of the rig.
    fn paged(&mut self) -> Option<&mut Paged> {
        self.pages.iter_mut().find(|(page, _)| *page == self.page).map(|(_, paged)| paged)
    }

    pub(super) fn seen_page(&self) -> Option<&Paged> {
        self.pages.iter().find(|(page, _)| *page == self.page).map(|(_, paged)| paged)
    }

    /// The one that writes this file.
    fn page_of(&self, file: &Path) -> Option<RefMut<'_, dyn PageModel + 'static>> {
        let mut pages = self.pages.iter().map(|(_, paged)| paged.page.borrow_mut());
        pages.find(|page| page.unsaved().iter().any(|own| own == file))
    }

    fn look(&self, at: Vec2, view: Rect) -> Look {
        let (handle, held_pose) = if let Some(paged) = self.seen_page() {
            let page = paged.page.borrow();
            let sight = self.stage.sight(view);
            let held = page.held_strand().and_then(|strand| self.stage.extractor.strand_pose_of(self.figure, strand));
            let point = self.posed_handles(&*page).filter_map(|(handle, pose)| {
                let place = sight.on_screen(pose.transform_point3(handle.place))?;
                let gap = place.distance_squared(at);
                (gap <= 100.0).then_some((gap, (handle, pose)))
            }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, hit)| hit);
            (point, held)
        } else {
            (None, None)
        };
        Look {
            ray: self.stage.ray(at, view),
            ahead: self.stage.camera.ahead(),
            model: self.place(),
            pick_strands: self.page == Page::Hair,
            strand: None,
            handle,
            held_pose,
        }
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
        if self.page == Page::Hair {
            return self.hair_event(ctx, event, view);
        }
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
                    if !self.has_picks() {
                        return false;
                    }
                    self.pressed = Some(p.position);
                    ctx.capture();
                    ctx.focus();
                    return true;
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

    fn hair_event(&mut self, ctx: &mut EventCtx, event: &Event, view: Rect) -> bool {
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left
                && view.contains(p.position) && !self.stage.hand && !self.stage.is_held() && self.room.is_some() =>
            {
                self.hair_pointer.next = Some((p.position, HairPickFor::Start(event.modifiers)));
                self.hair_pointer.orbit = event.modifiers.alt.then(|| AltOrbit { press: event.clone(), movement: None, release: None });
                self.hair_pointer.released = false;
                self.hair_pointer.release_at = None;
                self.is_captured = true;
                ctx.capture();
                ctx.focus();
            }
            InputEvent::Pointer(p) if self.is_captured && p.phase == Phase::Move => {
                if let Some(orbit) = &mut self.hair_pointer.orbit {
                    orbit.movement = Some(event.clone());
                }
                if self.drags && view.contains(p.position) {
                    self.hair_pointer.next = Some((p.position, HairPickFor::Drag));
                }
            }
            InputEvent::Pointer(p) if self.is_captured && p.button == MouseButton::Left && p.phase == Phase::Cancel => {
                self.let_go(ctx);
            }
            InputEvent::Pointer(p) if self.is_captured && p.button == MouseButton::Left && p.phase == Phase::Up => {
                if let Some(orbit) = &mut self.hair_pointer.orbit {
                    orbit.release = Some(event.clone());
                }
                self.hair_pointer.released = true;
                self.hair_pointer.release_at = view.contains(p.position).then_some(p.position);
                self.is_captured = false;
                if self.drags {
                    if view.contains(p.position) {
                        self.hair_pointer.next = Some((p.position, HairPickFor::Drag));
                    } else {
                        self.end_drag(true);
                    }
                }
                ctx.release();
            }
            InputEvent::Key { key: Key::Escape, down: true, .. } if self.is_captured || self.drags => self.let_go(ctx),
            _ => return false,
        }
        true
    }

    fn posed_handles(&self, page: &dyn PageModel) -> impl Iterator<Item = (GuideHandle, Affine3A)> + '_ {
        page.guide_handles().into_iter().filter_map(move |handle| {
            self.stage.extractor.strand_pose_of(self.figure, handle.strand).map(|pose| (handle, pose))
        })
    }

    fn paint_hair_region(&self, ctx: &mut Paint<'_>, page: &dyn PageModel, view: Rect) -> Option<(Vec2, String)> {
        let region = page.selected_region()?;
        let (edge, fill) = horizon_ui::Theme::preview_group(region);
        let sight = self.stage.sight(view);
        let camera = &self.stage.camera;
        // The union of nearby visible samples follows the hair without bridging the face or independent locks.
        const STEP: f32 = 6.0;
        const SIDES: [((i32, i32), (f32, f32), (f32, f32)); 4] = [
            ((-1, 0), (0.0, 0.0), (0.0, STEP)),
            ((1, 0), (STEP, 0.0), (STEP, STEP)),
            ((0, -1), (0.0, 0.0), (STEP, 0.0)),
            ((0, 1), (0.0, STEP), (STEP, STEP)),
        ];
        let mut cells = BTreeSet::new();
        let mut top: Option<Vec2> = None;
        for sample in page.region_points() {
            let Some(pose) = self.stage.extractor.strand_pose_of(self.figure, sample.strand) else { continue };
            let place = pose.transform_point3(sample.place);
            let towards = if camera.is_orthographic { -camera.ahead() } else { camera.position - place };
            if !page.shows_region_sample(sample.place, pose.inverse().transform_vector3(towards)) {
                continue;
            }
            let Some(screen) = sight.on_screen(place).filter(|screen| view.contains(*screen)) else { continue };
            if top.is_none_or(|top| screen.y < top.y) {
                top = Some(screen);
            }
            let center = ((screen.x / STEP).floor() as i32, (screen.y / STEP).floor() as i32);
            for y in -2i32..=2 {
                for x in -2i32..=2 {
                    if x.abs() + y.abs() <= 3 {
                        cells.insert((center.0 + x, center.1 + y));
                    }
                }
            }
        }
        ctx.canvas.clipped(view, |canvas| {
            for &(x, y) in &cells {
                let at = vec2(x as f32, y as f32) * STEP;
                canvas.fill_rect(Rect::from_min_size(at, Vec2::splat(STEP)), fill);
                for ((dx, dy), (from_x, from_y), (to_x, to_y)) in SIDES {
                    if !cells.contains(&(x + dx, y + dy)) {
                        canvas.line(at + vec2(from_x, from_y), at + vec2(to_x, to_y), 1.5, edge);
                    }
                }
            }
        });
        Some((top? + vec2(0.0, -12.0), HairRegion::ALL[region].name().to_owned()))
    }

    fn strand_of(&self, hit: &Pick3D) -> Option<StrandLook> {
        (self.stage.extractor.entity_at(hit)? == self.figure).then_some(())?;
        let pose = self.stage.extractor.strand_pose(hit)?;
        let at = hit.strand?;
        let root = horizon::render3d::StrandAt { number: at.number, along: 0.0 };
        let root_pose = self.stage.extractor.strand_pose_of(self.figure, root).unwrap_or(pose);
        (pose.is_finite() && root_pose.is_finite()).then_some(StrandLook { at, position: hit.position, pose, root_pose })
    }

    fn look_at_strand(&mut self, ctx: &mut EventCtx, view: Rect) {
        if let Some((ticket, at, reason)) = self.hair_pointer.waits {
            let strand = match self.stage.extractor.picked(ticket) {
                PickAnswer::Pending => return ctx.redraw(),
                PickAnswer::Nothing => None,
                PickAnswer::Hit(hit) => self.strand_of(&hit),
            };
            self.hair_pointer.waits = None;
            self.apply_strand_pick(ctx, at, view, reason, strand);
            ctx.redraw();
        }
        if let Some((at, reason)) = self.hair_pointer.next.take() {
            self.hair_pointer.waits = Some((self.stage.pick(at, view), at, reason));
            ctx.redraw();
        }
    }

    fn apply_strand_pick(&mut self, ctx: &mut EventCtx, at: Vec2, view: Rect, reason: HairPickFor, strand: Option<StrandLook>) {
        let mut look = self.look(at, view);
        look.strand = strand;
        match reason {
            HairPickFor::Hover if self.pointer == Some(at) && !self.is_captured && !self.drags => {
                if let Some(page) = self.paged() {
                    page.page.borrow_mut().hover(Some(&look));
                }
            }
            HairPickFor::Start(held) => {
                self.drags = self.paged().is_some_and(|page| page.page.borrow_mut().grab(&look, held));
                if let Some(orbit) = self.hair_pointer.orbit.take() && !self.drags {
                    self.is_captured = false;
                    self.hair_pointer = HairPointer::default();
                    let about = self.editor.bounds(&self.place()).or(self.room).map(|(low, high)| (low + high) * 0.5);
                    self.stage.event_in(ctx, &orbit.press, view, |_| about);
                    for event in orbit.movement.iter().chain(orbit.release.iter()) {
                        self.stage.event_in(ctx, event, view, |_| about);
                    }
                    return;
                }
                if self.hair_pointer.released {
                    if self.drags && let Some(there) = self.hair_pointer.release_at.filter(|there| *there != at) {
                        self.hair_pointer.next = Some((there, HairPickFor::Drag));
                    } else {
                        self.end_drag(true);
                    }
                } else if self.drags && let Some(there) = self.pointer.filter(|there| *there != at && view.contains(*there)) {
                    self.hair_pointer.next = Some((there, HairPickFor::Drag));
                }
            }
            HairPickFor::Drag if self.drags => {
                if let Some(page) = self.paged() {
                    page.page.borrow_mut().drag(&look);
                }
                if self.hair_pointer.released && self.hair_pointer.next.is_none() {
                    self.end_drag(true);
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(super) fn supply_strand_pick(&mut self, ctx: &mut EventCtx, view: Rect, strand: Option<StrandLook>) {
        let (at, reason) = self.hair_pointer.next.take().unwrap();
        self.apply_strand_pick(ctx, at, view, reason, strand);
    }

    /// Says to the page where the pointer is.
    fn hover(&mut self, view: Rect) {
        let is_free = !self.drags && !self.stage.is_held() && self.room.is_some() && self.keys.over().is_none();
        let at = self.pointer.filter(|at| is_free && view.contains(*at));
        if self.page == Page::Hair {
            if self.drags || self.is_captured || self.hair_pointer.waits.is_some_and(|(_, _, why)| !matches!(why, HairPickFor::Hover)) {
                return;
            }
            if let Some(at) = at {
                let moves = self.motion.plays || self.motion.blows() || self.turned.is_some() || self.settles > 0.0;
                if (self.hair_pointer.last_hover != Some(at) || moves) && self.hair_pointer.next.is_none() {
                    self.hair_pointer.next = Some((at, HairPickFor::Hover));
                    self.hair_pointer.last_hover = Some(at);
                }
            } else {
                self.hair_pointer.last_hover = None;
                if let Some(page) = self.paged() {
                    page.page.borrow_mut().hover(None);
                }
            }
            return;
        }
        let look = at.map(|at| self.look(at, view));
        if !self.drags
            && let Some(paged) = self.paged()
        {
            paged.page.borrow_mut().hover(look.as_ref());
        }
        if !self.has_picks() {
            self.asks_at = None;
        } else if look.is_none() {
            self.asks_at = self.asks_at.filter(|(_, is_click)| *is_click);
            self.asked = self.asked.filter(|(_, is_click)| *is_click);
            self.found(None, false);
        } else if let Some(at) = self.pointer
            && !self.asks_at.is_some_and(|(_, is_click)| is_click)
        {
            self.asks_at = Some((at, false));
        }
    }

    fn has_picks(&self) -> bool {
        self.seen_page().is_some_and(|paged| paged.page.borrow().has_picks())
    }

    fn found(&self, part: Option<ComponentId>, is_click: bool) {
        if let Some(paged) = self.seen_page() {
            paged.page.borrow_mut().found(part, is_click);
        }
    }

    /// Hears what is under the pointer, and asks again if it has moved meanwhile. A question at a time is enough.
    fn look_under(&mut self, ctx: &mut EventCtx, view: Rect) {
        if self.page == Page::Hair {
            self.look_at_strand(ctx, view);
            return;
        }
        if let Some((ticket, is_click)) = self.asked {
            let part = match self.stage.extractor.picked(ticket) {
                PickAnswer::Pending => return ctx.redraw(),
                PickAnswer::Nothing => None,
                PickAnswer::Hit(hit) => self.stage.extractor.garment_at(&hit),
            };
            self.asked = None;
            self.found(part, is_click);
            ctx.redraw();
        }
        if let Some((at, is_click)) = self.asks_at.take() {
            self.asked = Some((self.stage.pick(at, view), is_click));
            ctx.redraw();
        }
    }

    pub(super) fn turn_to(&mut self, ctx: &mut EventCtx, page: Page) {
        if self.page == page {
            return;
        }
        self.let_go(ctx);
        (self.asked, self.asks_at) = (None, None);
        // It stands on every page but the one with the ragdoll.
        if self.editor.is_simulating() {
            self.editor.press(Press::Simulate, Rect::default(), 0.0);
        }
        self.compare(false);
        self.keys.go(ctx, None, &mut panes(&mut self.desk, &mut self.pages, self.page));
        if let Some((_, left)) = self.pages.iter_mut().find(|(page, _)| *page == self.page) {
            left.leave(&mut self.world, self.figure);
        }
        if self.page == Page::Hair && page != Page::Outfit
            && let Some((_, outfit)) = self.pages.iter_mut().find(|(page, _)| *page == Page::Outfit)
        {
            outfit.leave(&mut self.world, self.figure);
        }
        let before = std::mem::replace(&mut self.page, page);
        if before == Page::Outfit {
            self.outfit_shell_frame = false;
        }
        if page == Page::Outfit && !std::mem::replace(&mut self.outfit_opened, true) {
            self.outfit_shell_frame = true;
            ctx.redraw_after(LOADING);
        }
        self.frames_hair = page == Page::Hair;
        if let Some(room) = self.room {
            self.turned = None;
            let size = self.room(self.area).view.size();
            let other = self.other_eye.take();
            let there = match other {
                Some((known, eye)) if known == page && page != Page::Hair => eye,
                Some((Page::Rig, eye)) if before != Page::Rig => {
                    self.other_eye = Some((Page::Rig, eye));
                    self.eye_at(Facing::Front, size)
                }
                _ if page == Page::Rig => self.from_the_front(room, size),
                _ => self.eye_at(Facing::Front, size),
            };
            if page != Page::Rig {
                self.faces = Some((Facing::Front, there.angles));
            }
            let left = std::mem::replace(&mut self.stage.camera, there);
            if before == Page::Rig || page == Page::Rig {
                self.other_eye = Some((before, left));
            }
            self.stage.extractor.cut();
        }
        ctx.redraw();
    }

    fn page_bounds(&self) -> Option<(Vec3, Vec3)> {
        self.seen_page().and_then(|paged| paged.page.borrow().bounds())
    }

    /// An eye that fits what the page is editing.
    fn eye_along(&self, angles: Vec2, size: Vec2) -> ViewCamera {
        let bounds = self.page_bounds();
        let Some((low, high)) = bounds.or(self.room) else {
            let mut eye = self.stage.camera.clone();
            (eye.angles, eye.fov) = (angles, FIELD);
            return eye;
        };
        let tall = high.y - low.y;
        // The arms of a model without a clip are out to the sides.
        let limit = if bounds.is_none() && self.motion.chosen() > 0 { tall * ARMS_DOWN } else { f32::MAX };
        let wide = (high - low).with_y(0.0).max_element().min(limit);
        let aspect = size.x / size.y.max(1.0);
        let half = (FIELD.to_radians() * 0.5).tan() * FILLS;
        let away = tall.max(wide / aspect.max(0.1)) * 0.5 / half + (high.z - low.z).min(wide) * 0.5;
        let middle = (low + high) * 0.5;
        let mut eye = ViewCamera::towards(middle + Vec3::Z * away, middle);
        (eye.angles, eye.fov, eye.speed) = (angles, FIELD, (tall * 0.4).clamp(0.05, 20.0));
        eye.position = middle - eye.ahead() * away;
        eye
    }

    fn eye_at(&self, facing: Facing, size: Vec2) -> ViewCamera {
        let front = self.front();
        let from = match facing {
            Facing::Front | Facing::Top => front,
            Facing::Side => -front.cross(Vec3::Y),
            Facing::Back => -front,
        };
        let pitch = if facing == Facing::Top { -std::f32::consts::FRAC_PI_2 } else { 0.0 };
        self.eye_along(vec2((from.x).atan2(from.z), pitch), size)
    }

    fn look_from(&mut self, facing: Facing) {
        self.turned = None;
        self.hair_pointer.last_hover = None;
        self.stage.camera = self.eye_at(facing, self.room(self.area).view.size());
        self.stage.extractor.cut();
        self.faces = Some((facing, self.stage.camera.angles));
    }

    /// Shows what the files have in place of the changes, or the changes again.
    fn compare(&mut self, shows_saved: bool) {
        self.holds_compare = false;
        if let Some(paged) = self.paged() {
            paged.page.borrow_mut().compare(shows_saved);
        }
    }

    /// Does what somebody asked for with one of the bars.
    fn grant(&mut self, ctx: &mut EventCtx) {
        for want in self.desk.take() {
            ctx.redraw();
            match want {
                Want::Page(page) => self.turn_to(ctx, page),
                Want::Back => {
                    if let Some(paged) = self.paged() {
                        paged.page.borrow_mut().go_back();
                    }
                }
                Want::Rig(press) => self.editor.press(press, Rect::default(), 0.0),
                Want::Undo | Want::Redo => self.history(want == Want::Redo),
                Want::Compare => {
                    let is_on = self.seen_page().and_then(|paged| paged.page.borrow().compares());
                    self.compare(is_on == Some(false));
                }
                Want::Save => ctx.emit(Action::Custom("engine:shortcut-save".into())),
                Want::Look(facing) => self.look_from(facing),
                Want::Shape(shape) => self.object_shape = shape,
                Want::PreviewOn(on) => {
                    if let Some(paged) = self.paged() {
                        paged.page.borrow_mut().set_preview_on(on);
                    }
                }
                Want::HairOverlay(overlay) => {
                    if let Some(paged) = self.seen_page() {
                        paged.page.borrow_mut().toggle_hair_overlay(overlay);
                    }
                }
                Want::Turn => self.turned = if self.turned.is_some() { None } else { Some(0.0) },
                Want::View(view) => self.stage.debug = view,
                Want::Quality(quality) => self.stage.quality = quality,
                Want::Play => self.motion.plays = !self.motion.plays,
                Want::Clip(at) => self.motion.choose(at),
                Want::Moment(moment) => self.motion.go_to(moment),
                Want::Light(light) => self.motion.light = light,
                Want::Wind(at) => self.motion.wind = at,
                Want::Rain(at) => self.motion.rain = at,
                Want::Distance(away) => {
                    let bounds = self.page_bounds().or(self.room);
                    let eye = &mut self.stage.camera;
                    if let Some((low, high)) = bounds {
                        let mut moved = ViewCamera::towards(Vec3::Z * away, Vec3::ZERO);
                        (moved.speed, moved.fov, moved.angles) = (eye.speed, eye.fov, eye.angles);
                        moved.position = (low + high) * 0.5 - moved.ahead() * away;
                        *eye = moved;
                        self.stage.extractor.cut();
                    }
                }
            }
            self.settles = SETTLES;
        }
    }

    /// Says to the bars how it stands.
    fn tell(&mut self) {
        let of_rig = self.seen_page().is_none();
        let model = self.model.rsplit('/').next().unwrap_or(&self.model);
        let mut bar = BarNow { page: self.page, title: model.to_owned(), is_changed: self.is_unsaved(), ..BarNow::default() };
        let mut preview = None;
        if let Some(paged) = self.seen_page() {
            let page = paged.page.borrow();
            (bar.steps, bar.compares, bar.back) = (page.steps(), page.compares(), page.back());
            preview = page.preview_on();
            if self.page == Page::Hair && page.is_changed() {
                bar.title = format!("{} / edited", page.title());
            } else if bar.back.is_some() {
                bar.title = page.title();
            }
        } else if let Some(edit) = self.editor.edit() {
            bar.steps = [edit.can_undo(), edit.can_redo()];
            let is_mapped_by_hand = !edit.file().bones.is_empty();
            bar.rig = Some(RigTools { stage: self.editor.stage, is_mirrored: self.editor.mirror, is_mapped_by_hand });
        }
        let eye = &self.stage.camera;
        let facing = self.faces.filter(|(_, angles)| *angles == eye.angles).map(|(facing, _)| facing);
        let waits = || self.editor.wrong.clone().unwrap_or_else(|| format!("Loading {model}"));
        let says = if self.room.is_some() { String::new() } else { waits() };
        let view = ViewNow {
            says,
            facing,
            facing_tools: true,
            shape: self.shown_object.is_some().then_some(self.object_shape),
            preview,
            turns: self.turned.is_some(),
            view: self.stage.debug,
            quality: self.stage.quality,
            hair_buttons: self.seen_page().and_then(|paged| paged.page.borrow().hair_buttons()),
            ..ViewNow::default()
        };
        let mut motion = MotionNow::default();
        if !of_rig {
            let middle = self.page_bounds().or(self.room).map_or(Vec3::ZERO, |(low, high)| (low + high) * 0.5);
            motion = MotionNow {
                plays: self.motion.plays,
                clips: self.motion.names(),
                clip: self.motion.chosen(),
                moment: self.motion.moment(),
                seconds: self.motion.clip().map_or(0.0, |(_, seconds)| seconds),
                light: self.motion.light,
                wind: self.motion.wind,
                rain: self.motion.rain,
                distance: (eye.position.distance(middle) * 10.0).round() as u32,
                is_still: false,
            };
        }
        self.desk.tell(bar, view, motion);
    }

    /// The light, the weather and the clip that the page in front has, and the time that goes by for them. Whether something moves.
    fn go_on(&mut self, dt: f32) -> bool {
        let rain = self.seen_page().and_then(|paged| paged.page.borrow_mut().take_preview_rain());
        if let Some(rain) = rain {
            self.motion.rain = if rain { HEAVY_RAIN } else { 0 };
        }
        if self.room.is_none() {
            return false;
        }
        let is_page = self.page != Page::Rig;
        let lit = if is_page { (self.motion.light, self.motion.wind, self.motion.rain) } else { Default::default() };
        if self.lit.replace(lit) != Some(lit) {
            let (rotation, sun) = lit.0.sun(self.front());
            self.world.set_spatial(self.sun, Spatial::D3(Transform3D { rotation, ..Transform3D::default() }));
            if let Some(own) = self.world.get_mut::<DirectionalLight3D>(self.sun) {
                *own = sun;
            }
            if let Some(before) = self.weather.take() {
                self.world.remove(before);
            }
            let weather: Option<Weather> = self.motion.weather().filter(|_| is_page);
            self.weather = weather.and_then(|weather| self.world.add(self.sky, weather));
        }
        if !is_page {
            if let Some(animator) = self.animator.take() {
                self.world.remove(animator);
                self.world.set_spatial(self.figure, Spatial::D3(Transform3D::default()));
            }
            return false;
        }
        if self.animator.is_none() {
            self.animator = self.world.add(self.figure, Animator3D::default());
            self.settles = SETTLES;
        }
        let is_seen = self.window_in_front;
        let moves = is_seen && (self.motion.plays || self.motion.blows() || self.turned.is_some() || self.settles > 0.0);
        if !moves {
            return false;
        }
        let dt = dt.min(0.1);
        self.settles = (self.settles - dt).max(0.0);
        self.motion.go_on(dt);
        if let Some(turned) = &mut self.turned {
            *turned = (*turned + dt * std::f32::consts::TAU / ROUND) % std::f32::consts::TAU;
        }
        let rotation = Quat::from_rotation_y(self.turned.unwrap_or(0.0));
        self.world.set_spatial(self.figure, Spatial::D3(Transform3D { rotation, ..Transform3D::default() }));
        if self.shown_object.is_some() {
            let position = self.room.map_or(Vec3::ZERO, |(low, high)| (low + high) * 0.5);
            self.world.set_spatial(self.object, Spatial::D3(Transform3D { position, rotation, ..Transform3D::default() }));
        }
        self.rest += dt;
        while self.rest >= TICK {
            self.rest -= TICK;
            self.world.fixed_update(TICK);
        }
        // A tick of the world lets the clip go on too, and only the slider says where it is.
        if let Some(animator) = self.world.get_mut::<Animator3D>(self.figure) {
            let clip = self.motion.clip();
            animator.try_on(clip.map(|(clip, _)| clip.clone()));
            animator.set_time(clip.map_or(0.0, |(_, seconds)| seconds));
        }
        true
    }

    fn show_material_object(&mut self) {
        let object = self.room.and_then(|_| self.seen_page()).and_then(|paged| {
            let page = paged.page.borrow();
            (page.preview_problem().is_none() && matches!(page.preview_on(), Some((PreviewOn::Object, _))))
                .then(|| (page.revision(), self.object_shape))
        });
        let old = std::mem::replace(&mut self.shown_object, object);
        if old == object {
            return;
        }
        if old.is_some() != object.is_some() {
            self.world.set_entity_enabled(self.figure, object.is_none());
            self.world.set_entity_enabled(self.object, object.is_some());
            self.stage.extractor.cut();
        }
        let Some((_, kind)) = object else { return };
        let material = self.seen_page().and_then(|paged| paged.page.borrow().preview_object());
        let (Some(material), Some((low, high))) = (material, self.room) else { return };
        let shape = block(kind, (high.y - low.y) * 0.55);
        if old.is_none() {
            self.world.set_spatial(self.object, Spatial::D3(Transform3D::at((low + high) * 0.5)));
        }
        if self.world.get::<PrototypeBlock3D>(self.object) != Some(&shape)
            && let Some(there) = self.world.get_mut::<PrototypeBlock3D>(self.object)
        {
            *there = shape;
        }
        match self.world.get::<Material3D>(self.object) {
            Some(there) if *there == material => {}
            Some(_) => {
                if let Some(there) = self.world.get_mut::<Material3D>(self.object) {
                    *there = material;
                }
            }
            None => { self.world.add(self.object, material); }
        }
    }

    /// Where the figure is in the window.
    fn on_screen(&self, view: Rect) -> Rect {
        let Some((low, high)) = self.room else { return view };
        let (sight, place) = (self.stage.sight(view), self.place());
        let middle = (low + high) * 0.5;
        let wide = ((high - low).with_y(0.0).max_element() * 0.5).min((high.y - low.y) * ARMS_DOWN * 0.5);
        let corner = |at: usize| {
            let side = |bit: usize| if at & bit == 0 { -wide } else { wide };
            sight.on_screen(place.transform_point3(vec3(middle.x + side(1), if at & 4 == 0 { low.y } else { high.y }, middle.z + side(2))))
        };
        let corners: Option<Vec<Vec2>> = (0..8).map(corner).collect();
        let Some(corners) = corners else { return view };
        let (least, most) = corners.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(least, most), at| (least.min(*at), most.max(*at)));
        Rect::from_min_size(least, most - least)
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
        if let Some(rig) = &self.editor.rig {
            self.motion.learn(rig);
        }
        if self.page == Page::Rig {
            self.stage.camera = self.from_the_front(room, size);
        } else {
            self.stage.camera = self.eye_at(Facing::Front, size);
            self.faces = Some((Facing::Front, self.stage.camera.angles));
        }
        self.stage.extractor.cut();
        self.go_on(0.0);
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
        if self.page != Page::Rig {
            self.stage.camera = self.eye_along(self.stage.camera.angles, size);
            return self.stage.extractor.cut();
        }
        if let Some((low, high)) = self.editor.bounds(&self.place()).or(self.room) {
            // Of a finger there is still some of the hand to be seen.
            let more = Vec3::splat((high - low).max_element() * 0.5);
            self.stage.camera.frame(low - more, high + more, size);
        }
    }

    fn press(&mut self, ctx: &mut EventCtx, press: Press, track: Rect, x: f32) {
        self.editor.press(press, track, x);
        if self.editor.is_sliding() {
            self.stage.hold();
            ctx.capture();
        }
    }

    fn let_go(&mut self, ctx: &mut EventCtx) {
        self.end_drag(false);
        self.is_captured = false;
        self.hair_pointer = HairPointer::default();
        self.editor.let_go();
        self.stage.let_go();
        self.pressed = None;
        ctx.release();
    }

    /// What the pointer does with the panels, the preview and the bones. Whether the event was for them.
    fn pointer_event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) -> bool {
        let view = self.room(area).view;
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
                    if self.page != Page::Rig {
                        self.asks_at = Some((at, true)).filter(|_| p.phase == Phase::Up);
                    } else if p.phase == Phase::Up && self.falls.is_none() {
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
        if key == Key::C && !down && self.holds_compare {
            self.compare(false);
            return true;
        }
        // A letter that somebody types is no shortcut.
        if self.accepts_text() && is_plain(event.modifiers) {
            return false;
        }
        if self.page != Page::Rig && down && is_plain(event.modifiers) && !self.stage.looks_around() {
            match key {
                Key::C if self.seen_page().is_some_and(|paged| paged.page.borrow().compares() == Some(false)) => {
                    self.compare(true);
                    self.holds_compare = true;
                    return true;
                }
                Key::C if self.holds_compare => return true,
                Key::Keypad1 => {
                    self.look_from(Facing::Front);
                    return true;
                }
                Key::Keypad3 => {
                    self.look_from(Facing::Side);
                    return true;
                }
                Key::Tab => {
                    let mut all = panes(&mut self.desk, &mut self.pages, self.page);
                    self.keys.go(ctx, Some(1), &mut all);
                    return true;
                }
                Key::Escape if self.keys.keyboard().is_some() => {
                    self.keys.go(ctx, None, &mut panes(&mut self.desk, &mut self.pages, self.page));
                    return true;
                }
                _ => {}
            }
        }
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
                self.frame(self.room(area).view.size());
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

    fn has_save_button(&self) -> bool { true }

    fn set_save_shortcut(&mut self, keys: &str) { self.desk.set_save_shortcut(keys); }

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
        let rig = self.editor.save_in_background(false);
        pages.and(rig)
    }

    fn saves_pending(&self) -> bool {
        self.editor.saves_pending() || self.pages.iter().any(|(_, paged)| paged.page.borrow().saves_pending())
    }

    fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        let mut saves: Vec<_> = self.pages.iter().flat_map(|(_, paged)| paged.page.borrow_mut().finished_saves(until)).collect();
        for result in self.editor.finished_saves(until) {
            match result {
                Ok(files) => {
                    self.written(&files);
                    saves.extend(files.into_iter().next().map(Ok));
                }
                Err(why) => saves.push(Err(why)),
            }
        }
        saves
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
        self.editor.save_in_background(true)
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
        self.editor.save_copy_in_background(target)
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
        self.keys.accepts_text(&self.all_panes())
    }

    fn take_source_request(&mut self) -> Option<PathBuf> {
        self.paged()?.page.borrow_mut().take_source_request()
    }

    fn take_file_dialog(&mut self) -> Option<super::super::file_editor::EditorFileDialog> {
        let page = &self.paged()?.page;
        let (request, dialog) = page.borrow_mut().take_wardrobe_dialog()?;
        let page = Rc::downgrade(page);
        let picked = Box::new(move |path: &Path| {
            if let Some(page) = page.upgrade() {
                page.borrow_mut().picked_wardrobe_path(dialog, path);
            }
        });
        Some(super::super::file_editor::EditorFileDialog { request, picked })
    }

    fn wants_tab(&self) -> bool {
        self.page != Page::Rig || self.keys.keyboard().is_some()
    }

    fn hides_dock(&self) -> bool {
        true
    }

    fn cursor(&self) -> Option<Cursor> {
        self.keys.cursor(&self.all_panes())
    }

    fn tooltip_at(&self, _area: Rect, point: Vec2) -> Option<String> {
        if let Some(says) = self.keys.tooltip_at(point, &self.all_panes()) {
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
        let _slow = SlowRender::scope("the Character Editor", "update");
        let (is_ready, rig) = {
            let _slow = SlowRender::scope("the Character Editor", "look up its model");
            let mut models = self.library.models.borrow_mut();
            let is_ready = models.mesh(&self.model).is_some();
            if !is_ready {
                models.need(self.stage.layer(), vec![self.model.clone()]);
            }
            (is_ready, models.rig(&self.model))
        };
        let waits = {
            let _slow = SlowRender::scope("the Character Editor", "poll its rig");
            self.editor.poll(is_ready.then_some(rig.as_ref()))
        };
        if waits {
            ctx.redraw_after(LOADING);
        }
        if std::mem::replace(&mut self.is_waiting, waits) != waits {
            ctx.redraw();
        }
        {
            let _slow = SlowRender::scope("the Character Editor", "provide its preview with assets");
            self.library.provide(&mut self.world);
        }
        if let Some(edit) = self.editor.edit() {
            if self.shown.as_ref().is_none_or(|shown| !Arc::ptr_eq(shown, edit.anatomy())) {
                edit.show(&mut self.world, &self.asset);
                self.shown = Some(edit.anatomy().clone());
                ctx.redraw();
            }
            let (cooked, now) = (&self.editor.cooked, &edit.file().bones);
            let preview_changed = {
                let _slow = SlowRender::scope("the Character Editor", "update its preview");
                self.preview.tick(&self.library.root, &self.model, cooked, now, self.window_in_front)
            };
            if preview_changed {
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
        let pages_wait = {
            let _slow = SlowRender::scope("the Character Editor", "poll its pages");
            self.pages.iter().fold(false, |waits, (_, paged)| paged.page.borrow_mut().poll() || waits)
        };
        if pages_wait {
            ctx.redraw_after(LOADING);
        }
        if self.page == Page::Hair {
            if let Some((_, outfit)) = self.pages.iter_mut().find(|(page, _)| *page == Page::Outfit) {
                outfit.show(ctx, &mut self.world, self.figure);
            }
            if let Some(hair) = self.seen_page() {
                let clothing = self.world.entity(self.figure).into_iter()
                    .flat_map(|entity| worn(&self.world, entity))
                    .map(|(_, _, file)| file.clone()).collect();
                hair.page.borrow_mut().hair_clothing(clothing);
            }
        }
        let room = self.room(self.area);
        match self.pages.iter_mut().find(|(page, _)| *page == self.page) {
            Some((_, paged)) => {
                {
                    let _slow = SlowRender::scope("the Character Editor", "refresh its page");
                    paged.refresh();
                }
                {
                    let _slow = SlowRender::scope("the Character Editor", "place its page");
                    paged.place(&room);
                }
                let page_changed = {
                    let _slow = SlowRender::scope("the Character Editor", "show its page");
                    paged.show(ctx, &mut self.world, self.figure)
                };
                if page_changed {
                    self.settles = SETTLES;
                }
            }
            None => self.walk(),
        }
        self.show_material_object();
        if self.frames_hair && self.page_bounds().is_some() {
            self.frames_hair = false;
            let facing = self.faces.map_or(Facing::Front, |(facing, _)| facing);
            self.look_from(facing);
            ctx.redraw();
        }
        if self.go_on(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        if self.page == Page::Hair {
            self.stage.extractor.read_stats(&mut self.hair_stats);
            let strands = self.hair_stats.hair_strands;
            let gpu_ms = self.hair_stats.gpu_ms.iter().find(|(name, _)| *name == "hair").map(|(_, ms)| *ms);
            if let Some(paged) = self.paged()
                && paged.page.borrow_mut().hair_view_stats(Instant::now(), strands, gpu_ms)
            {
                ctx.redraw();
            }
            self.hover(room.view);
        }
        self.look_under(ctx, room.view);
        self.tell();
        self.desk.place(Room { bar: room.bar, view: room.view, motion: room.motion });
        {
            let _slow = SlowRender::scope("the Character Editor", "update its controls");
            self.keys.tick(ctx, dt, &mut panes(&mut self.desk, &mut self.pages, self.page));
        }
        self.grant(ctx);
        self.stage.advance(ctx, dt);
        vec![]
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) {
        let _slow = SlowRender::scope("the Character Editor", "take an input event");
        match &event.event {
            InputEvent::MouseMotion(_) => self.pointer = Some(event.mouse),
            InputEvent::Pointer(p) => self.pointer = Some(p.position),
            InputEvent::Focus(false) => {
                self.pointer = None;
                if self.holds_compare {
                    self.compare(false);
                }
                self.let_go(ctx);
            }
            _ => {}
        }
        ctx.redraw();
        // The panels have what they are pressed with or typed into, but not while the camera is moved.
        let view = self.room(area).view;
        let is_free = !self.stage.is_held() && !self.drags && !self.is_captured && self.pressed.is_none();
        if is_free {
            let had = self.keys.event(ctx, event, &mut panes(&mut self.desk, &mut self.pages, self.page));
            let ends_number = match &event.event {
                InputEvent::Pointer(p) if p.button == MouseButton::Left && matches!(p.phase, Phase::Up | Phase::Cancel) => {
                    Some(p.phase == Phase::Up)
                }
                InputEvent::Focus(false) => Some(true),
                InputEvent::Key { key: Key::Escape, down: true, .. } => Some(false),
                _ => None,
            };
            if let Some(keeps) = ends_number && let Some(paged) = self.seen_page() {
                paged.page.borrow_mut().finish_number(keeps);
            }
            self.grant(ctx);
            if had.is_some() {
                return self.hover(view);
            }
        }
        if self.page_event(ctx, event, view) {
            return ctx.consume();
        }
        self.hover(view);
        if self.pointer_event(ctx, event, area) || self.key_event(ctx, event, area) {
            return ctx.consume();
        }
        let about = self.editor.bounds(&self.place()).or(self.room).map(|(low, high)| (low + high) * 0.5);
        self.stage.event_in(ctx, event, view, |_| about);
    }

    fn drop_file(&mut self, file: &Path, point: Vec2, area: Rect) -> bool {
        self.page == Page::Hair && self.room(area).view.contains(point)
            && self.seen_page().is_some_and(|page| page.page.borrow_mut().drop_reference(file))
    }

    fn paint(&mut self, ctx: &mut Paint<'_>, area: Rect) {
        self.area = area;
        let room = self.room(area);
        let view = room.view;
        if let Some(why) = self.seen_page().and_then(|paged| paged.page.borrow().preview_problem()) {
            empty_view(ctx, view, why);
            paint_lines(ctx, &room);
            self.keys.paint(ctx, &self.all_panes());
            return;
        }
        self.stage.paint_in(ctx, view);
        self.spots.clear();
        if let Some(paged) = self.seen_page() {
            let page = paged.page.borrow();
            if let Some((name, image, opacity)) = page.reference() {
                paint_reference(ctx, view, image, name, opacity);
            }
            let mut overlay = SceneOverlay::<u32>::default();
            if self.room.is_some() {
                let handles = self.posed_handles(&*page).map(|(handle, pose)| {
                    let at = pose.transform_point3(handle.place);
                    Shape::new(Form::Dot { at, size: if handle.selected { 9.0 } else { 5.0 } }).filled(ctx.theme.accent)
                });
                let path: Vec<_> = page.parting_path().into_iter().filter_map(|anchor| {
                    let pose = self.stage.extractor.strand_pose_of(self.figure, anchor.strand)?;
                    Some(pose.transform_point3(anchor.place))
                }).collect();
                let line = (path.len() >= 2).then(|| Shape::new(Form::Line { places: path, is_closed: false }).lined(1.5, ctx.theme.accent));
                let tie = page.hair_tie().and_then(|(strand, ring)| {
                    let pose = self.stage.extractor.strand_pose_of(self.figure, strand)?;
                    let (x, y) = ring.axis.any_orthonormal_pair();
                    let places = (0..48).map(|step| {
                        let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
                        pose.transform_point3(ring.middle + (x * cos + y * sin) * ring.radius)
                    }).collect();
                    Some(Shape::new(Form::Line { places, is_closed: true }).lined(2.0, ctx.theme.accent))
                });
                let hints = page.hint_guides().into_iter().flat_map(|hint| {
                    let pose = hint.strand.and_then(|strand| self.stage.extractor.strand_pose_of(self.figure, strand)).unwrap_or_else(|| self.place());
                    let dot = Shape::new(Form::Dot { at: pose.transform_point3(hint.point), size: 7.0 })
                        .filled(ctx.theme.danger).lined(1.5, ctx.theme.text);
                    let path = hint.segment.map(|segment| {
                        let places = segment.into_iter().map(|p| pose.transform_point3(p)).collect();
                        Shape::new(Form::Line { places, is_closed: false }).lined(2.5, ctx.theme.danger)
                    });
                    path.into_iter().chain(std::iter::once(dot))
                });
                let points = page.guide_points();
                let guides = points.chunk_by(|a, b| a.strand.number == b.strand.number).filter_map(|guide| {
                    let places: Vec<_> = guide.iter().filter_map(|at| {
                        let pose = self.stage.extractor.strand_pose_of(self.figure, at.strand)?;
                        Some(pose.transform_point3(at.place))
                    }).collect();
                    (places.len() >= 2).then(|| Shape::new(Form::Line { places, is_closed: false }).lined(1.0, ctx.theme.accent))
                });
                overlay.note = self.paint_hair_region(ctx, &*page, view);
                overlay.shapes = guides.chain(line).chain(tie).chain(handles).chain(hints)
                    .chain(page.shapes(ctx.theme, &self.place())).collect();
            }
            let held = paged.held();
            if held.is_none() {
                let pointer = self.pointer.filter(|point| view.contains(*point)).map(|point| {
                    let side = if point.x < view.center().x { -1.0 } else { 1.0 };
                    point + Vec2::X * side * 100.0
                });
                overlay.note = pointer.zip(page.note()).or(overlay.note);
            }
            if let Some(stats) = page.viewport_stats() {
                overlay.plates.push(Plate::new(PlateCorner::BottomRight).line(stats));
            }
            overlay.lay(ctx.font, view);
            overlay.paint(ctx, &self.stage.sight(view), None);
            paint_lines(ctx, &room);
            self.keys.paint(ctx, &self.all_panes());
            if let Some((at, card)) = held {
                card.paint(ctx, at, (view, self.on_screen(view)));
            }
            return;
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
            let mut overlay = SceneOverlay::<u32>::default();
            overlay.note = Some((at, name));
            overlay.lay(ctx.font, view);
            overlay.paint(ctx, &sight, None);
        }
        self.editor.paint(ctx, area, &mut self.spots);
        paint_lines(ctx, &room);
        self.keys.paint(ctx, &self.all_panes());
    }

    fn draw(&mut self, area: Rect, card: Option<&Card>, frame: &mut Frame) {
        // Present the first page before recording a fresh 3D viewport with new dimensions.
        if self.page == Page::Outfit && std::mem::take(&mut self.outfit_shell_frame) {
            return;
        }
        let view = self.room(area).view;
        if view.width < 1.0 || view.height < 1.0 || self.seen_page().is_some_and(|page| page.page.borrow().preview_problem().is_some()) {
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
        self.stage.pick_strands = self.page == Page::Hair;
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
