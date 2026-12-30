//! The icons of what has no look of its own in the 3D view: the markers of the project, cameras, lamps, sounds and
//! entities that only have a name. They are clicked like anything else, and M puts new ones down.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon::components3d::{AudioArea3D, AudioAreaShape3D, Collider3D, EnvironmentVolume3D, FogShape3D, FogVolume3D};
use horizon::render3d::{PickAnswer, PickTicket};
use horizon::scene::EntityId;
use horizon::scene3d::Extractor3D;
use horizon::scene_view::{CameraSight, ViewCamera};
use horizon_core::Color;
use horizon_input::Key;
use horizon_ui::EventCtx;
use horizon_ui::look::Icon;
use horizon_ui::overlay::{self, Form, Plate, PlateCorner, PlateSign, Sign, SignPlace, plane_meets};
use hidl_compiler::markers::{self, Shape};

use super::document::{Document, Place3, instance_name};
use super::environment3d::{FOG, VOLUME};
use super::project_names::{Index, ProjectNames, Rule};
use super::viewport3d::OverScene;
use super::world3d::DocumentWorld3D;
use super::{EngineWorkspaceView, Hit, Popup};

/// What each of [`markers::ICONS`] is called in the font of icons, in their order.
const IN_THE_FONT: [&str; markers::ICONS.len()] = [
    "person-filled", "organization-filled", "play-circle", "milestone", "location", "target", "warning", "circle-slash", "flame",
    "zap", "heart-filled", "star-full", "key", "lock", "sign-in", "sign-out", "archive", "gift", "ruby", "book", "note", "mail",
    "comment", "unmute", "music", "bell", "radio-tower", "device-camera-video", "eye", "lightbulb", "gear", "tools", "magnet",
    "wand", "shield", "compass", "map", "home", "clock", "bug", "robot", "beaker", "rocket", "snake", "squirrel", "question",
    "game", "coffee",
];

/// The colors a new kind can have, with their names.
pub(super) const COLORS: [(&str, u32); 8] = [
    ("Blue", 0x5AA9E6),
    ("Orange", 0xF2A33A),
    ("Red", 0xE8655F),
    ("Green", 0x69C28E),
    ("Violet", 0xB58AF0),
    ("Yellow", 0xE9D35B),
    ("Teal", 0x5CCFCB),
    ("Gray", 0xC9C4DA),
];

/// What the engine's own components without a look get, in the order that counts when an entity has several.
const OF_ENGINE: &[(&str, &str, u32)] = &[
    ("Camera3D", "camera", 0xC9C4DA),
    ("DirectionalLight3D", "light", LIGHT_INK),
    ("OmniLight3D", "light", LIGHT_INK),
    ("SpotLight3D", "light", LIGHT_INK),
    ("AudioSource3D", "sound", SOUND_INK),
    ("AudioArea3D", "sound", SOUND_INK),
    ("AudioListener3D", "radio", SOUND_INK),
    (VOLUME, CLOUD, 0x5CCFCB),
    (FOG, CLOUD, 0xC9C4DA),
];

const LIGHT_INK: u32 = 0xE9D35B;
const SOUND_INK: u32 = 0x5CCFCB;

pub(super) fn light_ink() -> Color {
    color_of(LIGHT_INK)
}

pub(super) fn sound_ink() -> Color {
    color_of(SOUND_INK)
}
/// The icon of a place with fog and colors of its own. No kind of marker can have it.
const CLOUD: &str = "cloud";

/// How tall the figure is that stands at a place, and how far above it its icon is, in metres.
const TALL: f32 = 1.8;
const ABOVE: f32 = 0.25;
/// The arrow on the ground that says which way something looks: how long, and half of how wide its head is.
const WAY: [f32; 2] = [0.9, 0.14];
/// How many places are asked at a time whether something is before them. The renderer keeps sixteen questions, and a
/// click and a drag need some of them.
const QUESTIONS: usize = 4;
/// How many of the nearest are asked about.
const ASKED: usize = 64;
/// So many of the chosen are shown even where others are nearer.
const MOST_CHOSEN: usize = 200;
/// Closer than this, in metres, an icon has its name beside it.
const NAMED: f32 = 14.0;
/// How strong the figure and the box are of what something stands in front of.
const HIDDEN: f32 = 0.38;

pub(super) fn icon_of(name: &str) -> &'static str {
    let of_the_engine = if name == CLOUD { CLOUD } else { "question" };
    markers::ICONS.iter().position(|one| *one == name).map_or(of_the_engine, |at| IN_THE_FONT[at])
}

pub(super) fn color_of(rgb: u32) -> Color {
    Color::rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Something of the scene that is shown by an icon.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mark {
    pub id: EntityId,
    /// Its number in the document, or that of the copy of a prefab that it comes with.
    pub index: usize,
    pub name: Rc<str>,
    /// The kind of marker it is, if it is one.
    pub kind: Option<String>,
    /// `None` for an entity that only has a name, which gets a grey cross.
    pub icon: Option<&'static str>,
    pub sign: Option<Icon>,
    pub color: Color,
    pub shape: Shape,
}

impl Mark {
    /// What the pointer hears of it.
    pub fn hint(&self) -> String {
        format!("{}  ·  {}", self.name, self.kind.as_deref().or(self.icon).unwrap_or("Name Only"))
    }

    fn is_of(&self, kinds: &HashSet<String>) -> bool {
        self.kind.as_ref().is_some_and(|kind| kinds.contains(kind))
    }

    /// Where its icon is, which stands over the head of a figure.
    fn sign_at(&self, place: &Affine3A) -> Vec3 {
        let up = if self.shape == Shape::Figure { TALL + ABOVE } else { 0.0 };
        Vec3::from(place.translation) + Vec3::Y * up
    }
}

/// What the view lends for a moment.
pub(super) struct Sight<'a> {
    pub eye: &'a ViewCamera,
    pub scene: &'a DocumentWorld3D,
    pub extractor: &'a Extractor3D,
    /// The size of the viewport in real pixels.
    pub extent: [u32; 2],
    pub moves: bool,
}

/// A marker that is being put down: the question what is under the pointer, and which way it was pulled.
struct Placing {
    asked: super::viewport3d::Dropped,
    from: Vec2,
    spot: Option<Vec3>,
    /// Where the pointer looks since it was pulled away. The answer about the place can come later than that.
    pulled: Option<(Vec3, Vec3)>,
    let_go: bool,
}

#[derive(Default)]
pub(super) struct Marks {
    marks: Vec<Mark>,
    places: Vec<Affine3A>,
    /// The revisions of the document and of the project's names they were made from.
    made_of: Option<(u64, u64)>,
    /// Those that something stands before, as far as somebody asked.
    behind: HashMap<EntityId, bool>,
    asking: Vec<(EntityId, f32, PickTicket)>,
    /// The nearest ones of the last frame, for the next questions.
    near: Vec<(EntityId, Vec2, f32)>,
    /// From where the questions were asked.
    seen_from: Option<(Vec3, Quat)>,
    /// The kind that the next click puts down.
    pub placing: Option<String>,
    held: Option<Placing>,
    /// The kind and the place of one that was put down before the project's names have its kind.
    waiting: Option<(String, Vec3, Option<Quat>)>,
    pub keeps: Keeps,
}

/// What Hex remembers for a project beside its files, in `.hex/markers.json`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Keeps {
    /// The kinds that aren't shown in the view.
    pub hidden: HashSet<String>,
    /// The kinds that a click goes through.
    pub locked: HashSet<String>,
    /// The kind that was put down last.
    pub last: Option<String>,
}

impl Keeps {
    fn file(root: &Path) -> PathBuf {
        root.join(".hex").join("markers.json")
    }

    pub fn read(root: &Path) -> Self {
        std::fs::read_to_string(Self::file(root)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn write(&self, root: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        crate::editor::write_atomic(&Self::file(root), text.as_bytes()).map_err(|error| error.to_string())
    }
}

/// Every mark of a scene, in the order of the scene.
fn collect(scene: &DocumentWorld3D, document: &Document, index: &Index) -> Vec<Mark> {
    let mut out = vec![];
    scene.each(&mut |node| {
        let Some(at) = scene.index_of(node.id) else { return };
        let is_own = scene.is_of_the_document(node.id);
        let kinds = node.kinds().find_map(|kind| index.kind(kind));
        let (kind, icon, color, shape) = if let Some(kind) = kinds {
            let marker = &kind.kind.marker;
            (Some(kind.kind.name.clone()), Some(marker.icon), marker.color, marker.shape)
        } else if let Some((kind, icon, color)) = OF_ENGINE.iter().find(|(kind, ..)| node.kinds().any(|one| one == *kind)) {
            (None, Some(*icon), *color, if [VOLUME, FOG, "AudioArea3D"].contains(kind) { Shape::Volume } else { Shape::Point })
        } else if is_own && node.kinds().next().is_none() && node.is_leaf() && document.entities[at].base.is_none() {
            (None, None, 0xC9C4DA, Shape::Point)
        } else {
            return;
        };
        let sign = icon.and_then(|icon| Icon::named(icon_of(icon)));
        out.push(Mark { id: node.id, index: at, name: (&*node.name).into(), kind, icon, sign, color: color_of(color), shape });
    });
    out
}

impl Placing {
    /// The place on the level of its foot that it looks toward.
    fn toward(&self) -> Option<Vec3> {
        plane_meets(self.pulled?, self.spot?, Vec3::Y)
    }
}

impl Marks {
    /// Brings the marks to what the scene has. A drag moves them without a word in the document.
    pub fn follow(&mut self, sight: &Sight<'_>, document: &Document, names: &ProjectNames) {
        let of = (document.revision(), names.revision);
        let is_new = self.made_of != Some(of) && sight.scene.is_up_to_date(document);
        if is_new {
            self.marks = collect(sight.scene, document, &names.index);
            self.made_of = Some(of);
            self.forget_behind();
        }
        if is_new || sight.moves || self.places.len() != self.marks.len() {
            let place = |mark: &Mark| sight.scene.world.world_matrix(mark.id).map_or(Affine3A::IDENTITY, Affine3A::from);
            self.places.clear();
            self.places.extend(self.marks.iter().map(place));
        }
        let from = (sight.eye.position, sight.eye.rotation());
        if self.seen_from != Some(from) {
            self.seen_from = Some(from);
            self.forget_behind();
        }
    }

    /// Whether they are those of these revisions of the document and of the names.
    pub fn is_of(&self, of: (u64, u64)) -> bool {
        self.made_of == Some(of)
    }

    fn forget_behind(&mut self) {
        self.behind.clear();
        self.asking.clear();
    }

    /// Takes the answers of the renderer and asks the next questions. Whether some are still open.
    pub fn look_behind(&mut self, sight: &Sight<'_>, size: Vec2) -> bool {
        let Self { behind, asking, near, .. } = self;
        asking.retain(|(id, away, ticket)| match sight.extractor.picked(*ticket) {
            PickAnswer::Pending => true,
            PickAnswer::Nothing => behind.insert(*id, false).is_some() && false,
            PickAnswer::Hit(hit) => {
                // What a mark itself stands on isn't before it.
                behind.insert(*id, hit.position.distance(sight.eye.position) < away - 0.35);
                false
            }
        });
        let scale = Vec2::new(sight.extent[0] as f32, sight.extent[1] as f32) / size.max(Vec2::ONE);
        for (id, at, away) in near.iter() {
            if asking.len() >= QUESTIONS {
                break;
            }
            if behind.contains_key(id) || asking.iter().any(|(other, ..)| other == id) {
                continue;
            }
            let pixel = (*at * scale).as_uvec2();
            asking.push((*id, *away, sight.extractor.pick(0, [pixel.x, pixel.y])));
        }
        !asking.is_empty()
    }

    pub fn all(&self) -> impl Iterator<Item = (&Mark, &Affine3A)> {
        self.marks.iter().zip(&self.places)
    }

    /// The one behind a sign of the overlay.
    pub fn of_sign(&self, id: u32) -> Option<&Mark> {
        self.marks.get(id as usize)
    }

    /// Puts what is in sight over the scene: the icons, and what the kinds of the shown ones look like. `pointer` is where it is while
    /// it is over the scene.
    pub fn lay(&mut self, over: &mut OverScene, sight: &CameraSight, scene: &DocumentWorld3D, chosen: &[usize], (pointer, resized): (Option<Vec2>, Option<usize>), hides_lights: bool) {
        let Self { marks, places, keeps, behind, near, .. } = self;
        // Thousands that are chosen at once are as many as any others.
        let chosen: HashSet<usize> = chosen.iter().copied().take(MOST_CHOSEN).collect();
        let there = marks.iter().zip(&*places).enumerate();
        let there = there.filter(|(_, (mark, _))| {
            !mark.is_of(&keeps.hidden) && scene.world.hierarchy_enabled(mark.id) && !(hides_lights && mark.icon == Some("light"))
        });
        let there = there.map(|(number, (mark, place))| SignPlace {
            id: number as u32,
            at: mark.sign_at(place),
            is_chosen: chosen.contains(&mark.index),
        });
        let is_behind = |mark: &Mark| behind.get(&mark.id).copied().unwrap_or(false);
        over.signs.fill(sight, sight.area(), there, |id, away| {
            let mark = &marks[id as usize];
            Sign {
                name: mark.name.clone(),
                icon: mark.sign,
                color: mark.color,
                is_named: away < NAMED,
                is_hidden: is_behind(mark),
                is_locked: mark.is_of(&keeps.locked),
            }
        });
        near.clear();
        for (id, point) in over.signs.nearest().take(ASKED) {
            let place = Vec3::from(places[id as usize].translation);
            near.push((marks[id as usize].id, point - sight.area().min(), place.distance(sight.camera().position)));
        }
        let under = pointer.and_then(|point| over.signs.at(point));
        for (id, _) in over.signs.nearest().rev() {
            let (mark, place) = (&marks[id as usize], places[id as usize]);
            let is_chosen = chosen.contains(&mark.index);
            let is_marked = is_chosen || under == Some(id);
            let color = if is_behind(mark) && !is_chosen { mark.color.with_alpha(HIDDEN) } else { mark.color };
            match mark.shape {
                Shape::Volume => {
                    volume(scene, mark, place, color, is_marked).for_each(|shape| over.shapes.push(shape));
                    let fog = scene.world.get::<FogVolume3D>(mark.id).into_iter();
                    fog.flat_map(|fog| fog_shapes(fog, place, color, is_marked)).for_each(|shape| over.shapes.push(shape));
                    if Some(mark.index) != resized && let Some(area) = scene.world.get::<AudioArea3D>(mark.id) {
                        audio_area_shapes(area, place, color, is_marked).for_each(|shape| over.shapes.push(shape));
                    }
                }
                Shape::Figure => over.shapes.push(figure(place, color)),
                Shape::Point => {}
            }
            if mark.shape == Shape::Figure || is_marked {
                over.shapes.push(way(place, color));
            }
        }
    }
}

/// Somebody of [`TALL`] metres who stands there, for whether there is room for one.
fn figure(place: Affine3A, color: Color) -> overlay::Shape {
    let form = Form::Figure { foot: place.translation.into(), tall: TALL };
    overlay::Shape::new(form).filled(color.with_alpha(color.a * 0.42)).lined(1.0, color)
}

/// Which way it looks.
fn way(place: Affine3A, color: Color) -> overlay::Shape {
    let from = Vec3::from(place.translation);
    let to = from + place.transform_vector3(Vec3::NEG_Z).normalize_or_zero() * WAY[0];
    let side = place.transform_vector3(Vec3::X).normalize_or_zero() * WAY[1];
    overlay::Shape::new(Form::Arrow { from, to, side }).lined(2.0, color)
}

/// The colliders of a volume, see-through in the color of its kind.
fn volume<'a>(scene: &'a DocumentWorld3D, mark: &'a Mark, place: Affine3A, color: Color, is_marked: bool) -> impl Iterator<Item = overlay::Shape> + 'a {
    let world = &scene.world;
    let own = [mark.id].into_iter().chain(world.children_of(mark.id).unwrap_or_default().iter().copied());
    // So far around it its fog and its colors fade in.
    let blend = world.get::<EnvironmentVolume3D>(mark.id).map_or(0.0, |volume| volume.blend);
    let (fill, line) = if is_marked { (0.14, 1.8) } else { (0.07, 1.0) };
    own.flat_map(move |id| {
        let own = world.get::<Collider3D>(id).map(|collider| {
            let place = if id == mark.id { place } else { world.world_matrix(id).map_or(place, Affine3A::from) };
            (place * Affine3A::from_translation(collider.offset), half_of(collider))
        });
        let around = own.filter(|_| is_marked && blend > 0.0).map(|(place, half)| {
            // In metres, however large the entity is.
            let (scale, ..) = place.to_scale_rotation_translation();
            let half = half + Vec3::splat(blend) / scale.abs().max(Vec3::splat(1e-3));
            overlay::Shape::new(Form::Box { place, half }).lined(1.0, color.with_alpha(color.a * 0.4))
        });
        let own = own.map(|(place, half)| {
            overlay::Shape::new(Form::Box { place, half }).filled(color.with_alpha(color.a * fill)).lined(line, color)
        });
        own.into_iter().chain(around)
    })
}

/// The outline of the fog of a place, and for a marked one the part inside of it where the fog has its full density.
fn fog_shapes(fog: &FogVolume3D, place: Affine3A, color: Color, is_marked: bool) -> impl Iterator<Item = overlay::Shape> + use<> {
    let half = fog.size.abs() * 0.5;
    let form = |half| match fog.shape {
        FogShape3D::Box => Form::Box { place, half },
        FogShape3D::Sphere => Form::Ellipsoid { place, half },
    };
    let (fill, line) = if is_marked { (0.14, 1.8) } else { (0.07, 1.0) };
    let whole = overlay::Shape::new(form(half)).filled(color.with_alpha(color.a * fill)).lined(line, color);
    let full = 1.0 - fog.edge_fade.clamp(0.0, 1.0);
    let inner = (is_marked && full > 0.0 && full < 1.0).then(|| overlay::Shape::new(form(half * full)).lined(1.0, color.with_alpha(color.a * 0.4)));
    [whole].into_iter().chain(inner)
}

pub(super) fn audio_area_shapes(area: &AudioArea3D, place: Affine3A, color: Color, is_marked: bool) -> impl Iterator<Item = overlay::Shape> + use<> {
    let shapes = area.outline(place.into()).map(|(pose, half)| {
        let place = Affine3A::from(pose);
        let form = |half| match area.shape {
            AudioAreaShape3D::Box => Form::Box { place, half },
            AudioAreaShape3D::Sphere => Form::Ellipsoid { place, half },
        };
        let inner = overlay::Shape::new(form(half)).lined(if is_marked { 1.8 } else { 1.0 }, color);
        let outer = (is_marked && area.fade.is_finite() && area.fade > 0.0).then(|| {
            overlay::Shape::new(form(half + Vec3::splat(area.fade))).lined(1.0, color.with_alpha(color.a * 0.55))
        });
        [Some(inner), outer]
    });
    shapes.into_iter().flatten().flatten()
}

/// Half of the box around a collider.
pub(super) fn half_of(collider: &Collider3D) -> Vec3 {
    use horizon::components3d::ColliderShape3D as Of;
    match collider.shape {
        Of::Sphere => Vec3::splat(collider.radius),
        Of::Capsule | Of::Cylinder => Vec3::new(collider.radius, collider.height * 0.5, collider.radius),
        _ => collider.size * 0.5,
    }
}

impl EngineWorkspaceView {
    /// Puts the marks over the scene, and what one sees while one of them is put down.
    pub(super) fn lay_marks(&self, over: &mut OverScene, camera: &CameraSight, sight: &Sight<'_>, pointer: Option<Vec2>, resized: Option<usize>, hides_lights: bool) {
        let Some(document) = &self.document else { return };
        let mut marks = self.marks.borrow_mut();
        marks.follow(sight, document, &self.names);
        marks.lay(over, camera, sight.scene, &self.chosen(), (pointer, resized), hides_lights);
        let placing = marks.placing.as_ref().and_then(|kind| self.names.index.kind(kind));
        let Some(kind) = placing else { return };
        let marker = &kind.kind.marker;
        let color = color_of(marker.color);
        if let Some(held) = &marks.held
            && let Some(spot) = held.spot
        {
            let place = Affine3A::from_rotation_translation(facing(spot, held.toward()).unwrap_or(Quat::IDENTITY), spot);
            if marker.shape == Shape::Figure {
                over.shapes.push(figure(place, color));
            }
            over.shapes.push(way(place, color));
        }
        let says = format!("Click to place {}, drag to rotate. Esc cancels, M shows other types.", kind.kind.name);
        let sign = Icon::named(icon_of(marker.icon)).map_or(PlateSign::Nothing, |icon| PlateSign::Icon(icon, color));
        over.plates.push(Plate::new(PlateCorner::BottomLeft).with(sign, says));
    }

    /// M: the last kind is put down, and once more it opens the list of all of them.
    pub(super) fn place_marks(&mut self) {
        if !self.is_3d() {
            return;
        }
        let is_on = self.marks.get_mut().placing.is_some();
        let last = self.marks.get_mut().keeps.last.clone().filter(|last| self.names.index.kind(last).is_some());
        match last {
            Some(last) if !is_on => self.place_kind(&last),
            _ if matches!(self.popup, Some(Popup::Kinds)) => self.popup = None,
            _ => self.popup = Some(Popup::Kinds),
        }
    }

    pub(super) fn places_marks(&self) -> bool {
        self.marks.borrow().placing.is_some()
    }

    /// The keys of the markers: M, and Escape while one is put down. Whether it was one.
    pub(super) fn mark_key(&mut self, key: Key, primary: bool, open: bool) -> bool {
        let lists = matches!(self.popup, Some(Popup::Kinds)) && self.edit.is_none();
        let is_busy = self.view3d.get_mut().as_ref().is_none_or(|view| view.is_held());
        match key {
            Key::Escape if !open => self.end_placing(),
            Key::M if !primary && !is_busy && (!open || lists) => {
                self.place_marks();
                true
            }
            _ => false,
        }
    }

    /// From now on a click puts down one of this kind.
    pub(super) fn place_kind(&mut self, kind: &str) {
        self.popup = None;
        let marks = self.marks.get_mut();
        marks.placing = Some(kind.to_owned());
        if marks.keeps.last.as_deref() != Some(kind) {
            marks.keeps.last = Some(kind.to_owned());
            self.keep_marks();
        }
    }

    pub(super) fn end_placing(&mut self) -> bool {
        let marks = self.marks.get_mut();
        marks.held = None;
        marks.placing.take().is_some()
    }

    /// Remembers what isn't in the files of the project.
    pub(super) fn keep_marks(&mut self) {
        let Some(root) = self.root.clone() else { return };
        let written = self.marks.get_mut().keeps.write(&root);
        if let Err(error) = written {
            self.push_console(format!("Can't save the marker settings: {error}"), true);
        }
    }

    /// The lines of the list that M opens.
    pub(super) fn kind_menu(&self) -> Vec<(String, Hit)> {
        let kinds = self.names.index.kinds.iter().map(|kind| (kind.kind.name.clone(), Hit::PlaceKind(kind.kind.name.clone())));
        kinds.chain([("New Type...".into(), Hit::NewKind)]).collect()
    }

    /// Begins to put one down where the pointer is. `asked` is what the view was asked about that place.
    pub(super) fn begin_mark(&mut self, asked: super::viewport3d::Dropped, at: Vec2) {
        self.marks.get_mut().held = Some(Placing { asked, from: at, spot: None, pulled: None, let_go: false });
    }

    /// The pointer moved with the button held. `ray` is where it looks now.
    pub(super) fn turn_mark(&mut self, at: Vec2, ray: (Vec3, Vec3)) {
        const PULLED: f32 = 8.0;
        let Some(held) = &mut self.marks.get_mut().held else { return };
        if held.let_go {
            return;
        }
        held.pulled = (at.distance(held.from) > PULLED).then_some(ray);
    }

    /// How the held one is turned if the renderer says that it stands here.
    #[cfg(test)]
    pub(super) fn turn_at(&mut self, spot: Vec3) -> Option<Quat> {
        let held = self.marks.get_mut().held.as_mut().unwrap();
        held.spot = Some(spot);
        facing(spot, held.toward())
    }

    pub(super) fn let_mark_go(&mut self, keep: bool) {
        let marks = self.marks.get_mut();
        match &mut marks.held {
            Some(held) if keep => held.let_go = true,
            held => *held = None,
        }
    }

    /// Takes the answers of the renderer. `answer` tells what is under the pointer for a question.
    pub(super) fn tick_marks(&mut self, ctx: &mut EventCtx) {
        let area = self.view_area.get();
        let held = self.view3d.borrow();
        let Some(view) = &*held else { return };
        let marks = self.marks.get_mut();
        // Before its first frame the renderer has no answer, and the scene asks for that one itself.
        if view.stage.extractor.was_drawn() && marks.look_behind(&view.sight(), area.size()) {
            ctx.redraw_after(0.03);
        }
        let mut done = None;
        if let Some(placing) = &mut marks.held {
            if placing.spot.is_none() {
                placing.spot = view.answer(&placing.asked).map(|(at, _)| at);
            }
            match placing.spot {
                Some(spot) if placing.let_go => done = Some((spot, facing(spot, placing.toward()))),
                _ => {}
            }
            ctx.redraw();
        }
        drop(held);
        if let Some((spot, turn)) = done {
            let marks = self.marks.get_mut();
            marks.held = None;
            if let Some(kind) = marks.placing.clone() {
                self.put_mark(&kind, spot, turn);
            }
        }
    }

    /// Puts down what waited for the names of the project, once they are read.
    pub(super) fn put_waiting(&mut self) {
        if self.names.is_reading() {
            return;
        }
        if let Some((kind, at, turn)) = self.marks.get_mut().waiting.take() {
            self.put_mark(&kind, at, turn);
        }
    }

    /// A new entity with a component of a kind, with a box for a volume, and with the behaviours that belong to such a
    /// marker. A kind that was made a moment ago isn't known yet, and neither is what belongs to it, so that one waits.
    pub(super) fn put_mark(&mut self, kind: &str, at: Vec3, turn: Option<Quat>) {
        if self.names.index.kind(kind).is_none() && self.names.is_reading() {
            self.marks.get_mut().waiting = Some((kind.to_owned(), at, turn));
            return;
        }
        let shape = self.names.index.kind(kind).map(|kind| kind.kind.marker.shape);
        let Some(document) = &mut self.document else { return };
        // In a prefab it is below the root.
        let under = document.place_for(None);
        let name = document.free_name(under, kind);
        let mut parts = vec![(kind, vec![])];
        if shape == Some(Shape::Volume) {
            let fields = ["shape: box", "size: (4, 2, 4)", "offset: (0, 1, 0)", "sensor: true"];
            parts.push(("Collider3D", fields.map(str::to_owned).into()));
        }
        let there: Vec<_> = parts.iter().map(|(kind, _)| (instance_name(kind, &[]), (*kind).to_owned())).collect();
        let belongs = |rule: &&Rule| rule.expects.iter().any(|(_, ty)| ty == kind) && rule.expects.iter().all(|part| there.contains(part));
        parts.extend(self.names.index.rules.iter().filter(belongs).map(|rule| (&*rule.name, vec![])));
        // Whole centimetres and degrees are as fine as one wants to see in the text.
        let at = (at * 100.0).round() / 100.0;
        let turn = turn.map(|turn| Place3::angles(turn).round()).filter(|turn| *turn != Vec3::ZERO);
        let result = document.create_with(&name, at, turn, &parts);
        let added = document.entities.iter().position(|node| node.parent == under && node.name == name);
        self.result(result);
        if added.is_some() {
            self.select(added);
        }
    }
}

/// How something at `spot` stands that looks toward a place on its level.
fn facing(spot: Vec3, toward: Option<Vec3>) -> Option<Quat> {
    let way = toward? - spot;
    (way.x.hypot(way.z) > 0.05).then(|| Quat::from_rotation_y((-way.x).atan2(-way.z)))
}

/// The place of the marks in the view. Drawing has only a shared hold of it.
pub(super) type Held = RefCell<Marks>;

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use horizon_core::Rect;
    use horizon_graphics::{Canvas, Font};
    use horizon_ui::Paint;

    use super::*;

    const KINDS: &str = "@marker(icon: person, color: 0x5AA9E6, shape: figure)\ncomponent SpawnPoint {\n    team: int = 0,\n}\n\n\
        @marker(icon: danger, color: 0xE8655F, shape: volume)\ncomponent KillZone {}\n";

    fn project(name: &str, scene: &str) -> (PathBuf, ProjectNames, Document, DocumentWorld3D) {
        let root = std::env::temp_dir().join(format!("hex-marks-{name}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        std::fs::write(root.join("scripts/Markers.hor"), KINDS).unwrap();
        let base = "prefab 3d\nentity Base {\n    entity Inner {\n        position: (0, 0, 2),\n        SpawnPoint spawn {},\n    },\n}\n";
        std::fs::write(root.join("prefabs/base.prefab.hor"), base).unwrap();
        let mut names = ProjectNames::default();
        names.read_now(&root, &[root.join("scripts/Markers.hor")]);
        let document = Document::parse(root.join("Main.scene.hor"), scene.into()).unwrap();
        let mut world = DocumentWorld3D::new(&root);
        world.read(&document);
        (root, names, document, world)
    }

    fn sight<'a>(eye: &'a ViewCamera, scene: &'a DocumentWorld3D, extractor: &'a Extractor3D) -> Sight<'a> {
        Sight { eye, scene, extractor, extent: [1000, 700], moves: false }
    }

    #[test]
    fn every_icon_is_in_the_font() {
        for icon in IN_THE_FONT.into_iter().chain([CLOUD]) {
            assert!(crate::theme::Theme::codicon(icon).is_some(), "{icon}");
        }
    }

    #[test]
    fn what_has_no_look_gets_an_icon_and_a_prefab_brings_its_own() {
        let scene = "scene 3d\nentity Start {\n    SpawnPoint spawn {},\n}\nentity Lamp {\n    OmniLight3D light {},\n}\n\
            entity Box {\n    PrototypeBlock3D block {},\n}\nentity Note {\n    position: (1, 0, 0),\n}\nentity Yard: prefabs.base {\n    position: (4, 0, 0),\n}\n\
            entity Group {\n    entity Child {\n        KillZone zone {},\n    },\n}\n";
        let (root, names, document, world) = project("kinds", scene);
        let marks = collect(&world, &document, &names.index);
        let shown: Vec<_> = marks.iter().map(|mark| (&*mark.name, mark.index, mark.kind.as_deref(), mark.icon)).collect();
        assert_eq!(
            shown,
            [
                ("Start", 0, Some("SpawnPoint"), Some("person")),
                ("Lamp", 1, None, Some("light")),
                ("Note", 3, None, None),
                // A click on what comes from a prefab chooses its copy.
                ("Inner", 4, Some("SpawnPoint"), Some("person")),
                ("Child", 6, Some("KillZone"), Some("danger")),
            ]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fog_is_shown_as_large_as_it_is() {
        let scene = "scene 3d\nentity Pond {\n    position: (0, 1, -8),\n    FogVolume3D mist { shape: sphere, size: (6, 2, 4), edge_fade: 0.5 },\n}\n";
        let (root, names, document, world) = project("fog", scene);
        let marks = collect(&world, &document, &names.index);
        assert_eq!((marks[0].shape, marks[0].icon), (Shape::Volume, Some(CLOUD)));
        let fog = world.world.get::<FogVolume3D>(marks[0].id).unwrap();
        let halves = |fog: &FogVolume3D, is_marked| {
            let half = |shape: overlay::Shape| match shape.form {
                Form::Box { half, .. } => ("box", half),
                Form::Ellipsoid { half, .. } => ("sphere", half),
                other => panic!("{other:?}"),
            };
            fog_shapes(fog, Affine3A::IDENTITY, Color::WHITE, is_marked).map(half).collect::<Vec<_>>()
        };
        let whole = ("sphere", Vec3::new(3.0, 1.0, 2.0));
        assert_eq!(halves(fog, false), [whole]);
        assert_eq!(halves(fog, true), [whole, ("sphere", Vec3::new(1.5, 0.5, 1.0))]);
        assert_eq!(halves(&FogVolume3D { edge_fade: 0.0, ..Default::default() }, true), [("box", Vec3::new(5.0, 2.0, 5.0))]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ten_thousand_marks_are_painted_in_a_moment() {
        let entities: String = (0..10_000)
            .map(|i| format!("entity P{i} {{\n    position: ({}, 0, {}),\n    SpawnPoint spawn {{}},\n}}\n", i % 100, -(i / 100)))
            .collect();
        let (root, names, document, world) = project("many", &format!("scene 3d\n{entities}"));
        let (eye, extractor) = (ViewCamera::default(), Extractor3D::default());
        let sight = sight(&eye, &world, &extractor);
        let (mut marks, area) = (Marks::default(), Rect::new(0.0, 0.0, 1000.0, 700.0));
        let (camera, mut over) = (eye.sight(area), OverScene::default());
        let (font, theme) = (Font::default(), horizon_ui::Theme::default());
        let mut took = f64::MAX;
        let mut count = 0;
        for _ in 0..8 {
            let mut canvas = Canvas::new();
            let mut ctx = Paint {
                canvas: &mut canvas,
                font: &font,
                theme: &theme,
                bounds: area,
                viewport: area,
                scale: 1.0,
                focused: false,
                hovered: false,
                pressed: false,
                enabled: true,
            };
            let from = Instant::now();
            marks.follow(&sight, &document, &names);
            over.clear();
            marks.lay(&mut over, &camera, &world, &[], (None, None), false);
            over.lay(&font, area);
            over.paint(&mut ctx, &camera, None);
            took = took.min(from.elapsed().as_secs_f64());
            count = over.signs.nearest().count();
        }
        assert_eq!(marks.marks.len(), 10_000);
        // One in each square of 28 logical pixels at most.
        assert!((1..=36 * 25).contains(&count), "{count}");
        println!("10,000 marks, {count} shown, {:.2} ms a frame", took * 1000.0);
        // A build without optimising is far slower than what anybody uses.
        let most = if cfg!(debug_assertions) { 0.12 } else { 0.004 };
        assert!(took < most, "{:.2} ms", took * 1000.0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_marker_looks_where_it_was_pulled() {
        let ahead = |turn: Quat| turn * Vec3::NEG_Z;
        let spot = Vec3::new(1.0, 0.5, 2.0);
        for way in [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::new(0.6, 0.0, -0.8)] {
            let turn = facing(spot, Some(spot + way * 3.0)).unwrap();
            assert!(ahead(turn).distance(way) < 1e-4, "{way}");
        }
        assert_eq!(facing(spot, Some(spot)), None);
    }

    #[test]
    fn what_is_remembered_comes_back() {
        let root = std::env::temp_dir().join(format!("hex-marks-keeps-{}", std::process::id()));
        let keeps = Keeps { hidden: ["A".to_owned()].into(), locked: ["B".to_owned()].into(), last: Some("A".into()) };
        keeps.write(&root).unwrap();
        assert_eq!(Keeps::read(&root), keeps);
        std::fs::write(Keeps::file(&root), "nonsense").unwrap();
        assert_eq!(Keeps::read(&root), Keeps::default());
        let _ = std::fs::remove_dir_all(root);
    }
}
