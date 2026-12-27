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
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{EventCtx, Paint};

use super::document::{FileChange, instance_name, script_enums};
use super::markers3d::{COLORS, color_of, paint_disc};
use super::project_names::{What, why_no_name, with_tag};
use super::{Button, EngineWorkspaceView, Hit, Region, icon, icon_button, label, pill};

/// The script that new kinds go into.
const FILE: &str = "scripts/Markers.hor";
const PANEL: Vec2 = Vec2::new(880.0, 640.0);
const LINE: f32 = 27.0;
/// How high a line of the script is in the dialog.
const CODE: f32 = 17.0;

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
    (Type::Whole, "Whole number"),
    (Type::YesNo, "Yes or no"),
    (Type::Text, "Text"),
    (Type::OneOf, "One of several"),
    (Type::Color, "Color"),
    (Type::File("model"), "Model"),
    (Type::File("texture"), "Image"),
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
    typing: Option<Spot>,
    /// The first letter takes the place of all that is there.
    all: bool,
    types: Option<usize>,
    fault: Option<String>,
    scroll: f32,
    over: Cell<f32>,
    list: Cell<Rect>,
    /// The same three for the script that is shown.
    code_scroll: f32,
    code_over: Cell<f32>,
    code: Cell<Rect>,
}

impl KindDialog {
    fn new(kind: Kind, old: Option<(Kind, PathBuf, String)>, enums: BTreeMap<String, Vec<String>>) -> Self {
        Self {
            old,
            kind,
            enums,
            ready: None,
            typing: Some(Spot::Name),
            all: true,
            types: None,
            fault: None,
            scroll: 0.0,
            over: Cell::new(0.0),
            list: Cell::new(Rect::ZERO),
            code_scroll: 0.0,
            code_over: Cell::new(0.0),
            code: Cell::new(Rect::ZERO),
        }
    }

    /// Takes one of the ready kinds in the place of what is there.
    fn begin_with(&mut self, which: usize) {
        self.kind = Kind::ready(which);
        self.ready = Some((which, true));
        (self.typing, self.all, self.fault) = (Some(Spot::Name), true, None);
        self.name_enums();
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

    fn event(&mut self, event: &InputEvent) -> bool {
        let Some(spot) = self.typing else { return false };
        match event {
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                let all = std::mem::take(&mut self.all);
                let mut typed: String = text.chars().filter(|letter| !letter.is_control()).take(400).collect();
                if matches!(spot, Spot::Name | Spot::Value(_, Part::Name)) {
                    typed.retain(|letter| letter.is_ascii_alphanumeric() || letter == '_');
                }
                let Some(held) = self.text(spot) else { return false };
                if all {
                    held.clear();
                }
                if spot == Spot::Name && held.is_empty() {
                    typed = typed.char_indices().map(|(at, letter)| if at == 0 { letter.to_ascii_uppercase() } else { letter }).collect();
                }
                held.push_str(&typed);
            }
            InputEvent::Key { key: Key::Backspace | Key::Delete, down: true, .. } => {
                let all = std::mem::take(&mut self.all);
                let Some(held) = self.text(spot) else { return false };
                if all {
                    held.clear();
                } else {
                    held.pop();
                }
            }
            _ => return false,
        }
        self.fault = None;
        self.name_enums();
        true
    }

    fn next_spot(&mut self, back: bool) {
        let spots = self.spots();
        let at = self.typing.and_then(|spot| spots.iter().position(|other| *other == spot));
        let next = match (at, back) {
            (None, _) => 0,
            (Some(at), false) => (at + 1) % spots.len(),
            (Some(at), true) => (at + spots.len() - 1) % spots.len(),
        };
        (self.typing, self.all) = (spots.get(next).copied(), true);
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
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => self.hover = Some(pointer.position),
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down => {
                if pointer.button == MouseButton::Left {
                    ctx.focus();
                    let press = match self.hit(pointer.position) {
                        Some(Hit::KindDialog(press)) => press,
                        _ => Press::Nothing,
                    };
                    self.press_kind(press);
                }
            }
            InputEvent::Scroll(scroll) => {
                if let Some(dialog) = &mut self.kind_dialog {
                    let by = if scroll.unit == horizon_input::ScrollUnit::Lines { scroll.delta.y * LINE } else { scroll.delta.y };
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
                    dialog.next_spot(event.modifiers.shift);
                }
            }
            InputEvent::Key { key: Key::A, down: true, .. } if event.modifiers.primary() => {
                if let Some(dialog) = &mut self.kind_dialog {
                    dialog.all = true;
                }
            }
            other => {
                if let Some(dialog) = &mut self.kind_dialog {
                    dialog.event(other);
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
            Press::Nothing => dialog.typing = None,
            Press::Close => self.kind_dialog = None,
            Press::Ready(which) => dialog.begin_with(which),
            Press::Rule => dialog.ready = dialog.ready.map(|(which, goes_along)| (which, !goes_along)),
            Press::Type(spot) => (dialog.typing, dialog.all) = (Some(spot), dialog.typing != Some(spot)),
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
                    if value.ty == Type::OneOf && value.choices.is_empty() {
                        dialog.typing = Some(Spot::Value(at, Part::Choices));
                    }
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
                dialog.typing = None;
                dialog.kind.each = match dialog.kind.each {
                    Some(each) if each == at => None,
                    Some(each) if each > at => Some(each - 1),
                    each => each,
                };
            }
            Press::Add => {
                let at = dialog.kind.values.len();
                dialog.kind.values.push(Value::new("", Type::Number, "0", ""));
                (dialog.typing, dialog.all) = (Some(Spot::Value(at, Part::Name)), true);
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
        let t = ctx.theme;
        let muted = t.readable_muted();
        let press = |hits: &mut Vec<Region>, rect: Rect, press: Press, hint: String| hits.push(Region::new(rect, Hit::KindDialog(press), hint));
        ctx.canvas.fill_rect(area, horizon_core::Color::BLACK.with_alpha(0.45));
        press(hits, area, Press::Nothing, String::new());
        let size = PANEL.min(area.size() - Vec2::splat(16.0));
        let panel = Rect::from_min_size((area.center() - size * 0.5).round(), size);
        ctx.canvas.rounded_rect(panel, 9.0, t.surface);
        ctx.canvas.stroke_rect(panel, 9.0, 1.0, t.hairline_strong());
        let over = |rect: Rect| self.hover.is_some_and(|point| rect.contains(point));
        let font = ctx.font;
        let boxed = |ctx: &mut Paint<'_>, hits: &mut Vec<Region>, rect: Rect, spot: Spot, text: &str, empty: &str, hint: &str| {
            let is_typed = dialog.typing == Some(spot);
            ctx.canvas.rounded_rect(rect, 4.0, if is_typed && dialog.all && !text.is_empty() { t.accent_tint() } else { t.sunken() });
            ctx.canvas.stroke_rect(rect, 4.0, 1.0, if is_typed { t.accent } else { t.hairline() });
            let wide = font.measure(text, 13.0).x;
            let shift = if is_typed { (wide - rect.width + 14.0).max(0.0) } else { 0.0 };
            ctx.canvas.clipped(rect, |canvas| {
                let y = rect.center().y - 8.0;
                if text.is_empty() {
                    label(canvas, font, empty, rect.x + 6.0, y, muted.with_alpha(0.7));
                } else {
                    label(canvas, font, text, rect.x + 6.0 - shift, y, t.text);
                }
                if is_typed {
                    canvas.fill_rect(Rect::new(rect.x + 7.0 + wide - shift, rect.y + 5.0, 1.0, rect.height - 10.0), t.text);
                }
            });
            hits.push(Region::new(rect, Hit::KindDialog(Press::Type(spot)), hint.to_owned()));
        };
        let (x, right) = (panel.x + 20.0, panel.right() - 20.0);
        let title = dialog.old.as_ref().map_or("New kind of marker".to_owned(), |(old, ..)| format!("Change {}", old.name));
        label(ctx.canvas, font, &title, x, panel.y + 16.0, t.text);
        let close = Rect::new(right - 20.0, panel.y + 12.0, 24.0, 24.0);
        icon(ctx.canvas, font, close, "close", "\u{d7}", if over(close) { t.text } else { muted });
        press(hits, close, Press::Close, "Close without writing (Esc)".into());
        if dialog.old.is_none() {
            let mut at = x + font.measure(&title, 13.0).x + 24.0;
            label(ctx.canvas, font, "Begin with", at, panel.y + 16.0, muted);
            at += font.measure("Begin with", 13.0).x + 8.0;
            for (which, name) in ["Player start", "Kill zone", "Sound place", "Checkpoint"].into_iter().enumerate() {
                let rect = Rect::new(at, panel.y + 12.0, font.measure(name, 13.0).x + 16.0, 24.0);
                pill(ctx, rect, name, over(rect));
                press(hits, rect, Press::Ready(which), format!("Fills everything in for a {}", name.to_lowercase()));
                at = rect.right() + 4.0;
            }
        }
        let mut y = panel.y + 50.0;
        label(ctx.canvas, font, "Name", x, y + 5.0, muted);
        boxed(ctx, hits, Rect::new(x + 84.0, y, 230.0, 26.0), Spot::Name, &dialog.kind.name, "SpawnPoint", "What scripts call it, with a capital letter");
        label(ctx.canvas, font, "What it is", x + 336.0, y + 5.0, muted);
        let about = Rect::new(x + 408.0, y, right - x - 408.0, 26.0);
        boxed(ctx, hits, about, Spot::About, &dialog.kind.about, "Where a team begins", "Shown wherever somebody can choose it");
        y += 38.0;
        label(ctx.canvas, font, "Icon", x, y + 5.0, muted);
        let color = color_of(dialog.kind.color);
        for (at, name) in ICONS.iter().enumerate() {
            let cell = Rect::new(x + 84.0 + (at % 16) as f32 * 30.0, y + (at / 16) as f32 * 30.0, 28.0, 28.0);
            let is_chosen = dialog.kind.icon == at;
            if is_chosen || over(cell) {
                ctx.canvas.rounded_rect(cell, 5.0, if is_chosen { t.accent_tint() } else { t.hover });
            }
            paint_disc(ctx.canvas, font, cell.expand(-4.0), Some(name), if is_chosen { color } else { t.readable_muted() }, is_chosen);
            press(hits, cell, Press::Icon(at), (*name).into());
        }
        let look = x + 84.0 + 16.0 * 30.0 + 22.0;
        for (at, (name, rgb)) in COLORS.iter().enumerate() {
            let cell = Rect::new(look + (at % 4) as f32 * 30.0, y + (at / 4) as f32 * 30.0, 28.0, 28.0);
            if dialog.kind.color == *rgb {
                ctx.canvas.stroke_rect(cell, 6.0, 1.5, t.text);
            }
            ctx.canvas.rounded_rect(cell.expand(-4.0), 4.0, color_of(*rgb));
            press(hits, cell, Press::Color(at), (*name).into());
        }
        let mut at = look;
        for (shape, name, hint) in [
            (Shape::Point, "Place", "Only the icon"),
            (Shape::Figure, "Somebody", "A figure of 1.8 m stands there and shows which way it looks"),
            (Shape::Volume, "Room", "A box that notices who comes in"),
        ] {
            let rect = Rect::new(at, y + 63.0, font.measure(name, 13.0).x + 14.0, 24.0);
            pill(ctx, rect, name, dialog.kind.shape == shape);
            press(hits, rect, Press::Shape(shape), hint.into());
            at = rect.right() + 3.0;
        }
        y += 102.0;
        // The values, each in a line of its own.
        let foot = panel.bottom() - 52.0;
        let shown = dialog.shown();
        let wide = right - x;
        let code_height = (shown.lines().count() as f32 * CODE + 34.0).min((foot - y) * 0.45);
        let list = Rect::new(x, y + 22.0, wide, (foot - code_height - y - 30.0).max(LINE));
        let columns = [0.0, 0.17, 0.315, 0.45, 0.65].map(|share| x + share * wide);
        for (title, at) in ["Value", "What it is", "Usually", "From, to or words", "Says"].into_iter().zip(columns) {
            label(ctx.canvas, font, title, at + 2.0, y, muted);
        }
        let tall = (dialog.kind.values.len() + 1) as f32 * (LINE + 3.0);
        dialog.over.set((tall - list.height).max(0.0));
        dialog.list.set(list);
        let scroll = dialog.scroll.min(dialog.over.get());
        for (number, value) in dialog.kind.values.iter().enumerate() {
            let row = Rect::new(x, list.y + number as f32 * (LINE + 3.0) - scroll, wide, LINE);
            // Half a line would be painted over what is around the list.
            if row.y < list.y - 1.0 || row.bottom() > list.bottom() + 1.0 {
                continue;
            }
            let cell = |column: usize| {
                let end = columns.get(column + 1).copied().unwrap_or(right - 58.0);
                Rect::new(columns[column], row.y, end - columns[column] - 6.0, 25.0)
            };
            let spot = |part| Spot::Value(number, part);
            boxed(ctx, hits, cell(0), spot(Part::Name), &value.name, "team", "What scripts call it");
            let ty = cell(1);
            ctx.canvas.rounded_rect(ty, 4.0, if over(ty) { t.hover } else { t.raised() });
            ctx.canvas.clipped(ty, |canvas| label(canvas, font, value.ty.is_called(), ty.x + 7.0, ty.y + 4.0, t.text));
            if let Type::Other(_) = value.ty {
                hits.push(Region::new(ty, Hit::KindDialog(Press::Nothing), "Only the text of the script changes this one"));
            } else {
                press(hits, ty, Press::Types(number), "Choose what it is".into());
            }
            let usual = cell(2);
            if value.ty == Type::YesNo {
                let is_on = value.usual == "true";
                pill(ctx, usual, if is_on { "Yes" } else { "No" }, is_on);
                press(hits, usual, Press::YesNo(number), "What it is where nobody says otherwise".into());
            } else {
                let empty = match value.ty {
                    Type::OneOf => value.words().first().cloned().unwrap_or_default(),
                    _ => value.ty.begins().to_owned(),
                };
                boxed(ctx, hits, usual, spot(Part::Usual), &value.usual, &empty, "What it is where nobody says otherwise");
            }
            let range = cell(3);
            match value.ty {
                Type::Number | Type::Whole => {
                    let half = Rect::new(range.x, range.y, range.width * 0.5 - 3.0, range.height);
                    boxed(ctx, hits, half, spot(Part::Low), &value.low, "any", "The smallest that it may be");
                    let half = Rect::new(half.right() + 6.0, range.y, half.width, range.height);
                    boxed(ctx, hits, half, spot(Part::High), &value.high, "any", "The largest that it may be");
                }
                Type::OneOf => boxed(ctx, hits, range, spot(Part::Choices), &value.choices, "red, blue", "The words to choose from"),
                _ => {}
            }
            boxed(ctx, hits, cell(4), spot(Part::Hint), &value.hint, "Shown beside it", "What the inspector says about it");
            if can_be_each(value) {
                let rect = Rect::new(right - 56.0, row.y, 26.0, 25.0);
                let is_on = dialog.kind.each == Some(number);
                pill(ctx, rect, "1\u{d7}", is_on);
                press(hits, rect, Press::Each(number), "A scene needs one place for each that it can be".into());
            }
            let gone = Rect::new(right - 24.0, row.y, 24.0, 25.0);
            icon(ctx.canvas, font, gone, "trash", "\u{d7}", if over(gone) { t.text } else { muted });
            press(hits, gone, Press::Remove(number), format!("Take {} away", if value.name.is_empty() { "it" } else { &value.name }));
        }
        let add = Rect::new(x, list.y + dialog.kind.values.len() as f32 * (LINE + 3.0) - scroll, 110.0, 25.0);
        if add.bottom() <= list.bottom() + 1.0 {
            icon_button(ctx, add, Some(("add", "+")), "Add a value", Button::Secondary, over(add));
            press(hits, add, Press::Add, "Something that each place can have its own of".into());
        }
        let code = Rect::new(x, foot - code_height, wide, code_height - 6.0);
        ctx.canvas.rounded_rect(code, 6.0, t.sunken());
        let file = dialog.old.as_ref().map_or(FILE.to_owned(), |(_, path, _)| self.short_path(path));
        label(ctx.canvas, font, &format!("What Hex writes into {file}"), code.x + 10.0, code.y + 5.0, muted);
        if let Some((_, goes_along)) = dialog.ready {
            let says = "With what it does";
            let wide = font.measure(says, 13.0).x + 16.0;
            let rect = Rect::new(code.right() - wide - 5.0, code.y + 3.0, wide, 21.0);
            pill(ctx, rect, says, goes_along);
            press(hits, rect, Press::Rule, "A behaviour that makes it work goes along with every one that is placed".into());
        }
        let lines = Rect::new(code.x, code.y + 26.0, code.width, code.height - 29.0);
        dialog.code.set(code);
        dialog.code_over.set((shown.lines().count() as f32 * CODE - lines.height).max(0.0));
        let from = dialog.code_scroll.min(dialog.code_over.get());
        ctx.canvas.clipped(lines, |canvas| {
            for (at, line) in shown.lines().enumerate() {
                let y = lines.y + at as f32 * CODE - from;
                if y + CODE < lines.y || y > lines.bottom() {
                    continue;
                }
                let line = line.replace("    ", "      ");
                label(canvas, font, &line, lines.x + 10.0, y, t.text.with_alpha(0.85));
            }
        });
        // The foot: what is wrong, and the two buttons.
        let title = if dialog.old.is_some() { "Change it" } else { "Make it" };
        let write = Rect::new(right - 110.0, panel.bottom() - 40.0, 110.0, 27.0);
        icon_button(ctx, write, None, title, Button::Go, over(write));
        press(hits, write, Press::Write, "Writes the script (Enter). One undo takes it back".into());
        let leave = Rect::new(write.x - 92.0, write.y, 84.0, 27.0);
        icon_button(ctx, leave, None, "Cancel", Button::Secondary, over(leave));
        press(hits, leave, Press::Close, "Close without writing (Esc)".into());
        let says = Rect::new(x, write.y, leave.x - x - 10.0, 27.0);
        ctx.canvas.clipped(says, |canvas| {
            if let Some(fault) = &dialog.fault {
                label(canvas, font, fault, says.x, says.y + 5.0, t.danger);
            } else if !dialog.renamed().is_empty() {
                label(canvas, font, "Every file that says an old name is shown before anything is written", says.x, says.y + 5.0, muted);
            }
        });
        if let Some(number) = dialog.types {
            let top = list.y + number as f32 * (LINE + 3.0) - scroll + 27.0;
            let height = TYPES.len() as f32 * 24.0 + 8.0;
            let menu = Rect::new(columns[1], top.min(panel.bottom() - height - 8.0), 150.0, height);
            ctx.canvas.rounded_rect(menu, 6.0, t.floating());
            ctx.canvas.stroke_rect(menu, 6.0, 1.0, t.hairline_strong());
            for (which, (_, name)) in TYPES.iter().enumerate() {
                let row = Rect::new(menu.x + 3.0, menu.y + 4.0 + which as f32 * 24.0, menu.width - 6.0, 23.0);
                if over(row) {
                    ctx.canvas.rounded_rect(row, 4.0, t.hover);
                }
                label(ctx.canvas, font, name, row.x + 7.0, row.y + 3.0, t.text);
                press(hits, row, Press::Is(number, which), String::new());
            }
        }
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
