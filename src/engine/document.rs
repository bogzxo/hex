use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use glam::{Affine2, Affine3A, EulerRot, Quat, Vec2, Vec3, Vec4};
use horizon::core::diagnostics::SlowRender;

use super::ground3d::Kept;
use super::growth_paint::{GrowthPaint, GrowthPaints, GrownStroke};
use super::lands::{Land, Lands, Sculpted};
use super::masks::{Mask, Masks, Painted};
use super::schema3d;

mod copies;
mod past;
mod strewn;
mod swap;
pub(super) use swap::{Art, Bounds, Fit, Swapped, With};

pub(super) use past::OwnStep;
pub use strewn::{SCATTER, is_prefab, recipe_fields, stem_of};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const UNDO_LIMIT: usize = 80;

/// A number no other text of a document has had in this process.
pub(super) fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A piece of the text and what comes in its place.
type Change = (Range<usize>, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Scene,
    Prefab,
}

impl Format {
    pub(super) fn prefab(self) -> bool {
        self == Self::Prefab
    }
}

/// What is between a pair of braces, as places in the text.
#[derive(Clone, Debug)]
struct Block {
    /// Behind the opening brace.
    start: usize,
    /// The end of the last thing in it that isn't a comment, `start` if there is none.
    tail: usize,
    /// The closing brace.
    close: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    /// One in a group of its component has the name of that before its own, `fog.density`.
    pub name: String,
    /// Where its name begins.
    start: usize,
    pub value: Range<usize>,
}

impl Field {
    pub fn name_place(&self) -> Range<usize> {
        self.start..self.start + self.name.len()
    }
}

/// Fields that a component has in a block of their own, `fog: { density: 0.4, },`.
#[derive(Clone, Debug)]
struct Group {
    name: String,
    /// Where its name begins.
    start: usize,
    /// The block with its braces.
    value: Range<usize>,
    block: Block,
}

/// Where fields are written: those that are there, the groups among them, and the block they are in.
#[derive(Clone, Copy)]
struct Written<'a> {
    fields: &'a [Field],
    /// `None` for an entity, which has the values of its prefab's groups as `environment.fog.density: 0.4`.
    groups: Option<&'a [Group]>,
    block: &'a Block,
}

impl Written<'_> {
    fn field(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name.eq_ignore_ascii_case(key))
    }

    fn group(&self, name: &str) -> Option<&Group> {
        self.groups.into_iter().flatten().find(|group| group.name.eq_ignore_ascii_case(name))
    }

    /// The group that `field` is in.
    fn group_with(&self, field: &Field) -> Option<&Group> {
        self.groups.into_iter().flatten().find(|group| group.value.contains(&field.start))
    }
}

/// What is written into an entity when several get something at once, see [`Document::write_all`].
#[derive(Clone, Debug)]
pub(super) enum Write {
    /// Fields of one of its components, or of the entity itself.
    Fields(Option<usize>, Vec<(String, String)>),
    Place(Place3),
    Transform(Transform),
    /// A new component with these fields. An entity that has one of the kind keeps it.
    Component(String, Vec<(String, String)>),
    NoComponent(usize),
    /// Takes a field of the entity itself away.
    NoField(String),
}

/// The components and the children that a prefab gives its copies, with what it has from prefabs of its own.
#[derive(Clone, Debug, Default)]
pub(super) struct Parts {
    /// Their kinds and names.
    components: Vec<(String, String)>,
    children: Vec<(String, Parts)>,
    pose: Pose,
}

/// The fields that say where something is, how it is turned and how large.
const POSE: [&str; 3] = ["position", "rotation", "scale"];

/// What a prefab says of each of [`POSE`].
type Pose = [Option<String>; POSE.len()];

/// Whether a field belongs to a copy itself. It isn't a change of its prefab.
pub(super) fn is_place(name: &str) -> bool {
    matches!(name, "position" | "name" | "locked")
}

/// How many prefabs may stand behind each other.
const MOST_BASES: usize = 32;

impl Parts {
    /// What the prefab `base` gives. `load` finds a prefab by the name a document has for it.
    pub fn of(base: &str, load: &mut dyn FnMut(&str) -> Result<Rc<Document>, String>) -> Result<Self, String> {
        let mut parts = Self::default();
        parts.inherit(base, load, 0)?;
        Ok(parts)
    }

    fn inherit(
        &mut self,
        base: &str,
        load: &mut dyn FnMut(&str) -> Result<Rc<Document>, String>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > MOST_BASES {
            return Err(format!("The prefab {base} contains itself"));
        }
        let prefab = load(base)?;
        if !prefab.format.prefab() || prefab.entities.is_empty() {
            return Err(format!("The prefab {base} has no editable root"));
        }
        self.add(&prefab, 0, load, depth + 1)
    }

    /// Puts what an entity says over what is there, as the game does.
    fn add(
        &mut self,
        doc: &Document,
        id: usize,
        load: &mut dyn FnMut(&str) -> Result<Rc<Document>, String>,
        depth: usize,
    ) -> Result<(), String> {
        let node = &doc.entities[id];
        if let Some(base) = &node.base {
            *self = Self::default();
            self.inherit(base, load, depth)?;
        }
        for (key, value) in POSE.iter().zip(&mut self.pose) {
            if let Some(own) = field_value(&node.fields, &doc.source, &[key]) {
                *value = Some(own.to_owned());
            }
        }
        for (_, name) in &node.removed {
            self.components.retain(|(_, other)| other != name);
            self.children.retain(|(other, _)| other != name);
        }
        for component in &node.components {
            if !self.components.iter().any(|(_, name)| *name == component.name) {
                self.components.push((component.kind.clone(), component.name.clone()));
            }
        }
        for child in doc.children_of(id) {
            let name = &doc.entities[child].name;
            let at = self.children.iter().position(|(other, _)| other == name).unwrap_or_else(|| {
                self.children.push((name.clone(), Self::default()));
                self.children.len() - 1
            });
            self.children[at].1.add(doc, child, load, depth)?;
        }
        Ok(())
    }

    /// Whether there is a component or a child of this name.
    fn gives(&self, name: &str) -> bool {
        self.components.iter().any(|(_, own)| own == name) || self.children.iter().any(|(own, _)| own == name)
    }

    /// Takes away what [`gives`](Self::gives) finds.
    fn take_away(&mut self, name: &str) {
        self.components.retain(|(_, own)| own != name);
        self.children.retain(|(own, _)| own != name);
    }

    /// Whether a component of a copy only changes one that the prefab gives.
    pub fn has(&self, component: &Component) -> bool {
        self.components.iter().any(|(kind, name)| *name == component.name && kind.eq_ignore_ascii_case(&component.kind))
    }

    /// The same as [`of`](Self::of) for a prefab of the project in `root`. It is read once, and again when one of its
    /// files changed. Nothing if it can't be read.
    fn known(root: &Path, base: &str) -> Option<Rc<Self>> {
        /// How long the files aren't looked at again. While something is dragged this is asked for in every frame.
        const LOOK_AGAIN: Duration = Duration::from_millis(500);
        let modified = |path: &Path| fs::metadata(path).and_then(|file| file.modified()).ok();
        KNOWN.with_borrow_mut(|known| {
            let key = (root.to_owned(), base.to_owned());
            if let Some(known) = known.get_mut(&key) {
                let is_new = known.looked.elapsed() < LOOK_AGAIN;
                if is_new || known.parts.is_some() && known.files.iter().all(|(path, time)| modified(path) == *time) {
                    if !is_new {
                        known.looked = Instant::now();
                    }
                    return known.parts.clone();
                }
            }
            let mut files = vec![];
            let parts = Self::of(base, &mut |name| {
                let path = super::prefabs::locate(root, name)?;
                files.push((path.clone(), modified(&path)));
                Document::load_alone(&path).map(Rc::new)
            });
            let parts = parts.ok().map(Rc::new);
            if known.len() > 512 {
                known.clear();
            }
            known.insert(key, Known { looked: Instant::now(), files, parts: parts.clone() });
            parts
        })
    }

    /// Reads every prefab again when it is asked for next, for whoever has seen that one changed.
    pub fn forget_known() {
        KNOWN.with_borrow_mut(HashMap::clear);
    }
}

/// What [`Parts::known`] has read.
struct Known {
    looked: Instant,
    files: Vec<(PathBuf, Option<SystemTime>)>,
    parts: Option<Rc<Parts>>,
}

thread_local! {
    static KNOWN: RefCell<HashMap<(PathBuf, String), Known>> = RefCell::default();
}

#[derive(Clone, Debug)]
pub(super) struct Component {
    pub kind: String,
    /// The instance name of `Kind name { ... }`.
    pub name: String,
    pub fields: Vec<Field>,
    groups: Vec<Group>,
    range: Range<usize>,
    name_range: Range<usize>,
    block: Block,
}

#[derive(Clone, Debug)]
pub(super) struct Entity {
    pub name: String,
    pub parent: Option<usize>,
    pub base: Option<String>,
    pub fields: Vec<Field>,
    pub components: Vec<Component>,
    /// What its prefab says of its place, which counts where it says nothing itself.
    given: Option<Arc<Pose>>,
    /// Each `remove` of something that the prefab gives, with its name.
    removed: Vec<(Range<usize>, String)>,
    range: Range<usize>,
    name_range: Range<usize>,
    block: Block,
}

impl Component {
    /// Where its kind stands.
    pub fn kind_place(&self) -> Range<usize> {
        self.range.start..self.range.start + self.kind.len()
    }
}

impl Entity {
    fn written(&self) -> Written<'_> {
        Written { fields: &self.fields, groups: None, block: &self.block }
    }

    pub fn component(&self, name: &str) -> Option<&Component> {
        self.components
            .iter()
            .find(|c| c.kind.eq_ignore_ascii_case(name))
    }

    /// The names of what it takes away of its prefab.
    pub fn removed_names(&self) -> impl Iterator<Item = &str> {
        self.removed.iter().map(|(_, name)| name.as_str())
    }

    /// What it says of `key`, or for its place what its prefab says.
    pub fn pose<'a>(&'a self, source: &'a str, key: &str) -> Option<&'a str> {
        field_value(&self.fields, source, &[key]).or_else(|| {
            let at = POSE.iter().position(|known| *known == key)?;
            self.given.as_ref()?[at].as_deref()
        })
    }

    pub fn transform(&self, source: &str) -> Transform {
        let value = |key: &str| self.pose(source, key);
        Transform {
            position: value("position").and_then(vector).unwrap_or(Vec2::ZERO),
            rotation: value("rotation").and_then(angle).unwrap_or(0.0),
            scale: value("scale").and_then(vector).unwrap_or(Vec2::ONE),
            size: value("size")
                .and_then(vector)
                .unwrap_or(Vec2::splat(40.0))
                .abs()
                .max(Vec2::ONE),
            pivot: value("origin").and_then(pivot_of).unwrap_or(Vec2::splat(0.5)),
        }
    }

    pub fn place(&self, source: &str) -> Place3 {
        let value = |key: &str| self.pose(source, key).and_then(vector3);
        let none = Place3::default();
        Place3 {
            position: value("position").unwrap_or(none.position),
            rotation: value("rotation").unwrap_or(none.rotation),
            scale: value("scale").unwrap_or(none.scale),
        }
    }

    pub fn visible(&self, source: &str) -> bool {
        field_value(&self.fields, source, &["enabled"]) != Some("false")
    }

    pub fn locked(&self, source: &str) -> bool {
        field_value(&self.fields, source, &["locked"]) == Some("true")
    }
}

/// Where an entity of a 3D document is in its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place3 {
    pub position: Vec3,
    /// Pitch, yaw and roll in degrees, as the file has them.
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Default for Place3 {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

impl Place3 {
    pub fn turn(self) -> Quat {
        let [x, y, z] = self.rotation.to_array().map(f32::to_radians);
        Quat::from_euler(EulerRot::YXZ, y, x, z)
    }

    pub fn matrix(self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(self.scale, self.turn(), self.position)
    }

    /// The nearest place to a matrix. What is sheared by it has none that is the same.
    pub fn of(matrix: Affine3A) -> Self {
        let (scale, turn, position) = matrix.to_scale_rotation_translation();
        Self {
            position,
            rotation: Self::angles(turn),
            scale,
        }
    }

    pub fn angles(turn: Quat) -> Vec3 {
        let (y, x, z) = turn.normalize().to_euler(EulerRot::YXZ);
        Vec3::new(x, y, z).map(f32::to_degrees)
    }
}

/// Where an entity of a 2D document is in its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Transform {
    pub position: Vec2,
    /// In degrees, counter-clockwise, as the file has it.
    pub rotation: f32,
    pub scale: Vec2,
    pub size: Vec2,
    /// Which point of it is at its position, from the lower left corner to the upper right one. The file has a name
    /// for it, see [`ORIGINS`].
    pub pivot: Vec2,
}

impl Transform {
    pub fn affine(self) -> Affine2 {
        Affine2::from_scale_angle_translation(self.scale, self.rotation.to_radians(), self.position)
    }
}

/// What a file calls the points of an entity that can be at its position.
pub(super) const ORIGINS: [(&str, Vec2); 9] = [
    ("center", Vec2::new(0.5, 0.5)),
    ("bottom", Vec2::new(0.5, 0.0)),
    ("top", Vec2::new(0.5, 1.0)),
    ("left", Vec2::new(0.0, 0.5)),
    ("right", Vec2::new(1.0, 0.5)),
    ("bottom_left", Vec2::new(0.0, 0.0)),
    ("bottom_right", Vec2::new(1.0, 0.0)),
    ("top_left", Vec2::new(0.0, 1.0)),
    ("top_right", Vec2::new(1.0, 1.0)),
];

pub(super) fn pivot_of(origin: &str) -> Option<Vec2> {
    ORIGINS.iter().find(|(name, _)| *name == origin.trim()).map(|(_, pivot)| *pivot)
}

/// The nearest point that has a name, and the name.
pub(super) fn origin_near(pivot: Vec2) -> (&'static str, Vec2) {
    let distance = |point: Vec2| point.distance_squared(pivot);
    ORIGINS.into_iter().min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b))).unwrap_or(ORIGINS[0])
}

pub(super) fn field_value<'a>(fields: &[Field], source: &'a str, keys: &[&str]) -> Option<&'a str> {
    fields
        .iter()
        .find(|f| keys.iter().any(|key| f.name.eq_ignore_ascii_case(key)))
        .map(|f| &source[f.value.clone()])
}

/// A number as a file has it, `1_000` too.
pub(super) fn number(value: &str) -> Option<f32> {
    let value = value.trim();
    let number = if value.contains('_') && !value.starts_with('_') { value.replace('_', "").parse::<f32>() } else { value.parse() };
    let number = number.ok()?;
    number.is_finite().then_some(number)
}

/// A number and the unit behind it, as in `90deg`. The unit of a plain one is empty.
pub(super) fn measure(value: &str) -> Option<(f32, &str)> {
    let value = value.trim();
    let end = value.rfind(|c: char| c.is_ascii_digit() || c == '.').map_or(0, |at| at + 1);
    let (digits, unit) = value.split_at(end);
    let known = unit.is_empty() || horizon::hidl::Unit::of(unit).is_some();
    number(digits).filter(|_| known).map(|number| (number, unit))
}

/// The degrees of an angle, which a document has as `90deg`.
pub(super) fn angle(value: &str) -> Option<f32> {
    measure(value).filter(|(_, unit)| *unit == "deg").map(|(degrees, _)| degrees)
}

pub(super) fn vector(value: &str) -> Option<Vec2> {
    let (_, value) = value.split_once('(').or_else(|| value.split_once('['))?;
    let (a, b) = value.trim_end_matches([')', ']']).split_once(',')?;
    Some(Vec2::new(number(a)?, number(b)?))
}

/// A 3D scene that shows something when it is played.
const NEW_3D: &str = "scene 3d\n\nentity Camera {\n    position: (6, 4, 8),\n    rotation: (-20, 37, 0),\n    Camera3D view {},\n}\n\nentity Sun {\n    position: (0, 10, 0),\n    rotation: (-48, 38, 0),\n    DirectionalLight3D light {},\n}\n\nentity Sky {\n    Environment3D environment {},\n}\n\n// Indirect lighting for everything inside this volume\nentity Light {\n    position: (0, 1.5, 0),\n    LightProbeVolume3D probes {\n        size: (25, 5, 25),\n        spacing: 2,\n    },\n}\n";

pub(super) fn vector3(value: &str) -> Option<Vec3> {
    let (_, value) = value.split_once('(').or_else(|| value.split_once('['))?;
    let mut parts = value.trim_end().trim_end_matches([')', ']']).split(',');
    let numbers = [parts.next()?, parts.next()?, parts.next()?].map(number);
    match (numbers, parts.next()) {
        ([Some(x), Some(y), Some(z)], None) => Some(Vec3::new(x, y, z)),
        _ => None,
    }
}

pub(super) fn vector4(value: &str) -> Option<Vec4> {
    let (_, value) = value.split_once('(').or_else(|| value.split_once('['))?;
    let numbers: Option<Vec<f32>> = value.trim_end().trim_end_matches([')', ']']).split(',').map(number).collect();
    Some(Vec4::from_array(numbers?.try_into().ok()?))
}

/// How many places behind the point a number usually has.
const PLACES: i32 = 4;

/// Without the noise that arithmetic leaves behind the fourth place.
fn tidy(value: f32) -> f64 {
    tidy_to(value, PLACES)
}

fn tidy_to(value: f32, places: i32) -> f64 {
    let whole = 10_f64.powi(places);
    let value = (f64::from(value) * whole).round() / whole;
    // No minus before a nought.
    if value == 0.0 { 0.0 } else { value }
}

pub(super) fn triple(value: Vec3) -> String {
    triple_to(value, PLACES)
}

fn triple_to(value: Vec3, places: i32) -> String {
    let [x, y, z] = value.to_array().map(|value| tidy_to(value, places));
    format!("({x}, {y}, {z})")
}

pub(super) fn quadruple(value: Vec4) -> String {
    let [x, y, z, w] = value.to_array().map(tidy);
    format!("({x}, {y}, {z}, {w})")
}

pub(super) fn unquote(value: &str) -> String {
    serde_json::from_str::<String>(value).unwrap_or_else(|_| value.to_owned())
}

pub(super) fn quoted(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

pub(super) fn tuple(value: Vec2) -> String {
    format!("({}, {})", tidy(value.x), tidy(value.y))
}

/// `text` as it is further in: every line but the first one gets `indentation`.
fn indented(text: &str, indentation: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (number, line) in text.split('\n').enumerate() {
        if number > 0 {
            out.push('\n');
            if !line.trim().is_empty() {
                out.push_str(indentation);
            }
        }
        out.push_str(line);
    }
    out
}

/// `text` without the `indentation` that every line but the first one has.
fn outdented(text: &str, indentation: &str) -> String {
    let mut lines = text.split('\n');
    let mut out = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        out.push('\n');
        out.push_str(line.strip_prefix(indentation).unwrap_or_else(|| line.trim_start()));
    }
    out
}

/// The same places in their order, those that touch as one.
fn joined(mut places: Vec<Range<usize>>) -> Vec<Range<usize>> {
    places.sort_by_key(|range| range.start);
    places.dedup_by(|next, last| {
        let touches = next.start <= last.end;
        if touches {
            last.end = last.end.max(next.end);
        }
        touches
    });
    places
}

/// `head { ... }` with one entry on each line and a comma behind each.
pub(super) fn block_text(head: &str, entries: &[String]) -> String {
    if entries.is_empty() {
        return format!("{head} {{}}");
    }
    let mut text = format!("{head} {{\n");
    for entry in entries {
        text.push_str(&format!("    {},\n", indented(entry, "    ")));
    }
    text + "}"
}

/// Who goes through the fields of a file gives a value twice if a field is there twice. It is the same one, which is the first.
fn in_order(mut edits: Vec<Change>) -> Vec<Change> {
    edits.sort_by_key(|(range, _)| range.start);
    edits.dedup_by(|next, last| next.0 == last.0);
    edits
}

/// Fields as a block has them. Those of a component that are in a group, `fog.density`, stand together in the block of that.
pub(super) fn entries_of(fields: Vec<(&str, String)>, has_groups: bool) -> Vec<String> {
    let mut entries: Vec<(&str, Vec<String>)> = Vec::new();
    for (key, value) in fields {
        match key.split_once('.').filter(|_| has_groups) {
            None => entries.push(("", vec![format!("{key}: {value}")])),
            Some((group, name)) => {
                let entry = format!("{name}: {value}");
                match entries.iter_mut().find(|(known, _)| *known == group) {
                    Some((_, inside)) => inside.push(entry),
                    None => entries.push((group, vec![entry])),
                }
            }
        }
    }
    let text = |(group, inside): (&str, Vec<String>)| match group {
        "" => inside.concat(),
        _ => block_text(&format!("{group}:"), &inside),
    };
    entries.into_iter().map(text).collect()
}

/// The things between commas in the inside of a block.
fn split_entries(inside: &str) -> Vec<&str> {
    let Ok(parser) = Parser::new(inside) else {
        return vec![inside.trim()];
    };
    let (mut entries, mut start, mut at) = (Vec::new(), 0, 0);
    while at < parser.tokens.len() {
        if parser.text(at) == "," {
            entries.push(&inside[start..parser.tokens[at].range.start]);
            start = parser.tokens[at].range.end;
        }
        at = parser.close(at) + 1;
    }
    entries.push(&inside[start..]);
    entries.into_iter().map(str::trim).filter(|entry| !entry.is_empty()).collect()
}

#[derive(Clone, Debug)]
struct Token {
    range: Range<usize>,
    close: Option<usize>,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    entities: Vec<Entity>,
}

/// `why` with the line of `source` it is about, so that who reads it knows where to look.
fn on_line(source: &str, at: usize, why: &str) -> String {
    format!("line {}: {why}", source.as_bytes()[..at].iter().filter(|byte| **byte == b'\n').count() + 1)
}

/// How a part of a child is taken away, `entity Arm { remove hand, }` for `Arm.hand`.
fn removed_inside(name: &str) -> String {
    let mut names = name.split('.').rev();
    let last = format!("remove {}", names.next().unwrap_or_default());
    names.fold(last, |inside, of| format!("entity {of} {{ {inside}, }}"))
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Result<Self, String> {
        if source.len() > MAX_BYTES {
            return Err("Scene file exceeds 8 MiB".into());
        }
        let mut tokens: Vec<Token> = Vec::new();
        let mut stack: Vec<(usize, u8)> = Vec::new();
        let bytes = source.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            match bytes[i] {
                b if b.is_ascii_whitespace() => {
                    i += 1;
                    continue;
                }
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
                    continue;
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i = source[i + 2..]
                        .find("*/")
                        .map(|n| i + n + 4)
                        .ok_or_else(|| on_line(source, start, "unterminated block comment"))?;
                    continue;
                }
                b'"' => {
                    i += 1;
                    loop {
                        match bytes.get(i) {
                            Some(b'\\') => i += 2,
                            Some(b'"') => {
                                i += 1;
                                break;
                            }
                            Some(_) => i += 1,
                            None => return Err(on_line(source, start, "unterminated string literal")),
                        }
                    }
                }
                b @ (b'{' | b'[' | b'(') => {
                    if stack.len() >= 128 {
                        return Err(on_line(source, start, "brackets nested too deeply"));
                    }
                    stack.push((tokens.len(), b));
                    i += 1;
                }
                b @ (b'}' | b']' | b')') => {
                    let Some((open, left)) = stack.pop() else {
                        return Err(on_line(source, start, &format!("unmatched closing '{}'", b as char)));
                    };
                    if !matches!((left, b), (b'{', b'}') | (b'[', b']') | (b'(', b')')) {
                        return Err(on_line(source, start, &format!("mismatched brackets: '{}' closed by '{}'", left as char, b as char)));
                    }
                    tokens[open].close = Some(tokens.len());
                    i += 1;
                }
                b':' | b',' | b';' | b'=' => i += 1,
                _ => {
                    while i < bytes.len()
                        && !bytes[i].is_ascii_whitespace()
                        && !b"{}[]():,;=\"".contains(&bytes[i])
                        && !(bytes[i] == b'/' && matches!(bytes.get(i + 1), Some(b'/' | b'*')))
                    {
                        i += 1;
                    }
                }
            }
            tokens.push(Token {
                range: start..i,
                close: None,
            });
        }
        if let Some((open, bracket)) = stack.pop() {
            let why = format!("unclosed '{}'", bracket as char);
            return Err(on_line(source, tokens[open].range.start, &why));
        }
        Ok(Self {
            source,
            tokens,
            entities: Vec::new(),
        })
    }

    fn text(&self, at: usize) -> &str {
        self.tokens
            .get(at)
            .map_or("", |t| &self.source[t.range.clone()])
    }

    fn close(&self, at: usize) -> usize {
        self.tokens[at].close.unwrap_or(at)
    }

    fn members(&self, open: usize) -> Vec<usize> {
        let mut members = Vec::new();
        let mut i = open + 1;
        while i < self.close(open) {
            members.push(i);
            i = self.close(i) + 1;
        }
        members
    }

    fn fields(&self, open: usize) -> Vec<Field> {
        let members = self.members(open);
        let mut fields = Vec::new();
        let mut at = 0;
        while at + 2 < members.len() {
            let key = members[at];
            let first = members[at + 2];
            if self.text(key) == "entity" {
                // The name of a child and the prefab behind it are no field.
                at += 2;
                continue;
            }
            if self.text(members[at + 1]) != ":" || self.text(first) == "," {
                at += 1;
                continue;
            }
            // A comma ends it. While somebody types it may not be there yet, and then the next line does.
            let mut end = at + 3;
            while end < members.len() {
                let candidate = members[end];
                if matches!(self.text(candidate), "," | "entity")
                    || members.get(end + 1).is_some_and(|i| self.text(*i) == ":")
                    || self.begins_a_component(&members[end..])
                    || self.source[self.tokens[self.close(members[end - 1])].range.end
                        ..self.tokens[candidate].range.start]
                        .contains('\n')
                {
                    break;
                }
                end += 1;
            }
            let last = self.close(members[end - 1]);
            fields.push(Field {
                name: unquote(self.text(key)),
                start: self.tokens[key].range.start,
                value: self.tokens[first].range.start..self.tokens[last].range.end,
            });
            at = end;
        }
        fields
    }

    /// The fields of a component, with those that it has in groups under their whole names.
    fn fields_in_groups(&self, kind: &str, open: usize) -> (Vec<Field>, Vec<Group>) {
        let fields = self.fields(open);
        if !fields.iter().any(|field| self.source[field.value.clone()].starts_with('{')) || !schema3d::has_groups(kind) {
            return (fields, Vec::new());
        }
        let (mut flat, mut groups) = (Vec::new(), Vec::new());
        for field in fields {
            let open = self.tokens.partition_point(|token| token.range.start < field.value.start);
            if self.text(open) != "{" {
                flat.push(field);
                continue;
            }
            let inside = self.fields(open).into_iter();
            flat.extend(inside.map(|inner| Field { name: format!("{}.{}", field.name, inner.name), ..inner }));
            groups.push(Group { name: field.name, start: field.start, value: field.value, block: self.block(open) });
        }
        (flat, groups)
    }

    /// Whether a component begins here, on the same line as the field before it: `Kind {` or `Kind name {`.
    fn begins_a_component(&self, members: &[usize]) -> bool {
        let word = |at: usize| self.text(at).starts_with(|c: char| c.is_alphabetic() || c == '_');
        match members {
            [kind, open, ..] if word(*kind) && self.text(*open).starts_with('{') => true,
            [kind, name, open, ..] => word(*kind) && word(*name) && self.text(*open).starts_with('{'),
            _ => false,
        }
    }

    fn block(&self, open: usize) -> Block {
        let close = self.close(open);
        Block {
            start: self.tokens[open].range.end,
            tail: self.tokens[close - 1].range.end,
            close: self.tokens[close].range.start,
        }
    }

    fn read(&mut self, start: usize, end: usize, parent: Option<usize>) -> Result<(), String> {
        let mut i = start;
        while i < end {
            if self.text(i) != "entity" {
                i = self.close(i) + 1;
                continue;
            }
            let name_at = i + 1;
            let mut body = i + 2;
            let mut base = None;
            if self.text(body) == ":" {
                base = Some(unquote(self.text(body + 1)));
                body += 2;
            }
            if self.text(body) != "{" {
                let why = format!("{} has no block in braces", self.text(name_at));
                return Err(on_line(self.source, self.tokens[start].range.start, &why));
            }
            let mut components = Vec::new();
            let mut removed = Vec::new();
            for member in self.members(body) {
                let (kind, name, block) = (self.text(member), self.text(member + 1), member + 2);
                if kind == "remove" && component_word(name) {
                    if name.contains('.') {
                        let why = format!("Use '{}' instead of 'remove {name}'", removed_inside(name));
                        return Err(on_line(self.source, self.tokens[member].range.start, &why));
                    }
                    removed.push((self.tokens[member].range.start..self.tokens[member + 1].range.end, name.to_owned()));
                }
                if component_word(kind) && component_name(name) && self.text(block) == "{" {
                    let (fields, groups) = self.fields_in_groups(kind, block);
                    components.push(Component {
                        kind: kind.to_owned(),
                        name: unquote(name),
                        name_range: self.tokens[member + 1].range.clone(),
                        fields,
                        groups,
                        range: self.tokens[member].range.start
                            ..self.tokens[self.close(block)].range.end,
                        block: self.block(block),
                    });
                }
            }
            let child = self.entities.len();
            let body_end = self.close(body);
            self.entities.push(Entity {
                name: unquote(self.text(name_at)),
                parent,
                base,
                fields: self.fields(body),
                components,
                given: None,
                removed,
                range: self.tokens[i].range.start..self.tokens[body_end].range.end,
                name_range: self.tokens[name_at].range.clone(),
                block: self.block(body),
            });
            self.read(body + 1, body_end, Some(child))?;
            i = body_end + 1;
        }
        Ok(())
    }

    /// The format, whether it is of a 3D scene, and the entities.
    fn parse(mut self) -> Result<(Format, bool, Vec<Entity>), String> {
        if self.tokens.is_empty() {
            return Err("the file is empty".into());
        }
        let format = match self.text(0) {
            "scene" => Format::Scene,
            "prefab" => Format::Prefab,
            _ => return Err("Expected 'scene 2d', 'scene 3d', 'prefab 2d' or 'prefab 3d' at the start of the document".into()),
        };
        let solid = match self.text(1) {
            "2d" => false,
            "3d" => true,
            _ => return Err(format!("Expected '{0} 2d' or '{0} 3d' in the first line", self.text(0))),
        };
        if self.text(2) == "{" {
            return Err("Entities at document level aren't wrapped in braces".into());
        }
        self.read(2, self.tokens.len(), None)?;
        Ok((format, solid, self.entities))
    }
}

pub(super) const COMPONENTS: &[&str] = &[
    "Sprite2D",
    "Animator2D",
    "Camera2D",
    "RigidBody2D",
    "CharacterBody2D",
    "Collider2D",
    "Hitbox2D",
    "Hurtbox2D",
    "Tilemap2D",
    "ParticleEmitter2D",
    "Light2D",
    "RenderPipeline2D",
    "AudioSource2D",
    "CanvasLayer",
];

/// The words of a document that start something other than a component.
const RESERVED: &[&str] = &["entity", "remove", "settings", "namespace"];

/// Whether `word` can be the type of a `Kind name { ... }` component instance.
fn component_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        && !RESERVED.contains(&word)
}

/// Whether `word` can be the instance name of a component.
fn component_name(word: &str) -> bool {
    word.starts_with('"')
        || (word.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && word.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

/// The colours of the two layers a new ground has, earth and grass, so that one sees where the second is painted. The
/// picture a layer gets later is not to be tinted by them.
pub(super) const GROUND_COLORS: [&str; 2] = ["0x8a7660", "0x5f8046"];

/// What an entity may have more than one of: a material for each slot of its model, and the layers of its ground.
pub(super) const SEVERAL: [&str; 8] = ["Material3D", "TerrainLayer3D", "TerrainEditLayer3D", "PlantKind3D", "Garment3D", "PathMesh3D", "Tube3D", "Cut3D"];

/// The instance name given to a new `kind` component: its last word in lower camel case, made
/// unique among `taken`.
pub(super) fn instance_name(kind: &str, taken: &[Component]) -> String {
    let last = kind.rsplit('.').next().unwrap_or(kind);
    let mut chars = last.chars();
    let base: String = chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_else(|| "component".into());
    let mut name = base.clone();
    let mut index = 2;
    while taken.iter().any(|component| component.name == name) {
        name = format!("{base}{index}");
        index += 1;
    }
    name
}

/// An entity or instance name as written: bare when it is an identifier, quoted otherwise.
pub(super) fn entity_label(name: &str) -> String {
    let bare = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !RESERVED.contains(&name);
    if bare { name.to_owned() } else { quoted(name) }
}

/// How a copy names its prefab: `prefabs.coin` for `prefabs/coin.prefab.hor`, and the path in quotes for one
/// elsewhere.
fn base_label(path: &str) -> String {
    let name = path.strip_prefix("prefabs/").and_then(|name| name.strip_suffix(".prefab.hor"));
    match name {
        Some(name) if entity_label(name) == name => format!("prefabs.{name}"),
        _ => quoted(path),
    }
}

/// The first line of an entity, up to its brace.
fn entity_head(name: &str, prefab: Option<&str>) -> String {
    let base = prefab.map(|path| format!(": {}", base_label(path))).unwrap_or_default();
    format!("entity {}{base}", entity_label(name))
}

#[derive(Clone)]
pub(super) struct Document {
    pub path: PathBuf,
    pub source: String,
    pub entities: Vec<Entity>,
    pub format: Format,
    /// Changes whenever `source` does, so what was worked out from the text can be kept.
    revision: u64,
    /// Counts on with `revision` when the file gets its text.
    kept: u64,
    /// A place has three numbers.
    solid: bool,
    saved: String,
    /// The project it is in, once an entity has a prefab.
    root: Option<PathBuf>,
    /// The pictures of its grounds that were painted.
    pub masks: Masks,
    /// The heights of its terrains that were sculpted.
    pub lands: Lands,
    /// The cell edits that are shared with the viewport while this document is open.
    pub landscapes: std::collections::BTreeMap<String, horizon::scene3d::streaming::edits::Edits>,
    /// Folders whose binding was removed together with their first stroke.
    unbound_landscapes: std::collections::BTreeSet<String>,
    pub growth: GrowthPaints,
    /// The entities that are chosen in this text, as the view said last. Each step of undo keeps them, since their
    /// numbers mean something else in another text.
    pub(super) chosen: Vec<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The request of an agent whose changes are made now.
    request: Option<u64>,
}

/// Where undo and redo go to.
#[derive(Clone)]
struct Step {
    source: Arc<String>,
    /// What was chosen in `source`.
    chosen: Vec<usize>,
    /// The stroke that lies between here and there.
    stroke: Option<Stroke>,
    /// What was written into other files together with this step.
    files: Option<Arc<[FileChange]>>,
    /// The request of an agent that it was made for. Steps of one request go and come back together.
    request: Option<u64>,
}

impl Step {
    fn is_one_with(&self, other: &Self) -> bool {
        let landscape = |step: &Self| matches!(step.stroke, Some(Stroke::Landscape(_)));
        self.request.is_some() && self.request == other.request && !landscape(self) && !landscape(other)
    }
}

/// What a stroke has changed beside the text.
#[derive(Clone)]
pub(super) enum Stroke {
    Painted(Arc<Painted>),
    Sculpted(Arc<Sculpted>),
    Landscape(Arc<super::landscape_brush::Change>),
    Grown(Arc<GrownStroke>),
}

impl Stroke {
    fn bytes(&self) -> usize {
        match self {
            Self::Painted(painted) => painted.bytes(),
            Self::Sculpted(sculpted) => sculpted.patch.bytes(),
            Self::Landscape(landscape) => landscape.bytes(),
            Self::Grown(grown) => grown.patch.bytes(),
        }
    }

    /// The file or folder it is about.
    fn path_mut(&mut self) -> &mut String {
        match self {
            Self::Painted(painted) => &mut Arc::make_mut(painted).path,
            Self::Sculpted(sculpted) => &mut Arc::make_mut(sculpted).path,
            Self::Landscape(landscape) => &mut Arc::make_mut(landscape).path,
            Self::Grown(grown) => &mut Arc::make_mut(grown).path,
        }
    }
}

/// The text of another file before and after a step, as when something is applied to a prefab.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FileChange {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

/// How much of what was painted and sculpted the steps of undo keep, in bytes.
const STROKES_LIMIT: usize = 256 << 20;

impl Document {
    /// The line `entity` starts on, counted from 0.
    pub(super) fn line_of(&self, entity: usize) -> usize {
        let start = self.entities.get(entity).map_or(0, |e| e.range.start);
        self.source.as_bytes()[..start.min(self.source.len())]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
    }

    /// The line each entity starts on, counted from 0, read in one go through the text.
    pub(super) fn entity_lines(&self) -> Vec<usize> {
        let source = self.source.as_bytes();
        let (mut at, mut line) = (0, 0);
        (self.entities.iter())
            .map(|entity| {
                let start = entity.range.start.min(source.len());
                if start < at {
                    (at, line) = (0, 0);
                }
                line += source[at..start]
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count();
                at = start;
                line
            })
            .collect()
    }

    /// The innermost entity with something on `line`, counted from 0.
    pub(super) fn entity_at_line(&self, line: usize) -> Option<usize> {
        let mut ends = (self.source.bytes().enumerate())
            .filter(|&(_, byte)| byte == b'\n')
            .map(|(at, _)| at);
        let start = match line.checked_sub(1) {
            Some(before) => ends.nth(before)? + 1,
            None => 0,
        };
        let end = ends.next().unwrap_or(self.source.len());
        self.entities.iter().rposition(|entity| {
            entity.range.start <= end && entity.range.end.saturating_sub(1) >= start
        })
    }

    pub fn parse(path: PathBuf, source: String) -> Result<Self, String> {
        let mut document = Self::parse_alone(path, source)?;
        document.take_poses();
        Ok(document)
    }

    /// The same without what the prefabs of its entities say.
    pub fn parse_alone(path: PathBuf, source: String) -> Result<Self, String> {
        let (format, solid, entities) = Parser::new(&source)?.parse()?;
        Ok(Self {
            path,
            saved: source.clone(),
            source,
            entities,
            format,
            revision: next_revision(),
            kept: 0,
            solid,
            root: None,
            masks: Masks::default(),
            lands: Lands::default(),
            landscapes: Default::default(),
            unbound_landscapes: Default::default(),
            growth: GrowthPaints::default(),
            chosen: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            request: None,
        })
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
        Self::parse(path.to_owned(), source)
    }

    pub fn load_alone(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
        Self::parse_alone(path.to_owned(), source)
    }

    /// Takes over what the prefabs say of the places of their copies and of what is in these. Whether that is news.
    fn take_poses(&mut self) -> bool {
        if self.entities.iter().all(|node| node.base.is_none()) {
            return false;
        }
        if self.root.is_none() {
            self.root = super::prefabs::base_dir(None, &self.path);
        }
        let Some(root) = self.root.clone() else { return false };
        let mut is_news = false;
        for id in 0..self.entities.len() {
            if let Some(base) = &self.entities[id].base {
                let parts = Parts::known(&root, base);
                is_news |= self.give_pose(id, parts.as_deref());
            }
        }
        is_news
    }

    fn give_pose(&mut self, id: usize, parts: Option<&Parts>) -> bool {
        let pose = parts.map(|parts| &parts.pose).filter(|pose| pose.iter().any(Option::is_some));
        let node = &mut self.entities[id];
        let mut is_news = node.given.as_deref() != pose;
        if is_news {
            node.given = pose.cloned().map(Arc::new);
        }
        let children: Vec<_> = self.children_of(id).filter(|child| self.entities[*child].base.is_none()).collect();
        for child in children {
            let name = &self.entities[child].name;
            // One in the place of a removed one has nothing of that.
            let parts = parts.filter(|_| !self.entities[id].removed_names().any(|removed| removed == name));
            let of_prefab = parts.and_then(|parts| parts.children.iter().find(|(other, _)| other == name));
            is_news |= self.give_pose(child, of_prefab.map(|(_, parts)| parts));
        }
        is_news
    }

    /// Looks whether a prefab was changed. Whether the entities stand elsewhere by it.
    pub fn follow_prefabs(&mut self) -> bool {
        let is_news = self.take_poses();
        if is_news {
            self.revision = next_revision();
        }
        is_news
    }

    /// Where a project keeps its scenes or prefabs, if it has a place for them.
    pub fn folder(root: &Path, prefab: bool) -> PathBuf {
        let folder = root.join(if prefab { "prefabs" } else { "scenes" });
        if folder.is_dir() { folder } else { root.to_path_buf() }
    }

    pub fn new_file(root: &Path, prefab: bool, solid: bool) -> Result<Self, String> {
        let (stem, suffix, source) = match (prefab, solid) {
            (true, false) => ("New Prefab", "prefab.hor", "prefab 2d\nentity Root {\n    position: (0, 0),\n}\n"),
            (true, true) => ("New Prefab", "prefab.hor", "prefab 3d\nentity Root {\n    position: (0, 0, 0),\n}\n"),
            (false, false) => ("New Scene", "scene.hor", "scene 2d\n"),
            (false, true) => ("New Scene", "scene.hor", NEW_3D),
        };
        let folder = Self::folder(root, prefab);
        for index in 1..=1000 {
            let name = if index == 1 {
                format!("{stem}.{suffix}")
            } else {
                format!("{stem} {index}.{suffix}")
            };
            let path = folder.join(name);
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(source.as_bytes()) {
                        let _ = fs::remove_file(&path);
                        return Err(error.to_string());
                    }
                    return Self::parse(path, source.into());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("Too many documents with this name".into())
    }

    /// Two documents with the same revision have the same text and entities.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether it is a `scene 3d` or a `prefab 3d`, whose places have three numbers.
    pub fn is_3d(&self) -> bool {
        self.solid
    }

    pub fn dirty(&self) -> bool {
        self.source != self.saved || self.unsaved_masks().next().is_some() || self.unsaved_lands().next().is_some()
            || self.unsaved_landscapes().next().is_some()
            || self.unsaved_growth().next().is_some()
    }

    /// The masks whose files don't have what was painted.
    pub(super) fn unsaved_masks(&self) -> impl Iterator<Item = (&str, &Mask)> {
        self.masks.unsaved(&self.source)
    }

    /// The terrains whose files don't have what was sculpted.
    pub(super) fn unsaved_lands(&self) -> impl Iterator<Item = (&str, &Land)> {
        self.lands.unsaved(&self.source)
    }

    pub(super) fn unsaved_landscapes(&self) -> impl Iterator<Item = (&str, &horizon::scene3d::streaming::edits::Edits)> {
        self.landscapes.iter().filter(|(path, edits)| {
            edits.owner().as_deref() == Some(self.path.as_path()) && edits.is_dirty()
                && (self.source.contains(&quoted(path)) || self.undid_landscape_field(path))
        })
            .map(|(path, edits)| (path.as_str(), edits))
    }

    /// Undo of the first stroke took its edits field out of the text. Its tile removals still need to save.
    pub(super) fn undid_landscape_field(&self, path: &str) -> bool {
        self.unbound_landscapes.contains(path) && !self.source.contains(&quoted(path))
    }

    pub(super) fn recover_landscape_field(&mut self, path: &str) {
        if !self.source.contains(&quoted(path)) {
            self.unbound_landscapes.insert(path.to_owned());
        }
    }

    pub(super) fn landscape_copies(&self) -> Vec<(&str, super::landscape_brush::RecoveryCopy)> {
        self.unsaved_landscapes().filter_map(|(path, edits)| Some((path, super::landscape_brush::RecoveryCopy::of(edits, self.revision)?))).collect()
    }

    /// The growth paint whose files don't have the latest strokes.
    pub(super) fn unsaved_growth(&self) -> impl Iterator<Item = (&str, &GrowthPaint)> {
        self.growth.unsaved(&self.source)
    }

    /// When the last of its masks and heights was written, which have files of their own.
    pub(super) fn ground_written(&self) -> Option<SystemTime> {
        self.masks.written(&self.source).max(self.lands.written(&self.source))
    }

    /// The text its file has, as far as Hex knows.
    pub(super) fn saved(&self) -> &str {
        &self.saved
    }

    /// A save of `text` is through. The document may have gone on since.
    pub(super) fn now_on_disk(&mut self, text: &str) {
        text.clone_into(&mut self.saved);
        self.kept = next_revision();
    }

    /// Another number after each change and after each save.
    pub(super) fn state(&self) -> u64 {
        self.revision.max(self.kept).max(self.masks.newest()).max(self.lands.newest()).max(self.growth.newest())
    }

    /// Gets the text again that it had when Hex ended without asking. One step back shows what the file has.
    pub(super) fn take_back(&mut self, text: &str) -> Result<(), String> {
        let before = self.source.clone();
        self.replace_source(text.to_owned())?;
        let step = self.step(before, None);
        self.undo.push(step);
        Ok(())
    }

    /// Takes another text as one step back.
    pub(super) fn change_text(&mut self, text: String) -> Result<(), String> {
        self.as_one_edit(|document| document.replace_source(text))
    }

    fn replace_source(&mut self, source: String) -> Result<(), String> {
        let (format, solid, entities) = {
            let _slow = SlowRender::scope("document syntax and entities", "parse");
            Parser::new(&source)?.parse()?
        };
        self.solid = solid;
        self.source = source;
        self.revision = next_revision();
        self.format = format;
        self.entities = entities;
        self.take_poses();
        Ok(())
    }

    fn patch(&mut self, edits: Vec<Change>, record: bool) -> Result<(), String> {
        let _slow = SlowRender::scope("the text of a scene", "change");
        let text = SlowRender::scope("the edited document text", "assemble");
        let source = horizon_hidl::documents::patch_source(&self.source, edits)?;
        drop(text);
        if source == self.source {
            return Ok(());
        }
        let before = record.then(|| self.source.clone());
        self.replace_source(source)?;
        if let Some(before) = before {
            self.finish_edit(before);
        }
        Ok(())
    }

    /// Does several edits as one step back, or none of them if one fails.
    pub(super) fn as_one_edit(&mut self, edits: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<(), String> {
        let before = self.source.clone();
        match edits(self) {
            Ok(()) => self.finish_edit(before),
            Err(error) => {
                self.cancel_edit(before);
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn finish_edit(&mut self, before: String) {
        if before != self.source {
            #[cfg(test)]
            assert_still_formatted(&before, &self.source);
            let step = self.step(before, None);
            self.add_step(step);
        }
    }

    /// The way back to a text in which was chosen what the view said last.
    fn step(&self, source: String, stroke: Option<Stroke>) -> Step {
        Step { source: Arc::new(source), chosen: self.chosen.clone(), stroke, files: None, request: self.request }
    }

    /// Changes from here on belong to this request of an agent, until another one or `None` is said.
    pub(super) fn works_for(&mut self, request: Option<u64>) {
        self.request = request;
    }

    fn add_step(&mut self, step: Step) {
        // The step before it leads back to the text before the whole request already.
        let is_covered = step.stroke.is_none() && self.undo.last().is_some_and(|last| last.stroke.is_none() && last.is_one_with(&step));
        if is_covered {
            self.redo.clear();
            return;
        }
        if self.undo.len() >= UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(step);
        self.redo.clear();
        let kept = |step: &Step| step.stroke.as_ref().map_or(0, Stroke::bytes);
        let mut bytes: usize = self.undo.iter().map(kept).sum();
        while bytes > STROKES_LIMIT && self.undo.len() > 1 {
            bytes -= kept(&self.undo.remove(0));
        }
    }

    /// The change since `before` belongs together with those of other files, as one step.
    pub fn add_file_changes(&mut self, before: &str, changes: Vec<FileChange>) {
        if before == self.source {
            let step = self.step(before.to_owned(), None);
            self.add_step(step);
        }
        if let Some(step) = self.undo.last_mut() {
            step.files = Some(changes.into());
        }
    }

    /// What the next step back or forth has to write into other files.
    pub fn next_file_changes(&self, redo: bool) -> Option<Arc<[FileChange]>> {
        if redo { &self.redo } else { &self.undo }.last()?.files.clone()
    }

    /// Checks all the steps of a request before applying any of them.
    pub(super) fn changed_growth_for_step(&self, redo: bool) -> Option<&str> {
        let (last, before) = if redo { &self.redo } else { &self.undo }.split_last()?;
        let group = std::iter::once(last).chain(before.iter().rev().take_while(|step| step.is_one_with(last)));
        group.filter_map(|step| match &step.stroke {
            Some(Stroke::Grown(stroke)) => Some(stroke),
            _ => None,
        }).find(|stroke| !self.growth.can_step(stroke)).map(|stroke| stroke.path.as_str())
    }

    /// A stroke on a mask or a terrain is one step, together with what it changed in the text.
    pub(super) fn finish_stroke(&mut self, before: String, stroke: Stroke) {
        if let Stroke::Landscape(change) = &stroke {
            if self.source.contains(&quoted(&change.path)) {
                self.unbound_landscapes.remove(&change.path);
            }
            self.revision = next_revision();
        }
        let step = self.step(before, Some(stroke));
        self.add_step(step);
    }

    pub(super) fn forget_landscape_history(&mut self, directory: &str) {
        let belongs = |step: &Step| matches!(&step.stroke, Some(Stroke::Landscape(change)) if change.path == directory);
        self.undo.retain(|step| !belongs(step));
        self.redo.retain(|step| !belongs(step));
        self.revision = next_revision();
    }

    pub(super) fn discard_landscape_strokes(&mut self) {
        let owned: Vec<_> = self.landscapes.iter().filter_map(|(directory, edits)| {
            (edits.owner().as_deref() == Some(self.path.as_path())).then(|| (directory.clone(), edits.clone()))
        }).collect();
        for (directory, edits) in owned {
            edits.discard_from(&self.path);
            self.forget_landscape_history(&directory);
        }
    }

    pub fn cancel_edit(&mut self, before: String) {
        let _ = self.replace_source(before);
    }

    /// Takes the text that another program wrote to its file, as one step that can be undone. `Ok(false)` if it is no
    /// news. What was edited here and isn't saved comes first, and then it is an error.
    pub fn follow_file(&mut self, text: String) -> Result<bool, String> {
        if text == self.saved {
            return Ok(false);
        }
        if text == self.source {
            self.saved = text;
            return Ok(false);
        }
        if self.dirty() {
            return Err("The file was changed on disk and has unsaved changes here".into());
        }
        self.take_file(text)?;
        Ok(true)
    }

    /// Takes the text of its file in place of what was edited here. One step back brings that again.
    pub(super) fn take_file(&mut self, text: String) -> Result<(), String> {
        let before = self.source.clone();
        self.replace_source(text)?;
        self.saved.clone_from(&self.source);
        let step = self.step(before, None);
        self.add_step(step);
        Ok(())
    }

    /// Goes on under another name. A picture that is painted and not saved gets a file of its own beside it, and a terrain that is
    /// sculpted and not saved a folder, since the ones they have belong to the document of the old name.
    pub(super) fn go_to_path(&mut self, path: PathBuf, root: &Path) -> Result<(), String> {
        let painted = self.unsaved_masks().map(|(mask, _)| (mask.to_owned(), Kept::Mask));
        let landscapes: Vec<_> = self.unsaved_landscapes().map(|(name, edits)| (name.to_owned(), edits.clone())).collect();
        let lands = self.unsaved_lands().map(|(land, _)| (land.to_owned(), Kept::Land));
        let growth = self.unsaved_growth().map(|(path, _)| (path.to_owned(), Kept::Growth));
        let changed: Vec<_> = painted.chain(lands).chain(growth).collect();
        self.path = path;
        self.root = None;
        for (old, kept) in changed {
            let name = old.rsplit('/').next().unwrap_or_default();
            let ground = name.trim_end_matches(".png").trim_end_matches(".growth");
            let ground = ground.split_once('_').map_or(ground, |(_, ground)| ground);
            let new = super::ground3d::free_path(self, kept, ground, root);
            let named = |text: &str| {
                let text = text.replace(&quoted(&old), &quoted(&new));
                match kept {
                    Kept::Growth => text.replace(&format!("{}#", quoted(&old).trim_end_matches('"')), &format!("{}#", quoted(&new).trim_end_matches('"'))),
                    _ => text,
                }
            };
            self.source = named(&self.source);
            for step in self.undo.iter_mut().chain(&mut self.redo) {
                step.source = Arc::new(named(&step.source));
            }
            self.rename_strokes(&old, &new);
            match kept {
                Kept::Mask => self.masks.rename(&old, &new, root),
                Kept::Land => self.lands.move_to(&old, &new, root),
                Kept::Growth => self.growth.rename(&old, &new, root, false),
            }
        }
        for (old, edits) in landscapes {
            let new = super::landscape_brush::new_path(root, self);
            let copy = edits.fork(&new, &self.path).map_err(|why| format!("Can't copy landscape edits: {why}"))?;
            self.landscapes.remove(&old);
            self.landscapes.insert(new.clone(), copy);
            let named = |text: &str| text.replace(&quoted(&old), &quoted(&new));
            self.source = named(&self.source);
            for step in self.undo.iter_mut().chain(&mut self.redo) {
                step.source = named(&step.source).into();
            }
            self.rename_strokes(&old, &new);
        }
        // The entities know their places in the text.
        let source = self.source.clone();
        self.replace_source(source)
    }

    fn rename_strokes(&mut self, old: &str, new: &str) {
        let steps = self.undo.iter_mut().chain(&mut self.redo);
        for path in steps.filter_map(|step| step.stroke.as_mut()).map(Stroke::path_mut).filter(|path| **path == *old) {
            new.clone_into(path);
        }
    }

    /// The scene has another name in its landscapes and in the workspace.
    pub(super) fn rename_scene(&mut self, new: PathBuf) {
        for edits in self.landscapes.values() {
            edits.rename_scene(&self.path, &new);
        }
        self.path = new;
    }

    /// A picture or a terrain of it has another name now, together with its files.
    pub(super) fn rename_kept(&mut self, old: &str, new: &str, root: &Path) {
        self.rename_strokes(old, new);
        self.masks.rename(old, new, root);
        self.lands.rename(old, new, root);
        self.growth.rename(old, new, root, true);
        if let Some(edits) = self.landscapes.remove(old) {
            self.landscapes.insert(new.to_owned(), edits.after_move(new));
        }
        if self.unbound_landscapes.remove(old) {
            self.unbound_landscapes.insert(new.to_owned());
        }
    }

    /// Scene and prefab texts that this session could still return to.
    pub(super) fn cut_file_snapshots(&self) -> (Vec<Arc<String>>, Vec<Arc<[FileChange]>>) {
        let mut texts = vec![Arc::new(self.source.clone())];
        if self.saved != self.source {
            texts.push(Arc::new(self.saved.clone()));
        }
        let mut changes = Vec::new();
        for step in self.undo.iter().chain(&self.redo) {
            texts.push(step.source.clone());
            changes.extend(step.files.iter().cloned());
        }
        (texts, changes)
    }

    /// Whether there is a step back and one forward.
    pub fn steps(&self) -> [bool; 2] {
        [!self.undo.is_empty(), !self.redo.is_empty()]
    }

    pub fn undo(&mut self) {
        let _ = self.move_history(false);
    }

    pub fn redo(&mut self) {
        let _ = self.move_history(true);
    }

    pub(super) fn move_history(&mut self, redo: bool) -> Result<(), String> {
        if let Some(path) = self.changed_growth_for_step(redo) {
            return Err(format!("Wait for Hex to reload {path} or resolve its changes before using Undo or Redo."));
        }
        let next = if redo { self.redo.last_mut() } else { self.undo.last_mut() };
        if let Some(Step { source, stroke: Some(Stroke::Landscape(change)), .. }) = next {
            let edits = self.landscapes.get(&change.path).ok_or("The landscape of this stroke is closed.")?;
            let (inverse, revision) = change.inverse.apply(edits, &self.path, change.revision)
                .map_err(|why| why.to_string())?;
            let change = Arc::make_mut(change);
            change.inverse = inverse;
            change.revision = revision;
            let field = quoted(&change.path);
            if source.contains(&field) {
                self.unbound_landscapes.remove(&change.path);
            } else if self.source.contains(&field) {
                self.unbound_landscapes.insert(change.path.clone());
            }
            self.revision = next_revision();
        }
        loop {
            let next = if redo { self.redo.pop() } else { self.undo.pop() };
            let Some(step) = next else { break };
            let there = self.go_to(step, !redo);
            let (from, to) = if redo { (&self.redo, &mut self.undo) } else { (&self.undo, &mut self.redo) };
            let goes_on = from.last().is_some_and(|next| next.is_one_with(&there));
            to.push(there);
            if !goes_on {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn forget_reloaded_growth(&mut self, ready: impl FnMut(&str, &Path) -> bool) -> Vec<String> {
        let reloaded = self.growth.take_reloaded(ready);
        if self.drop_growth_steps(&reloaded) { reloaded } else { Vec::new() }
    }

    pub(super) fn drop_growth_steps(&mut self, reloaded: &[String]) -> bool {
        if reloaded.is_empty() {
            return false;
        }
        let before = self.undo.len() + self.redo.len();
        let still_valid = |step: &Step| {
            !matches!(&step.stroke, Some(Stroke::Grown(stroke)) if reloaded.contains(&stroke.path))
        };
        self.undo.retain(still_valid);
        self.redo.retain(still_valid);
        self.undo.len() + self.redo.len() != before
    }

    /// Answers with the way back.
    fn go_to(&mut self, Step { source, chosen, mut stroke, files, request }: Step, back: bool) -> Step {
        match &mut stroke {
            Some(Stroke::Painted(painted)) => self.masks.step(painted, back, next_revision()),
            Some(Stroke::Sculpted(sculpted)) => self.lands.step(Arc::make_mut(sculpted), next_revision()),
            Some(Stroke::Grown(grown)) => self.growth.step(Arc::make_mut(grown), next_revision()),
            Some(Stroke::Landscape(_)) | None => {}
        }
        let here = self.source.clone();
        if *source != here {
            let _ = self.replace_source(Arc::unwrap_or_clone(source));
        }
        Step { source: Arc::new(here), chosen: std::mem::replace(&mut self.chosen, chosen), stroke, files, request }
    }

    pub fn world(&self, index: usize) -> Affine2 {
        let node = &self.entities[index];
        let local = node.transform(&self.source).affine();
        node.parent
            .map_or(local, |parent| self.world(parent) * local)
    }

    /// Where an entity of a 3D document is in the world.
    pub fn world3(&self, index: usize) -> Affine3A {
        let node = &self.entities[index];
        let local = node.place(&self.source).matrix();
        node.parent.map_or(local, |parent| self.world3(parent) * local)
    }

    /// Writes what differs of where an entity of a 3D document is.
    pub fn set_place(&mut self, index: usize, value: Place3, record: bool) -> Result<(), String> {
        self.set_places(&[(index, value)], record)
    }

    /// The same for several, for which the text is read only once.
    pub fn set_places(&mut self, places: &[(usize, Place3)], record: bool) -> Result<(), String> {
        self.set_places_and_field(places, None, record)
    }

    pub(super) fn set_places_and_field(
        &mut self,
        places: &[(usize, Place3)],
        field: Option<(usize, usize, &str, String)>,
        record: bool,
    ) -> Result<(), String> {
        let mut edits = Vec::new();
        for (index, value) in places {
            edits.extend(self.place_edits(*index, *value)?);
        }
        if let Some((index, component, key, value)) = field {
            edits.extend(self.field_edits(self.fields_of(index, Some(component)), [(key, value)]));
        }
        self.patch(edits, record)
    }

    fn place_edits(&self, index: usize, value: Place3) -> Result<Vec<Change>, String> {
        let above = self.entities[index].parent.map_or(Affine3A::IDENTITY, |parent| self.world3(parent));
        self.place_edits_below(above, index, value)
    }

    /// As if its parent were there in the world. Below one that is a hundred times as large, the fourth place is a centimetre,
    /// and a model in centimetres has a scale of 0.01, so both get more of them.
    fn place_edits_below(&self, above: Affine3A, index: usize, value: Place3) -> Result<Vec<Change>, String> {
        let tens = |value: f32| value.clamp(1e-6, 1e6).log10().round() as i32;
        let larger = above.matrix3.x_axis.length().max(above.matrix3.y_axis.length()).max(above.matrix3.z_axis.length());
        let smaller = value.scale.abs().to_array().into_iter().filter(|scale| *scale > 1e-6).fold(1.0, f32::min);
        let node = &self.entities[index];
        let old = node.place(&self.source);
        let values = [
            ("position", old.position, value.position, PLACES + tens(larger).max(0)),
            ("rotation", old.rotation, value.rotation, PLACES),
            ("scale", old.scale, value.scale, PLACES + tens(1.0 / smaller)),
        ];
        if values.iter().any(|(_, _, new, _)| !new.is_finite()) {
            return Err("Invalid number in position".into());
        }
        let values = values.map(|(key, old, new, places)| (key, triple_to(old, places), triple_to(new, places)));
        let changed = values.into_iter().filter(|(_, old, new)| old != new).map(|(key, _, new)| (key, new));
        Ok(self.field_edits(node.written(), changed))
    }

    pub fn depth(&self, index: usize) -> usize {
        let mut depth = 0;
        let mut parent = self.entities[index].parent;
        while let Some(index) = parent {
            depth += 1;
            parent = self.entities[index].parent;
        }
        depth
    }

    pub fn rename(&mut self, index: usize, value: &str) -> Result<(), String> {
        if value.trim().is_empty() {
            return Err("Enter an entity name".into());
        }
        let name = entity_label(value.trim());
        self.patch(vec![(self.entities[index].name_range.clone(), name)], true)
    }

    /// The spaces that the line of `at` begins with.
    fn indentation(&self, at: usize) -> &str {
        let line = self.line_start(at);
        let text = &self.source[line..];
        &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
    }

    fn line_start(&self, at: usize) -> usize {
        self.source[..at].rfind('\n').map_or(0, |end| end + 1)
    }

    /// Where the line of `at` ends, before its line break.
    fn line_end(&self, at: usize) -> usize {
        self.source[at..].find('\n').map_or(self.source.len(), |end| at + end)
    }

    /// What is in `range` as it would be without the spaces its first line begins with.
    fn outdented(&self, range: &Range<usize>) -> String {
        outdented(&self.source[range.clone()], self.indentation(range.start))
    }

    /// Adds entries at the end of a block, each with a comma, on lines of their own unless the whole block is on one
    /// line and they fit there. The entries are written as at the beginning of a line.
    fn append(&self, block: &Block, entries: &[String]) -> Vec<Change> {
        if entries.is_empty() {
            return Vec::new();
        }
        let source = &self.source;
        let filled = block.tail > block.start;
        let ended = source[block.start..block.tail].ends_with(',');
        let comma = if filled && !ended { "," } else { "" };
        let one_line = !source[block.start..block.close].contains('\n');
        let line = self.line_start(block.close);
        let closing = &source[line..block.close];
        if !one_line && closing.trim().is_empty() {
            // The closing brace has a line for itself, before which they go.
            let text: String =
                entries.iter().map(|entry| self.on_its_line(entry, closing, "", ",\n")).collect();
            let mut edits = vec![(line..line, text)];
            if !comma.is_empty() {
                edits.push((block.tail..block.tail, comma.to_owned()));
            }
            return edits;
        }
        if one_line {
            return vec![self.spread(block, &source[block.start..block.close], entries)];
        }
        let outer = self.indentation(block.start);
        let mut text = format!("{comma}{}", source[block.tail..block.close].trim_end());
        for entry in entries {
            text.push_str(&self.on_its_line(entry, outer, "\n", ","));
        }
        text.push_str(&format!("\n{outer}"));
        vec![(block.tail..block.close, text)]
    }

    /// Gives each entry of a block on one line, which has `inner` in it, a line of its own, and more of them behind those.
    fn spread(&self, block: &Block, inner: &str, entries: &[String]) -> Change {
        let outer = self.indentation(block.start);
        let all = split_entries(inner).into_iter().chain(entries.iter().map(String::as_str));
        // A comment behind the last comma is an entry too, and with a comma of its own HIDL doesn't read the file.
        let only_comment = |entry: &str| Parser::new(entry).is_ok_and(|parser| parser.tokens.is_empty());
        let lines: String = all
            .map(|entry| self.on_its_line(entry, outer, "\n", if only_comment(entry) { "" } else { "," }))
            .collect();
        (block.start..block.close, format!("{lines}\n{outer}"))
    }

    /// An entry of a block whose own lines begin with `outer`.
    fn on_its_line(&self, entry: &str, outer: &str, before: &str, behind: &str) -> String {
        let inner = format!("{outer}    ");
        format!("{before}{inner}{}{behind}", indented(entry, &inner))
    }

    /// Adds fields to a block behind those it has, so that they are before the components and children.
    fn add_fields(&self, written: Written<'_>, entries: &[String]) -> Vec<Change> {
        let (source, block) = (&self.source, written.block);
        if entries.is_empty() || !source[block.start..block.close].contains('\n') {
            return self.append(block, entries);
        }
        let groups = written.groups.into_iter().flatten().map(|group| &group.value);
        let last = written.fields.iter().map(|field| &field.value).chain(groups).max_by_key(|value| value.end);
        let behind = last.map_or(block.start, |value| value.end);
        let (line_end, inner) = match last {
            Some(value) => (self.line_end(behind), self.indentation(value.start).to_owned()),
            None => (self.line_end(behind), format!("{}    ", self.indentation(block.start))),
        };
        let rest = source[behind..line_end].trim();
        let comment = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        if line_end > block.close || !(comment.is_empty() || comment.starts_with("//")) {
            return self.append(block, entries);
        }
        let mut text = String::new();
        if last.is_some() && !rest.starts_with(',') {
            text.push(',');
        }
        text.push_str(&source[behind..line_end]);
        for entry in entries {
            text.push_str(&format!("\n{inner}{},", indented(entry, &inner)));
        }
        vec![(behind..line_end, text)]
    }

    /// Gives fields of a block a value, those it has where they are.
    fn field_edits<'a>(&self, written: Written<'_>, values: impl IntoIterator<Item = (&'a str, String)>) -> Vec<Change> {
        let block = written.block;
        let one_line = !self.source[block.start..block.close].contains('\n');
        let (mut edits, mut added) = (Vec::new(), Vec::new());
        for (key, value) in values {
            match written.field(key) {
                Some(field) => edits.push((field.value.clone(), value)),
                None => added.push((key, value)),
            }
        }
        // What is new in a group that is there goes into the block of that one.
        let mut is_anew = false;
        if written.groups.is_some() {
            let mut groups: Vec<(&Group, Vec<String>)> = Vec::new();
            added.retain(|(key, value)| {
                let Some((group, name)) = key.split_once('.').and_then(|(of, name)| Some((written.group(of)?, name))) else {
                    return true;
                };
                let entry = format!("{name}: {value}");
                match groups.iter_mut().find(|(known, _)| known.start == group.start) {
                    Some((_, entries)) => entries.push(entry),
                    None => groups.push((group, vec![entry])),
                }
                false
            });
            for (group, entries) in groups {
                let of_group = |range: &Range<usize>| range.start >= group.block.start && range.end <= group.block.close;
                if self.source[group.block.start..group.block.close].contains('\n') {
                    let fields: Vec<_> = written.fields.iter().filter(|field| of_group(&field.value)).cloned().collect();
                    edits.extend(self.add_fields(Written { fields: &fields, groups: None, block: &group.block }, &entries));
                    continue;
                }
                // On one line it is written anew, with the values that it gets.
                let (inside, rest): (Vec<_>, Vec<_>) = edits.into_iter().partition(|(range, _)| of_group(range));
                edits = rest;
                let inner = self.with_edits(group.block.start..group.block.close, inside);
                let all: Vec<_> = split_entries(&inner).into_iter().map(str::to_owned).chain(entries).collect();
                let text = block_text("", &all);
                let text = if one_line { text } else { indented(&text, self.indentation(group.start)) };
                edits.push((group.value.clone(), text.trim_start().to_owned()));
                is_anew = true;
            }
        }
        let added = entries_of(added, written.groups.is_some());
        let mut edits = in_order(edits);
        if one_line && !edits.is_empty() && (!added.is_empty() || is_anew) {
            // More fields give each entry of such a block a new line, so all of it is written anew, with the values in it.
            return vec![self.spread(block, &self.with_edits(block.start..block.close, edits), &added)];
        }
        edits.extend(self.add_fields(written, &added));
        edits
    }

    /// A part of the text as it is after these edits in it.
    fn with_edits(&self, part: Range<usize>, edits: Vec<Change>) -> String {
        let (mut text, mut kept) = (String::new(), part.start);
        for (range, value) in in_order(edits) {
            text.push_str(&self.source[kept..range.start]);
            text.push_str(&value);
            kept = range.end;
        }
        text + &self.source[kept..part.end]
    }

    /// The fields of an entity or of one of its components, and the block they are in.
    fn fields_of(&self, index: usize, component: Option<usize>) -> Written<'_> {
        let node = &self.entities[index];
        match component.map(|at| &node.components[at]) {
            Some(Component { fields, groups, block, .. }) => Written { fields, groups: Some(groups), block },
            None => node.written(),
        }
    }

    pub fn write_field(
        &mut self,
        index: usize,
        component: Option<usize>,
        key: &str,
        value: String,
    ) -> Result<(), String> {
        self.patch(self.field_edits(self.fields_of(index, component), [(key, value)]), true)
    }

    /// Writes several fields as one step back.
    pub fn write_fields(
        &mut self,
        index: usize,
        component: Option<usize>,
        values: Vec<(String, String)>,
    ) -> Result<(), String> {
        let values = values.iter().map(|(key, value)| (key.as_str(), value.clone()));
        self.patch(self.field_edits(self.fields_of(index, component), values), true)
    }

    pub fn transform(
        &mut self,
        index: usize,
        value: Transform,
        record: bool,
    ) -> Result<(), String> {
        self.patch(self.transform_edits(index, value)?, record)
    }

    fn transform_edits(&self, index: usize, value: Transform) -> Result<Vec<Change>, String> {
        if self.solid {
            return Err("A 3D position has three numbers".into());
        }
        let node = &self.entities[index];
        let old = node.transform(&self.source);
        let origin = |pivot| origin_near(pivot).0.to_owned();
        let values = [
            ("position", tuple(old.position), tuple(value.position)),
            ("rotation", format!("{}deg", tidy(old.rotation)), format!("{}deg", tidy(value.rotation))),
            ("scale", tuple(old.scale), tuple(value.scale)),
            ("size", tuple(old.size), tuple(value.size)),
            ("origin", origin(old.pivot), origin(value.pivot)),
        ];
        let changed = values.into_iter().filter(|(_, old, new)| old != new).map(|(key, _, new)| (key, new));
        Ok(self.field_edits(node.written(), changed))
    }

    fn edits_for(&self, index: usize, write: &Write) -> Result<Vec<Change>, String> {
        Ok(match write {
            Write::Fields(component, values) => {
                let values = values.iter().map(|(key, value)| (key.as_str(), value.clone()));
                self.field_edits(self.fields_of(index, *component), values)
            }
            Write::Place(place) => self.place_edits(index, *place)?,
            Write::Transform(transform) => self.transform_edits(index, *transform)?,
            Write::Component(kind, fields) => {
                let fields: Vec<_> = fields.iter().map(|(key, value)| (&**key, &**value)).collect();
                self.component_edits(index, kind, &fields)
            }
            Write::NoComponent(component) => {
                vec![(self.removal(&self.entities[index].components[*component].range), String::new())]
            }
            Write::NoField(key) => {
                let Written { fields, block, .. } = self.fields_of(index, None);
                let gone = fields.iter().filter(|field| field.name.eq_ignore_ascii_case(key));
                let gone: Vec<_> = gone.map(|field| field.start..field.value.end).collect();
                if gone.is_empty() {
                    return Ok(vec![]);
                }
                self.removals(block, gone).into_iter().map(|range| (range, String::new())).collect()
            }
        })
    }

    /// Writes into many entities, one step back for all of it or none of it if one fails. The text is read only once,
    /// and once more for those that share a line with another one. What is written must not change how many entities
    /// there are.
    pub fn write_all(&mut self, mut writes: Vec<(usize, Write)>, record: bool) -> Result<(), String> {
        let before = self.source.clone();
        let mut write = || -> Result<(), String> {
            while !writes.is_empty() {
                let (mut edits, mut later) = (Vec::new(), Vec::new());
                // Where something is changed already, by its beginning.
                let mut taken = std::collections::BTreeMap::<usize, usize>::new();
                for (index, write) in std::mem::take(&mut writes) {
                    let new = self.edits_for(index, &write)?;
                    let touches = |range: &Range<usize>| {
                        taken.range(..=range.end).next_back().is_some_and(|(_, end)| *end >= range.start)
                    };
                    if new.iter().any(|(range, _)| touches(range)) {
                        later.push((index, write));
                        continue;
                    }
                    taken.extend(new.iter().map(|(range, _)| (range.start, range.end)));
                    edits.extend(new);
                }
                self.patch(edits, false)?;
                writes = later;
            }
            Ok(())
        };
        let result = write();
        match result {
            Ok(()) if record => self.finish_edit(before),
            Ok(()) => {}
            Err(_) => self.cancel_edit(before),
        }
        result
    }

    /// An entity, written as at the beginning of a line, at the end of another one or of the document.
    fn insertion(&self, parent: Option<usize>, text: &str) -> Vec<Change> {
        match parent {
            Some(parent) => self.append(&self.entities[parent].block, &[text.to_owned()]),
            None => {
                let end = self.source.trim_end().len();
                vec![(end..self.source.len(), format!("\n\n{text}\n"))]
            }
        }
    }

    /// The same right before one that is there.
    fn insertion_before(&self, sibling: usize, text: &str) -> Vec<Change> {
        let sibling = &self.entities[sibling];
        let at = sibling.range.start;
        let indentation = &self.source[self.line_start(at)..at];
        let text = match (indentation.trim().is_empty(), sibling.parent) {
            (true, Some(_)) => format!("{},\n{indentation}", indented(text, indentation)),
            (true, None) => format!("{}\n\n{indentation}", indented(text, indentation)),
            (false, Some(_)) => format!("{text}, "),
            (false, None) => format!("{text} "),
        };
        vec![(at..at, text)]
    }

    /// The entity of a prefab that all others are in. A game takes only a prefab with one entity at the top.
    pub(super) fn root_of_prefab(&self) -> Option<usize> {
        self.entities.iter().position(|node| node.parent.is_none()).filter(|_| self.format.prefab())
    }

    /// Below what an entity gets that is to be in `parent`. In a prefab nothing stands beside the root.
    pub fn place_for(&self, parent: Option<usize>) -> Option<usize> {
        parent.or_else(|| self.root_of_prefab())
    }

    /// A new entity, with a component and its fields, one on each line, or as a copy of a prefab.
    fn create_at(
        &mut self,
        parent: Option<usize>,
        name: &str,
        component: Option<(&str, &str)>,
        place: Vec<String>,
        reference: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let parent = self.place_for(parent);
        let prefab = reference.filter(|(key, _)| *key == "prefab").map(|(_, path)| path);
        let mut entries = place;
        if let Some((kind, fields)) = component {
            let asset = reference.filter(|(key, _)| *key != "prefab");
            let asset = asset.map(|(key, path)| format!("{key}: {}", quoted(path)));
            let fields: Vec<_> = asset.into_iter().chain(fields.lines().map(str::to_owned)).collect();
            // A river along no path is none, so the path comes along.
            let parts = super::path3d::beside(kind).into_iter();
            entries.extend(parts.map(|(name, part)| block_text(&format!("{part} {name}"), &[])));
            entries.push(block_text(&format!("{kind} {}", instance_name(kind, &[])), &fields));
        }
        let text = block_text(&entity_head(&self.free_name(parent, name), prefab), &entries);
        self.patch(self.insertion(parent, &text), true)
    }

    pub fn create(
        &mut self,
        parent: Option<usize>,
        name: &str,
        component: Option<(&str, &str)>,
        position: Vec2,
        reference: Option<(&str, &str)>,
    ) -> Result<(), String> {
        if self.solid {
            return self.create_3d(parent, name, component, Vec3::ZERO, reference);
        }
        let above = self.place_for(parent).filter(|_| parent.is_none()).map(|root| self.world(root));
        let above = above.filter(|above| above.matrix2.determinant().abs() > 1e-5);
        let position = above.map_or(position, |above| above.inverse().transform_point2(position));
        self.create_at(parent, name, component, vec![format!("position: {}", tuple(position))], reference)
    }

    pub fn create_3d(
        &mut self,
        parent: Option<usize>,
        name: &str,
        component: Option<(&str, &str)>,
        position: Vec3,
        reference: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let position = if parent.is_none() { self.below_the_root(position) } else { position };
        self.create_at(parent, name, component, vec![format!("position: {}", triple(position))], reference)
    }

    /// A place of the world as what is new at the top has it, which in a prefab is below the root.
    fn below_the_root(&self, place: Vec3) -> Vec3 {
        let above = self.root_of_prefab().map(|root| self.world3(root));
        let above = above.filter(|above| above.matrix3.determinant().abs() > 1e-9);
        above.map_or(place, |above| above.inverse().transform_point3(place))
    }

    /// A new entity with a component, at the top of the scene and turned by some degrees.
    pub fn create_turned(&mut self, name: &str, component: (&str, &str), at: Vec3, turn: Vec3) -> Result<(), String> {
        let place = vec![format!("position: {}", triple(self.below_the_root(at))), format!("rotation: {}", triple(turn))];
        self.create_at(None, name, Some(component), place, None)
    }

    /// A new entity at a place of the world with these components, each with its fields as lines.
    pub fn create_with(
        &mut self,
        name: &str,
        at: Vec3,
        turn: Option<Vec3>,
        parts: &[(&str, Vec<String>)],
    ) -> Result<(), String> {
        self.as_one_edit(|document| document.preview_with(name, at, turn, parts))
    }

    /// The same without a step of undo, for a change that goes on.
    pub(super) fn preview_with(&mut self, name: &str, at: Vec3, turn: Option<Vec3>, parts: &[(&str, Vec<String>)]) -> Result<(), String> {
        let parent = self.root_of_prefab();
        let mut entries = vec![format!("position: {}", triple(self.below_the_root(at)))];
        entries.extend(turn.map(|turn| format!("rotation: {}", triple(turn))));
        entries.extend(parts.iter().map(|(kind, fields)| block_text(&format!("{kind} {}", instance_name(kind, &[])), fields)));
        let text = block_text(&entity_head(&self.free_name(parent, name), None), &entries);
        self.patch(self.insertion(parent, &text), false)
    }

    /// Places authored prefab copies in one edit. Poses are in world space.
    pub(super) fn place_prefabs(
        &mut self, parent: Option<usize>, file: &str, name: &str, poses: &[Place3],
    ) -> Result<(), String> {
        let parent = self.place_for(parent);
        let back = parent.map_or(Affine3A::IDENTITY, |id| self.world3(id).inverse());
        if !back.is_finite() { return Err("The parent has no invertible pose.".into()); }
        let mut names = self.entities.iter().filter(|node| node.parent == parent).map(|node| node.name.clone()).collect::<std::collections::HashSet<_>>();
        let mut pieces = Vec::new();
        let source = Some(file);
        for (i, pose) in poses.iter().enumerate() {
            let local = back * pose.matrix();
            if horizon::scene::Transform3D::from_matrix(local.into()).is_none() {
                return Err("The parent would shear a kit piece. Place it at the root or give its parent uniform scale.".into());
            }
            let pose = Place3::of(local);
            let name = (i + 1..).map(|n| format!("{name} {n}")).find(|candidate| names.insert(candidate.clone())).ok_or("No unused piece name.")?;
            let fields = vec![format!("position: {}", triple(pose.position)),
                format!("rotation: {}", triple(pose.rotation)), format!("scale: {}", triple(pose.scale))];
            pieces.push(block_text(&entity_head(&name, source), &fields));
        }
        if pieces.is_empty() { return Ok(()); }
        self.patch(self.insertion(parent, &pieces.join("\n")), true)
    }

    /// A new entity of a 3D document with children that are written as at the beginning of a line.
    pub fn create_group(&mut self, name: &str, position: Vec3, children: Vec<String>) -> Result<(), String> {
        let parent = self.root_of_prefab();
        let head = entity_head(&self.free_name(parent, name), None);
        let place = format!("position: {}", triple(self.below_the_root(position)));
        let entries: Vec<_> = std::iter::once(place).chain(children).collect();
        self.patch(self.insertion(parent, &block_text(&head, &entries)), true)
    }

    /// `name`, or with a number behind it when a sibling has it. The world is matched to the text by names.
    pub fn free_name(&self, parent: Option<usize>, name: &str) -> String {
        let taken = |name: &str| {
            let mut siblings = self.entities.iter().filter(|node| node.parent == parent);
            siblings.any(|node| node.name == name)
        };
        if !taken(name) {
            return name.to_owned();
        }
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        (2..)
            .map(|number| format!("{stem}{number}"))
            .find(|name| !taken(name))
            .unwrap_or_default()
    }

    /// What the file has of an entity, with everything in it.
    /// A component as at the beginning of a line.
    pub(super) fn text_of_component(&self, component: &Component) -> String {
        self.outdented(&component.range)
    }

    pub fn text_of(&self, index: usize) -> &str {
        &self.source[self.entities[index].range.clone()]
    }

    /// All that goes with an entity or a component: the comma behind it, its lines when nothing else is on them, and
    /// the empty line above.
    fn removal(&self, range: &Range<usize>) -> Range<usize> {
        let source = &self.source;
        let blank = |text: &str| text.len() - text.trim_start().len();
        let mut end = range.end;
        let gap = blank(&source[end..]);
        let has_comma = source[end + gap..].starts_with(',');
        if has_comma {
            end += gap + 1;
        }
        let (line, line_end) = (self.line_start(range.start), self.line_end(end));
        if source[line..range.start].trim().is_empty() && source[end..line_end].trim().is_empty() {
            let above = self.line_start(line.saturating_sub(1));
            let start = if source[above..line].trim().is_empty() { above } else { line };
            return start..(line_end + 1).min(source.len());
        }
        let before = source[..range.start].trim_end();
        if !has_comma && before.ends_with(',') {
            // The last one on a line with others.
            return before.len() - 1..end;
        }
        range.start..end + source[end..line_end].len() - source[end..line_end].trim_start().len()
    }

    #[cfg(test)]
    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        self.patch(vec![(self.removal(&self.entities[index].range), String::new())], true)
    }

    /// Those of `chosen` that aren't below another one of them.
    fn topmost(&self, chosen: &[usize]) -> Vec<usize> {
        let below = |id: usize| {
            let mut parent = self.entities[id].parent;
            while let Some(above) = parent {
                if chosen.contains(&above) {
                    return true;
                }
                parent = self.entities[above].parent;
            }
            false
        };
        chosen.iter().copied().filter(|id| !below(*id)).collect()
    }

    pub fn delete_all(&mut self, chosen: &[usize]) -> Result<(), String> {
        if self.root_of_prefab().is_some_and(|root| chosen.contains(&root)) {
            return Err("The root of a prefab can't be deleted. Delete its children, or the file in the Explorer.".into());
        }
        let removal = |id: usize| self.removal(&self.entities[id].range);
        self.take_out(self.topmost(chosen).into_iter().map(removal).collect())
    }

    /// Copies several and answers with where the copies are, in the same order. It is no step of undo yet.
    pub fn copy_all(&mut self, chosen: &[usize]) -> Result<Vec<usize>, String> {
        let paths: Vec<_> = self.topmost(chosen).iter().map(|id| super::pipeline::path(self, *id)).collect();
        let mut copies = Vec::with_capacity(paths.len());
        for path in &paths {
            let index = self.at_path(path).ok_or("Copied entity not found")?;
            let copy = self.copy_to_drag(index)?;
            copies.push(super::pipeline::path(self, copy));
        }
        // A copy moves what stands after it.
        let found: Option<Vec<_>> = copies.iter().map(|path| self.at_path(path)).collect();
        found.ok_or_else(|| "Copies not found".into())
    }

    /// The entity that the names from the root down lead to.
    pub(super) fn at_path(&self, path: &[String]) -> Option<usize> {
        let mut found = None;
        for name in path {
            let child = |node: &Entity| node.parent == found && node.name == *name;
            found = Some(self.entities.iter().position(child)?);
        }
        found
    }

    /// A copy that is dragged away at once. It becomes a step of undo together with the drag. Answers with the
    /// index of the copy.
    pub fn copy_to_drag(&mut self, index: usize) -> Result<usize, String> {
        if self.root_of_prefab() == Some(index) {
            return Err("The root of a prefab can't be duplicated, a prefab has exactly one root. Duplicate its children, or the file in the Explorer.".into());
        }
        let (parent, count) = (self.entities[index].parent, self.entities.len());
        let name = self.free_name(parent, &self.entities[index].name);
        self.patch(self.insertion(parent, &self.renamed(index, &name)), false)?;
        let copy = |node: &Entity| node.name == name && node.parent == parent;
        let found = self.entities.iter().rposition(copy).filter(|_| self.entities.len() > count);
        found.ok_or_else(|| "Copy not found".into())
    }

    /// The text of an entity as at the beginning of a line, with another name.
    fn renamed(&self, index: usize, name: &str) -> String {
        let node = &self.entities[index];
        let from = node.range.start;
        let mut text = self.text_of(index).to_owned();
        text.replace_range(node.name_range.start - from..node.name_range.end - from, &entity_label(name));
        outdented(&text, self.indentation(from))
    }

    /// Puts an entity below another one or beside it. Answers with where it is then.
    pub fn reparent(
        &mut self,
        index: usize,
        parent: Option<usize>,
        before: Option<usize>,
        keep_local: bool,
    ) -> Result<usize, String> {
        let mut now = index;
        // What is moved out of everything in a prefab is still in its root.
        let place = if self.root_of_prefab() == Some(index) { parent } else { self.place_for(parent) };
        let before = before.filter(|before| self.entities[*before].parent == place);
        let parent = place;
        self.as_one_edit(|document| {
            now = document.put_below(index, parent, before, keep_local)?;
            Ok(())
        })?;
        Ok(now)
    }

    /// Whether an entity is there only to hold others together.
    pub fn is_group(&self, index: usize) -> bool {
        let node = &self.entities[index];
        let holds = self.entities.iter().any(|other| other.parent == Some(index));
        holds && node.components.is_empty() && node.base.is_none() && !node.locked(&self.source)
    }

    /// The names that lead to an entity, if they don't lead to another one of the same name.
    fn only_path(&self, index: usize) -> Result<Vec<String>, String> {
        let path = super::pipeline::path(self, index);
        if self.at_path(&path) == Some(index) {
            return Ok(path);
        }
        Err(format!("Duplicate path {}. Rename one of the entities first.", path.join("/")))
    }

    /// Puts several below a new entity at this place of the world. They stay where they are. Answers with where the new
    /// one is.
    pub fn group(&mut self, chosen: &[usize], at: Vec3) -> Result<usize, String> {
        let goes = self.topmost(chosen);
        let parent = goes.first().and_then(|id| self.entities[*id].parent);
        let parent = parent.filter(|parent| goes.iter().all(|id| self.entities[*id].parent == Some(*parent)));
        // The root of a prefab can go into a group, which is the root then. All else stays in the root.
        let parent = parent.or_else(|| self.root_of_prefab().filter(|root| !goes.contains(root)));
        let above = parent.map_or(Affine3A::IDENTITY, |parent| self.world3(parent));
        if goes.is_empty() || above.matrix3.determinant().abs() < 1e-9 {
            return Err("Nothing to group".into());
        }
        let paths = goes.iter().map(|id| self.only_path(*id)).collect::<Result<Vec<_>, _>>()?;
        let name = self.free_name(parent, "Group");
        let mut group = parent.map_or(vec![], |parent| super::pipeline::path(self, parent));
        group.push(name.clone());
        let lost = || "Entities to group not found".to_owned();
        self.as_one_edit(|document| {
            let place = format!("position: {}", triple(above.inverse().transform_point3(at)));
            let text = block_text(&entity_head(&name, None), &[place]);
            document.patch(document.insertion(parent, &text), false)?;
            for path in &paths {
                // Each one that moves changes the numbers of what stands behind it.
                let (index, into) = (document.at_path(path).ok_or_else(lost)?, document.at_path(&group).ok_or_else(lost)?);
                document.put_below(index, Some(into), None, false)?;
            }
            Ok(())
        })?;
        self.at_path(&group).ok_or_else(lost)
    }

    /// Takes everything out of the groups among `chosen`, which are gone then. Answers with where it is now.
    pub fn ungroup(&mut self, chosen: &[usize]) -> Result<Vec<usize>, String> {
        if self.root_of_prefab().is_some_and(|root| chosen.contains(&root) && self.is_group(root)) {
            return Err("The root of a prefab can't be ungrouped, a prefab has exactly one root.".into());
        }
        let groups = chosen.iter().filter(|id| self.is_group(**id)).map(|id| self.only_path(*id));
        let mut groups = groups.collect::<Result<Vec<_>, _>>()?;
        groups.sort_by_key(Vec::len);
        let mut free: Vec<Vec<String>> = Vec::new();
        let lost = || "Entities in the group not found".to_owned();
        self.as_one_edit(|document| {
            // The innermost first, so that a group in a group is still where its path says.
            for path in groups.iter().rev() {
                let mut group = document.at_path(path).ok_or_else(lost)?;
                let parent = document.entities[group].parent;
                let above = &path[..path.len() - 1];
                while let Some(child) = document.entities.iter().position(|node| node.parent == Some(group)) {
                    let name = document.free_name(parent, &document.entities[child].name);
                    document.put_below(child, parent, Some(group), false)?;
                    free.push(above.iter().cloned().chain([name]).collect());
                    group = document.at_path(path).ok_or_else(lost)?;
                }
                free.retain(|other| other != path);
                let range = document.removal(&document.entities[group].range);
                document.patch(vec![(range, String::new())], false)?;
            }
            Ok(())
        })?;
        Ok(free.iter().filter_map(|path| self.at_path(path)).collect())
    }

    /// Gives an entity a material with these maps, or changes the first one it has. One of a block lies in meters.
    pub fn cover(&mut self, index: usize, maps: &[(&str, String)], block: bool) -> Result<(), String> {
        let has = self.entities[index].components.iter().position(|component| component.kind == "Material3D");
        let Some(component) = has else {
            let whole = if block { Some(("tile_size", "1")) } else { None };
            let fields: Vec<_> = whole.into_iter().chain(maps.iter().map(|(field, path)| (*field, &**path))).collect();
            return self.bring_component(index, "Material3D", &fields, true);
        };
        // A map of the surface before has nothing to do with this one.
        let fields = &self.entities[index].components[component].fields;
        let old = ["base_color", "normal", "roughness", "metallic", "occlusion", "height", "emissive", "orm"].map(|map| format!("maps.{map}"));
        let gone = old.iter().filter(|field| fields.iter().any(|known| known.name == **field));
        let gone = gone.filter(|field| maps.iter().all(|(new, _)| new != field)).map(|field| (field.clone(), quoted("")));
        // Neither have those of the model below it.
        let of_model = fields.iter().any(|known| known.name == "model_maps").then(|| ("model_maps".to_owned(), "false".to_owned()));
        let gone = gone.chain(of_model);
        let values = gone.chain(maps.iter().map(|(field, path)| ((*field).to_owned(), path.clone()))).collect();
        self.write_fields(index, Some(component), values)
    }

    /// [`reparent`](Self::reparent) as a part of a step of undo.
    fn put_below(
        &mut self,
        index: usize,
        parent: Option<usize>,
        before: Option<usize>,
        keep_local: bool,
    ) -> Result<usize, String> {
        let node = &self.entities[index];
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if id == index {
                return Err("An entity can't be parented to its own descendant".into());
            }
            ancestor = self.entities[id].parent;
        }
        if before == Some(index) {
            return Ok(index);
        }
        let name = if node.parent == parent { node.name.clone() } else { self.free_name(parent, &node.name) };
        let mut text = self.renamed(index, &name);
        if !keep_local && node.parent != parent {
            let flat = "Can't reparent under a parent with zero scale";
            // Where it is now is written into the text of the entity by itself.
            let header = if self.solid { "scene 3d" } else { "scene 2d" };
            // With its path, since a copy needs only what differs from what its prefab says.
            let mut alone = Self::parse(self.path.clone(), format!("{header}\n{text}\n"))?;
            if self.solid {
                let above = parent.map_or(Affine3A::IDENTITY, |parent| self.world3(parent));
                if above.matrix3.determinant().abs() < 1e-9 {
                    return Err(flat.into());
                }
                let edits = alone.place_edits_below(above, 0, Place3::of(above.inverse() * self.world3(index)))?;
                alone.patch(edits, false)?;
            } else {
                let above = parent.map_or(Affine2::IDENTITY, |parent| self.world(parent));
                if above.matrix2.determinant().abs() < 0.00001 {
                    return Err(flat.into());
                }
                let mut transform = node.transform(&self.source);
                transform.position = above.inverse().transform_point2(self.world(index).translation);
                alone.transform(0, transform, false)?;
            }
            text = alone.text_of(0).to_owned();
        }
        // An entity is followed by all that is in it, so those behind move up by as many.
        let inside = self.entities[index..].iter().take_while(|other| other.range.start < node.range.end).count();
        let left = |id: usize| if id > index { id - inside } else { id };
        let (parent, before) = (parent.map(left), before.map(left));
        self.patch(vec![(self.removal(&self.entities[index].range), String::new())], false)?;
        let insertion = match before {
            Some(sibling) => self.insertion_before(sibling, &text),
            None => self.insertion(parent, &text),
        };
        self.patch(insertion, false)?;
        // Without one that it stands before, it is the last below its parent.
        let last = || self.entities.iter().rposition(|node| node.parent == parent);
        before.or_else(last).ok_or_else(|| "Moved entity not found".into())
    }

    #[cfg(test)]
    pub fn add_component(&mut self, index: usize, kind: &str) -> Result<(), String> {
        self.add_component_with_fields(index, kind, &[])
    }

    pub fn add_component_with_fields(
        &mut self,
        index: usize,
        kind: &str,
        fields: &[(&str, &str)],
    ) -> Result<(), String> {
        self.bring_component(index, kind, fields, true)
    }

    /// The same, and without `record` it belongs to the step before.
    pub fn bring_component(
        &mut self,
        index: usize,
        kind: &str,
        fields: &[(&str, &str)],
        record: bool,
    ) -> Result<(), String> {
        self.patch(self.component_edits(index, kind, fields), record)
    }

    /// Adds a script to entities, with the components each lacks that the script expects beside it.
    pub(super) fn add_script(&mut self, kind: &str, places: &[(usize, Vec<(String, String)>)]) -> Result<(), String> {
        self.as_one_edit(|document| {
            for (index, parts) in places {
                for (name, part) in parts {
                    let text = block_text(&format!("{part} {name}"), &[]);
                    document.patch(document.append(&document.entities[*index].block, &[text]), false)?;
                }
                document.bring_component(*index, kind, &[], false)?;
            }
            Ok(())
        })
    }

    pub(super) fn part_name_taken(&self, entity: usize, name: &str) -> bool {
        self.entities[entity].components.iter().any(|part| part.name == name)
            || self.entities.iter().any(|node| node.parent == Some(entity) && node.name == name)
    }

    pub(super) fn rename_component(&mut self, entity: usize, at: usize, value: &str) -> Result<(), String> {
        let name = value.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("Enter a name for the cut.".into());
        }
        let parts = &self.entities[entity].components;
        let here = parts.get(at).ok_or("This cut is no longer available.")?;
        if here.name == name {
            return Ok(());
        }
        if self.part_name_taken(entity, name) {
            return Err("A component or child entity already uses this name.".into());
        }
        self.patch(vec![(here.name_range.clone(), entity_label(name))], true)
    }

    pub(super) fn copy_component(&mut self, entity: usize, at: usize, name: &str) -> Result<(), String> {
        let part = self.entities[entity].components.get(at).ok_or("This component is no longer available.")?;
        let mut copy = self.source[part.range.clone()].to_owned();
        let start = part.name_range.start - part.range.start;
        let end = part.name_range.end - part.range.start;
        copy.replace_range(start..end, &entity_label(name));
        self.add_parts(entity, &[copy])
    }

    /// Adds components that are written already as a scene has them, all of them as one edit.
    pub(super) fn add_parts(&mut self, index: usize, parts: &[String]) -> Result<(), String> {
        self.as_one_edit(|document| document.preview_parts(index, parts))
    }

    /// Adds such components in place of those with these numbers. One step of undo.
    pub(super) fn swap_parts(&mut self, index: usize, gone: &[usize], parts: &[String]) -> Result<(), String> {
        self.as_one_edit(|document| {
            let node = &document.entities[index];
            let gone = gone.iter().map(|at| node.components[*at].range.clone()).collect();
            let places = document.removals(&node.block, gone);
            document.patch(joined(places).into_iter().map(|place| (place, String::new())).collect(), false)?;
            document.preview_parts(index, parts)
        })
    }

    /// The same without a step of undo, for a change that goes on.
    pub(super) fn preview_parts(&mut self, index: usize, parts: &[String]) -> Result<(), String> {
        self.patch(self.append(&self.entities[index].block, parts), false)
    }

    fn component_edits(&self, index: usize, kind: &str, fields: &[(&str, &str)]) -> Vec<Change> {
        let node = &self.entities[index];
        if !SEVERAL.contains(&kind) && node.components.iter().any(|c| c.kind == kind) {
            return Vec::new();
        }
        let entries = entries_of(fields.iter().map(|(key, value)| (*key, (*value).to_owned())).collect(), true);
        let text = block_text(&format!("{kind} {}", instance_name(kind, &node.components)), &entries);
        self.append(&node.block, &[text])
    }

    /// Lays a ground over the mesh of an entity, with a base and a first layer to paint on it. `lies` is its size and its
    /// middle, if the mesh is known.
    pub(super) fn add_ground(&mut self, index: usize, lies: Option<(Vec2, Vec2)>) -> Result<(), String> {
        self.as_one_edit(|document| {
            let texts: Vec<_> = lies.map(|(size, middle)| [("size", tuple(size)), ("center", tuple(middle))]).into_iter().flatten().collect();
            let fields: Vec<_> = texts.iter().map(|(name, value)| (*name, &**value)).collect();
            document.bring_component(index, "Terrain3D", &fields, false)?;
            let [earth, grass] = GROUND_COLORS;
            document.bring_component(index, "TerrainLayer3D", &[("base_color", earth)], false)?;
            document.bring_component(index, "TerrainLayer3D", &[("paint", "red"), ("base_color", grass)], false)
        })
    }

    pub fn remove_component(&mut self, index: usize, component: usize) -> Result<(), String> {
        let removal = self.removal(&self.entities[index].components[component].range);
        self.patch(vec![(removal, String::new())], true)
    }

    pub(super) fn kept_path_in_history(&self, path: &str) -> bool {
        let path = quoted(path);
        self.undo.iter().chain(&self.redo).any(|step| step.source.contains(&path))
    }

    pub fn prefab_source(&self, index: usize) -> String {
        let header = if self.solid { "prefab 3d" } else { "prefab 2d" };
        format!("{header}\n{}\n", self.outdented(&self.entities[index].range))
    }

    pub fn preview_field(
        &mut self,
        index: usize,
        component: Option<usize>,
        key: &str,
        value: String,
    ) -> Result<(), String> {
        self.patch(self.field_edits(self.fields_of(index, component), [(key, value)]), false)
    }

    /// The same field of several components at once, which reads the document again only once.
    pub(super) fn preview_fields(&mut self, index: usize, key: &str, values: Vec<(usize, String)>) -> Result<(), String> {
        let edits = |(component, value)| self.field_edits(self.fields_of(index, Some(component)), [(key, value)]);
        let edits = values.into_iter().flat_map(edits).collect();
        self.patch(edits, false)
    }

    /// Whose field an override such as `sprite.tint` or `Arm.sprite.tint` of `index` sets, and its name. What isn't in
    /// this document stays an override of the entity.
    fn overridden<'a>(&self, index: usize, key: &'a str) -> (usize, Option<usize>, &'a str) {
        if let Some((name, rest)) = key.split_once('.') {
            let child = |node: &Entity| node.parent == Some(index) && node.name == name;
            if let Some(child) = self.entities.iter().position(child) {
                return self.overridden(child, rest);
            }
            let component = self.entities[index].components.iter().position(|component| component.name == name);
            // It may be in a group, `environment.fog.density`.
            if component.is_some() && rest.matches('.').count() <= 1 {
                return (index, component, rest);
            }
        }
        (index, None, key)
    }

    /// Writes what `id` of `from`, a copy of `target`, changes into `target`. Where the copy is stays its own when
    /// `is_copy` is true.
    fn take_over(&mut self, target: usize, from: &Document, id: usize, is_copy: bool) -> Result<(), String> {
        let node = &from.entities[id];
        for name in node.removed_names() {
            self.take_away(target, name)?;
        }
        let mut added = vec![];
        for component in &node.components {
            let there = self.entities[target].components.iter().position(|own| own.name == component.name);
            let Some(there) = there else {
                self.patch(self.append(&self.entities[target].block, &[from.outdented(&component.range)]), false)?;
                added.push(&*component.name);
                continue;
            };
            let kind = &self.entities[target].components[there].kind;
            if !kind.eq_ignore_ascii_case(&component.kind) {
                return Err(format!("{} is a {kind} in the prefab and a {} here", component.name, component.kind));
            }
            for field in &component.fields {
                self.preview_field(target, Some(there), &field.name, from.source[field.value.clone()].to_owned())?;
            }
        }
        for child in from.children_of(id) {
            let node = &from.entities[child];
            let there = self.children_of(target).find(|own| self.entities[*own].name == node.name);
            match there {
                Some(there) if node.base.is_none() => self.take_over(there, from, child, false)?,
                Some(there) => {
                    let place = self.entities[there].range.clone();
                    let text = indented(&from.outdented(&node.range), self.indentation(place.start));
                    self.patch(vec![(place, text)], false)?;
                }
                None => {
                    self.patch(self.insertion(Some(target), &from.outdented(&node.range)), false)?;
                    added.push(&*node.name);
                }
            }
        }
        self.drop_hidden(target, &added)?;
        for field in &node.fields {
            if !(is_copy && is_place(&field.name)) {
                let (entity, component, key) = self.overridden(target, &field.name);
                self.preview_field(entity, component, key, from.source[field.value.clone()].to_owned())?;
            }
        }
        Ok(())
    }

    /// Takes out the values such as `glow.range` that an entity has for what was `added` to it with a value of its own.
    fn drop_hidden(&mut self, id: usize, added: &[&str]) -> Result<(), String> {
        let node = &self.entities[id];
        let is_hidden = |field: &&Field| {
            let is_added = field.name.split_once('.').is_some_and(|(of, _)| added.contains(&of));
            let (entity, component, key) = self.overridden(id, &field.name);
            let is_said = || self.fields_of(entity, component).field(key).is_some();
            is_added && (entity, component) != (id, None) && is_said()
        };
        let hidden: Vec<_> = node.fields.iter().filter(is_hidden).map(|field| field.start..field.value.end).collect();
        if hidden.is_empty() {
            return Ok(());
        }
        let places = self.removals(&node.block, hidden);
        self.patch(places.into_iter().map(|place| (place, String::new())).collect(), false)
    }

    /// Takes a component or a child away from an entity. What a prefab gives it is named as removed.
    fn take_away(&mut self, id: usize, name: &str) -> Result<(), String> {
        let node = &self.entities[id];
        let is_of_it = |field: &&Field| field.name.strip_prefix(name).is_some_and(|rest| rest.starts_with('.'));
        let fields = node.fields.iter().filter(is_of_it);
        let components = node.components.iter().filter(|component| component.name == name);
        let children = self.children_of(id).map(|child| &self.entities[child]).filter(|child| child.name == name);
        let things: Vec<_> = components.map(|it| it.range.clone()).chain(children.map(|it| it.range.clone())).collect();
        let gone: Vec<_> = fields.map(|field| field.start..field.value.end).chain(things).collect();
        if !gone.is_empty() {
            let places = self.removals(&node.block, gone);
            self.patch(places.into_iter().map(|place| (place, String::new())).collect(), false)?;
        }
        let is_given = self.inherited(id).is_some_and(|parts| parts.gives(name));
        if is_given && !self.entities[id].removed_names().any(|removed| removed == name) {
            self.patch(self.append(&self.entities[id].block, &[format!("remove {name}")]), false)?;
        }
        Ok(())
    }

    /// What the prefabs give an entity beside its own text. Nothing if they can't be read or there are none.
    fn inherited(&self, id: usize) -> Option<Parts> {
        let node = &self.entities[id];
        if let Some(base) = &node.base {
            let root = self.root.clone().or_else(|| super::prefabs::base_dir(None, &self.path))?;
            return Parts::known(&root, base).map(|parts| (*parts).clone());
        }
        let given = self.inherited(node.parent?)?;
        given.children.into_iter().find(|(name, _)| *name == node.name).map(|(_, parts)| parts)
    }

    /// Writes everything that a copy changes or has for itself into its prefab, but not where the copy is.
    pub fn apply_to_prefab(&self, index: usize, prefab: &mut Document) -> Result<(), String> {
        prefab.take_over(0, self, index, true)
    }

    /// Writes one field of a copy into its prefab, which has `parts` with what its own prefabs give it.
    pub fn apply_field(
        &self,
        index: usize,
        (component, key): (Option<usize>, &str),
        value: String,
        prefab: &mut Document,
        parts: &Parts,
    ) -> Result<(), String> {
        let Some(component) = component.map(|at| &self.entities[index].components[at]) else {
            let (entity, component, key) = prefab.overridden(0, key);
            return prefab.preview_field(entity, component, key, value);
        };
        if !parts.has(component) {
            return Err("The prefab doesn't have this component".into());
        }
        let key = format!("{}.{key}", component.name);
        let (entity, component, key) = prefab.overridden(0, &key);
        prefab.preview_field(entity, component, key, value)
    }

    /// The entities right below another one, in the order of the text.
    pub(super) fn children_of(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        self.all_below(id).filter(move |below| self.entities[*below].parent == Some(id))
    }

    /// The children of an entity, with theirs.
    pub(super) fn all_below(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.entities[id].range.end;
        (id + 1..self.entities.len()).take_while(move |below| self.entities[*below].range.start < end)
    }

    /// Takes everything out by which copies differ from their prefabs, as one step, so that they follow them again.
    /// Where a copy stands stays its own, and so does what only the copy has. Answers with where the copies are then.
    pub fn revert_copies(&mut self, copies: &[(usize, Rc<Parts>)], chosen: &[usize]) -> Result<Vec<usize>, String> {
        self.follow(copies, chosen, false)
    }

    /// As [`revert_copies`](Self::revert_copies) for a copy whose prefab has just got everything from it, so that nothing
    /// is the copy's own any more but where it stands.
    pub fn leave_to_prefab(&mut self, copy: usize, parts: Rc<Parts>, chosen: &[usize]) -> Result<Vec<usize>, String> {
        self.follow(&[(copy, parts)], chosen, true)
    }

    fn follow(&mut self, copies: &[(usize, Rc<Parts>)], chosen: &[usize], has_all: bool) -> Result<Vec<usize>, String> {
        let (mut ranges, mut lost) = (vec![], vec![]);
        for (id, parts) in copies {
            let mut parts = (**parts).clone();
            if !has_all {
                self.keep_replaced(*id, &mut parts);
            }
            self.changes_of(*id, &parts, (true, has_all), &mut ranges, &mut lost);
        }
        // Whoever has gone takes everything below along.
        let mut is_gone = vec![false; self.entities.len()];
        for id in 0..is_gone.len() {
            is_gone[id] = lost.contains(&id) || self.entities[id].parent.is_some_and(|parent| is_gone[parent]);
        }
        self.take_out(ranges)?;
        let now = |id: &usize| id - is_gone[..*id].iter().filter(|gone| **gone).count();
        Ok(chosen.iter().filter(|id| !is_gone[**id]).map(now).collect())
    }

    /// Finds the places of what a copy changes, and the entities that go as a whole. Whether nothing would be left of
    /// this entity, and then its own places aren't among them. `has_all` says that the prefab has everything already.
    fn changes_of(
        &self,
        id: usize,
        parts: &Parts,
        (is_copy, has_all): (bool, bool),
        ranges: &mut Vec<Range<usize>>,
        lost: &mut Vec<usize>,
    ) -> bool {
        let node = &self.entities[id];
        // What the copy has in the place of something needs that gone.
        let replaced: Vec<_> = node.removed_names().filter(|name| !has_all && self.is_replaced(id, parts, name)).collect();
        let of_prefab = |child: usize| parts.children.iter().find(|(name, _)| *name == self.entities[child].name);
        let stays = |name: &str| is_copy && is_place(name) || self.is_own_value(id, parts, name);
        let removed = node.removed.iter().filter(|(_, name)| !replaced.contains(&&**name)).map(|(range, _)| range.clone());
        let fields = node.fields.iter().filter(|field| !stays(&field.name)).map(|field| field.start..field.value.end);
        let components = node.components.iter().filter(|component| parts.has(component)).map(|component| component.range.clone());
        let mut gone: Vec<_> = fields.chain(components).chain(removed).collect();
        let mut entries = node.fields.len() + node.components.len() + node.removed.len();
        for child in self.children_of(id) {
            entries += 1;
            let Some((_, parts)) = of_prefab(child) else { continue };
            // One with a prefab of its own stands in the place of the other.
            if self.entities[child].base.is_some() || self.changes_of(child, parts, (false, has_all), ranges, lost) {
                gone.push(self.entities[child].range.clone());
                lost.push(child);
            }
        }
        if !is_copy && gone.len() == entries {
            return true;
        }
        if !gone.is_empty() {
            ranges.extend(self.removals(&node.block, gone));
        }
        false
    }

    /// Takes out of `parts` what a copy and its children have something of their own in the place of. That is the copy's as
    /// a whole, and so is a value for it, wherever it is said.
    fn keep_replaced(&self, id: usize, parts: &mut Parts) {
        let replaced: Vec<_> = self.entities[id].removed_names().filter(|name| self.is_replaced(id, parts, name)).collect();
        for name in replaced {
            parts.take_away(name);
        }
        for child in self.children_of(id) {
            let node = &self.entities[child];
            if node.base.is_none()
                && let Some((_, parts)) = parts.children.iter_mut().find(|(name, _)| *name == node.name)
            {
                self.keep_replaced(child, parts);
            }
        }
    }

    /// Whether a copy that removes `name` has something of its own in that place.
    fn is_replaced(&self, id: usize, parts: &Parts, name: &str) -> bool {
        self.entities[id].components.iter().any(|own| own.name == name && !parts.has(own))
            || self.children_of(id).any(|child| self.entities[child].name == name && self.entities[child].base.is_none())
    }

    /// Whether `name`, such as `glow.range` or `Arm.Ring.position`, is a value for something that only the copy has.
    fn is_own_value(&self, id: usize, parts: &Parts, name: &str) -> bool {
        let Some((of, rest)) = name.split_once('.') else { return false };
        if self.entities[id].components.iter().any(|component| component.name == of && !parts.has(component)) {
            return true;
        }
        let Some(child) = self.children_of(id).find(|child| self.entities[*child].name == of) else { return false };
        match parts.children.iter().find(|(name, _)| name == of) {
            None => true,
            Some((_, parts)) => self.entities[child].base.is_none() && self.is_own_value(child, parts, rest),
        }
    }

    /// Takes a field out of each of these, as one step. A component of a copy that says nothing more goes with it.
    pub fn take_fields_out(&mut self, fields: &[(usize, Option<usize>, &str)]) -> Result<(), String> {
        self.take_out(fields.iter().flat_map(|field| self.field_removal(*field, true)).collect())
    }

    /// Takes a field out, so that it is what the component is by itself. That stays, also with nothing in it.
    pub fn reset_field(&mut self, id: usize, component: Option<usize>, key: &str) -> Result<(), String> {
        self.take_out(self.field_removal((id, component, key), false))
    }

    /// What goes with a field. `whole` says that a component goes with its last one.
    fn field_removal(&self, (id, component, key): (usize, Option<usize>, &str), whole: bool) -> Vec<Range<usize>> {
        let written = self.fields_of(id, component);
        let Some(field) = written.field(key) else { return vec![] };
        let node = &self.entities[id];
        let is_only = |group: &Group| written.fields.iter().filter(|field| group.value.contains(&field.start)).count() == 1;
        match (component.map(|at| &node.components[at]), written.group_with(field)) {
            (Some(component), _) if whole && written.fields.len() == 1 && !self.has_comment(written.block) => {
                self.removals(&node.block, vec![component.range.clone()])
            }
            // A group that says nothing more goes with its last field.
            (_, Some(group)) if is_only(group) && !self.has_comment(&group.block) => {
                self.removals(written.block, vec![group.start..group.value.end])
            }
            (_, group) => {
                let block = group.map_or(written.block, |group| &group.block);
                self.removals(block, vec![field.start..field.value.end])
            }
        }
    }

    fn has_comment(&self, block: &Block) -> bool {
        let inside = &self.source[block.start..block.close];
        Parser::new(inside).is_ok_and(|parser| {
            let from = |at: usize| at.checked_sub(1).map_or(0, |last| parser.tokens[last].range.end);
            let to = |at: usize| parser.tokens.get(at).map_or(inside.len(), |token| token.range.start);
            (0..=parser.tokens.len()).any(|at| !inside[from(at)..to(at)].trim().is_empty())
        })
    }

    /// The places that go when these entries of a block do, with their commas and lines.
    fn removals(&self, block: &Block, gone: Vec<Range<usize>>) -> Vec<Range<usize>> {
        let inside = &self.source[block.start..block.close];
        if !inside.contains('\n') {
            let entries = split_entries(inside);
            let place = |entry: &str| {
                let start = block.start + (entry.as_ptr() as usize - inside.as_ptr() as usize);
                start..start + entry.len()
            };
            let entries: Vec<_> = entries.into_iter().map(place).collect();
            // Where a comma is missing two entries look like one.
            if gone.iter().all(|range| entries.contains(range)) {
                let Some(last) = entries.iter().rposition(|entry| !gone.contains(entry)) else {
                    return vec![block.start..block.close];
                };
                let mut places: Vec<_> =
                    (0..last).filter(|at| gone.contains(&entries[*at])).map(|at| entries[at].start..entries[at + 1].start).collect();
                if last + 1 < entries.len() {
                    places.push(entries[last].end..entries[entries.len() - 1].end);
                }
                return places;
            }
        }
        let places = joined(gone.iter().map(|range| self.removal(range)).collect());
        let (mut left, mut from) = (String::new(), block.start);
        for place in &places {
            left.push_str(self.source.get(from..place.start).unwrap_or_default());
            from = place.end;
        }
        left.push_str(self.source.get(from..block.close).unwrap_or_default());
        // Nothing but the braces is left.
        if left.trim().is_empty() { vec![block.start..block.close] } else { places }
    }

    fn take_out(&mut self, ranges: Vec<Range<usize>>) -> Result<(), String> {
        self.patch(joined(ranges).into_iter().map(|range| (range, String::new())).collect(), true)
    }

    /// Puts what the prefab has into the text of the copy. If the prefab is a copy of another one, that stays.
    pub fn unpack_from(&mut self, index: usize, prefab: &Document) -> Result<(), String> {
        let node = &self.entities[index];
        let mut merged = prefab.clone();
        merged.rename(0, &node.name)?;
        merged.take_over(0, self, index, false)?;
        let text = merged.outdented(&merged.entities[0].range);
        let text = indented(&text, self.indentation(node.range.start));
        self.patch(vec![(node.range.clone(), text)], true)
    }
}

#[derive(Debug)]
pub(super) struct SchemaField {
    pub name: String,
    /// The type it is declared with, without what stands in `<>` or a `?` behind it.
    pub of: String,
    /// Its default, or what a value of its type begins with, as a document writes it. Empty for a type that has no such
    /// beginning, as an enum.
    pub value: String,
    /// Whether `value` stands like this in the script. `Mood.Calm` is only `Calm` here, and no field of that name is meant.
    pub is_as_written: bool,
    /// The ends of its range as they are written, `0` and `max` of `in 0 to max`.
    pub ends: Option<[String; 2]>,
    /// Whether a document can give it: the fields of a component and the parameters of a behaviour.
    pub is_given: bool,
    /// Whether it has no default, so that somebody has to give a value.
    pub is_needed: bool,
    /// What its `///` says about it.
    pub note: String,
    /// The `@group` it is in.
    pub group: Option<Rc<str>>,
    /// The condition of its `@when`.
    pub when: Option<Rc<str>>,
}

/// A component or a behaviour of a script.
#[derive(Debug)]
pub(super) struct Script {
    pub name: String,
    /// `prefabs.bolt` of a behaviour that is written `for` it.
    pub target: Option<String>,
    pub fields: Vec<SchemaField>,
    /// The components it expects beside it, each by the name it uses and its kind.
    pub expects: Vec<(String, String)>,
}

/// What a document has for the field of that name, if it has anything.
pub(super) type Given<'a, 'text> = &'a (dyn Fn(&str) -> Option<&'text str> + 'a);

impl Script {
    pub fn field(&self, name: &str) -> Option<&SchemaField> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// What the field `name` has while no document says it. That can be what another one has, as in `current: int = max`.
    /// `None` if it comes down to a value that somebody has to give.
    pub fn default_of<'a, 'text: 'a>(&'a self, name: &str, given: Given<'_, 'text>) -> Option<&'a str> {
        let mut field = self.field(name)?;
        // Fields that name each other in a circle have no value.
        for _ in &self.fields {
            let Some(other) = self.field(&field.value).filter(|_| field.is_as_written) else {
                return (!field.is_needed).then_some(&*field.value);
            };
            if let Some(raw) = given(&other.name) {
                return Some(raw);
            }
            field = other;
        }
        None
    }

    /// The ends of the range of the field `name`, if both are plain numbers, or fields that have one, and the first one is
    /// smaller.
    pub fn range_of(&self, name: &str, given: Given<'_, '_>) -> Option<(f32, f32)> {
        let ends = self.field(name)?.ends.as_ref()?;
        let [first, last] = ends.each_ref().map(|end| match self.field(end) {
            Some(field) => number(given(&field.name).or_else(|| self.default_of(end, given))?),
            None => number(end),
        });
        Some((first?, last?)).filter(|(first, last)| first < last)
    }
}

/// A default of a script as a document writes it: `Mood.Calm` is `Calm` there and `vec2(1, 0)` is `(1, 0)`. The files of a
/// project, as `prefabs.bolt`, have the same name in both. They begin with a small letter, and types with a capital one.
pub(super) fn as_document(raw: &str) -> &str {
    let is_word = |word: &str| word.starts_with(char::is_alphabetic) && word.chars().all(|c| c.is_alphanumeric() || c == '_');
    if let Some((group, case)) = raw.split_once('.')
        && group.starts_with(char::is_uppercase)
        && is_word(group)
        && is_word(case)
    {
        return case;
    }
    ["vec2", "vec3", "vec4"].iter().find_map(|name| raw.strip_prefix(name)).map_or(raw, str::trim_start)
}

pub(super) fn behaviour_locations(source: &str) -> Vec<(String, usize, usize)> {
    let Ok(parser) = Parser::new(source) else {
        return Vec::new();
    };
    parser
        .tokens
        .iter()
        .enumerate()
        .filter_map(|(i, token)| {
            if !matches!(parser.text(i), "behaviour" | "behavior") {
                return None;
            }
            let name = parser.text(i + 1);
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return None;
            }
            let prefix = &source[..token.range.start];
            let line = prefix.bytes().filter(|&byte| byte == b'\n').count();
            let column = prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count();
            Some((name.to_owned(), line, column))
        })
        .collect()
}

/// The text of the `///` lines above what begins at `start`. Attributes may stand between, and a blank `///` begins a
/// new paragraph. Nothing for what isn't the first on its line, since the lines above are about another one then.
fn note_above(source: &str, start: usize) -> String {
    let line = source[..start].rfind('\n').map_or(0, |at| at + 1);
    if !source[line..start].trim().is_empty() {
        return String::new();
    }
    let above = source[..line].lines().rev().map(str::trim);
    let lines: Vec<_> = above
        .skip_while(|line| line.starts_with('@'))
        .map_while(|line| line.strip_prefix("///").filter(|text| !text.starts_with('/')))
        .collect();
    let mut note = String::new();
    for text in lines.into_iter().rev().map(str::trim) {
        if text.is_empty() {
            note.push('\n');
        } else {
            if !note.is_empty() && !note.ends_with('\n') {
                note.push(' ');
            }
            note.push_str(text);
        }
    }
    note.trim().to_owned()
}

/// What the blocks `expects { body: CharacterBody2D }` in the body of a behaviour name.
fn expected(parser: &Parser<'_>, body: usize) -> Vec<(String, String)> {
    let members = parser.members(body);
    let blocks = members.windows(2).filter(|pair| parser.text(pair[0]) == "expects" && parser.text(pair[1]) == "{");
    let parts = blocks.flat_map(|pair| {
        let parts = parser.members(pair[1]);
        let named = parts.windows(3).filter(|part| parser.text(part[1]) == ":");
        named.map(|part| (parser.text(part[0]).to_owned(), parser.text(part[2]).to_owned())).collect::<Vec<_>>()
    });
    parts.collect()
}

pub(super) fn script_components(source: &str) -> Vec<Script> {
    let Ok(parser) = Parser::new(source) else {
        return Vec::new();
    };
    let mut components = Vec::new();
    for at in 0..parser.tokens.len() {
        // A behaviour declares its fields in a body or as parameters after its name.
        let declares = match parser.text(at) {
            "component" => parser.text(at + 2) == "{",
            "behaviour" | "behavior" => matches!(parser.text(at + 2), "{" | "("),
            _ => false,
        };
        if !declares {
            continue;
        }
        let name = parser.text(at + 1);
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))
        {
            continue;
        }
        let is_component = parser.text(at) == "component";
        let is_given = is_component || parser.text(at + 2) == "(";
        let behind = parser.close(at + 2) + 1;
        let target = (parser.text(behind) == "for").then(|| parser.text(behind + 1).to_owned());
        let members = parser.members(at + 2);
        let mut fields = Vec::new();
        // A group goes on until the next one begins.
        let mut group: Option<Rc<str>> = None;
        let mut when = None;
        // Where the attributes before a field begin.
        let mut from = None;
        let mut i = 0;
        while i + 2 < members.len() {
            let key = parser.text(members[i]);
            if key.starts_with('@') {
                from.get_or_insert(members[i]);
            }
            if key.starts_with('@') && parser.text(members[i + 1]) == "(" {
                let open = members[i + 1];
                let (first, last) = (&parser.tokens[open].range, &parser.tokens[parser.close(open)].range);
                let inside = source[first.end..last.start].trim();
                match key {
                    "@group" => group = Some(unquote(inside).into()),
                    "@when" => when = Some(inside.into()),
                    _ => {}
                }
                i += 2;
                continue;
            }
            let kind = parser.text(members[i + 2]).split(['<', '?']).next().unwrap_or_default();
            if parser.text(members[i + 1]) != ":"
                || !key.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                i += 1;
                continue;
            }
            let default = match kind {
                "bool" => "false",
                "vec2" => "(0, 0)",
                "vec3" => "(0, 0, 0)",
                "vec4" => "(0, 0, 0, 0)",
                "quat" => "(0, 0, 0, 1)",
                "rect" | "Rect" => "(0, 0, 32, 32)",
                "color" | "Color" => "0xffffff",
                "int" | "i64" | "u8" | "byte" | "float" | "f32" | "f64" | "number" => "0",
                "angle" => "0deg",
                "duration" => "0s",
                "frames" => "0fr",
                "length" => "0px",
                "list" => "[]",
                "text" | "asset" => "\"\"",
                _ => "",
            };
            let mut end = i + 3;
            let mut ends = None;
            if members.get(end).is_some_and(|&token| parser.text(token) == "in") {
                let goes_on = |&&token: &&usize| !matches!(parser.text(token), "=" | "," | ";");
                let count = members[end + 1..].iter().take_while(goes_on).count();
                if count > 0 {
                    let (first, last) = (members[end + 1], members[end + count]);
                    let range = &source[parser.tokens[first].range.start..parser.tokens[parser.close(last)].range.end];
                    ends = range.split_once(" to ").map(|(first, last)| [first, last].map(|end| end.trim().to_owned()));
                }
                end += 1 + count;
            }
            let has_default = members.get(end).is_some_and(|&token| parser.text(token) == "=") && end + 1 < members.len();
            let raw = if has_default {
                let a = members[end + 1];
                end += 2;
                while end < members.len() {
                    let next = members[end];
                    let prev = parser.close(members[end - 1]);
                    if matches!(parser.text(next), "," | ";")
                        || members.get(end + 1).is_some_and(|&n| parser.text(n) == ":")
                        || source[parser.tokens[prev].range.end..parser.tokens[next].range.start]
                            .contains('\n')
                    {
                        break;
                    }
                    end += 1;
                }
                &source[parser.tokens[a].range.start
                    ..parser.tokens[parser.close(members[end - 1])].range.end]
            } else {
                default
            };
            fields.push(SchemaField {
                name: key.to_owned(),
                of: kind.to_owned(),
                value: as_document(raw).to_owned(),
                is_as_written: as_document(raw) == raw,
                ends,
                is_given,
                is_needed: is_given && !is_component && !has_default,
                note: note_above(source, parser.tokens[from.take().unwrap_or(members[i])].range.start),
                group: group.clone(),
                when: when.take(),
            });
            i = end;
        }
        let header = |i: &usize| !matches!(parser.text(*i), "" | ";" | "component" | "behaviour" | "behavior");
        let body = if parser.text(at + 2) == "{" {
            Some(at + 2)
        } else {
            (behind..parser.tokens.len()).take_while(header).find(|&i| parser.text(i) == "{")
        };
        let expects = body.filter(|_| !is_component).map_or_else(Vec::new, |body| expected(&parser, body));
        components.push(Script { name: name.to_owned(), target, fields, expects });
    }
    components
}

/// The enums that a script declares, with their cases in order.
pub(super) fn script_enums(source: &str) -> Vec<(String, Vec<String>)> {
    let Ok(parser) = Parser::new(source) else {
        return Vec::new();
    };
    let declared = |at: &usize| parser.text(*at) == "enum" && parser.text(at + 2) == "{";
    let cases = |open: usize| {
        let members = parser.members(open);
        let begins = |at: usize| at == 0 || parser.text(members[at - 1]) == ",";
        (0..members.len()).filter(|&at| begins(at)).map(|at| parser.text(members[at]).to_owned()).collect()
    };
    (0..parser.tokens.len()).filter(declared).map(|at| (parser.text(at + 1).to_owned(), cases(at + 2))).collect()
}

/// Every test that changes a document also proves that the change is written as `hidl fmt` has it.
#[cfg(test)]
fn assert_still_formatted(before: &str, after: &str) {
    let formatted = |text: &str| {
        let parsed = hidl_syntax::parse(text, hidl_syntax::ParseOptions { retain_trivia: true });
        parsed.errors.is_empty().then(|| hidl_syntax::format(&parsed.ast))
    };
    if formatted(before).as_deref() == Some(before) {
        assert_eq!(formatted(after).as_deref(), Some(after), "it was written in another way than the formatter does");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_changed_growth_file_blocks_every_step_of_an_undo_or_redo_request() {
        use crate::engine::growth_paint::{GrownStroke, disk_stamp, empty};

        for redo in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("wall.growth");
            let paint = empty(0.125);
            std::fs::write(&file, paint.bytes()).unwrap();
            let source = r#"scene 3d
entity Wall { Growth3D moss { painted: "wall.growth#moss" } }
"#;
            let mut document = Document::parse(folder.path().join("Wall.scene.hor"), source.into()).unwrap();
            document.works_for(Some(61));
            let text = |document: &mut Document| {
                let before = document.source.clone();
                document.preview_field(0, None, "position", "(1, 0, 0)".into()).unwrap();
                document.finish_edit(before);
            };
            let paint_step = |document: &mut Document| {
                let name = "wall.growth";
                let epoch = document.growth.change(name, file.clone(), paint.clone(), next_revision(), disk_stamp(&file));
                let stroke = GrownStroke { path: name.into(), kind: "moss".into(), epoch, patch: Default::default() };
                document.finish_stroke(document.source.clone(), Stroke::Grown(stroke.into()));
            };
            if redo {
                text(&mut document);
                paint_step(&mut document);
                document.move_history(false).unwrap();
            } else {
                paint_step(&mut document);
                text(&mut document);
            }

            std::fs::write(&file, b"paint from another program").unwrap();
            let before = (document.source.clone(), document.undo.len(), document.redo.len());
            let problem = document.move_history(redo).unwrap_err();
            assert!(problem.contains("wall.growth"));
            assert_eq!((document.source.clone(), document.undo.len(), document.redo.len()), before);
        }
    }

    #[test]
    fn a_document_follows_its_file_unless_it_was_edited() {
        let text = |x: u32| format!("scene 3d\nentity A {{\n    position: ({x}, 0, 0),\n}}\n");
        let mut document = Document::parse("A.scene.hor".into(), text(1)).unwrap();
        assert_eq!(document.follow_file(text(1)), Ok(false));
        assert!(document.follow_file("scene 3d\nentity A {".into()).is_err(), "it is only half written");
        assert_eq!((&*document.source, document.dirty()), (&*text(1), false));
        assert_eq!(document.follow_file(text(2)), Ok(true));
        assert_eq!((&*document.source, document.dirty()), (&*text(2), false));
        document.undo();
        assert_eq!((&*document.source, document.dirty()), (&*text(1), true));
        assert!(document.follow_file(text(3)).is_err(), "the own change would be lost");
        assert_eq!(document.follow_file(text(1)), Ok(false));
        assert!(!document.dirty(), "the other program wrote the same");
    }

    use super::*;

    fn doc(source: &str) -> Document {
        Document::parse("test.scene.hor".into(), source.into()).unwrap()
    }

    /// What `prefabs.thing` gives, which has its zone from a prefab of its own.
    fn thing() -> Rc<Parts> {
        let load = |base: &str| {
            let source = match base {
                "prefabs.thing" => "prefab 2d\n\nentity Thing: prefabs.base {\n    Sprite2D look {},\n    entity Arm {\n        Sprite2D hand {},\n    },\n}\n",
                "prefabs.base" => "prefab 2d\n\nentity Base {\n    Collider2D zone {},\n}\n",
                "prefabs.loop" => "prefab 2d\n\nentity Loop: prefabs.loop {}\n",
                _ => return Err(format!("Prefab not found: '{base}'")),
            };
            Ok(Rc::new(Document::parse(format!("{base}.prefab.hor").into(), source.into())?))
        };
        assert!(Parts::of("prefabs.loop", &mut |base| load(base)).is_err(), "it has no end");
        Rc::new(Parts::of("prefabs.thing", &mut |base| load(base)).unwrap())
    }

    #[test]
    fn a_reverted_copy_keeps_its_place_and_what_only_it_has() {
        let (thing, last) = (thing(), "entity Last {\n    position: (0, 0),\n}\n");
        let source = format!(
            "scene 2d

entity One: prefabs.thing {{
    // Beside the door.
    position: (5, 5),
    rotation: 10deg,
    layer: actors,
    zone.radius: 9,
    Arm.hand.tint: 0x00ff00,
    wall.friction: 1,
    remove zone,
    Sprite2D look {{
        tint: 0x333333,
    }},
    Collider2D wall {{
        radius: 2,
    }},
    entity Arm {{
        position: (3, 0),
        Sprite2D hand {{
            tint: 0x444444,
        }},
    }},
    entity Hat {{
        position: (0, 9),
    }},
}}

entity Two: prefabs.thing {{
    entity Arm {{
        position: (3, 0),
        entity Ring {{
            position: (1, 1),
        }},
    }},
    zone.radius: 3,
}}

entity Three: prefabs.thing {{
    zone.radius: 3,
}}

{last}"
        );
        let mut document = doc(&source);
        let at = |document: &Document, name: &str| document.entities.iter().position(|node| node.name == name).unwrap();
        let names = ["Last", "One", "Two", "Three"];
        let chosen = names.map(|name| at(&document, name));
        let copies: Vec<_> = chosen[1..].iter().map(|id| (*id, Rc::clone(&thing))).collect();
        let now = document.revert_copies(&copies, &chosen).unwrap();
        let wanted = format!(
            "scene 2d

entity One: prefabs.thing {{
    // Beside the door.
    position: (5, 5),
    wall.friction: 1,
    Collider2D wall {{
        radius: 2,
    }},
    entity Hat {{
        position: (0, 9),
    }},
}}

entity Two: prefabs.thing {{
    entity Arm {{
        entity Ring {{
            position: (1, 1),
        }},
    }},
}}

entity Three: prefabs.thing {{}}

{last}"
        );
        assert_eq!(document.source, wanted);
        assert_eq!(now, names.map(|name| at(&document, name)), "the same ones stay chosen");
        document.undo();
        assert_eq!(document.source, source, "it is one step");
    }

    #[test]
    fn a_copy_stands_as_its_prefab_says_until_it_says_so_itself() {
        let root = std::env::temp_dir().join(format!("hex-poses-{}", std::process::id()));
        fs::create_dir_all(root.join("prefabs")).unwrap();
        let prefab = |turn: u32| {
            let text = format!("prefab 2d\n\nentity Sign {{\n    rotation: {turn}deg,\n    scale: (2, 3),\n    entity Arm {{\n        position: (7, 8),\n    }},\n}}\n");
            fs::write(root.join("prefabs/sign.prefab.hor"), text).unwrap();
        };
        prefab(10);
        fs::write(root.join("prefabs/tall.prefab.hor"), "prefab 2d\n\nentity Tall: prefabs.sign {\n    scale: (2, 9),\n}\n").unwrap();
        let source = "scene 2d\n\nentity A: prefabs.sign {\n    position: (1, 2),\n    entity Arm {\n        rotation: 5deg,\n    },\n}\n\nentity B: prefabs.tall {\n    position: (3, 4),\n    rotation: 20deg,\n}\n\nentity Arm {}\n";
        let mut document = Document::parse(root.join("Main.scene.hor"), source.into()).unwrap();
        let shown = |document: &Document, id: usize| {
            let place = document.entities[id].transform(&document.source);
            (place.position, place.rotation, place.scale)
        };
        assert_eq!(shown(&document, 0), (Vec2::new(1.0, 2.0), 10.0, Vec2::new(2.0, 3.0)));
        assert_eq!(shown(&document, 1), (Vec2::new(7.0, 8.0), 5.0, Vec2::ONE));
        assert_eq!(shown(&document, 2), (Vec2::new(3.0, 4.0), 20.0, Vec2::new(2.0, 9.0)));
        assert_eq!(shown(&document, 3), (Vec2::ZERO, 0.0, Vec2::ONE), "it only has the same name");

        // Moving it writes nothing that the prefab says.
        let place = document.entities[0].transform(&document.source);
        document.transform(0, Transform { position: Vec2::new(5.0, 6.0), ..place }, true).unwrap();
        assert_eq!(document.source, source.replace("(1, 2)", "(5, 6)"));

        // Another program changes the prefab.
        assert!(!document.follow_prefabs());
        let before = document.revision();
        std::thread::sleep(Duration::from_millis(600));
        prefab(45);
        assert!(document.follow_prefabs() && document.revision() != before);
        assert_eq!((shown(&document, 0).1, shown(&document, 2).1), (45.0, 20.0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_child_in_the_place_of_a_removed_one_has_a_place_of_its_own() {
        let root = std::env::temp_dir().join(format!("hex-instead-{}", std::process::id()));
        fs::create_dir_all(root.join("prefabs")).unwrap();
        for (kind, at) in [("2d", "(5, 0)"), ("3d", "(5, 0, 0)")] {
            let lamp = format!("prefab {kind}\n\nentity Lamp {{\n    entity Arm {{\n        position: {at},\n    }},\n}}\n");
            fs::write(root.join(format!("prefabs/lamp{kind}.prefab.hor")), lamp).unwrap();
            let place = |first: &str| {
                let text = format!("scene {kind}\n\nentity A: prefabs.lamp{kind} {{\n{first}    entity Arm {{}},\n}}\n");
                let document = Document::parse(root.join(format!("Main{kind}.scene.hor")), text).unwrap();
                let arm = &document.entities[1];
                (arm.transform(&document.source).position.x, arm.place(&document.source).position.x)
            };
            let there = if kind == "2d" { (5.0, 0.0) } else { (0.0, 5.0) };
            assert_eq!(place(""), there, "{kind}");
            assert_eq!(place("    remove Arm,\n"), (0.0, 0.0), "{kind}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_part_of_a_child_is_taken_away_in_the_child() {
        let read = |inside: &str| Document::parse("Main.scene.hor".into(), format!("scene 2d\n\nentity A: prefabs.thing {{\n{inside}}}\n"));
        let why = read("    remove look,\n    remove Arm.hand,\n").err().unwrap();
        assert_eq!(why, "line 5: Use 'entity Arm { remove hand, }' instead of 'remove Arm.hand'");
        let why = read("    remove Arm.Ring.gold,\n").err().unwrap();
        assert_eq!(why, "line 4: Use 'entity Arm { entity Ring { remove gold, }, }' instead of 'remove Arm.Ring.gold'");
        let written = read("    remove look,\n    entity Arm {\n        remove hand,\n    },\n").unwrap();
        assert!(written.entities[0].removed_names().eq(["look"]) && written.entities[1].removed_names().eq(["hand"]));
    }

    #[test]
    fn a_reverted_copy_keeps_what_it_has_in_the_place_of_a_component() {
        let reverted = |inside: &str| {
            let mut document = doc(&format!("scene 2d\n\nentity A: prefabs.thing {{\n    position: (1, 2),\n{inside}}}\n"));
            document.revert_copies(&[(0, thing())], &[0]).unwrap();
            document.source.split_once("(1, 2),\n").unwrap().1.strip_suffix("}\n").unwrap().to_owned()
        };
        // Without the first line the game would find two components of one name.
        let replaced = "    remove zone,\n    Hitbox2D zone {\n        damage: 2,\n    },\n    zone.damage: 3,\n";
        assert_eq!(reverted(replaced), replaced);
        assert_eq!(reverted("    remove zone,\n"), "");

        // The same in the arm.
        let hand = "    entity Arm {\n        remove hand,\n        Hitbox2D hand {},\n    },\n    Arm.hand.damage: 3,\n";
        assert_eq!(reverted(hand), hand);
        let arm = "    remove Arm,\n    entity Arm {\n        Hitbox2D hand {},\n    },\n    Arm.position: (5, 6),\n";
        assert_eq!(reverted(arm), arm);
        assert_eq!(reverted("    entity Arm {\n        remove hand,\n    },\n"), "");

        // The prefab has a ring in the arm as well, and the value is for the one of the copy.
        let source = "prefab 2d\n\nentity Post {\n    entity Arm {\n        entity Ring {},\n    },\n}\n";
        let post = Rc::new(Document::parse("post.prefab.hor".into(), source.into()).unwrap());
        let post = Rc::new(Parts::of("prefabs.post", &mut |_| Ok(Rc::clone(&post))).unwrap());
        let ring = "    entity Arm {\n        remove Ring,\n        entity Ring {},\n    },\n    Arm.Ring.position: (3, 4),\n";
        let mut document = doc(&format!("scene 2d\n\nentity A: prefabs.post {{\n{ring}}}\n"));
        let before = document.source.clone();
        document.revert_copies(&[(0, post)], &[0]).unwrap();
        assert_eq!(document.source, before);

        // A value for what is in the arm of the prefab, and one for what only the arm of this copy has.
        let ring = "    entity Arm {\n        entity Ring {},\n    },\n    Arm.Ring.position: (3, 4),\n";
        assert_eq!(reverted(&format!("{ring}    Arm.position: (5, 6),\n    Arm.hand.tint: 0x00ff00,\n")), ring);
    }

    #[test]
    fn a_copy_gets_no_more_than_it_needs_below_another() {
        let root = std::env::temp_dir().join(format!("hex-below-{}", std::process::id()));
        fs::create_dir_all(root.join("prefabs")).unwrap();
        let below = |solid: bool, prefab: &str, parent: &str| {
            let kind = if solid { "3d" } else { "2d" };
            // Each with a name of its own, since what a prefab says is kept for a moment.
            let text = format!("prefab {kind}\n\nentity Sign {{\n{prefab}}}\n");
            fs::write(root.join(format!("prefabs/sign{kind}.prefab.hor")), text).unwrap();
            let source = format!("scene {kind}\n\nentity Wall {{\n{parent}}}\n\nentity Copy: prefabs.sign{kind} {{\n    layer: walls,\n}}\n");
            let mut document = Document::parse(root.join("Main.scene.hor"), source).unwrap();
            let now = document.reparent(1, Some(0), None, false).unwrap();
            (document.text_of(now).to_owned(), document, now)
        };
        // What the prefab says of turn and scale isn't written into the copy.
        let (text, document, now) = below(false, "    rotation: 10deg,\n    scale: (2, 3),\n", "    position: (5, 0),\n");
        assert!(text.contains("position: (-5, 0)") && !text.contains("rotation") && !text.contains("scale"), "{text}");
        assert_eq!(document.entities[now].transform(&document.source).scale, Vec2::new(2.0, 3.0));

        // What differs from it is, also when it is what an entity without a prefab has by itself.
        let (text, document, now) = below(true, "    position: (4, 0, 0),\n    scale: (2, 2, 2),\n", "    position: (4, 0, 0),\n    scale: (2, 2, 2),\n");
        let place = document.entities[now].place(&document.source);
        assert!(text.contains("position:") && text.contains("scale:"), "{text}");
        assert!(place.position.length() < 1e-4 && (place.scale - Vec3::ONE).length() < 1e-4, "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_on_one_line_is_reverted_as_well() {
        let thing = thing();
        let reverted = |inside: &str| {
            let mut document = doc(&format!("scene 2d\n\nentity A: prefabs.thing {{{inside}}}\n"));
            document.revert_copies(&[(0, Rc::clone(&thing))], &[0]).unwrap();
            document.source.split_once('{').unwrap().1.trim_end().trim_end_matches('}').to_owned()
        };
        assert_eq!(reverted(" zone.radius: 3 "), "");
        assert_eq!(reverted(" position: (1, 2), zone.radius: 3 "), " position: (1, 2) ");
        assert_eq!(reverted(" tags: [hero, night], position: (1, 2), zone.radius: 3, layer: actors "), " position: (1, 2) ");
        assert_eq!(reverted(" tags: [hero, night], layer: actors, position: (1, 2) "), " position: (1, 2) ");
        assert_eq!(reverted(" position: (1, 2), Sprite2D look { tint: 0xffffff }, wall.x: 1 "), " position: (1, 2) ");
        assert_eq!(reverted(" position: (1, 2) "), " position: (1, 2) ");
    }

    #[test]
    fn a_line_knows_its_entity_and_an_entity_its_line() {
        let document = doc(
            "scene 2d\n\nentity One {\n    position: (0, 0),\n    entity Inside {\n        position: (1, 1),\n    },\n}\n\nentity Two { position: (2, 2) }\nentity Three {\n}",
        );
        let named = |line| {
            let id = document.entity_at_line(line)?;
            Some(document.entities[id].name.as_str())
        };
        let found: Vec<_> = (0..14).map(named).collect();
        assert_eq!(
            found,
            [
                None,
                None,
                Some("One"),
                Some("One"),
                Some("Inside"),
                Some("Inside"),
                Some("Inside"),
                Some("One"),
                None,
                Some("Two"),
                Some("Three"),
                Some("Three"),
                None,
                None,
            ]
        );
        let one_by_one: Vec<_> = (0..document.entities.len())
            .map(|id| document.line_of(id))
            .collect();
        assert_eq!(document.entity_lines(), one_by_one);
        assert_eq!(one_by_one, [2, 4, 9, 10]);
    }

    #[test]
    fn a_behaviours_parameters_are_its_fields() {
        let source = "behaviour Hero(\n    walk_speed: f32 in 80 to 260 = 145,\n    jump_velocity: f32 = 375,\n) for prefabs.player {\n    var facing: f32 = 1.0;\n}\n";
        let found = script_components(source);
        let fields: Vec<_> = found[0]
            .fields
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str(), found[0].range_of(&field.name, &|_| None)))
            .collect();
        assert_eq!((&*found[0].name, found[0].target.as_deref()), ("Hero", Some("prefabs.player")));
        assert_eq!(
            fields,
            [
                ("walk_speed", "145", Some((80.0, 260.0))),
                ("jump_velocity", "375", None),
            ]
        );
    }

    #[test]
    fn a_component_on_the_line_of_a_field_is_not_part_of_its_value() {
        // The comma behind the second place is missing, as while somebody types.
        let input = "scene 3d\nentity Lamp { position: (0, 3, 0), OmniLight3D light { range: 6 } }\nentity Cup { position: (1, 0, 0) Collider3D shape { } }\n";
        let mut document = Document::parse("Test.scene.hor".into(), input.into()).unwrap();
        assert_eq!(document.entities[0].place(&document.source).position, Vec3::new(0.0, 3.0, 0.0));
        assert_eq!(document.entities[1].place(&document.source).position, Vec3::X);
        // Moving it used to write over its light.
        document.write_field(0, None, "position", "(0, 4, 0)".into()).unwrap();
        assert_eq!(document.source, input.replace("(0, 3, 0)", "(0, 4, 0)"));
    }

    #[test]
    fn a_change_leaves_comments_and_unknown_fields_alone() {
        let input = "// header\nscene 2d\n\nentity Root {\n    // place\n    position: (10, 4),\n    Sprite2D look { texture: \"hero.png\" },\n}\n";
        let mut document = doc(input);
        let mut t = document.entities[0].transform(&document.source);
        t.position.x = 12.0;
        document.transform(0, t, true).unwrap();
        assert_eq!(document.source, input.replace("(10, 4)", "(12, 4)"));
        document.undo();
        assert_eq!(document.source, input);
        document.redo();
        assert_eq!(document.entities[0].transform(&document.source).position.x, 12.0);
        let prefab = doc("prefab 2d\nentity Player: prefabs.base {\n    position: (1, 2),\n}\n");
        assert_eq!((prefab.format, prefab.is_3d()), (Format::Prefab, false));
        assert_eq!(prefab.entities[0].base.as_deref(), Some("prefabs.base"));
    }

    #[test]
    fn a_model_gets_a_material_for_each_of_its_slots() {
        let mut document = doc("scene 3d\nentity House {\n    Mesh3D mesh {},\n}\n");
        for kind in ["Material3D", "Mesh3D", "Material3D"] {
            document.add_component(0, kind).unwrap();
        }
        let names: Vec<_> = document.entities[0].components.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["mesh", "material3D", "material3D2"]);
    }

    #[test]
    fn what_the_engine_refuses_is_refused_here() {
        let refused = [
            "",
            "entity A {}",
            "scene\nentity A {}",
            "prefab\nentity A {}",
            "prefab Player\nentity A {}",
            "scene 2d {\n    entity A {}\n}",
            "let scene = { entities: [] };",
        ];
        for source in refused {
            assert!(Document::parse("A.scene.hor".into(), source.into()).is_err(), "{source}");
        }
        let old = doc("scene 2d\nentity A {\n    Sprite2D { },\n}\n");
        assert!(old.entities[0].components.is_empty(), "a component has a name of its own");
    }

    #[test]
    fn a_number_can_have_a_unit() {
        assert_eq!(measure("90deg"), Some((90.0, "deg")));
        assert_eq!(measure(" -0.5 "), Some((-0.5, "")));
        assert_eq!((measure("90dog"), measure("deg"), measure("a90")), (None, None, None));
        // The game refuses a number alone, so the editor doesn't show it as if it was fine.
        assert_eq!((angle("90deg"), angle("90")), (Some(90.0), None));
    }

    #[test]
    fn a_pose_in_2d_is_in_degrees_and_has_a_named_origin() {
        let mut document = doc("scene 2d\nentity A {\n    position: (1, 2),\n    rotation: 90deg,\n    origin: bottom_left,\n}\n");
        let mut pose = document.entities[0].transform(&document.source);
        assert_eq!((pose.rotation, pose.pivot), (90.0, Vec2::ZERO));
        let right = pose.affine().transform_vector2(Vec2::X);
        assert!(right.distance(Vec2::Y) < 1e-6, "{right}");
        pose.rotation = 45.0;
        pose.pivot = Vec2::new(0.6, 0.9);
        document.transform(0, pose, true).unwrap();
        assert_eq!(
            document.source,
            "scene 2d\nentity A {\n    position: (1, 2),\n    rotation: 45deg,\n    origin: top,\n}\n"
        );
    }

    #[test]
    fn new_things_are_written_as_the_formatter_has_them() {
        let mut document = doc("scene 3d\n");
        document.create_3d(None, "Lamp", Some(("OmniLight3D", "color: 0xffb46b\nrange: 4")), Vec3::Y, None).unwrap();
        document.create_3d(Some(0), "Shade", None, Vec3::ZERO, Some(("prefab", "prefabs/shade.prefab.hor"))).unwrap();
        document.create_3d(None, "My Crate", None, Vec3::X, Some(("prefab", "props/crate.prefab.hor"))).unwrap();
        document.add_component(0, "Mover").unwrap();
        let fields: Vec<_> = document.entities[0].fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(fields, ["position"], "a child with a prefab is no field");
        document.write_field(0, None, "layer", "ground".into()).unwrap();
        document.write_field(0, Some(1), "speed", "2".into()).unwrap();
        let wanted = r#"scene 3d

entity Lamp {
    position: (0, 1, 0),
    layer: ground,
    OmniLight3D omniLight3D {
        color: 0xffb46b,
        range: 4,
    },
    entity Shade: prefabs.shade {
        position: (0, 0, 0),
    },
    Mover mover {
        speed: 2,
    },
}

entity "My Crate": "props/crate.prefab.hor" {
    position: (1, 0, 0),
}
"#;
        assert_eq!(document.source, wanted);
        for _ in 0..6 {
            document.undo();
        }
        assert_eq!(document.source, "scene 3d\n");
    }

    #[test]
    fn every_entry_has_its_comma_wherever_something_is_added() {
        // The text, and what it is with the field `tags: [a]` and the component `Mover mover` added.
        let cases = [
            (
                "entity A { position: (0, 0) }",
                "entity A {\n    position: (0, 0),\n    tags: [a],\n    Mover mover {},\n}",
            ),
            (
                "entity A { position: (0, 0), }",
                "entity A {\n    position: (0, 0),\n    tags: [a],\n    Mover mover {},\n}",
            ),
            ("entity A {}", "entity A {\n    tags: [a],\n    Mover mover {},\n}"),
            ("entity A {\n}", "entity A {\n    tags: [a],\n    Mover mover {},\n}"),
            (
                "entity A {\n    position: (0, 0) // here\n}",
                "entity A {\n    position: (0, 0), // here\n    tags: [a],\n    Mover mover {},\n}",
            ),
            (
                "entity A {\n    Sprite2D look {}\n    // more\n}",
                "entity A {\n    tags: [a],\n    Sprite2D look {},\n    // more\n    Mover mover {},\n}",
            ),
            (
                "entity A {\n    position: (0, 0),\n    size: (1, 1) }",
                "entity A {\n    position: (0, 0),\n    size: (1, 1),\n    tags: [a],\n    Mover mover {},\n}",
            ),
        ];
        for (source, wanted) in cases {
            let mut document = doc(&format!("scene 2d\n{source}\n"));
            document.write_field(0, None, "tags", "[a]".into()).unwrap();
            document.add_component(0, "Mover").unwrap();
            assert_eq!(document.source, format!("scene 2d\n{wanted}\n"), "from {source}");
        }
        let mut document = doc("scene 2d\nentity A { position: (0, 0), Mover mover { speed: 1 } }\n");
        document.add_component_with_fields(0, "Sprite2D", &[("asset", "\"a.png\"")]).unwrap();
        assert_eq!(
            document.source,
            "scene 2d\nentity A {\n    position: (0, 0),\n    Mover mover { speed: 1 },\n    Sprite2D sprite2D {\n        asset: \"a.png\",\n    },\n}\n"
        );
    }

    const ROOM: &str = "\
scene 3d

entity Room {
    position: (1, 0, 0),
    entity Lamp {
        position: (0, 2, 0),
        OmniLight3D light { range: 6 },
    },
    entity Table {
        position: (0, 0, 1),
    },
}

entity Yard {
    position: (0, 0, 0),
}
";

    #[test]
    fn what_goes_takes_its_comma_and_its_lines_with_it() {
        let mut document = doc(ROOM);
        document.delete(2).unwrap();
        assert_eq!(document.source, ROOM.replace("    entity Table {\n        position: (0, 0, 1),\n    },\n", ""));
        document.undo();
        document.remove_component(1, 0).unwrap();
        assert_eq!(document.source, ROOM.replace("        OmniLight3D light { range: 6 },\n", ""));
        document.undo();
        document.delete_all(&[0, 1, 2]).unwrap();
        assert_eq!(document.source, "scene 3d\n\nentity Yard {\n    position: (0, 0, 0),\n}\n");
        document.undo();
        document.delete_all(&[1, 2, 3]).unwrap();
        assert_eq!(document.source, "scene 3d\n\nentity Room {\n    position: (1, 0, 0),\n}\n");
        let mut line = doc("scene 2d\nentity A { position: (0, 0), Sprite2D look { }, Mover mover { } }\n");
        line.remove_component(0, 1).unwrap();
        assert_eq!(line.source, "scene 2d\nentity A { position: (0, 0), Sprite2D look { } }\n");
        line.undo();
        line.remove_component(0, 0).unwrap();
        assert_eq!(line.source, "scene 2d\nentity A { position: (0, 0), Mover mover { } }\n");
    }

    #[test]
    fn what_moves_is_indented_as_its_new_place_is() {
        let mut document = doc(ROOM);
        document.reparent(1, None, Some(0), true).unwrap();
        let lamp = "entity Lamp {\n    position: (0, 2, 0),\n    OmniLight3D light { range: 6 },\n}\n\n";
        let without = ROOM.replace("    entity Lamp {\n        position: (0, 2, 0),\n        OmniLight3D light { range: 6 },\n    },\n", "");
        assert_eq!(document.source, without.replace("entity Room", &format!("{lamp}entity Room")));
        document.undo();
        assert_eq!(document.source, ROOM);
        document.reparent(3, Some(0), Some(2), true).unwrap();
        let names: Vec<_> = document.entities.iter().map(|node| (node.name.as_str(), node.parent)).collect();
        assert_eq!(names, [("Room", None), ("Lamp", Some(0)), ("Yard", Some(0)), ("Table", Some(0))]);
        assert!(document.source.contains("    },\n    entity Yard {\n        position: (0, 0, 0),\n    },\n    entity Table {"));
        document.undo();
        assert_eq!(document.source, ROOM, "it is one step");
        document.copy_all(&[1]).unwrap();
        assert!(document.source.contains("    entity Lamp2 {\n        position: (0, 2, 0),\n"), "{}", document.source);
        let source = document.prefab_source(1);
        assert_eq!(source, "prefab 3d\nentity Lamp {\n    position: (0, 2, 0),\n    OmniLight3D light { range: 6 },\n}\n");
    }

    #[test]
    fn what_moves_to_one_with_the_same_name_gets_another() {
        let mut document = doc("scene 2d\n\nentity Lamp {}\n\nentity Room {\n    entity Lamp {},\n}\n");
        document.reparent(0, Some(1), None, true).unwrap();
        assert_eq!(document.source, "scene 2d\n\nentity Room {\n    entity Lamp {},\n    entity Lamp2 {},\n}\n");
    }

    #[test]
    fn reparent_preserves_world_position_and_undo() {
        let mut document = doc(
            "scene 2d\nentity Child { position: (7, 5) }\nentity Parent { position: (3, 2), rotation: 30deg, scale: (2, 2) }\n",
        );
        document.reparent(0, Some(1), None, false).unwrap();
        assert_eq!(document.entities[1].parent, Some(0));
        assert!(document.world(1).translation.distance(Vec2::new(7.0, 5.0)) < 0.001);
        document.undo();
        assert_eq!(document.entities[0].parent, None);
    }

    #[test]
    fn a_prefab_keeps_one_entity_at_the_top() {
        let source = "prefab 3d\nentity Post {\n    position: (0, 2, 0),\n    entity Arm {\n        position: (1, 0, 0),\n        entity Ring {\n            position: (0, 1, 0),\n        },\n    },\n}\n";
        let roots = |document: &Document| document.entities.iter().filter(|node| node.parent.is_none()).count();
        let named = |document: &Document, name: &str| document.entities.iter().position(|node| node.name == name).expect(name);
        let mut document = doc(source);
        document.create_3d(None, "Lamp", Some(("OmniLight3D", "")), Vec3::new(3.0, 2.0, 0.0), None).unwrap();
        document.create_group("Room", Vec3::ZERO, vec!["entity Floor {}".into()]).unwrap();
        document.create_turned("Plate", ("PrototypeBlock3D", ""), Vec3::ZERO, Vec3::X).unwrap();
        for (name, place) in [("Lamp", Vec3::new(3.0, 2.0, 0.0)), ("Room", Vec3::ZERO), ("Plate", Vec3::ZERO)] {
            assert_eq!(document.world3(named(&document, name)).translation, place.into(), "{name} is where it was put");
        }
        assert_eq!(roots(&document), 1, "{}", document.source);

        let mut document = doc(source);
        let (arm, ring) = (named(&document, "Arm"), named(&document, "Ring"));
        for id in [document.reparent(ring, None, None, false).unwrap(), document.reparent(ring, None, Some(0), false).unwrap()] {
            assert_eq!(document.entities[id].parent, Some(0));
        }
        document.undo();
        document.undo();
        assert_eq!(document.source, source);
        // One of the two is in the other, so only the outer one goes into the group.
        document.group(&[arm, ring], Vec3::ZERO).unwrap();
        assert_eq!(roots(&document), 1, "{}", document.source);
        document.undo();
        let group = document.group(&[0], Vec3::ZERO).unwrap();
        assert_eq!(document.entities[group].parent, None, "the group is the root now");
        assert_eq!(roots(&document), 1, "{}", document.source);
        let grouped = document.source.clone();
        assert!(document.ungroup(&[0]).is_err() && document.copy_all(&[0]).is_err() && document.delete_all(&[0]).is_err());
        assert_eq!(document.source, grouped);

        // A scene has as many as one likes.
        let mut scene = doc(&source.replace("prefab", "scene"));
        scene.create_3d(None, "Lamp", None, Vec3::ZERO, None).unwrap();
        scene.copy_all(&[0]).unwrap();
        assert_eq!(roots(&scene), 3);
        let mut flat = doc("prefab 2d\nentity Post {\n    position: (10, 0),\n}\n");
        flat.create(None, "Lamp", None, Vec2::new(4.0, 5.0), None).unwrap();
        assert_eq!((flat.entities[1].parent, flat.world(1).translation), (Some(0), Vec2::new(4.0, 5.0)));
    }

    #[test]
    fn a_place_in_3d_is_written_as_little_as_it_changed_and_undone() {
        let input = "scene 3d\n\n// the hall\nentity Box {\n    position: (1, 2, 3), // here\n    PrototypeBlock3D block {},\n}\n";
        let mut document = doc(input);
        assert!(document.is_3d());
        let mut place = document.entities[0].place(&document.source);
        assert_eq!(place.position, Vec3::new(1.0, 2.0, 3.0));
        place.position.y = 2.5;
        document.set_place(0, place, true).unwrap();
        assert_eq!(document.source, input.replace("(1, 2, 3)", "(1, 2.5, 3)"));
        place.scale = Vec3::splat(2.0);
        document.set_place(0, place, true).unwrap();
        assert_eq!(document.entities[0].place(&document.source), place);
        document.undo();
        document.undo();
        assert_eq!(document.source, input);
    }

    #[test]
    fn a_small_scale_and_a_place_below_a_large_one_keep_their_digits() {
        let source = "scene 3d\nentity Large {\n  scale: (100, 100, 100),\n\n  entity Child {\n    position: (0.01, 0, 0)\n  }\n}\nentity Small {\n  scale: (0.01, 0.01, 0.01)\n}\nentity Beside {\n  position: (1.234, 0.5, 0)\n}\n";
        let mut document = doc(source);
        let at = |document: &Document, name: &str| document.entities.iter().position(|node| node.name == name).unwrap();
        let (child, small) = (at(&document, "Child"), at(&document, "Small"));
        let place = document.entities[child].place(&document.source);
        document.set_place(child, Place3 { position: Vec3::new(0.012345, 0.0, 1e-8), ..place }, true).unwrap();
        assert!(document.source.contains("position: (0.012345, 0, 0)"), "{}", document.source);
        let place = document.entities[small].place(&document.source);
        document.set_place(small, Place3 { scale: place.scale * 0.123, ..place }, true).unwrap();
        assert!(document.source.contains("scale: (0.00123, 0.00123, 0.00123)"), "{}", document.source);
        let (beside, large) = (at(&document, "Beside"), at(&document, "Large"));
        let was = document.world3(beside).translation;
        let now = document.reparent(beside, Some(large), None, false).unwrap();
        assert!(document.world3(now).translation.abs_diff_eq(was, 1e-4), "{}", document.source);
    }

    #[test]
    fn reparenting_in_3d_keeps_the_place_in_the_world() {
        let input = "scene 3d\nentity Child {\n    position: (7, 5, -2),\n    rotation: (10, 20, 30),\n}\nentity Parent {\n    position: (3, 2, 1),\n    rotation: (0, 90, 0),\n    scale: (2, 2, 2),\n}\n";
        let mut document = doc(input);
        let before = document.world3(0);
        document.reparent(0, Some(1), None, false).unwrap();
        let child = document.entities.iter().position(|node| node.name == "Child").unwrap();
        assert!(document.entities[child].parent.is_some());
        let after = document.world3(child);
        assert!(before.abs_diff_eq(after, 1e-3), "{before} became {after}");
        document.undo();
        assert_eq!(document.source, input);
    }

    #[test]
    fn a_group_holds_what_is_chosen_and_lets_it_go_where_it_was() {
        let input = "scene 3d\n\nentity Floor {\n    position: (0, 0, 0),\n}\n\nentity Chair {\n    position: (2, 0, 1),\n    rotation: (0, 30, 0),\n}\n\nentity Room {\n    position: (0, 0, 5),\n    rotation: (0, 90, 0),\n    entity Table {\n        position: (1, 0, 0),\n    },\n}\n";
        let mut document = doc(input);
        let at = |document: &Document, name: &str| document.entities.iter().position(|node| node.name == name).unwrap();
        let worlds = |document: &Document| ["Chair", "Table"].map(|name| document.world3(at(document, name)));
        let before = worlds(&document);
        let chosen = [at(&document, "Table"), at(&document, "Chair")];
        let group = document.group(&chosen, Vec3::new(1.0, 0.0, 3.0)).unwrap();
        assert_eq!(document.entities[group].name, "Group");
        assert!(document.is_group(group));
        assert!(["Chair", "Table"].iter().all(|name| document.entities[at(&document, name)].parent == Some(group)));
        for (before, after) in before.iter().zip(worlds(&document)) {
            assert!(before.abs_diff_eq(after, 1e-3), "{before} became {after}");
        }
        let grouped = document.source.clone();
        let free = document.ungroup(&[group]).unwrap();
        let names: Vec<_> = free.iter().map(|id| document.entities[*id].name.as_str()).collect();
        assert_eq!(names, ["Table", "Chair"]);
        assert!(document.entities.iter().all(|node| node.name != "Group"));
        for (before, after) in before.iter().zip(worlds(&document)) {
            assert!(before.abs_diff_eq(after, 1e-3), "{before} became {after}");
        }
        document.undo();
        assert_eq!(document.source, grouped);
        document.undo();
        assert_eq!(document.source, input, "each of them is one step");
    }

    #[test]
    fn a_group_never_takes_another_one_of_the_same_name() {
        let input = "scene 3d\n\nentity Lamp {\n    position: (1, 0, 0),\n}\n\nentity Lamp {\n    position: (2, 0, 0),\n}\n";
        let mut document = doc(input);
        assert!(document.group(&[1], Vec3::ZERO).unwrap_err().contains("Rename one of the entities"));
        assert_eq!(document.source, input);
        assert!(document.group(&[0], Vec3::ZERO).is_ok());
    }

    #[test]
    fn a_group_of_siblings_stays_below_their_parent() {
        let mut document = doc("scene 3d\n\nentity Room {\n    position: (0, 1, 0),\n    entity A {\n        position: (1, 0, 0),\n    },\n    entity B {\n        position: (3, 0, 0),\n    },\n}\n");
        let group = document.group(&[1, 2], Vec3::new(2.0, 1.0, 0.0)).unwrap();
        assert_eq!(document.entities[group].parent, Some(0));
        assert_eq!(document.entities[group].place(&document.source).position, Vec3::new(2.0, 0.0, 0.0));
    }

    #[test]
    fn a_surface_is_a_material_with_its_maps_and_another_one_takes_its_place() {
        let mut document = doc("scene 3d\n\nentity Wall {\n    position: (0, 0, 0),\n    PrototypeBlock3D block {},\n}\n");
        let mud = [("maps.base_color", quoted("mud.png")), ("maps.normal", quoted("mud_n.png"))];
        document.cover(0, &mud, true).unwrap();
        let of = |document: &Document, field: &str| {
            let material = document.entities[0].component("Material3D").unwrap();
            field_value(&material.fields, &document.source, &[field]).map(unquote)
        };
        assert_eq!(of(&document, "tile_size").as_deref(), Some("1"));
        assert_eq!(of(&document, "maps.normal").as_deref(), Some("mud_n.png"));
        document.cover(0, &[("maps.base_color", quoted("tiles.png"))], true).unwrap();
        assert_eq!(of(&document, "maps.base_color").as_deref(), Some("tiles.png"));
        assert_eq!(of(&document, "maps.normal").as_deref(), Some(""), "the bumps of the mud are gone");
        document.undo();
        assert_eq!(of(&document, "maps.normal").as_deref(), Some("mud_n.png"));

        let mut document = doc("scene 3d\n\nentity Wall {\n    position: (0, 0, 0),\n    Material3D material { model_maps: true },\n}\n");
        document.cover(0, &mud, false).unwrap();
        let material = document.entities[0].component("Material3D").unwrap();
        assert_eq!(field_value(&material.fields, &document.source, &["model_maps"]), Some("false"));
        assert!(field_value(&material.fields, &document.source, &["maps.normal"]).is_some());
    }

    /// The fields of the environment are in blocks inside its component, and here they have names such as `fog.density`.
    #[test]
    fn a_field_of_a_group_is_written_into_the_block_of_that() {
        let with = |inside: &str| {
            let source = format!("scene 3d\n\nentity Sky {{\n    position: (0, 0, 0),\n    Environment3D environment {inside},\n}}\n");
            Document::parse("Main.scene.hor".into(), source).unwrap()
        };
        let written = |inside: &str, values: &[(&str, &str)]| {
            let mut document = with(inside);
            let values = values.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect();
            document.write_fields(0, Some(0), values).unwrap();
            let again = Document::parse("Main.scene.hor".into(), document.source.clone()).unwrap();
            let names = |document: &Document| document.entities[0].components[0].fields.iter().map(|field| field.name.clone()).collect::<Vec<_>>();
            assert_eq!(names(&document), names(&again));
            let from = document.source.find("environment {").unwrap() + "environment ".len();
            document.source[from..].strip_suffix(",\n}\n").unwrap().replace("\n    ", "\n")
        };
        // A new group, one that is there on lines of its own, and a field that is in none.
        assert_eq!(written("{}", &[("fog.density", "0.4"), ("fog.height", "3")]), "{\n    fog: {\n        density: 0.4,\n        height: 3,\n    },\n}");
        let lines = "{\n        fog: {\n            density: 0.4, // thick\n        },\n        quality: balanced,\n    }";
        assert_eq!(
            written(lines, &[("fog.density", "0.1"), ("fog.height", "3"), ("wind.strength", "1"), ("lod_error", "2")]),
            "{\n    fog: {\n        density: 0.1, // thick\n        height: 3,\n    },\n    quality: balanced,\n    wind: {\n        strength: 1,\n    },\n    lod_error: 2,\n}"
        );
        // One on a line keeps that for a new value, and gets lines for a new field.
        let line = "{\n        fog: { density: 0.4 },\n    }";
        assert_eq!(written(line, &[("fog.density", "0.1")]), "{\n    fog: { density: 0.1 },\n}");
        let more = [("fog.density", "0.1"), ("fog.height", "3")];
        assert_eq!(written(line, &more), "{\n    fog: {\n        density: 0.1,\n        height: 3,\n    },\n}");
        assert_eq!(written("{ fog: { density: 0.4 }, quality: balanced }", &more), "{\n    fog: {\n        density: 0.1,\n        height: 3,\n    },\n    quality: balanced,\n}");

        // A group goes with its last field, and the component stays.
        let mut document = with("{\n        fog: { density: 0.4 },\n        sky: {\n            mode: color,\n            intensity: 2,\n        },\n    }");
        document.reset_field(0, Some(0), "fog.density").unwrap();
        document.reset_field(0, Some(0), "sky.mode").unwrap();
        assert!(document.source.contains("environment {\n        sky: {\n            intensity: 2,\n        },\n    },"), "{}", document.source);
        document.reset_field(0, Some(0), "sky.intensity").unwrap();
        assert_eq!(document.source, with("{}").source);
    }

    #[test]
    fn a_copy_names_the_group_of_what_it_changes_and_gives_it_to_the_prefab() {
        let prefab = "prefab 3d\n\nentity Sky {\n    position: (0, 0, 0),\n    Environment3D environment {\n        fog: { density: 0.4 },\n    },\n}\n";
        let mut prefab = Document::parse("sky.prefab.hor".into(), prefab.into()).unwrap();
        let scene = "scene 3d\n\nentity Sky: prefabs.sky {\n    position: (0, 0, 0),\n    environment.fog.density: 0.1,\n    environment.wind.strength: 0.5,\n}\n";
        let scene = Document::parse("Main.scene.hor".into(), scene.into()).unwrap();
        scene.apply_to_prefab(0, &mut prefab).unwrap();
        assert!(prefab.source.contains("fog: { density: 0.1 },"), "{}", prefab.source);
        assert!(prefab.source.contains("wind: {\n            strength: 0.5,\n        },"), "{}", prefab.source);
    }

    #[test]
    fn a_block_on_one_line_takes_new_values_and_new_fields_at_once() {
        let mut document = doc("scene 3d\n\nentity Lamp { position: (1, 0, 0), Light3D light { range: 4 } }\n");
        let before = document.source.clone();
        let values = [("rotation", "(0, 90deg, 0)"), ("position", "(2, 0, 0)")].map(|(key, value)| (key.to_owned(), value.to_owned()));
        document.write_fields(0, None, values.to_vec()).unwrap();
        assert_eq!(
            document.source,
            "scene 3d\n\nentity Lamp {\n    position: (2, 0, 0),\n    Light3D light { range: 4 },\n    rotation: (0, 90deg, 0),\n}\n"
        );
        document.undo();
        assert_eq!(document.source, before, "both are one step");
    }

    #[test]
    fn a_comment_in_a_block_on_one_line_gets_no_comma() {
        for (entity, expected) in [
            ("{ position: (1, 0, 0), /* last */ }", "{\n    position: (1, 0, 0),\n    /* last */\n    rotation: (0, 90deg, 0),\n}"),
            ("{ /* later */ }", "{\n    /* later */\n    rotation: (0, 90deg, 0),\n}"),
        ] {
            let mut document = doc(&format!("scene 3d\n\nentity Door {entity}\n"));
            document.write_field(0, None, "rotation", "(0, 90deg, 0)".into()).unwrap();
            assert_eq!(document.source, format!("scene 3d\n\nentity Door {expected}\n"));
            let read = hidl_syntax::parse(&document.source, hidl_syntax::ParseOptions { retain_trivia: true });
            assert!(read.errors.is_empty(), "{:?}", read.errors);
        }
    }

    #[test]
    fn what_is_made_in_3d_has_a_name_of_its_own() {
        let mut document = doc("scene 3d\n");
        for _ in 0..3 {
            document.create_3d(None, "Block", Some(("PrototypeBlock3D", "")), Vec3::Y, None).unwrap();
        }
        let names: Vec<_> = document.entities.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["Block", "Block2", "Block3"]);
        assert_eq!(document.entities[2].place(&document.source).position, Vec3::Y);
        document.copy_all(&[0]).unwrap();
        let mut names: Vec<_> = document.entities.iter().map(|node| node.name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4);
    }

    #[test]
    fn a_new_3d_scene_and_prefab_are_3d() {
        let root = std::env::temp_dir().join(format!("hex-new-3d-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        for prefab in [false, true] {
            assert!(Document::new_file(&root, prefab, true).unwrap().is_3d());
            assert!(!Document::new_file(&root, prefab, false).unwrap().is_3d());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_parameter_without_a_default_is_needed() {
        let found = script_components(
            "behaviour Bolt(way: vec2, mood: Mood = Mood.Calm, off: vec2 = vec2(1, 0), shot: prefab = prefabs.shot) for prefabs.bolt { var left: int; }",
        );
        let fields: Vec<_> = found[0].fields.iter().map(|field| (&*field.name, &*field.value, field.is_needed)).collect();
        assert_eq!(
            fields,
            [("way", "(0, 0)", true), ("mood", "Calm", false), ("off", "(1, 0)", false), ("shot", "prefabs.shot", false)]
        );
        let source = "behaviour Hero(speed: f32 = 180) for prefabs.hero {
            expects { body: CharacterBody2D, purse: Purse }
            on ready { let expects = 1; }
        }
        behaviour Bare(speed: f32 = 1) for prefabs.hero;
        behaviour Lamp { expects { light: OmniLight3D } }";
        let expects: Vec<_> = script_components(source).into_iter().map(|script| script.expects).collect();
        let part = |name: &str, kind: &str| (name.to_owned(), kind.to_owned());
        let of_hero = vec![part("body", "CharacterBody2D"), part("purse", "Purse")];
        assert_eq!(expects, [of_hero, vec![], vec![part("light", "OmniLight3D")]]);

        let inside = script_components("behaviour Bolt { var left: int; }");
        assert!(inside[0].fields.iter().all(|field| !field.is_given && !field.is_needed));
    }

    #[test]
    fn a_value_begins_as_its_type_is_written() {
        let found = script_components(
            "behaviour Many(number: f32, place: vec3, turn: angle, wait: duration?, tick: frames, kind: Kind, says: text, all: list<int>, spin: quat)",
        );
        let fields: Vec<_> = found[0].fields.iter().map(|field| (&*field.of, &*field.value)).collect();
        let wanted = [
            ("f32", "0"),
            ("vec3", "(0, 0, 0)"),
            ("angle", "0deg"),
            ("duration", "0s"),
            ("frames", "0fr"),
            ("Kind", ""),
            ("text", "\"\""),
            ("list", "[]"),
            ("quat", "(0, 0, 0, 1)"),
        ];
        assert_eq!(fields, wanted);
        assert!(found[0].fields.iter().all(|field| field.is_needed));
        let enums = script_enums("enum Kind { small, large }\nenum Loop {\n    always,\n    held,\n}\nlet a = 1;");
        let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert_eq!(enums, [("Kind".to_owned(), words(&["small", "large"])), ("Loop".to_owned(), words(&["always", "held"]))]);
    }

    #[test]
    fn what_stands_above_a_parameter_explains_it() {
        let found = script_components(
            "/// Moves.\nbehaviour Mover(\n    /// Metres in a second,\n    /// uphill too.\n    ///\n    /// Ice doubles it.\n    speed: float in 0 to 20 = 4,\n    /// How high.\n    @group(\"Air\")\n    @when(steps > 0) jump: float in 0 to 3 = 1, steps: int = 2,\n    // Nobody's business.\n    way: vec2,\n) { }\n/// One line.\ncomponent Lamp { glow: float }",
        );
        let notes = |script: usize| found[script].fields.iter().map(|field| &*field.note).collect::<Vec<_>>();
        assert_eq!(notes(0), ["Metres in a second, uphill too.\nIce doubles it.", "How high.", "", ""]);
        assert_eq!(notes(1), [""]);
    }

    #[test]
    fn annotations_say_the_group_and_the_condition() {
        let found = script_components(
            "behaviour Slime(\n    way: f32 = 60,\n    @group(\"Jump\") jumps: bool = false,\n    @when(jumps && kind == ranged) speed: f32 in 0 to 900 = 300,\n    /// How far.\n    @group(\"Shot (far)\") @when(!jumps)\n    reach: f32 = 5, last: int = 1,\n) { }\ncomponent Lamp { glow: float, @group(\"Light\") @when(glow != 0) wide: bool }",
        );
        let said = |script: usize| -> Vec<_> {
            let fields = found[script].fields.iter();
            fields.map(|field| (&*field.name, field.group.as_deref(), field.when.as_deref())).collect()
        };
        assert_eq!(
            said(0),
            [
                ("way", None, None),
                ("jumps", Some("Jump"), None),
                ("speed", Some("Jump"), Some("jumps && kind == ranged")),
                ("reach", Some("Shot (far)"), Some("!jumps")),
                ("last", Some("Shot (far)"), None),
            ]
        );
        assert_eq!(said(1), [("glow", None, None), ("wide", Some("Light"), Some("glow != 0"))]);
        assert_eq!((found[0].range_of("speed", &|_| None), &*found[0].fields[3].note), (Some((0.0, 900.0)), "How far."));
    }

    #[test]
    fn script_schema_keeps_range_and_defaults() {
        let schemas = script_components(
            "behaviour Movement { speed: float in 0 to 20 = 4, active: bool, offset: vec2 }",
        );
        assert_eq!(schemas[0].name, "Movement");
        let fields = &schemas[0].fields;
        assert_eq!(schemas[0].range_of("speed", &|_| None), Some((0.0, 20.0)));
        let ends = |range: &str| {
            let bar = &script_components(&format!("component Bar {{ now: int in {range}, last: int = 7 }}"))[0];
            bar.fields.iter().map(|field| (bar.range_of(&field.name, &|_| None), field.value.clone())).collect::<Vec<_>>()
        };
        assert_eq!(ends("-5 to 3 = 1"), [(Some((-5.0, 3.0)), "1".to_owned()), (None, "7".to_owned())]);
        // What isn't a number here has no slider, and the value behind it is still the right one.
        for range in ["0 to max = 1", "0.. = 1", "0 to list.length - 1 = 1"] {
            assert_eq!(ends(range), [(None, "1".to_owned()), (None, "7".to_owned())], "{range}");
        }
        assert_eq!(ends("0 to 3"), [(Some((0.0, 3.0)), "0".to_owned()), (None, "7".to_owned())]);
        assert_eq!(ends("0.5 to 1_000 = 1")[0].0, Some((0.5, 1000.0)));
        // Another field can be an end.
        assert_eq!(ends("0 to last = 1")[0], (Some((0.0, 7.0)), "1".to_owned()));
        assert_eq!(
            (
                fields[0].value.as_str(),
                fields[1].value.as_str(),
                fields[2].value.as_str()
            ),
            ("4", "false", "(0, 0)")
        );
    }

    #[test]
    fn a_default_and_an_end_follow_the_field_they_name() {
        let script = &script_components(
            "component Health { max: int in 1 to 30 = 6, current: int in 0 to max = max, shown: int = current,
                kind: Kind = Kind.max, one: int = two, two: int = one }
            behaviour Shot(most: int, left: int in 0 to most = most) { }",
        )[..];
        let [health, shot] = script else { panic!("{script:?}") };
        let nothing = |_: &str| None;
        assert_eq!(["max", "current", "shown"].map(|name| health.default_of(name, &nothing)), [Some("6"); 3]);
        assert_eq!(health.range_of("current", &nothing), Some((0.0, 6.0)));
        let lower = |name: &str| (name == "max").then_some("3");
        assert_eq!(["max", "current", "shown"].map(|name| health.default_of(name, &lower)), [Some("6"), Some("3"), Some("3")]);
        assert_eq!(health.range_of("current", &lower), Some((0.0, 3.0)));
        let hurt = |name: &str| (name == "current").then_some("2");
        assert_eq!((health.default_of("shown", &hurt), health.range_of("current", &hurt)), (Some("2"), Some((0.0, 6.0))));
        // The case of an enum isn't a field, and two fields that name each other have no value.
        assert_eq!((health.default_of("kind", &lower), health.default_of("one", &nothing)), (Some("max"), None));
        // Nobody knows how many there are until somebody says it.
        assert_eq!((shot.default_of("left", &nothing), shot.range_of("left", &nothing)), (None, None));
        let given = |name: &str| (name == "most").then_some("12");
        assert_eq!((shot.default_of("left", &given), shot.range_of("left", &given)), (Some("12"), Some((0.0, 12.0))));
    }

    #[test]
    fn unpacking_writes_what_the_prefab_has_and_the_copy_changed() {
        let prefab = doc(
            "prefab 2d\nentity Base {\n    rotation: 10deg,\n    Sprite2D look {\n        size: (10, 10),\n        tiled: true,\n    },\n    entity Glow {\n        Light2D light {\n            range: 4,\n        },\n    },\n}\n",
        );
        let input = "scene 2d\n\nentity Room {\n    entity Copy: prefabs.sprite {\n        position: (2, 3),\n        look.size: (20, 30),\n        Glow.light.range: 9,\n    },\n}\n";
        let mut scene = doc(input);
        scene.unpack_from(1, &prefab).unwrap();
        let wanted = "scene 2d\n\nentity Room {\n    entity Copy {\n        rotation: 10deg,\n        position: (2, 3),\n        Sprite2D look {\n            size: (20, 30),\n            tiled: true,\n        },\n        entity Glow {\n            Light2D light {\n                range: 9,\n            },\n        },\n    },\n}\n";
        assert_eq!(scene.source, wanted);
        scene.undo();
        assert_eq!(scene.source, input);
        let mut changed = prefab.clone();
        scene.apply_to_prefab(1, &mut changed).unwrap();
        let look = &changed.entities[0].components[0];
        assert_eq!(field_value(&look.fields, &changed.source, &["size"]), Some("(20, 30)"));
    }
}
