//! The color presets of `Hair3D` in the Inspector. A preset writes fields and nothing else, so each of them can be changed after it.

use std::rc::Rc;

use super::inspector::{Item, Kind, Property};
use super::*;

pub(super) const KIND: &str = "Hair3D";
/// The line with the presets. It is no field of the component, and no file has it.
pub(super) const PRESET: &str = "color_preset";
/// What the line says when no preset has these values.
const OWN: &str = "Custom";

const FIELDS: [&str; 5] = ["color", "tip_color", "root_darkness", "variation", "gloss"];
/// The values are in the order of [`FIELDS`]. The first one that isn't black is what the engine takes without any.
const PRESETS: [(&str, [&str; 5]); 7] = [
    ("Black", ["0x181513", "0x201c19", "0.25", "0.25", "0.65"]),
    ("Dark Brown", ["0x3c2e25", "0x544032", "0.35", "0.3", "0.5"]),
    ("Brown", ["0x5a4030", "0x7a5a42", "0.35", "0.3", "0.5"]),
    ("Dirty Blonde", ["0x927152", "0xbc9b72", "0.35", "0.45", "0.5"]),
    ("Blonde", ["0xb0936a", "0xd2b98e", "0.35", "0.4", "0.5"]),
    ("Red", ["0x864a30", "0xae6e4c", "0.35", "0.35", "0.5"]),
    ("Gray", ["0x7d7b78", "0x9c9a96", "0.25", "0.5", "0.45"]),
];

/// Whether both are the same color or number, however they are written.
fn is_same(a: &str, b: &str) -> bool {
    match (a.parse::<f32>(), b.parse::<f32>()) {
        (Ok(a), Ok(b)) => (a - b).abs() < 1.0e-4,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// The preset that has these values, which are given by the names of the fields.
fn preset_of<'a>(value: impl Fn(&str) -> Option<&'a str>) -> &'static str {
    let has = |values: &[&str; 5]| FIELDS.iter().zip(values).all(|(field, wanted)| value(field).is_some_and(|value| is_same(value, wanted)));
    PRESETS.iter().find(|(_, values)| has(values)).map_or(OWN, |(name, _)| name)
}

/// Puts the line with the presets above the colors of a `Hair3D`, whose lines begin at `start`.
pub(super) fn add_presets(items: &mut Vec<Item>, start: usize) {
    let of = |wanted: &str| {
        items[start..].iter().position(|item| matches!(item, Item::Field { property, .. } if property.key.rsplit('.').next() == Some(wanted) && !is_of_region(&property.key)))
    };
    let raw = |field: &str| match &items[start + of(field)?] {
        Item::Field { raw, .. } => Some(&**raw),
        _ => None,
    };
    let now = preset_of(raw);
    let Some((at, Item::Field { property, .. })) = of("color").map(|at| (start + at, &items[start + at])) else { return };
    let key = with_name(&property.key, PRESET);
    let mut property = Property::new(property.component, &key, now);
    (property.kind, property.words) = (Kind::Choice, Some(PRESETS.iter().map(|(name, _)| (*name).to_owned()).collect()));
    let item = Item::Field {
        property,
        label: "Color preset".into(),
        raw: now.into(),
        hint: "Sets the colors, the root darkness, the variation and the gloss. Each of them can be changed afterwards.".into(),
        is_set: false,
        overridden: false,
        picture: None,
        missing: None,
        mixed: 0,
        when: None,
    };
    items.insert(at, item);
}

/// Whether a field belongs to one region of the head.
fn is_of_region(key: &str) -> bool {
    ["fringe", "crown", "sides", "nape", "tail"].iter().any(|region| key.split('.').any(|part| part == *region))
}

/// The key of another field beside the one with this key.
fn with_name(key: &str, name: &str) -> String {
    key.rsplit_once('.').map_or_else(|| name.to_owned(), |(before, _)| format!("{before}.{name}"))
}

pub(super) fn is_preset(property: &Property) -> bool {
    property.key.rsplit('.').next() == Some(PRESET) && property.words.is_some()
}

impl EngineWorkspaceView {
    /// Writes the fields of a preset, as one step. Returns why it can't.
    pub(super) fn write_hair_preset(&mut self, id: usize, property: &Property, name: &str) -> Option<String> {
        let (_, values) = PRESETS.iter().find(|(preset, _)| *preset == name)?;
        let mut writes = vec![];
        for (field, value) in FIELDS.iter().zip(values) {
            let field = Property::new(property.component, &with_name(&property.key, field), value);
            writes.extend(std::iter::once((id, field.clone())).chain(self.others_with(id, &field)).map(|(id, field)| (id, field, (*value).to_owned())));
        }
        let result = self.write_each(writes, true);
        let fault = result.as_ref().err().cloned();
        self.result(result);
        fault
    }
}

#[cfg(test)]
mod tests {
    use super::super::script_saved_tests::Shown;
    use super::*;

    #[test]
    fn the_engine_begins_with_the_preset_dark_brown() {
        let fields = super::super::schema3d::fields(KIND).unwrap();
        let value = |name: &str| fields.iter().find(|field| field.name == name).map(|field| &*field.value);
        assert!(FIELDS.iter().all(|field| value(field).is_some()), "the engine calls them something else");
        assert_eq!(preset_of(value), "Dark Brown");
        // Another gloss is no preset any more.
        assert_eq!(preset_of(|name| if name == "gloss" { Some("0.9") } else { value(name) }), OWN);
        assert_eq!(preset_of(|_| None), OWN);
    }

    #[test]
    fn a_preset_is_one_step_and_its_values_can_be_changed() {
        let mut shown = Shown::new("scene 3d\nentity Hero {\n    Hair3D hair {\n        groom: \"models/figure.groom\",\n        wave: 0.4,\n    },\n}\n");
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.select(Some(0));
        let line = |view: &EngineWorkspaceView| {
            let items = view.inspector.items(view.document.as_ref().unwrap(), 0, &[], None);
            items.iter().find_map(|item| match item {
                Item::Field { property, raw, .. } if is_preset(property) => Some((property.clone(), raw.to_string())),
                _ => None,
            })
        };
        let (preset, now) = line(view).unwrap();
        assert_eq!(now, "Dark Brown");
        let before = view.document.as_ref().unwrap().source.clone();
        for (name, values) in PRESETS {
            view.edit_property(preset.clone(), Vec2::ZERO, Shown::BOUNDS, false);
            let Some(Popup::Options(_, offered)) = view.popup.take() else { panic!("a list") };
            assert_eq!(offered.len(), PRESETS.len());
            assert_eq!(view.write_property(0, &preset, name), None);
            assert_eq!(line(view).unwrap().1, name);
            let source = &view.document.as_ref().unwrap().source;
            assert!(values.iter().all(|value| source.contains(value)) && source.contains("wave: 0.4") && !source.contains(PRESET), "{source}");
            let gloss = Property::new(Some(0), "gloss", "0.5");
            assert_eq!(view.write_property(0, &gloss, "0.93"), None);
            assert_eq!(line(view).unwrap().1, OWN);
            // One step for the gloss and one for the whole preset.
            let document = view.document.as_mut().unwrap();
            document.undo();
            document.undo();
            assert_eq!(document.source, before);
        }
    }
}
