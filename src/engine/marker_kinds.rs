//! The kinds of markers that a project has: what one says of itself, its name, its icon and color, and the values that each place
//! has. It is a `component` with a `@marker` in a script. In a script that somebody wrote by hand only what was changed is touched.
//! The kinds that most games need come with a behaviour that makes them work. [`card`] is where somebody makes one or changes it.

mod card;

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use hidl_compiler::markers::{self, ICONS, Shape};
use hidl_syntax::{Ast, NodeId, NodeKind};
use horizon_core::Rect;

pub(crate) use card::{KindCard, KindView, Wants};

use super::document::{FileChange, instance_name, script_enums};
use super::markers3d::COLORS;
use super::project_names::{What, why_no_name, with_tag};
use super::{EngineWorkspaceView, Tab};

/// The script that new kinds go into.
const FILE: &str = "scripts/Markers.hor";

/// What makes the ready kinds work. A name in double braces is what the card calls the kind or one of its values.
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

/// What a value is, as the card says it.
#[derive(Clone, Debug, PartialEq)]
enum Type {
    Number,
    Whole,
    YesNo,
    Text,
    OneOf,
    Color,
    /// A file of one of the kinds that `@asset` has.
    File(&'static str),
    /// Something the card has no word for. It stays as the script has it.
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
    /// The annotations that the card has no place for.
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

/// A kind while somebody makes it or changes it.
#[derive(Clone, Debug)]
struct Draft {
    /// The kind as its script has it, with that script. Nothing for a new one.
    old: Option<(Kind, PathBuf, String)>,
    kind: Kind,
    /// The enums of the project, and those that a file other than the kind's own declares.
    enums: BTreeMap<String, Vec<String>>,
    /// The ready kind it began with, and whether the script of that one goes along.
    ready: Option<(usize, bool)>,
}

impl Default for Draft {
    fn default() -> Self {
        Self::new(Kind::empty(), None, BTreeMap::new())
    }
}

impl Draft {
    fn new(kind: Kind, old: Option<(Kind, PathBuf, String)>, enums: BTreeMap<String, Vec<String>>) -> Self {
        Self { old, kind, enums, ready: None }
    }

    /// Takes one of the ready kinds in the place of what is there, or an empty one.
    fn begin_with(&mut self, which: Option<usize>) {
        self.kind = which.map_or_else(Kind::empty, Kind::ready);
        self.ready = which.map(|which| (which, true));
        self.name_enums();
    }

    /// Whether there is something in it that would be lost.
    fn is_changed(&self) -> bool {
        match (&self.old, self.ready) {
            (Some((old, ..)), _) => self.kind != *old,
            (None, Some((which, _))) => {
                let mut untouched = Self { enums: self.enums.clone(), ..Self::default() };
                untouched.begin_with(Some(which));
                self.kind != untouched.kind
            }
            (None, None) => self.kind != Kind::empty(),
        }
    }

    /// Gives a value another type. What it was before goes, unless both are numbers.
    fn set_type(&mut self, at: usize, ty: Type) {
        let Some(value) = self.kind.values.get_mut(at).filter(|value| value.ty != ty) else { return };
        if !ty.is_number() || !value.ty.is_number() {
            value.usual = ty.begins().into();
            (value.low, value.high) = (String::new(), String::new());
        }
        (value.ty, value.role) = (ty, "");
        self.name_enums();
    }

    fn remove(&mut self, at: usize) {
        if at >= self.kind.values.len() {
            return;
        }
        self.kind.values.remove(at);
        self.kind.each = match self.kind.each {
            Some(each) if each == at => None,
            Some(each) if each > at => Some(each - 1),
            each => each,
        };
    }

    /// Adds an empty value and answers with its number.
    fn add(&mut self) -> usize {
        self.kind.values.push(Value::new("", Type::Number, "0", ""));
        self.kind.values.len() - 1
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

    /// Why the name of the kind can't be as it is.
    fn name_is_wrong(&self) -> Option<String> {
        let name = &self.kind.name;
        let is_large = name.starts_with(|first: char| first.is_ascii_uppercase());
        why_no_name(name).or_else(|| (!is_large).then(|| "The name of a kind begins with a capital letter.".into()))
    }

    /// Brings what follows from the values up to date: each enum gets its name, the one it has or that of its value.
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
        // What a scene needs one for each of may not be countable any more.
        self.kind.each = self.kind.each.filter(|at| self.kind.values.get(*at).is_some_and(can_be_each));
    }

    /// The first thing that is wrong, as a sentence.
    fn wrong(&self) -> Option<String> {
        let why = |name: &str, what: &str| why_no_name(name).map(|why| if name.is_empty() { format!("{what} needs a name.") } else { why });
        if self.kind.name.is_empty() {
            return Some("The kind needs a name.".into());
        }
        if let Some(why) = self.name_is_wrong() {
            return Some(why);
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
}

/// What the view and the program, which has the card, tell each other.
#[derive(Default)]
pub(super) struct KindSlot {
    /// The card, until the program has opened it, and what it belongs beside.
    asked: Option<(Box<KindCard>, Option<Rect>)>,
    is_open: bool,
}

impl EngineWorkspaceView {
    fn all_enums(&self) -> BTreeMap<String, Vec<String>> {
        self.inspector.enums.iter().map(|(name, words, _)| (name.clone(), words.iter().map(|word| word.to_string()).collect())).collect()
    }

    /// Asks the program for the card with a new kind.
    pub(crate) fn new_kind(&mut self) {
        (self.popup, self.edit, self.popover) = (None, None, None);
        if self.root.is_none() {
            self.result(Err("Open the folder of a project first.".into()));
            return;
        }
        let draft = Draft::new(Kind::empty(), None, self.all_enums());
        self.ask_for_kind(KindCard::of(draft, FILE.to_owned()));
    }

    /// The same with one that is there.
    pub(super) fn edit_kind(&mut self, name: &str) {
        (self.popup, self.edit, self.popover) = (None, None, None);
        let Some(file) = self.names.index.kind(name).map(|kind| kind.file.clone()) else { return };
        let enums = self.all_enums();
        let source = std::fs::read_to_string(&file).unwrap_or_default();
        match read(&source, name, &enums) {
            Some(kind) => {
                let shown = self.short_path(&file);
                let draft = Draft::new(kind.clone(), Some((kind, file, source)), enums);
                self.ask_for_kind(KindCard::of(draft, shown));
            }
            None => {
                self.push_console(format!("{name} can't be shown as a card, so its script is open"), false);
                self.files_to_open.push((file, None));
            }
        }
    }

    /// The card stands beside what was pressed for it.
    fn ask_for_kind(&mut self, card: KindCard) {
        let hits = self.hits.borrow();
        let pressed = self.hover.and_then(|point| hits.iter().rev().find(|region| region.area.contains(point)));
        let about = pressed.map(|region| region.area);
        drop(hits);
        self.kind = KindSlot { asked: Some((Box::new(card), about)), is_open: true };
    }

    pub(crate) const fn wants_kind_card(&self) -> bool {
        self.kind.asked.is_some()
    }

    /// The card that is to open, and what it belongs beside.
    pub(crate) fn take_kind_card(&mut self) -> Option<(KindCard, Option<Rect>)> {
        self.kind.asked.take().map(|(card, about)| (*card, about))
    }

    /// Keeps a card for as long as the workspace is out of sight. It opens again with it.
    pub(crate) fn keep_kind_card(&mut self, card: KindCard) {
        self.kind.asked = Some((Box::new(card), None));
    }

    /// Whether the card is still about something. It isn't once another project is open.
    pub(crate) const fn has_kind(&self) -> bool {
        self.kind.is_open
    }

    pub(crate) fn end_kind(&mut self) {
        self.kind = KindSlot::default();
    }

    /// Why a value can't go, if places of the project give one.
    pub(crate) fn why_value_stays(&self, card: &KindCard, at: usize) -> Option<String> {
        self.why_stays(&card.draft, card.draft.kind.values.get(at)?)
    }

    fn why_stays(&self, draft: &Draft, value: &Value) -> Option<String> {
        let ((kind, ..), name) = draft.old.as_ref().zip(value.was.as_ref())?;
        let entities = self.names.index.files.values().flat_map(|file| &file.entities).flat_map(|entity| &entity.kinds);
        let given = entities.filter(|mark| mark.kind == kind.name && mark.fields.iter().any(|(field, _)| field == name)).count();
        let says = match given {
            0 => return None,
            1 => "One place gives".to_owned(),
            _ => format!("{given} places give"),
        };
        Some(format!("{says} {} a value, so it can't go yet. Take it out there first.", value.name))
    }

    /// Writes the script, and with other names every file that says them. What is wrong comes back as a sentence.
    pub(crate) fn write_kind(&mut self, card: &mut KindCard) -> Result<(), String> {
        self.written_kind(&mut card.draft)?;
        self.end_kind();
        Ok(())
    }

    fn written_kind(&mut self, draft: &mut Draft) -> Result<(), String> {
        let Some(root) = self.root.clone() else { return Ok(()) };
        draft.name_enums();
        if let Some(why) = draft.wrong() {
            return Err(why);
        }
        // A place may have got one since it was taken out of the card.
        let mut gone = draft.old.iter().flat_map(|(old, ..)| &old.values).filter(|old| draft.kind.values.iter().all(|value| value.was != old.was));
        if let Some(why) = gone.find_map(|value| self.why_stays(draft, value)) {
            return Err(why);
        }
        let name = draft.kind.name.clone();
        let is_new = draft.old.is_none();
        let is_other = draft.old.as_ref().is_none_or(|(old, ..)| old.name != name);
        let is_there = self.inspector.scripts.contains_key(&name) || horizon_components(&name);
        if is_other && is_there {
            return Err(format!("There is something called {name} already."));
        }
        let rule = draft.rule();
        if rule.is_some() && self.inspector.scripts.contains_key(&format!("{name}Rule")) {
            return Err(format!("There is something called {name}Rule already. Take another name, or leave the script out."));
        }
        let path = draft.old.as_ref().map_or_else(|| root.join(FILE), |(_, path, _)| path.clone());
        let before = match std::fs::read_to_string(&path) {
            Err(why) if is_new && why.kind() == std::io::ErrorKind::NotFound => String::new(),
            text => text.map_err(|why| format!("The script can't be read, {why}"))?,
        };
        if draft.old.as_ref().is_some_and(|(.., text)| *text != before) {
            return Err("The script has changed in the meantime. Open the kind again.".into());
        }
        // An enum of another file belongs to others too.
        let own: Vec<_> = script_enums(&before).into_iter().map(|(name, _)| name).collect();
        let strange = draft.kind.values.iter().find(|value| {
            value.ty == Type::OneOf && !own.contains(&value.of) && draft.enums.get(&value.of).is_some_and(|words| *words != value.words())
        });
        if let Some(value) = strange {
            return Err(format!("The words of {} are in another script, as {}. Change them there.", value.name, value.of));
        }
        let after = draft.script(&before)?;
        let names = draft.renamed();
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
            self.names.look_for(&root, &self.files(), shown, script, names);
            (self.list.is_looking, self.list.asked) = (true, None);
            self.children.dock.get_mut().tab = Tab::Markers;
        }
        self.names.forget();
        if is_new && self.is_3d() {
            self.place_kind(&name);
        }
        Ok(())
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
            let mut draft = Draft::new(Kind::empty(), None, BTreeMap::new());
            draft.begin_with(Some(which));
            assert_eq!(draft.wrong(), None);
            let text = draft.script("").unwrap();
            assert_eq!(text, draft.shown(), "what is shown is what is written");
            assert!(text.contains(&format!("behaviour {}Rule() {{", draft.kind.name)), "{text}");
            let parsed = hidl_syntax::parse(&text, Default::default());
            assert!(parsed.errors.is_empty(), "{text}\n{:?}", parsed.errors);
            assert_eq!(as_formatted("", text.clone()), text);
            let kinds = markers::kinds(&parsed.ast, &BTreeMap::new());
            assert_eq!((kinds.len(), &*kinds[0].name), (1, &*draft.kind.name));
            assert_eq!(kinds[0].needs.is_some(), which == 0);
            // What was written is what the card shows when it is opened again.
            let mut again = read(&text, &draft.kind.name, &enums(&text)).unwrap();
            for (value, written) in again.values.iter_mut().zip(&draft.kind.values) {
                (value.was, value.role) = (None, written.role);
            }
            if which == 0 {
                again.values[0].usual.clear();
            }
            assert_eq!(again, draft.kind);
            // A second one goes below it.
            let both = Draft::new(Kind { name: "Other".into(), ..Kind::empty() }, None, enums(&text)).script(&text).unwrap();
            assert!(both.starts_with(&text) && both.contains("component Other"), "{both}");
        }
    }

    /// All four, one after the other, as a project has them that uses every one.
    fn all_ready() -> String {
        (0..4).fold(String::new(), |before, which| {
            let mut draft = Draft::new(Kind::empty(), None, enums(&before));
            draft.begin_with(Some(which));
            draft.script(&before).unwrap()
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
        let mut draft = Draft::new(Kind::empty(), None, BTreeMap::new());
        draft.begin_with(Some(3));
        (draft.kind.name, draft.kind.values[0].name) = ("Flag".into(), "number".into());
        let text = draft.script("").unwrap();
        assert!(text.contains("behaviour FlagRule()") && text.contains("flag: Flag") && text.contains("me.flag.number"), "{text}");
        assert!(!text.contains("Checkpoint") && !text.contains("order:") && !text.contains(".order"), "{text}");
        assert_eq!(all_ready().matches("var last_checkpoint").count(), 1);
        // Without the value that it asks for, or if nobody wants it, only the kind is written.
        for change in [|draft: &mut Draft| drop(draft.kind.values.remove(0)), |draft: &mut Draft| draft.ready = Some((3, false))] {
            let mut draft = Draft::new(Kind::empty(), None, BTreeMap::new());
            draft.begin_with(Some(3));
            change(&mut draft);
            let text = draft.script("").unwrap();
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
            Draft::new(kind, None, BTreeMap::new()).wrong()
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
        let mut draft = Draft::new(Kind::empty(), None, there.clone());
        draft.begin_with(Some(0));
        assert_eq!(draft.kind.values[0].of, "PlayerStartTeam");
        draft.kind.values[0].choices = "cats, dogs".into();
        draft.name_enums();
        assert_eq!(draft.kind.values[0].of, "Team", "the same words are the same choice");
        assert!(!draft.script("").unwrap().contains("enum"));
    }
}
