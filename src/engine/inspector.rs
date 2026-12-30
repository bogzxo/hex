mod rows;

use std::sync::{Arc, LazyLock};

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use glam::Vec2;
use horizon::components3d::{field_help, field_measure};
use horizon_ui::EmptyState;
use horizon_ui::units::Unit;
use horizon_core::Rect;
use horizon_ui::Paint;

use super::cells::{AREA, Planned, Reason};
use super::conditions;
use super::together::{self, Bases};
use super::document::{
    Component, Document, Entity, Given, SCATTER, SchemaField, Script, field_value, measure, origin_near, quoted, triple, unquote,
};
use super::ground3d::GROUND;
use super::tags::{self, TAGS};
use super::thumbs::{self, ThumbCache};
use super::viewport3d::Arrange;
use super::{Hit, Region, environment3d, hair3d, pipeline, prefabs, scene_tree, schema3d};
use horizon_ui::look::parts::{self as drawn, Face, Variant};
use horizon_ui::look::{Icon, Rows, State, corner, height, line, space};
pub(super) use rows::{paint_items, slider, summary};

/// How long what the disk said about the prefab of the selection is taken as it was.
const RECHECK: Duration = Duration::from_millis(250);

static NOTHING_SELECTED: LazyLock<EmptyState> = LazyLock::new(|| {
    EmptyState::new(
        "inspect",
        "Nothing selected",
        "Select an entity in the viewport or the scene tree",
    )
});

/// The field of a component that holds what was painted, packed. Nobody can read or write it by hand.
pub(super) const PAINTED: &str = "painted";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Toggle,
    Number,
    Bounded,
    Pair,
    Triple,
    Rect,
    Color,
    Choice,
    Reference,
    /// An easing: two control points or the name of one.
    Curve,
    /// The tags of an entity, one chip for each.
    Tags,
    /// A value of a script that has no editor of its own, as a list. It is saved the way it is typed.
    Typed,
}

impl Kind {
    /// How many numbers a field of this kind has side by side.
    pub fn axes(self) -> Option<usize> {
        match self {
            Self::Pair => Some(2),
            Self::Triple => Some(3),
            Self::Rect => Some(4),
            _ => None,
        }
    }
}

/// Whether a field holds an easing the curve editor can show.
fn is_curve(key: &str, value: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let named = ["curve", "easing", "response"]
        .iter()
        .any(|word| key.contains(word))
        || key == "ease"
        || key.ends_with("_ease");
    if !named {
        return false;
    }
    let points = value.starts_with(['(', '['])
        && value.matches(',').count() == 3;
    let easing = matches!(
        value.trim_matches('"'),
        "linear" | "ease" | "ease_in" | "ease_out" | "ease_in_out"
    );
    points || easing
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Property {
    /// Whose it is, when that isn't the chosen entity, as in the tab Environment.
    pub entity: Option<usize>,
    pub component: Option<usize>,
    pub key: Rc<str>,
    pub kind: Kind,
    pub range: Option<(f32, f32)>,
    /// What its number counts, where the value doesn't say it.
    pub unit: Unit,
    /// What the script has for it while no document has a value.
    pub plain: Option<Rc<str>>,
    /// The cases of the enum it is one of.
    pub words: Option<Rc<[String]>>,
}

impl Property {
    pub fn new(component: Option<usize>, key: &str, value: &str) -> Self {
        // Only an entity has these. A script can have a field of that name.
        let kind = match key {
            TAGS if component.is_none() => Kind::Tags,
            LOADING if component.is_none() => Kind::Choice,
            _ => classify(key, value),
        };
        Self {
            entity: None,
            component,
            key: key.into(),
            kind,
            range: (kind == Kind::Bounded).then(|| range(key)),
            unit: Unit::NONE,
            plain: None,
            words: None,
        }
    }
}

/// How the inspector edits a field that a script declares. The type says it, since a value may be missing or wrong.
fn editor(field: &SchemaField, key: &str, value: &str) -> Kind {
    let guess = classify(key, value);
    match &*field.of {
        "int" | "i64" | "u8" | "byte" | "float" | "f32" | "f64" | "number" | "angle" | "duration" | "frames" | "length" => {
            match classify(key, "0") {
                Kind::Bounded => Kind::Bounded,
                _ => Kind::Number,
            }
        }
        "bool" => Kind::Toggle,
        "vec2" => Kind::Pair,
        "vec3" => Kind::Triple,
        "vec4" if guess == Kind::Curve => guess,
        "vec4" | "quat" | "rect" | "Rect" => Kind::Rect,
        "color" | "Color" => Kind::Color,
        "asset" => Kind::Reference,
        "text" if matches!(guess, Kind::Reference | Kind::Curve) || is_named(key) => guess,
        "text" => Kind::Text,
        // The name of a file or a word in quotes stays one.
        _ if value.starts_with('"') => guess,
        _ => Kind::Typed,
    }
}

/// How far the slider of a bounded field goes.
fn range(key: &str) -> (f32, f32) {
    match last(key) {
        "normal_strength" | "emissive_strength" | "exposure" | "gi_intensity" => (0.0, 4.0),
        "bounce" | "bloom_intensity" | "bloom_threshold" => (0.0, 2.0),
        "shadow_softness" => (0.0, 32.0),
        "gi_scale" => (0.25, 1.0),
        "gi_rays" => (4.0, 32.0),
        "gi_bounces" => (0.0, 8.0),
        _ => (0.0, 1.0),
    }
}

/// Whether a field counts something, so that a slider stops at whole numbers.
pub(super) fn whole(key: &str) -> bool {
    matches!(last(key), "gi_rays" | "gi_bounces" | "steps" | "sides" | "chunks")
}

/// What a component calls a field. One of a copy's prefab has the name of the component before that, and one in a group of
/// its component keeps the name of the group, `fog.density`.
fn own_name(property: &Property) -> &str {
    match (property.component, property.key.split_once('.')) {
        (None, Some((_, name))) => name,
        _ => &property.key,
    }
}

/// The field an override such as `sprite.roughness` sets.
fn last(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// Whether a field names a map of a surface.
pub(super) fn is_map(key: &str) -> bool {
    // The groups of a `Material3D`. One of a prefab has the name of the component in front.
    let of_a_group = match key.rsplit_once('.') {
        Some((of, field)) => match last(of) {
            "maps" => true,
            "detail" => matches!(field, "normal" | "roughness"),
            "layer" => field == "mask",
            _ => false,
        },
        None => false,
    };
    of_a_group || last(key).ends_with("_map")
}

/// Whether a reference field takes a picture, by its name or by what it holds now.
pub(super) fn is_picture(key: &str, value: &str) -> bool {
    is_map(key)
        || matches!(last(key), "texture" | "image" | "sprite")
        || unquote(value).rsplit_once('.').is_some_and(|(_, ext)| {
            ["png", "jpg", "jpeg", "ase", "aseprite"]
                .iter()
                .any(|picture| ext.eq_ignore_ascii_case(picture))
        })
}

fn classify(key: &str, value: &str) -> Kind {
    if is_map(key) {
        return Kind::Reference;
    }
    let key = last(key);
    if matches!(value, "true" | "false") {
        return Kind::Toggle;
    }
    if is_curve(key, value) {
        return Kind::Curve;
    }
    if value.starts_with("0x")
        || value.trim_matches('"').starts_with('#')
        || key.eq_ignore_ascii_case("color")
        || key.eq_ignore_ascii_case("tint")
    {
        return Kind::Color;
    }
    if value.contains('(') || value.contains('[') {
        return match value.matches(',').count() {
            3 => Kind::Rect,
            2 => Kind::Triple,
            _ => Kind::Pair,
        };
    }
    if measure(value).is_some() {
        return if matches!(
            key,
            "opacity"
                | "volume"
                | "friction"
                | "restitution"
                | "roughness"
                | "metallic"
                | "shadow_footprint"
                | "normal_strength"
                | "emissive_strength"
                | "bounce"
                | "ambient_intensity"
                | "shadow_softness"
                | "gi_rays"
                | "gi_bounces"
                | "gi_intensity"
                | "gi_scale"
                | "bloom_intensity"
                | "bloom_threshold"
                | "exposure"
        ) {
            Kind::Bounded
        } else {
            Kind::Number
        };
    }
    let word = value.starts_with(|c: char| c.is_ascii_alphabetic())
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if matches!(key, "layer" | "sorting_layer" | "projection" | "mode" | "blend")
        || word && (key == "origin" || CHOICES.iter().any(|(_, name, _)| *name == key) || pipeline::choices(key).is_some())
    {
        return Kind::Choice;
    }
    if matches!(
        key,
        "asset"
            | "layout"
            | "texture"
            | "image"
            | "sprite"
            | "prefab"
            | "script"
            | "target"
            | "audio"
    )
        || value
            .trim_matches('"')
            .rsplit_once('.')
            .is_some_and(|(_, ext)| matches!(ext, "hor" | "png" | "ogg" | "wav"))
    {
        return Kind::Reference;
    }
    Kind::Text
}

const SHAPES: &[&str] = &["box", "circle"];
const BLEND_MODES: &[&str] = &["alpha", "additive", "multiply", "premultiplied", "replace"];

/// The fields of 2D components that take one of some words.
const CHOICES: &[(&str, &str, &[&str])] = &[
    ("Sprite2D", "blend_mode", BLEND_MODES),
    ("ParticleEmitter2D", "blend_mode", BLEND_MODES),
    ("ParticleEmitter2D", "space", &["world", "local"]),
    ("Light2D", "type", &["point", "spot", "directional"]),
    ("RigidBody2D", "kind", &["static", "dynamic", "kinematic"]),
    ("Collider2D", "shape", SHAPES),
    ("Hitbox2D", "shape", SHAPES),
    ("Hurtbox2D", "shape", SHAPES),
    ("AudioSource2D", "bus", &["music", "effects", "interface"]),
    ("AudioSource2D", "rolloff", &["linear", "logarithmic"]),
];

/// The words a field of a 2D component takes, if it takes only some.
pub(super) fn choices(component: &str, key: &str) -> Option<&'static [&'static str]> {
    CHOICES.iter().find(|(kind, name, _)| *kind == component && *name == key).map(|(_, _, words)| *words)
}

/// What an entity of a 3D scene says of when it is loaded.
pub(super) const LOADING: &str = "loading";

/// Whether a field holds the name of a layer.
fn is_named(key: &str) -> bool {
    matches!(last(key), "layer" | "sorting_layer" | "mask")
}

/// Whether a scene has the value of a field without quotes, as it does with the names of layers and with the
/// words the engine knows. `raw` is what the field is now: a script can have texts to choose from.
pub(super) fn is_name(property: &Property, raw: &str) -> bool {
    property.words.is_some()
        || is_named(&property.key) && (property.plain.is_none() || matches!(property.kind, Kind::Choice | Kind::Text))
        || property.kind == Kind::Choice && !raw.starts_with('"')
}

/// A line of the inspector, made when the selection or a document changes.
#[derive(Clone)]
pub(super) enum Item {
    /// What is selected: its icon, or the thumbnail of the prefab that it is or is a copy of. The name, the switch, the tags and
    /// the layer stand in it, which are fields of their own.
    Head {
        icon: Icon,
        picture: Option<Rc<Path>>,
        /// How many are selected, in place of one name.
        title: Option<Rc<str>>,
        says: Rc<str>,
        more: Rc<str>,
    },
    Buttons {
        base: Rc<str>,
        /// Only what can be done with several at once.
        several: bool,
    },
    Section {
        fold: usize,
        title: Rc<str>,
        /// What stands at its right: which one it is of several of its kind, or while it is folded what is in it.
        says: Rc<str>,
        /// The name that a scene has for it.
        more: Rc<str>,
        is_open: bool,
        remove: Option<usize>,
    },
    /// A line of text, with more of it at the pointer.
    Note {
        text: &'static str,
        more: &'static str,
    },
    /// The name of a group of parameters, above the first of them.
    Group {
        /// The kind of the component and the group, which is what folds.
        key: Rc<str>,
        name: Rc<str>,
        /// What somebody has set in it, while it is folded.
        says: Rc<str>,
        is_open: bool,
    },
    /// When the entity is loaded and why, below the field that can change it.
    Loads(Rc<Reason>),
    Room { name: Rc<str>, area: Rc<str> },
    /// Opens the rig of this model, below the mesh of an entity that moves its bones.
    Rig(Rc<str>),
    /// Opens the scene file of an area, below its component.
    Area(Rc<str>),
    /// Takes the recipe from a scattered group, whose number among the components this is, and leaves the objects.
    Unpack(usize),
    Arrange([(Arrange, &'static str, Icon); 2]),
    /// One of the large controls of the tab Environment.
    Control(environment3d::Control),
    Field {
        property: Property,
        label: Rc<str>,
        /// The value as the document writes it.
        raw: Rc<str>,
        hint: Rc<str>,
        /// Somebody has set it. Else it is what the component is by itself.
        is_set: bool,
        /// The instance writes this itself, over its prefab.
        overridden: bool,
        /// The picture a texture field names.
        picture: Option<Rc<Path>>,
        /// What stands there instead of a value that nobody has given yet.
        missing: Option<Missing>,
        /// Which of its numbers aren't the same in all that are chosen, a bit for each.
        mixed: u8,
        /// It is only shown when this is so.
        when: Option<Rc<str>>,
    },
}

/// A parameter without a value. Where that is a mistake it is in the colour of one.
#[derive(Clone, Copy)]
pub(super) struct Missing {
    text: &'static str,
    more: &'static str,
    is_wrong: bool,
}

/// What to say where a behaviour written for `target` has no value for a parameter in `doc`.
fn missing(doc: &Document, target: Option<&str>) -> Missing {
    let file = doc.path.file_name().unwrap_or_default().to_string_lossy();
    let scene = file.strip_suffix(".scene.hor");
    let is_for = |name: &str| target.and_then(|target| target.strip_prefix("scenes.")) == Some(name);
    match scene {
        None => Missing {
            text: "Set at spawn",
            more: "The behaviour has no default for this property. Enter a value, or set it with `spawn` or in the scene.",
            is_wrong: false,
        },
        Some(scene) if is_for(scene) => Missing {
            text: "From change_scene",
            more: "The behaviour has no default for this property. `change_scene` provides it, or enter a value.",
            is_wrong: false,
        },
        Some(_) => Missing {
            text: "Value required",
            more: "The behaviour has no default for this property. The game stops here without a value.",
            is_wrong: true,
        },
    }
}

/// Whether nobody has given this number and the engine leaves it open, which a file says as `null`.
pub(super) fn is_open(property: &Property, raw: &str) -> bool {
    matches!(property.kind, Kind::Number | Kind::Bounded) && raw.trim() == "null"
}

/// The components whose groups are folded at first: they have many, and few of them are needed.
const STARTS_FOLDED: [&str; 1] = ["SoftMotion3D"];

/// The line above a group of a component of `kind`.
fn group_line(kind: &str, group: &str) -> Item {
    Item::Group { key: format!("{kind}.{group}").into(), name: environment3d::title(group).into(), says: "".into(), is_open: true }
}

/// What holds in place of a number that is open. The help of the field says more.
fn left_open(key: &str) -> Missing {
    let text = match last(key) {
        "time_of_day" => "From the scene's sun",
        "lod_error" | "triangle_budget" | "lod_distance" => "From quality preset",
        "focal_length" => "From field of view",
        "aperture" => "No depth of field",
        "stiffness" | "damping" | "limit" => "From body type",
        _ => "Not set",
    };
    Missing { text, more: "", is_wrong: false }
}

/// The folds from here on are those of components that only the prefab has.
const INHERITED: usize = 10_000;

/// The lines and what they were made from.
struct Built {
    revision: u64,
    id: usize,
    also: Vec<usize>,
    root: Option<PathBuf>,
    collapsed: HashSet<usize>,
    flipped: HashSet<Rc<str>>,
    filter: String,
    stamps: Vec<(PathBuf, Option<SystemTime>)>,
    checked: Instant,
    plain_size: Option<Vec2>,
    rooms: Option<Rc<[(String, f32)]>>,
    items: Rc<[Item]>,
}

#[derive(Default)]
pub(super) struct Inspector {
    /// The size of the chosen entity where the file has none.
    pub plain_size: Cell<Option<Vec2>>,
    pub rooms: RefCell<Option<Rc<[(String, f32)]>>>,
    pub collapsed: HashSet<usize>,
    /// The groups that are open though they start folded, and the other way round. They stay so for every entity.
    pub flipped: HashSet<Rc<str>>,
    /// What the lines are searched for, here and in the tab Environment.
    pub filter: String,
    pub scroll: f32,
    /// How far the properties went past the bottom when they were last painted.
    pub overflow: Cell<f32>,
    /// How much of the properties there was room for.
    room: Cell<f32>,
    /// How high its lines were when they were last painted.
    rows: Cell<Option<Rows>>,
    /// The components and behaviours of the project's scripts by their names.
    pub scripts: HashMap<String, Rc<Script>>,
    /// What of the open scene is loaded near the camera, and why.
    pub cells: Option<Arc<Planned>>,
    /// The enums of the project's scripts with their cases, and the files they stand in.
    pub enums: Vec<(String, Rc<[String]>, PathBuf)>,
    built: RefCell<Option<Built>>,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The name of a field as its row shows it: without the component it is in, in sentence case.
fn title_of(key: &str) -> String {
    let name = last(key);
    match key {
        "wind.strength" => return "Wind".into(),
        "weather.volume" => return "Sound".into(),
        "weather.fog" => return "Mist".into(),
        _ => {}
    }
    match name {
        "cast_shadows" => return "Casts shadow".into(),
        _ => {}
    }
    let word = |word: &str| match word {
        "orm" | "lut" | "lod" | "ev100" => word.to_ascii_uppercase(),
        _ => word.to_owned(),
    };
    let spaced = name.split('_').map(word).collect::<Vec<_>>().join(" ");
    let mut chars = spaced.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What a component of the engine is called above its fields: `OmniLight3D` is "Omni Light". The name in the scene is at the
/// pointer.
fn title_of_kind(kind: &str) -> String {
    let name = last(kind);
    let name = name.strip_suffix("3D").or_else(|| name.strip_suffix("2D")).unwrap_or(name);
    let letters: Vec<char> = name.chars().collect();
    let mut said = String::with_capacity(name.len() + 4);
    for (at, letter) in letters.iter().enumerate() {
        let begins = at > 0 && letter.is_uppercase() && !letters[at - 1].is_uppercase();
        if begins {
            said.push(' ');
        }
        said.push(*letter);
    }
    said
}

impl Inspector {
    /// Looks at the documents again on the next paint.
    pub fn invalidate(&mut self) {
        *self.built.get_mut() = None;
    }

    /// The lines for entity `id`, made again only if something they show changed.
    /// Scrolls to a component, as far as it takes to see it whole.
    pub fn show_component(&mut self, doc: &Document, id: usize, also: &[usize], component: usize, root: Option<&Path>) {
        let items = self.items(doc, id, also, root);
        let is_its = |item: &Item| matches!(item, Item::Section { fold, .. } if *fold == component);
        let Some(first) = items.iter().position(is_its) else { return };
        let rest = &items[first + 1..];
        let count = rest.iter().position(|item| matches!(item, Item::Section { .. })).unwrap_or(rest.len());
        let Some(rows) = self.rows.get() else { return };
        let top = rows::height_of(&items[..first], rows);
        let bottom = rows::height_of(&items[..=first + count], rows);
        // One that is taller than the pane starts at its top.
        self.scroll = self.scroll.max(bottom - self.room.get()).min(top).max(0.0);
    }

    pub(super) fn items(&self, doc: &Document, id: usize, also: &[usize], root: Option<&Path>) -> Rc<[Item]> {
        let mut built = self.built.borrow_mut();
        let rooms = self.rooms.borrow();
        if let Some(built) = built.as_mut()
            && built.revision == doc.revision()
            && built.id == id
            && built.also == also
            && built.root.as_deref() == root
            && built.collapsed == self.collapsed
            && built.flipped == self.flipped
            && built.filter == self.filter
            && built.plain_size == self.plain_size.get()
            && built.rooms.as_ref() == rooms.as_ref()
        {
            let now = Instant::now();
            if now.duration_since(built.checked) < RECHECK {
                return Rc::clone(&built.items);
            }
            built.checked = now;
            if built.stamps.iter().all(|(path, time)| mtime(path) == *time) {
                return Rc::clone(&built.items);
            }
        }
        let mut stamps = Vec::new();
        let mut items = self.build_shared(doc, id, also, root, &mut stamps);
        hide(&mut items);
        if self.filter.trim().is_empty() {
            self.fold(&mut items);
            if doc.is_3d() {
                let key: Rc<str> = "Arrange".into();
                let is_open = self.flipped.contains(&key);
                items.push(Item::Group { key, name: "Arrange".into(), says: "".into(), is_open });
                if is_open {
                    items.extend([
                        Item::Arrange([(Arrange::Replace, "Replace\u{2026}", Icon::PACKAGE), (Arrange::Drop, "Drop", Icon::DOWN)]),
                        Item::Arrange([(Arrange::Isolate, "Isolate", Icon::EYE), (Arrange::SaveSelection, "Save Selection", Icon::SAVE)]),
                    ]);
                }
            }
        } else {
            leave_found(&mut items, &self.filter);
        }
        if self.filter.trim().is_empty() && also.is_empty() && let Some(rooms) = rooms.as_ref() {
            let key: Rc<str> = Rc::from("floor-plan.rooms");
            let is_open = !self.flipped.contains(&key);
            let total: f32 = rooms.iter().map(|(_, area)| area).sum();
            items.push(Item::Group {
                key,
                name: Rc::from("Rooms"),
                says: format!("{} · {total:.1} m²", rooms.len()).into(),
                is_open,
            });
            if is_open {
                items.extend(rooms.iter().map(|(name, area)| Item::Room {
                    name: name.clone().into(),
                    area: format!("{area:.1} m²").into(),
                }));
            }
        }
        let items: Rc<[Item]> = items.into();
        *built = Some(Built {
            revision: doc.revision(),
            id,
            also: also.to_vec(),
            root: root.map(Path::to_path_buf),
            collapsed: self.collapsed.clone(),
            flipped: self.flipped.clone(),
            filter: self.filter.clone(),
            stamps,
            checked: Instant::now(),
            plain_size: self.plain_size.get(),
            rooms: rooms.clone(),
            items: Rc::clone(&items),
        });
        items
    }

    /// The line of a field of a component of `kind`, which the entity or its prefab has.
    pub(super) fn field(
        &self,
        (doc, id, root): (&Document, usize, Option<&Path>),
        kind: &str,
        property: Property,
        raw: &str,
    ) -> Item {
        let node = &doc.entities[id];
        let fields = property
            .component
            .map_or(node.fields.as_slice(), |i| &node.components[i].fields);
        let is_written = field_value(fields, &doc.source, &[&*property.key]).is_some();
        let is_set = match (property.component, &*property.key) {
            (None, "rotation") => !matches!(raw, "(0, 0, 0)" | "0deg"),
            (None, "scale") => !matches!(raw, "(1, 1, 1)" | "(1, 1)"),
            (None, "size" | "origin" | LOADING) => is_written,
            // The others of the entity itself are always there.
            (None, key) if !key.contains('.') => true,
            _ => is_written,
        };
        let missing = is_open(&property, raw).then(|| left_open(&property.key));
        let action = match property.kind {
            _ if missing.is_some() => "",
            Kind::Number | Kind::Bounded | Kind::Pair | Kind::Triple | Kind::Rect => {
                " \u{b7} drag to adjust, double-click to enter"
            }
            Kind::Color => " \u{b7} click to pick, double-click to enter hex",
            Kind::Curve => " \u{b7} click or F9 to edit, double-click to enter",
            _ => "",
        };
        let picture = (property.kind == Kind::Reference)
            .then(|| unquote(raw))
            .filter(|file| !file.is_empty())
            .and_then(|file| {
                let path = root?.join(file);
                (thumbs::drawable(&path) && path.is_file()).then(|| Rc::from(path))
            });
        let name = own_name(&property);
        let declared = self.script_field(kind, name);
        // A field of a script is explained by the `///` above it.
        let help = match declared {
            Some(field) => &*field.note,
            None if kind.is_empty() && name == LOADING => {
                "When the entity is in memory in a scene larger than 1 km. Auto loads static objects near the camera and everything else always."
            }
            None => field_help(kind, name).unwrap_or_default(),
        };
        let gap = if help.is_empty() { "" } else { "\n" };
        let now = missing.map_or_else(|| raw.to_owned(), |_| "not set \u{b7} click to enter a number".to_owned());
        Item::Field {
            hint: format!("{help}{gap}{}: {now}{action}", property.key).into(),
            label: title_of(&property.key).into(),
            raw: raw.into(),
            is_set,
            overridden: node.base.is_some() && is_written,
            picture,
            property,
            missing,
            mixed: 0,
            when: declared.and_then(|field| field.when.clone()),
        }
    }

    /// The property of a field that a script declares. Its range and its default can hang on the others that are `given`.
    fn of_script(&self, component: Option<usize>, kind: &str, (key, value): (&str, &str), given: Given<'_, '_>) -> Option<Property> {
        let script = self.scripts.get(kind)?;
        let field = script.field(last(key))?;
        let mut property = Property::new(component, key, value);
        property.words = self.enums.iter().find(|(name, ..)| *name == field.of).map(|(_, words, _)| Rc::clone(words));
        property.kind = if property.words.is_some() { Kind::Choice } else { editor(field, key, value) };
        property.range = (property.kind == Kind::Bounded).then(|| range(key));
        if let Some(range) = script.range_of(&field.name, given) {
            (property.kind, property.range) = (Kind::Bounded, Some(range));
        }
        property.plain = Some(script.default_of(&field.name, given).unwrap_or(&field.value).into());
        Some(property)
    }

    fn script_field(&self, kind: &str, name: &str) -> Option<&SchemaField> {
        self.scripts.get(kind)?.field(name)
    }

    /// What a field of a script is when a scene doesn't say it. `None` for one that a scene has to say.
    pub fn script_default(&self, kind: &str, name: &str, given: Given<'_, '_>) -> Option<String> {
        self.scripts.get(kind)?.default_of(name, given).map(str::to_owned)
    }

    /// The property of a component of `id` with what holds there, since the range and the default of a field can hang on
    /// the ones beside it.
    pub fn as_in(&self, doc: &Document, id: usize, property: Property) -> Property {
        let component = property.component.and_then(|at| doc.entities.get(id)?.components.get(at));
        let own = component.and_then(|component| {
            let given = |name: &str| field_value(&component.fields, &doc.source, &[name]);
            self.of_script(property.component, &component.kind, (&property.key, ""), &given)
        });
        match own {
            Some(own) => Property { range: own.range, plain: own.plain, ..property },
            None => property,
        }
    }

    /// The fields of a script that aren't `given`, with their defaults. `prefix` stands before the name of each.
    fn unwritten(
        &self,
        (doc, id, root): (&Document, usize, Option<&Path>),
        kind: &str,
        (component, prefix): (Option<usize>, &str),
        given: Given<'_, '_>,
    ) -> Vec<Item> {
        let Some(script) = self.scripts.get(kind) else { return vec![] };
        let fields = script.fields.iter().filter(|field| field.is_given && given(&field.name).is_none());
        let item = |field: &SchemaField| {
            let raw = script.default_of(&field.name, given).unwrap_or(&field.value);
            let property = self.of_script(component, kind, (&format!("{prefix}{}", field.name), raw), given)?;
            let mut item = self.field((doc, id, root), kind, property, raw);
            if let Item::Field { missing, hint, .. } = &mut item
                && field.is_needed
            {
                let without = self::missing(doc, script.target.as_deref());
                *missing = Some(without);
                *hint = format!("{}\n{hint}", without.more).into();
            }
            Some(item)
        };
        fields.filter_map(item).collect()
    }

    /// Puts the fields of a component of a script, which are the lines from `start` on, in the order of the script and
    /// under the names of their groups. What the script doesn't have comes first.
    fn arrange(&self, kind: &str, items: &mut Vec<Item>, start: usize) {
        if kind == hair3d::KIND {
            return hair3d::add_presets(items, start);
        }
        let Some(script) = self.scripts.get(kind) else { return };
        let place = |item: &Item| match item {
            Item::Field { property, .. } => script.fields.iter().position(|field| field.name == last(&property.key)),
            _ => None,
        };
        let mut fields: Vec<_> = items.drain(start..).map(|item| (place(&item), item)).collect();
        fields.sort_by_key(|(place, _)| *place);
        let mut group = None;
        for (place, item) in fields {
            let now = place.and_then(|at| script.fields[at].group.as_ref());
            if now != group {
                items.extend(now.map(|name| group_line(kind, name)));
                group = now;
            }
            items.push(item);
        }
    }

    /// The lines of `id` as far as the others that are chosen have them too.
    fn build_shared(
        &self,
        doc: &Document,
        id: usize,
        also: &[usize],
        root: Option<&Path>,
        stamps: &mut Vec<(PathBuf, Option<SystemTime>)>,
    ) -> Vec<Item> {
        let items = self.build(doc, id, root, stamps);
        let others = together::others(doc, id, also);
        if others.is_empty() {
            return items;
        }
        let mut bases = Bases::default();
        let node = &doc.entities[id];
        let (title, names) = together::heading(doc, id, &others);
        let head = Item::Head { icon: Icon::GROUP, picture: None, title: Some(title), says: Rc::clone(&names), more: names };
        let mut shared = vec![head];
        let mut is_shared = true;
        for mut item in items {
            match &mut item {
                Item::Head { .. } | Item::Rig(_) | Item::Area(_) | Item::Unpack(_) | Item::Arrange(..) | Item::Control(_) | Item::Loads(_) => continue,
                Item::Buttons { several, .. } => {
                    if others.iter().any(|other| doc.entities[other.id].base.is_none()) {
                        continue;
                    }
                    *several = true;
                }
                Item::Section { fold, .. } => {
                    is_shared = match *fold {
                        usize::MAX => true,
                        INHERITED.. => others.iter().all(|other| doc.entities[other.id].base == node.base),
                        at => others.iter().all(|other| other.component(at).is_some()),
                    };
                }
                Item::Field { property, raw, hint, picture, missing, mixed, .. } if is_shared => {
                    if hair3d::is_preset(property) {
                        continue;
                    }
                    if property.kind == Kind::Tags {
                        // Each chip says by itself whether all of them have it.
                        *raw = tags::of_all((doc, root), property, raw, &others, &mut bases).into();
                        shared.push(item);
                        continue;
                    }
                    match together::mixed((doc, id, root), property, raw, &others, &mut bases) {
                        None => continue,
                        Some(0) => {}
                        Some(found) => {
                            (*picture, *missing, *mixed) = (None, None, found);
                            let [has, differs] = [&**raw, "multiple values"].map(|now| format!("{}: {now}", property.key));
                            *hint = hint.replacen(&has, &differs, 1).into();
                        }
                    }
                }
                Item::Note { .. } | Item::Group { .. } | Item::Field { .. } | Item::Room { .. } => {}
            }
            if is_shared {
                shared.push(item);
            }
        }
        stamps.extend(bases.paths().map(|path| (path.to_path_buf(), mtime(path))));
        shared
    }

    fn build(
        &self,
        doc: &Document,
        id: usize,
        root: Option<&Path>,
        stamps: &mut Vec<(PathBuf, Option<SystemTime>)>,
    ) -> Vec<Item> {
        let node = &doc.entities[id];
        let prefab_path = node
            .base
            .as_deref()
            .and_then(|base| prefabs::locate(root?, base).ok());
        let prefab_doc = prefab_path.as_ref().and_then(|path| {
            stamps.push((path.clone(), mtime(path)));
            Document::load(path).ok()
        });
        let prefab_root = prefab_doc.as_ref().and_then(|pd| pd.entities.first());
        let mut items = Vec::new();

        // A prefab instance shows the prefab's picture, as the root of a prefab shows its own.
        let own = (id == 0 && doc.format.prefab()).then_some(&doc.path);
        let picture = prefab_path.as_ref().or(own);
        let is_parent = doc.entities.iter().any(|other| other.parent == Some(id));
        let says: Rc<str> = match picture {
            Some(path) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                format!("Prefab {}", file.trim_end_matches(".prefab.hor")).into()
            }
            None => scene_tree::main_kind(node).unwrap_or(if is_parent { "Group" } else { "Entity" }).into(),
        };
        items.push(Item::Head {
            icon: scene_tree::sign(node, is_parent),
            picture: picture.map(|path| path.as_path().into()),
            title: None,
            more: Rc::clone(&says),
            says,
        });
        // In the order in which the head has room for them.
        for (key, raw) in [
            ("name", "\"\""),
            ("enabled", "true"),
            ("layer", "default"),
            (TAGS, "[]"),
        ] {
            let property = Property::new(None, key, raw);
            let shown = if key != "name"
                && field_value(&node.fields, &doc.source, &[key]).is_none()
                && let (Some(pd), Some(pr)) = (prefab_doc.as_ref(), prefab_root)
                && let Some(inherited) = field_value(&pr.fields, &pd.source, &[key])
            {
                inherited.to_owned()
            } else {
                value(doc, id, &property)
            };
            items.push(self.field((doc, id, root), "", property, &shown));
        }
        if let Some(base) = &node.base {
            items.push(Item::Buttons {
                base: unquote(base).into(),
                several: false,
            });
        }
        let section = |fold: usize, kind: &str, name: &str, remove: Option<usize>| Item::Section {
            fold,
            title: if self.scripts.contains_key(kind) { kind.into() } else { title_of_kind(kind).into() },
            says: name.into(),
            more: kind.into(),
            is_open: true,
            remove,
        };
        let places: &[(&str, &str)] = if doc.is_3d() {
            &[("position", "(0, 0, 0)"), ("rotation", "(0, 0, 0)"), ("scale", "(1, 1, 1)")]
        } else {
            &[
                ("position", "(0, 0)"),
                ("rotation", "0deg"),
                ("scale", "(1, 1)"),
                ("size", "(40, 40)"),
                ("origin", "center"),
            ]
        };
        items.push(section(usize::MAX, "Transform", "", None));
        for &(key, default) in places {
            let property = Property::new(None, key, default);
            let inline_has = field_value(&node.fields, &doc.source, &[key]).is_some();
            let shown = if !inline_has
                && key != "position"
                && let Some(pd) = prefab_doc.as_ref()
                && !pd.entities.is_empty()
            {
                value(pd, 0, &property)
            } else if key == "size"
                && let Some(size) = self.plain_size.get()
            {
                format!("({}, {})", size.x, size.y)
            } else {
                value(doc, id, &property)
            };
            items.push(self.field((doc, id, root), "", property, &shown));
        }
        if doc.is_3d() {
            let property = Property::new(None, LOADING, "auto");
            let own = field_value(&node.fields, &doc.source, &[LOADING]);
            let given = || field_value(&prefab_root?.fields, &prefab_doc.as_ref()?.source, &[LOADING]);
            let raw = own.or_else(given).unwrap_or("auto");
            items.push(self.field((doc, id, root), "", property, raw));
            let reason = self.cells.as_ref().and_then(|cells| cells.reason(doc, id));
            items.extend(reason.map(|reason| Item::Loads(reason.into())));
        }
        for (i, component) in node.components.iter().enumerate() {
            // Which one it is matters only beside others of its kind.
            let same = node.components.iter().filter(|other| other.kind == component.kind).count();
            let path_stats = (component.kind == crate::engine::path3d::PATH)
                .then(|| crate::engine::path3d::Path::of(doc, id)).flatten().map(|path| {
                    let count = path.places().count();
                    let length = path.line().map_or(0.0, |line| line.length());
                    format!("{count} points · {length:.2} m")
                });
            let name = path_stats.as_deref().unwrap_or(if same > 1 { &*component.name } else { "" });
            items.push(section(i, &component.kind, name, Some(i)));
            let start = items.len();
            let wrong = (component.kind == GROUND).then(|| wrong_layers(node, &doc.source)).flatten();
            if let Some((text, more)) = wrong {
                items.push(Item::Note { text, more });
            }
            // A field keeps its place when it gets a value: those of a known component stand as the component has them.
            let known = schema3d::fields(&component.kind);
            let mut known: Vec<_> = known.iter().flat_map(|fields| fields.iter()).collect();
            // What is in no group stands above the first of them.
            known.sort_by_key(|field| field.name.contains('.'));
            let mut group = None;
            for field in &known {
                let now = field.name.split_once('.').map(|(group, _)| group);
                if now != group {
                    items.extend(now.map(|name| group_line(&component.kind, name)));
                    group = now;
                }
                let written = field_value(&component.fields, &doc.source, &[&field.name]);
                let raw = written.unwrap_or(&field.value);
                items.push(self.field((doc, id, root), &component.kind, known_property(i, &component.kind, field, raw), raw));
            }
            let given = |name: &str| field_value(&component.fields, &doc.source, &[name]);
            for field in &component.fields {
                if known.iter().any(|known| known.name.eq_ignore_ascii_case(&field.name)) {
                    continue;
                }
                let raw =
                    field_value(&component.fields, &doc.source, &[&field.name]).unwrap_or_default();
                let property = self
                    .of_script(Some(i), &component.kind, (&field.name, raw), &given)
                    .unwrap_or_else(|| of_engine(Some(i), &component.kind, &field.name, raw));
                items.push(self.field((doc, id, root), &component.kind, property, raw));
            }
            for (key, raw) in left_out(component, &doc.source) {
                let property = of_engine(Some(i), &component.kind, &key, &raw);
                items.push(self.field((doc, id, root), &component.kind, property, &raw));
            }
            items.extend(self.unwritten((doc, id, root), &component.kind, (Some(i), ""), &given));
            self.arrange(&component.kind, &mut items, start);
            if component.kind == "Mesh3D"
                && ["Animator3D", "Ragdoll3D"].iter().any(|kind| node.component(kind).is_some())
                && let Some(model) = field_value(&component.fields, &doc.source, &["asset"]).map(unquote)
                && !model.is_empty()
            {
                items.push(Item::Rig(model.into()));
            }
            if component.kind == AREA
                && let Some(scene) = field_value(&component.fields, &doc.source, &["scene"]).map(unquote)
                && !scene.is_empty()
            {
                items.push(Item::Area(scene.into()));
            }
            if component.kind == SCATTER {
                items.push(Item::Unpack(i));
            }
        }
        // Inherited prefab components not defined inline on the scene entity: their fields are
        // written as dotted overrides (`<name>.<field>`) onto the instance.
        if let (Some(pd), Some(pr)) = (prefab_doc.as_ref(), prefab_root) {
            for (pi, pcomp) in pr.components.iter().enumerate() {
                let shadowed =
                    node.components.iter().any(|local| local.kind == pcomp.kind && local.name == pcomp.name);
                if shadowed {
                    continue;
                }
                let fold = INHERITED + pi;
                items.push(section(fold, &pcomp.kind, "from the prefab", None));
                let start = items.len();
                let prefix = pcomp.name.as_str();
                let key_of = |name: &str| format!("{prefix}.{name}");
                let own = |name: &str| field_value(&node.fields, &doc.source, &[&key_of(name)]);
                let given = |name: &str| own(name).or_else(|| field_value(&pcomp.fields, &pd.source, &[name]));
                for field in &pcomp.fields {
                    let override_key = key_of(&field.name);
                    let raw = given(&field.name).unwrap_or_default();
                    let property = self
                        .of_script(None, &pcomp.kind, (&override_key, raw), &given)
                        .unwrap_or_else(|| of_engine(None, &pcomp.kind, &override_key, raw));
                    items.push(self.field((doc, id, root), &pcomp.kind, property, raw));
                }
                for (key, default_raw) in left_out(pcomp, &pd.source) {
                    let override_key = key_of(&key);
                    let raw = own(&key).unwrap_or(&default_raw);
                    let property = of_engine(None, &pcomp.kind, &override_key, raw);
                    items.push(self.field((doc, id, root), &pcomp.kind, property, raw));
                }
                // What the prefab leaves open, unless this copy has a value.
                let script = self.scripts.get(&pcomp.kind).into_iter().flat_map(|script| &script.fields);
                let open = |name: &str| field_value(&pcomp.fields, &pd.source, &[name]).is_none();
                for field in script.filter(|field| field.is_given && open(&field.name)) {
                    if let Some(raw) = own(&field.name)
                        && let Some(property) = self.of_script(None, &pcomp.kind, (&key_of(&field.name), raw), &given)
                    {
                        items.push(self.field((doc, id, root), &pcomp.kind, property, raw));
                    }
                }
                items.extend(self.unwritten((doc, id, root), &pcomp.kind, (None, &key_of("")), &given));
                self.arrange(&pcomp.kind, &mut items, start);
            }
        }
        items
    }
}

/// Leaves the lines that every word of `filter` is in, below the name of their part. The words can be in that name too, so the
/// name of a part shows all of it. What stands above the first part is about the whole entity and not a value of it.
pub(super) fn leave_found(items: &mut Vec<Item>, filter: &str) {
    let filter = filter.to_lowercase();
    let (mut part, mut group, mut name) = (None, None, None);
    let mut found = Vec::new();
    for item in items.drain(..) {
        match &item {
            Item::Section { title, more, .. } => {
                name = Some(format!("{title} {more}"));
                (part, group) = (Some(item), None);
            }
            Item::Group { .. } => group = Some(item),
            Item::Field { label, property, .. } => {
                let Some(name) = &name else { continue };
                let said = format!("{name} {label} {}", property.key).to_lowercase();
                if filter.split_whitespace().all(|word| said.contains(word)) {
                    found.extend(part.take());
                    found.extend(group.take());
                    found.push(item);
                }
            }
            _ => {}
        }
    }
    if found.is_empty() {
        found.push(Item::Note { text: "No matching properties", more: "The search covers property names and their components." });
    }
    *items = found;
}

/// Takes out the fields whose `@when` isn't so, and the names of groups that have none left. One stays where that can't
/// be told, as when the chosen differ in what it asks about, and where the game stops without its value.
fn hide(items: &mut Vec<Item>) {
    let is_section = |item: &Item| matches!(item, Item::Section { .. });
    let mut shown = Vec::with_capacity(items.len());
    for lines in items.chunk_by(|_, next| !is_section(next)) {
        let value = |name: &str| {
            lines.iter().find_map(|item| match item {
                Item::Field { property, raw, missing: None, mixed: 0, .. } if last(&property.key) == name => {
                    Some((&**raw, property.words.as_deref()))
                }
                _ => None,
            })
        };
        shown.extend(lines.iter().map(|item| match item {
            Item::Field { when: Some(when), missing, .. } if !missing.is_some_and(|missing| missing.is_wrong) => {
                conditions::holds(when, &value) != Some(false)
            }
            _ => true,
        }));
    }
    let mut keep = shown.iter();
    items.retain(|_| *keep.next().expect("one for each"));
    let mut index = 0;
    let bare: Vec<_> = (0..items.len())
        .map(|at| matches!(items[at], Item::Group { .. }) && !matches!(items.get(at + 1), Some(Item::Field { .. })))
        .collect();
    items.retain(|_| {
        index += 1;
        !bare[index - 1]
    });
}

/// The fields of a 2D component that the inspector shows first when the file leaves them out, with their defaults.
/// Those that the engine has besides stand below them.
fn default_fields(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "Sprite2D" => &[
            ("asset", "\"\""),
            ("tint", "0xffffff"),
            ("tiled", "false"),
            ("sorting_layer", "0"),
            ("order_in_layer", "0"),
            ("blend_mode", "alpha"),
            ("cast_shadows", "false"),
            ("shadow_footprint", "1"),
            ("normal_map", "\"\""),
            ("orm_map", "\"\""),
            ("emissive_map", "\"\""),
            ("roughness", "1"),
            ("metallic", "0"),
            ("normal_strength", "1"),
            ("emissive", "0x000000"),
            ("emissive_strength", "1"),
        ],
        "Camera2D" => &[
            ("viewport", "(1280, 720)"),
            ("zoom", "1"),
            ("active", "true"),
        ],
        "RigidBody2D" => &[
            ("kind", "dynamic"),
            ("mass", "1"),
            ("gravity_scale", "1"),
            ("friction", "0"),
            ("restitution", "0.3"),
            ("linear_damping", "0"),
        ],
        "CharacterBody2D" => &[
            ("size", "(1, 1)"),
            ("max_speed", "90"),
            ("jump_speed", "215"),
            ("gravity_scale", "1"),
            ("top_down", "false"),
        ],
        "Collider2D" => &[
            ("shape", "box"),
            ("size", "(1, 1)"),
            ("offset", "(0, 0)"),
            ("sensor", "false"),
            ("enabled", "true"),
        ],
        "Hitbox2D" | "Hurtbox2D" => &[
            ("shape", "box"),
            ("size", "(1, 1)"),
            ("offset", "(0, 0)"),
            ("active", "true"),
            ("enabled", "true"),
        ],
        "Tilemap2D" => &[
            ("asset", "\"\""),
            ("origin", "(0, 0)"),
            ("opacity", "1"),
            ("collision", "false"),
        ],
        "Light2D" => &[
            ("type", "point"),
            ("range", "128"),
            ("intensity", "1"),
            ("color", "0xffffff"),
            ("height", "48"),
            ("softness", "0"),
            ("bounce", "1"),
            ("cast_shadows", "true"),
            ("enabled", "true"),
        ],
        "ParticleEmitter2D" => &[("rate", "0"), ("lifetime", "2.5"), ("emitting", "true")],
        // Hex has the engine without its sound, so nobody else can tell these.
        "AudioSource2D" => &[
            ("audio", "\"\""),
            ("autoplay", "false"),
            ("loop", "false"),
            ("bus", "effects"),
            ("volume", "1"),
            ("pitch", "1"),
        ],
        "Animator2D" => &[("speed", "1"), ("playing", "true")],
        "CanvasLayer" => &[("layout", "\"\""), ("order", "0"), ("visible", "true"), ("menu", "false")],
        _ => &[],
    }
}

/// What a field `component` leaves out is, as a scene file has it.
pub(super) fn default_value(component: &Component, source: &str, key: &str) -> Option<String> {
    if component.kind.ends_with(pipeline::COMPONENT) {
        return pipeline::default_value(component, source, key);
    }
    // The metalness of a sprite with a map is that of the map.
    if component.kind == "Sprite2D"
        && key == "metallic"
        && field_value(&component.fields, source, &["orm_map"])
            .is_some_and(|raw| !unquote(raw).is_empty())
    {
        return Some("1".into());
    }
    default_fields(&component.kind)
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| (*value).to_owned())
        .or_else(|| schema3d::field(&component.kind, key, |field| field.value.clone()))
}

/// The fields of `component` the inspector shows besides those the file has, with their values.
fn left_out(component: &Component, source: &str) -> Vec<(String, String)> {
    let is_pipeline = component.kind.ends_with(pipeline::COMPONENT);
    let mut keys: Vec<String> = if is_pipeline {
        pipeline::FIELDS.iter().map(|key| (*key).to_owned()).collect()
    } else {
        default_fields(&component.kind).iter().map(|(key, _)| (*key).to_owned()).collect()
    };
    // A 3D component has all of its fields in the inspector already.
    if !is_pipeline && !schema3d::is_solid(&component.kind) {
        let more = schema3d::all_fields(&component.kind);
        let more = more.iter().flat_map(|fields| fields.iter()).map(|field| &field.name);
        let more: Vec<_> = more.filter(|name| !keys.contains(name)).cloned().collect();
        keys.extend(more);
    }
    keys.into_iter()
        .filter(|key| field_value(&component.fields, source, &[key]).is_none())
        .filter_map(|key| default_value(component, source, &key).map(|value| (key, value)))
        .collect()
}

/// The property of a field of a 3D component, which has `raw` or would have it.
pub(super) fn known_property(component: usize, kind: &str, field: &schema3d::Field, raw: &str) -> Property {
    let mut property = Property::new(Some(component), &field.name, raw);
    (property.kind, property.range) = (schema3d::editor(field.kind), None);
    if let Some((range, unit)) = field_measure(kind, &field.name) {
        property.unit = unit;
        // Several numbers, and one that is open, have no place on a slider.
        if range.is_some() && measure(raw).is_some() {
            (property.kind, property.range) = (Kind::Bounded, range.map(|[from, to]| (from as f32, to as f32)));
        }
    }
    property
}

/// The property of a field that a document leaves out.
fn of_engine(component: Option<usize>, kind: &str, key: &str, raw: &str) -> Property {
    let mut property = Property::new(component, key, raw);
    // A word looks like a text where only the engine knows the others.
    if schema3d::choices(kind, own_name(&property)).is_some() {
        property.kind = Kind::Choice;
    }
    property
}

pub(super) fn value(doc: &Document, id: usize, property: &Property) -> String {
    let entity = &doc.entities[id];
    let name = &*property.key;
    if property.component.is_none() && name == "name" {
        return quoted(&entity.name);
    }
    if property.component.is_none() && doc.is_3d() {
        let place = entity.place(&doc.source);
        match name {
            "position" => return triple(place.position),
            "rotation" => return triple(place.rotation),
            "scale" => return triple(place.scale),
            _ => {}
        }
    } else if property.component.is_none() {
        let transform = entity.transform(&doc.source);
        let pair = |v: glam::Vec2| format!("({}, {})", v.x, v.y);
        match name {
            "position" => return pair(transform.position),
            "rotation" => return format!("{}deg", transform.rotation),
            "scale" => return pair(transform.scale),
            "size" => return pair(transform.size),
            "origin" => return origin_near(transform.pivot).0.to_owned(),
            _ => {}
        }
    }
    let component = property.component.and_then(|i| entity.components.get(i));
    let fields = component.map_or(entity.fields.as_slice(), |c| &c.fields);
    field_value(fields, &doc.source, &[name])
        .map(str::to_owned)
        .or_else(|| component.and_then(|component| default_value(component, &doc.source, name)))
        .or_else(|| property.plain.as_deref().map(str::to_owned))
        .unwrap_or_else(|| {
            match name {
                "enabled" => "true",
                TAGS => "[]",
                "layer" => "default",
                LOADING => "auto",
                _ => "\"\"",
            }
            .into()
        })
}

/// What a field such as `sprite.tint` of a copy is in its prefab.
pub(super) fn inherited_from(prefab: &Document, property: &Property) -> Option<String> {
    let (prefix, field) = property.key.split_once('.')?;
    let component = prefab.entities.first()?.components.iter().find(|component| {
        component.name == prefix
    })?;
    field_value(&component.fields, &prefab.source, &[field])
        .map(str::to_owned)
        .or_else(|| default_value(component, &prefab.source, field))
        .or_else(|| property.plain.as_deref().map(str::to_owned))
}

impl Inspector {
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        ctx: &mut Paint<'_>,
        (bounds, below): (Rect, Rect),
        doc: Option<&Document>,
        selected: Option<usize>,
        also: &[usize],
        root: Option<&Path>,
        thumbs: &ThumbCache,
        (pointer, isolated): (Option<Vec2>, bool),
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        ctx.canvas.fill_rect(bounds, t.panel());
        let (Some(doc), Some(id)) = (doc, selected) else {
            NOTHING_SELECTED.paint_at(ctx.canvas, ctx.font, t, below, |_| State::Rest);
            return;
        };
        let items = self.items(doc, id, also, root);
        // The button for another component stands below the last one, and stays in sight when there are many.
        let foot = height::BUTTON + space::EDGE * 2.0;
        let clip = Rect { height: (below.height - foot).max(0.0), ..below };
        self.room.set(clip.height);
        self.rows.set(Some(t.rows()));
        let end = paint_items(ctx, clip, self.scroll, &items, thumbs, (pointer, isolated), hits);
        self.overflow.set((end + self.scroll - clip.bottom()).max(0.0));
        let edge = end.min(clip.bottom()) + space::INNER.min((clip.bottom() - end).max(0.0));
        drawn::rule(ctx.canvas, t, bounds.x, edge, bounds.width);
        let add = Rect::new(bounds.x + space::EDGE, edge + space::EDGE, bounds.width - space::EDGE * 2.0, height::BUTTON);
        let state = State::over(pointer.is_some_and(|point| add.contains(point)));
        drawn::button(ctx.canvas, ctx.font, t, add, Face::text("Add Component").with_icon(Icon::ADD), Variant::Ghost, state);
        ctx.canvas.stroke_rect(add, corner::BUTTON, line::THIN, t.line());
        hits.push(Region::new(add, Hit::AddComponent, "Search components and workspace scripts"));
    }

    fn is_group_open(&self, key: &str) -> bool {
        let kind = key.split_once('.').map_or(key, |(kind, _)| kind);
        self.flipped.contains(key) == STARTS_FOLDED.contains(&kind)
    }

    /// Takes the lines out of the parts and groups that are folded, which say in their own line what is in them.
    fn fold(&self, items: &mut Vec<Item>) {
        let mut kept = Vec::with_capacity(items.len());
        let mut left = std::mem::take(items).into_iter().peekable();
        while let Some(mut item) = left.next() {
            if let Item::Section { fold, says, is_open, .. } = &mut item
                && self.collapsed.contains(fold)
            {
                let lines: Vec<_> = std::iter::from_fn(|| left.next_if(|item| !matches!(item, Item::Section { .. }))).collect();
                let summary = rows::summary(&lines);
                *says = if says.is_empty() { summary.into() } else { format!("{says}, {summary}").into() };
                *is_open = false;
            }
            if let Item::Group { key, says, is_open, .. } = &mut item
                && !self.is_group_open(key)
            {
                // What the component has beside its groups can stand behind the last of them.
                let group = |item: &Item| match item {
                    Item::Field { property, .. } => Some(property.key.rsplit_once('.').map(|(group, _)| group.to_owned())),
                    _ => None,
                };
                let own = left.peek().and_then(group);
                let lines: Vec<_> = std::iter::from_fn(|| left.next_if(|item| own.is_some() && group(item) == own)).collect();
                (*says, *is_open) = (rows::summary(&lines).into(), false);
            }
            kept.push(item);
        }
        *items = kept;
    }
}

/// What is wrong with the layers of a ground, as the engine's `Terrain3D::fault` has it.
fn wrong_layers(node: &Entity, source: &str) -> Option<(&'static str, &'static str)> {
    let layers = node.components.iter().filter(|component| component.kind == "TerrainLayer3D");
    let mut parts: Vec<_> =
        layers.map(|layer| field_value(&layer.fields, source, &["paint"]).map_or("base", |part| part.trim_matches('"'))).collect();
    if !parts.contains(&"base") {
        return Some(("The terrain has only a base layer", "Unpainted areas are gray without a second layer"));
    }
    let count = parts.len();
    parts.sort_unstable();
    parts.dedup();
    let twice = parts.len() < count;
    twice.then_some(("Two layers use the same mask channel", "Only the first one is rendered. Select another channel for the second."))
}

#[cfg(test)]
pub(super) fn wrong_layers_of(doc: &Document, id: usize) -> Option<&'static str> {
    wrong_layers(&doc.entities[id], &doc.source).map(|(text, _)| text)
}

/// The parts of `(a, b)` or `[a, b, c, d]`, without collecting them.
pub(super) fn parts(raw: &str) -> impl Iterator<Item = &str> {
    raw.trim_matches(['(', ')', '[', ']'])
        .split(',')
        .map(str::trim)
}

#[cfg(test)]
mod inherited_tests {
    use horizon_ui::lists::middle_cut;

    use super::*;
    use horizon_ui::look::text;

    #[test]
    fn a_prefab_field_without_an_override_has_the_prefabs_value() {
        let root = std::env::temp_dir().join(format!("hex-inherited-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let prefab = root.join("prefabs").join("hero.prefab.hor");
        std::fs::write(
            &prefab,
            "prefab 2d\nentity Hero {\n    Mover controller {\n        jump_velocity: 420,\n    },\n}\n",
        )
        .unwrap();
        let scene = |body: &str| {
            let source = format!(
                "scene 2d\nentity Player: prefabs.hero {{\n    position: (0, 0),\n{body}}}\n"
            );
            Document::parse(root.join("a.scene.hor"), source).unwrap()
        };
        let property = Property::new(None, "controller.jump_velocity", "420");

        let mut bases = Bases::default();
        let base = bases.of(&scene(""), 0, Some(&root)).expect("the prefab");
        assert_eq!(inherited_from(base, &property).as_deref(), Some("420"));
        let own = scene("    controller.jump_velocity: 300,\n");
        assert_eq!(value(&own, 0, &property), "300");

        let _ = std::fs::remove_file(prefab);
        let _ = std::fs::remove_dir(root.join("prefabs"));
        let _ = std::fs::remove_dir(root);
    }

    /// Every component of the engine's world that has a skeleton to edit, by the name it has in a scene.
    #[test]
    fn a_model_with_bones_has_a_button_for_its_rig() {
        for (beside, wanted) in [("Animator3D animator {},", 1), ("Ragdoll3D ragdoll {},", 1), ("", 0)] {
            let source = format!("scene 3d\nentity Hero {{\n    Mesh3D mesh {{ asset: \"models/hero.glb\" }},\n    {beside}\n}}\n");
            let doc = Document::parse(std::env::temp_dir().join("hex-rig-button.scene.hor"), source).unwrap();
            assert!(schema3d::field("Mesh3D", "asset", |_| ()).is_some(), "the engine calls it something else");
            let items = Inspector::default().items(&doc, 0, &[], None);
            let rigs = items.iter().filter(|item| matches!(item, Item::Rig(model) if &**model == "models/hero.glb"));
            assert_eq!(rigs.count(), wanted, "{beside}");
        }
    }

    #[test]
    fn a_group_folds_and_says_what_is_set_in_it() {
        let source = "scene 3d
entity Hero {
    Mesh3D mesh { asset: \"models/hero.glb\" },
    SoftMotion3D soft { amount: 0.75, belly: { cover: 0.5 } },
    Environment3D environment { fog: { density: 0.02 } },
}
";
        let doc = Document::parse(std::env::temp_dir().join("hex-groups.scene.hor"), source.into()).unwrap();
        let has = |items: &[Item], wanted: &str| items.iter().any(|item| matches!(item, Item::Field { property, .. } if &*property.key == wanted));
        let group = |items: &[Item], wanted: &str| {
            items.iter().find_map(|item| match item {
                Item::Group { key, says, is_open, .. } if &**key == wanted => Some((says.to_string(), *is_open)),
                _ => None,
            })
        };
        let mut inspector = Inspector::default();
        let items = inspector.items(&doc, 0, &[], None);
        // Many groups of the same fields are folded at first, and what is in no group isn't.
        assert!(has(&items, "amount") && !has(&items, "belly.cover") && has(&items, "fog.density"));
        assert_eq!(group(&items, "SoftMotion3D.chest"), Some(("Default".into(), false)));
        let (says, _) = group(&items, "SoftMotion3D.belly").unwrap();
        assert!(says.starts_with("Cover "), "{says}");

        inspector.flipped = ["SoftMotion3D.belly".into(), "Environment3D.fog".into()].into();
        let items = inspector.items(&doc, 0, &[], None);
        assert!(has(&items, "belly.cover") && has(&items, "belly.amount") && !has(&items, "chest.cover") && !has(&items, "fog.density"));
        assert!(group(&items, "SoftMotion3D.belly").unwrap().1 && !group(&items, "Environment3D.fog").unwrap().1);
        assert!(has(&items, "wind.strength"));

        // A search finds what is folded.
        inspector.filter = "cover".into();
        assert!(has(&inspector.items(&doc, 0, &[], None), "chest.cover"));
    }

    #[test]
    fn an_area_and_the_reason_for_loading_have_their_lines() {
        let source = "scene 3d
entity Harbor { position: (900, 0, 0), Area3D area {} }
entity Rock { position: (-900, 0, 0), PrototypeBlock3D block {} }
";
        let (planned, mut doc) = super::super::cells::tests::planned(source, "");
        doc.write_field(0, Some(0), "scene", "\"scenes/Harbor.scene.hor\"".into()).unwrap();
        let inspector = Inspector { cells: Some(Arc::new(planned)), ..Inspector::default() };
        let items = |id| inspector.items(&doc, id, &[], None);
        assert!(items(0).iter().any(|item| matches!(item, Item::Area(scene) if &**scene == "scenes/Harbor.scene.hor")));
        assert!(items(1).iter().any(|item| matches!(item, Item::Loads(reason) if reason.says == "Near, static object")));
        let has_loading = |item: &Item| matches!(item, Item::Field { property, .. } if &*property.key == LOADING);
        assert!(items(1).iter().any(has_loading));
    }

    #[test]
    fn a_2d_component_has_the_fields_and_defaults_of_the_engine() {
        use super::super::document::COMPONENTS;
        let (mut compared, mut differ) = (0, vec![]);
        for kind in COMPONENTS {
            for (key, value) in default_fields(kind) {
                let Some(engine) = schema3d::field(kind, key, |field| field.value.clone()) else { continue };
                compared += 1;
                if engine != *value {
                    differ.push(format!("{kind}.{key}: {value}, the engine has {engine}"));
                }
            }
        }
        assert!(compared > 40, "{compared}");
        assert!(differ.is_empty(), "{}", differ.join("\n"));

        // One that can't be read back would have no fields here, and nobody would hear of it.
        let registry = horizon::assets2d::Registry::standard();
        let flat = registry.components().into_iter().filter(|component| !component.short_name.ends_with("3D"));
        let mut unread = vec![];
        for component in flat.map(|component| component.full_name) {
            let has_fields = registry.properties(&component).is_some_and(|properties| !properties.is_empty());
            if has_fields && schema3d::all_fields(&component).is_none_or(|fields| fields.is_empty()) {
                unread.push(component);
            }
        }
        assert!(unread.is_empty(), "{unread:?}");

        let source = "scene 2d\nentity A {\n    Light2D lamp {\n        type: spot,\n    },\n    Camera2D view {},\n}\n";
        let document = Document::parse("A.scene.hor".into(), source.into()).unwrap();
        let of = |at: usize| left_out(&document.entities[0].components[at], &document.source);
        let has = |fields: &[(String, String)], key: &str| fields.iter().filter(|(name, _)| name == key).count();
        let (lamp, view) = (of(0), of(1));
        // Without these a spot light can't be aimed and a camera can't be made to follow softly.
        assert_eq!(["type", "range", "direction", "outer_angle"].map(|key| has(&lamp, key)), [0, 1, 1, 1], "{lamp:?}");
        assert_eq!(["zoom", "damping", "deadzone"].map(|key| has(&view, key)), [1, 1, 1], "{view:?}");
        assert_eq!(of_engine(Some(0), "RigidBody2D", "kind", "dynamic").kind, Kind::Choice);
    }

    /// A game refuses a document for one wrong name or for quotes too many, so its own reader looks at every field the
    /// inspector can write, with every word it offers.
    #[test]
    fn the_game_takes_whatever_the_inspector_writes() {
        use super::super::{document::COMPONENTS, pipeline};
        use horizon::assets2d::{Registry, SceneSpec};

        let mut registry = Registry::standard();
        registry.set_layers(["hero".to_owned()]);
        let (mut written, mut wrong) = (0, vec![]);
        let mut look = |document: &Document, what: &str| {
            written += 1;
            match SceneSpec::parse(&document.source) {
                Err(error) => wrong.push(format!("{what}: {error}")),
                Ok(scene) => {
                    let mut report = scene.apply(&mut horizon::scene::World::new(), &registry);
                    // Hex has the engine without its sound, and a map without a file is none.
                    report.unknown_components.retain(|kind| kind != "AudioSource2D");
                    report.failures.retain(|_| !what.starts_with("Tilemap2D"));
                    if !report.is_clean() {
                        wrong.push(format!("{what}: {report:?}"));
                    }
                }
            }
        };
        let solid = schema3d::components();
        let kinds = COMPONENTS.iter().map(|kind| (*kind, false)).chain(solid.iter().map(|kind| (&**kind, true)));
        for (kind, solid) in kinds {
            let head = if solid { "scene 3d" } else { "scene 2d" };
            let mut document = Document::parse("A.scene.hor".into(), format!("{head}\nentity A {{\n}}\n")).unwrap();
            document.add_component(0, kind).unwrap();
            look(&document, kind);
            let mut fields = left_out(&document.entities[0].components[0], &document.source);
            let known = schema3d::fields(kind);
            fields.extend(known.iter().flat_map(|known| known.iter()).map(|field| (field.name.clone(), field.value.clone())));
            for (key, value) in fields {
                let words: Vec<String> = match (choices(kind, &key), schema3d::choices(kind, &key)) {
                    (Some(words), _) | (_, Some(words)) => words.iter().map(|word| (*word).to_owned()).collect(),
                    _ if kind == pipeline::COMPONENT => {
                        pipeline::choices(&key).into_iter().flatten().map(|(_, word)| word).collect()
                    }
                    _ => vec![],
                };
                for value in std::iter::once(value).chain(words) {
                    let mut document = document.clone();
                    document.write_field(0, Some(0), &key, value.clone()).unwrap();
                    look(&document, &format!("{kind}.{key}: {value}"));
                }
            }
        }
        for head in ["scene 2d", "scene 3d"] {
            let mut document = Document::parse("A.scene.hor".into(), format!("{head}\nentity A {{\n}}\n")).unwrap();
            let loading = horizon::assets2d::Loading::NAMES.iter().map(|(name, _)| (LOADING, *name)).filter(|_| head == "scene 3d");
            let all = [("tags", "[hero, night]"), ("layer", "hero"), ("enabled", "false"), ("locked", "true")];
            for (key, value) in all.into_iter().chain(loading) {
                document.write_field(0, None, key, value.to_owned()).unwrap();
                look(&document, &format!("{head} {key}"));
            }
        }
        assert!(wrong.is_empty(), "{} of {written}\n{}", wrong.len(), wrong.join("\n"));
        assert!(written > 300, "{written}");
    }

    /// The pane is 352 pixels wide until somebody pulls at it, and all fields of the environment stand in it.
    #[test]
    fn the_column_of_labels_fits_the_longest_and_leaves_room_for_the_values() {
        let font = horizon_graphics::Font::default();
        let source = "scene 3d\nentity Sky {\n    Environment3D environment {},\n}\n";
        let doc = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let inspector = Inspector::default();
        let items = inspector.items(&doc, 0, &[], None);
        let labels: Vec<_> = items.iter().filter_map(|item| if let Item::Field { label, .. } = item { Some(label.clone()) } else { None }).collect();
        assert!(labels.iter().any(|label| &**label == "Ambient occlusion"), "{labels:?}");
        let row = 352.0 - space::EDGE * 2.0;
        let column = rows::label_column(&font, &items, row);
        assert!(column <= row * 0.46);
        for label in &labels {
            assert_eq!(middle_cut(&font, label, text::NAME, column - space::NEAR), &**label, "in {column} pixels");
        }
        // A longer one than half of the row is shortened with an ellipsis, as all texts of Horizon UI are.
        let long = "A field with a name that nobody can read in a dock";
        assert!(middle_cut(&font, long, text::NAME, column - space::NEAR).contains('…'));
        assert_eq!(rows::label_column(&font, &[], row), 128.0);
    }
}


#[cfg(test)]
mod room_tests {
    use super::*;

    #[test]
    fn the_rooms_group_uses_square_metres_and_respects_the_filter() {
        let text = "scene 3d\nentity House { FloorPlan3D plan {} }\n";
        let document = Document::parse("House.scene.hor".into(), text.into()).unwrap();
        let mut inspector = Inspector::default();
        inspector.rooms.replace(Some(vec![("Kitchen".into(), 12.3)].into()));
        let rooms = inspector.items(&document, 0, &[], None);
        assert!(rooms.iter().any(|item| matches!(item, Item::Group { name, .. } if &**name == "Rooms")));
        assert!(rooms.iter().any(|item| matches!(item, Item::Room { area, .. } if &**area == "12.3 m²")));
        inspector.filter = "thickness".into();
        assert!(!inspector.items(&document, 0, &[], None).iter().any(|item| matches!(item, Item::Room { .. })));
    }
}
