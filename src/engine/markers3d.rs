//! The icons of what has no look of its own in the 3D view: the markers of the project, cameras, lamps, sounds and
//! entities that only have a name. They are clicked like anything else, and M puts new ones down.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon::components3d::{Collider3D, EnvironmentVolume3D};
use horizon::render3d::{PickAnswer, PickTicket};
use horizon::scene::EntityId;
use horizon::scene3d::Extractor3D;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_input::Key;
use horizon_ui::{EventCtx, Paint};
use hidl_compiler::markers::{self, Shape};

use horizon::scene_view::ViewCamera;
use super::document::{Document, Place3, instance_name};
use super::environment3d::VOLUME;
use super::project_names::{Index, ProjectNames, Rule};
use super::world3d::DocumentWorld3D;
use super::{Button, EngineWorkspaceView, Hit, Popup, Region, gizmos3d, icon, label};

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
    ("Grey", 0xC9C4DA),
];

/// What the engine's own components without a look get, in the order that counts when an entity has several.
const OF_ENGINE: &[(&str, &str, u32)] = &[
    ("Camera3D", "camera", 0xC9C4DA),
    ("DirectionalLight3D", "light", 0xE9D35B),
    ("OmniLight3D", "light", 0xE9D35B),
    ("SpotLight3D", "light", 0xE9D35B),
    ("AudioSource3D", "sound", 0x5CCFCB),
    ("AudioListener3D", "radio", 0x5CCFCB),
    (VOLUME, CLOUD, 0x5CCFCB),
];

/// The icon of a place with fog and colors of its own. No kind of marker can have it.
const CLOUD: &str = "cloud";

/// How tall the figure is that stands at a place, in metres.
const TALL: f32 = 1.8;
/// Half of an icon, in pixels.
const HALF: f32 = 11.0;
/// One icon for each square of so many pixels, the nearest one, so that ten thousand cost no more than a few hundred.
const CELL: f32 = 28.0;
/// How many places are asked at a time whether something is before them. The renderer keeps sixteen questions, and a
/// click and a drag need some of them.
const QUESTIONS: usize = 4;
/// How many of the nearest are asked about.
const ASKED: usize = 64;
/// So many of the chosen are shown even where others are nearer.
const MOST_CHOSEN: usize = 200;
/// Closer than this, in metres, an icon has its name beside it.
const NAMED: f32 = 14.0;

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
    pub name: String,
    /// The kind of marker it is, if it is one.
    pub kind: Option<String>,
    /// `None` for an entity that only has a name, which gets a grey cross.
    pub icon: Option<&'static str>,
    pub color: Color,
    pub shape: Shape,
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
            (None, Some(*icon), *color, if *kind == VOLUME { Shape::Volume } else { Shape::Point })
        } else if is_own && node.kinds().next().is_none() && node.is_leaf() && document.entities[at].base.is_none() {
            (None, None, 0xC9C4DA, Shape::Point)
        } else {
            return;
        };
        out.push(Mark { id: node.id, index: at, name: node.name.to_owned(), kind, icon, color: color_of(color), shape });
    });
    out
}

impl Placing {
    /// The place on the level of its foot that it looks toward.
    fn toward(&self) -> Option<Vec3> {
        gizmos3d::meets(self.pulled?, self.spot?, Vec3::Y)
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

    /// Puts what the scene has into the view: at most one icon in each square, the nearest one, and all that are chosen.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        ctx: &mut Paint<'_>,
        area: Rect,
        sight: &Sight<'_>,
        chosen: &[usize],
        hover: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let (eye, size) = (sight.eye, area.size());
        let (ahead, cells) = (eye.ahead(), (size / CELL).ceil().as_uvec2());
        let mut nearest: Vec<Option<(f32, usize)>> = vec![None; (cells.x * cells.y) as usize];
        let mut shown: Vec<(usize, Vec2, f32)> = vec![];
        // Thousands that are chosen at once are as many as any others.
        let chosen: HashSet<usize> = chosen.iter().copied().take(MOST_CHOSEN).collect();
        for (number, (mark, place)) in self.marks.iter().zip(&self.places).enumerate() {
            let at = Vec3::from(place.translation) + Vec3::Y * if mark.shape == Shape::Figure { TALL + 0.25 } else { 0.0 };
            let away = (at - eye.position).dot(ahead);
            if away <= 0.05 && !eye.is_orthographic {
                continue;
            }
            if mark.kind.as_ref().is_some_and(|kind| self.keeps.hidden.contains(kind)) {
                continue;
            }
            let Some(point) = eye.on_screen(at, size) else { continue };
            if point.x < -HALF || point.y < -HALF || point.x > size.x + HALF || point.y > size.y + HALF {
                continue;
            }
            if !sight.scene.world.hierarchy_enabled(mark.id) {
                continue;
            }
            if chosen.contains(&mark.index) {
                shown.push((number, point, away));
                continue;
            }
            let cell = (point / CELL).max(Vec2::ZERO).as_uvec2().min(cells - 1);
            let held = &mut nearest[(cell.y * cells.x + cell.x) as usize];
            if held.is_none_or(|(other, _)| away < other) {
                *held = Some((away, number));
            }
        }
        for (away, number) in nearest.into_iter().flatten() {
            let up = if self.marks[number].shape == Shape::Figure { TALL + 0.25 } else { 0.0 };
            let at = Vec3::from(self.places[number].translation) + Vec3::Y * up;
            if let Some(point) = eye.on_screen(at, size) {
                shown.push((number, point, away));
            }
        }
        // The nearest ones last, so that they are on top and are what a click finds.
        shown.sort_by(|a, b| b.2.total_cmp(&a.2));
        self.near.clear();
        for (number, point, _) in shown.iter().rev().take(ASKED) {
            let place = Vec3::from(self.places[*number].translation);
            self.near.push((self.marks[*number].id, *point, place.distance(eye.position)));
        }
        ctx.canvas.clipped(area, |canvas| {
            for (number, point, away) in shown {
                let (mark, place) = (&self.marks[number], &self.places[number]);
                let is_chosen = chosen.contains(&mark.index);
                let is_behind = self.behind.get(&mark.id).copied().unwrap_or(false) && !is_chosen;
                let disc = Rect::from_min_size(area.min() + point - Vec2::splat(HALF), Vec2::splat(HALF * 2.0));
                let is_over = hover.is_some_and(|hover| disc.contains(hover));
                let strength = if is_behind { 0.38 } else { 1.0 };
                let color = mark.color.with_alpha(strength);
                if mark.shape == Shape::Volume {
                    paint_volume(canvas, eye, area, sight, mark, *place, color, is_chosen || is_over);
                }
                let near = away < NAMED;
                if mark.shape == Shape::Figure {
                    paint_figure(canvas, eye, area, *place, color);
                }
                if mark.shape == Shape::Figure || is_chosen || is_over {
                    paint_way(canvas, eye, area, *place, color);
                }
                paint_disc(canvas, ctx.font, disc, mark.icon, color, is_chosen || is_over);
                if near || is_chosen || is_over {
                    let at = Vec2::new(disc.right() + 5.0, disc.center().y - 8.0);
                    // Readable over a bright floor as well as over a dark one.
                    label(canvas, ctx.font, &mark.name, at.x + 1.0, at.y + 1.0, Color::BLACK.with_alpha(0.7 * strength));
                    label(canvas, ctx.font, &mark.name, at.x, at.y, Color::WHITE.with_alpha(strength));
                }
                let is_locked = mark.kind.as_ref().is_some_and(|kind| self.keeps.locked.contains(kind));
                // The handles of what is chosen are where its icon is.
                if !is_chosen && !is_locked
                    && let Some(rect) = disc.intersection(area)
                {
                    let kind = mark.kind.as_deref().or(mark.icon).unwrap_or("Only a name");
                    hits.push(Region::new(rect, Hit::Mark(mark.index), format!("{}  ·  {kind}", mark.name)));
                }
            }
        });
    }
}

/// An icon in its disc, also for lists and menus.
pub(super) fn paint_disc(
    canvas: &mut Canvas,
    font: &horizon_graphics::Font,
    disc: Rect,
    name: Option<&str>,
    color: Color,
    is_marked: bool,
) {
    let (middle, half) = (disc.center(), disc.width * 0.5);
    canvas.circle(middle, half + 1.0, Color::BLACK.with_alpha(0.55 * color.a));
    if is_marked {
        canvas.circle(middle, half + 2.5, Color::WHITE.with_alpha(0.9));
    }
    let Some(name) = name else {
        canvas.circle(middle, half, Color::rgb8(47, 45, 62).with_alpha(color.a));
        let arm = half * 0.42;
        canvas.line(middle - Vec2::new(arm, 0.0), middle + Vec2::new(arm, 0.0), 1.6, color);
        canvas.line(middle - Vec2::new(0.0, arm), middle + Vec2::new(0.0, arm), 1.6, color);
        return;
    };
    canvas.circle(middle, half, color);
    let ink = Color::rgb8(24, 22, 34).with_alpha(color.a);
    paint_glyph(canvas, font, disc, name, ink);
}

/// The icon of a kind without its disc.
pub(super) fn paint_glyph(canvas: &mut Canvas, font: &horizon_graphics::Font, area: Rect, name: &str, ink: Color) {
    icon(canvas, font, area, icon_of(name), "?", ink);
}

/// Somebody of [`TALL`] metres who stands there, for whether there is room for one.
fn paint_figure(canvas: &mut Canvas, eye: &ViewCamera, area: Rect, place: Affine3A, color: Color) {
    let foot = Vec3::from(place.translation);
    let (Some(low), Some(high)) = (eye.on_screen(foot, area.size()), eye.on_screen(foot + Vec3::Y * TALL, area.size())) else {
        return;
    };
    let tall = low.distance(high);
    // Seen from right above, or from far away, it is only a dot.
    if !(9.0..4000.0).contains(&tall) {
        return;
    }
    let up = (high - low) / tall;
    let side = Vec2::new(-up.y, up.x);
    let at = |along: f32, beside: f32| area.min() + low + up * tall * along + side * tall * beside;
    let soft = color.with_alpha(color.a * 0.42);
    let body = [
        (0.0, 0.05), (0.46, 0.085), (0.60, 0.145), (0.79, 0.125), (0.83, 0.05),
        (0.83, -0.05), (0.79, -0.125), (0.60, -0.145), (0.46, -0.085), (0.0, -0.05),
    ];
    let body = body.map(|(along, beside)| at(along, beside));
    canvas.fill_polygon(&body, soft);
    canvas.circle(at(0.925, 0.0), tall * 0.07, soft);
    canvas.stroke_polyline(&body, 1.0, color, true);
}

/// Which way it looks: a line on the ground with a tip.
fn paint_way(canvas: &mut Canvas, eye: &ViewCamera, area: Rect, place: Affine3A, color: Color) {
    let foot = Vec3::from(place.translation);
    let ahead = place.transform_vector3(Vec3::NEG_Z).normalize_or_zero();
    let side = place.transform_vector3(Vec3::X).normalize_or_zero();
    let on = |at: Vec3| eye.on_screen(at, area.size()).map(|at| area.min() + at);
    let tip = foot + ahead * 0.9;
    let corners = [foot, tip, tip - ahead * 0.25 + side * 0.14, tip - ahead * 0.25 - side * 0.14].map(on);
    if let [Some(foot), Some(tip), Some(left), Some(right)] = corners {
        canvas.line(foot, tip, 2.0, color);
        canvas.fill_convex_polygon(&[tip, left, right], color);
    }
}

/// The colliders of a volume, see-through in the color of its kind.
#[allow(clippy::too_many_arguments)]
fn paint_volume(
    canvas: &mut Canvas,
    eye: &ViewCamera,
    area: Rect,
    sight: &Sight<'_>,
    mark: &Mark,
    place: Affine3A,
    color: Color,
    is_marked: bool,
) {
    let world = &sight.scene.world;
    let own = [mark.id].into_iter().chain(world.children_of(mark.id).unwrap_or_default().iter().copied());
    for id in own {
        let Some(collider) = world.get::<Collider3D>(id) else { continue };
        let place = if id == mark.id { place } else { world.world_matrix(id).map_or(place, Affine3A::from) };
        let block = (place * Affine3A::from_translation(collider.offset), half_of(collider));
        let corner = |i: usize| {
            let sign = |bit: usize| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
            let at = block.0.transform_point3(Vec3::new(sign(0), sign(1), sign(2)) * block.1);
            eye.on_screen(at, area.size()).map(|at| area.min() + at)
        };
        let corners: [Option<Vec2>; 8] = std::array::from_fn(corner);
        let fill = color.with_alpha(color.a * if is_marked { 0.14 } else { 0.07 });
        for face in [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]] {
            if let [Some(a), Some(b), Some(c), Some(d)] = face.map(|at| corners[at]) {
                canvas.fill_convex_polygon(&[a, b, c, d], fill);
            }
        }
        for (a, b) in gizmos3d::edges(eye, area.size(), block) {
            canvas.line(area.min() + a, area.min() + b, if is_marked { 1.8 } else { 1.0 }, color);
        }
        // So far around it its fog and its colors fade in.
        let blend = world.get::<EnvironmentVolume3D>(mark.id).map_or(0.0, |volume| volume.blend);
        if is_marked && blend > 0.0 {
            // In metres, however large the entity is.
            let (scale, ..) = block.0.to_scale_rotation_translation();
            let around = block.1 + Vec3::splat(blend) / scale.abs().max(Vec3::splat(1e-3));
            for (a, b) in gizmos3d::edges(eye, area.size(), (block.0, around)) {
                canvas.line(area.min() + a, area.min() + b, 1.0, color.with_alpha(color.a * 0.4));
            }
        }
    }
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
    /// The marks of the view, painted before its handles.
    pub(super) fn paint_marks(&self, ctx: &mut Paint<'_>, area: Rect, sight: &Sight<'_>, hits: &mut Vec<Region>) {
        let Some(document) = &self.document else { return };
        let mut marks = self.marks.borrow_mut();
        marks.follow(sight, document, &self.names);
        marks.paint(ctx, area, sight, &self.chosen(), self.hover, hits);
        let placing = marks.placing.as_ref().and_then(|kind| self.names.index.kind(kind));
        let Some(kind) = placing else { return };
        let marker = &kind.kind.marker;
        if let Some(held) = &marks.held
            && let Some(spot) = held.spot
        {
            let place = Affine3A::from_rotation_translation(facing(spot, held.toward()).unwrap_or(Quat::IDENTITY), spot);
            ctx.canvas.clipped(area, |canvas| {
                if marker.shape == Shape::Figure {
                    paint_figure(canvas, sight.eye, area, place, color_of(marker.color));
                }
                paint_way(canvas, sight.eye, area, place, color_of(marker.color));
            });
        }
        let says = format!("Click to put down {}, pull to turn it. Esc ends it, M shows the other kinds.", kind.kind.name);
        let width = ctx.font.measure(&says, 13.0).x + 48.0;
        let rect = Rect::new(area.x + 8.0, area.bottom() - 66.0, width, 28.0);
        ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.popup());
        let disc = Rect::new(rect.x + 7.0, rect.y + 4.0, 20.0, 20.0);
        paint_disc(ctx.canvas, ctx.font, disc, Some(marker.icon), color_of(marker.color), false);
        label(ctx.canvas, ctx.font, &says, rect.x + 36.0, rect.y + 6.0, ctx.theme.text);
    }

    /// The button beside the tools.
    pub(super) fn paint_mark_button(&self, ctx: &mut Paint<'_>, rect: Rect, hits: &mut Vec<Region>) {
        let is_on = self.marks.borrow().placing.is_some();
        let over = self.hover.is_some_and(|point| rect.contains(point));
        let look = if is_on { Button::On } else { Button::Plain };
        super::icon_button(ctx, rect, Some(("location", "M")), "", look, over);
        hits.push(Region::new(rect, Hit::PlaceMarks, "Put down markers (M). M again chooses the kind"));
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
            self.push_console(format!("What Hex remembers of the markers is not saved: {error}"), true);
        }
    }

    /// The lines of the list that M opens.
    pub(super) fn kind_menu(&self) -> Vec<(String, Hit)> {
        let kinds = self.names.index.kinds.iter().map(|kind| (kind.kind.name.clone(), Hit::PlaceKind(kind.kind.name.clone())));
        kinds.chain([("New Kind...".into(), Hit::NewKind)]).collect()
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
        if marks.look_behind(&view.sight(), area.size()) {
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

    use horizon_graphics::Font;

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
    fn ten_thousand_marks_are_painted_in_a_moment() {
        let entities: String = (0..10_000)
            .map(|i| format!("entity P{i} {{\n    position: ({}, 0, {}),\n    SpawnPoint spawn {{}},\n}}\n", i % 100, -(i / 100)))
            .collect();
        let (root, names, document, world) = project("many", &format!("scene 3d\n{entities}"));
        let (eye, extractor) = (ViewCamera::default(), Extractor3D::default());
        let sight = sight(&eye, &world, &extractor);
        let (mut marks, area) = (Marks::default(), Rect::new(0.0, 0.0, 1000.0, 700.0));
        let (font, theme) = (Font::default(), horizon_ui::Theme::default());
        let mut took = f64::MAX;
        let mut count = 0;
        for _ in 0..8 {
            let (mut canvas, mut hits) = (Canvas::new(), vec![]);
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
            marks.paint(&mut ctx, area, &sight, &[], None, &mut hits);
            took = took.min(from.elapsed().as_secs_f64());
            count = hits.len();
        }
        assert_eq!(marks.marks.len(), 10_000);
        let squares = (1000.0 / CELL).ceil() * (700.0 / CELL).ceil();
        assert!(count > 0 && count as f32 <= squares, "{count}");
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
