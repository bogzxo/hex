//! The dialog that makes a kind of marker or changes one: its name, its icon and color, and the values that each place
//! has. It writes a `component` with a `@marker` into a script, and shows what it writes. In a script that somebody wrote
//! by hand it touches only what was changed. The kinds that most games need come with a behaviour that makes them work.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec2;
use hidl_compiler::markers::{self, ICONS, Shape};
use hidl_syntax::{Ast, NodeId, NodeKind};
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{EventCtx, Paint, Theme};

use super::document::{FileChange, instance_name, script_enums};
use super::markers3d::{COLORS, color_of, paint_disc, paint_glyph};
use super::project_names::{What, why_no_name, with_tag};
use super::typing::{Field, Looks, Typed};
use super::{EngineWorkspaceView, Hint, Hit, Region};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, control, corner, height, icon, line, space, text};

/// The script that new kinds go into.
const FILE: &str = "scripts/Markers.hor";
const PANEL: Vec2 = Vec2::new(920.0, 680.0);
/// How far a step of the wheel goes.
const WHEEL: f32 = 28.0;
/// How high a line of the script is in the dialog, and the most of the room below the icons that the script takes.
const CODE: f32 = 18.0;
const CODE_SHARE: f32 = 0.45;
/// The names of the fields above, and the field with the name of the kind.
const WORDS: f32 = 84.0;
const NAME: f32 = 230.0;
/// The place of an icon or a color to choose, and how many icons stand in a line.
const CELL: f32 = 30.0;
const IN_A_LINE: usize = 16;
/// Where the columns of the values begin, as a share of the width. What is behind them is for the buttons of a line.
const COLUMNS: [f32; 5] = [0.0, 0.17, 0.315, 0.45, 0.65];
const BUTTONS: f32 = 68.0;

/// What makes the ready kinds work. A name in double braces is what the dialog calls the kind or one of its values.
const RULES: [&str; 4] = [
    include_str!("markers/PlayerStart.hor"),
    include_str!("markers/KillZone.hor"),
    include_str!("markers/SoundPlace.hor"),
    include_str!("markers/Checkpoint.hor"),
];
/// What two of them have in common. It stands in the script once.
const SHARED: &str = "/// The checkpoint that whoever plays has passed last.\nvar last_checkpoint: Entity? = null;\n\n";
/// The tag of whoever plays, which these scripts ask for.
const PLAYER: &str = "player";

/// What a value is, as the dialog says it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Type {
    Number,
    Whole,
    YesNo,
    Text,
    OneOf,
    Color,
    /// A file of one of the kinds that `@asset` has.
    File(&'static str),
    /// Something the dialog has no word for. It stays as the script has it.
    Other(String),
}

const TYPES: [(Type, &str); 10] = [
    (Type::Number, "Number"),
    (Type::Whole, "Integer"),
    (Type::YesNo, "Boolean"),
    (Type::Text, "Text"),
    (Type::OneOf, "Choice"),
    (Type::Color, "Color"),
    (Type::File("model"), "Model"),
    (Type::File("texture"), "Texture"),
    (Type::File("sound"), "Sound"),
    (Type::File("prefab"), "Prefab"),
];

impl Type {
    fn is_called(&self) -> &str {
        match self {
            Self::Other(ty) => ty,
            known => TYPES.iter().find(|(ty, _)| ty == known).map_or("Text", |(_, name)| name),
        }
    }

    /// What a new value begins with.
    fn begins(&self) -> &'static str {
        match self {
            Self::Number | Self::Whole => "0",
            Self::YesNo => "false",
            Self::Color => "0xFFFFFF",
            Self::Text | Self::File(_) | Self::OneOf | Self::Other(_) => "",
        }
    }

    fn is_number(&self) -> bool {
        matches!(self, Self::Number | Self::Whole)
    }
}

/// A value that each place of the kind has.
#[derive(Clone, Debug, PartialEq)]
struct Value {
    /// What the script calls it by now. A new one has none.
    was: Option<String>,
    name: String,
    ty: Type,
    /// What it is where nobody writes it. Texts have no quotes here.
    usual: String,
    low: String,
    high: String,
    /// The words of one of several, with commas.
    choices: String,
    /// The enum with these words.
    of: String,
    hint: String,
    /// The annotations that the dialog has no place for.
    notes: Vec<String>,
    /// What the script of a ready kind asks for with it. Nothing for any other.
    role: &'static str,
}

impl Value {
    fn new(name: &str, ty: Type, usual: &str, hint: &str) -> Self {
        Self {
            was: None,
            name: name.into(),
            ty,
            usual: usual.into(),
            low: String::new(),
            high: String::new(),
            choices: String::new(),
            of: String::new(),
            hint: hint.into(),
            notes: vec![],
            role: "",
        }
    }

    fn words(&self) -> Vec<String> {
        self.choices.split(',').map(str::trim).filter(|word| !word.is_empty()).map(str::to_owned).collect()
    }

    /// The value as a script declares it, without the comma behind it. It has the name it is known by until the whole
    /// project gets the new one.
    fn declared(&self) -> String {
        let mut out = String::new();
        for line in self.hint.lines().map(str::trim).filter(|line| !line.is_empty()) {
            out.push_str(&format!("    /// {line}\n"));
        }
        out.push_str("    ");
        for note in &self.notes {
            out.push_str(&format!("{note} "));
        }
        if let Type::File(kind) = self.ty {
            out.push_str(&format!("@asset(\"{kind}\") "));
        }
        let ty = match &self.ty {
            Type::Number => "float",
            Type::Whole => "int",
            Type::YesNo => "bool",
            Type::Text | Type::File(_) => "text",
            Type::Color => "color",
            Type::OneOf => &self.of,
            Type::Other(ty) => ty,
        };
        let usual = self.usual.trim();
        let usual = match &self.ty {
            Type::Text | Type::File(_) => format!("\"{}\"", self.usual.replace('\\', "\\\\").replace('"', "\\\"")),
            Type::OneOf if usual.is_empty() => self.words().first().cloned().unwrap_or_default(),
            Type::Other(_) => usual.to_owned(),
            ty if usual.is_empty() => ty.begins().to_owned(),
            _ => usual.to_owned(),
        };
        out.push_str(&format!("{}: {ty}", self.was.as_ref().unwrap_or(&self.name)));
        if self.ty.is_number() && !self.low.trim().is_empty() {
            out.push_str(&format!(" in {} to {}", self.low.trim(), self.high.trim()));
        }
        if !usual.is_empty() {
            out.push_str(&format!(" = {usual}"));
        }
        out
    }
}

/// All that a kind says of itself.
#[derive(Clone, Debug, PartialEq)]
struct Kind {
    name: String,
    about: String,
    icon: usize,
    color: u32,
    shape: Shape,
    values: Vec<Value>,
    /// Which of the values has to have one place for each thing that it can be.
    each: Option<usize>,
}

impl Kind {
    fn empty() -> Self {
        Self { name: String::new(), about: String::new(), icon: 4, color: COLORS[0].1, shape: Shape::Point, values: vec![], each: None }
    }

    /// The kinds that most games need, to begin with.
    fn ready(which: usize) -> Self {
        let one_of = |name: &str, choices: &str, hint: &str| Value { choices: choices.into(), ..Value::new(name, Type::OneOf, "", hint) };
        let ranged = |name: &str, ty: Type, usual: &str, (low, high): (&str, &str), hint: &str| {
            Value { low: low.into(), high: high.into(), ..Value::new(name, ty, usual, hint) }
        };
        let kind = |name: &str, about: &str, icon: &str, color: usize, shape, values| Self {
            name: name.into(),
            about: about.into(),
            icon: ICONS.iter().position(|one| *one == icon).unwrap_or(0),
            color: COLORS[color].1,
            shape,
            values,
            each: None,
        };
        match which {
            0 => {
                let who = Value::new("who", Type::File("prefab"), "", "What begins here with the scene. Empty if a script decides.");
                let values = vec![one_of("team", "red, blue", "Whose place it is."), Value { role: "who", ..who }];
                Self { each: Some(0), ..kind("PlayerStart", "Where somebody starts, and which way they look.", "person", 0, Shape::Figure, values) }
            }
            1 => kind("KillZone", "Whoever comes in here is out.", "danger", 2, Shape::Volume, vec![]),
            2 => {
                let every = ranged("every", Type::Number, "8", ("1", "600"), "About how many seconds until it is heard again.");
                let file = Value::new("file", Type::File("sound"), "", "What is heard here.");
                let values = vec![Value { role: "file", ..file }, Value { role: "every", ..every }];
                kind("SoundPlace", "Where a sound is heard now and then.", "sound", 6, Shape::Point, values)
            }
            _ => {
                let order = ranged("order", Type::Whole, "1", ("1", "99"), "They are passed in this order.");
                let values = vec![Value { role: "order", ..order }];
                kind("Checkpoint", "Where one goes on after losing.", "signpost", 3, Shape::Volume, values)
            }
        }
    }

    fn marker(&self) -> String {
        let shape = match self.shape {
            Shape::Point => "",
            Shape::Figure => ", shape: figure",
            Shape::Volume => ", shape: volume",
        };
        format!("@marker(icon: {}, color: 0x{:06X}{shape})", ICONS[self.icon], self.color)
    }

    fn needs(&self) -> Option<String> {
        let value = self.values.get(self.each?)?;
        Some(format!("@needs(each: {})", value.was.as_ref().unwrap_or(&value.name)))
    }

    /// The whole declaration of a new one, with the enums of its values.
    fn declared(&self, enums: &BTreeMap<String, Vec<String>>) -> String {
        let mut out = String::new();
        for value in self.values.iter().filter(|value| value.ty == Type::OneOf && !enums.contains_key(&value.of)) {
            out.push_str(&format!("enum {} {{ {} }}\n\n", value.of, value.words().join(", ")));
        }
        for line in self.about.lines().map(str::trim).filter(|line| !line.is_empty()) {
            out.push_str(&format!("/// {line}\n"));
        }
        out.push_str(&self.marker());
        out.push('\n');
        if let Some(needs) = self.needs() {
            out.push_str(&needs);
            out.push('\n');
        }
        out.push_str(&format!("component {} {{", self.name));
        for value in &self.values {
            out.push_str(&format!("\n{},", value.declared()));
        }
        out.push_str(if self.values.is_empty() { "}\n" } else { "\n}\n" });
        out
    }
}

/// `text` as the formatter has it, if `before` was already.
fn as_formatted(before: &str, after: String) -> String {
    let formatted = |text: &str| {
        let parsed = hidl_syntax::parse(text, hidl_syntax::ParseOptions { retain_trivia: true });
        parsed.errors.is_empty().then(|| hidl_syntax::format(&parsed.ast))
    };
    if formatted(before).as_deref() != Some(before) {
        return after;
    }
    formatted(&after).unwrap_or(after)
}

/// The beginning of the `///` lines above a declaration, or of its own line without any.
fn with_notes(source: &str, start: usize) -> usize {
    let mut from = source[..start].rfind('\n').map_or(0, |at| at + 1);
    if !source[from..start].trim().is_empty() {
        return start;
    }
    while from > 0 {
        let above = source[..from - 1].rfind('\n').map_or(0, |at| at + 1);
        if !source[above..from].trim_start().starts_with("///") {
            break;
        }
        from = above;
    }
    from
}

/// What the `///` lines in a range say.
fn notes_in(source: &str, range: Range<usize>) -> String {
    let lines = source[range].lines().filter_map(|line| line.trim().strip_prefix("///"));
    lines.map(str::trim).collect::<Vec<_>>().join("\n")
}

/// Where a kind stands in its script.
struct Declared {
    ast: Arc<Ast>,
    node: NodeId,
}

impl Declared {
    fn find(source: &str, name: &str) -> Option<Self> {
        let parsed = hidl_syntax::parse(source, Default::default());
        if !parsed.errors.is_empty() {
            return None;
        }
        let ast = parsed.ast;
        let word = |span: Option<hidl_syntax::Span>| span.and_then(|span| span.text(ast.source()));
        let node = ast.nodes.iter().position(|node| {
            node.kind == NodeKind::Shape && word(node.operator) == Some("component") && word(node.name) == Some(name)
        })?;
        Some(Self { node, ast })
    }

    fn range(&self, id: NodeId) -> Range<usize> {
        let span = self.ast.nodes[id].span;
        span.start..span.end
    }

    fn below(&self, id: NodeId, kind: NodeKind) -> Vec<NodeId> {
        let children = self.ast.nodes[id].children.iter().copied();
        children.filter(|&id| self.ast.nodes[id].kind == kind).collect()
    }

    fn annotation(&self, id: NodeId, name: &str) -> Option<Range<usize>> {
        let notes = self.below(id, NodeKind::Annotation).into_iter().map(|id| self.range(id));
        let is_it = |range: &Range<usize>| {
            let text = self.ast.source()[range.clone()].trim_start_matches('@').trim_start();
            text.strip_prefix(name).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        };
        notes.into_iter().find(is_it)
    }

    /// The fields with their whole place: from their first `///` to the comma behind them.
    fn fields(&self) -> Vec<(NodeId, Range<usize>)> {
        let source = self.ast.source();
        let fields = self.below(self.node, NodeKind::Field).into_iter();
        fields
            .map(|id| {
                let range = self.range(id);
                (id, with_notes(source, range.start)..range.end)
            })
            .collect()
    }
}

/// Reads a kind out of the script it is in.
fn read(source: &str, name: &str, enums: &BTreeMap<String, Vec<String>>) -> Option<Kind> {
    let declared = Declared::find(source, name)?;
    let known = markers::kinds(&declared.ast, enums).into_iter().find(|kind| kind.name == name)?;
    let start = declared.range(declared.node).start;
    let mut values = vec![];
    for (id, whole) in declared.fields() {
        let node = &declared.ast.nodes[id];
        let field = node.name?;
        let rest = source[field.end..node.span.end].trim_start().strip_prefix(':')?;
        let (ty, usual) = rest.split_once('=').map_or((rest.trim(), ""), |(ty, usual)| (ty.trim(), usual.trim()));
        let mut value = Value::new(field.text(source)?, Type::Other(ty.into()), usual, &notes_in(source, whole.start..node.span.start));
        value.was = Some(value.name.clone());
        // Another range, such as one with an open end, has no boxes in the dialog and stays a part of the type.
        let ends = ty.split_once(" in ").and_then(|(ty, ends)| Some((ty.trim(), ends.split_once(" to ")?)));
        let ty = match ends {
            Some((number @ ("float" | "int"), (low, high))) => {
                (value.low, value.high) = (low.trim().into(), high.trim().into());
                number
            }
            _ => ty,
        };
        let mut file = None;
        for note in declared.below(id, NodeKind::Annotation) {
            let text = &source[declared.range(note)];
            let inside = |name: &str| text.strip_prefix(name)?.trim().strip_prefix('(')?.strip_suffix(')');
            if let Some(kind) = inside("@asset") {
                let kind = kind.trim().trim_matches('"');
                file = TYPES.iter().map(|(ty, _)| ty).find(|ty| matches!(ty, Type::File(one) if *one == kind)).cloned();
                if file.is_none() {
                    value.notes.push(text.to_owned());
                }
            } else {
                value.notes.push(text.to_owned());
            }
        }
        value.ty = match ty {
            "float" => Type::Number,
            "int" => Type::Whole,
            "bool" => Type::YesNo,
            "text" => file.unwrap_or(Type::Text),
            "color" => Type::Color,
            ty if enums.contains_key(ty) => {
                (value.of, value.choices) = (ty.to_owned(), enums[ty].join(", "));
                Type::OneOf
            }
            ty => Type::Other(ty.to_owned()),
        };
        // A default that is worked out has no place in a box for a text.
        match value.ty {
            Type::Text | Type::File(_) => match usual.strip_prefix('"').and_then(|text| text.strip_suffix('"')) {
                Some(text) => value.usual = text.replace("\\\"", "\"").replace("\\\\", "\\"),
                None if usual.is_empty() => {}
                None => value.ty = Type::Other(ty.to_owned()),
            },
            Type::OneOf => value.usual = usual.rsplit('.').next().unwrap_or_default().to_owned(),
            _ => {}
        }
        values.push(value);
    }
    let each = known.needs.as_ref().and_then(|needs| values.iter().position(|value| value.name == needs.field));
    Some(Kind {
        name: name.into(),
        about: notes_in(source, with_notes(source, start)..start),
        icon: ICONS.iter().position(|one| *one == known.marker.icon)?,
        color: known.marker.color,
        shape: known.marker.shape,
        values,
        each,
    })
}

/// The script with what is different in `new`. Everything keeps the name it had.
fn patched(source: &str, old: &Kind, new: &Kind, enums: &BTreeMap<String, Vec<String>>) -> Option<String> {
    let declared = Declared::find(source, &old.name)?;
    let whole = declared.range(declared.node);
    let mut changes: Vec<(Range<usize>, String)> = vec![];
    if old.about != new.about {
        let lines = new.about.lines().map(str::trim).filter(|line| !line.is_empty()).map(|line| format!("/// {line}\n"));
        changes.push((with_notes(source, whole.start)..whole.start, lines.collect()));
    }
    let marker = declared.annotation(declared.node, "marker")?;
    if old.marker() != new.marker() {
        changes.push((marker.clone(), new.marker()));
    }
    let needs = declared.annotation(declared.node, "needs");
    if old.needs() != new.needs() {
        match (needs, new.needs()) {
            (Some(at), Some(needs)) => changes.push((at, needs)),
            (Some(at), None) => {
                // With the line or the blank it leaves behind.
                let gap = source[at.end..].len() - source[at.end..].trim_start().len();
                changes.push((at.start..at.end + gap, String::new()));
            }
            (None, Some(needs)) => changes.push((marker.end..marker.end, format!("\n{needs}"))),
            (None, None) => {}
        }
    }
    let fields = declared.fields();
    let of = |name: &str| old.values.iter().position(|value| value.was.as_deref() == Some(name)).map(|at| (at, &fields[at].1));
    for value in &new.values {
        let Some((at, range)) = value.was.as_deref().and_then(of) else { continue };
        let renamed = Value { name: old.values[at].name.clone(), ..value.clone() };
        if renamed != old.values[at] {
            changes.push((range.clone(), value.declared()));
        }
    }
    for (at, value) in old.values.iter().enumerate() {
        if !new.values.iter().any(|other| other.was == value.was) {
            let range = fields[at].1.clone();
            let behind = source[range.end..].trim_start();
            let mut end = if behind.starts_with([',', ';']) { source.len() - behind.len() + 1 } else { range.end };
            let line = source[end..].find('\n').map_or(source.len(), |at| end + at + 1);
            if source[end..line].trim().is_empty() {
                end = line;
            }
            changes.push((range.start..end, String::new()));
        }
    }
    let added: Vec<_> = new.values.iter().filter(|value| value.was.is_none()).collect();
    if !added.is_empty() {
        let close = whole.start + source[whole.clone()].rfind('}')?;
        let inside = source[..close].trim_end();
        let comma = if inside.ends_with([',', ';', '{']) { "" } else { "," };
        let lines: String = added.iter().map(|value| format!("\n{},", value.declared())).collect();
        changes.push((inside.len()..close, format!("{comma}{lines}\n")));
    }
    let mut made: Vec<&str> = vec![];
    for value in new.values.iter().filter(|value| value.ty == Type::OneOf) {
        if made.contains(&value.of.as_str()) {
            continue;
        }
        made.push(&value.of);
        let words = value.words();
        match enums.get(&value.of) {
            Some(there) if *there == words => {}
            Some(_) => {
                // The words of an enum in this script are changed where they stand.
                let ast = &declared.ast;
                let node = ast.nodes.iter().find(|node| {
                    node.kind == NodeKind::Enum && node.name.and_then(|name| name.text(source)) == Some(&value.of)
                })?;
                let (from, to) = (node.name?.end, node.span.end);
                changes.push((from..to, format!(" {{ {} }}", words.join(", "))));
            }
            None => changes.push((whole.end..whole.end, format!("\n\nenum {} {{ {} }}", value.of, words.join(", ")))),
        }
    }
    changes.sort_by_key(|(range, _)| (range.start, range.end));
    let (mut out, mut from) = (String::new(), 0);
    for (range, text) in changes {
        if range.start < from {
            return None;
        }
        out.push_str(&source[from..range.start]);
        out.push_str(&text);
        from = range.end;
    }
    out.push_str(&source[from..]);
    Some(as_formatted(source, out))
}

/// A box of the dialog that takes text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Spot {
    Name,
    About,
    Value(usize, Part),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    Name,
    Usual,
    Low,
    High,
    Choices,
    Hint,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Press {
    /// The dialog itself, and all that is behind it.
    Nothing,
    Close,
    Ready(usize),
    /// Whether the behaviour of a ready kind goes along.
    Rule,
    Type(Spot),
    Icon(usize),
    Color(usize),
    Shape(Shape),
    /// The list of what a value can be.
    Types(usize),
    Is(usize, usize),
    Each(usize),
    YesNo(usize),
    Remove(usize),
    Add,
    Write,
}

pub(super) struct KindDialog {
    /// The kind as its script has it, with that script. Nothing for a new one.
    old: Option<(Kind, PathBuf, String)>,
    kind: Kind,
    /// The enums of the project, and those that a file other than the kind's own declares.
    enums: BTreeMap<String, Vec<String>>,
    /// The ready kind it began with, and whether the script of that one goes along.
    ready: Option<(usize, bool)>,
    /// The field that is typed in, what is in it, and where it was drawn.
    typing: Option<Spot>,
    field: Field,
    typed: Cell<Option<Typed>>,
    types: Option<usize>,
    fault: Option<String>,
    scroll: f32,
    over: Cell<f32>,
    /// The same two for the script that is shown, and where it is.
    code_scroll: f32,
    code_over: Cell<f32>,
    code: Cell<Rect>,
}

impl KindDialog {
    fn new(kind: Kind, old: Option<(Kind, PathBuf, String)>, enums: BTreeMap<String, Vec<String>>) -> Self {
        Self {
            old,
            field: Field::new(kind.name.clone()),
            kind,
            enums,
            ready: None,
            typing: Some(Spot::Name),
            typed: Cell::new(None),
            types: None,
            fault: None,
            scroll: 0.0,
            over: Cell::new(0.0),
            code_scroll: 0.0,
            code_over: Cell::new(0.0),
            code: Cell::new(Rect::ZERO),
        }
    }

    /// Takes one of the ready kinds in the place of what is there.
    fn begin_with(&mut self, which: usize) {
        self.kind = Kind::ready(which);
        self.ready = Some((which, true));
        self.fault = None;
        self.type_in(Some(Spot::Name));
        self.name_enums();
    }

    /// Goes to another field, or out of all of them.
    fn type_in(&mut self, spot: Option<Spot>) {
        let text = spot.and_then(|spot| self.text(spot)).map(|text| text.clone());
        self.typing = spot.filter(|_| text.is_some());
        self.field = Field::new(text.unwrap_or_default());
        self.typed.set(None);
    }

    /// The behaviour that goes along, with the names that the kind and its values have by now. There is none if a value
    /// that it asks for is gone.
    fn rule(&self) -> Option<String> {
        let (which, _) = self.ready.filter(|(_, goes_along)| *goes_along)?;
        let name = &self.kind.name;
        let mut text = RULES[which].replace("{{Kind}}", name).replace("{{kind}}", &instance_name(name, &[]));
        for value in self.kind.values.iter().filter(|value| !value.role.is_empty()) {
            text = text.replace(&format!("{{{{{}}}}}", value.role), &value.name);
        }
        (!text.contains("{{")).then_some(text)
    }

    /// The declaration of a new kind with the behaviour that goes along, for a script that has `before` already.
    fn declared(&self, before: &str, enums: &BTreeMap<String, Vec<String>>) -> String {
        let kind = self.kind.declared(enums);
        let Some(rule) = self.rule() else { return kind };
        let shared = if rule.contains("last_checkpoint") && !before.contains("var last_checkpoint") { SHARED } else { "" };
        format!("{shared}{kind}\n{rule}")
    }

    fn text(&mut self, spot: Spot) -> Option<&mut String> {
        Some(match spot {
            Spot::Name => &mut self.kind.name,
            Spot::About => &mut self.kind.about,
            Spot::Value(at, part) => {
                let value = self.kind.values.get_mut(at)?;
                match part {
                    Part::Name => &mut value.name,
                    Part::Usual => &mut value.usual,
                    Part::Low => &mut value.low,
                    Part::High => &mut value.high,
                    Part::Choices => &mut value.choices,
                    Part::Hint => &mut value.hint,
                }
            }
        })
    }

    /// The boxes in the order that Tab goes through them.
    fn spots(&self) -> Vec<Spot> {
        let mut spots = vec![Spot::Name, Spot::About];
        for (at, value) in self.kind.values.iter().enumerate() {
            let parts: &[Part] = match value.ty {
                Type::Number | Type::Whole => &[Part::Name, Part::Usual, Part::Low, Part::High, Part::Hint],
                Type::OneOf => &[Part::Name, Part::Usual, Part::Choices, Part::Hint],
                Type::YesNo => &[Part::Name, Part::Hint],
                _ => &[Part::Name, Part::Usual, Part::Hint],
            };
            spots.extend(parts.iter().map(|part| Spot::Value(at, *part)));
        }
        spots
    }

    /// Gives each enum its name: the one it has, or that of its value.
    fn name_enums(&mut self) {
        let mut taken = self.enums.clone();
        for value in self.kind.values.iter_mut().filter(|value| value.ty == Type::OneOf) {
            if !value.of.is_empty() && self.enums.contains_key(&value.of) && value.was.is_some() {
                continue;
            }
            let mut letters = value.name.chars();
            let first = letters.next().map(|letter| letter.to_ascii_uppercase());
            let short: String = first.into_iter().chain(letters).collect();
            let words = value.words();
            let is_free = |name: &String| taken.get(name).is_none_or(|there| *there == words);
            let numbered = (2..).map(|number| format!("{}{short}{number}", self.kind.name));
            let mut names = [short.clone(), format!("{}{short}", self.kind.name)].into_iter().chain(numbered);
            value.of = names.find(is_free).unwrap_or(short);
            taken.insert(value.of.clone(), words);
        }
    }

    /// The first thing that is wrong, as a sentence.
    fn wrong(&self) -> Option<String> {
        let why = |name: &str, what: &str| why_no_name(name).map(|why| if name.is_empty() { format!("{what} needs a name.") } else { why });
        if let Some(why) = why(&self.kind.name, "The kind") {
            return Some(why);
        }
        if !self.kind.name.starts_with(|first: char| first.is_ascii_uppercase()) {
            return Some("The name of a kind begins with a capital letter.".into());
        }
        for (at, value) in self.kind.values.iter().enumerate() {
            if let Some(why) = why(&value.name, "Every value") {
                return Some(why);
            }
            let name = &value.name;
            if self.kind.values[..at].iter().any(|other| other.name == *name) {
                return Some(format!("There are two values called {name}."));
            }
            let usual = value.usual.trim();
            let number = |text: &str| match value.ty {
                Type::Whole => text.trim().parse::<i64>().ok().map(|number| number as f64),
                _ => text.trim().parse::<f64>().ok().filter(|number| number.is_finite()),
            };
            if value.ty.is_number() {
                if !usual.is_empty() && number(usual).is_none() {
                    return Some(format!("{usual} is no {} for {name}.", if value.ty == Type::Whole { "whole number" } else { "number" }));
                }
                match (value.low.trim(), value.high.trim()) {
                    ("", "") => {}
                    (low, high) => match (number(low), number(high)) {
                        (Some(low), Some(high)) if low < high => {
                            if !(low..=high).contains(&number(usual).unwrap_or(0.0)) {
                                return Some(format!("{name} is usually outside of what it may be."));
                            }
                        }
                        _ => return Some(format!("{name} goes from a smaller to a larger number.")),
                    },
                }
            }
            if value.ty == Type::Color {
                let digits = usual.trim_start_matches("0x");
                if !usual.is_empty() && !(matches!(digits.len(), 6 | 8) && digits.chars().all(|digit| digit.is_ascii_hexdigit())) {
                    return Some(format!("The color of {name} has six digits, as in 0x5AA9E6."));
                }
            }
            if value.ty == Type::OneOf {
                let words = value.words();
                if words.is_empty() {
                    return Some(format!("{name} needs words to choose from, with commas between them."));
                }
                if let Some(why) = words.iter().find_map(|word| why_no_name(word)) {
                    return Some(why);
                }
                if !usual.is_empty() && !words.iter().any(|word| word == usual) {
                    return Some(format!("{usual} is none of the words of {name}."));
                }
            }
        }
        None
    }

    /// The names that every file of the project has to go along with.
    fn renamed(&self) -> Vec<(What, String, String)> {
        let Some((old, ..)) = &self.old else { return vec![] };
        let values = self.kind.values.iter().filter_map(|value| {
            let was = value.was.as_ref().filter(|was| **was != value.name)?;
            Some((What::Field(old.name.clone()), was.clone(), value.name.clone()))
        });
        let mut names: Vec<_> = values.collect();
        if old.name != self.kind.name {
            names.push((What::Kind, old.name.clone(), self.kind.name.clone()));
        }
        names
    }

    /// The script after it, with the names that it had.
    fn script(&self, before: &str) -> Result<String, String> {
        match &self.old {
            Some((old, _, _)) => {
                patched(before, old, &self.kind, &self.enums).ok_or_else(|| "The script can't be changed here. Open it as text.".into())
            }
            None => {
                let gap = if before.trim().is_empty() { "" } else if before.ends_with('\n') { "\n" } else { "\n\n" };
                let kept = if gap.is_empty() { "" } else { before };
                Ok(as_formatted(kept, format!("{kept}{gap}{}", self.declared(before, &self.enums))))
            }
        }
    }

    /// What is shown of it while somebody still types.
    fn shown(&self) -> String {
        // The words that are there already are shown as well.
        if self.old.is_none() {
            return self.declared("", &BTreeMap::new());
        }
        let mut new = self.kind.clone();
        for value in &mut new.values {
            value.was = None;
        }
        new.declared(&BTreeMap::new())
    }

    /// Something typed or pasted, or a key in the field that is typed in.
    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let Some(spot) = self.typing else { return };
        let is_changed = match &event.event {
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                let mut typed: String = text.chars().filter(|letter| !letter.is_control()).take(400).collect();
                if matches!(spot, Spot::Name | Spot::Value(_, Part::Name)) {
                    typed.retain(|letter| letter.is_ascii_alphanumeric() || letter == '_');
                }
                if spot == Spot::Name && self.field.is_at_start() {
                    typed = typed.char_indices().map(|(at, letter)| if at == 0 { letter.to_ascii_uppercase() } else { letter }).collect();
                }
                self.field.insert(&typed)
            }
            InputEvent::Key { key: Key::Z, down: true, .. } if event.modifiers.primary() => self.field.take_back(),
            InputEvent::Key { key, down: true, .. } => self.field.key(ctx, *key, event.modifiers),
            _ => false,
        };
        if !is_changed {
            return;
        }
        let typed = self.field.text().to_owned();
        if let Some(held) = self.text(spot) {
            *held = typed;
        }
        self.fault = None;
        self.name_enums();
    }

    fn next_spot(&mut self, back: bool) {
        let spots = self.spots();
        let at = self.typing.and_then(|spot| spots.iter().position(|other| *other == spot));
        let next = match (at, back) {
            (None, _) => 0,
            (Some(at), false) => (at + 1) % spots.len(),
            (Some(at), true) => (at + spots.len() - 1) % spots.len(),
        };
        self.type_in(spots.get(next).copied());
    }
}

impl EngineWorkspaceView {
    fn all_enums(&self) -> BTreeMap<String, Vec<String>> {
        self.inspector.enums.iter().map(|(name, words, _)| (name.clone(), words.iter().map(|word| word.to_string()).collect())).collect()
    }

    pub(super) fn new_kind(&mut self) {
        (self.popup, self.edit, self.popover) = (None, None, None);
        if self.root.is_none() {
            self.result(Err("Open the folder of a project first.".into()));
            return;
        }
        self.kind_dialog = Some(KindDialog::new(Kind::empty(), None, self.all_enums()));
    }

    pub(super) fn edit_kind(&mut self, name: &str) {
        (self.popup, self.edit, self.popover) = (None, None, None);
        let Some(file) = self.names.index.kind(name).map(|kind| kind.file.clone()) else { return };
        let enums = self.all_enums();
        let source = std::fs::read_to_string(&file).unwrap_or_default();
        match read(&source, name, &enums) {
            Some(kind) => self.kind_dialog = Some(KindDialog::new(kind.clone(), Some((kind, file, source)), enums)),
            None => {
                self.push_console(format!("{name} can't be shown as a dialog, so its script is open"), false);
                self.files_to_open.push((file, None));
            }
        }
    }

    /// While the dialog is open everything goes to it.
    pub(super) fn kind_event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::MouseMotion(at) => self.hover = Some(*at),
            InputEvent::Pointer(pointer) => {
                let press = match self.hit(pointer.position) {
                    Some(Hit::KindDialog(press)) => press,
                    _ => Press::Nothing,
                };
                let Some(dialog) = &mut self.kind_dialog else { return };
                if pointer.phase == Phase::Move {
                    self.hover = Some(pointer.position);
                }
                // A press in the field that is typed in already puts the caret somewhere.
                let is_in_field = pointer.phase != Phase::Down || dialog.typing.is_some_and(|spot| press == Press::Type(spot));
                if is_in_field && dialog.typed.get().is_some_and(|typed| dialog.field.point(ctx, event, typed)) {
                    dialog.types = None;
                } else if pointer.phase == Phase::Down && pointer.button == MouseButton::Left {
                    ctx.focus();
                    self.press_kind(press);
                }
            }
            InputEvent::Scroll(scroll) => {
                if let Some(dialog) = &mut self.kind_dialog {
                    let by = if scroll.unit == horizon_input::ScrollUnit::Lines { scroll.delta.y * WHEEL } else { scroll.delta.y };
                    if self.hover.is_some_and(|at| dialog.code.get().contains(at)) {
                        dialog.code_scroll = (dialog.code_scroll - by).clamp(0.0, dialog.code_over.get());
                    } else {
                        dialog.scroll = (dialog.scroll - by).clamp(0.0, dialog.over.get());
                    }
                }
            }
            InputEvent::Key { key: Key::Escape, down: true, .. } => {
                if let Some(dialog) = &mut self.kind_dialog
                    && dialog.types.take().is_none()
                {
                    self.kind_dialog = None;
                }
            }
            InputEvent::Key { key: Key::Enter | Key::KeypadEnter, down: true, .. } => self.write_kind(),
            InputEvent::Key { key: Key::Tab, down: true, .. } => {
                if let Some(dialog) = &mut self.kind_dialog {
                    dialog.types = None;
                    dialog.next_spot(event.modifiers.shift);
                }
            }
            _ => {
                if let Some(dialog) = &mut self.kind_dialog {
                    dialog.event(ctx, event);
                }
            }
        }
        ctx.consume();
        ctx.redraw();
    }

    pub(super) fn press_kind(&mut self, press: Press) {
        let Some(dialog) = &mut self.kind_dialog else { return };
        let types = dialog.types.take();
        match press {
            Press::Nothing => dialog.type_in(None),
            Press::Close => self.kind_dialog = None,
            Press::Ready(which) => dialog.begin_with(which),
            Press::Rule => dialog.ready = dialog.ready.map(|(which, goes_along)| (which, !goes_along)),
            Press::Type(spot) => dialog.type_in(Some(spot)),
            Press::Icon(at) => dialog.kind.icon = at,
            Press::Color(at) => dialog.kind.color = COLORS[at].1,
            Press::Shape(shape) => dialog.kind.shape = shape,
            Press::Types(at) => dialog.types = Some(at).filter(|at| types != Some(*at)),
            Press::Is(at, which) => {
                if let Some(value) = dialog.kind.values.get_mut(at) {
                    let ty = TYPES[which].0.clone();
                    if !ty.is_number() || !value.ty.is_number() {
                        value.usual = ty.begins().into();
                        (value.low, value.high) = (String::new(), String::new());
                    }
                    if value.ty != ty {
                        value.role = "";
                    }
                    value.ty = ty;
                    let asks = value.ty == Type::OneOf && value.choices.is_empty();
                    // What was typed in may have another value now, or not be there any more.
                    dialog.type_in(asks.then_some(Spot::Value(at, Part::Choices)));
                    if dialog.kind.each == Some(at) && !can_be_each(&dialog.kind.values[at]) {
                        dialog.kind.each = None;
                    }
                    dialog.name_enums();
                }
            }
            Press::Each(at) => dialog.kind.each = Some(at).filter(|at| dialog.kind.each != Some(*at)),
            Press::YesNo(at) => {
                if let Some(value) = dialog.kind.values.get_mut(at) {
                    value.usual = if value.usual == "true" { "false" } else { "true" }.into();
                }
            }
            Press::Remove(at) => {
                let value = &dialog.kind.values[at];
                let given = dialog.old.as_ref().zip(value.was.as_ref()).map_or(0, |((kind, ..), name)| {
                    let entities = self.names.index.files.values().flat_map(|file| &file.entities).flat_map(|entity| &entity.kinds);
                    entities.filter(|mark| mark.kind == kind.name && mark.fields.iter().any(|(field, _)| field == name)).count()
                });
                if given > 0 {
                    let says = if given == 1 { "One place gives".to_owned() } else { format!("{given} places give") };
                    dialog.fault = Some(format!("{says} {} a value, so it can't go yet. Take it out there first.", value.name));
                    return;
                }
                dialog.kind.values.remove(at);
                dialog.type_in(None);
                dialog.kind.each = match dialog.kind.each {
                    Some(each) if each == at => None,
                    Some(each) if each > at => Some(each - 1),
                    each => each,
                };
            }
            Press::Add => {
                let at = dialog.kind.values.len();
                dialog.kind.values.push(Value::new("", Type::Number, "0", ""));
                dialog.type_in(Some(Spot::Value(at, Part::Name)));
                dialog.scroll = f32::MAX;
            }
            Press::Write => self.write_kind(),
        }
    }

    /// Writes the script, and with other names every file that says them.
    fn write_kind(&mut self) {
        let result = self.written_kind();
        match result {
            Ok(()) => self.kind_dialog = None,
            Err(why) => {
                if let Some(dialog) = &mut self.kind_dialog {
                    dialog.fault = Some(why);
                }
            }
        }
    }

    fn written_kind(&mut self) -> Result<(), String> {
        let (Some(dialog), Some(root)) = (&mut self.kind_dialog, self.root.clone()) else { return Ok(()) };
        dialog.name_enums();
        if let Some(why) = dialog.wrong() {
            return Err(why);
        }
        let name = dialog.kind.name.clone();
        let is_new = dialog.old.is_none();
        let is_other = dialog.old.as_ref().is_none_or(|(old, ..)| old.name != name);
        let is_there = self.inspector.scripts.contains_key(&name) || horizon_components(&name);
        if is_other && is_there {
            return Err(format!("There is something called {name} already."));
        }
        let rule = dialog.rule();
        if rule.is_some() && self.inspector.scripts.contains_key(&format!("{name}Rule")) {
            return Err(format!("There is something called {name}Rule already. Take another name, or leave the script out."));
        }
        let path = dialog.old.as_ref().map_or_else(|| root.join(FILE), |(_, path, _)| path.clone());
        let before = match std::fs::read_to_string(&path) {
            Err(why) if is_new && why.kind() == std::io::ErrorKind::NotFound => String::new(),
            text => text.map_err(|why| format!("The script can't be read, {why}"))?,
        };
        if dialog.old.as_ref().is_some_and(|(.., text)| *text != before) {
            return Err("The script has changed in the meantime. Open the kind again.".into());
        }
        // An enum of another file belongs to others too.
        let own: Vec<_> = script_enums(&before).into_iter().map(|(name, _)| name).collect();
        let strange = dialog.kind.values.iter().find(|value| {
            value.ty == Type::OneOf && !own.contains(&value.of) && dialog.enums.get(&value.of).is_some_and(|words| *words != value.words())
        });
        if let Some(value) = strange {
            return Err(format!("The words of {} are in another script, as {}. Change them there.", value.name, value.of));
        }
        let after = dialog.script(&before)?;
        let names = dialog.renamed();
        if after == before && names.is_empty() {
            return Ok(());
        }
        let parsed = hidl_syntax::parse(&after, Default::default());
        if let Some(error) = parsed.errors.first().filter(|_| hidl_syntax::parse(&before, Default::default()).errors.is_empty()) {
            return Err(format!("That would break the script: {}", error.message));
        }
        self.is_free(&path)?;
        let script = FileChange { path, before, after };
        if names.is_empty() {
            let mut changes = vec![script];
            // The behaviour asks for who plays, so the project has to know that tag.
            if rule.is_some_and(|rule| rule.contains("(player")) && let Some((path, before)) = self.project_manifest() {
                let after = with_tag(&before, PLAYER)?;
                if after != before {
                    self.is_free(&path)?;
                    changes.push(FileChange { path, before, after });
                }
            }
            self.write_with_files(changes, |_| Ok(()))?;
        } else {
            if self.is_preview() {
                return Err("Keep Changes or stop the preview first.".into());
            }
            let shown = self.document.as_ref().map(|document| (document.path.clone(), document.source.clone()));
            let script = Some(script).filter(|script| script.before != script.after);
            self.names.look_for(&root, &self.dock.files, shown, script, names);
            (self.list.is_looking, self.list.asked) = (true, None);
            self.dock.tab = super::Tab::Markers;
        }
        self.names.forget();
        if is_new && self.is_3d() {
            self.place_kind(&name);
        }
        Ok(())
    }

    pub(super) fn paint_kind_dialog(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        let Some(dialog) = &self.kind_dialog else { return };
        ctx.canvas.fill_rect(area, ctx.theme.shade());
        hits.push(Region::new(area, Hit::KindDialog(Press::Nothing), ""));
        let size = PANEL.min(area.size() - Vec2::splat(space::STEP));
        let plate = Rect::from_min_size((area.center() - size * 0.5).round(), size);
        parts::plate(ctx.canvas, ctx.theme, plate);

        let file = dialog.old.as_ref().map_or(FILE.to_owned(), |(_, path, _)| self.short_path(path));
        let mut page = Page { dialog, canvas: ctx.canvas, font: ctx.font, t: ctx.theme, pointer: self.hover, hits };
        let mut rest = Rect::new(plate.x + space::STEP, plate.y + space::INNER, plate.width - space::STEP * 2.0, plate.height - space::INNER * 2.0);
        page.head(cut(&mut rest, height::HEAD, space::NEAR));
        page.names(cut(&mut rest, height::BUTTON, space::GAP));
        let lines = ICONS.len().div_ceil(IN_A_LINE) as f32;
        page.looks(cut(&mut rest, lines * CELL, space::GAP));
        let foot = Rect::new(rest.x, rest.bottom() - height::HEAD, rest.width, height::HEAD);
        rest.height -= foot.height + space::INNER;
        page.foot(foot);
        let shown = dialog.shown();
        let high = (shown.lines().count() as f32 * CODE + height::BUTTON + space::INNER).min(rest.height * CODE_SHARE);
        let code = Rect::new(rest.x, rest.bottom() - high, rest.width, high);
        page.script(code, &file, &shown);
        rest.height -= high + space::INNER;
        page.values(rest, plate);
    }
}

/// A line from the top of what is left, which begins below it after that.
fn cut(rest: &mut Rect, high: f32, gap: f32) -> Rect {
    let line = Rect::new(rest.x, rest.y, rest.width, high);
    (rest.y, rest.height) = (rest.y + high + gap, (rest.height - high - gap).max(0.0));
    line
}

/// The dialog while it is drawn.
struct Page<'a> {
    dialog: &'a KindDialog,
    canvas: &'a mut Canvas,
    font: &'a Font,
    t: &'a Theme,
    pointer: Option<Vec2>,
    hits: &'a mut Vec<Region>,
}

impl Page<'_> {
    /// An open list of types takes the pointer for itself.
    fn over(&self, place: Rect) -> State {
        State::over(self.dialog.types.is_none() && self.pointer.is_some_and(|point| place.contains(point)))
    }

    fn press(&mut self, place: Rect, press: Press, hint: impl Into<Hint>) {
        self.hits.push(Region::new(place, Hit::KindDialog(press), hint));
    }

    fn quiet(&mut self, place: Rect, said: &str) {
        parts::word(self.canvas, self.font, place, said, text::SIDE, self.t.quiet());
    }

    fn button(&mut self, place: Rect, face: Face<'_>, weight: Variant, press: Press, hint: impl Into<Hint>) {
        let state = self.over(place);
        parts::button(self.canvas, self.font, self.t, place, face, weight, state);
        self.press(place, press, hint);
    }

    /// A field with a text of the kind in it, or `empty` while there is none.
    fn field(&mut self, place: Rect, spot: Spot, said: &str, empty: &str, hint: &'static str) {
        if self.dialog.typing == Some(spot) {
            let looks = Looks { hint: empty, ..Looks::default() };
            let typed = self.dialog.field.paint((&mut *self.canvas, self.font, self.t), place, looks, self.dialog.typed.get());
            self.dialog.typed.set(Some(typed));
        } else {
            parts::field(self.canvas, self.t, place, true, self.over(place));
            let room = Rect::new(place.x + space::NEAR, place.y, (place.width - space::NEAR * 2.0).max(0.0), place.height);
            let (said, ink) = if said.is_empty() { (empty, self.t.quiet()) } else { (said, self.t.ink()) };
            parts::word(self.canvas, self.font, room, said, text::NAME, ink);
        }
        self.press(place, Press::Type(spot), hint);
    }

    /// What the dialog is for, and the ready kinds.
    fn head(&mut self, line: Rect) {
        let title = self.dialog.old.as_ref().map_or("New Marker Kind".to_owned(), |(old, ..)| format!("Edit {}", old.name));
        let close = Rect::new(line.right() - height::BUTTON, line.center().y - height::BUTTON * 0.5, height::BUTTON, height::BUTTON);
        let room = Rect::new(line.x, line.y, close.x - line.x, line.height);
        let mut x = parts::word(self.canvas, parts::bold(), room, &title, text::HEAD, self.t.ink()) + space::APART;
        self.button(close, Face::icon(Icon::CLOSE), Variant::Ghost, Press::Close, "Close without writing (Esc)");
        if self.dialog.old.is_some() {
            return;
        }
        let said = Rect::new(x, line.y, (close.x - x).max(0.0), line.height);
        x = parts::word(self.canvas, self.font, said, "Start from", text::SIDE, self.t.quiet()) + space::INNER;
        for (which, name) in ["Player start", "Kill zone", "Sound place", "Checkpoint"].into_iter().enumerate() {
            let face = Face::text(name);
            let weight = if self.dialog.ready.is_some_and(|(ready, _)| ready == which) { Variant::Chosen } else { Variant::Secondary };
            let place = Rect::new(x, close.y, parts::button_width(self.font, face, weight), height::BUTTON);
            if place.right() > close.x - space::INNER {
                break;
            }
            self.button(place, face, weight, Press::Ready(which), format!("Fills everything in for a {}", name.to_lowercase()));
            x = place.right() + space::NEAR;
        }
    }

    fn names(&mut self, line: Rect) {
        let kind = &self.dialog.kind;
        self.quiet(Rect::new(line.x, line.y, WORDS, line.height), "Name");
        let name = Rect::new(line.x + WORDS, line.y, NAME, line.height);
        self.field(name, Spot::Name, &kind.name, "SpawnPoint", "What scripts call it, with a capital letter");
        let said = Rect::new(name.right() + space::APART, line.y, WORDS, line.height);
        self.quiet(said, "Description");
        let about = Rect::new(said.right(), line.y, (line.right() - said.right()).max(0.0), line.height);
        self.field(about, Spot::About, &kind.about, "Where a team begins", "Shown wherever somebody can choose it");
    }

    /// The icon, the color and the shape.
    fn looks(&mut self, area: Rect) {
        let kind = &self.dialog.kind;
        self.quiet(Rect::new(area.x, area.y, WORDS, CELL), "Icon");
        let cell = |x: f32, at: usize, in_a_line: usize| {
            let [column, line] = [at % in_a_line, at / in_a_line].map(|at| at as f32 * CELL);
            Rect::new(x + column, area.y + line, CELL - space::HAIR, CELL - space::HAIR)
        };
        let color = color_of(kind.color);
        for (at, name) in ICONS.iter().enumerate() {
            let place = cell(area.x + WORDS, at, IN_A_LINE);
            if kind.icon == at {
                self.canvas.rounded_rect(place, corner::BUTTON, self.t.chosen());
                paint_disc(self.canvas, self.font, place.expand(-space::TIGHT), Some(name), color, false);
            } else {
                let is_over = self.over(place) == State::Over;
                if is_over {
                    self.canvas.rounded_rect(place, corner::BUTTON, self.t.filled());
                }
                paint_glyph(self.canvas, self.font, place, name, if is_over { self.t.ink() } else { self.t.quiet() });
            }
            self.press(place, Press::Icon(at), *name);
        }

        let from = area.x + WORDS + IN_A_LINE as f32 * CELL + space::APART;
        let in_a_line = COLORS.len();
        for (at, (name, rgb)) in COLORS.iter().enumerate() {
            let place = cell(from, at, in_a_line);
            if kind.color == *rgb {
                parts::ring(self.canvas, self.t, place, corner::BUTTON);
            } else if self.over(place) == State::Over {
                self.canvas.rounded_rect(place, corner::BUTTON, self.t.filled());
            }
            self.canvas.rounded_rect(place.expand(-space::NEAR), corner::FIELD, color_of(*rgb));
            self.press(place, Press::Color(at), *name);
        }
        let shapes = [
            (Shape::Point, "Point", "Only the icon"),
            (Shape::Figure, "Figure", "A figure of 1.8 m stands there and shows which way it looks"),
            (Shape::Volume, "Volume", "A box that notices who comes in"),
        ];
        let wide = in_a_line as f32 * CELL - space::HAIR;
        let sides = Rect::new(from, area.y + CELL + space::NEAR, wide.min(area.right() - from).max(0.0), height::BUTTON);
        let chosen = shapes.iter().position(|(shape, ..)| kind.shape == *shape);
        let pointer = self.pointer.filter(|_| self.dialog.types.is_none());
        parts::segments(self.canvas, self.font, self.t, sides, &shapes.map(|(_, name, _)| name), chosen, pointer);
        let wide = sides.width / shapes.len() as f32;
        for (at, (shape, _, hint)) in shapes.into_iter().enumerate() {
            self.press(Rect::new(sides.x + at as f32 * wide, sides.y, wide, sides.height), Press::Shape(shape), hint);
        }
    }

    /// The values, each in a line of its own, and the list of what one can be.
    fn values(&mut self, area: Rect, plate: Rect) {
        let dialog = self.dialog;
        let rows = self.t.rows();
        let columns = COLUMNS.map(|share| area.x + share * area.width);
        for (title, x) in ["Value", "Type", "Default", "Range or choices", "Description"].into_iter().zip(columns) {
            self.quiet(Rect::new(x, area.y, area.width * 0.2, rows.field), title);
        }
        let list = Rect::new(area.x, area.y + rows.field, area.width, (area.height - rows.field).max(rows.line));
        let pitch = height::BUTTON + space::TIGHT;
        let tall = (dialog.kind.values.len() + 1) as f32 * pitch;
        dialog.over.set((tall - list.height).max(0.0));
        let scroll = dialog.scroll.min(dialog.over.get());
        // Only whole lines are drawn, so a field is never cut through.
        let line = |at: usize| Rect::new(list.x, list.y + at as f32 * pitch - scroll, list.width, height::BUTTON);
        let is_shown = |line: Rect| line.y >= list.y - line::THIN && line.bottom() <= list.bottom() + line::THIN;
        for (number, value) in dialog.kind.values.iter().enumerate().filter(|(number, _)| is_shown(line(*number))) {
            let row = line(number);
            let cell = |column: usize| {
                let end = columns.get(column + 1).copied().unwrap_or(row.right() - BUTTONS);
                Rect::new(columns[column], row.y, (end - columns[column] - space::NEAR).max(0.0), row.height)
            };
            self.value(number, value, [cell(0), cell(1), cell(2), cell(3), cell(4)]);
            let gone = Rect::new(row.right() - height::BUTTON, row.y, height::BUTTON, row.height);
            let name = if value.name.is_empty() { "it" } else { &value.name };
            self.button(gone, Face::icon(Icon::TRASH), Variant::Ghost, Press::Remove(number), format!("Remove {name}"));
            if can_be_each(value) {
                let place = Rect::new(gone.x - gone.width - space::HAIR, row.y, gone.width, row.height);
                let weight = if dialog.kind.each == Some(number) { Variant::Chosen } else { Variant::Ghost };
                self.button(place, Face::text("1\u{d7}"), weight, Press::Each(number), "A scene needs one place for each that it can be");
            }
        }
        let add = line(dialog.kind.values.len());
        if is_shown(add) {
            let face = Face::text("Add Value").with_icon(Icon::ADD);
            let place = Rect::new(add.x, add.y, parts::button_width(self.font, face, Variant::Secondary), add.height);
            self.button(place, face, Variant::Secondary, Press::Add, "Something that each place can have its own of");
        }
        if let Some(number) = dialog.types {
            let button = line(number);
            self.types(number, Rect::new(columns[1], button.y, columns[2] - columns[1] - space::NEAR, button.height), plate);
        }
    }

    fn value(&mut self, number: usize, value: &Value, [name, ty, usual, range, says]: [Rect; 5]) {
        const USUAL: &str = "What it is where nobody says otherwise";
        let spot = |part| Spot::Value(number, part);
        self.field(name, spot(Part::Name), &value.name, "team", "What scripts call it");

        parts::field(self.canvas, self.t, ty, true, self.over(ty));
        let mut room = Rect::new(ty.x + space::NEAR, ty.y, (ty.width - space::NEAR * 2.0).max(0.0), ty.height);
        if let Type::Other(_) = value.ty {
            self.hits.push(Region::new(ty, Hit::KindDialog(Press::Nothing), "Only the text of the script changes this one"));
        } else {
            let arrow = Rect::new(room.right() - icon::ARROW, ty.y, icon::ARROW, ty.height);
            parts::sign(self.canvas, arrow, Icon::DOWN, icon::ARROW, self.t.quiet());
            room.width = (room.width - icon::ARROW - space::TIGHT).max(0.0);
            self.press(ty, Press::Types(number), "Choose its type");
        }
        parts::word(self.canvas, self.font, room, value.ty.is_called(), text::NAME, self.t.ink());

        if value.ty == Type::YesNo {
            let state = self.over(usual);
            let place = Rect::new(usual.x, usual.y, control::SWITCH[0], usual.height);
            parts::switch(self.canvas, self.t, place, Some(value.usual == "true"), state);
            self.press(usual, Press::YesNo(number), USUAL);
        } else {
            let empty = match value.ty {
                Type::OneOf => value.words().first().cloned().unwrap_or_default(),
                _ => value.ty.begins().to_owned(),
            };
            self.field(usual, spot(Part::Usual), &value.usual, &empty, USUAL);
        }
        match value.ty {
            Type::Number | Type::Whole => {
                let wide = (range.width - space::NEAR) * 0.5;
                let low = Rect::new(range.x, range.y, wide, range.height);
                self.field(low, spot(Part::Low), &value.low, "min", "The smallest that it may be");
                let high = Rect::new(range.right() - wide, range.y, wide, range.height);
                self.field(high, spot(Part::High), &value.high, "max", "The largest that it may be");
            }
            Type::OneOf => self.field(range, spot(Part::Choices), &value.choices, "red, blue", "The words to choose from"),
            _ => {}
        }
        self.field(says, spot(Part::Hint), &value.hint, "Shown beside it", "What the Inspector says about it");
    }

    /// The list of types, below the one that is changed or above it.
    fn types(&mut self, number: usize, button: Rect, plate: Rect) {
        let high = self.t.rows().list;
        let size = Vec2::new(button.width.max(WORDS * 2.0), TYPES.len() as f32 * high + space::TIGHT * 2.0);
        let below = button.bottom() + space::TIGHT;
        let y = if below + size.y > plate.bottom() { (button.y - space::TIGHT - size.y).max(plate.y) } else { below };
        let menu = Rect::new(button.x, y, size.x, size.y);
        parts::plate(self.canvas, self.t, menu);
        self.press(menu, Press::Types(number), "");
        let ty = self.dialog.kind.values.get(number).map(|value| &value.ty);
        for (which, (one, name)) in TYPES.iter().enumerate() {
            let row = Rect::new(menu.x + space::TIGHT, menu.y + space::TIGHT + which as f32 * high, menu.width - space::TIGHT * 2.0, high);
            if self.pointer.is_some_and(|point| row.contains(point)) {
                self.canvas.rounded_rect(row, corner::FIELD, self.t.filled());
            }
            let tick = Rect::new(row.x + space::TIGHT, row.y, icon::USUAL, row.height);
            if ty == Some(one) {
                parts::sign(self.canvas, tick, Icon::CHECK, icon::USUAL, self.t.chosen_ink());
            }
            let words = Rect::new(tick.right() + space::NEAR, row.y, (row.right() - tick.right() - space::NEAR).max(0.0), row.height);
            parts::word(self.canvas, self.font, words, name, text::NAME, self.t.ink());
            self.press(row, Press::Is(number, which), "");
        }
    }

    /// What is written, and into which file.
    fn script(&mut self, area: Rect, file: &str, shown: &str) {
        let dialog = self.dialog;
        self.canvas.rounded_rect(area, corner::BUTTON, self.t.field());
        let mut head = Rect::new(area.x + space::GAP, area.y + space::HAIR, area.width - space::GAP * 2.0, height::BUTTON);
        if let Some((_, goes_along)) = dialog.ready {
            let said = "Add its behaviour";
            let wide = self.font.measure(said, text::SIDE).x + space::INNER + control::SWITCH[0];
            let place = parts::at_end(&mut head, wide);
            let state = self.over(place);
            parts::switch(self.canvas, self.t, place, Some(goes_along), state);
            self.quiet(place, said);
            self.press(place, Press::Rule, "A script that makes it work goes along with every one that is placed");
        }
        self.quiet(head, &format!("Goes into {file}"));
        let lines = Rect::new(area.x, area.y + height::BUTTON + space::HAIR, area.width, (area.height - height::BUTTON - space::NEAR).max(0.0));
        dialog.code.set(area);
        dialog.code_over.set((shown.lines().count() as f32 * CODE - lines.height).max(0.0));
        let from = dialog.code_scroll.min(dialog.code_over.get());
        let mono = Font::mono();
        let ink = self.t.ink();
        self.canvas.clipped(lines, |canvas| {
            let first = (from / CODE) as usize;
            let count = (lines.height / CODE) as usize + 2;
            for (at, line) in shown.lines().enumerate().skip(first).take(count) {
                let place = Rect::new(lines.x + space::GAP, lines.y + at as f32 * CODE - from, lines.width - space::GAP * 2.0, CODE);
                parts::word(canvas, &mono, place, line, text::SIDE, ink);
            }
        });
    }

    /// What is wrong, and the two buttons.
    fn foot(&mut self, mut line: Rect) {
        let dialog = self.dialog;
        let face = Face::text(if dialog.old.is_some() { "Save" } else { "Create" }).with_keys("Enter");
        let write = parts::at_end(&mut line, parts::button_width(self.font, face, Variant::Primary));
        self.button(write, face, Variant::Primary, Press::Write, "Writes the script. One undo takes it back");
        let face = Face::text("Cancel");
        let leave = parts::at_end(&mut line, parts::button_width(self.font, face, Variant::Secondary));
        self.button(leave, face, Variant::Secondary, Press::Close, "Close without writing (Esc)");
        let (said, ink) = match &dialog.fault {
            Some(fault) => (&**fault, self.t.wrong()),
            None if dialog.renamed().is_empty() => return,
            None => ("Every file that says an old name is shown before anything is written", self.t.quiet()),
        };
        parts::word(self.canvas, self.font, line, said, text::NAME, ink);
    }
}

/// Whether `@needs` can go through all that a value can be.
fn can_be_each(value: &Value) -> bool {
    match value.ty {
        Type::OneOf | Type::YesNo => true,
        Type::Whole => {
            let ends = value.low.trim().parse::<i64>().ok().zip(value.high.trim().parse::<i64>().ok());
            ends.is_some_and(|(low, high)| low < high && high - low < 64)
        }
        _ => false,
    }
}

/// Whether the engine has a component of this name.
fn horizon_components(name: &str) -> bool {
    use hidl_compiler::gameplay::schema;
    [&schema::D2, &schema::D3].into_iter().flat_map(|schema| schema.components).any(|component| component.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enums(source: &str) -> BTreeMap<String, Vec<String>> {
        script_enums(source).into_iter().collect()
    }

    const BY_HAND: &str = "// Ours.\nenum Team { red, blue }\n\n/// Where a team begins.\n@marker(icon: person, color: 0x5AA9E6, shape: figure)\n\
        @needs(each: team)\ncomponent SpawnPoint {\n    /// Whose it is.\n    team: Team = red, // never empty\n    @group(\"Waves\") wave: int in 0 to 9 = 1,\n    \
        spread: vec2 = vec2(1, 1),\n}\n\ncomponent Purse {\n    coins: int = 0,\n}\n";

    #[test]
    fn every_ready_kind_is_a_script_that_the_compiler_takes() {
        for which in 0..4 {
            let mut dialog = KindDialog::new(Kind::empty(), None, BTreeMap::new());
            dialog.begin_with(which);
            assert_eq!(dialog.wrong(), None);
            let text = dialog.script("").unwrap();
            assert_eq!(text, dialog.shown(), "what is shown is what is written");
            assert!(text.contains(&format!("behaviour {}Rule() {{", dialog.kind.name)), "{text}");
            let parsed = hidl_syntax::parse(&text, Default::default());
            assert!(parsed.errors.is_empty(), "{text}\n{:?}", parsed.errors);
            assert_eq!(as_formatted("", text.clone()), text);
            let kinds = markers::kinds(&parsed.ast, &BTreeMap::new());
            assert_eq!((kinds.len(), &*kinds[0].name), (1, &*dialog.kind.name));
            assert_eq!(kinds[0].needs.is_some(), which == 0);
            // What was written is what the dialog shows when it is opened again.
            let mut again = read(&text, &dialog.kind.name, &enums(&text)).unwrap();
            for (value, written) in again.values.iter_mut().zip(&dialog.kind.values) {
                (value.was, value.role) = (None, written.role);
            }
            if which == 0 {
                again.values[0].usual.clear();
            }
            assert_eq!(again, dialog.kind);
            // A second one goes below it.
            let both = KindDialog::new(Kind { name: "Other".into(), ..Kind::empty() }, None, enums(&text)).script(&text).unwrap();
            assert!(both.starts_with(&text) && both.contains("component Other"), "{both}");
        }
    }

    /// All four, one after the other, as a project has them that uses every one.
    fn all_ready() -> String {
        (0..4).fold(String::new(), |before, which| {
            let mut dialog = KindDialog::new(Kind::empty(), None, enums(&before));
            dialog.begin_with(which);
            dialog.script(&before).unwrap()
        })
    }

    /// The engine has a test of its own that plays a level with this script.
    #[test]
    fn the_engine_plays_what_is_written_here() {
        let played = include_str!("../../../horizon/rust/tests/markers3d_fixture/scripts/Markers.hor");
        assert_eq!(all_ready(), played, "copy the left side into that file");
    }

    #[test]
    fn the_fields_of_the_dialog_are_typed_in_like_any_other() {
        use crate::engine::script_saved_tests::Shown;

        let mut shown = Shown::new("scene 3d\n");
        shown.view_mut().kind_dialog = Some(KindDialog::new(Kind::empty(), None, BTreeMap::new()));
        shown.frame();
        let key = |shown: &mut Shown, key: Key| [true, false].into_iter().for_each(|down| shown.send(InputEvent::key(key, down)));
        let kind = |shown: &Shown| shown.view().kind_dialog.as_ref().expect("the dialog is open").kind.clone();
        let of = |press: Press| move |hit: &Hit| *hit == Hit::KindDialog(press.clone());

        shown.type_in("gate 2");
        assert_eq!(kind(&shown).name, "Gate2", "it begins with the name, which has a capital letter and no spaces");
        key(&mut shown, Key::Left);
        shown.type_in("Way");
        assert_eq!(kind(&shown).name, "GateWay2", "a letter comes where the caret is");
        key(&mut shown, Key::Home);
        key(&mut shown, Key::Delete);
        shown.type_in("l");
        assert_eq!(kind(&shown).name, "LateWay2");

        // A press in the field puts the caret there, and one in another field goes on in that one.
        let name = shown.area(of(Press::Type(Spot::Name)));
        shown.click(Vec2::new(name.right() - 4.0, name.center().y));
        key(&mut shown, Key::Backspace);
        assert_eq!(kind(&shown).name, "LateWay");
        shown.click(shown.area(of(Press::Type(Spot::About))).center());
        shown.type_in("Where a team begins");
        assert_eq!((&*kind(&shown).name, &*kind(&shown).about), ("LateWay", "Where a team begins"));

        // A value goes from a number to a choice, and its words are asked for at once.
        shown.click(shown.area(of(Press::Add)).center());
        shown.type_in("side");
        let at = kind(&shown).values.len() - 1;
        shown.click(shown.area(of(Press::Types(at))).center());
        let choice = TYPES.iter().position(|(ty, _)| *ty == Type::OneOf).unwrap();
        shown.click(shown.area(of(Press::Is(at, choice))).center());
        shown.type_in("red, blue");
        let value = kind(&shown).values.pop().unwrap();
        assert_eq!((&*value.name, value.ty, &*value.choices), ("side", Type::OneOf, "red, blue"));
    }

    #[test]
    fn the_script_of_a_ready_kind_goes_by_the_names_that_were_typed() {
        let mut dialog = KindDialog::new(Kind::empty(), None, BTreeMap::new());
        dialog.begin_with(3);
        (dialog.kind.name, dialog.kind.values[0].name) = ("Flag".into(), "number".into());
        let text = dialog.script("").unwrap();
        assert!(text.contains("behaviour FlagRule()") && text.contains("flag: Flag") && text.contains("me.flag.number"), "{text}");
        assert!(!text.contains("Checkpoint") && !text.contains("order:") && !text.contains(".order"), "{text}");
        assert_eq!(all_ready().matches("var last_checkpoint").count(), 1);
        // Without the value that it asks for, or if nobody wants it, only the kind is written.
        for change in [|dialog: &mut KindDialog| drop(dialog.kind.values.remove(0)), |dialog: &mut KindDialog| dialog.ready = Some((3, false))] {
            let mut dialog = KindDialog::new(Kind::empty(), None, BTreeMap::new());
            dialog.begin_with(3);
            change(&mut dialog);
            let text = dialog.script("").unwrap();
            assert!(text.contains("component Checkpoint") && !text.contains("behaviour") && !text.contains("var "), "{text}");
        }
    }

    #[test]
    fn a_kind_written_by_hand_keeps_what_nobody_changed() {
        let old = read(BY_HAND, "SpawnPoint", &enums(BY_HAND)).unwrap();
        assert_eq!(old.about, "Where a team begins.");
        assert_eq!((old.each, old.values.len()), (Some(0), 3));
        assert_eq!((&old.values[0].ty, &*old.values[0].choices, &*old.values[0].hint), (&Type::OneOf, "red, blue", "Whose it is."));
        assert_eq!((&*old.values[1].low, &*old.values[1].high, &old.values[1].notes[..]), ("0", "9", &["@group(\"Waves\")".to_owned()][..]));
        assert_eq!(old.values[2].ty, Type::Other("vec2".into()));
        let change = |edit: &dyn Fn(&mut Kind)| {
            let mut new = old.clone();
            edit(&mut new);
            patched(BY_HAND, &old, &new, &enums(BY_HAND)).unwrap()
        };
        assert_eq!(change(&|_| {}), BY_HAND);
        assert_eq!(change(&|kind| kind.color = 0xE8655F), BY_HAND.replace("0x5AA9E6", "0xE8655F"));
        assert_eq!(change(&|kind| kind.values[1].usual = "3".into()), BY_HAND.replace("to 9 = 1", "to 9 = 3"));
        assert_eq!(change(&|kind| kind.values[0].hint = "Who.".into()), BY_HAND.replace("Whose it is.", "Who."));
        assert_eq!(change(&|kind| kind.about = "Here.".into()), BY_HAND.replace("Where a team begins.", "Here."));
        assert_eq!(change(&|kind| kind.each = None), BY_HAND.replace("@needs(each: team)\n", ""));
        assert_eq!(change(&|kind| kind.values[0].choices = "red, blue, green".into()), BY_HAND.replace("red, blue", "red, blue, green"));
        // A new name goes through the whole project later, so the script still has the old one here.
        assert_eq!(change(&|kind| kind.values[0].name = "side".into()), BY_HAND);
        assert_eq!(change(&|kind| drop(kind.values.remove(2))), BY_HAND.replace("    spread: vec2 = vec2(1, 1),\n", ""));
        let added = change(&|kind| kind.values.push(Value::new("loud", Type::YesNo, "true", "How it sounds.")));
        assert_eq!(added, BY_HAND.replace("vec2(1, 1),\n", "vec2(1, 1),\n    /// How it sounds.\n    loud: bool = true,\n"));
    }

    #[test]
    fn what_is_wrong_is_said_before_anything_is_written() {
        let says = |edit: &dyn Fn(&mut Kind)| {
            let mut kind = Kind { name: "Gate".into(), ..Kind::empty() };
            edit(&mut kind);
            KindDialog::new(kind, None, BTreeMap::new()).wrong()
        };
        assert_eq!(says(&|_| {}), None);
        assert_eq!(says(&|kind| kind.name.clear()).unwrap(), "The kind needs a name.");
        assert!(says(&|kind| kind.name = "gate".into()).unwrap().contains("capital"));
        for (ty, usual, low, high, choices, wanted) in [
            (Type::Number, "a", "", "", "", "a is no number"),
            (Type::Whole, "1.5", "", "", "", "no whole number"),
            (Type::Number, "1", "3", "2", "", "from a smaller to a larger"),
            (Type::Number, "9", "0", "2", "", "outside"),
            (Type::OneOf, "", "", "", "", "needs words"),
            (Type::OneOf, "red", "", "", "blue, green", "none of the words"),
            (Type::Color, "blue", "", "", "", "six digits"),
        ] {
            let value = Value { low: low.into(), high: high.into(), choices: choices.into(), ..Value::new("a", ty, usual, "") };
            let found = says(&|kind| kind.values = vec![value.clone()]).unwrap_or_default();
            assert!(found.contains(wanted), "{found} for {wanted}");
        }
        assert!(says(&|kind| kind.values = vec![Value::new("a", Type::Text, "", ""); 2]).unwrap().contains("two values"));
    }

    #[test]
    fn words_that_others_have_already_get_an_enum_of_their_own() {
        let there: BTreeMap<_, _> = [("Team".to_owned(), vec!["cats".to_owned(), "dogs".to_owned()])].into();
        let mut dialog = KindDialog::new(Kind::empty(), None, there.clone());
        dialog.begin_with(0);
        assert_eq!(dialog.kind.values[0].of, "PlayerStartTeam");
        dialog.kind.values[0].choices = "cats, dogs".into();
        dialog.name_enums();
        assert_eq!(dialog.kind.values[0].of, "Team", "the same words are the same choice");
        assert!(!dialog.script("").unwrap().contains("enum"));
    }
}
