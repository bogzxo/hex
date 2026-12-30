//! Values that an agent gives in JSON, as a scene has them in its text.

use horizon::assets2d::{PropertyInfo, PropertyKind};
use serde_json::{Map, Value};

use super::super::document::{SchemaField, measure, quoted, vector, vector3, vector4};
use super::near;

/// What a field takes.
#[derive(Debug, Clone, Copy)]
pub(super) enum Takes<'a> {
    Engine(PropertyKind),
    /// A field of a script, with the words of its enum if it has one.
    Script(&'a SchemaField, Option<&'a [String]>),
    /// The names of an entity's tags.
    Words,
}

/// `{ "fog": { "density": 1 } }` as `fog.density` and 1.
pub(super) fn flat<'a>(given: &'a Map<String, Value>, before: &str, out: &mut Vec<(String, &'a Value)>) {
    for (name, value) in given {
        let name = if before.is_empty() { name.clone() } else { format!("{before}.{name}") };
        match value {
            Value::Object(inside) if !is_vector(inside) => flat(inside, &name, out),
            _ => out.push((name, value)),
        }
    }
}

/// Some write a place as `{ "x": 1, "y": 2 }`.
fn is_vector(given: &Map<String, Value>) -> bool {
    given.len() > 1 && given.keys().all(|key| matches!(key.as_str(), "x" | "y" | "z" | "w"))
}

fn number(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => number.as_i64().map_or_else(|| number.as_f64().map(|number| number.to_string()), |number| Some(number.to_string())),
        Value::String(text) => measure(text).filter(|(_, unit)| unit.is_empty()).map(|_| text.trim().to_owned()),
        _ => None,
    }
}

/// A number with the unit that the default of its field has, or with one that it says itself.
fn measured(value: &Value, usual: &str) -> Option<String> {
    let unit = measure(usual).map_or("", |(_, unit)| unit);
    if let Value::String(text) = value
        && let Some((_, own)) = measure(text)
        && !own.is_empty()
    {
        return (!unit.is_empty() || usual == "null").then(|| text.trim().to_owned());
    }
    number(value).map(|number| format!("{number}{unit}"))
}

fn numbers(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Array(list) => list.iter().map(number).collect(),
        Value::Object(inside) if is_vector(inside) => ["x", "y", "z", "w"].iter().filter_map(|key| inside.get(*key)).map(number).collect(),
        _ => None,
    }
}

fn tuple_of(value: &Value, count: usize) -> Option<String> {
    if let Value::String(text) = value {
        let is_one = match count {
            2 => vector(text).is_some(),
            3 => vector3(text).is_some(),
            _ => vector4(text).is_some(),
        };
        return is_one.then(|| text.trim().to_owned());
    }
    numbers(value).filter(|numbers| numbers.len() == count).map(|numbers| format!("({})", numbers.join(", ")))
}

fn color(value: &Value) -> Option<String> {
    if let Value::String(text) = value {
        let hex = text.trim().trim_start_matches('#').trim_start_matches("0x");
        let is_one = matches!(hex.len(), 6 | 8) && hex.chars().all(|letter| letter.is_ascii_hexdigit());
        return if is_one { Some(format!("0x{}", hex.to_ascii_lowercase())) } else { vector4(text).map(|_| text.trim().to_owned()) };
    }
    let Value::Array(list) = value else { return None };
    let parts: Vec<f64> = list.iter().map(Value::as_f64).collect::<Option<_>>()?;
    if !matches!(parts.len(), 3 | 4) {
        return None;
    }
    if parts.iter().all(|part| (0.0..=1.0).contains(part)) {
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "it is between 0 and 255")]
        let hex: String = parts.iter().map(|part| format!("{:02x}", (part * 255.0).round() as u8)).collect();
        // How far it can be seen through is only written when it can.
        let opaque = hex.strip_suffix("ff").filter(|_| hex.len() == 8);
        return Some(format!("0x{}", opaque.unwrap_or(&hex)));
    }
    // Brighter than white, as a lamp may be.
    let mut parts = numbers(value)?;
    parts.resize(4, "1".to_owned());
    Some(format!("({})", parts.join(", ")))
}

fn list(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if text.trim_start().starts_with('[') => Some(text.trim().to_owned()),
        Value::Array(list) => {
            let entry = |value: &Value| match value {
                Value::String(text) => Some(quoted(text)),
                Value::Bool(on) => Some(on.to_string()),
                Value::Array(parts) if (2..=4).contains(&parts.len()) => tuple_of(value, parts.len()),
                Value::Object(_) => numbers(value).map(|numbers| format!("({})", numbers.join(", "))),
                other => number(other),
            };
            Some(format!("[{}]", list.iter().map(entry).collect::<Option<Vec<_>>>()?.join(", ")))
        }
        _ => None,
    }
}

/// A list whose entries are blocks, as `[{ "effect": "rust", "amount": 0.4 }]`.
pub(super) fn blocks(value: &Value, fields: &[PropertyInfo]) -> Result<String, String> {
    const WHAT: &str = "a list of blocks";
    if let Value::String(text) = value
        && text.trim_start().starts_with('[')
    {
        return Ok(text.trim().to_owned());
    }
    let block = |entry: &Value| {
        let Value::Object(given) = entry else { return Err(WHAT.to_owned()) };
        if given.keys().any(|name| fields.iter().all(|field| field.name != name)) {
            return Err(format!("{WHAT} with the fields {}", fields.iter().map(|field| field.name).collect::<Vec<_>>().join(", ")));
        }
        let parts = fields.iter().filter_map(|field| {
            let name = field.name;
            let value = given.get(name)?;
            let usual = if field.kind == PropertyKind::Angle { "0deg" } else { "" };
            let written = Takes::Engine(field.kind).written(value, usual).map_err(|what| format!("{WHAT} in which {name} is {what}"));
            Some(written.map(|written| format!("{name}: {written}")))
        });
        Ok(format!("{{ {} }}", parts.collect::<Result<Vec<_>, String>>()?.join(", ")))
    };
    let entries = value.as_array().ok_or(WHAT)?.iter().map(block).collect::<Result<Vec<_>, _>>()?;
    Ok(format!("[{}]", entries.join(", ")))
}

fn bool_of(value: &Value) -> Option<String> {
    match value {
        Value::Bool(on) => Some(on.to_string()),
        Value::String(text) if matches!(text.trim(), "true" | "false") => Some(text.trim().to_owned()),
        _ => None,
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim)
}

/// What scripts name without its ending, as `prefabs.bolt`.
const NAMED: [&str; 3] = ["prefabs", "scenes", "environments"];

/// Whether it is such a name.
fn is_name(text: &str) -> bool {
    let is_word = |word: &str| !word.is_empty() && word.chars().all(|letter| letter.is_alphanumeric() || letter == '_');
    text.split_once('.').is_some_and(|(folder, rest)| NAMED.contains(&folder) && rest.split('.').all(is_word))
}

fn one_of<'a>(value: &Value, words: impl Iterator<Item = &'a str> + Clone) -> Result<String, String> {
    let all = || words.clone().collect::<Vec<_>>().join(", ");
    let Some(word) = text(value) else { return Err(format!("one of {}", all())) };
    let word = word.trim_matches('"');
    if let Some(known) = words.clone().find(|known| known.eq_ignore_ascii_case(word)) {
        return Ok(known.to_owned());
    }
    match near(word, words.clone(), 1).first() {
        Some(near) => Err(format!("one of {}, perhaps {near}", all())),
        None => Err(format!("one of {}", all())),
    }
}

impl Takes<'_> {
    /// The value as the file has it. `usual` is the field's default. Without a value for it, the error says what the field
    /// takes.
    pub(super) fn written(self, value: &Value, usual: &str) -> Result<String, String> {
        let or = |written: Option<String>, what: &str| written.ok_or_else(|| what.to_owned());
        let unit = || match measure(usual).map(|(_, unit)| unit).filter(|unit| !unit.is_empty()) {
            Some(unit) => format!("a number of {unit}"),
            None => "a number".to_owned(),
        };
        match self {
            Self::Words => {
                let all: Option<Vec<&str>> = value.as_array().and_then(|list| list.iter().map(text).collect());
                let all = all.or_else(|| text(value).map(|text| text.trim_matches(['[', ']']).split(',').map(str::trim).filter(|word| !word.is_empty()).collect()));
                let is_word = |word: &str| word.chars().all(|letter| letter.is_alphanumeric() || letter == '_');
                let word = |word: &str| if is_word(word) { word.to_owned() } else { quoted(word.trim_matches('"')) };
                or(all.map(|all| format!("[{}]", all.into_iter().map(word).collect::<Vec<_>>().join(", "))), "a list of names")
            }
            Self::Engine(kind) => match kind {
                PropertyKind::MaybeFloat | PropertyKind::MaybeInt if value.as_str().is_some_and(|text| text.trim() == "null") => Ok("null".to_owned()),
                PropertyKind::Int | PropertyKind::MaybeInt if value.as_f64().is_some_and(|number| number.fract() != 0.0) => Err("a whole number".to_owned()),
                PropertyKind::Float | PropertyKind::Angle | PropertyKind::Int | PropertyKind::MaybeFloat | PropertyKind::MaybeInt => {
                    measured(value, usual).ok_or_else(unit)
                }
                PropertyKind::Bool => or(bool_of(value), "true or false"),
                PropertyKind::Text => or(value.as_str().map(quoted), "a text"),
                PropertyKind::Array => or(list(value), "a list"),
                PropertyKind::Vec2 => or(tuple_of(value, 2), "two numbers, [x, y]"),
                PropertyKind::Vec3 | PropertyKind::Euler => or(tuple_of(value, 3), "three numbers, [x, y, z]"),
                PropertyKind::Vec4 => or(tuple_of(value, 4), "four numbers"),
                PropertyKind::Color => or(color(value), "a color such as \"#ff8800\", or three numbers from 0 to 1"),
                PropertyKind::Asset => or(value.as_str().map(|path| quoted(&path.replace('\\', "/"))), "the path of a file in the project"),
                PropertyKind::Choice(words) => one_of(value, words.iter().copied()),
            },
            Self::Script(_, Some(words)) => one_of(value, words.iter().map(String::as_str)),
            Self::Script(field, None) => match &*field.of {
                "bool" => or(bool_of(value), "true or false"),
                "vec2" => or(tuple_of(value, 2), "two numbers, [x, y]"),
                "vec3" => or(tuple_of(value, 3), "three numbers, [x, y, z]"),
                "vec4" | "quat" | "rect" | "Rect" => or(tuple_of(value, 4), "four numbers"),
                "color" | "Color" => or(color(value), "a color such as \"#ff8800\", or three numbers from 0 to 1"),
                "int" | "i64" | "u8" | "byte" if value.as_f64().is_some_and(|number| number.fract() != 0.0) => Err("a whole number".to_owned()),
                "int" | "i64" | "u8" | "byte" | "float" | "f32" | "f64" | "number" => or(number(value), "a number"),
                "angle" => measured(value, "0deg").ok_or_else(|| "a number of degrees".to_owned()),
                "duration" => measured(value, "0s").ok_or_else(|| "a number of seconds, or a text such as \"200ms\"".to_owned()),
                "frames" => measured(value, "0fr").ok_or_else(|| "a number of frames".to_owned()),
                "length" => measured(value, "0px").ok_or_else(|| "a number of px".to_owned()),
                "list" => or(list(value), "a list"),
                "text" => or(value.as_str().map(quoted), "a text"),
                "asset" => or(text(value).map(|text| if is_name(text) { text.to_owned() } else { quoted(&text.replace('\\', "/")) }), "the name of a file of the project"),
                // A file of the project, an entity of the scene or anything else that Hex has no word for stays as it is given.
                other => match value {
                    Value::String(text) => Ok(text.trim().to_owned()),
                    Value::Bool(on) => Ok(on.to_string()),
                    Value::Array(_) => or(list(value), other),
                    _ => or(number(value), other),
                },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_get_the_form_of_the_file() {
        let engine = |kind: PropertyKind, value: Value, usual: &str| Takes::Engine(kind).written(&value, usual);
        let ok = |text: &str| Ok(text.to_owned());
        assert_eq!(engine(PropertyKind::Float, json!(2.5), "1"), ok("2.5"));
        assert_eq!(engine(PropertyKind::Float, json!(3.0), "1"), ok("3"));
        assert_eq!(engine(PropertyKind::Angle, json!(45), "30deg"), ok("45deg"));
        assert_eq!(engine(PropertyKind::Angle, json!("45deg"), "30deg"), ok("45deg"));
        assert_eq!(engine(PropertyKind::Float, json!("45deg"), "1"), Err("a number".into()));
        assert_eq!(engine(PropertyKind::Vec3, json!([1, 2.5, -3]), ""), ok("(1, 2.5, -3)"));
        assert_eq!(engine(PropertyKind::Vec3, json!({ "z": 3, "x": 1, "y": 2 }), ""), ok("(1, 2, 3)"));
        assert_eq!(engine(PropertyKind::Vec3, json!([1, 2]), ""), Err("three numbers, [x, y, z]".into()));
        assert_eq!(engine(PropertyKind::Color, json!("#FF8800"), ""), ok("0xff8800"));
        assert_eq!(engine(PropertyKind::Color, json!([1, 0.5, 0]), ""), ok("0xff8000"));
        assert_eq!(engine(PropertyKind::Color, json!([1, 0.5, 0, 1]), ""), ok("0xff8000"));
        assert_eq!(engine(PropertyKind::Color, json!([1, 0.5, 0, 0.5]), ""), ok("0xff800080"));
        assert_eq!(engine(PropertyKind::Color, json!([4, 2, 1]), ""), ok("(4, 2, 1, 1)"));
        assert_eq!(engine(PropertyKind::Text, json!("a \"b\""), ""), ok("\"a \\\"b\\\"\""));
        assert_eq!(engine(PropertyKind::Array, json!([[0, 0, 0], [5, 0, 2]]), ""), ok("[(0, 0, 0), (5, 0, 2)]"));
        assert_eq!(engine(PropertyKind::Choice(&["box", "wedge"]), json!("Wedge"), ""), ok("wedge"));
        assert_eq!(engine(PropertyKind::Choice(&["box", "wedge"]), json!("wege"), ""), Err("one of box, wedge, perhaps wedge".into()));
        assert_eq!(Takes::Words.written(&json!(["street", "very late"]), ""), ok("[street, \"very late\"]"));
    }

    #[test]
    fn a_list_of_blocks_is_written_field_by_field() {
        let written = |value: Value| blocks(&value, &horizon::components3d::WearEffect3D::FIELDS);
        let two = json!([{ "effect": "Rust", "place": "low" }, { "effect": "scratches", "direction": 20, "color": "#ff8800" }]);
        assert_eq!(written(two), Ok("[{ effect: rust, place: low }, { effect: scratches, direction: 20deg, color: 0xff8800 }]".to_owned()));
        assert_eq!(written(json!([])), Ok("[]".to_owned()));
        assert!(written(json!([{ "effect": "rusty" }])).unwrap_err().contains("perhaps rust"));
        assert!(written(json!([{ "kind": "rust" }])).unwrap_err().contains("effect, preset"));
        assert_eq!(written(json!("rust")), Err("a list of blocks".to_owned()));
    }

    #[test]
    fn groups_of_fields_become_names_with_a_dot() {
        let given = json!({ "fog": { "density": 0.4 }, "size": { "x": 1, "y": 2 }, "wind.speed": 3 });
        let mut out = Vec::new();
        flat(given.as_object().expect("an object"), "", &mut out);
        let names: Vec<&str> = out.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["fog.density", "size", "wind.speed"]);
    }

    #[test]
    fn a_file_of_the_project_is_known_by_its_name() {
        assert!(is_name("prefabs.bolt"));
        assert!(!is_name("sounds/door.ogg") && !is_name("door.ogg") && !is_name("A sentence. Another."));
    }
}
