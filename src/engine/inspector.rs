use std::sync::LazyLock;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use glam::Vec2;
use horizon::components3d::{PlantPaint, field_help};
use horizon::ui::EmptyState;
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_ui::Paint;
use horizon_ui::lists::middle_cut;

use super::color_popover::{curve_points, paint_curve};
use super::conditions;
use super::together::{self, Bases};
use super::document::{
    Component, Document, Entity, SchemaField, Script, field_value, measure, origin_near, quoted, triple, unquote,
};
use super::ground3d::GROUND;
use super::tags::{self, TAGS};
use super::thumbs::{self, ThumbCache};
use super::{Hit, Region, environment3d, label, pill, pipeline, prefabs, schema3d};

/// How long what the disk said about the prefab of the selection is taken as it was.
const RECHECK: Duration = Duration::from_millis(250);

static NOTHING_SELECTED: LazyLock<EmptyState> = LazyLock::new(|| {
    EmptyState::new(
        "inspect",
        "Nothing selected",
        "Select an entity in the view or the scene tree.",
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

/// `value` as a slider from one end of `range` to the other gives it: with no more digits than a pixel of it makes a difference.
pub(super) fn even(value: f32, range: (f32, f32), whole: bool) -> f32 {
    /// About how long a slider is.
    const PIXELS: f32 = 200.0;
    let grain = if whole { 0 } else { ((range.1 - range.0).abs().max(1e-6) / PIXELS).log10().floor() as i32 };
    // Through a whole power of ten, so that 0.3 stays 0.3.
    let steps = 10_f32.powi(grain.abs());
    if grain < 0 { (value * steps).round() / steps } else { (value / steps).round() * steps }
}

/// The slider of a bounded field inside its box.
pub(super) fn slider(field: Rect) -> Rect {
    Rect::new(
        field.x + 8.0,
        field.center().y - 2.0,
        (field.width - 60.0).max(8.0),
        4.0,
    )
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
    pub unit: &'static str,
    /// What the script has for it while no document has a value.
    pub plain: Option<Rc<str>>,
    /// The cases of the enum it is one of.
    pub words: Option<Rc<[String]>>,
}

impl Property {
    pub fn new(component: Option<usize>, key: &str, value: &str) -> Self {
        // Only an entity has tags. A script can have a field of that name.
        let kind = if component.is_none() && key == TAGS { Kind::Tags } else { classify(key, value) };
        Self {
            entity: None,
            component,
            key: key.into(),
            kind,
            range: (kind == Kind::Bounded).then(|| range(key)),
            unit: "",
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
    matches!(last(key), "gi_rays" | "gi_bounces")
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
    last(key).ends_with("_map")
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
    ) || is_map(key)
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
pub(super) enum Item {
    /// The composed picture of the prefab the selection is or instances.
    Preview {
        path: Rc<Path>,
        name: Rc<str>,
    },
    Buttons {
        base: Rc<str>,
        /// Only what can be done with several at once.
        several: bool,
    },
    /// How many are chosen, with their names at the pointer.
    Heading {
        text: Rc<str>,
        names: Rc<str>,
    },
    Section {
        fold: usize,
        title: Rc<str>,
        remove: Option<usize>,
    },
    /// A line of text, with more of it at the pointer.
    Note {
        text: &'static str,
        more: &'static str,
    },
    /// The name of a group of parameters, above the first of them.
    Group(Rc<str>),
    /// Opens the rig of this model, below the mesh of an entity that moves its bones.
    Rig(Rc<str>),
    /// One of the large controls of the tab Environment.
    Control(environment3d::Control),
    Field {
        property: Property,
        label: Rc<str>,
        /// The value as the document writes it.
        raw: Rc<str>,
        hint: Rc<str>,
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

impl Item {
    /// From its top to that of the next one.
    fn height(&self) -> f32 {
        match self {
            Self::Preview { .. } => 46.0,
            Self::Buttons { .. } | Self::Field { .. } | Self::Rig(_) => 30.0,
            Self::Section { .. } => 29.0,
            Self::Heading { .. } => 28.0,
            Self::Note { .. } | Self::Group(_) => 24.0,
            Self::Control(control) => control.height(),
        }
    }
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
            text: "Given later",
            more: "The behaviour has no value of its own for this. Write one here, or give it with `spawn` or in the scene.",
            is_wrong: false,
        },
        Some(scene) if is_for(scene) => Missing {
            text: "From change_scene",
            more: "The behaviour has no value of its own for this. `change_scene` gives it, or write one here.",
            is_wrong: false,
        },
        Some(_) => Missing {
            text: "Needs a value",
            more: "The behaviour has no value of its own for this, so the game stops here. Write one.",
            is_wrong: true,
        },
    }
}

/// Whether nobody has given this number and the engine leaves it open, which a file says as `null`.
pub(super) fn is_open(property: &Property, raw: &str) -> bool {
    matches!(property.kind, Kind::Number | Kind::Bounded) && raw.trim() == "null"
}

/// What holds in place of a number that is open. The help of the field says more.
fn left_open(key: &str) -> Missing {
    let text = match last(key) {
        "time_of_day" => "Sun of the scene",
        "lod_error" | "triangle_budget" | "lod_distance" => "From quality",
        "focal_length" => "From field of view",
        "aperture" => "All is sharp",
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
    stamps: Vec<(PathBuf, Option<SystemTime>)>,
    checked: Instant,
    plain_size: Option<Vec2>,
    items: Rc<[Item]>,
}

#[derive(Default)]
pub(super) struct Inspector {
    /// The size of the chosen entity where the file has none.
    pub plain_size: Cell<Option<Vec2>>,
    pub collapsed: HashSet<usize>,
    pub scroll: f32,
    /// How far the properties went past the bottom when they were last painted.
    pub overflow: Cell<f32>,
    /// How much of the properties there was room for.
    room: Cell<f32>,
    /// The components and behaviours of the project's scripts by their names.
    pub scripts: HashMap<String, Rc<Script>>,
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
    match name {
        "rotation" => return "Rotation (\u{b0})".into(),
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
        let height = |items: &[Item]| items.iter().map(Item::height).sum::<f32>();
        let top = height(&items[..first]);
        let bottom = top + height(&items[first..=first + count]);
        // One that is taller than the pane starts at its top.
        self.scroll = self.scroll.max(bottom - self.room.get()).min(top).max(0.0);
    }

    fn items(&self, doc: &Document, id: usize, also: &[usize], root: Option<&Path>) -> Rc<[Item]> {
        let mut built = self.built.borrow_mut();
        if let Some(built) = built.as_mut()
            && built.revision == doc.revision()
            && built.id == id
            && built.also == also
            && built.root.as_deref() == root
            && built.collapsed == self.collapsed
            && built.plain_size == self.plain_size.get()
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
        let items: Rc<[Item]> = items.into();
        *built = Some(Built {
            revision: doc.revision(),
            id,
            also: also.to_vec(),
            root: root.map(Path::to_path_buf),
            collapsed: self.collapsed.clone(),
            stamps,
            checked: Instant::now(),
            plain_size: self.plain_size.get(),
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
        let overridden =
            node.base.is_some() && field_value(fields, &doc.source, &[&*property.key]).is_some();
        let label = match title_of(&property.key) {
            // The value says itself what it is counted in.
            title if raw.ends_with("deg") => title.trim_end_matches(" (\u{b0})").to_owned(),
            title => title,
        };
        let missing = is_open(&property, raw).then(|| left_open(&property.key));
        let action = match property.kind {
            _ if missing.is_some() => "",
            Kind::Number | Kind::Bounded | Kind::Pair | Kind::Triple | Kind::Rect => {
                " \u{b7} drag to adjust, double-click to enter"
            }
            Kind::Color => " \u{b7} click to pick, double-click to enter hex",
            Kind::Curve => " \u{b7} click or F9 to shape, double-click to enter",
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
            None => field_help(kind, name).unwrap_or_default(),
        };
        let gap = if help.is_empty() { "" } else { "\n" };
        let now = missing.map_or_else(|| raw.to_owned(), |_| "not set \u{b7} click to enter a number".to_owned());
        Item::Field {
            hint: format!("{help}{gap}{}: {now}{action}", property.key).into(),
            label: label.into(),
            raw: raw.into(),
            overridden,
            picture,
            property,
            missing,
            mixed: 0,
            when: declared.and_then(|field| field.when.clone()),
        }
    }

    /// The property of a field that a script declares.
    fn of_script(&self, component: Option<usize>, key: &str, value: &str, field: &SchemaField) -> Property {
        let mut property = Property::new(component, key, value);
        property.words = self.enums.iter().find(|(name, ..)| *name == field.of).map(|(_, words, _)| Rc::clone(words));
        property.kind = if property.words.is_some() { Kind::Choice } else { editor(field, key, value) };
        property.range = (property.kind == Kind::Bounded).then(|| range(key));
        if let Some(range) = field.range {
            (property.kind, property.range) = (Kind::Bounded, Some(range));
        }
        property.plain = Some(field.value.as_str().into());
        property
    }

    fn script_field(&self, kind: &str, name: &str) -> Option<&SchemaField> {
        self.scripts.get(kind)?.fields.iter().find(|field| field.name == name)
    }

    /// What a field of a script is when a scene doesn't say it. `None` for one that a scene has to say.
    pub fn script_default(&self, kind: &str, name: &str) -> Option<String> {
        self.script_field(kind, name).filter(|field| !field.is_needed).map(|field| field.value.clone())
    }

    /// The fields of a script that nobody has `written`, with their defaults. `property` makes the property of one.
    fn unwritten(
        &self,
        (doc, id, root): (&Document, usize, Option<&Path>),
        kind: &str,
        written: &dyn Fn(&str) -> bool,
        property: &dyn Fn(&SchemaField) -> Property,
    ) -> Vec<Item> {
        let Some(script) = self.scripts.get(kind) else { return vec![] };
        let fields = script.fields.iter().filter(|field| field.is_given && !written(&field.name));
        let item = |field: &SchemaField| {
            let mut item = self.field((doc, id, root), kind, property(field), &field.value);
            if let Item::Field { missing, hint, .. } = &mut item
                && field.is_needed
            {
                let without = self::missing(doc, script.target.as_deref());
                *missing = Some(without);
                *hint = format!("{}\n{hint}", without.more).into();
            }
            item
        };
        fields.map(item).collect()
    }

    /// Puts the fields of a component of a script, which are the lines from `start` on, in the order of the script and
    /// under the names of their groups. What the script doesn't have comes first.
    fn arrange(&self, kind: &str, items: &mut Vec<Item>, start: usize) {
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
                items.extend(now.map(|name| Item::Group(Rc::clone(name))));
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
        let (text, names) = together::heading(doc, id, &others);
        let mut shared = vec![Item::Heading { text, names }];
        let mut is_shared = true;
        for mut item in items {
            match &mut item {
                Item::Heading { .. } | Item::Preview { .. } | Item::Rig(_) | Item::Control(_) => continue,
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
                            let [has, differs] = [&**raw, "different values"].map(|now| format!("{}: {now}", property.key));
                            *hint = hint.replacen(&has, &differs, 1).into();
                        }
                    }
                }
                Item::Note { .. } | Item::Group(_) | Item::Field { .. } => {}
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
        if let Some(path) = prefab_path.as_ref().or(own) {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .trim_end_matches(".prefab.hor")
                .to_owned();
            items.push(Item::Preview {
                path: path.as_path().into(),
                name: name.into(),
            });
        }
        for (key, raw) in [
            ("enabled", "true"),
            ("name", "\"\""),
            (TAGS, "[]"),
            ("layer", "default"),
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
        let section = |fold: usize, name: &str, remove: Option<usize>| Item::Section {
            fold,
            title: format!(
                "{} {name}",
                if self.collapsed.contains(&fold) {
                    "\u{203a}"
                } else {
                    "\u{2304}"
                }
            )
            .into(),
            remove,
        };
        let (title, places): (_, &[(&str, &str)]) = if doc.is_3d() {
            (
                "Transform3D",
                &[
                    ("position", "(0, 0, 0)"),
                    ("rotation", "(0, 0, 0)"),
                    ("scale", "(1, 1, 1)"),
                ],
            )
        } else {
            (
                "Transform2D",
                &[
                    ("position", "(0, 0)"),
                    ("rotation", "0deg"),
                    ("scale", "(1, 1)"),
                    ("size", "(40, 40)"),
                    ("origin", "center"),
                ],
            )
        };
        items.push(section(usize::MAX, title, None));
        if !self.collapsed.contains(&usize::MAX) {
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
        }
        for (i, component) in node.components.iter().enumerate() {
            items.push(section(i, &component.kind, Some(i)));
            if self.collapsed.contains(&i) {
                continue;
            }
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
                    items.extend(now.map(|name| Item::Group(environment3d::title(name).into())));
                    group = now;
                }
                let written = field_value(&component.fields, &doc.source, &[&field.name]);
                let raw = written.unwrap_or(&field.value);
                items.push(self.field((doc, id, root), &component.kind, known_property(i, &component.kind, field, raw), raw));
            }
            for field in &component.fields {
                if known.iter().any(|known| known.name.eq_ignore_ascii_case(&field.name)) {
                    continue;
                }
                let raw =
                    field_value(&component.fields, &doc.source, &[&field.name]).unwrap_or_default();
                let property = match self.script_field(&component.kind, &field.name) {
                    Some(known) => self.of_script(Some(i), &field.name, raw, known),
                    None => of_engine(Some(i), &component.kind, &field.name, raw),
                };
                items.push(self.field((doc, id, root), &component.kind, property, raw));
            }
            for (key, raw) in left_out(component, &doc.source) {
                let property = of_engine(Some(i), &component.kind, &key, &raw);
                items.push(self.field((doc, id, root), &component.kind, property, &raw));
            }
            let written = |name: &str| field_value(&component.fields, &doc.source, &[name]).is_some();
            items.extend(self.unwritten((doc, id, root), &component.kind, &written, &|field| {
                self.of_script(Some(i), &field.name, &field.value, field)
            }));
            self.arrange(&component.kind, &mut items, start);
            if component.kind == "Mesh3D"
                && ["Animator3D", "Ragdoll3D"].iter().any(|kind| node.component(kind).is_some())
                && let Some(model) = field_value(&component.fields, &doc.source, &["asset"]).map(unquote)
                && !model.is_empty()
            {
                items.push(Item::Rig(model.into()));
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
                let title = format!("{} \u{b7} {} (prefab)", pcomp.kind, pcomp.name);
                items.push(section(fold, &title, None));
                if self.collapsed.contains(&fold) {
                    continue;
                }
                let start = items.len();
                let prefix = pcomp.name.as_str();
                for field in &pcomp.fields {
                    let override_key = format!("{prefix}.{}", field.name);
                    let raw = field_value(&node.fields, &doc.source, &[&override_key])
                        .or_else(|| field_value(&pcomp.fields, &pd.source, &[&field.name]))
                        .unwrap_or_default();
                    let property = match self.script_field(&pcomp.kind, &field.name) {
                        Some(known) => self.of_script(None, &override_key, raw, known),
                        None => of_engine(None, &pcomp.kind, &override_key, raw),
                    };
                    items.push(self.field((doc, id, root), &pcomp.kind, property, raw));
                }
                for (key, default_raw) in left_out(pcomp, &pd.source) {
                    let override_key = format!("{prefix}.{key}");
                    let raw = field_value(&node.fields, &doc.source, &[&override_key]).unwrap_or(&default_raw);
                    let property = of_engine(None, &pcomp.kind, &override_key, raw);
                    items.push(self.field((doc, id, root), &pcomp.kind, property, raw));
                }
                // What the prefab leaves open, unless this copy has a value.
                let key_of = |name: &str| format!("{prefix}.{name}");
                let own = |name: &str| field_value(&node.fields, &doc.source, &[&key_of(name)]);
                let script = self.scripts.get(&pcomp.kind).into_iter().flat_map(|script| &script.fields);
                let open = |name: &str| field_value(&pcomp.fields, &pd.source, &[name]).is_none();
                for field in script.filter(|field| field.is_given && open(&field.name)) {
                    if let Some(raw) = own(&field.name) {
                        let property = self.of_script(None, &key_of(&field.name), raw, field);
                        items.push(self.field((doc, id, root), &pcomp.kind, property, raw));
                    }
                }
                let written = |name: &str| !open(name) || own(name).is_some();
                items.extend(self.unwritten((doc, id, root), &pcomp.kind, &written, &|field| {
                    self.of_script(None, &key_of(&field.name), &field.value, field)
                }));
                self.arrange(&pcomp.kind, &mut items, start);
            }
        }
        items
    }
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
        .map(|at| matches!(items[at], Item::Group(_)) && !matches!(items.get(at + 1), Some(Item::Field { .. })))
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
    if let Some((range, unit)) = environment3d::shown(kind, &field.name).filter(|_| measure(raw).is_some()) {
        (property.kind, property.range, property.unit) = (Kind::Bounded, Some(range), unit);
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
        bounds: Rect,
        doc: Option<&Document>,
        selected: Option<usize>,
        also: &[usize],
        root: Option<&Path>,
        thumbs: &ThumbCache,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        ctx.canvas.fill_rect(bounds, t.surface);
        label(
            ctx.canvas,
            ctx.font,
            "Inspector",
            bounds.x + 12.0,
            bounds.y + 9.0,
            t.text,
        );
        let (Some(doc), Some(id)) = (doc, selected) else {
            let area = Rect::new(
                bounds.x,
                bounds.y + 35.0,
                bounds.width,
                (bounds.height - 35.0).max(0.0),
            );
            NOTHING_SELECTED.paint_at(ctx.canvas, ctx.font, t, area, false, ctx.scale);
            return;
        };
        let items = self.items(doc, id, also, root);
        let clip = Rect::new(
            bounds.x,
            bounds.y + 35.0,
            bounds.width,
            (bounds.height - 74.0).max(0.0),
        );
        self.room.set(clip.height);
        let end = paint_items(ctx, clip, self.scroll, &items, thumbs, hits);
        self.overflow
            .set((end + self.scroll - clip.bottom()).max(0.0));
        let add = Rect::new(
            bounds.x + 9.0,
            bounds.bottom() - 33.0,
            bounds.width - 18.0,
            26.0,
        );
        pill(ctx, add, "+ Add Component", false);
        hits.push(Region::new(
            add,
            Hit::AddComponent,
            "Search components and workspace scripts",
        ));
    }
}

/// How wide the labels of these lines are in a row of this width. The longest one fits, and what stands beside it keeps more than
/// half of the row.
fn label_column(font: &horizon_graphics::Font, items: &[Item], row: f32) -> f32 {
    let labels = items.iter().filter_map(|item| match item {
        Item::Field { label, .. } => Some(font.measure(label, 13.0).x),
        _ => None,
    });
    (labels.fold(0.0, f32::max) + 9.0).ceil().clamp((row * 0.4).min(116.0), row * 0.46)
}

/// Paints lines below each other in `clip`, `scroll` further up. Answers with where the last one ends.
pub(super) fn paint_items(
    ctx: &mut Paint<'_>,
    clip: Rect,
    scroll: f32,
    items: &[Item],
    thumbs: &ThumbCache,
    hits: &mut Vec<Region>,
) -> f32 {
    let t = ctx.theme;
    let mut end = clip.y - scroll;
    let font = ctx.font;
    let label_width = label_column(font, items, clip.width - 18.0);
    ctx.canvas.clipped(clip, |canvas| {
        for item in items.iter() {
            let y = end;
            end += item.height();
            match item {
                Item::Preview { path, name } => {
                    let picture = Rect::new(clip.x + 9.0, y, 40.0, 40.0);
                    if !picture.intersects(clip) {
                        continue;
                    }
                    let thumb = thumbs.get(path);
                    thumbs::paint(canvas, t, font, picture, &thumb, path, true, 1.0);
                    let x = picture.right() + 10.0;
                    label(canvas, font, name, x, picture.y + 4.0, t.text);
                    label(
                        canvas,
                        font,
                        "Prefab",
                        x,
                        picture.y + 22.0,
                        t.readable_muted(),
                    );
                }
                Item::Heading { text, names } => {
                    let row = Rect::new(clip.x + 8.0, y, clip.width - 16.0, 24.0);
                    let after = row.x + 12.0 + font.measure(text, 13.0).x;
                    canvas.clipped(row, |canvas| {
                        label(canvas, font, text, row.x + 4.0, row.y + 3.0, t.text);
                        label(canvas, font, names, after, row.y + 3.0, t.readable_muted());
                    });
                    if let Some(rect) = row.intersection(clip) {
                        hits.push(Region::new(rect, Hit::Note, Rc::clone(names)));
                    }
                }
                Item::Buttons { base, several } => {
                    let width = (clip.width - 16.0) / 3.0;
                    // Several can't all be opened or be what their prefab becomes.
                    let skipped = if *several { 2 } else { 0 };
                    for (i, (hit, text)) in [
                        (Hit::OpenPrefab, "Open"),
                        (Hit::ApplyPrefab, "Apply"),
                        (Hit::RevertPrefab, "Revert"),
                    ]
                    .into_iter()
                    .skip(skipped)
                    .enumerate()
                    {
                        let rect =
                            Rect::new(clip.x + 8.0 + i as f32 * width, y, width - 3.0, 25.0);
                        canvas.rounded_rect(rect, 4.0, t.raised());
                        label(canvas, font, text, rect.x + 5.0, rect.y + 4.0, t.text);
                        if let Some(rect) = rect.intersection(clip) {
                            hits.push(Region::new(rect, hit, Rc::clone(base)));
                        }
                    }
                }
                Item::Rig(model) => {
                    let rect = Rect::new(clip.x + 9.0, y, clip.width - 18.0, 25.0);
                    canvas.rounded_rect(rect, 4.0, t.raised());
                    label(canvas, font, "Edit Rig", rect.x + 8.0, rect.y + 4.0, t.text);
                    if let Some(rect) = rect.intersection(clip) {
                        let hint = "Bone mapping, ragdoll colliders and joint limits of the model";
                        hits.push(Region::new(rect, Hit::EditRig(model.to_string()), hint));
                    }
                }
                Item::Control(control) => {
                    let area = Rect::new(clip.x + 9.0, y, clip.width - 18.0, control.height() - 6.0);
                    if area.intersects(clip) {
                        control.paint(canvas, font, t, area, clip, hits);
                    }
                }
                Item::Section {
                    fold,
                    title,
                    remove,
                } => {
                    let card = Rect::new(clip.x + 8.0, y, clip.width - 16.0, 26.0);
                    canvas.rounded_rect(card, 4.0, t.raised());
                    canvas.clipped(card, |canvas| {
                        label(canvas, font, title, card.x + 6.0, card.y + 5.0, t.text)
                    });
                    if let Some(r) = card.intersection(clip) {
                        hits.push(Region::new(
                            r,
                            Hit::FoldComponent(*fold),
                            "Collapse or expand component",
                        ));
                    }
                    if let Some(index) = *remove {
                        let remove = Rect::new(card.right() - 23.0, card.y, 22.0, card.height);
                        label(
                            canvas,
                            font,
                            "\u{d7}",
                            remove.x + 5.0,
                            remove.y + 5.0,
                            t.readable_muted(),
                        );
                        if let Some(r) = remove.intersection(clip) {
                            hits.push(Region::new(
                                r,
                                Hit::RemoveComponent(index),
                                "Remove component",
                            ));
                        }
                    }
                }
                Item::Note { text, more } => {
                    let row = Rect::new(clip.x + 8.0, y, clip.width - 16.0, 22.0);
                    label(canvas, font, text, row.x + 6.0, row.y + 3.0, t.readable_muted());
                    if let Some(rect) = row.intersection(clip) {
                        hits.push(Region::new(rect, Hit::Note, *more));
                    }
                }
                Item::Group(name) => {
                    let row = Rect::new(clip.x + 9.0, y, clip.width - 18.0, 22.0);
                    let ink = t.readable_muted();
                    canvas.clipped(row, |canvas| label(canvas, font, name, row.x + 3.0, row.y + 4.0, ink));
                    let x = row.x + 13.0 + font.measure(name, 13.0).x;
                    if x < row.right() {
                        canvas.fill_rect(Rect::new(x, row.y + 12.0, row.right() - x, 1.0), t.raised());
                    }
                }
                Item::Field {
                    property,
                    label: name,
                    raw,
                    hint,
                    overridden,
                    picture,
                    missing,
                    mixed,
                    when: _,
                } => {
                    let row = Rect::new(clip.x + 9.0, y, clip.width - 18.0, 27.0);
                    if !row.intersects(clip) {
                        continue;
                    }
                    let label_area = Rect::new(row.x, row.y, label_width - 4.0, row.height);
                    let name = middle_cut(font, name, 13.0, label_area.width - 3.0);
                    label(canvas, font, &name, row.x + 3.0, row.y + 5.0, t.text);
                    let field = Rect::new(
                        row.x + label_width,
                        row.y + 1.0,
                        row.width - label_width,
                        24.0,
                    );
                    canvas.rounded_rect(field, 4.0, t.sunken());
                    if *overridden {
                        canvas.fill_rect(
                            Rect::new(row.x - 4.0, row.y + 1.0, 3.0, 23.0),
                            t.accent,
                        );
                    }
                    let mut chips = vec![];
                    if property.kind == Kind::Tags {
                        chips = tags::paint(canvas, font, t, field, raw);
                    } else if let Some(missing) = missing {
                        let ink = if missing.is_wrong { t.warning() } else { t.readable_muted() };
                        canvas.clipped(field, |canvas| {
                            label(canvas, font, missing.text, field.x + 6.0, field.y + 4.0, ink)
                        });
                    } else {
                        paint_value(
                            canvas,
                            font,
                            t,
                            field,
                            property,
                            raw,
                            *mixed,
                            picture.as_deref(),
                            thumbs,
                        );
                    }
                    if let Some(rect) = label_area.intersection(clip) {
                        hits.push(Region::new(rect, Hit::Note, Rc::clone(hint)));
                    }
                    if let Some(rect) = field.intersection(clip) {
                        hits.push(Region::new(
                            rect,
                            Hit::Property(property.clone()),
                            Rc::clone(hint),
                        ));
                    }
                    // Each chip has a cross of its own over the field.
                    for (cross, tag) in chips {
                        if let Some(rect) = cross.intersection(clip) {
                            hits.push(Region::new(rect, Hit::TakeTag(tag.clone()), format!("Take {tag} away")));
                        }
                    }
                }
            }
        }
    });
    end
}

/// What is wrong with the layers of a ground, as the engine's `Terrain3D::fault` has it.
fn wrong_layers(node: &Entity, source: &str) -> Option<(&'static str, &'static str)> {
    let layers = node.components.iter().filter(|component| component.kind == "TerrainLayer3D");
    let mut parts: Vec<_> =
        layers.map(|layer| field_value(&layer.fields, source, &["paint"]).map_or("base", |part| part.trim_matches('"'))).collect();
    if !parts.contains(&"base") {
        return Some(("No layer lies on the base", "Without one the ground is grey where nothing is painted."));
    }
    let count = parts.len();
    parts.sort_unstable();
    parts.dedup();
    let twice = parts.len() < count;
    twice.then_some(("Two layers have the same paint", "Only the first of them is drawn. Choose another paint for the other."))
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

/// What stands in a field for values that differ.
const DIFFERENT: &str = "\u{2013}";

/// What a field shows inside its box.
#[allow(clippy::too_many_arguments)]
fn paint_value(
    canvas: &mut Canvas,
    font: &horizon_graphics::Font,
    t: &horizon_ui::Theme,
    field: Rect,
    property: &Property,
    raw: &str,
    mixed: u8,
    picture: Option<&Path>,
    thumbs: &ThumbCache,
) {
    match property.kind {
        Kind::Toggle => {
            let track = Rect::new(field.x + 4.0, field.y + 3.0, 34.0, 18.0);
            let on = raw == "true" && mixed == 0;
            canvas.rounded_rect(track, 9.0, if on { t.accent } else { t.raised() });
            let x = if mixed != 0 {
                track.center().x
            } else if on {
                track.right() - 9.0
            } else {
                track.x + 9.0
            };
            canvas.circle(
                Vec2::new(x, track.center().y),
                6.5,
                if on { t.on_accent } else { t.text },
            );
        }
        Kind::Pair | Kind::Triple | Kind::Rect => {
            let count = property.kind.axes().unwrap_or(2);
            let titles = if property.kind == Kind::Triple {
                ["X", "Y", "Z", ""]
            } else {
                ["X", "Y", "W", "H"]
            };
            let width = field.width / count as f32;
            let mut values = parts(raw);
            for (axis, title) in titles.into_iter().take(count).enumerate() {
                let cell = Rect::new(
                    field.x + axis as f32 * width,
                    field.y,
                    width - 2.0,
                    field.height,
                );
                if axis > 0 {
                    canvas.fill_rect(
                        Rect::new(cell.x - 1.0, cell.y + 2.0, 1.0, cell.height - 4.0),
                        t.hairline(),
                    );
                }
                // The colours of the viewport's axes.
                let ink = match title {
                    "X" => t.danger,
                    "Y" => t.success,
                    "Z" => t.accent_text(),
                    _ => t.readable_muted(),
                };
                let value = values.next().unwrap_or("0");
                let value = if mixed & 1 << axis == 0 { value } else { DIFFERENT };
                canvas.clipped(cell, |canvas| {
                    label(canvas, font, title, cell.x + 4.0, cell.y + 4.0, ink);
                    label(canvas, font, value, cell.x + 17.0, cell.y + 4.0, t.text);
                });
            }
        }
        // A slider has one place for all, so there is none while they differ.
        Kind::Bounded if property.range.is_some() && mixed != 0 => {
            let bar = slider(field);
            canvas.rounded_rect(bar, 2.0, t.raised());
            label(canvas, font, DIFFERENT, bar.right() + 10.0, field.y + 4.0, t.text);
        }
        Kind::Bounded if property.range.is_some() => {
            let (minimum, maximum) = property.range.unwrap_or((0.0, 1.0));
            let value = measure(raw).map_or(minimum, |(value, _)| value);
            let value = ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0);
            let bar = slider(field);
            canvas.rounded_rect(bar, 2.0, t.raised());
            canvas.rounded_rect(
                Rect::new(bar.x, bar.y, bar.width * value, bar.height),
                2.0,
                t.accent,
            );
            canvas.circle(
                Vec2::new(bar.x + bar.width * value, bar.center().y),
                4.0,
                t.accent,
            );
            canvas.clipped(field, |canvas| {
                let x = bar.right() + 10.0;
                label(canvas, font, raw, x, field.y + 4.0, t.text);
                // Where there is no room for both the number stands alone.
                let behind = x + font.measure(raw, 13.0).x + 3.0;
                if !property.unit.is_empty() && behind + font.measure(property.unit, 11.0).x <= field.right() - 2.0 {
                    canvas.text(font, property.unit, Vec2::new(behind, field.y + 6.0), 11.0, t.readable_muted());
                }
            });
        }
        _ => {
            let mut x = field.x + 6.0;
            if property.kind == Kind::Curve && mixed == 0 {
                let plot = Rect::new(x, field.y + 3.0, 30.0, 18.0);
                canvas.rounded_rect(plot, 2.0, t.raised());
                paint_curve(canvas, plot.expand(-2.0), curve_points(raw), t.accent);
                x += 37.0;
            }
            if property.kind == Kind::Color && mixed == 0 {
                let color = prefabs::parse_tint(raw).unwrap_or(t.accent);
                let swatch = Rect::new(x, field.y + 4.0, 16.0, 16.0);
                if color.a < 1.0 {
                    thumbs::checkerboard(canvas, t, swatch);
                }
                canvas.rounded_rect(swatch, 3.0, color);
                x += 23.0;
            }
            if let Some(path) = picture {
                let area = Rect::new(field.x + 2.0, field.y + 2.0, 20.0, 20.0);
                let thumb = thumbs.get(path);
                thumbs::paint(canvas, t, font, area, &thumb, path, true, 1.0);
                x = area.right() + 6.0;
            }
            // The clips and bones of a model come as a list too.
            let of_a_model = property.component.is_some() && matches!(&*property.key, "clip" | "blend" | "bone" | "left" | "right");
            let painted = property.component.is_some() && &*property.key == PAINTED;
            let chevron = matches!(property.kind, Kind::Choice | Kind::Reference) || of_a_model || painted;
            let end = field.right() - if chevron { 20.0 } else { 2.0 };
            let said;
            let text = match raw.trim_matches('"') {
                _ if mixed != 0 => DIFFERENT,
                "" if painted => "Nothing painted yet",
                text if painted => {
                    said = match PlantPaint::read(text).map(|paint| paint.touched()) {
                        Some(1) => "1 cell painted".to_owned(),
                        Some(count) => format!("{count} cells painted"),
                        None => "Can't be read".to_owned(),
                    };
                    &said
                }
                text => text,
            };
            let room = Rect::new(x, field.y, (end - x).max(0.0), field.height);
            // A path too long for its box loses its start, never its file name.
            let over = font.measure(text, 13.0).x - room.width;
            let cut = property.kind == Kind::Reference && over > 0.0;
            canvas.clipped(room, |canvas| {
                label(
                    canvas,
                    font,
                    text,
                    if cut { x - over } else { x },
                    field.y + 4.0,
                    t.text,
                );
                if cut {
                    canvas.fill_rect(Rect::new(x, field.y + 2.0, 14.0, 20.0), t.sunken());
                    label(
                        canvas,
                        font,
                        "\u{2026}",
                        x,
                        field.y + 4.0,
                        t.readable_muted(),
                    );
                }
            });
            if chevron {
                label(
                    canvas,
                    font,
                    "\u{2304}",
                    field.right() - 14.0,
                    field.y + 4.0,
                    t.readable_muted(),
                );
            }
        }
    }
}

#[cfg(test)]
mod inherited_tests {
    use super::*;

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
            for (key, value) in [("tags", "[hero, night]"), ("layer", "hero"), ("enabled", "false"), ("locked", "true")] {
                document.write_field(0, None, key, value.to_owned()).unwrap();
                look(&document, &format!("{head} {key}"));
            }
        }
        assert!(wrong.is_empty(), "{} of {written}\n{}", wrong.len(), wrong.join("\n"));
        assert!(written > 300, "{written}");
    }

    /// The dock is about 290 pixels wide, and all fields of the environment stand in it.
    #[test]
    fn the_column_of_labels_fits_the_longest_and_leaves_room_for_the_values() {
        let font = horizon_graphics::Font::default();
        let source = "scene 3d\nentity Sky {\n    Environment3D environment {},\n}\n";
        let doc = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let inspector = Inspector::default();
        let items = inspector.items(&doc, 0, &[], None);
        let labels: Vec<_> = items.iter().filter_map(|item| if let Item::Field { label, .. } = item { Some(label.clone()) } else { None }).collect();
        assert!(labels.iter().any(|label| &**label == "Ambient occlusion"), "{labels:?}");
        let row = 272.0;
        let column = label_column(&font, &items, row);
        assert!(column <= row * 0.46);
        for label in &labels {
            assert_eq!(middle_cut(&font, label, 13.0, column - 7.0), &**label, "in {column} pixels");
        }
        // A longer one than half of the row is shortened with dots.
        let long = "A field with a name that nobody can read in a dock";
        assert!(middle_cut(&font, long, 13.0, column - 7.0).contains("..."));
        assert_eq!(label_column(&font, &[], row), row * 0.4);
    }
}
