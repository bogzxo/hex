//! What a game that has a scene already has to be told for it to show the text as it is now.

use std::cell::Cell;

use horizon::bridge::BridgeMessage;

use super::super::document::{Document, field_value};
use super::{Scene, last_word, pipeline};

/// What an entity says of itself that a running game can be told. Everything else is read only when the entity is made.
const TOLD: &[&str] = &["position", "rotation", "scale", "size", "origin", "pivot", "enabled", "visible", "tags", "layer"];

impl Scene {
    /// What a game has to be told that began with the text `was`. `None` where the game would come out differently than one that begins
    /// with the present text, so it has to begin anew.
    pub(crate) fn edits_since(&self, was: &str) -> Option<Vec<BridgeMessage>> {
        let was = Document::parse(self.document.path.clone(), was.to_owned()).ok()?;
        let now = &self.document;
        if was.is_3d() != now.is_3d() || beside_entities(&was) != beside_entities(now) || !keeps_order(&was, now) {
            return None;
        }
        let is_known = Cell::new(true);
        let mut edits = pipeline::live_edits(&was, now, &|script, field, given| {
            let scripts = &self.project().scripts;
            let value = scripts.iter().find(|one| one.name == last_word(script)).and_then(|one| one.default_of(field, given)).map(str::to_owned);
            is_known.set(is_known.get() && (value.is_some() || field == "enabled"));
            value
        });
        let (paths, before) = (pipeline::numbered_paths(now), pipeline::numbered_paths(&was));
        for edit in &mut edits {
            match edit {
                // The game knows its files by their place in the project.
                BridgeMessage::AddToScene { parent, path, .. } => {
                    if is_in_a_copy(now, &paths, parent) {
                        return None;
                    }
                    let inside = now.path.strip_prefix(&self.root).ok()?;
                    *path = inside.to_string_lossy().replace('\\', "/");
                }
                BridgeMessage::RemoveFromScene { entity } => {
                    let (name, above) = entity.split_last()?;
                    // One that is made anew comes after its namesakes, and then the numbers would mean others.
                    let has_namesakes = || paths.iter().filter(|path| path.split_last().is_some_and(|(other, of)| of == above && plain(other) == plain(name))).count() > 1;
                    if is_in_a_copy(&was, &before, above) || paths.contains(entity) && has_namesakes() {
                        return None;
                    }
                }
                _ => {}
            }
        }
        is_known.get().then_some(edits)
    }
}

/// `Lamp` for `Lamp#2`.
fn plain(name: &str) -> &str {
    name.rsplit_once('#').filter(|(_, number)| number.parse::<usize>().is_ok()).map_or(name, |(name, _)| name)
}

/// Whether an entity or one above it is a copy of a prefab. What is written in one stands for something that the prefab gives.
fn is_in_a_copy(document: &Document, paths: &[Vec<String>], entity: &[String]) -> bool {
    let id = paths.iter().position(|path| path == entity);
    std::iter::successors(id, |id| document.entities[*id].parent).any(|id| document.entities[id].base.is_some())
}

/// The lines of a document that belong to no entity, without remarks.
fn beside_entities(document: &Document) -> Vec<&str> {
    let source = &*document.source;
    let (mut lines, mut at) = (Vec::new(), 0);
    let mut take = |text| lines.extend(str::lines(text).map(str::trim).filter(|line| !line.is_empty() && *line != "," && !line.starts_with("//")));
    for id in (0..document.entities.len()).filter(|id| document.entities[*id].parent.is_none()) {
        let text = document.text_of(id);
        if let Some(found) = source[at..].find(text) {
            take(&source[at..at + found]);
            at += found + text.len();
        }
    }
    take(&source[at..]);
    lines
}

/// Whether nothing is different that the game only reads when it makes an entity. In 2D what comes later lies on top too.
fn keeps_order(was: &Document, now: &Document) -> bool {
    let (paths, before) = (pipeline::numbered_paths(now), pipeline::numbered_paths(was));
    let old = |path: &Vec<String>| before.iter().position(|other| other == path);
    let mut last = None;
    for (id, path) in paths.iter().enumerate() {
        let Some(old) = old(path) else {
            if now.is_3d() {
                continue;
            }
            // A new one is put behind all others.
            last = Some(usize::MAX);
            continue;
        };
        if !now.is_3d() && last.is_some_and(|last| last > old) {
            return false;
        }
        last = last.max(Some(old));
        let (entity, other) = (&now.entities[id], &was.entities[old]);
        if entity.base != other.base {
            continue;
        }
        let is_told = |name: &str| name.contains('.') || TOLD.contains(&name);
        let value = |document: &'_ Document, name: &str, id: usize| field_value(&document.entities[id].fields, &document.source, &[name]).map(str::to_owned);
        let is_gone = |name: &str| name.contains('.') && value(now, name, id).is_none();
        let differs = |name: &str| !is_told(name) && value(now, name, id) != value(was, name, old);
        if !entity.removed_names().eq(other.removed_names())
            || other.fields.iter().any(|field| is_gone(&field.name) || differs(&field.name))
            || entity.fields.iter().any(|field| differs(&field.name))
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::super::tests::{YARD, project};
    use super::*;

    fn told(now: &str) -> Option<Vec<BridgeMessage>> {
        let (_folder, scene) = project(now);
        scene.edits_since(YARD)
    }

    #[test]
    fn a_game_is_told_what_is_new_in_its_scene() {
        assert_eq!(told(YARD), Some(vec![]));
        let moved = told(&YARD.replace("position: (3, 0, 3)", "position: (3, 0, 9)")).expect("a lamp can be moved");
        assert!(matches!(&moved[..], [BridgeMessage::SetComponent { entity, component, .. }] if entity.join("/") == "Lamps/Lamp#2" && component == "Transform3D"), "{moved:?}");
        let more = told(&format!("{YARD}\nentity Box {{\n    PrototypeBlock3D block {{}},\n}}\n")).expect("a box can be added");
        assert!(matches!(&more[..], [BridgeMessage::AddToScene { parent, path, .. }] if parent.is_empty() && path == "Yard.scene.hor"), "{more:?}");
        assert_eq!(told(&format!("// a remark\n{YARD}")), Some(vec![]));
    }

    /// Whatever only a new game would show makes it begin anew.
    #[test]
    fn a_game_begins_anew_for_what_it_can_not_be_told() {
        let has_door = |fields: &str| YARD.replace("    PrototypeBlock3D block {", &format!("    scripts.Door door {{ {fields} }},\n    PrototypeBlock3D block {{"));
        let since = |was: &str, now: &str| {
            let (_folder, scene) = project(now);
            scene.edits_since(was)
        };
        // A script's own value comes back when the scene no longer says one, but nobody knows that of a field it hasn't got.
        assert!(since(&has_door("speed: 5"), &has_door("")).is_some());
        assert_eq!(since(&has_door("speeed: 5"), &has_door("")), None);
        let tinted = YARD.replacen("        tags: [street, night],\n", "        bulb.intensity: 900,\n", 1);
        assert!(since(YARD, &tinted).is_some());
        assert_eq!(since(&tinted, &YARD.replacen("        tags: [street, night],\n", "", 1)), None, "only the prefab knows what it was");
        assert_eq!(told(&YARD.replacen("entity Lamp: prefabs.lamp", "entity Lamp: prefabs.other", 1)), None, "it would come after its namesakes");
        assert_eq!(told(&YARD.replace("scene 3d", "scene 2d")), None);
    }
}
