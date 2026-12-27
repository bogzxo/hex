//! The HIDL language server's Hex protocol (WP-3.9) as typed data: the `hidl/*` requests the designer makes, the
//! replies it reads, and the typed values they carry. See `hidl/docs/agent/language/hex-protocol.md`.
//!
//! This is only data and reading it. No request is sent from here and nothing is run: the app owns the connection
//! (`app/designer.rs` sends what [`super::service`] queues and hands the answers back). Every reader is tolerant: a
//! field the server leaves out is `None` or empty, a node it writes that this does not understand is skipped, never
//! an error, so an older or newer server still gives the designer what it can read.

use serde_json::{Map, Number, Value, json};

pub const PROTOCOL: i64 = 1;

pub const CAPABILITIES_REQUEST: &str = "hidl/capabilities";
pub const LAYOUT_TREE_REQUEST: &str = "hidl/layoutTree";
pub const NODE_AT_REQUEST: &str = "hidl/nodeAt";
pub const PREVIEW_REQUEST: &str = "hidl/preview";
pub const SWATCHES_REQUEST: &str = "hidl/swatches";
pub const ASSET_THUMBNAIL_REQUEST: &str = "hidl/assetThumbnail";
pub const DESIGNER_EDIT_REQUEST: &str = "hidl/designerEdit";

/// Most operations the server takes in one `hidl/designerEdit`.
pub const MAX_OPERATIONS: usize = 256;

/* Values */

/// A property value as the server types it. The tag is authoritative: `1` is an [`Int`](Self::Int), `1.0` a
/// [`Float`](Self::Float).
#[derive(Clone, Debug, PartialEq)]
pub enum WireValue {
    Int(i64),
    Float(f64),
    Measure { value: f64, integral: bool, unit: String },
    Size { width: u64, height: u64 },
    Version(String),
    Bool(bool),
    Null,
    Text(String),
    /// Components are 0 to 1. `literal` is how it was written, empty when it was not written as a literal.
    Color { rgba: [f32; 4], literal: String },
    Locale { key: String, relative: bool, arguments: bool },
    Asset(String),
    Word(String),
    Path(String),
    Reference(String),
    Tuple(Vec<WireValue>),
    List(Vec<WireValue>),
    Object(Vec<(String, WireValue)>),
    /// The value is a child component, see the node's `slot`.
    Component,
    /// Anything that is only known by running it.
    Expression(String),
}

fn number(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn text_of(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn color_component(color: &Value, key: &str) -> Option<f32> {
    color.get(key).and_then(Value::as_f64).map(|component| component as f32)
}

impl WireValue {
    pub fn from_json(value: &Value) -> Option<Self> {
        Self::read(value, 0)
    }

    fn read(value: &Value, depth: usize) -> Option<Self> {
        if depth > 24 {
            return None;
        }
        let tag = value.get("type")?.as_str()?;
        Some(match tag {
            "int" => Self::Int(value.get("value")?.as_i64()?),
            "float" => Self::Float(value.get("value")?.as_f64()?),
            "measure" => {
                let raw = value.get("value")?;
                Self::Measure {
                    value: raw.as_f64()?,
                    integral: value
                        .get("integral")
                        .and_then(Value::as_bool)
                        .unwrap_or(raw.is_i64() || raw.is_u64()),
                    unit: text_of(value, "unit")?,
                }
            }
            "size" => Self::Size {
                width: value.get("width")?.as_u64()?,
                height: value.get("height")?.as_u64()?,
            },
            "version" => Self::Version(text_of(value, "value")?),
            "bool" => Self::Bool(value.get("value")?.as_bool()?),
            "null" => Self::Null,
            "text" => Self::Text(text_of(value, "value")?),
            "color" => {
                let literal = text_of(value, "literal").unwrap_or_default();
                let rgba = match value.get("color") {
                    Some(color) => [
                        color_component(color, "red")?,
                        color_component(color, "green")?,
                        color_component(color, "blue")?,
                        color_component(color, "alpha").unwrap_or(1.0),
                    ],
                    None => parse_color_literal(&literal)?,
                };
                Self::Color { rgba, literal }
            }
            "locale" => Self::Locale {
                key: text_of(value, "key")?,
                relative: value.get("relative").and_then(Value::as_bool).unwrap_or(false),
                arguments: value.get("arguments").and_then(Value::as_bool).unwrap_or(false),
            },
            "asset" => Self::Asset(text_of(value, "path")?),
            "word" => Self::Word(text_of(value, "value")?),
            "path" => Self::Path(text_of(value, "value")?),
            "reference" => Self::Reference(text_of(value, "value")?),
            "tuple" | "list" => {
                let items = value
                    .get("items")?
                    .as_array()?
                    .iter()
                    .map(|item| Self::read(item, depth + 1))
                    .collect::<Option<Vec<_>>>()?;
                if tag == "tuple" { Self::Tuple(items) } else { Self::List(items) }
            }
            "object" => Self::Object(
                value
                    .get("fields")?
                    .as_array()?
                    .iter()
                    .map(|field| Some((text_of(field, "name")?, Self::read(field.get("value")?, depth + 1)?)))
                    .collect::<Option<Vec<_>>>()?,
            ),
            "component" => Self::Component,
            "expression" => Self::Expression(text_of(value, "source")?),
            _ => return None,
        })
    }

    /// The tag the server knows it by.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Measure { .. } => "measure",
            Self::Size { .. } => "size",
            Self::Version(_) => "version",
            Self::Bool(_) => "bool",
            Self::Null => "null",
            Self::Text(_) => "text",
            Self::Color { .. } => "color",
            Self::Locale { .. } => "locale",
            Self::Asset(_) => "asset",
            Self::Word(_) => "word",
            Self::Path(_) => "path",
            Self::Reference(_) => "reference",
            Self::Tuple(_) => "tuple",
            Self::List(_) => "list",
            Self::Object(_) => "object",
            Self::Component => "component",
            Self::Expression(_) => "expression",
        }
    }

    /// The value as it is written in a request.
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("type".to_owned(), json!(self.type_name()));
        match self {
            Self::Int(n) => {
                out.insert("value".to_owned(), json!(n));
            }
            Self::Float(f) => {
                out.insert("value".to_owned(), number(*f));
            }
            Self::Measure { value, integral, unit } => {
                let written = if *integral && value.fract() == 0.0 && value.abs() < 9.0e15 {
                    json!(*value as i64)
                } else {
                    number(*value)
                };
                out.insert("value".to_owned(), written);
                out.insert("integral".to_owned(), json!(integral));
                out.insert("unit".to_owned(), json!(unit));
            }
            Self::Size { width, height } => {
                out.insert("width".to_owned(), json!(width));
                out.insert("height".to_owned(), json!(height));
            }
            Self::Version(s) | Self::Text(s) | Self::Word(s) | Self::Path(s) | Self::Reference(s) => {
                out.insert("value".to_owned(), json!(s));
            }
            Self::Bool(b) => {
                out.insert("value".to_owned(), json!(b));
            }
            Self::Null | Self::Component => {}
            Self::Color { rgba, literal } => {
                out.insert(
                    "color".to_owned(),
                    json!({ "red": rgba[0], "green": rgba[1], "blue": rgba[2], "alpha": rgba[3] }),
                );
                if !literal.is_empty() {
                    out.insert("literal".to_owned(), json!(literal));
                }
            }
            Self::Locale { key, relative, .. } => {
                out.insert("key".to_owned(), json!(key));
                out.insert("relative".to_owned(), json!(relative));
            }
            Self::Asset(path) => {
                out.insert("path".to_owned(), json!(path));
            }
            Self::Tuple(items) | Self::List(items) => {
                out.insert("items".to_owned(), Value::Array(items.iter().map(Self::to_json).collect()));
            }
            Self::Object(fields) => {
                out.insert(
                    "fields".to_owned(),
                    Value::Array(
                        fields
                            .iter()
                            .map(|(name, value)| json!({ "name": name, "value": value.to_json() }))
                            .collect(),
                    ),
                );
            }
            Self::Expression(source) => {
                out.insert("source".to_owned(), json!(source));
            }
        }
        Value::Object(out)
    }

    /// The value as HIDL writes it, for the inspector to show and for a field to start from.
    pub fn source(&self) -> String {
        match self {
            Self::Int(n) => n.to_string(),
            Self::Float(f) => float_source(*f),
            Self::Measure { value, integral, unit } => {
                if *integral && value.fract() == 0.0 {
                    format!("{}{unit}", *value as i64)
                } else {
                    format!("{}{unit}", float_source(*value).trim_end_matches(".0"))
                }
            }
            Self::Size { width, height } => format!("{width}x{height}"),
            Self::Version(s) | Self::Word(s) | Self::Path(s) => s.clone(),
            Self::Bool(b) => b.to_string(),
            Self::Null | Self::Component => "null".to_owned(),
            Self::Text(s) => quote(s),
            Self::Color { rgba, literal } => {
                if literal.is_empty() {
                    color_literal(*rgba)
                } else {
                    literal.clone()
                }
            }
            Self::Locale { key, relative, .. } => {
                if *relative { format!("$.{key}") } else { format!("${key}") }
            }
            Self::Asset(path) => format!("asset({})", quote(path)),
            Self::Reference(s) => format!("ref {s}"),
            Self::Tuple(items) => format!("({})", join(items)),
            Self::List(items) => format!("[{}]", join(items)),
            Self::Object(fields) => {
                let inner: Vec<String> = fields.iter().map(|(name, value)| format!("{name}: {}", value.source())).collect();
                format!("{{ {} }}", inner.join(", "))
            }
            Self::Expression(source) => source.clone(),
        }
    }

    /// Whether only running the layout would tell what this is.
    pub fn is_dynamic(&self) -> bool {
        matches!(self, Self::Expression(_) | Self::Path(_) | Self::Reference(_))
    }

    /// A number, from an int, a float or a measure.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Int(n) => Some(*n as f64),
            Self::Float(f) => Some(*f),
            Self::Measure { value, .. } => Some(*value),
            _ => None,
        }
    }

    /// Two numbers, from a tuple of two, a size or a lone number.
    pub fn as_pair(&self) -> Option<(f64, f64)> {
        match self {
            Self::Tuple(items) if items.len() == 2 => Some((items[0].as_number()?, items[1].as_number()?)),
            Self::Size { width, height } => Some((*width as f64, *height as f64)),
            other => other.as_number().map(|n| (n, n)),
        }
    }

    pub fn as_color(&self) -> Option<[f32; 4]> {
        match self {
            Self::Color { rgba, .. } => Some(*rgba),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) | Self::Word(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The same kind of value with another number, for a slider or a handle to write back what it changed.
    pub fn with_number(&self, to: f64) -> Self {
        match self {
            Self::Int(_) => Self::Int(to.round() as i64),
            Self::Measure { integral, unit, .. } => Self::Measure {
                value: if *integral { to.round() } else { to },
                integral: *integral,
                unit: unit.clone(),
            },
            _ => Self::Float(to),
        }
    }
}

fn join(items: &[WireValue]) -> String {
    items.iter().map(WireValue::source).collect::<Vec<_>>().join(", ")
}

fn float_source(value: f64) -> String {
    let written = format!("{value}");
    if written.contains(['.', 'e', 'E']) || !value.is_finite() { written } else { format!("{written}.0") }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// `0xRRGGBB`, or `0xRRGGBBAA` when it is not solid.
pub fn color_literal(rgba: [f32; 4]) -> String {
    let byte = |component: f32| (component.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b, a) = (byte(rgba[0]), byte(rgba[1]), byte(rgba[2]), byte(rgba[3]));
    if a == 255 { format!("0x{r:02x}{g:02x}{b:02x}") } else { format!("0x{r:02x}{g:02x}{b:02x}{a:02x}") }
}

/// Reads `0xRRGGBB`, `0xRRGGBBAA`, `#rrggbb` and `#rrggbbaa`.
pub fn parse_color_literal(text: &str) -> Option<[f32; 4]> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .or_else(|| text.strip_prefix('#'))?;
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok().map(|n| f32::from(n) / 255.0);
    match digits.len() {
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 1.0]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

/* Ranges and ids */

/// A place of the document the way the server counts it: 0-based line, column in UTF-16 units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct WirePosition {
    pub line: u32,
    pub character: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WireRange {
    pub start: WirePosition,
    pub end: WirePosition,
}

impl WireRange {
    pub fn contains(&self, at: WirePosition) -> bool {
        self.start <= at && at <= self.end
    }

    fn read(value: Option<&Value>) -> Option<Self> {
        let value = value?;
        let at = |part: &Value| {
            Some(WirePosition {
                line: part.get("line")?.as_u64()? as u32,
                character: part.get("character")?.as_u64()? as u32,
            })
        };
        Some(Self {
            start: at(value.get("start")?)?,
            end: at(value.get("end")?)?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "start": { "line": self.start.line, "character": self.start.character },
            "end": { "line": self.end.line, "character": self.end.character },
        })
    }
}

/// An index path such as `0.1.2`: the third child of the second child of the root. Only good for the version of the
/// document it was read at.
pub fn id_parent(id: &str) -> Option<&str> {
    id.rsplit_once('.').map(|(parent, _)| parent)
}

/// The place among its siblings an id names.
pub fn id_index(id: &str) -> Option<usize> {
    id.rsplit('.').next().and_then(|last| last.parse().ok())
}

/* The layout tree */

#[derive(Clone, Debug, PartialEq)]
pub struct WireProperty {
    pub name: String,
    /// `field`, `flag`, `computed`, `binding` or `spread`.
    pub kind: String,
    pub value: WireValue,
    /// The value as it is written.
    pub source: String,
    pub range: Option<WireRange>,
    pub value_range: Option<WireRange>,
}

impl WireProperty {
    /// Whether the designer may write this one: only a plain field is a value to set.
    pub fn is_field(&self) -> bool {
        self.kind.is_empty() || self.kind == "field"
    }

    fn read(value: &Value) -> Option<Self> {
        let name = text_of(value, "name")?;
        let source = text_of(value, "source").unwrap_or_default();
        let value_typed = value
            .get("value")
            .and_then(WireValue::from_json)
            .unwrap_or_else(|| WireValue::Expression(source.clone()));
        Some(Self {
            name,
            kind: text_of(value, "kind").unwrap_or_else(|| "field".to_owned()),
            value: value_typed,
            source,
            range: WireRange::read(value.get("range")),
            value_range: WireRange::read(value.get("valueRange")),
        })
    }
}

/// `@options(low, high)` and its like, on a component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireAnnotation {
    /// Without the `@`.
    pub name: String,
    pub source: String,
    pub range: Option<WireRange>,
}

impl WireAnnotation {
    /// What is between the parentheses, split at the commas that are not inside of a text, list or call.
    pub fn arguments(&self) -> Vec<String> {
        let Some(open) = self.source.find('(') else {
            return Vec::new();
        };
        let close = self.source.rfind(')').unwrap_or(self.source.len());
        if close <= open {
            return Vec::new();
        }
        split_arguments(&self.source[open + 1..close])
    }
}

pub fn split_arguments(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quoted = false;
    let mut current = String::new();
    let mut escaped = false;
    for c in inner.chars() {
        if quoted {
            current.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                current.push(c);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => {
                out.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() || !out.is_empty() {
        out.push(current.trim().to_owned());
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct WireRepeat {
    pub variable: String,
    pub index: Option<String>,
    pub iterable: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireCondition {
    pub source: String,
    pub negated: bool,
}

/// One component of the layout as the server reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireNode {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub style: Option<String>,
    pub slot: Option<String>,
    pub range: Option<WireRange>,
    pub name_range: Option<WireRange>,
    pub body_range: Option<WireRange>,
    pub properties: Vec<WireProperty>,
    pub handlers: Vec<String>,
    pub annotations: Vec<WireAnnotation>,
    /// `@preview` sample values, by name.
    pub preview: Vec<(String, WireValue)>,
    pub repeat: Option<WireRepeat>,
    pub condition: Option<WireCondition>,
    pub comments: Vec<String>,
    pub children: Vec<WireNode>,
}

impl WireNode {
    pub fn property(&self, name: &str) -> Option<&WireProperty> {
        self.properties.iter().find(|property| property.name == name)
    }

    pub fn annotation(&self, name: &str) -> Option<&WireAnnotation> {
        self.annotations.iter().find(|annotation| annotation.name.eq_ignore_ascii_case(name))
    }

    /// A component under a condition, a repeat or a slot is not a plain place in the layout: the server refuses to
    /// edit some of what is on it.
    pub fn is_plain(&self) -> bool {
        self.repeat.is_none() && self.condition.is_none() && self.slot.is_none()
    }

    fn read(value: &Value, depth: usize) -> Option<Self> {
        if depth > 64 {
            return None;
        }
        let id = text_of(value, "id")?;
        let mut properties: Vec<WireProperty> = value
            .get("propertyList")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(WireProperty::read).collect())
            .unwrap_or_default();
        if properties.is_empty() {
            // An older server only gives the name to source map
            if let Some(map) = value.get("properties").and_then(Value::as_object) {
                for (name, source) in map {
                    let source = source.as_str().unwrap_or_default().to_owned();
                    properties.push(WireProperty {
                        name: name.clone(),
                        kind: "field".to_owned(),
                        value: WireValue::Expression(source.clone()),
                        source,
                        range: None,
                        value_range: None,
                    });
                }
            }
        }
        Some(Self {
            id,
            kind: text_of(value, "kind").unwrap_or_default(),
            name: text_of(value, "name").filter(|name| !name.is_empty()),
            style: text_of(value, "style").filter(|style| !style.is_empty()),
            slot: text_of(value, "slot").filter(|slot| !slot.is_empty()),
            range: WireRange::read(value.get("range")),
            name_range: WireRange::read(value.get("nameRange")),
            body_range: WireRange::read(value.get("bodyRange")),
            properties,
            handlers: strings_of(value.get("handlers")),
            annotations: value
                .get("annotations")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|annotation| {
                            Some(WireAnnotation {
                                name: text_of(annotation, "name")?.trim_start_matches('@').to_owned(),
                                source: text_of(annotation, "source").unwrap_or_default(),
                                range: WireRange::read(annotation.get("range")),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            preview: value
                .get("preview")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| Some((text_of(entry, "name")?, WireValue::from_json(entry.get("value")?)?)))
                        .collect()
                })
                .unwrap_or_default(),
            repeat: value.get("repeat").and_then(|repeat| {
                Some(WireRepeat {
                    variable: text_of(repeat, "variable")?,
                    index: text_of(repeat, "index"),
                    iterable: text_of(repeat, "iterable").unwrap_or_default(),
                })
            }),
            condition: value.get("condition").map(|condition| WireCondition {
                source: text_of(condition, "source").unwrap_or_default(),
                negated: condition.get("negated").and_then(Value::as_bool).unwrap_or(false),
            }),
            comments: strings_of(value.get("comments")),
            children: value
                .get("children")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(|child| Self::read(child, depth + 1)).collect())
                .unwrap_or_default(),
        })
    }
}

fn strings_of(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// A named style of the layout.
#[derive(Clone, Debug, PartialEq)]
pub struct WireStyle {
    pub name: String,
    pub properties: Vec<WireProperty>,
}

/// What `hidl/layoutTree` answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutTree {
    pub uri: String,
    /// The version of the document the server read, `None` when the client never opened it there.
    pub version: Option<i64>,
    pub is_layout: bool,
    pub has_errors: bool,
    pub truncated: bool,
    pub nodes: Vec<WireNode>,
    pub styles: Vec<WireStyle>,
    pub selected: Option<String>,
}

impl LayoutTree {
    /// Reads the reply. `None` when it isn't an object with `nodes`, so a failed or foreign answer is not mistaken for
    /// an empty layout.
    pub fn from_json(reply: &Value) -> Option<Self> {
        let nodes = reply.get("nodes")?.as_array()?;
        Some(Self {
            uri: text_of(reply, "uri").unwrap_or_default(),
            version: reply.get("version").and_then(Value::as_i64),
            is_layout: reply.get("isLayout").and_then(Value::as_bool).unwrap_or(true),
            has_errors: reply.get("hasErrors").and_then(Value::as_bool).unwrap_or(false),
            truncated: reply.get("truncated").and_then(Value::as_bool).unwrap_or(false),
            nodes: nodes.iter().filter_map(|node| WireNode::read(node, 0)).collect(),
            styles: reply
                .get("styles")
                .and_then(Value::as_array)
                .map(|styles| {
                    styles
                        .iter()
                        .filter_map(|style| {
                            Some(WireStyle {
                                name: text_of(style, "name")?,
                                properties: style
                                    .get("properties")
                                    .and_then(Value::as_array)
                                    .map(|list| list.iter().filter_map(WireProperty::read).collect())
                                    .unwrap_or_default(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            selected: text_of(reply, "selected"),
        })
    }

    /// Every component, parents before what is inside of them, with its parent.
    pub fn walk(&self) -> Vec<(&WireNode, Option<&WireNode>)> {
        fn visit<'a>(node: &'a WireNode, parent: Option<&'a WireNode>, out: &mut Vec<(&'a WireNode, Option<&'a WireNode>)>) {
            out.push((node, parent));
            for child in &node.children {
                visit(child, Some(node), out);
            }
        }
        let mut out = Vec::new();
        for node in &self.nodes {
            visit(node, None, &mut out);
        }
        out
    }

    pub fn find(&self, id: &str) -> Option<&WireNode> {
        self.walk().into_iter().map(|(node, _)| node).find(|node| node.id == id)
    }

    pub fn find_named(&self, name: &str) -> Option<&WireNode> {
        self.walk().into_iter().map(|(node, _)| node).find(|node| node.name.as_deref() == Some(name))
    }

    pub fn parent_of(&self, id: &str) -> Option<&WireNode> {
        self.walk()
            .into_iter()
            .find(|(node, _)| node.id == id)
            .and_then(|(_, parent)| parent)
    }

    /// The innermost component whose text holds a place, the local answer to `hidl/nodeAt`.
    pub fn innermost_at(&self, at: WirePosition) -> Option<&WireNode> {
        self.walk()
            .into_iter()
            .map(|(node, _)| node)
            .filter(|node| node.range.is_some_and(|range| range.contains(at)))
            .last()
    }

    pub fn style(&self, name: &str) -> Option<&WireStyle> {
        self.styles.iter().find(|style| style.name == name)
    }
}

/* The static preview */

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireLayer {
    Own,
    Style(String),
    Sample,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WireAssetRef {
    pub path: String,
    pub kind: Option<String>,
    pub indexed: bool,
}

/// One property of a previewed component, with where its value came from and what the server worked out of it.
#[derive(Clone, Debug, PartialEq)]
pub struct WirePreviewProperty {
    pub name: String,
    pub value: WireValue,
    pub layer: WireLayer,
    pub dynamic: bool,
    /// The localised text.
    pub text: Option<String>,
    pub color: Option<[f32; 4]>,
    pub asset: Option<WireAssetRef>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WirePreviewNode {
    /// Only for a component of the previewed document.
    pub id: Option<String>,
    /// `document`, `include`, `template` or `repeat`.
    pub origin: String,
    pub item: Option<u64>,
    pub delay: Option<f64>,
    pub stand_in: bool,
    pub kind: String,
    pub name: Option<String>,
    pub style: Option<String>,
    pub conditional: bool,
    pub properties: Vec<WirePreviewProperty>,
    pub handlers: Vec<String>,
    pub children: Vec<WirePreviewNode>,
}

impl WirePreviewNode {
    pub fn property(&self, name: &str) -> Option<&WirePreviewProperty> {
        self.properties.iter().find(|property| property.name == name)
    }

    fn read(value: &Value, depth: usize) -> Option<Self> {
        if depth > 64 {
            return None;
        }
        Some(Self {
            id: text_of(value, "id"),
            origin: text_of(value, "origin").unwrap_or_else(|| "document".to_owned()),
            item: value.get("item").and_then(Value::as_u64),
            delay: value.get("delay").and_then(Value::as_f64),
            stand_in: value.get("standIn").and_then(Value::as_bool).unwrap_or(false),
            kind: text_of(value, "kind").unwrap_or_default(),
            name: text_of(value, "name").filter(|name| !name.is_empty()),
            style: text_of(value, "style").filter(|style| !style.is_empty()),
            conditional: value.get("conditional").and_then(Value::as_bool).unwrap_or(false),
            properties: value
                .get("properties")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(read_preview_property).collect())
                .unwrap_or_default(),
            handlers: strings_of(value.get("handlers")),
            children: value
                .get("children")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(|child| Self::read(child, depth + 1)).collect())
                .unwrap_or_default(),
        })
    }
}

fn read_preview_property(value: &Value) -> Option<WirePreviewProperty> {
    let layer = match value.get("layer").and_then(Value::as_str) {
        Some("style") => WireLayer::Style(text_of(value, "style").unwrap_or_default()),
        Some("sample") => WireLayer::Sample,
        _ => WireLayer::Own,
    };
    Some(WirePreviewProperty {
        name: text_of(value, "name")?,
        value: value.get("value").and_then(WireValue::from_json).unwrap_or(WireValue::Null),
        layer,
        dynamic: value.get("dynamic").and_then(Value::as_bool).unwrap_or(false),
        text: text_of(value, "text"),
        color: value.get("color").and_then(|color| {
            Some([
                color_component(color, "red")?,
                color_component(color, "green")?,
                color_component(color, "blue")?,
                color_component(color, "alpha").unwrap_or(1.0),
            ])
        }),
        asset: value.get("asset").and_then(|asset| {
            Some(WireAssetRef {
                path: text_of(asset, "path")?,
                kind: text_of(asset, "kind"),
                indexed: asset.get("indexed").and_then(Value::as_bool).unwrap_or(false),
            })
        }),
        warning: text_of(value, "warning"),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireProblem {
    pub code: String,
    pub message: String,
    pub range: Option<WireRange>,
}

/// What `hidl/preview` answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewTree {
    pub version: Option<i64>,
    pub is_layout: bool,
    pub has_errors: bool,
    pub truncated: bool,
    pub roots: Vec<WirePreviewNode>,
    pub problems: Vec<WireProblem>,
}

impl PreviewTree {
    pub fn from_json(reply: &Value) -> Option<Self> {
        let roots = reply.get("roots")?.as_array()?;
        Some(Self {
            version: reply.get("version").and_then(Value::as_i64),
            is_layout: reply.get("isLayout").and_then(Value::as_bool).unwrap_or(true),
            has_errors: reply.get("hasErrors").and_then(Value::as_bool).unwrap_or(false),
            truncated: reply.get("truncated").and_then(Value::as_bool).unwrap_or(false),
            roots: roots.iter().filter_map(|root| WirePreviewNode::read(root, 0)).collect(),
            problems: reply
                .get("problems")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .map(|problem| WireProblem {
                            code: text_of(problem, "code").unwrap_or_default(),
                            message: text_of(problem, "message").unwrap_or_default(),
                            range: WireRange::read(problem.get("range")),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// The previewed component of a document id, wherever it is in the preview (a repeat or a template shows one
    /// component many times: the first).
    pub fn find(&self, id: &str) -> Option<&WirePreviewNode> {
        fn visit<'a>(node: &'a WirePreviewNode, id: &str) -> Option<&'a WirePreviewNode> {
            if node.id.as_deref() == Some(id) {
                return Some(node);
            }
            node.children.iter().find_map(|child| visit(child, id))
        }
        self.roots.iter().find_map(|root| visit(root, id))
    }

    /// Every component with what the server worked out for it, in order.
    pub fn walk(&self) -> Vec<&WirePreviewNode> {
        fn visit<'a>(node: &'a WirePreviewNode, out: &mut Vec<&'a WirePreviewNode>) {
            out.push(node);
            for child in &node.children {
                visit(child, out);
            }
        }
        let mut out = Vec::new();
        for root in &self.roots {
            visit(root, &mut out);
        }
        out
    }
}

/* Swatches */

#[derive(Clone, Debug, PartialEq)]
pub struct DocumentSwatch {
    pub range: Option<WireRange>,
    pub rgba: [f32; 4],
    pub literal: String,
    pub presentations: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeSwatch {
    pub name: String,
    pub hex: String,
    pub rgba: [f32; 4],
    pub recent: bool,
    /// `host` or `workspace`.
    pub source: String,
}

/// What `hidl/swatches` answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Swatches {
    pub version: Option<i64>,
    pub document: Vec<DocumentSwatch>,
    pub theme: Vec<ThemeSwatch>,
}

fn read_rgba(value: Option<&Value>) -> Option<[f32; 4]> {
    let color = value?;
    Some([
        color_component(color, "red")?,
        color_component(color, "green")?,
        color_component(color, "blue")?,
        color_component(color, "alpha").unwrap_or(1.0),
    ])
}

impl Swatches {
    pub fn from_json(reply: &Value) -> Option<Self> {
        if !reply.is_object() {
            return None;
        }
        Some(Self {
            version: reply.get("version").and_then(Value::as_i64),
            document: reply
                .get("document")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| {
                            Some(DocumentSwatch {
                                range: WireRange::read(entry.get("range")),
                                rgba: read_rgba(entry.get("color"))?,
                                literal: text_of(entry, "literal").unwrap_or_default(),
                                presentations: strings_of(entry.get("presentations")),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            theme: reply
                .get("theme")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| {
                            Some(ThemeSwatch {
                                name: text_of(entry, "name")?,
                                hex: text_of(entry, "hex").unwrap_or_default(),
                                rgba: read_rgba(entry.get("color"))?,
                                recent: entry.get("recent").and_then(Value::as_bool).unwrap_or(false),
                                source: text_of(entry, "source").unwrap_or_else(|| "host".to_owned()),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    pub fn theme_named(&self, name: &str) -> Option<&ThemeSwatch> {
        self.theme.iter().find(|swatch| swatch.name == name)
    }
}

/* Asset thumbnails */

/// What `hidl/assetThumbnail` answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssetInfo {
    pub path: String,
    pub kind: String,
    pub indexed: bool,
    pub exists: bool,
    pub uri: Option<String>,
    pub bytes: u64,
    pub modified: u64,
    pub cache_key: String,
    /// Format, width and height from the file's header.
    pub image: Option<(String, u64, u64)>,
    pub too_large: bool,
    /// The file, when it was asked for inline and fit.
    pub data: Option<Vec<u8>>,
    pub inline_skipped: bool,
}

impl AssetInfo {
    pub fn from_json(reply: &Value) -> Option<Self> {
        let path = text_of(reply, "path")?;
        Some(Self {
            path,
            kind: text_of(reply, "kind").unwrap_or_default(),
            indexed: reply.get("indexed").and_then(Value::as_bool).unwrap_or(false),
            exists: reply.get("exists").and_then(Value::as_bool).unwrap_or(false),
            uri: text_of(reply, "uri"),
            bytes: reply.get("bytes").and_then(Value::as_u64).unwrap_or(0),
            modified: reply.get("modified").and_then(Value::as_u64).unwrap_or(0),
            cache_key: text_of(reply, "cacheKey").unwrap_or_default(),
            image: reply.get("image").and_then(|image| {
                Some((text_of(image, "format")?, image.get("width")?.as_u64()?, image.get("height")?.as_u64()?))
            }),
            too_large: reply.get("tooLarge").and_then(Value::as_bool).unwrap_or(false),
            data: reply.get("data").and_then(Value::as_str).and_then(base64_decode),
            inline_skipped: reply.get("inlineSkipped").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

/// Decodes standard base64, padding or none, white space ignored. `None` for anything else.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut bits = 0u32;
    let mut count = 0u32;
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

/* The designer's edit */

/// One operation of `hidl/designerEdit`. Nodes are ids of the tree after the operations before it.
#[derive(Clone, Debug, PartialEq)]
pub enum WireOp {
    SetProperty { node: String, name: String, value: WireValue },
    RemoveProperty { node: String, name: String },
    InsertComponent {
        /// Empty inserts the root of a layout that has none.
        parent: String,
        index: Option<usize>,
        kind: String,
        name: Option<String>,
        style: Option<String>,
        properties: Vec<(String, WireValue)>,
    },
    RemoveComponent { node: String },
    MoveComponent { node: String, parent: String, index: Option<usize> },
    RenameComponent { node: String, name: Option<String> },
    SetStyle { node: String, style: Option<String> },
    /// Components as they are written, with everything in them.
    InsertCode { parent: String, index: Option<usize>, code: String },
    /// Puts components that are in the same one into a new one.
    WrapComponents { nodes: Vec<String>, kind: String, name: String },
}

impl WireOp {
    pub fn to_json(&self) -> Value {
        match self {
            Self::SetProperty { node, name, value } => {
                json!({ "op": "setProperty", "node": node, "name": name, "value": value.to_json() })
            }
            Self::RemoveProperty { node, name } => json!({ "op": "removeProperty", "node": node, "name": name }),
            Self::InsertComponent { parent, index, kind, name, style, properties } => {
                let mut out = Map::new();
                out.insert("op".to_owned(), json!("insertComponent"));
                out.insert("parent".to_owned(), json!(parent));
                if let Some(index) = index {
                    out.insert("index".to_owned(), json!(index));
                }
                out.insert("kind".to_owned(), json!(kind));
                if let Some(name) = name {
                    out.insert("name".to_owned(), json!(name));
                }
                if let Some(style) = style {
                    out.insert("style".to_owned(), json!(style));
                }
                if !properties.is_empty() {
                    out.insert(
                        "properties".to_owned(),
                        Value::Array(
                            properties
                                .iter()
                                .map(|(name, value)| json!({ "name": name, "value": value.to_json() }))
                                .collect(),
                        ),
                    );
                }
                Value::Object(out)
            }
            Self::RemoveComponent { node } => json!({ "op": "removeComponent", "node": node }),
            Self::MoveComponent { node, parent, index } => {
                let mut out = json!({ "op": "moveComponent", "node": node, "parent": parent });
                if let (Some(index), Some(map)) = (index, out.as_object_mut()) {
                    map.insert("index".to_owned(), json!(index));
                }
                out
            }
            Self::RenameComponent { node, name } => json!({ "op": "renameComponent", "node": node, "name": name }),
            Self::SetStyle { node, style } => json!({ "op": "setStyle", "node": node, "style": style }),
            Self::InsertCode { parent, index, code } => {
                let mut out = json!({ "op": "insertCode", "parent": parent, "code": code });
                if let (Some(index), Some(map)) = (index, out.as_object_mut()) {
                    map.insert("index".to_owned(), json!(index));
                }
                out
            }
            Self::WrapComponents { nodes, kind, name } => {
                json!({ "op": "wrapComponents", "nodes": nodes, "kind": kind, "name": name })
            }
        }
    }
}

/// One text edit of the server's answer, to be applied to the document it was made on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireTextEdit {
    pub range: WireRange,
    pub new_text: String,
}

/// What `hidl/designerEdit` answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditReply {
    pub version: Option<i64>,
    pub changed: bool,
    pub edits: Vec<WireTextEdit>,
    /// Per operation the id it touched right after it ran, `None` for a removal.
    pub nodes: Vec<Option<String>>,
}

impl EditReply {
    pub fn from_json(reply: &Value) -> Option<Self> {
        let mut edits = Vec::new();
        if let Some(changes) = reply.pointer("/edit/documentChanges").and_then(Value::as_array) {
            for change in changes {
                for edit in change.get("edits").and_then(Value::as_array).into_iter().flatten() {
                    edits.push(WireTextEdit {
                        range: WireRange::read(edit.get("range"))?,
                        new_text: text_of(edit, "newText").unwrap_or_default(),
                    });
                }
            }
        }
        Some(Self {
            version: reply.get("version").and_then(Value::as_i64),
            changed: reply.get("changed").and_then(Value::as_bool).unwrap_or(!edits.is_empty()),
            edits,
            nodes: reply
                .get("nodes")
                .and_then(Value::as_array)
                .map(|list| list.iter().map(|node| node.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
        })
    }
}

/* Errors */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireErrorKind {
    InvalidParams,
    StaleVersion,
    UnknownNode,
    InvalidValue,
    InvalidName,
    SyntaxBroken,
    Unsupported,
    NoSession,
    AssetOutsideRoots,
    DocumentNotOpen,
    SyntaxErrors,
    DuplicateName,
    InvalidMove,
    UnknownProperty,
    UnknownDocument,
    Other,
}

/// A failure of one of the server's `hidl/*` requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireError {
    pub kind: WireErrorKind,
    pub code: i64,
    pub message: String,
    /// Which operation of a designer edit failed.
    pub operation: Option<usize>,
    pub expected: Option<i64>,
    pub received: Option<i64>,
}

impl WireError {
    /// From the code, message and `error.data` of a JSON-RPC error.
    pub fn from_remote(code: i64, message: &str, data: Option<&Value>) -> Self {
        let by_name = data.and_then(|data| data.get("kind")).and_then(Value::as_str);
        let kind = match (by_name, code) {
            (Some("invalidParams"), _) | (_, -32602) => WireErrorKind::InvalidParams,
            (Some("staleVersion"), _) | (_, -33001) => WireErrorKind::StaleVersion,
            (Some("unknownNode"), _) | (_, -33002) => WireErrorKind::UnknownNode,
            (Some("invalidValue"), _) | (_, -33003) => WireErrorKind::InvalidValue,
            (Some("invalidName"), _) | (_, -33004) => WireErrorKind::InvalidName,
            (Some("syntaxBroken"), _) | (_, -33005) => WireErrorKind::SyntaxBroken,
            (Some("unsupported"), _) | (_, -33006) => WireErrorKind::Unsupported,
            (Some("noSession"), _) | (_, -33007) => WireErrorKind::NoSession,
            (Some("assetOutsideRoots"), _) | (_, -33008) => WireErrorKind::AssetOutsideRoots,
            (Some("documentNotOpen"), _) | (_, -33009) => WireErrorKind::DocumentNotOpen,
            (Some("syntaxErrors"), _) | (_, -33010) => WireErrorKind::SyntaxErrors,
            (Some("duplicateName"), _) | (_, -33011) => WireErrorKind::DuplicateName,
            (Some("invalidMove"), _) | (_, -33012) => WireErrorKind::InvalidMove,
            (Some("unknownProperty"), _) | (_, -33013) => WireErrorKind::UnknownProperty,
            (Some("unknownDocument"), _) | (_, -33014) => WireErrorKind::UnknownDocument,
            _ => WireErrorKind::Other,
        };
        Self {
            kind,
            code,
            message: message.to_owned(),
            operation: data.and_then(|data| data.get("operation")).and_then(Value::as_u64).map(|n| n as usize),
            expected: data.and_then(|data| data.get("expected")).and_then(Value::as_i64),
            received: data.and_then(|data| data.get("received")).and_then(Value::as_i64),
        }
    }

    /// A server that could not be asked, or did not answer: not a verdict on the change.
    pub fn unreachable(why: impl Into<String>) -> Self {
        Self {
            kind: WireErrorKind::Other,
            code: 0,
            message: why.into(),
            operation: None,
            expected: None,
            received: None,
        }
    }

    /// Whether the change was turned down for what it asks (a name that is taken, a value of the wrong type), so the
    /// local rewrite would be turned down for the same reason and the reason is for the person. Anything else is the
    /// server not being able to take the change, and the local rewrite may.
    pub fn is_verdict(&self) -> bool {
        matches!(
            self.kind,
            WireErrorKind::InvalidValue | WireErrorKind::InvalidName | WireErrorKind::DuplicateName | WireErrorKind::InvalidMove
        )
    }

    /// Whether asking again with a fresh tree may work.
    pub fn is_stale(&self) -> bool {
        matches!(self.kind, WireErrorKind::StaleVersion | WireErrorKind::UnknownNode)
    }
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/* Requests */

pub fn document_params(uri: &str) -> Value {
    json!({ "textDocument": { "uri": uri } })
}

pub fn layout_tree_params(uri: &str, at: Option<WirePosition>) -> Value {
    let mut params = document_params(uri);
    if let (Some(at), Some(map)) = (at, params.as_object_mut()) {
        map.insert("position".to_owned(), json!({ "line": at.line, "character": at.character }));
    }
    params
}

pub fn node_at_params(uri: &str, at: WirePosition) -> Value {
    json!({ "textDocument": { "uri": uri }, "position": { "line": at.line, "character": at.character } })
}

pub fn preview_params(uri: &str, max_items: Option<usize>, samples: bool) -> Value {
    let mut params = document_params(uri);
    if let Some(map) = params.as_object_mut() {
        if let Some(max_items) = max_items {
            map.insert("maxItems".to_owned(), json!(max_items));
        }
        map.insert("samples".to_owned(), json!(samples));
    }
    params
}

pub fn asset_thumbnail_params(path: &str, uri: Option<&str>, inline: bool, max_inline: Option<u64>) -> Value {
    let mut params = json!({ "path": path, "inline": inline });
    if let Some(map) = params.as_object_mut() {
        if let Some(uri) = uri {
            map.insert("textDocument".to_owned(), json!({ "uri": uri }));
        }
        if let Some(max_inline) = max_inline {
            map.insert("maxInlineBytes".to_owned(), json!(max_inline));
        }
    }
    params
}

pub fn designer_edit_params(uri: &str, version: i64, operations: &[WireOp]) -> Value {
    json!({
        "textDocument": { "uri": uri, "version": version },
        "operations": operations.iter().map(WireOp::to_json).collect::<Vec<_>>(),
    })
}

/* Positions in text */

/// The byte offset of a place the server names (0-based line, UTF-16 column) in `text`.
pub fn offset_of(text: &str, at: WirePosition) -> Option<usize> {
    let mut start = 0usize;
    for _ in 0..at.line {
        start += text[start..].find('\n')? + 1;
    }
    let line_end = text[start..].find('\n').map_or(text.len(), |end| start + end);
    let mut units = 0u32;
    for (index, c) in text[start..line_end].char_indices() {
        if units >= at.character {
            return Some(start + index);
        }
        units += c.len_utf16() as u32;
    }
    Some(line_end)
}

/// The place in `text` of a byte offset, the way the server counts.
pub fn position_of(text: &str, offset: usize) -> WirePosition {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let character = text[line_start..offset].chars().map(|c| c.len_utf16() as u32).sum();
    WirePosition { line, character }
}

/// The text with the server's edits made. All of them are about the text as it was: they may not overlap.
pub fn apply_edits(text: &str, edits: &[WireTextEdit]) -> Result<String, String> {
    let mut spans: Vec<(usize, usize, &str)> = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = offset_of(text, edit.range.start).ok_or("an edit starts outside of the text")?;
        let end = offset_of(text, edit.range.end).ok_or("an edit ends outside of the text")?;
        if end < start {
            return Err("an edit ends before it starts".to_owned());
        }
        spans.push((start, end, edit.new_text.as_str()));
    }
    spans.sort_by_key(|span| (span.0, span.1));
    for pair in spans.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err("the edits overlap".to_owned());
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    for (start, end, new_text) in spans {
        out.push_str(&text[at..start]);
        out.push_str(new_text);
        at = end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// What the server says it can do, from `hidl/capabilities`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub protocol: i64,
    pub methods: Vec<String>,
    pub operations: Vec<String>,
    pub max_operations: usize,
    pub max_inline_bytes: u64,
}

impl Capabilities {
    pub fn from_json(reply: &Value) -> Option<Self> {
        let protocol = reply.get("protocol")?.as_i64()?;
        Some(Self {
            protocol,
            methods: strings_of(reply.get("methods")),
            operations: strings_of(reply.pointer("/designer/operations")),
            max_operations: reply
                .pointer("/designer/maxOperations")
                .and_then(Value::as_u64)
                .map_or(MAX_OPERATIONS, |n| n as usize),
            max_inline_bytes: reply.pointer("/assetThumbnail/maxInlineBytes").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    /// Whether this client reads what the server speaks.
    pub fn is_understood(&self) -> bool {
        self.protocol == PROTOCOL
    }

    pub fn has_method(&self, method: &str) -> bool {
        self.methods.iter().any(|known| known == method)
    }

    pub fn has_operation(&self, operation: &str) -> bool {
        self.operations.iter().any(|known| known == operation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_and_keep_their_types() {
        let int = WireValue::from_json(&json!({ "type": "int", "value": 1 })).unwrap();
        let float = WireValue::from_json(&json!({ "type": "float", "value": 1.0 })).unwrap();
        assert_eq!(int, WireValue::Int(1));
        assert_eq!(float, WireValue::Float(1.0));
        assert_eq!(int.source(), "1");
        assert_eq!(float.source(), "1.0");
        assert_eq!(WireValue::from_json(&int.to_json()), Some(int));
        let measure = WireValue::Measure { value: 50.0, integral: true, unit: "px".to_owned() };
        assert_eq!(measure.source(), "50px");
        assert_eq!(WireValue::from_json(&measure.to_json()), Some(measure));
    }

    #[test]
    fn colors_are_written_as_literals() {
        assert_eq!(color_literal([1.0, 0.5333, 0.0, 1.0]), "0xff8800");
        assert_eq!(parse_color_literal("0xff8800"), Some([1.0, 136.0 / 255.0, 0.0, 1.0]));
        assert_eq!(parse_color_literal("0xff"), None);
    }

    #[test]
    fn annotation_arguments_split_outside_of_nesting() {
        let annotation = WireAnnotation { name: "options".to_owned(), source: "@options(low, high)".to_owned(), range: None };
        assert_eq!(annotation.arguments(), vec!["low".to_owned(), "high".to_owned()]);
        let nested = WireAnnotation { name: "enum".to_owned(), source: "@enum(\"a,b\", [1, 2], c)".to_owned(), range: None };
        assert_eq!(nested.arguments().len(), 3);
    }

    #[test]
    fn edits_apply_by_utf16_columns() {
        let text = "a = \"é\";\nb = 1;\n";
        let edit = WireTextEdit {
            range: WireRange {
                start: WirePosition { line: 1, character: 4 },
                end: WirePosition { line: 1, character: 5 },
            },
            new_text: "2".to_owned(),
        };
        assert_eq!(apply_edits(text, &[edit]).unwrap(), "a = \"é\";\nb = 2;\n");
        assert_eq!(position_of(text, offset_of(text, WirePosition { line: 0, character: 6 }).unwrap()).character, 6);
    }

    #[test]
    fn base64_decodes() {
        assert_eq!(base64_decode("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(base64_decode("aGVs\nbG8"), Some(b"hello".to_vec()));
        assert_eq!(base64_decode("a$b"), None);
    }

    #[test]
    fn errors_are_told_by_kind_or_code() {
        let stale = WireError::from_remote(-33001, "old", Some(&json!({ "kind": "staleVersion", "expected": 8, "received": 7 })));
        assert!(stale.is_stale());
        assert_eq!((stale.expected, stale.received), (Some(8), Some(7)));
        assert!(WireError::from_remote(-33011, "taken", None).is_verdict());
        assert!(!WireError::unreachable("no server").is_verdict());
    }

    #[test]
    fn ids_are_index_paths() {
        assert_eq!(id_parent("0.1.2"), Some("0.1"));
        assert_eq!(id_parent("0"), None);
        assert_eq!(id_index("0.1.2"), Some(2));
    }
}
