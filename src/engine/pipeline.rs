//! The render pipeline of a scene as the toolbar and the inspector show it, and the edits of a
//! document as the running preview is told of them.

use std::collections::HashMap;

use horizon::bridge::BridgeMessage;
use horizon::components2d::{LightingMode2D, PipelinePreset2D, PipelineSettings2D};
use horizon_core::Color;

use super::document::{Component, Document, Entity, Given, field_value, origin_near, triple, tuple, unquote};
use super::tags::TAGS;
use super::{inspector, schema3d};

pub(super) const COMPONENT: &str = "RenderPipeline2D";

/// The presets the toolbar offers: what it calls them, and the word a scene file has for each.
pub(super) const PRESETS: &[(&str, &str)] = &[
    ("Unlit", "unlit"),
    ("Direct 2D", "direct"),
    ("2D PBR", "pbr"),
    ("2D PBR + GI", "pathtraced"),
    ("Cinematic", "cinematic"),
];

/// The same for what lights the sprites.
const LIGHTING_MODES: &[(&str, &str)] =
    &[("Unlit", "unlit"), ("Direct", "direct"), ("PBR", "pbr"), ("PBR + GI", "pathtraced")];

const TONE_MAPS: &[&str] = &["none", "reinhard", "aces", "agx"];

/// The fields of the component in the order the inspector shows them.
pub(super) const FIELDS: &[&str] = &[
    "preset",
    "lighting_mode",
    "ambient",
    "ambient_intensity",
    "shadows",
    "shadow_softness",
    "gi_rays",
    "gi_bounces",
    "gi_intensity",
    "gi_scale",
    "bloom",
    "bloom_intensity",
    "bloom_threshold",
    "tonemap",
    "exposure",
];

/// The words a field takes, as the inspector lists them: a name and what to write.
pub(super) fn choices(key: &str) -> Option<Vec<(String, String)>> {
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| ((*word).to_owned(), (*word).to_owned()))
            .collect()
    };
    let named = |words: &[(&str, &str)]| words.iter().map(|(name, word)| ((*name).to_owned(), (*word).to_owned())).collect();
    Some(match key.rsplit('.').next()? {
        "preset" => named(PRESETS),
        "lighting_mode" => named(LIGHTING_MODES),
        "tonemap" => words(TONE_MAPS),
        _ => return None,
    })
}

fn color(color: Color) -> String {
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u32;
    let [r, g, b, _] = color.to_array();
    format!("0x{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// What `preset` sets a field to, as a scene file has it.
fn preset_value(preset: PipelinePreset2D, key: &str) -> Option<String> {
    let set = PipelineSettings2D::preset(preset);
    Some(match key {
        "preset" => preset.name().to_owned(),
        "lighting_mode" => LightingMode2D::NAMES[set.lighting_mode as usize].to_owned(),
        "ambient" => color(set.ambient),
        "ambient_intensity" => set.ambient_intensity.to_string(),
        "shadows" => set.shadows.to_string(),
        "shadow_softness" => set.shadow_softness.to_string(),
        "gi_rays" => set.gi_rays.to_string(),
        "gi_bounces" => set.gi_bounces.to_string(),
        "gi_intensity" => set.gi_intensity.to_string(),
        "gi_scale" => set.gi_scale.to_string(),
        "bloom" => set.bloom.to_string(),
        "bloom_intensity" => set.bloom_intensity.to_string(),
        "bloom_threshold" => set.bloom_threshold.to_string(),
        "tonemap" => set.tone_map.name().to_owned(),
        "exposure" => set.exposure.to_string(),
        _ => return None,
    })
}

/// The preset `component` has, the engine's own default when it names none.
pub(super) fn preset_of(component: &Component, source: &str) -> PipelinePreset2D {
    field_value(&component.fields, source, &["preset"])
        .and_then(|raw| PipelinePreset2D::parse(&unquote(raw)))
        .unwrap_or_default()
}

/// What a field that `component` leaves out is: the value its preset gives it.
pub(super) fn default_value(component: &Component, source: &str, key: &str) -> Option<String> {
    preset_value(preset_of(component, source), key)
}

/// The fields a preset decides. The others are the mood of a scene, which it keeps.
fn decided(key: &str) -> bool {
    !matches!(
        key,
        "ambient" | "ambient_intensity" | "shadow_softness" | "exposure"
    )
}

/// The entity of `doc` that has the settings and which component of it they are.
pub(super) fn find(doc: &Document) -> Option<(usize, usize)> {
    doc.entities.iter().enumerate().find_map(|(id, entity)| {
        let component = entity.components.iter().position(is_pipeline)?;
        Some((id, component))
    })
}

fn is_pipeline(component: &Component) -> bool {
    matches!(
        component.kind.rsplit('.').next(),
        Some(COMPONENT)
    )
}

pub(super) fn is_component(doc: &Document, id: usize, component: Option<usize>) -> bool {
    component.is_some_and(|i| is_pipeline(&doc.entities[id].components[i]))
}

/// What the toolbar calls the preset of `doc`, `None` when the scene has no settings.
pub(super) fn label(doc: &Document) -> Option<&'static str> {
    let (id, component) = find(doc)?;
    let preset = preset_of(&doc.entities[id].components[component], &doc.source);
    PRESETS
        .iter()
        .find(|(_, word)| *word == preset.name())
        .map(|(name, _)| *name)
}

/// Gives the scene a preset, and an entity to have it when there is none. What the file says of
/// the settings that the preset decides is brought in line with it. The entity comes back.
pub(super) fn set_preset(doc: &mut Document, word: &str) -> Result<usize, String> {
    let preset = PipelinePreset2D::parse(word).ok_or("Unknown render preset")?;
    let Some((id, index)) = find(doc) else {
        if doc.format.prefab() {
            return Err("Render settings of a prefab come from the scene that uses it. Open the scene.".into());
        }
        let taken = |name: &str| doc.entities.iter().any(|entity| entity.name == name);
        let name = (1..)
            .map(|i| match i {
                1 => "RenderPipeline".to_owned(),
                i => format!("RenderPipeline{i}"),
            })
            .find(|name| !taken(name))
            .unwrap_or_default();
        let fields = format!("preset: {}", preset.name());
        doc.create(None, &name, Some((COMPONENT, &fields)), glam::Vec2::ZERO, None)?;
        return doc
            .entities
            .iter()
            .position(|entity| entity.name == name)
            .ok_or_else(|| "Can't create the render settings".into());
    };
    let mut values = vec![("preset".to_owned(), preset.name().to_owned())];
    for field in &doc.entities[id].components[index].fields {
        let key = field.name.to_ascii_lowercase();
        if key != "preset"
            && decided(&key)
            && let Some(value) = preset_value(preset, &key)
        {
            values.push((field.name.clone(), value));
        }
    }
    doc.write_fields(id, Some(index), values)?;
    Ok(id)
}

/// The names from the root down to an entity.
pub(super) fn path(doc: &Document, id: usize) -> Vec<String> {
    let mut names = vec![doc.entities[id].name.clone()];
    let mut parent = doc.entities[id].parent;
    while let Some(id) = parent {
        names.push(doc.entities[id].name.clone());
        parent = doc.entities[id].parent;
    }
    names.reverse();
    names
}

/// The name of a field in a group, `fog.density`, is in quotes. The game refuses it without them.
fn set(entity: &[String], component: &str, fields: &[(String, String)]) -> BridgeMessage {
    let line = |(key, value): &(String, String)| match key.contains('.') {
        true => format!("\"{key}\": {value}"),
        false => format!("{key}: {value}"),
    };
    BridgeMessage::SetComponent {
        entity: entity.to_vec(),
        component: component.to_owned(),
        fields: fields.iter().map(line).collect::<Vec<_>>().join("\n"),
    }
}

/// The component that stands for the pose of an entity of `doc`, and its fields.
fn pose(doc: &Document, id: usize) -> (&'static str, Vec<(&'static str, String)>) {
    if doc.is_3d() {
        let place = doc.entities[id].place(&doc.source);
        let fields = [("position", place.position), ("rotation", place.rotation), ("scale", place.scale)];
        return ("Transform3D", fields.map(|(key, value)| (key, triple(value))).into());
    }
    let t = doc.entities[id].transform(&doc.source);
    let fields = vec![
        ("position", tuple(t.position)),
        ("rotation", format!("{}deg", t.rotation)),
        ("scale", tuple(t.scale)),
        ("size", tuple(t.size)),
        ("origin", origin_near(t.pivot).0.to_owned()),
    ];
    ("Transform2D", fields)
}

/// What a field of a script is when a scene doesn't say it, by the names of the script and the field and what the scene says
/// for the others.
pub(super) type DefaultOf<'a> = &'a dyn Fn(&str, &str, Given<'_, '_>) -> Option<String>;

/// The fields of `now` that `was` has another value for, and those only `was` has with the value
/// they fall back to.
fn changed(
    was: Option<(&Component, &str)>,
    (now, source): (&Component, &str),
    default: DefaultOf,
) -> Vec<(String, String)> {
    let old = |key: &str| was.and_then(|(was, source)| field_value(&was.fields, source, &[key]));
    let mut out: Vec<_> = now
        .fields
        .iter()
        .filter_map(|field| {
            let value = field_value(&now.fields, source, &[&field.name])?;
            (old(&field.name) != Some(value)).then(|| (field.name.clone(), value.to_owned()))
        })
        .collect();
    let gone = was.iter().flat_map(|(was, _)| &was.fields);
    for field in gone.filter(|field| field_value(&now.fields, source, &[&field.name]).is_none()) {
        let none = || (field.name == "enabled").then(|| "true".to_owned());
        let of_script = || default(&now.kind, &field.name, &|name| field_value(&now.fields, source, &[name]));
        if let Some(value) = inspector::default_value(now, source, &field.name).or_else(of_script).or_else(none) {
            out.push((field.name.clone(), value));
        }
    }
    // A preset is written over what follows from it, so what the file says besides comes along.
    if is_pipeline(now)
        && out
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("preset"))
    {
        out = now
            .fields
            .iter()
            .filter_map(|field| {
                let value = field_value(&now.fields, source, &[&field.name])?;
                Some((field.name.clone(), value.to_owned()))
            })
            .collect();
        if field_value(&now.fields, source, &["preset"]).is_none() {
            let preset = preset_of(now, source);
            out.insert(0, ("preset".into(), preset.name().to_owned()));
        }
    }
    out
}

/// The names that lead to each entity from the root of the scene down. The second of two with one name is `Lamp#1`,
/// which the game reads the same way.
pub(super) fn numbered_paths(doc: &Document) -> Vec<Vec<String>> {
    let mut seen: HashMap<(Option<usize>, &str), usize> = HashMap::new();
    let mut paths: Vec<Vec<String>> = Vec::with_capacity(doc.entities.len());
    for entity in &doc.entities {
        let nth = seen.entry((entity.parent, &entity.name)).or_default();
        let own = if *nth == 0 { entity.name.clone() } else { format!("{}#{nth}", entity.name) };
        *nth += 1;
        let above = entity.parent.map(|parent| paths[parent].clone()).unwrap_or_default();
        paths.push(above.into_iter().chain([own]).collect());
    }
    paths
}

/// What the running scene has to be told for it to be as `now` when it was as `was`: entities that came or went,
/// poses, components and the values of scripts.
pub(super) fn live_edits(was: &Document, now: &Document, default: DefaultOf) -> Vec<BridgeMessage> {
    let (old_paths, paths) = (numbered_paths(was), numbered_paths(now));
    let by_path: HashMap<_, _> = old_paths.iter().enumerate().map(|(id, path)| (path.as_slice(), id)).collect();
    // The entity each one was before. What is in a new one is new as well, and so is an instance of another prefab.
    let mut old: Vec<Option<usize>> = Vec::with_capacity(paths.len());
    for (entity, path) in now.entities.iter().zip(&paths) {
        let found = by_path.get(path.as_slice()).copied();
        let found = found.filter(|id| was.entities[*id].base == entity.base);
        old.push(found.filter(|_| entity.parent.is_none_or(|parent| old[parent].is_some())));
    }
    let mut kept = vec![false; was.entities.len()];
    old.iter().flatten().for_each(|id| kept[*id] = true);

    let mut out = Vec::new();
    // From the last to the first, so that the numbers of those before stay right.
    for (id, entity) in was.entities.iter().enumerate().rev() {
        if !kept[id] && entity.parent.is_none_or(|parent| kept[parent]) {
            out.push(BridgeMessage::RemoveFromScene { entity: old_paths[id].clone() });
        }
    }
    for (id, entity) in now.entities.iter().enumerate() {
        match old[id] {
            Some(before) => changes_of((was, before), (now, id), &paths[id], default, &mut out),
            // It comes with everything in it.
            None if entity.parent.is_some_and(|parent| old[parent].is_none()) => {}
            None => out.push(BridgeMessage::AddToScene {
                parent: entity.parent.map(|parent| paths[parent].clone()).unwrap_or_default(),
                path: now.path.to_string_lossy().replace('\\', "/"),
                source: format!("scene {}\n{}\n", if now.is_3d() { "3d" } else { "2d" }, now.text_of(id)),
            }),
        }
    }
    out
}

/// The `edits` of a prefab for each of its `copies` in the running scene. A copy has a place, tags and a layer of its own.
/// Entities that came or went are in the game from its next start.
pub(super) fn in_copies(edits: &[BridgeMessage], copies: &[Vec<String>]) -> Vec<BridgeMessage> {
    let mut out = Vec::new();
    for edit in edits {
        let (BridgeMessage::SetComponent { entity: inside, component, .. } | BridgeMessage::RemoveComponent { entity: inside, component }) = edit
        else {
            continue;
        };
        if inside.len() == 1 && matches!(component.as_str(), "Transform2D" | "Transform3D" | "Entity") {
            continue;
        }
        for copy in copies {
            let mut edit = edit.clone();
            if let BridgeMessage::SetComponent { entity, .. } | BridgeMessage::RemoveComponent { entity, .. } = &mut edit {
                *entity = copy.iter().chain(inside.iter().skip(1)).cloned().collect();
            }
            out.push(edit);
        }
    }
    out
}

/// What is another in the entity `id` than it was in `before`.
fn changes_of(
    (was, before): (&Document, usize),
    (now, id): (&Document, usize),
    names: &[String],
    default: DefaultOf,
    out: &mut Vec<BridgeMessage>,
) {
    let (entity, old) = (&now.entities[id], &was.entities[before]);
    let (transform, pose_now) = pose(now, id);
    let moved = pose_now.into_iter().zip(pose(was, before).1);
    let moved: Vec<_> = moved.filter(|(now, was)| now != was).map(|((key, value), _)| (key.to_owned(), value)).collect();
    if !moved.is_empty() {
        out.push(set(names, transform, &moved));
    }
    let mut own = vec![];
    if entity.visible(&now.source) != old.visible(&was.source) {
        own.push(("enabled".to_owned(), entity.visible(&now.source).to_string()));
    }
    for (key, none) in [(TAGS, "[]"), ("layer", "0")] {
        let [now, was] = [(entity, now), (old, was)].map(|(e, doc)| field_value(&e.fields, &doc.source, &[key]));
        if now != was {
            own.push((key.to_owned(), now.unwrap_or(none).to_owned()));
        }
    }
    if !own.is_empty() {
        out.push(set(names, "Entity", &own));
    }
    component_changes((old, was), (entity, now), names, default, out);
    // `sprite.tint: ...` on an instance is a field of a component its prefab has, `Child.sprite.tint: ...` one of an
    // entity in it, and `environment.fog.density: ...` one that is in a group. Entities begin with a large letter.
    for field in entity.fields.iter().filter(|field| field.name.contains('.')) {
        let value = field_value(&entity.fields, &now.source, &[&field.name]);
        let before = field_value(&old.fields, &was.source, &[&field.name]);
        let parts: Vec<_> = field.name.split('.').collect();
        let is_component = |name: &str| name.starts_with(|letter: char| !letter.is_uppercase());
        let parts = match parts.as_slice() {
            [children @ .., component, group, key] if schema3d::is_group(group) && is_component(component) => {
                Some((children, component, format!("{group}.{key}")))
            }
            [children @ .., component, key] => Some((children, component, (*key).to_owned())),
            _ => None,
        };
        if let (Some(value), Some((children, component, key))) = (value, parts)
            && before != Some(value)
        {
            let names: Vec<_> = names.iter().cloned().chain(children.iter().map(|name| (*name).to_owned())).collect();
            out.push(set(&names, component, &[(key, value.to_owned())]));
        }
    }
}

/// What is another in the components of an entity. The game counts those of one kind, so one that went is taken out
/// before the others are told about theirs.
fn component_changes(
    (old, was): (&Entity, &Document),
    (entity, now): (&Entity, &Document),
    names: &[String],
    default: DefaultOf,
    out: &mut Vec<BridgeMessage>,
) {
    let mut kinds: Vec<&str> = vec![];
    for component in entity.components.iter().chain(&old.components) {
        if !kinds.contains(&&*component.kind) {
            kinds.push(&component.kind);
        }
    }
    for kind in kinds {
        let of = |entity: &'_ Entity| -> Vec<usize> {
            let all = entity.components.iter().enumerate();
            all.filter(|(_, component)| component.kind == kind).map(|(at, _)| at).collect()
        };
        let (before, after) = (of(old), of(entity));
        let called = |nth: usize| if nth == 0 { kind.to_owned() } else { format!("{kind}#{nth}") };
        let is_there = |at: &usize| after.iter().any(|now| entity.components[*now].name == old.components[*at].name);
        // One of a kind may have another name now and is the same.
        let single = before.len() == 1 && after.len() == 1;
        let mut stays: Vec<usize> = before.iter().copied().filter(|at| single || is_there(at)).collect();
        let in_order = |stays: &[usize]| {
            stays.len() <= after.len()
                && stays.iter().zip(&after).all(|(was, now)| {
                    single || old.components[*was].name == entity.components[*now].name
                })
        };
        if !in_order(&stays) {
            stays.clear();
        }
        for (nth, at) in before.iter().enumerate().rev() {
            if !stays.contains(at) {
                out.push(BridgeMessage::RemoveComponent { entity: names.to_vec(), component: called(nth) });
            }
        }
        for (nth, at) in after.iter().enumerate() {
            let before = stays.get(nth).map(|at| (&old.components[*at], was.source.as_str()));
            let fields = changed(before, (&entity.components[*at], &now.source), default);
            if !fields.is_empty() || before.is_none() {
                out.push(set(names, &called(nth), &fields));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(was: &Document, now: &Document) -> Vec<BridgeMessage> {
        let default = |script: &str, field: &str, _: Given<'_, '_>| (script == "Walker" && field == "speed").then(|| "2".to_owned());
        live_edits(was, now, &default)
    }

    const SCENE: &str = r#"scene 2d
entity Torch {
  position: (10, 20),
  Sprite2D sprite {
    asset: "torch.png",
    roughness: 0.5,
  },
  Light2D glow { range: 90 },
  TorchFlicker flicker { speed: 2 },
}
entity Hero: prefabs.Hero {
  sprite.metallic: 0.1,
}
"#;

    fn doc(source: &str) -> Document {
        Document::parse("Main.scene.hor".into(), source.into()).unwrap()
    }

    fn told(edits: &[BridgeMessage]) -> Vec<String> {
        edits
            .iter()
            .map(|edit| match edit {
                BridgeMessage::SetComponent {
                    entity,
                    component,
                    fields,
                } => {
                    format!(
                        "{} {component} {}",
                        entity.join("/"),
                        fields.replace('\n', ", ")
                    )
                }
                BridgeMessage::RemoveComponent { entity, component } => format!("{} without {component}", entity.join("/")),
                BridgeMessage::AddToScene { parent, source, .. } => {
                    format!("add to '{}' {}", parent.join("/"), source.trim().replace('\n', " "))
                }
                BridgeMessage::RemoveFromScene { entity } => format!("remove {}", entity.join("/")),
                _ => "?".into(),
            })
            .collect()
    }

    #[test]
    fn the_running_game_is_told_what_changed_and_no_more() {
        let was = doc(SCENE);
        assert!(news(&was, &was).is_empty());
        let now = doc(&SCENE
            .replace("(10, 20)", "(11, 20)")
            .replace("roughness: 0.5", "normal_strength: 0.75")
            .replace("range: 90", "range: 120")
            .replace("speed: 2", "speed: 3")
            .replace("metallic: 0.1", "metallic: 0.9"));
        assert_eq!(
            told(&news(&was, &now)),
            [
                "Torch Transform2D position: (11, 20)",
                "Torch Sprite2D normal_strength: 0.75, roughness: 1",
                "Torch Light2D range: 120",
                "Torch TorchFlicker speed: 3",
                "Hero sprite metallic: 0.9",
            ]
        );
    }

    const ROOM: &str = r#"scene 3d
entity Hall {
  entity Pillar {
    position: (1, 0, 2),
    PrototypeBlock3D block { shape: box, size: (1, 3, 1) },
    Material3D wood { slot: "Wood", roughness: 0.8 },
    Material3D iron { slot: "Iron", metallic: 1 },
    Turner turner { speed: 2 },
  },
}
entity Lamp { position: (0, 3, 0), OmniLight3D light { range: 6, color: 0xFFFFFF } }
entity Hero: prefabs.Hero { position: (4, 0, 0) }
"#;

    #[test]
    fn a_running_3d_game_is_told_of_places_lights_and_materials() {
        let was = doc(ROOM);
        assert!(news(&was, &was).is_empty());
        let edits = |from: &str, to: &str| {
            assert!(ROOM.contains(from));
            told(&news(&was, &doc(&ROOM.replace(from, to))))
        };
        assert_eq!(edits("(1, 0, 2)", "(1, 0.5, 2)"), ["Hall/Pillar Transform3D position: (1, 0.5, 2)"]);
        assert_eq!(
            edits("position: (4, 0, 0)", "position: (4, 0, 0), rotation: (0, 90, 0), scale: (2, 2, 2)"),
            ["Hero Transform3D rotation: (0, 90, 0), scale: (2, 2, 2)"]
        );
        assert_eq!(edits("(1, 3, 1)", "(1, 4, 1)"), ["Hall/Pillar PrototypeBlock3D size: (1, 4, 1)"]);
        assert_eq!(edits("range: 6", "range: 9"), ["Lamp OmniLight3D range: 9"]);
        // The second material is not taken for the first.
        assert_eq!(edits("metallic: 1", "metallic: 0.5"), ["Hall/Pillar Material3D#1 metallic: 0.5"]);
        assert_eq!(edits(", roughness: 0.8", ""), ["Hall/Pillar Material3D roughness: 0.6"]);
        assert_eq!(edits("speed: 2", "speed: 3"), ["Hall/Pillar Turner speed: 3"]);
        // Without a value a script has its default, and one that nobody knows keeps what it has.
        assert_eq!(edits("Turner turner { speed: 2 }", "Turner turner {}"), Vec::<String>::new());
        let walker = |fields: &str| doc(&ROOM.replace("Turner turner { speed: 2 }", &format!("Walker walker {{{fields}}}")));
        assert_eq!(told(&news(&walker(" speed: 9 "), &walker(""))), ["Hall/Pillar Walker speed: 2"]);
        // A default that is another field is what the scene has there now.
        let follows = |_: &str, field: &str, given: Given<'_, '_>| (field == "now").then(|| given("speed").unwrap_or("2").to_owned());
        let edits_of = |was: &str, now: &str| told(&live_edits(&walker(was), &walker(now), &follows));
        assert_eq!(edits_of(" speed: 9, now: 5 ", " speed: 9 "), ["Hall/Pillar Walker now: 9"]);
        assert_eq!(
            edits("entity Hero", "entity Cup { position: (0, 1, 0), PrototypeBlock3D block { shape: cylinder } }\nentity Hero"),
            ["add to '' scene 3d entity Cup { position: (0, 1, 0), PrototypeBlock3D block { shape: cylinder } }"]
        );
    }

    #[test]
    fn a_running_3d_game_is_told_of_the_fields_in_the_groups_of_its_environment() {
        let scene = "scene 3d\nentity Sky {\n    Environment3D environment {\n        quality: high,\n        fog: { density: 0.4 },\n    },\n}\nentity Far: prefabs.sky {\n    environment.fog.density: 0.1,\n    Lamp.fog.density: 1,\n    Room.sky.wind.strength: 2,\n}\n";
        let edits = |from: &str, to: &str| {
            assert!(scene.contains(from));
            told(&news(&doc(scene), &doc(&scene.replace(from, to))))
        };
        assert_eq!(edits("{ density: 0.4 }", "{ density: 0.2, height: 3 }"), [r#"Sky Environment3D "fog.density": 0.2, "fog.height": 3"#]);
        assert_eq!(edits("density: 0.1", "density: 0.3"), [r#"Far environment "fog.density": 0.3"#]);
        assert_eq!(edits("density: 1", "density: 2"), ["Far/Lamp fog density: 2"]);
        assert_eq!(edits("    environment.fog.density: 0.1,\n", "    Model.soft.chest.stiffness: 4,\n"), [r#"Far/Model soft "chest.stiffness": 4"#]);
        assert_eq!(edits("strength: 2", "strength: 3"), [r#"Far/Room sky "wind.strength": 3"#]);
        // The game reads what it is told, by the same names.
        let two = news(&doc(scene), &doc(&scene.replace("{ density: 0.4 }", "{ density: 0.2, height: 3 }")));
        let [BridgeMessage::SetComponent { fields, .. }] = &two[..] else { panic!("{two:?}") };
        let read = horizon::assets2d::parse_fields(fields).expect("the game reads it");
        assert_eq!(read.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["fog.density", "fog.height"]);
        // What is taken out is as it is by itself.
        let plain = edits("        fog: { density: 0.4 },\n", "");
        assert!(plain.len() == 1 && plain[0].starts_with(r#"Sky Environment3D "fog.density": "#), "{plain:?}");
    }

    #[test]
    fn a_running_3d_game_is_told_of_what_came_and_what_went() {
        let edits = |from: &str, to: &str| {
            assert!(ROOM.contains(from));
            let now = doc(&ROOM.replace(from, to));
            (told(&news(&doc(ROOM), &now)), told(&news(&now, &doc(ROOM))))
        };
        let (gone, back) = edits("entity Hero: prefabs.Hero { position: (4, 0, 0) }", "");
        assert_eq!(gone, ["remove Hero"]);
        assert_eq!(back, ["add to '' scene 3d entity Hero: prefabs.Hero { position: (4, 0, 0) }"]);
        // A new one brings what is in it, and one with another prefab is another one.
        let (new, gone) = edits("  entity Pillar {", "  entity Shelf { entity Cup { position: (0, 1, 0) } },\n  entity Pillar {");
        assert_eq!(new, ["add to 'Hall' scene 3d entity Shelf { entity Cup { position: (0, 1, 0) } }"]);
        assert_eq!(gone, ["remove Hall/Shelf"]);
        let (other, _) = edits("prefabs.Hero", "prefabs.Guard");
        assert_eq!(other, ["remove Hero", "add to '' scene 3d entity Hero: prefabs.Guard { position: (4, 0, 0) }"]);

        // Without the first material the second one is the first.
        let (gone, back) = edits("    Material3D wood { slot: \"Wood\", roughness: 0.8 },\n", "");
        assert_eq!(gone, ["Hall/Pillar without Material3D"]);
        assert_eq!(
            back,
            [
                "Hall/Pillar without Material3D",
                "Hall/Pillar Material3D slot: \"Wood\", roughness: 0.8",
                "Hall/Pillar Material3D#1 slot: \"Iron\", metallic: 1",
            ]
        );
        let (gone, back) = edits("    Material3D iron { slot: \"Iron\", metallic: 1 },\n", "");
        assert_eq!(gone, ["Hall/Pillar without Material3D#1"]);
        assert_eq!(back, ["Hall/Pillar Material3D#1 slot: \"Iron\", metallic: 1"]);

        let (off, on) = edits("position: (1, 0, 2)", "position: (1, 0, 2), enabled: false, tags: [wall, night], layer: actors");
        assert_eq!(off, ["Hall/Pillar Entity enabled: false, tags: [wall, night], layer: actors"]);
        assert_eq!(on, ["Hall/Pillar Entity enabled: true, tags: [], layer: 0"]);
        let (off, on) = edits("range: 6", "range: 6, enabled: false");
        assert_eq!((off[0].as_str(), on[0].as_str()), ("Lamp OmniLight3D enabled: false", "Lamp OmniLight3D enabled: true"));
    }

    #[test]
    fn two_of_one_name_are_told_apart() {
        let two = "scene 3d\nentity Lamp { position: (1, 0, 0) }\nentity Lamp { position: (2, 0, 0) }\n";
        let was = doc(two);
        assert!(news(&was, &was).is_empty());
        let moved = doc(&two.replace("(2, 0, 0)", "(3, 0, 0)"));
        assert_eq!(told(&news(&was, &moved)), ["Lamp#1 Transform3D position: (3, 0, 0)"]);
        let one = doc("scene 3d\nentity Lamp { position: (1, 0, 0) }\n");
        assert_eq!(told(&news(&was, &one)), ["remove Lamp#1"]);
    }

    #[test]
    fn every_light_of_the_engine_has_a_name_here() {
        let words = |named: &[(&'static str, &'static str)]| named.iter().map(|(_, word)| *word).collect::<Vec<_>>();
        assert_eq!(words(LIGHTING_MODES), LightingMode2D::NAMES);
        assert_eq!(words(PRESETS), PipelinePreset2D::NAMES);
    }

    #[test]
    fn a_preset_is_one_edit_and_undone_as_one() {
        let mut now = doc(SCENE);
        assert_eq!(label(&now), None);
        let was = now.clone();
        let id = set_preset(&mut now, "pathtraced").unwrap();
        assert_eq!(label(&now), Some("2D PBR + GI"));
        assert!(is_component(&now, id, Some(0)));
        let edits = told(&news(&was, &now));
        assert_eq!(edits.len(), 1);
        assert!(edits[0].starts_with("add to '' scene 2d entity RenderPipeline"), "{edits:?}");
        assert!(edits[0].contains("preset: pathtraced"), "{edits:?}");

        // What the file says of the things a preset decides goes along with the next one.
        now.write_field(id, Some(0), "lighting_mode", "pathtraced".into())
            .unwrap();
        now.write_field(id, Some(0), "exposure", "1.5".into())
            .unwrap();
        let was = now.clone();
        set_preset(&mut now, "unlit").unwrap();
        assert_eq!(label(&now), Some("Unlit"));
        let edits = told(&news(&was, &now));
        assert_eq!(edits.len(), 1);
        for part in [
            "preset: unlit",
            "lighting_mode: unlit",
            "exposure: 1.5",
        ] {
            assert!(edits[0].contains(part), "{edits:?}");
        }
        now.undo();
        assert_eq!(now.source, was.source);

        // The game goes back to the preset as well.
        let edits = told(&news(
            &doc(&was.source.replace("pathtraced", "unlit")),
            &now,
        ));
        assert!(edits[0].contains("preset: pathtraced"), "{edits:?}");
        assert!(set_preset(&mut doc("prefab 2d\nentity A {}\n"), "pbr").is_err());
    }

    #[test]
    fn a_preset_is_chosen_where_a_field_is_written_twice() {
        let one_line = "RenderPipeline2D pipeline { lighting_mode: unlit, lighting_mode: unlit }";
        let lines = "RenderPipeline2D pipeline {\n        lighting_mode: unlit,\n        lighting_mode: unlit,\n    }";
        for block in [one_line, lines] {
            let mut now = doc(&format!("scene 2d\n\nentity Look {{\n    {block},\n}}\n"));
            let id = set_preset(&mut now, "pathtraced").unwrap();
            let component = &now.entities[id].components[0];
            for key in ["preset", "lighting_mode"] {
                let value = field_value(&component.fields, &now.source, &[key]);
                assert_eq!(value, Some("pathtraced"), "{key} in {}", now.source);
            }
        }
    }

    #[test]
    fn every_field_has_a_value_the_engine_reads() {
        let mut now = doc(SCENE);
        let id = set_preset(&mut now, "cinematic").unwrap();
        let component = &now.entities[id].components[0];
        for key in FIELDS {
            let value = default_value(component, &now.source, key);
            assert!(value.is_some_and(|value| !value.is_empty()), "{key}");
        }
        for (key, field) in [("preset", "cinematic"), ("lighting_mode", "pathtraced")] {
            let words = choices(key).unwrap();
            assert!(words.iter().any(|(_, word)| *word == field), "{key}");
        }
    }
}
