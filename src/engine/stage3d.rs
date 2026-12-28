//! A 3D viewport by itself: any world, drawn by the engine's own renderer into a layer that the canvas shows, and the
//! camera it is seen through. Every editor that shows something in 3D has one, so that all of them look and steer alike.
//! What the world was made from, and what is done to it, is the business of the editor.

use std::time::Instant;

use glam::{Vec2, Vec3};
use horizon::Frame;
use horizon::components3d::Quality3D;
use horizon::graphics::Card;
use horizon::render3d::{Camera, DebugView, GpuLayer, PickTicket, Settings3D};
use horizon::scene::{EntityId, World};
use horizon::scene3d::{Detail3D, Extractor3D, Meshes3D, ViewRequest3D};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::{EventCtx, Paint};

use super::camera3d::{Eye, Flight, turn_from};
use super::loading3d::{Left, Loading};
use super::scene_tree::ROW;

/// The layer of the scene editor. Each viewport needs one of its own, because the renderer keeps the last frame of every
/// layer. The first is [`GAME_LAYER`](horizon::scene3d::GAME_LAYER), which a scene of Hex itself may have.
pub(super) const SCENE: GpuLayer = GpuLayer(1);
/// How soon it looks again whether a mesh or texture is ready.
pub(super) const LOADING: f32 = 0.05;
/// Seconds from one frame to the next while the wind moves something and nothing else happens.
pub(super) const SWAYING: f32 = 1.0 / 30.0;
/// The first step after a rest: how long the rest was says nothing about the movement.
const FIRST_STEP: f32 = 1.0 / 60.0;
/// The line round what is marked. It has to be seen on every ground, so it is the same in every theme.
const OUTLINE: [f32; 3] = [1.0, 0.6, 0.12];
/// Logical pixels that the pointer may move while a button is held and still have clicked.
pub(super) const CLICK: f32 = 4.0;

/// The wind of a viewport. It counts its own seconds, so that nothing jumps when it blows again.
pub(super) struct Wind {
    pub on: bool,
    /// Nobody looks at a window behind the others, so everything holds still there.
    pub in_front: bool,
    seconds: f64,
    last: Option<Instant>,
}

impl Default for Wind {
    fn default() -> Self {
        Self { on: true, in_front: true, seconds: 0.0, last: None }
    }
}

impl Wind {
    pub const fn blows(&self) -> bool {
        self.on && self.in_front
    }

    /// The seconds of the next frame, `None` while everything holds still.
    fn time(&mut self, now: Instant) -> Option<f64> {
        let next = self.blows().then_some(now);
        let last = std::mem::replace(&mut self.last, next);
        self.last?;
        // A viewport that wasn't drawn for a while goes on from where it was.
        self.seconds += last.map_or(0.0, |last| now.duration_since(last).as_secs_f64().min(0.25));
        Some(self.seconds)
    }
}

/// What the pointer does while a button is held.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// Looks around, and the keys fly.
    Look,
    /// Turns about a place.
    Orbit(Vec3),
    Pan,
    /// Something of the editor, such as a handle or a brush. The camera leaves the pointer alone until it is let go.
    Other,
}

/// What came of an event that was offered to the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CameraInput {
    /// The camera has it, and nothing else may.
    Taken,
    /// The right button was let go where it went down, at this point of the window. That is no look around but a click, and
    /// what is there can open its menu. Nothing else may have the event.
    Clicked(Vec2),
    /// It isn't for the camera.
    Nothing,
}

/// Another camera on the same world, shown in an area of its own, such as a preview in the corner. It has no outline and
/// nothing is picked in it.
#[allow(dead_code)] // for the preview of the Rig Editor
pub(super) struct Inset {
    /// One of its own, as each viewport has.
    pub layer: GpuLayer,
    pub area: Rect,
    pub camera: Camera,
    /// `Auto` takes what the viewport has.
    pub quality: Quality3D,
}

pub(super) struct Stage3D {
    layer: GpuLayer,
    pub extractor: Extractor3D,
    pub eye: Eye,
    /// Where it was put to look at a world for the first time, until the meshes are there and say how large
    /// everything is. Somebody who has moved it since isn't taken back.
    first: Option<Eye>,
    hold: Option<(Hold, Vec2)>,
    flight: Flight,
    moving: bool,
    /// Where the pointer went down to look around, as long as it hasn't left the place and no key flew.
    clicked: Option<Vec2>,
    /// The left button moves the scene along, because the hand is chosen or Space is held.
    pub hand: bool,
    /// The size of the frame in pixels, which picks count in.
    pub extent: [u32; 2],
    pub wind: Wind,
    pub debug: DebugView,
    /// What is culled stays as it is while the camera moves on.
    pub frozen: bool,
    /// Frustum and occlusion culling. Off is for looking at what they save.
    pub culls: [bool; 2],
    /// Counts what is culled and why.
    pub counts: bool,
    /// The quality of this view, which goes before the one that the world asks for. `Auto` leaves it to the world.
    pub quality: Quality3D,
    /// What the card is good for, for a world that asks for nothing. `Auto` before the first frame.
    pub for_card: Quality3D,
    /// Goes before any quality.
    pub detail: Option<Detail3D>,
    /// What is still on its way.
    loading: Option<Loading>,
}

/// The box round an entity and everything below it.
fn bounds_of(world: &World, extractor: &Extractor3D, id: EntityId) -> Option<(Vec3, Vec3)> {
    let own = extractor.bounds(id);
    let below = world.children_of(id).unwrap_or_default().iter();
    join(own.into_iter().chain(below.filter_map(|child| bounds_of(world, extractor, *child))))
}

pub(super) fn join(boxes: impl Iterator<Item = (Vec3, Vec3)>) -> Option<(Vec3, Vec3)> {
    boxes.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// Shows a layer that a viewport or an [`Inset`] has filled by the time the canvas is drawn.
pub(super) fn paint_layer(ctx: &mut Paint<'_>, layer: GpuLayer, area: Rect) {
    ctx.canvas.fill_rect(area, ctx.theme.field());
    ctx.canvas.gpu_layer(layer, area);
}

impl Stage3D {
    /// Its meshes and textures come from the project's `meshes`.
    pub fn new(meshes: &Meshes3D, layer: GpuLayer) -> Self {
        let mut extractor = Extractor3D::default();
        extractor.set_library(Some(meshes));
        extractor.rest_when_still(true);
        extractor.wait_for_renderer(true);
        Self {
            layer,
            extractor,
            eye: Eye::default(),
            first: Some(Eye::default()),
            hold: None,
            flight: Flight::default(),
            moving: false,
            clicked: None,
            hand: false,
            extent: [1, 1],
            wind: Wind::default(),
            debug: DebugView::Lit,
            frozen: false,
            culls: [true; 2],
            counts: false,
            quality: Quality3D::Auto,
            for_card: Quality3D::Auto,
            detail: None,
            loading: None,
        }
    }

    /// Takes the place of another one on the same layer. How things are shown was chosen for both, and the wind goes on
    /// from where it was.
    pub fn take_over(&mut self, before: &mut Self) {
        std::mem::swap(&mut self.wind, &mut before.wind);
        (self.debug, self.frozen, self.detail) = (before.debug, before.frozen, before.detail);
        (self.quality, self.for_card) = (before.quality, before.for_card);
        (self.culls, self.counts) = (before.culls, before.counts);
        before.let_go();
        self.let_go();
        self.extractor.cut();
    }

    /// Puts `world` into the frame, for the renderer, as it is seen in `area`. One that names no quality is drawn as the game
    /// draws it on this `card`. The first frame looks through the camera of the world or, without one, at all there is. The
    /// `insets` may be others in each frame, that changes nothing here.
    pub fn draw(&mut self, world: &World, area: Rect, insets: &[Inset], card: Option<&Card>, frame: &mut Frame) {
        self.look_as_the_game(world);
        let scale = frame.scale_factor;
        let extent = |area: Rect| (area.size() * scale).round().max(Vec2::ONE).as_uvec2().to_array();
        self.extent = extent(area);
        self.for_card = card.map_or(Quality3D::Auto, Quality3D::for_card);
        let own = ViewRequest3D {
            layer: self.layer,
            extent: self.extent,
            camera: Some(self.eye.camera()),
            quality: self.quality,
            for_card: self.for_card,
            mesh_room: card.map_or(0, Quality3D::mesh_room),
            detail: self.detail,
            debug: self.debug,
            freeze_culling: self.frozen,
            count_culling: self.counts,
            settings: Settings3D { view_culling: self.culls[0], occlusion_culling: self.culls[1], ..Settings3D::default() },
            outline: Some(OUTLINE),
            ..ViewRequest3D::default()
        };
        // The one of the viewport stays the first, because the renderer goes by the number for what it keeps of the last frame.
        let further = insets.iter().map(|inset| ViewRequest3D {
            layer: inset.layer,
            extent: extent(inset.area),
            camera: Some(inset.camera),
            quality: if inset.quality == Quality3D::Auto { self.quality } else { inset.quality },
            debug: DebugView::Lit,
            freeze_culling: false,
            count_culling: false,
            settings: Settings3D::default(),
            outline: None,
            ..own.clone()
        });
        let mut views: Vec<_> = std::iter::once(own.clone()).chain(further).collect();
        if let Some(seconds) = self.wind.time(Instant::now()) {
            self.extractor.set_time(seconds);
        }
        let mut shown = self.extractor.extract(world, 1.0, &views);
        if !self.extractor.is_loading() && self.look_at_all(world, area.size()) {
            self.extractor.cut();
            views[0].camera = Some(self.eye.camera());
            shown = self.extractor.extract(world, 1.0, &views);
        }
        frame.world3d = Some(shown);
        let (meshes, textures) = self.extractor.left_to_load();
        let was_drawn = self.extractor.was_drawn();
        let work = if meshes > 0 { self.extractor.work_to_load()[0] } else { 0.0 };
        self.loading = Loading::next(self.loading.take(), Left { meshes, textures, work, was_drawn }, Instant::now());
        if let Some(next) = self.next_frame() {
            wake(frame, next);
        }
    }

    /// In how many seconds another frame is due although nobody does anything.
    pub fn next_frame(&self) -> Option<f32> {
        let sways = (self.wind.blows() && self.extractor.sways()).then_some(SWAYING);
        sways.or(self.extractor.is_loading().then_some(LOADING))
    }

    /// Whether anything of the scene isn't there yet.
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Shows the layer that [`draw`](Self::draw) has filled by the time the canvas is drawn.
    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect) {
        paint_layer(ctx, self.layer, area);
        if let Some(loading) = &self.loading {
            loading.paint(ctx, area);
        }
    }

    /// The box round an entity and everything below it, `None` while nothing of it is ready.
    pub fn bounds(&self, world: &World, id: EntityId) -> Option<(Vec3, Vec3)> {
        bounds_of(world, &self.extractor, id)
    }

    /// The box round everything in the world.
    pub fn bounds_of_all(&self, world: &World) -> Option<(Vec3, Vec3)> {
        let roots = world.iter().filter(|(_, entity)| entity.parent().is_none());
        join(roots.filter_map(|(id, _)| self.bounds(world, id)))
    }

    /// Whether it still stands where it was put when the world was shown for the first time.
    fn is_untouched(&self) -> bool {
        self.hold.is_none() && self.first.as_ref() == Some(&self.eye)
    }

    /// Starts where the world's own camera is. That is known before any mesh is there.
    pub fn look_as_the_game(&mut self, world: &World) {
        if !self.is_untouched() {
            return;
        }
        let Some((_, camera)) = self.extractor.own_camera(world, 1.0) else { return };
        let ahead = camera.rotation * Vec3::NEG_Z;
        let mut eye = Eye::towards(camera.position, camera.position + ahead);
        (eye.speed, eye.reach) = (self.eye.speed, self.eye.reach);
        if eye != self.eye {
            self.extractor.cut();
        }
        self.first = Some(eye.clone());
        self.eye = eye;
    }

    /// All meshes are there, so a world without a camera can be shown whole, and one with a camera is turned about its
    /// middle from now on. Whether it jumped.
    pub fn look_at_all(&mut self, world: &World, size: Vec2) -> bool {
        let untouched = self.is_untouched();
        if self.first.take().is_none() || !untouched {
            return false;
        }
        let Some((low, high)) = self.bounds_of_all(world) else { return false };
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

    /// Glides to where an entity fills the view, or everything without one.
    pub fn frame(&mut self, world: &World, entity: Option<EntityId>, size: Vec2) {
        let boxed = match entity {
            Some(id) => self.bounds(world, id).or_else(|| {
                // A lamp or an empty has a place and no size.
                let at: Vec3 = world.world_matrix(id)?.translation;
                Some((at - Vec3::splat(0.5), at + Vec3::splat(0.5)))
            }),
            None => self.bounds_of_all(world),
        };
        if let Some((low, high)) = boxed {
            self.eye.frame(low, high, size);
        }
    }

    /// Asks the renderer what is under a point of the window. The answer comes some frames later, see
    /// [`Extractor3D::picked`].
    pub fn pick(&self, point: Vec2, area: Rect) -> PickTicket {
        let share = (point - area.min()) / area.size();
        let [x, y] = self.extent;
        self.extractor.pick(0, [(share.x * x as f32) as u32, (share.y * y as f32) as u32])
    }

    /// Where a point of the window looks from, and the direction.
    pub fn ray(&self, point: Vec2, area: Rect) -> (Vec3, Vec3) {
        self.eye.ray(point - area.min(), area.size())
    }

    /// Whether something in it moves, and it needs another frame soon.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = if self.moving { dt } else { dt.min(FIRST_STEP) };
        self.moving = self.eye.step(self.flight, dt);
        self.moving
    }

    /// The editor holds something with the pointer from here on, until [`let_go`](Self::let_go). The wheel doesn't zoom
    /// meanwhile, or what is held would be torn away.
    pub fn hold(&mut self) {
        self.hold = Some((Hold::Other, Vec2::ZERO));
    }

    pub const fn is_held(&self) -> bool {
        self.hold.is_some()
    }

    /// Whether the pointer looks around. Every key flies then.
    pub const fn looks_around(&self) -> bool {
        matches!(self.hold, Some((Hold::Look, _)))
    }

    pub fn let_go(&mut self) {
        (self.hold, self.flight, self.clicked) = (None, Flight::default(), None);
    }

    /// What an orbit turns about: this place, or what is ahead.
    fn pivot(&self, about: Option<Vec3>) -> Vec3 {
        // Something behind the eye would make the view jump.
        about
            .filter(|place| (*place - self.eye.at).dot(self.eye.ahead()) > 0.05)
            .unwrap_or(self.eye.at + self.eye.ahead() * self.eye.reach)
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

    /// Offers an event to the camera, which is steered in the same way in every editor:
    ///
    /// - Dragging with the right button looks around, and W, A, S, D, E and Q fly meanwhile. Shift is faster, the wheel
    ///   changes the speed.
    /// - Dragging with the middle button moves the scene along, and so does the left one while [`hand`](Self::hand) is set.
    /// - Dragging with the left button and Alt turns `about` a place, or about what is ahead if there is none. It is only
    ///   asked for when it is needed.
    /// - The wheel and a pinch zoom to the pointer. Two fingers move the scene along, with Alt they turn it.
    /// - 1, 3 and 7 of the keypad look from the front, the side and the top, 5 switches the perspective off and on.
    ///
    /// Any other event of the left button is left to the editor, for what it selects and drags. The editor offers an event
    /// once its own handles and buttons didn't want it. While it [holds](Self::hold) something itself, the pointer is its own.
    pub fn camera_event(
        &mut self,
        ctx: &mut EventCtx,
        event: &Event,
        area: Rect,
        about: impl FnOnce(&Self) -> Option<Vec3>,
    ) -> CameraInput {
        let mut came = CameraInput::Taken;
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                if self.is_held() || !area.contains(p.position) {
                    return CameraInput::Nothing;
                }
                let hold = match p.button {
                    MouseButton::Right => Hold::Look,
                    MouseButton::Middle => Hold::Pan,
                    MouseButton::Left if event.modifiers.alt => Hold::Orbit(self.pivot(about(self))),
                    MouseButton::Left if self.hand => Hold::Pan,
                    _ => return CameraInput::Nothing,
                };
                self.clicked = (hold == Hold::Look).then_some(p.position);
                self.hold = Some((hold, p.position));
                self.flight.fast = event.modifiers.shift;
                ctx.focus();
                ctx.capture();
            }
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let Some((hold, last)) = &mut self.hold else { return CameraInput::Nothing };
                let by = p.position - std::mem::replace(last, p.position);
                match *hold {
                    Hold::Look => self.eye.look(by),
                    Hold::Orbit(about) => self.eye.orbit(by, about),
                    Hold::Pan => self.eye.pan(by, area.height),
                    Hold::Other => return CameraInput::Nothing,
                }
                self.clicked = self.clicked.filter(|from| from.distance(p.position) < CLICK);
                ctx.request_smooth();
            }
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel) => {
                if matches!(self.hold, None | Some((Hold::Other, _))) {
                    return CameraInput::Nothing;
                }
                // Nothing was looked at or flown to, so it was a click.
                if let Some(at) = self.clicked.filter(|_| p.phase == Phase::Up) {
                    came = CameraInput::Clicked(at);
                }
                self.let_go();
                ctx.release();
                // What it flew with comes to rest softly.
                ctx.request_smooth();
            }
            InputEvent::Scroll(scroll) => {
                let held = self.is_held();
                if !held && !area.contains(event.mouse) {
                    return CameraInput::Nothing;
                }
                let pixels = scroll.pixels(area.size());
                let steps = match scroll.unit {
                    ScrollUnit::Lines => scroll.delta.y,
                    _ => pixels.y / (ROW * 3.0),
                };
                // Two fingers move the scene along with them, and turn it with Alt held. A wheel counts in lines.
                let fingers = scroll.unit != ScrollUnit::Lines
                    && !(event.modifiers.control || event.modifiers.primary());
                if (held || !fingers) && scroll.glides() {
                    // The fingers are up. Only moving goes on by itself, no zoom and no speed.
                } else if held {
                    self.clicked = None;
                    self.eye.change_speed(steps);
                } else if fingers && event.modifiers.alt {
                    let about = self.pivot(about(self));
                    self.eye.orbit(pixels, about);
                } else if fingers {
                    self.eye.pan(pixels, area.height);
                } else {
                    self.eye.zoom(steps, event.mouse - area.min(), area.size());
                }
                ctx.request_smooth();
            }
            InputEvent::Magnify(amount) if area.contains(event.mouse) => {
                // As many steps of the wheel as make the scene larger by the same share.
                let steps = *amount / -0.85_f32.ln();
                self.eye.zoom(steps, event.mouse - area.min(), area.size());
                ctx.request_smooth();
            }
            InputEvent::Key { key, down, .. } if self.looks_around() => {
                self.flight.fast = event.modifiers.shift;
                self.press(*key, *down);
                self.clicked = None;
                ctx.request_smooth();
            }
            InputEvent::Key { key, down: true, .. } if !event.modifiers.primary() => match key {
                Key::Keypad1 => self.eye.look_along(turn_from(2, true)),
                Key::Keypad3 => self.eye.look_along(turn_from(0, true)),
                Key::Keypad7 => self.eye.look_along(turn_from(1, true)),
                Key::Keypad5 => self.eye.flat = !self.eye.flat,
                _ => return CameraInput::Nothing,
            },
            InputEvent::Focus(false) => {
                self.let_go();
                return CameraInput::Nothing;
            }
            _ => return CameraInput::Nothing,
        }
        ctx.consume();
        ctx.redraw();
        came
    }
}

/// Another frame is due in so many seconds, or sooner if somebody else wants one.
pub(super) fn wake(frame: &mut Frame, after: f32) {
    frame.wake_after = Some(frame.wake_after.map_or(after, |before| before.min(after)));
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use horizon::assets3d::CookService;
    use horizon::components3d::PrototypeBlock3D;
    use horizon::core::threading::WorkScheduler;
    use horizon::scene::{Spatial, Transform3D};
    use horizon_graphics::Font;
    use horizon_input::{Modifiers, Scroll};

    const AREA: Rect = Rect::new(100.0, 50.0, 800.0, 600.0);
    const MIDDLE: Vec2 = Vec2::new(500.0, 350.0);

    fn stage(layer: GpuLayer) -> Stage3D {
        let library = Arc::new(Mutex::new(CookService::new(Path::new("."), WorkScheduler::new(2))));
        Stage3D::new(&Meshes3D::shared(library), layer)
    }

    fn with(modifiers: Modifiers, event: InputEvent, mouse: Vec2) -> Event {
        Event { time: 0.0, event, modifiers, mouse }
    }

    /// What the camera makes of an event, with nothing to turn about.
    fn offer(stage: &mut Stage3D, event: InputEvent, mouse: Vec2) -> CameraInput {
        let mut ctx = EventCtx::new(AREA, AREA, true, true, false, true, Font::default());
        stage.camera_event(&mut ctx, &with(Modifiers::default(), event, mouse), AREA, |_| None)
    }

    #[test]
    fn a_world_that_no_document_made_is_drawn_and_seen_whole() {
        let mut world = World::new();
        let holder = world.spawn("Holder");
        world.set_spatial(holder, Spatial::D3(Transform3D::at(Vec3::new(50.0, 0.0, 0.0))));
        world.add(holder, PrototypeBlock3D::default());
        let mut stage = stage(GpuLayer(7));
        let mut frame = Frame { scale_factor: 1.5, ..Frame::default() };
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            frame.wake_after = None;
            stage.draw(&world, AREA, &[], None, &mut frame);
            if !stage.extractor.is_loading() {
                break;
            }
            assert_eq!(frame.wake_after, Some(LOADING), "nobody would look again whether it is ready");
            assert!(Instant::now() < until, "the block never comes");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(frame.wake_after, None, "nothing moves in it");
        let shown = frame.world3d.as_ref().unwrap();
        assert_eq!(shown.views.len(), 1);
        let view = &shown.views[0];
        assert_eq!((view.layer, view.extent), (GpuLayer(7), [1200, 900]));
        let (low, high) = stage.bounds(&world, holder).expect("the block");
        assert_eq!(stage.bounds_of_all(&world), Some((low, high)));
        let seen = stage.eye.on_screen((low + high) * 0.5, AREA.size()).expect("before the camera");
        assert!(seen.distance(AREA.size() * 0.5) < 1.0, "{seen}");
        assert_eq!(view.camera, stage.eye.camera(), "the frame was drawn before the camera went there");

        // Somebody else wants a frame sooner, and what is still doesn't put that off.
        frame.wake_after = Some(0.01);
        stage.draw(&world, AREA, &[], None, &mut frame);
        assert_eq!(frame.wake_after, Some(0.01));
    }

    #[test]
    fn a_preview_comes_and_goes_and_the_viewport_keeps_its_last_frame() {
        let mut world = World::new();
        let block = world.spawn("Block");
        world.add(block, PrototypeBlock3D::default());
        let mut stage = stage(SCENE);
        let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
        let until = Instant::now() + Duration::from_secs(20);
        while {
            stage.draw(&world, AREA, &[], None, &mut frame);
            stage.extractor.is_loading()
        } {
            assert!(Instant::now() < until, "the block never comes");
            std::thread::sleep(Duration::from_millis(5));
        }
        stage.extractor.mark([block]);
        let camera = Eye::towards(Vec3::new(0.0, 1.0, 4.0), Vec3::ZERO).camera();
        let preview = |width| Inset {
            layer: GpuLayer(8),
            area: Rect::new(700.0, 60.0, width, 100.0),
            camera,
            quality: Quality3D::Performance,
        };
        for (insets, cut) in [(vec![], None), (vec![preview(160.0)], Some(true)), (vec![preview(200.0)], Some(false)), (vec![], None)] {
            stage.draw(&world, AREA, &insets, None, &mut frame);
            let views = &frame.world3d.as_ref().unwrap().views;
            assert_eq!(views.len(), 1 + insets.len());
            assert!(!views[0].cut && views[0].layer == SCENE && views[0].extent == [800, 600] && views[0].outline.is_some());
            assert_eq!(views.get(1).map(|view| view.cut), cut);
            if let Some(view) = views.get(1) {
                assert_eq!((view.layer, view.extent), (GpuLayer(8), [insets[0].area.width as u32, 100]));
                assert!(view.camera == camera && view.outline.is_none());
                assert!(view.settings.render_scale < views[0].settings.render_scale, "it isn't cheaper than the viewport");
            }
        }
    }

    #[test]
    fn two_viewports_show_two_worlds_one_after_the_other() {
        let mut worlds = [World::new(), World::new()];
        let places = [Vec3::X * -30.0, Vec3::X * 30.0];
        for (world, at) in worlds.iter_mut().zip(places) {
            let id = world.spawn("Block");
            world.set_spatial(id, Spatial::D3(Transform3D::at(at)));
            world.add(id, PrototypeBlock3D::default());
        }
        let library = Arc::new(Mutex::new(CookService::new(Path::new("."), WorkScheduler::new(2))));
        let meshes = Meshes3D::shared(library);
        let mut stages = [GpuLayer(1), GpuLayer(2)].map(|layer| Stage3D::new(&meshes, layer));
        let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
        for round in 0..2 {
            for ((stage, world), at) in stages.iter_mut().zip(&worlds).zip(places) {
                let until = Instant::now() + Duration::from_secs(20);
                while {
                    stage.draw(world, AREA, &[], None, &mut frame);
                    stage.extractor.is_loading()
                } {
                    assert!(Instant::now() < until, "the block never comes");
                    std::thread::sleep(Duration::from_millis(5));
                }
                let seen = stage.eye.on_screen(at, AREA.size()).expect("before the camera");
                assert!(seen.distance(AREA.size() * 0.5) < 200.0, "round {round}: {seen}");
                assert_eq!(frame.world3d.as_ref().unwrap().views[0].layer, stage.layer);
            }
        }
    }

    #[test]
    fn the_right_button_looks_and_flies_and_a_click_of_it_is_told() {
        let mut stage = stage(SCENE);
        let turn = stage.eye.turn;
        let right = |down, at| InputEvent::mouse(MouseButton::Right, down, at);
        assert_eq!(offer(&mut stage, right(true, MIDDLE), MIDDLE), CameraInput::Taken);
        assert_eq!(offer(&mut stage, right(false, MIDDLE), MIDDLE), CameraInput::Clicked(MIDDLE));

        let far = MIDDLE + Vec2::new(40.0, 0.0);
        offer(&mut stage, right(true, MIDDLE), MIDDLE);
        assert_eq!(offer(&mut stage, InputEvent::moved(far), far), CameraInput::Taken);
        assert_ne!(stage.eye.turn, turn);
        // Back to where it went down is no click any more.
        offer(&mut stage, InputEvent::moved(MIDDLE), MIDDLE);
        assert_eq!(offer(&mut stage, right(false, MIDDLE), MIDDLE), CameraInput::Taken);

        assert_eq!(offer(&mut stage, InputEvent::key(Key::W, true), MIDDLE), CameraInput::Nothing, "a tool may have it");
        offer(&mut stage, right(true, MIDDLE), MIDDLE);
        assert_eq!(offer(&mut stage, InputEvent::key(Key::W, true), MIDDLE), CameraInput::Taken);
        let from = stage.eye.at;
        for _ in 0..10 {
            assert!(stage.step(1.0 / 60.0));
        }
        assert!((stage.eye.at - from).dot(stage.eye.ahead()) > 0.1);
        assert_eq!(offer(&mut stage, right(false, MIDDLE), MIDDLE), CameraInput::Taken, "it flew, which is no click");
        assert_eq!(stage.flight, Flight::default());

        let beside = AREA.min() - Vec2::ONE;
        assert_eq!(offer(&mut stage, right(true, beside), beside), CameraInput::Nothing);
    }

    #[test]
    fn the_left_button_belongs_to_the_editor() {
        let mut stage = stage(SCENE);
        let before = stage.eye.clone();
        let left = |down| InputEvent::mouse(MouseButton::Left, down, MIDDLE);
        let away = MIDDLE + Vec2::new(30.0, 10.0);
        assert_eq!(offer(&mut stage, left(true), MIDDLE), CameraInput::Nothing);
        // A handle or a bone is dragged.
        stage.hold();
        assert_eq!(offer(&mut stage, InputEvent::moved(away), away), CameraInput::Nothing);
        assert_eq!(offer(&mut stage, InputEvent::mouse(MouseButton::Right, true, MIDDLE), MIDDLE), CameraInput::Nothing);
        assert_eq!(offer(&mut stage, InputEvent::Scroll(Scroll::lines(Vec2::Y)), MIDDLE), CameraInput::Taken);
        assert_eq!((stage.eye.camera(), stage.step(0.1)), (before.camera(), false), "the wheel zoomed while something is held");
        assert!(stage.eye.speed > before.speed);
        assert_eq!(offer(&mut stage, left(false), MIDDLE), CameraInput::Nothing);
        assert!(stage.is_held(), "only the editor knows when it is through");
        stage.let_go();

        // With the hand it moves the scene along.
        stage.hand = true;
        assert_eq!(offer(&mut stage, left(true), MIDDLE), CameraInput::Taken);
        offer(&mut stage, InputEvent::moved(away), away);
        assert_eq!(offer(&mut stage, left(false), away), CameraInput::Taken);
        assert!(stage.eye.at != before.at && stage.eye.turn == before.turn);
    }

    #[test]
    fn alt_turns_about_the_place_that_the_editor_names() {
        let about = Vec3::new(1.0, 0.5, -0.5);
        let alt = Modifiers { alt: true, ..Modifiers::default() };
        let left = |down| InputEvent::mouse(MouseButton::Left, down, MIDDLE);
        let mut ctx = EventCtx::new(AREA, AREA, true, true, false, true, Font::default());
        let mut stage = stage(SCENE);
        let before = stage.eye.on_screen(about, AREA.size()).unwrap();
        stage.camera_event(&mut ctx, &with(alt, left(true), MIDDLE), AREA, |_| Some(about));
        let to = MIDDLE + Vec2::new(60.0, -20.0);
        let turn = stage.eye.turn;
        stage.camera_event(&mut ctx, &with(alt, InputEvent::moved(to), to), AREA, |_| panic!("it is known already"));
        assert!(stage.eye.turn != turn && stage.eye.on_screen(about, AREA.size()).unwrap().distance(before) < 0.1);
        stage.let_go();

        // A place behind the camera would make it jump, so it turns about what is ahead.
        let behind = stage.eye.at - stage.eye.ahead() * 3.0;
        assert_eq!(stage.pivot(Some(behind)), stage.pivot(None));
        assert!(stage.pivot(None).distance(stage.eye.at + stage.eye.ahead() * stage.eye.reach) < 1e-4);
    }

    #[test]
    fn the_keypad_looks_along_the_axes() {
        let mut stage = stage(SCENE);
        for (key, ahead) in [(Key::Keypad1, Vec3::NEG_Z), (Key::Keypad3, Vec3::NEG_X), (Key::Keypad7, Vec3::NEG_Y)] {
            assert_eq!(offer(&mut stage, InputEvent::key(key, true), MIDDLE), CameraInput::Taken);
            assert!(stage.eye.ahead().distance(ahead) < 0.03, "{key:?} {}", stage.eye.ahead());
            assert_eq!(offer(&mut stage, InputEvent::key(key, false), MIDDLE), CameraInput::Nothing);
        }
        offer(&mut stage, InputEvent::key(Key::Keypad5, true), MIDDLE);
        assert!(stage.eye.flat);
    }

    #[test]
    fn a_window_that_loses_the_keyboard_lets_the_camera_go() {
        let mut stage = stage(SCENE);
        offer(&mut stage, InputEvent::mouse(MouseButton::Right, true, MIDDLE), MIDDLE);
        offer(&mut stage, InputEvent::key(Key::W, true), MIDDLE);
        assert_eq!(offer(&mut stage, InputEvent::Focus(false), MIDDLE), CameraInput::Nothing, "others want to know it too");
        assert!(!stage.is_held() && stage.flight == Flight::default());
    }

    #[test]
    fn another_one_on_the_same_layer_goes_on_with_what_was_chosen() {
        let (mut first, mut second) = (stage(SCENE), stage(SCENE));
        (first.debug, first.frozen, first.wind.on) = (DebugView::Normals, true, false);
        (first.culls, first.counts) = ([false, true], true);
        first.hold();
        second.eye.at = Vec3::splat(9.0);
        second.take_over(&mut first);
        assert!(second.debug == DebugView::Normals && second.frozen && !second.wind.on);
        assert!(second.culls == [false, true] && second.counts);
        assert_eq!(second.eye.at, Vec3::splat(9.0), "where one stands belongs to what is seen");
        assert!(!first.is_held());
    }

    #[test]
    fn the_wind_goes_on_from_where_it_was() {
        let mut wind = Wind::default();
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        assert_eq!(wind.time(at(0.0)), Some(0.0));
        assert!((wind.time(at(0.125)).unwrap() - 0.125).abs() < 1e-6);
        wind.in_front = false;
        assert_eq!(wind.time(at(1.0)), None);
        wind.in_front = true;
        assert!((wind.time(at(90.0)).unwrap() - 0.125).abs() < 1e-6);
        assert!((wind.time(at(90.125)).unwrap() - 0.25).abs() < 1e-6);
    }
}
