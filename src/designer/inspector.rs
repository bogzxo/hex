//! What kind of editor a property of a component gets in the inspector, and the values behind them.
//!
//! The kind comes from, in order: what the server says the value is (its type and the annotations on the component:
//! `@range(min, max)`, `@enum(...)`), what the property is called (colours, the words a property takes), and what is
//! written now. A value that is only known by running the layout is [`Editor::Locked`]: it is shown, never written.
//!
//! The colour picker is pure geometry and colour maths here; the view paints and drives it.

use glam::Vec2;
use horizon_core::Rect;

use super::catalog;
use super::values::{self, Literal};
use super::wire::{
    self, DocumentSwatch, ThemeSwatch, WireNode, WirePreviewNode, WireValue, parse_color_literal, split_arguments,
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

impl SliderSpec {
    /// Where on `track` a value is, 0 to 1.
    pub fn fraction(&self, value: f64) -> f32 {
        if (self.max - self.min).abs() < f64::EPSILON {
            return 0.0;
        }
        (((value - self.min) / (self.max - self.min)) as f32).clamp(0.0, 1.0)
    }

    /// The value at a point of the track, on its steps.
    pub fn value_at(&self, track: Rect, x: f32) -> f64 {
        let t = if track.width <= 0.0 { 0.0 } else { f64::from(((x - track.x) / track.width).clamp(0.0, 1.0)) };
        let raw = self.min + (self.max - self.min) * t;
        let stepped = match self.step {
            Some(step) if step > 0.0 => (raw / step).round() * step,
            _ if self.integral => raw.round(),
            _ => (raw * 1000.0).round() / 1000.0,
        };
        stepped.clamp(self.min.min(self.max), self.max.max(self.min))
    }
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

/// Whether a property holds a colour by its name: `color`, `colour`, `tint`, `outline`, `accent`, or a name that
/// ends in `_color` or `_colour`.
pub fn is_color_property(name: &str) -> bool {
    matches!(name, "color" | "colour" | "tint" | "outline" | "accent") || name.ends_with("_color") || name.ends_with("_colour")
}

fn unquote(text: &str) -> String {
    let t = text.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        t.to_owned()
    }
}

fn first_numeric_field(node: &WireNode) -> Option<&str> {
    let mut found = node
        .properties
        .iter()
        .filter(|property| property.is_field() && property.value.as_number().is_some());
    let first = found.next()?;
    found.next().is_none().then_some(first.name.as_str())
}

/// The ends a `@range(min, max)` on the component gives a property. Two arguments are for the component's `value` (or
/// its only number); three are for the property the first names: `@range(opacity, 0, 1)`. A `@range(min, max, step)`
/// with a number first is read as the two ends and a step.
pub fn range_annotation(node: &WireNode, key: &str) -> Option<SliderSpec> {
    for annotation in node.annotations.iter().filter(|annotation| annotation.name.eq_ignore_ascii_case("range")) {
        let args = annotation.arguments();
        let number = |text: &str| unquote(text).parse::<f64>().ok();
        let read: Option<(f64, f64, Option<f64>, Option<String>)> = match args.as_slice() {
            [min, max] => number(min).zip(number(max)).map(|(min, max)| (min, max, None, None)),
            [a, b, c] => match (number(a), number(b), number(c)) {
                (Some(min), Some(max), Some(step)) => Some((min, max, Some(step), None)),
                _ => number(b).zip(number(c)).map(|(min, max)| (min, max, None, Some(unquote(a)))),
            },
            [name, min, max, step] => number(min)
                .zip(number(max))
                .map(|(min, max)| (min, max, number(step), Some(unquote(name)))),
            _ => None,
        };
        let Some((min, max, step, target)) = read else {
            continue;
        };
        let applies = match &target {
            Some(name) => name == key,
            None => key == "value" || node.property("value").is_none() && first_numeric_field(node) == Some(key),
        };
        if applies {
            let integral = matches!(node.property(key).map(|property| &property.value), Some(WireValue::Int(_)))
                && step.is_none_or(|step| step.fract() == 0.0);
            return Some(SliderSpec { min, max, step, integral });
        }
    }
    None
}

/// The words a `@enum(a, b, c)` or `@options(...)` on the component gives a property, named as for [`range_annotation`].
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

/// The editor for a property.
pub fn editor_for(ctx: &EditorContext) -> Editor {
    if ctx.key.starts_with("on_") {
        return Editor::Locked("A handler is code. Change it in the code.".to_owned());
    }
    if let Some(node) = ctx.node {
        if let Some(property) = node.property(ctx.key) {
            if !property.is_field() {
                return Editor::Locked(format!("{} is a {} of the layout, not a value. Change it in the code.", ctx.key, property.kind));
            }
        }
    }
    if let Some(typed) = ctx.typed {
        if typed.is_dynamic() {
            return Editor::Locked(format!("{} is only known by running the layout. Change it in the code.", ctx.key));
        }
    }
    if ctx.literal.is_some_and(Literal::is_code) && ctx.typed.is_none() {
        return Editor::Locked(format!("{} is code. Change it in the code.", ctx.key));
    }

    if let Some(node) = ctx.node {
        if let Some(spec) = range_annotation(node, ctx.key) {
            return Editor::Slider(spec);
        }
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
        return Err("write the value, or clear the property".to_owned());
    }
    if depth > 8 {
        return Err("that is nested too deep".to_owned());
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
    if let Some(rest) = text.strip_prefix('$') {
        let relative = rest.starts_with('.');
        let key = rest.trim_start_matches('.');
        if key.is_empty() {
            return Err("a language key needs a name after the $".to_owned());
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

/// A value of the server as the local rewrite writes it: what a layout of code says for it.
pub fn wire_to_local(value: &WireValue) -> String {
    match value {
        WireValue::Int(n) => n.to_string(),
        WireValue::Float(f) => values::write_number(*f),
        WireValue::Measure { value, .. } => values::write_number(*value),
        WireValue::Bool(b) => b.to_string(),
        WireValue::Null | WireValue::Component => "null".to_owned(),
        WireValue::Text(s) | WireValue::Word(s) => values::write_text(s),
        WireValue::Size { width, height } => values::write_vector(&[*width as f64, *height as f64]),
        WireValue::Color { rgba, .. } => {
            let parts: Vec<f64> = if (rgba[3] - 1.0).abs() < 0.001 {
                rgba[..3].iter().map(|c| f64::from(*c)).collect()
            } else {
                rgba.iter().map(|c| f64::from(*c)).collect()
            };
            values::write_vector(&parts)
        }
        WireValue::Locale { key, relative, .. } => values::write_text(&if *relative { format!("$.{key}") } else { format!("${key}") }),
        WireValue::Tuple(items) if items.iter().all(|item| item.as_number().is_some()) => {
            let numbers: Vec<f64> = items.iter().filter_map(WireValue::as_number).collect();
            values::write_vector(&numbers)
        }
        other => other.source(),
    }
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
            match existing {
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

/* Localised text */

/// What a `$key` says in the layout's language, as the server's preview worked it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleView {
    pub key: String,
    pub text: Option<String>,
    pub warning: Option<String>,
}

/// The preview line of a locale property. `text` is `None` and `warning` says why when the key has no text.
pub fn locale_view(typed: &WireValue, preview: Option<&WirePreviewNode>, key: &str) -> Option<LocaleView> {
    let WireValue::Locale { key: locale_key, relative, .. } = typed else {
        return None;
    };
    let shown_key = if *relative { format!(".{locale_key}") } else { locale_key.clone() };
    let property = preview.and_then(|node| node.property(key));
    Some(LocaleView {
        key: shown_key,
        text: property.and_then(|property| property.text.clone()),
        warning: property.and_then(|property| property.warning.clone()),
    })
}

/* The colour picker */

/// A colour as hue (0 to 360), saturation and value (0 to 1), and alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
    pub a: f32,
}

pub fn rgba_to_hsv(rgba: [f32; 4]) -> Hsv {
    let [r, g, b, a] = rgba;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    Hsv {
        h,
        s: if max <= f32::EPSILON { 0.0 } else { delta / max },
        v: max,
        a,
    }
}

pub fn hsv_to_rgba(hsv: Hsv) -> [f32; 4] {
    let h = hsv.h.rem_euclid(360.0) / 60.0;
    let c = hsv.v * hsv.s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = hsv.v - c;
    [r + m, g + m, b + m, hsv.a]
}

/// Where a swatch of the picker's list came from.
#[derive(Clone, Debug, PartialEq)]
pub enum SwatchSource {
    /// A colour of the theme, written by its name.
    Theme(String),
    /// A colour literal already in the document.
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

const PICKER_W: f32 = 232.0;
const SWATCH: f32 = 18.0;
const SWATCH_GAP: f32 = 4.0;

/// Where the parts of the picker are, for a picker anchored under `anchor` and kept inside `bounds`.
#[derive(Clone, Debug, PartialEq)]
pub struct PickerGeometry {
    pub panel: Rect,
    /// Saturation across, value up.
    pub square: Rect,
    pub hue: Rect,
    pub alpha: Rect,
    pub hex: Rect,
    pub swatches: Vec<Rect>,
}

pub fn picker_geometry(anchor: Rect, bounds: Rect, swatch_count: usize) -> PickerGeometry {
    let inner = PICKER_W - 16.0;
    let columns = ((inner + SWATCH_GAP) / (SWATCH + SWATCH_GAP)).floor().max(1.0) as usize;
    let rows = swatch_count.min(48).div_ceil(columns);
    let swatch_h = if rows == 0 { 0.0 } else { rows as f32 * (SWATCH + SWATCH_GAP) + 6.0 };
    let height = 8.0 + 150.0 + 8.0 + 14.0 + 6.0 + 14.0 + 8.0 + 24.0 + swatch_h + 8.0;
    let mut x = anchor.x;
    let mut y = anchor.y + anchor.height + 2.0;
    if x + PICKER_W > bounds.x + bounds.width {
        x = (bounds.x + bounds.width - PICKER_W).max(bounds.x);
    }
    if y + height > bounds.y + bounds.height {
        y = (anchor.y - height - 2.0).max(bounds.y);
    }
    let panel = Rect::new(x, y, PICKER_W, height);
    let square = Rect::new(x + 8.0, y + 8.0, inner, 150.0);
    let hue = Rect::new(x + 8.0, square.y + square.height + 8.0, inner, 14.0);
    let alpha = Rect::new(x + 8.0, hue.y + hue.height + 6.0, inner, 14.0);
    let hex = Rect::new(x + 8.0, alpha.y + alpha.height + 8.0, inner, 24.0);
    let top = hex.y + hex.height + 6.0;
    let swatches = (0..swatch_count.min(48))
        .map(|index| {
            let (column, row) = (index % columns, index / columns);
            Rect::new(
                x + 8.0 + column as f32 * (SWATCH + SWATCH_GAP),
                top + row as f32 * (SWATCH + SWATCH_GAP),
                SWATCH,
                SWATCH,
            )
        })
        .collect();
    PickerGeometry { panel, square, hue, alpha, hex, swatches }
}

/// Saturation and value at a point of the picker's square, clamped to it.
pub fn square_sv(square: Rect, point: Vec2) -> (f32, f32) {
    let s = ((point.x - square.x) / square.width.max(1.0)).clamp(0.0, 1.0);
    let v = 1.0 - ((point.y - square.y) / square.height.max(1.0)).clamp(0.0, 1.0);
    (s, v)
}

/// Hue at a point of the hue strip.
pub fn strip_hue(strip: Rect, point: Vec2) -> f32 {
    ((point.x - strip.x) / strip.width.max(1.0)).clamp(0.0, 1.0) * 360.0
}

/// Alpha at a point of the alpha strip.
pub fn strip_alpha(strip: Rect, point: Vec2) -> f32 {
    ((point.x - strip.x) / strip.width.max(1.0)).clamp(0.0, 1.0)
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
    fn range_annotation_is_for_value_or_the_named_property() {
        let node = node_with("@range(0, 100)", vec![("value", WireValue::Int(40))]);
        let spec = range_annotation(&node, "value").unwrap();
        assert_eq!((spec.min, spec.max, spec.integral), (0.0, 100.0, true));
        assert!(range_annotation(&node, "other").is_none());
        let named = node_with("@range(opacity, 0, 1)", vec![("opacity", WireValue::Float(0.5))]);
        assert_eq!(range_annotation(&named, "opacity").map(|spec| spec.max), Some(1.0));
    }

    #[test]
    fn editors_follow_the_type() {
        let node = node_with("@range(0, 10)", vec![("value", WireValue::Int(3))]);
        let typed = WireValue::Int(3);
        let editor = editor_for(&EditorContext { kind: "slider", key: "value", node: Some(&node), typed: Some(&typed), literal: None });
        assert!(matches!(editor, Editor::Slider(_)));
        let flag = WireValue::Bool(true);
        assert_eq!(
            editor_for(&EditorContext { kind: "toggle", key: "checked", node: None, typed: Some(&flag), literal: None }),
            Editor::Checkbox
        );
        let dynamic = WireValue::Expression("a + b".to_owned());
        assert!(matches!(
            editor_for(&EditorContext { kind: "label", key: "text", node: None, typed: Some(&dynamic), literal: None }),
            Editor::Locked(_)
        ));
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
        assert!(wire_from_typed("", None, "text").is_err());
    }

    #[test]
    fn hsv_round_trips() {
        let rgba = [1.0, 0.5, 0.0, 1.0];
        let back = hsv_to_rgba(rgba_to_hsv(rgba));
        for (a, b) in rgba.iter().zip(back) {
            assert!((a - b).abs() < 0.01);
        }
    }

    #[test]
    fn slider_values_land_on_steps() {
        let spec = SliderSpec { min: 0.0, max: 10.0, step: Some(2.0), integral: true };
        let track = Rect::new(0.0, 0.0, 100.0, 10.0);
        assert_eq!(spec.value_at(track, 55.0), 6.0);
        assert_eq!(spec.value_at(track, -20.0), 0.0);
        assert_eq!(spec.value_at(track, 500.0), 10.0);
    }
}
