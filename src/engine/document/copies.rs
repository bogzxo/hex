//! Entities as text on the clipboard, and many copies of them at once. Each copy stands where it is to be in the world, whatever
//! it is below, and all of them come into the text of the document in one go.

use std::collections::HashSet;
use std::ops::Range;

use glam::{Affine2, Affine3A, Vec2};

use super::{Document, Place3, entity_head, indented, is_place, joined};
use crate::engine::pipeline;

/// Below a parent of this size nothing has a place.
pub(super) const FLAT: f32 = 1e-9;

impl Document {
    fn header(&self) -> &'static str {
        if self.solid { "scene 3d" } else { "scene 2d" }
    }

    /// An entity in a document of its own, which knows what its prefab says as this one does.
    fn alone(&self, text: &str) -> Result<Self, String> {
        Self::parse(self.path.clone(), format!("{}\n{text}\n", self.header()))
    }

    /// Puts the only entity of a document to a place of the world below `parent` of this one.
    fn stands_below(&self, alone: &mut Self, parent: Option<usize>, solid: Affine3A, flat: Affine2) -> Result<(), String> {
        const WHY: &str = "Can't add an entity under a parent with zero scale";
        if self.solid {
            let above = parent.map_or(Affine3A::IDENTITY, |parent| self.world3(parent));
            if above.matrix3.determinant().abs() < FLAT {
                return Err(WHY.into());
            }
            let edits = alone.place_edits_below(above, 0, Place3::of(above.inverse() * solid))?;
            return alone.patch(edits, false);
        }
        let above = parent.map_or(Affine2::IDENTITY, |parent| self.world(parent));
        if above.matrix2.determinant().abs() < 1e-5 {
            return Err(WHY.into());
        }
        let (scale, turn, position) = (above.inverse() * flat).to_scale_angle_translation();
        let was = alone.entities[0].transform(&alone.source);
        let near = |a: Vec2, b: Vec2| a.abs_diff_eq(b, 1e-5);
        let turn = turn.to_degrees();
        // What didn't change keeps its digits.
        let rotation = if (turn - was.rotation).abs() < 1e-3 { was.rotation } else { turn };
        let place = super::Transform { position, rotation, scale: if near(scale, was.scale) { was.scale } else { scale }, ..was };
        alone.transform(0, place, false)
    }

    /// What is chosen as the text of a document, each entity where it stands in the world. It can be pasted here, into another scene
    /// and into a file.
    pub fn copied_text(&self, chosen: &[usize]) -> Result<String, String> {
        let mut all = Vec::new();
        for id in self.topmost(chosen) {
            let mut alone = self.alone(&self.renamed(id, &self.entities[id].name))?;
            let (solid, flat) = if self.solid { (self.world3(id), Affine2::IDENTITY) } else { (Affine3A::IDENTITY, self.world(id)) };
            // As if it were at the top of a scene.
            let top = Self::parse_alone(self.path.clone(), format!("{}\n", self.header()))?;
            top.stands_below(&mut alone, None, solid, flat)?;
            all.push(alone.text_of(0).to_owned());
        }
        Ok(format!("{}\n", all.join("\n\n")))
    }

    /// Whether a text has entities, as a file has them or without its first line.
    pub fn are_entities(text: &str) -> bool {
        let first = text.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//")).unwrap_or_default();
        ["entity ", "scene ", "prefab "].iter().any(|word| first.starts_with(word)) && text.contains("entity ")
    }

    /// Adds the entities of a text below `parent`, where they stand in the world by the text. Answers with where they are. It is no
    /// step of undo yet.
    pub fn paste(&mut self, text: &str, parent: Option<usize>) -> Result<Vec<usize>, String> {
        const NOTHING: &str = "Can't paste, the clipboard has no entities";
        if !Self::are_entities(text) {
            return Err(NOTHING.into());
        }
        let text = text.replace("\r\n", "\n");
        let text = text.trim();
        let whole = if text.starts_with("scene ") || text.starts_with("prefab ") { text.to_owned() } else { format!("{}\n{text}\n", self.header()) };
        let from = Self::parse(self.path.clone(), whole).map_err(|why| format!("Can't paste the entities of the clipboard: {why}"))?;
        let other = if self.solid { "2D" } else { "3D" };
        let is_other = from.solid != self.solid || from.entities.iter().any(|node| node.components.iter().any(|part| part.kind.ends_with(other)));
        if is_other {
            return Err(format!("Can't paste {other} entities into a {} document", if self.solid { "3D" } else { "2D" }));
        }
        let parent = self.place_for(parent);
        let mut added = Vec::new();
        for id in from.children_of_the_top() {
            let place = if self.solid { (from.world3(id), Affine2::IDENTITY) } else { (Affine3A::IDENTITY, from.world(id)) };
            let alone = from.alone(&from.renamed(id, &from.entities[id].name))?;
            added.push((parent, from.entities[id].name.clone(), alone, vec![place]));
        }
        if added.is_empty() {
            return Err(NOTHING.into());
        }
        self.add_all(added)
    }

    fn children_of_the_top(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.entities.len()).filter(|id| self.entities[*id].parent.is_none())
    }

    /// Copies what is chosen once for each of `by`, which moves the original in the world, see [`copy_to`](Self::copy_to).
    pub fn copy_by(&mut self, chosen: &[usize], by: &[Affine3A]) -> Result<Vec<usize>, String> {
        let goes = self.topmost(chosen).into_iter().map(|id| {
            let world = self.world3(id);
            (id, by.iter().map(|by| *by * world).collect())
        });
        self.copy_to(goes.collect())
    }

    /// Copies entities, each to its places in the world. Answers with where the copies are. It is no step of undo yet.
    pub fn copy_to(&mut self, goes: Vec<(usize, Vec<Affine3A>)>) -> Result<Vec<usize>, String> {
        if !self.solid {
            return Err("Can't make a row of copies in a 2D scene".into());
        }
        if self.root_of_prefab().is_some_and(|root| goes.iter().any(|(id, _)| *id == root)) {
            return Err("The root of a prefab can't be duplicated, a prefab has exactly one root. Duplicate its children, or the file in the Explorer.".into());
        }
        let mut added = Vec::new();
        for (id, places) in goes {
            let node = &self.entities[id];
            let alone = self.alone(&self.renamed(id, &node.name))?;
            let places = places.into_iter().map(|place| (place, Affine2::IDENTITY)).collect();
            added.push((node.parent, node.name.clone(), alone, places));
        }
        self.add_all(added)
    }

    /// Adds entities, each once for each of its places in the world, below a parent and under a free name.
    fn add_all(&mut self, added: Vec<(Option<usize>, String, Self, Vec<(Affine3A, Affine2)>)>) -> Result<Vec<usize>, String> {
        let mut below: Vec<(Option<usize>, Vec<String>, Vec<String>)> = Vec::new();
        for (parent, name, alone, places) in added {
            let at = below.iter().position(|(other, ..)| *other == parent).unwrap_or_else(|| {
                below.push((parent, vec![], vec![]));
                below.len() - 1
            });
            let siblings = self.entities.iter().filter(|node| node.parent == parent).map(|node| &*node.name);
            let mut taken: HashSet<String> = siblings.chain(below[at].1.iter().map(String::as_str)).map(str::to_owned).collect();
            let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
            let mut number = 2;
            for (solid, flat) in places {
                let mut free = name.clone();
                while !taken.insert(free.clone()) {
                    free = format!("{stem}{number}");
                    number += 1;
                }
                let mut one = alone.clone();
                self.stands_below(&mut one, parent, solid, flat)?;
                below[at].2.push(one.renamed(0, &free));
                below[at].1.push(free);
            }
        }
        // An insertion moves what stands behind it, so each is found by its names afterwards.
        let paths = below.iter().flat_map(|(parent, names, _)| {
            let above = parent.map_or(vec![], |parent| pipeline::path(self, parent));
            names.iter().map(move |name| [&*above, std::slice::from_ref(name)].concat())
        });
        let paths: Vec<Vec<String>> = paths.collect();
        let mut edits = Vec::new();
        for (parent, _, texts) in &below {
            edits.extend(match parent {
                Some(parent) => self.append(&self.entities[*parent].block, texts),
                None => self.insertion(None, &texts.join("\n\n")),
            });
        }
        self.patch(edits, false)?;
        let found: Option<Vec<usize>> = paths.iter().map(|path| self.at_path(path)).collect();
        found.ok_or_else(|| "Copies not found".into())
    }

    /// The text of a prefab made of an entity, which stands in the middle of its own file.
    pub fn as_prefab(&self, index: usize, path: std::path::PathBuf) -> Result<String, String> {
        let mut prefab = Self::parse(path, self.prefab_source(index))?;
        for name in ["position", "locked"] {
            prefab.reset_field(0, None, name)?;
        }
        Ok(prefab.source)
    }

    /// Makes an entity a copy of a prefab that has all of it. What is its own is where it stands. It is a step of undo.
    pub fn link(&mut self, index: usize, prefab: &str) -> Result<(), String> {
        let node = &self.entities[index];
        let own = node.fields.iter().filter(|field| is_place(&field.name) && field.name != "name");
        let entries: Vec<_> = own.map(|field| format!("{}: {}", field.name, &self.source[field.value.clone()])).collect();
        let text = super::block_text(&entity_head(&node.name, Some(prefab)), &entries);
        let text = indented(&text, self.indentation(node.range.start));
        self.patch(vec![(node.range.clone(), text)], true)
    }

    /// Takes components out, and an entity as a whole that has nothing else. One step of undo.
    pub fn take_components(&mut self, gone: &[(usize, usize)]) -> Result<(), String> {
        let mut places: Vec<Range<usize>> = Vec::new();
        let mut ids: Vec<usize> = gone.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let node = &self.entities[id];
            let its: Vec<usize> = gone.iter().filter(|(of, _)| *of == id).map(|(_, at)| *at).collect();
            let has_more = its.len() < node.components.len() || node.base.is_some() || self.children_of(id).next().is_some();
            if has_more || self.root_of_prefab() == Some(id) {
                places.extend(self.removals(&node.block, its.iter().map(|at| node.components[*at].range.clone()).collect()));
            } else {
                places.push(self.removal(&node.range));
            }
        }
        self.take_out(joined(places))
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    const YARD: &str = "scene 3d\n\nentity Yard {\n    position: (10, 0, 0),\n    rotation: (0, 90, 0),\n\n    entity Post {\n        position: (1, 0, 0),\n        PrototypeBlock3D block { size: (1, 2, 1) },\n    },\n}\n\n\
        entity Lamp {\n    position: (0, 3, 0), // over the door\n    OmniLight3D light {},\n}\n";

    fn doc(source: &str) -> Document {
        Document::parse("Test.scene.hor".into(), source.into()).unwrap()
    }

    fn at(document: &Document, id: usize) -> Vec3 {
        document.world3(id).translation.into()
    }

    #[test]
    fn what_is_copied_is_a_text_and_stands_at_the_same_place_elsewhere() {
        let yard = doc(YARD);
        let text = yard.copied_text(&[1, 2]).unwrap();
        assert!(text.starts_with("entity Post {\n    position: (10, 0, -1),\n") && text.contains("// over the door"), "{text}");
        assert!(Document::are_entities(&text) && !Document::are_entities("let entity = 3;") && !Document::are_entities(""));

        let mut other = doc("scene 3d\n");
        let new = other.paste(&text, None).unwrap();
        assert_eq!(new.iter().map(|id| &*other.entities[*id].name).collect::<Vec<_>>(), ["Post", "Lamp"]);
        assert!(at(&other, new[0]).distance(at(&yard, 1)) < 1e-3 && at(&other, new[1]) == Vec3::Y * 3.0, "{}", other.source);

        // Below something that is turned it stands there as well, and nothing is called like anything else.
        let mut yard = doc(YARD);
        let new = yard.paste(&text.replace('\n', "\r\n"), Some(0)).unwrap();
        assert_eq!(new.iter().map(|id| &*yard.entities[*id].name).collect::<Vec<_>>(), ["Post2", "Lamp"]);
        assert!(at(&yard, new[0]).distance(at(&yard, 1)) < 1e-3 && at(&yard, new[1]).distance(Vec3::Y * 3.0) < 1e-3, "{}", yard.source);
        // A whole file can be pasted, and a mistake or something for the other kind of scene is said.
        assert_eq!(yard.paste(YARD, None).unwrap().len(), 2);
        for (text, says) in [("", "no entities"), ("entity A {", "Can't paste the entities"), ("scene 2d\nentity A {}", "2D entities"), ("entity A { Sprite2D s {} }", "2D entities")] {
            let before = yard.source.clone();
            assert!(yard.paste(text, None).unwrap_err().contains(says), "{text}");
            assert_eq!(yard.source, before);
        }
    }

    #[test]
    fn in_2d_it_keeps_its_place_too() {
        let mut scene = doc("scene 2d\nentity Yard {\n    position: (10, 0),\n    entity Post {\n        position: (1, 2),\n        rotation: 30deg,\n    },\n}\n");
        let text = scene.copied_text(&[1]).unwrap();
        assert_eq!(text, "entity Post {\n    position: (11, 2),\n    rotation: 30deg,\n}\n");
        let new = scene.paste(&text, Some(0)).unwrap();
        assert!(scene.world(new[0]).translation.distance(Vec2::new(11.0, 2.0)) < 1e-3, "{}", scene.source);
    }

    #[test]
    fn many_copies_have_names_and_places_of_their_own() {
        let mut yard = doc(YARD);
        let by: Vec<_> = (1..4).map(|n| Affine3A::from_translation(Vec3::X * n as f32)).collect();
        let new = yard.copy_by(&[1, 2], &by).unwrap();
        let names: Vec<_> = new.iter().map(|id| &*yard.entities[*id].name).collect();
        assert_eq!(names, ["Post2", "Post3", "Post4", "Lamp2", "Lamp3", "Lamp4"]);
        assert!(at(&yard, new[1]).distance(Vec3::new(12.0, 0.0, -1.0)) < 1e-3, "{}", yard.source);
        assert_eq!(yard.entities[new[1]].parent, Some(0));
        assert!(at(&yard, new[5]).distance(Vec3::new(3.0, 3.0, 0.0)) < 1e-3);
        // Half of it below a prefab's root, which itself is only there once.
        let mut prefab = doc("prefab 3d\nentity Post {\n    entity Lid {},\n}\n");
        assert_eq!(prefab.copy_by(&[1], &by).unwrap().len(), 3);
        assert!(prefab.copy_by(&[0], &by).unwrap_err().contains("exactly one root"));
    }

    #[test]
    fn a_linked_entity_has_only_its_place() {
        let mut yard = doc(YARD);
        let prefab = yard.as_prefab(0, "prefabs/yard.prefab.hor".into()).unwrap();
        assert!(prefab.starts_with("prefab 3d\nentity Yard {\n    rotation: (0, 90, 0),") && prefab.contains("Post") && !prefab.contains("(10, 0, 0)"), "{prefab}");
        yard.link(0, "prefabs/yard.prefab.hor").unwrap();
        assert!(yard.source.starts_with("scene 3d\n\nentity Yard: prefabs.yard {\n    position: (10, 0, 0),\n}\n\nentity Lamp"), "{}", yard.source);
        yard.undo();
        assert_eq!(yard.source, YARD);
        yard.link(1, "prefabs/post.prefab.hor").unwrap();
        assert!(yard.source.contains("\n    entity Post: prefabs.post {\n        position: (1, 0, 0),\n    },\n}\n"), "{}", yard.source);
    }

    #[test]
    fn an_entity_goes_with_its_last_component() {
        let source = "scene 3d\n\nentity Sun {\n    DirectionalLight3D light {},\n}\n\nentity Sky {\n    DirectionalLight3D light {},\n    AudioSource3D birds {},\n}\n";
        let mut scene = doc(source);
        scene.take_components(&[(0, 0), (1, 0)]).unwrap();
        assert!(!scene.source.contains("Sun") && !scene.source.contains("Directional") && scene.source.contains("AudioSource3D birds"), "{}", scene.source);
        scene.undo();
        assert_eq!(scene.source, source);
    }
}
