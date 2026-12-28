//! What differs between two states of a scene or prefab, entity by entity.

use std::collections::HashMap;

use super::super::document::Entity;
use super::super::pipeline;
use super::{SAME, Scene, last_word};
use crate::agentic::model::{EntityChange, How};

/// How many names of what changed stand behind an entity.
const NAMED: usize = 4;

impl Scene {
    /// Every entity that is new, is gone or says something else than in `before`, below those that it is in. Without a state
    /// before this one all of them are new.
    pub(crate) fn changed_since(&self, before: Option<&Self>) -> Vec<EntityChange> {
        let (was, now) = (before.map(|before| &before.document), &self.document);
        let old_paths = was.map(pipeline::numbered_paths).unwrap_or_default();
        let paths = pipeline::numbered_paths(now);
        let old: HashMap<&[String], usize> = old_paths.iter().enumerate().map(|(id, path)| (path.as_slice(), id)).collect();
        let new: HashMap<&[String], usize> = paths.iter().enumerate().map(|(id, path)| (path.as_slice(), id)).collect();
        let change = |path: &[String], how: How, says: String, line: Option<usize>| EntityChange { name: path.last().cloned().unwrap_or_default(), depth: path.len() - 1, how, says, line };

        // Beside each entity the ones that are gone from it, which have no place of their own any more.
        let mut gone: HashMap<&[String], Vec<EntityChange>> = HashMap::new();
        for path in old_paths.iter().filter(|path| !new.contains_key(path.as_slice())) {
            let above = &path[..path.len() - 1];
            // What was in one that is gone went with it.
            if above.is_empty() || new.contains_key(above) {
                let inside = old_paths.iter().filter(|other| other.len() > path.len() && other.starts_with(path)).count();
                gone.entry(above).or_default().push(change(path, How::Gone, inside_of(inside), None));
            }
        }

        let mut rows: Vec<(EntityChange, &[String])> = Vec::new();
        for (id, path) in paths.iter().enumerate() {
            let entity = &now.entities[id];
            let line = Some(now.line_of(id));
            let row = match (old.get(path.as_slice()), was) {
                (Some(before), Some(was)) => {
                    let says = other_words((&was.entities[*before], &was.source), (entity, &now.source));
                    change(path, if says.is_empty() { How::Same } else { How::Changed }, says, line)
                }
                _ => {
                    let inside = paths[id + 1..].iter().take_while(|other| other.starts_with(path)).count();
                    let kinds = || entity.components.iter().map(|component| component.kind.as_str()).collect::<Vec<_>>().join(", ");
                    let says = match &entity.base {
                        _ if inside > 0 => inside_of(inside),
                        Some(base) => last_word(base.trim_matches('"')).to_owned(),
                        None => kinds(),
                    };
                    change(path, How::New, says, line)
                }
            };
            rows.push((row, path));
            rows.extend(gone.remove(path.as_slice()).into_iter().flatten().map(|row| (row, path.as_slice())));
        }
        let top: &[String] = &[];
        rows.extend(gone.remove(top).into_iter().flatten().map(|row| (row, top)));
        together(only_changed(rows.into_iter().map(|(row, _)| row).collect()))
    }
}

fn inside_of(count: usize) -> String {
    if count == 0 { String::new() } else { format!("{count} inside") }
}

/// The names of what an entity says otherwise than before, or nothing if it says the same.
fn other_words((was, before): (&Entity, &str), (now, after): (&Entity, &str)) -> String {
    let all = |entity: &Entity, source: &str| {
        let mut said: Vec<(String, String)> = entity.fields.iter().map(|field| (field.name.clone(), source[field.value.clone()].to_owned())).collect();
        said.push(("prefab".to_owned(), entity.base.clone().unwrap_or_default()));
        for part in &entity.components {
            said.push((part.kind.clone(), String::new()));
            said.extend(part.fields.iter().map(|field| (field.name.clone(), format!("{} {}", part.name, &source[field.value.clone()]))));
        }
        said.extend(entity.removed_names().map(|name| (format!("without {name}"), String::new())));
        said
    };
    let (old, new) = (all(was, before), all(now, after));
    let mut names: Vec<&str> = Vec::new();
    for (name, _) in new.iter().filter(|one| !old.contains(one)).chain(old.iter().filter(|one| !new.contains(one))) {
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    let more = names.len().saturating_sub(NAMED);
    names.truncate(NAMED);
    names.join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

/// Without those that are the same, unless something in them isn't.
fn only_changed(rows: Vec<EntityChange>) -> Vec<EntityChange> {
    let mut kept: Vec<EntityChange> = Vec::new();
    // From the last one up: how deep the entity must be that the next one kept is in.
    let mut wanted = 0;
    for row in rows.into_iter().rev() {
        if row.how != How::Same || row.depth < wanted {
            wanted = row.depth;
            kept.push(row);
        }
    }
    kept.reverse();
    kept
}

/// Many beside each other that are the same but for their names stand in one row, from the first to the last of them.
fn together(rows: Vec<EntityChange>) -> Vec<EntityChange> {
    let mut kept: Vec<EntityChange> = Vec::new();
    let mut rest = rows.as_slice();
    while let Some(first) = rest.first() {
        let is_like = |row: &&EntityChange| (row.how, row.depth, &row.says) == (first.how, first.depth, &first.says);
        let mut same = rest.iter().take_while(is_like).count();
        // The last one may have others in it.
        if rest.get(same).is_some_and(|next| next.depth > first.depth) {
            same -= 1;
        }
        if same > SAME + 1 {
            kept.extend_from_slice(&rest[..SAME - 1]);
            let from = &rest[SAME - 1];
            kept.push(EntityChange { name: format!("{} to {}", from.name, rest[same - 1].name), ..from.clone() });
        } else {
            kept.extend_from_slice(&rest[..same.max(1)]);
        }
        rest = &rest[same.max(1)..];
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::super::tests::{YARD, project};
    use super::*;

    fn rows(before: Option<&str>, after: &str) -> Vec<(usize, String, How, String)> {
        let read = |text: &str| project(text).1;
        let changed = read(after).changed_since(before.map(read).as_ref());
        changed.into_iter().map(|row| (row.depth, row.name, row.how, row.says)).collect()
    }

    fn row(depth: usize, name: &str, how: How, says: &str) -> (usize, String, How, String) {
        (depth, name.to_owned(), how, says.to_owned())
    }

    #[test]
    fn a_new_scene_has_only_new_entities() {
        assert_eq!(rows(None, YARD), [
            row(0, "Ground", How::New, "PrototypeBlock3D"),
            row(0, "Lamps", How::New, "5 inside"),
            row(1, "Lamp", How::New, "lamp"),
            row(1, "Lamp#1", How::New, "lamp"),
            row(1, "Lamp#2 to Lamp#4", How::New, "lamp"),
        ]);
    }

    #[test]
    fn a_change_stands_below_what_it_is_in() {
        assert_eq!(rows(Some(YARD), YARD), []);
        let after = YARD.replace("position: (2, 0, 3)", "position: (2, 1, 3),\n        tags: [night]").replace("size: (40, 1, 40)", "size: (40, 2, 40)");
        assert_eq!(rows(Some(YARD), &after), [
            row(0, "Ground", How::Changed, "size"),
            row(0, "Lamps", How::Same, ""),
            row(1, "Lamp#1", How::Changed, "position, tags"),
        ]);
    }

    #[test]
    fn what_is_gone_stands_where_it_was() {
        let (ground, _) = YARD.split_once("entity Lamps").expect("it has them");
        assert_eq!(rows(Some(YARD), ground), [row(0, "Lamps", How::Gone, "5 inside")]);
        let after = YARD.replace("    entity Lamp: prefabs.lamp {\n        position: (5, 0, 3),\n    },\n", "");
        assert_ne!(after, YARD);
        assert_eq!(rows(Some(YARD), &after), [row(0, "Lamps", How::Same, ""), row(1, "Lamp#4", How::Gone, "")]);
    }
}
