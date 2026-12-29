//! What kind of editor a property of a component gets in the inspector, and the values behind them.
//!
//! The kind comes from, in order: what the server says the value is (its type and the annotations on the component:
//! `@enum(...)`), what the property is called (colors, the words a property takes), and what is
//! written now. A value that is only known by running the layout is [`Editor::Code`], and what isn't a value is
//! [`Editor::Locked`]: it is shown, never written.

use hidl_syntax::layouts;

use super::catalog;
use super::values::{self, Literal};
use super::wire::{
    self, DocumentSwatch, ThemeSwatch, WireNode, WireValue, parse_color_literal, split_arguments,
};

/// A slider's ends and how far it steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderSpec {
    pub min: f64,
    pub max: f64,
    pub step: Option<f64>,
    /// Whole numbers only.
    pub integral: bool,
}

/// How a property is edited.
#[derive(Clone, Debug, PartialEq)]
pub enum Editor {
    Checkbox,
    Slider(SliderSpec),
    /// A swatch and the picker behind it.
    Color,
    /// One of these words, in a drop-down.
    Choice(Vec<String>),
    /// `$key`, with what it says in the layout's language.
    Locale,
    /// A file of the workspace, with its thumbnail.
    Asset,
    Number,
    Vector(usize),
    Text,
    /// Typed as code or as HIDL.
    Code,
    /// Only running the layout tells; shown with the reason, not written.
    Locked(String),
}

/// What decides an editor.
pub struct EditorContext<'a> {
    pub kind: &'a str,
    pub key: &'a str,
    /// The server's node of the component, when it has one.
    pub node: Option<&'a WireNode>,
    pub typed: Option<&'a WireValue>,
    pub literal: Option<&'a Literal>,
}

/// Whether a property holds a color by its name: `color`, `tint`, `outline`, `accent`, or a name that
/// ends in `_color`.
pub fn is_color_property(name: &str) -> bool {
    matches!(name, "color" | "tint" | "outline" | "accent") || name.ends_with("_color")
}

fn unquote(text: &str) -> String {
    let t = text.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        t.to_owned()
    }
}

/// The words a `@enum(a, b, c)` or `@options(...)` on the component gives a property. A first word that is the name
/// of a property is the one that they are for.
pub fn choices_annotation(node: &WireNode, key: &str) -> Option<Vec<String>> {
    for annotation in node
        .annotations
        .iter()
        .filter(|annotation| ["enum", "options", "choices"].iter().any(|name| annotation.name.eq_ignore_ascii_case(name)))
    {
        let args = annotation.arguments();
        let (target, words): (Option<String>, &[String]) = match args.split_first() {
            Some((first, rest)) if !rest.is_empty() && first.trim().starts_with('"') => {
                // `@enum("direction", ...)` names the property; a first word that is the property too
                if unquote(first) == key { (Some(unquote(first)), rest) } else { (None, args.as_slice()) }
            }
            Some((first, rest)) if !rest.is_empty() && first.trim() == key => (Some(key.to_owned()), rest),
            _ => (None, args.as_slice()),
        };
        let applies = target.is_some() || node.property(key).is_some_and(|property| matches!(property.value, WireValue::Word(_)));
        if applies && !words.is_empty() {
            return Some(words.iter().map(|word| unquote(word)).collect());
        }
    }
    None
}

/// The editor for a property that isn't written, from the type that the table of the layout language has for it.
fn editor_by_type(kind: &str, key: &str) -> Editor {
    let Some(property) = layouts::part(kind).and_then(|part| part.property(key)) else {
        return Editor::Code;
    };
    match property.ty {
        "bool" => Editor::Checkbox,
        "number" => Editor::Number,
        "color" => Editor::Color,
        "vec2" => Editor::Vector(2),
        "insets" => Editor::Vector(4),
        "text" if property.words.is_empty() => Editor::Text,
        "text" => Editor::Choice(property.words.iter().map(|word| (*word).to_owned()).collect()),
        _ => Editor::Code,
    }
}

/// The editor for a property.
pub fn editor_for(ctx: &EditorContext) -> Editor {
    if ctx.key.starts_with("on_") {
        return Editor::Locked("Event handlers can only be edited in code".to_owned());
    }
    if let Some(node) = ctx.node {
        if let Some(property) = node.property(ctx.key) {
            if !property.is_field() {
                return Editor::Locked(format!("{} is a {} of the layout, not a value. Edit it in code.", ctx.key, property.kind));
            }
        }
    }
    if ctx.typed.is_some_and(WireValue::is_dynamic) || ctx.literal.is_some_and(Literal::is_code) && ctx.typed.is_none() {
        return Editor::Code;
    }

    if let Some(node) = ctx.node {
        if let Some(words) = choices_annotation(node, ctx.key) {
            return Editor::Choice(words);
        }
    }

    match ctx.typed {
        Some(WireValue::Bool(_)) => return Editor::Checkbox,
        Some(WireValue::Color { .. }) => return Editor::Color,
        Some(WireValue::Locale { .. }) => return Editor::Locale,
        Some(WireValue::Asset(_)) => return Editor::Asset,
        _ => {}
    }

    if is_color_property(ctx.key) {
        return Editor::Color;
    }
    if let Some(words) = catalog::choices(ctx.key) {
        return Editor::Choice(words.iter().map(|word| (*word).to_owned()).collect());
    }
    if let Some((min, max)) = catalog::range(ctx.key) {
        let integral = matches!(ctx.typed, Some(WireValue::Int(_)));
        return Editor::Slider(SliderSpec {
            min: f64::from(min),
            max: f64::from(max),
            step: None,
            integral,
        });
    }
    if matches!(ctx.key, "image" | "icon" | "sprite" | "texture" | "file") && matches!(ctx.typed, None | Some(WireValue::Text(_))) {
        // An icon or a file is a name or a path, a texture a picture
        if ctx.key != "icon" && ctx.key != "file" {
            return Editor::Asset;
        }
    }

    match catalog::field_for(ctx.key, ctx.literal) {
        values::Field::Bool => Editor::Checkbox,
        values::Field::Number => Editor::Number,
        values::Field::Vector(count) => Editor::Vector(count),
        values::Field::Text | values::Field::TextAsTyped => Editor::Text,
        values::Field::Word | values::Field::Name | values::Field::Code => match ctx.typed {
            Some(WireValue::Int(_) | WireValue::Float(_) | WireValue::Measure { .. }) => Editor::Number,
            Some(WireValue::Text(_)) => Editor::Text,
            Some(WireValue::Size { .. } | WireValue::Tuple(_)) => Editor::Vector(2),
            None if ctx.literal.is_none() => editor_by_type(ctx.kind, ctx.key),
            _ => Editor::Code,
        },
    }
}

/* Typed values */

fn parse_number(text: &str) -> Option<WireValue> {
    if let Ok(n) = text.parse::<i64>() {
        return Some(WireValue::Int(n));
    }
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16).ok().map(WireValue::Int);
    }
    if text.chars().any(|c| c.is_ascii_digit()) && text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')) {
        return text.parse::<f64>().ok().filter(|n| n.is_finite()).map(WireValue::Float);
    }
    None
}

const UNITS: &[&str] = &["deg", "px", "em", "pt", "fr", "ms", "s", "%"];

fn parse_measure(text: &str) -> Option<WireValue> {
    for unit in UNITS {
        if let Some(number) = text.strip_suffix(unit) {
            if let Some(WireValue::Int(n)) = parse_number(number) {
                return Some(WireValue::Measure { value: n as f64, integral: true, unit: (*unit).to_owned() });
            }
            if let Some(WireValue::Float(f)) = parse_number(number) {
                return Some(WireValue::Measure { value: f, integral: false, unit: (*unit).to_owned() });
            }
        }
    }
    None
}

/// Reads what somebody typed into a field as a HIDL value, the types the server has. `existing` is what is there now:
/// a number typed over a float stays a float, over a measure keeps its unit, a word over a path stays one.
pub fn wire_from_typed(typed: &str, existing: Option<&WireValue>, key: &str) -> Result<WireValue, String> {
    parse_typed(typed.trim(), existing, key, 0)
}

fn parse_typed(text: &str, existing: Option<&WireValue>, key: &str, depth: usize) -> Result<WireValue, String> {
    if text.is_empty() {
        return Err("enter a value or clear the property".to_owned());
    }
    if depth > 8 {
        return Err("nesting too deep".to_owned());
    }
    match text {
        "true" => return Ok(WireValue::Bool(true)),
        "false" => return Ok(WireValue::Bool(false)),
        "null" => return Ok(WireValue::Null),
        _ => {}
    }
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        return Ok(WireValue::Text(unquote(text)));
    }
    let wants_color = is_color_property(key) || matches!(existing, Some(WireValue::Color { .. }));
    if wants_color {
        if let Some(rgba) = parse_color_literal(text) {
            return Ok(WireValue::Color { rgba, literal: text.to_owned() });
        }
    }
    // With a quote behind it, it is a text with values in it, which is code.
    if let Some(rest) = text.strip_prefix('$').filter(|rest| !rest.starts_with('"')) {
        let relative = rest.starts_with('.');
        let key = rest.trim_start_matches('.');
        if key.is_empty() {
            return Err("expected a key name after $".to_owned());
        }
        return Ok(WireValue::Locale { key: key.to_owned(), relative, arguments: false });
    }
    if let Some(inner) = text.strip_prefix("asset(").and_then(|rest| rest.strip_suffix(')')) {
        return Ok(WireValue::Asset(unquote(inner)));
    }
    if let Some(name) = text.strip_prefix("ref ") {
        return Ok(WireValue::Reference(name.trim().to_owned()));
    }
    if text.starts_with('(') && text.ends_with(')') {
        let items = split_arguments(&text[1..text.len() - 1])
            .iter()
            .map(|item| parse_typed(item, None, key, depth + 1))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(WireValue::Tuple(items));
    }
    if text.starts_with('[') && text.ends_with(']') {
        let items = split_arguments(&text[1..text.len() - 1])
            .iter()
            .map(|item| parse_typed(item, None, key, depth + 1))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(WireValue::List(items));
    }
    if let Some(measure) = parse_measure(text) {
        return Ok(measure);
    }
    if let Some(number) = parse_number(text).filter(|_| !text.contains('x') || text.starts_with("0x") || text.starts_with("0X")) {
        return Ok(match (existing, number) {
            (Some(WireValue::Float(_)), WireValue::Int(n)) => WireValue::Float(n as f64),
            (Some(WireValue::Measure { unit, integral, .. }), WireValue::Int(n)) => {
                WireValue::Measure { value: n as f64, integral: *integral, unit: unit.clone() }
            }
            (Some(WireValue::Measure { unit, .. }), WireValue::Float(f)) => {
                WireValue::Measure { value: f, integral: false, unit: unit.clone() }
            }
            (_, number) => number,
        });
    }
    if let Some((width, height)) = text.split_once('x') {
        if let (Ok(width), Ok(height)) = (width.parse::<u64>(), height.parse::<u64>()) {
            return Ok(WireValue::Size { width, height });
        }
    }
    let word = text.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
    let path = text.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) && text.contains('.');
    if word && !text.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return Ok(match existing {
            Some(WireValue::Path(_)) => WireValue::Path(text.to_owned()),
            Some(WireValue::Text(_)) => WireValue::Text(text.to_owned()),
            _ => WireValue::Word(text.to_owned()),
        });
    }
    if path {
        return Ok(WireValue::Path(text.to_owned()));
    }
    Ok(WireValue::Expression(text.to_owned()))
}

/// What the code of a layout says for a value, as the server's value, given what was there (to keep a number the type
/// it was).
pub fn local_to_wire(written: &str, key: &str, existing: Option<&WireValue>) -> WireValue {
    match values::parse_literal(written) {
        Literal::Null => WireValue::Null,
        Literal::Bool(b) => WireValue::Bool(b),
        Literal::Number(n) => match existing {
            Some(WireValue::Float(_)) => WireValue::Float(n),
            Some(WireValue::Int(_)) => WireValue::Int(n.round() as i64),
            Some(measure @ WireValue::Measure { .. }) => measure.with_number(n),
            _ if n.fract() == 0.0 && n.abs() < 9.0e15 => WireValue::Int(n as i64),
            _ => WireValue::Float(n),
        },
        Literal::Text(text) => match existing {
            Some(WireValue::Word(_)) => WireValue::Word(text),
            Some(WireValue::Locale { .. }) | None if text.starts_with('$') => {
                let relative = text.starts_with("$.");
                WireValue::Locale { key: text.trim_start_matches('$').trim_start_matches('.').to_owned(), relative, arguments: false }
            }
            _ => WireValue::Text(text),
        },
        Literal::Name(name) => WireValue::Word(name),
        Literal::Vector(numbers) => {
            if is_color_property(key) && (numbers.len() == 3 || numbers.len() == 4) {
                let rgba = [
                    numbers[0] as f32,
                    numbers[1] as f32,
                    numbers[2] as f32,
                    numbers.get(3).map_or(1.0, |a| *a as f32),
                ];
                return WireValue::Color { rgba, literal: wire::color_literal(rgba) };
            }
            let whole = |n: &f64| n.fract() == 0.0;
            let sized = existing.is_none() && matches!(key, "size" | "min_size" | "max_size");
            match existing {
                _ if sized && numbers.len() == 2 && numbers.iter().all(|n| whole(n) && *n >= 0.0) => {
                    WireValue::Size { width: numbers[0] as u64, height: numbers[1] as u64 }
                }
                Some(WireValue::Size { .. }) if numbers.len() == 2 && numbers.iter().all(|n| whole(n) && *n >= 0.0) => {
                    WireValue::Size { width: numbers[0] as u64, height: numbers[1] as u64 }
                }
                _ => WireValue::Tuple(
                    numbers
                        .iter()
                        .map(|n| if whole(n) && !matches!(existing, Some(WireValue::Tuple(items)) if items.iter().any(|i| matches!(i, WireValue::Float(_)))) {
                            WireValue::Int(*n as i64)
                        } else {
                            WireValue::Float(*n)
                        })
                        .collect(),
                ),
            }
        }
        Literal::List(items) => WireValue::List(items.iter().map(|item| local_literal_to_wire(item)).collect()),
        Literal::Object(fields) => WireValue::Object(fields.iter().map(|(name, item)| (name.clone(), local_literal_to_wire(item))).collect()),
        Literal::Code => WireValue::Expression(written.trim().to_owned()),
    }
}

fn local_literal_to_wire(literal: &Literal) -> WireValue {
    match literal {
        Literal::Null => WireValue::Null,
        Literal::Bool(b) => WireValue::Bool(*b),
        Literal::Number(n) if n.fract() == 0.0 => WireValue::Int(*n as i64),
        Literal::Number(n) => WireValue::Float(*n),
        Literal::Text(text) => WireValue::Text(text.clone()),
        Literal::Name(name) => WireValue::Word(name.clone()),
        Literal::Vector(numbers) => WireValue::Tuple(numbers.iter().map(|n| WireValue::Float(*n)).collect()),
        Literal::List(items) => WireValue::List(items.iter().map(local_literal_to_wire).collect()),
        Literal::Object(fields) => WireValue::Object(fields.iter().map(|(name, item)| (name.clone(), local_literal_to_wire(item))).collect()),
        Literal::Code => WireValue::Expression(String::new()),
    }
}

/// A pair of numbers written the way `existing` writes its pair (a size, a tuple of ints or of floats), for a handle
/// to put back what it measured.
pub fn pair_like(existing: Option<&WireValue>, pair: (f64, f64), prefer_size: bool) -> WireValue {
    let (a, b) = (pair.0, pair.1);
    match existing {
        Some(WireValue::Size { .. }) => WireValue::Size { width: a.max(0.0).round() as u64, height: b.max(0.0).round() as u64 },
        Some(WireValue::Tuple(items)) if items.iter().any(|item| matches!(item, WireValue::Float(_))) => {
            WireValue::Tuple(vec![WireValue::Float(a), WireValue::Float(b)])
        }
        Some(WireValue::Tuple(items)) if items.len() == 2 => match (&items[0], &items[1]) {
            (first @ WireValue::Measure { .. }, second @ WireValue::Measure { .. }) => {
                WireValue::Tuple(vec![first.with_number(a), second.with_number(b)])
            }
            _ => WireValue::Tuple(vec![WireValue::Int(a.round() as i64), WireValue::Int(b.round() as i64)]),
        },
        _ if prefer_size => WireValue::Size { width: a.max(0.0).round() as u64, height: b.max(0.0).round() as u64 },
        _ => WireValue::Tuple(vec![WireValue::Int(a.round() as i64), WireValue::Int(b.round() as i64)]),
    }
}

/* Colors to take one of */

/// Where a swatch of the picker's list came from.
#[derive(Clone, Debug, PartialEq)]
pub enum SwatchSource {
    /// A color of the theme, written by its name.
    Theme(String),
    /// A color literal already in the document.
    Document,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PickerSwatch {
    pub label: String,
    pub rgba: [f32; 4],
    pub source: SwatchSource,
}

/// The swatches the picker offers: the theme's first (recent ones before the rest), then the document's, none twice.
pub fn picker_swatches(theme: &[ThemeSwatch], document: &[DocumentSwatch]) -> Vec<PickerSwatch> {
    let mut out: Vec<PickerSwatch> = Vec::new();
    let mut ordered: Vec<&ThemeSwatch> = theme.iter().collect();
    ordered.sort_by_key(|swatch| !swatch.recent);
    for swatch in ordered {
        out.push(PickerSwatch { label: swatch.name.clone(), rgba: swatch.rgba, source: SwatchSource::Theme(swatch.name.clone()) });
    }
    for swatch in document {
        let literal = if swatch.literal.is_empty() { wire::color_literal(swatch.rgba) } else { swatch.literal.clone() };
        if out.iter().any(|known| known.source == SwatchSource::Document && known.label == literal) {
            continue;
        }
        out.push(PickerSwatch { label: literal, rgba: swatch.rgba, source: SwatchSource::Document });
    }
    out
}

/// The value a swatch writes.
pub fn swatch_value(swatch: &PickerSwatch) -> WireValue {
    match &swatch.source {
        SwatchSource::Theme(name) => WireValue::Word(name.clone()),
        SwatchSource::Document => WireValue::Color { rgba: swatch.rgba, literal: wire::color_literal(swatch.rgba) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designer::wire::{WireAnnotation, WireProperty};

    fn node_with(annotation: &str, properties: Vec<(&str, WireValue)>) -> WireNode {
        WireNode {
            id: "0".to_owned(),
            kind: "slider".to_owned(),
            annotations: vec![WireAnnotation {
                name: annotation.split('(').next().unwrap().trim_start_matches('@').to_owned(),
                source: annotation.to_owned(),
                range: None,
            }],
            properties: properties
                .into_iter()
                .map(|(name, value)| WireProperty {
                    name: name.to_owned(),
                    kind: "field".to_owned(),
                    source: value.source(),
                    value,
                    range: None,
                    value_range: None,
                })
                .collect(),
            ..WireNode::default()
        }
    }

    #[test]
    fn editors_follow_the_type() {
        let node = node_with("@options(low, high)", vec![("value", WireValue::Word("low".to_owned()))]);
        let typed = WireValue::Word("low".to_owned());
        let editor = editor_for(&EditorContext { kind: "slider", key: "value", node: Some(&node), typed: Some(&typed), literal: None });
        assert_eq!(editor, Editor::Choice(vec!["low".to_owned(), "high".to_owned()]));
        let flag = WireValue::Bool(true);
        assert_eq!(
            editor_for(&EditorContext { kind: "toggle", key: "checked", node: None, typed: Some(&flag), literal: None }),
            Editor::Checkbox
        );
        let dynamic = WireValue::Expression("a + b".to_owned());
        let editor = |kind, key, typed| editor_for(&EditorContext { kind, key, node: None, typed, literal: None });
        assert_eq!(editor("label", "text", Some(&dynamic)), Editor::Code);
        assert!(matches!(editor("button", "on_click", Some(&dynamic)), Editor::Locked(_)));
        assert_eq!((editor("button", "primary", None), editor("progress_bar", "segments", None)), (Editor::Checkbox, Editor::Number));
        assert!(matches!(editor("button", "tone", None), Editor::Choice(_) | Editor::Text));
        assert_eq!(
            editor_for(&EditorContext { kind: "panel", key: "tint", node: None, typed: None, literal: None }),
            Editor::Color
        );
    }

    #[test]
    fn typed_values_keep_their_types() {
        assert_eq!(wire_from_typed("8", None, "spacing"), Ok(WireValue::Int(8)));
        assert_eq!(wire_from_typed("8", Some(&WireValue::Float(1.0)), "spacing"), Ok(WireValue::Float(8.0)));
        assert_eq!(wire_from_typed("50px", None, "width"), Ok(WireValue::Measure { value: 50.0, integral: true, unit: "px".to_owned() }));
        assert_eq!(wire_from_typed("1600x900", None, "size"), Ok(WireValue::Size { width: 1600, height: 900 }));
        assert!(matches!(wire_from_typed("0xff8800", None, "color"), Ok(WireValue::Color { .. })));
        assert_eq!(wire_from_typed("0x10", None, "count"), Ok(WireValue::Int(16)));
        assert_eq!(wire_from_typed("$menu.start", None, "text"), Ok(WireValue::Locale { key: "menu.start".to_owned(), relative: false, arguments: false }));
        let counted = "$\"COINS {state.coins}\"";
        assert_eq!(wire_from_typed(counted, None, "text"), Ok(WireValue::Expression(counted.to_owned())));
        assert!(wire_from_typed("", None, "text").is_err());
    }
}
