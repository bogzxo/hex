//! What an agent reads of a scene or a prefab, and changes in it, by the names that stand there.
//!
//! It works on a text and not on the workspace, so the same goes for the scene on show, for one that is open behind it, and
//! for one that is only a file. Who calls it gives the new text to the right one of them.

mod assets;
mod differs;
pub(super) mod edit;
mod flat;
mod land;
mod live;
mod measure;
mod values;
mod world;

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::{Affine3A, Vec2, Vec3};
use horizon_agent::answer::{Lines, short};

use super::assets_dock::Category;
use super::document::{Component, Document, Entity, Place3, Script, field_value, script_components, script_enums, triple, tuple};
use super::{pipeline, prefabs, tags};

pub(crate) use assets::{Do as Assets, Wanted, find as find_assets, import as import_asset, show as show_asset};
pub(crate) use edit::Step;
pub(crate) use land::{Lent, Shaping, shape};
pub(crate) use measure::{Ask, Measuring};
pub(crate) use world::{Spot, Stand, Whole, Wish};

/// Of things beside each other that are the same but for their names, so many are shown one by one.
const SAME: usize = 3;
/// The longest value of a field that a list of fields shows.
const LONGEST: usize = 240;

/// A scene or a prefab.
pub(crate) struct Scene {
    document: Document,
    /// The folder of the project, which its references start from.
    root: PathBuf,
    /// What the scripts of the project declare, once somebody asks for it.
    project: OnceCell<Declared>,
    shapes: BTreeMap<String, (super::block_mesh::ShapeFile, horizon::build3d::PolygonMesh)>,
}

/// What the scripts of a project declare.
struct Declared {
    texts: Vec<String>,
    /// Components and behaviours.
    scripts: Vec<Script>,
    enums: BTreeMap<String, Vec<String>>,
}

/// A component that a prefab gives its copies.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Given {
    kind: String,
    name: String,
}

/// The last word of a kind, `Door` for `scripts.Door`.
fn last_word(kind: &str) -> &str {
    kind.rsplit('.').next().unwrap_or(kind)
}

/// Those of `known` that are nearly `wanted`, the nearest first.
fn near<'a>(wanted: &str, known: impl IntoIterator<Item = &'a str>, most: usize) -> Vec<&'a str> {
    let wanted = wanted.to_lowercase();
    let mut found: Vec<(usize, &str)> = Vec::new();
    for name in known {
        let lower = name.to_lowercase();
        let apart = if lower.contains(&wanted) || wanted.contains(&lower) { 0 } else { horizon_agent::docs::apart(&lower, &wanted) };
        if apart <= wanted.chars().count().max(6) / 3 && !found.iter().any(|(_, other)| *other == name) {
            found.push((apart, name));
        }
    }
    found.sort_by_key(|(apart, name)| (*apart, name.len()));
    found.truncate(most);
    found.into_iter().map(|(_, name)| name).collect()
}

impl Scene {
    /// Reads a text. `workspace` is the folder that is open, in which the project is.
    pub(crate) fn read(workspace: &Path, path: &Path, text: &str) -> Result<Self, String> {
        let document = Document::parse(path.to_path_buf(), text.to_owned())?;
        let root = prefabs::base_dir(Some(workspace), path).unwrap_or_else(|| workspace.to_path_buf());
        Ok(Self { document, root, project: OnceCell::new(), shapes: BTreeMap::new() })
    }

    pub(crate) fn text(&self) -> &str {
        &self.document.source
    }

    pub(crate) fn is_3d(&self) -> bool {
        self.document.is_3d()
    }

    /// The path of each entity, `Lamps/StreetLamp#1` for the second of that name.
    fn paths(&self) -> Vec<String> {
        pipeline::numbered_paths(&self.document).into_iter().map(|path| path.join("/")).collect()
    }

    fn path_of(&self, id: usize) -> String {
        self.paths().swap_remove(id)
    }

    /// The entity that a path or, if there is only one of it, a name means.
    fn at(&self, name: &str) -> Result<usize, String> {
        let (paths, name) = (self.paths(), name.trim().trim_matches('/'));
        if let Some(found) = paths.iter().position(|path| path == name) {
            return Ok(found);
        }
        let ends = |path: &String| path.strip_suffix(name).is_some_and(|before| before.ends_with('/'));
        let found: Vec<usize> = (0..paths.len()).filter(|id| ends(&paths[*id])).collect();
        match found.as_slice() {
            [one] => Ok(*one),
            [] => {
                let last = name.rsplit('/').next().unwrap_or(name);
                let near = near(last, self.document.entities.iter().map(|node| &*node.name), 6);
                let there = if near.is_empty() { String::new() } else { format!(" Near it: {}.", near.join(", ")) };
                Err(format!("There is no entity {name} in {}.{there}", self.name()))
            }
            several => {
                let names: Vec<&str> = several.iter().take(8).map(|id| &*paths[*id]).collect();
                Err(format!("{name} is there {} times. Give the whole path, such as {}.", several.len(), names.join(", ")))
            }
        }
    }

    fn name(&self) -> String {
        self.document.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The line where an entity begins, counted from 1.
    pub(crate) fn line_of(&self, name: &str) -> Result<usize, String> {
        Ok(self.document.line_of(self.at(name)?) + 1)
    }

    /// Where an entity is in the world, as text.
    pub(crate) fn position(&self, name: &str) -> Result<String, String> {
        let at = self.world_of(self.at(name)?);
        Ok(if self.is_3d() { triple(at) } else { tuple(at.truncate()) })
    }

    fn children(&self, of: Option<usize>) -> Vec<usize> {
        (0..self.document.entities.len()).filter(|id| self.document.entities[*id].parent == of).collect()
    }

    /// Where it is in its parent, how it is turned and how large, as far as that says something.
    fn place(&self, id: usize) -> String {
        let (node, source) = (&self.document.entities[id], &self.document.source);
        if self.is_3d() {
            let place = node.place(source);
            let turned = if place.rotation == Vec3::ZERO { String::new() } else { format!(" turned {}", triple(place.rotation)) };
            let sized = if place.scale == Vec3::ONE { String::new() } else { format!(" scale {}", triple(place.scale)) };
            return format!("{}{turned}{sized}", triple(place.position));
        }
        let place = node.transform(source);
        let turned = if place.rotation == 0.0 { String::new() } else { format!(" turned {}deg", place.rotation) };
        let sized = if place.scale == Vec2::ONE { String::new() } else { format!(" scale {}", tuple(place.scale)) };
        format!("{}{turned}{sized}", tuple(place.position))
    }

    /// An entity in one line, without where it is in the tree.
    fn line(&self, id: usize, label: &str) -> String {
        let (node, source) = (&self.document.entities[id], &self.document.source);
        let mut out = label.to_owned();
        if let Some(base) = &node.base {
            out.push_str(&format!(": {}", base.trim_matches('"')));
        }
        let kinds: Vec<&str> = node.components.iter().map(|component| last_word(&component.kind)).collect();
        if !kinds.is_empty() {
            out.push_str(&format!(" [{}]", kinds.join(", ")));
        }
        out.push_str(&format!(" {}", self.place(id)));
        let tags: Vec<&str> = tags::of(node, source).collect();
        if !tags.is_empty() {
            out.push_str(&format!(" tags {}", tags.join(", ")));
        }
        if !node.visible(source) {
            out.push_str(" hidden");
        }
        out
    }

    /// Everything that is in it, down to `depth`, as far as `limit` lines reach.
    pub(crate) fn tree(&self, entity: Option<&str>, depth: usize, limit: usize) -> Result<String, String> {
        let top = entity.map(|name| self.at(name)).transpose()?;
        let mut lines = Lines::new(limit.clamp(1, 1_000));
        let kind = if self.document.format.prefab() { "prefab" } else { "scene" };
        let count = self.document.entities.len();
        let of = entity.map(|name| format!(", in {name}")).unwrap_or_default();
        lines.note(&format!("{} is a {kind} in {}D with {count} entities{of}:", self.name(), if self.is_3d() { 3 } else { 2 }));
        self.branch(top, depth.max(1), 0, &mut lines);
        Ok(lines.finish("Give entity for one of them, find for a name, or a larger limit."))
    }

    fn branch(&self, of: Option<usize>, depth: usize, deep: usize, lines: &mut Lines) {
        let nodes = &self.document.entities;
        let children = self.children(of);
        let look = |id: usize| {
            let node = &nodes[id];
            let kinds: Vec<&str> = node.components.iter().map(|component| &*component.kind).collect();
            (node.base.as_deref(), kinds, self.children(Some(id)).len())
        };
        let mut seen = std::collections::HashMap::new();
        let mut at = 0;
        while at < children.len() {
            let same = children[at..].iter().take_while(|id| look(**id) == look(children[at])).count();
            // One more than are shown is no reason for a line that says so.
            let shown = if same > SAME + 1 { SAME } else { same };
            let labels: Vec<String> = children[at..at + same]
                .iter()
                .map(|id| {
                    let nth: &mut usize = seen.entry(&nodes[*id].name).or_default();
                    *nth += 1;
                    if *nth == 1 { nodes[*id].name.clone() } else { format!("{}#{}", nodes[*id].name, *nth - 1) }
                })
                .collect();
            let before = "  ".repeat(deep + 1);
            for (id, label) in children[at..at + shown].iter().zip(&labels) {
                let inside = look(*id).2;
                let more = if inside > 0 && depth == 1 { format!(" ({inside} inside)") } else { String::new() };
                lines.push(&format!("{before}{}{more}", self.line(*id, label)));
                if depth > 1 {
                    self.branch(Some(*id), depth - 1, deep + 1, lines);
                }
            }
            if shown < same {
                lines.push(&format!("{before}and {} more like these, {} to {}", same - shown, labels[shown], labels[same - 1]));
            }
            at += same;
        }
    }

    /// Everything about one entity: what it writes itself, what its prefab gives it, and what is right below it.
    pub(crate) fn entity(&self, name: &str, depth: usize, limit: usize) -> Result<String, String> {
        let id = self.at(name)?;
        let (node, source) = (&self.document.entities[id], &self.document.source);
        let mut lines = Lines::new(limit.clamp(1, 1_000));
        let path = self.path_of(id);
        lines.note(&format!("{path} at {}:{}", self.name(), self.document.line_of(id) + 1));
        let world = if node.parent.is_none() {
            String::new()
        } else if self.is_3d() {
            format!(", in the world at {}", triple(self.document.world3(id).translation.into()))
        } else {
            format!(", in the world at {}", tuple(self.document.world(id).translation))
        };
        lines.note(&format!("at {}{world}", self.place(id)));
        for field in node.fields.iter().filter(|field| !matches!(&*field.name, "position" | "rotation" | "scale")) {
            lines.note(&format!("{}: {}", field.name, short(&source[field.value.clone()].replace('\n', " "), LONGEST)));
        }
        for component in &node.components {
            lines.note(&self.component(component));
        }
        if let Some(base) = &node.base {
            match self.given(base) {
                Ok(given) => {
                    let own = |it: &&Given| !node.components.iter().any(|component| component.name == it.name);
                    let names: Vec<String> = given.iter().filter(own).map(|it| format!("{} {}", it.kind, it.name)).collect();
                    let names = if names.is_empty() { "no component".to_owned() } else { names.join(", ") };
                    lines.note(&format!("Its prefab {} gives it {names}. scene_read with scene has its fields.", base.trim_matches('"')));
                }
                Err(why) => lines.note(&format!("Its prefab can't be read: {why}")),
            }
        }
        if !self.children(Some(id)).is_empty() {
            lines.note("Inside:");
            self.branch(Some(id), depth.max(1), 0, &mut lines);
        }
        Ok(lines.finish("Give entity for one of them, or a larger limit."))
    }

    fn component(&self, component: &Component) -> String {
        let source = &self.document.source;
        let value = |range: std::ops::Range<usize>| short(&source[range].replace('\n', " "), LONGEST);
        let fields: Vec<String> = component.fields.iter().map(|field| format!("{}: {}", field.name, value(field.value.clone()))).collect();
        format!("{} {} {{ {} }}", component.kind, component.name, fields.join(", "))
    }

    /// The entities with these words in their name, a tag, a component or their prefab.
    pub(crate) fn find(&self, words: &str, limit: usize) -> String {
        let (paths, source) = (self.paths(), &self.document.source);
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let has = |node: &Entity| {
            let tags = tags::of(node, source).map(str::to_lowercase);
            let kinds = node.components.iter().map(|component| component.kind.to_lowercase());
            let all: Vec<String> = tags.chain(kinds).chain(node.base.iter().map(|base| base.to_lowercase())).chain([node.name.to_lowercase()]).collect();
            words.iter().all(|word| all.iter().any(|one| one.contains(word)))
        };
        let mut lines = Lines::new(limit.clamp(1, 1_000));
        let found: Vec<usize> = (0..paths.len()).filter(|id| has(&self.document.entities[*id])).collect();
        if found.is_empty() {
            return format!("Nothing in {} has that in its name, tags, components or prefab.", self.name());
        }
        lines.note(&format!("{} of {} entities in {}:", found.len(), paths.len(), self.name()));
        for id in found {
            lines.push(&format!("  {}", self.line(id, &paths[id])));
        }
        lines.finish("Use more words or a larger limit.")
    }

    /// The components of the root of a prefab, those of the prefabs it is made from first.
    fn given(&self, base: &str) -> Result<Vec<Given>, String> {
        let (mut chain, mut next) = (Vec::new(), Some(base.to_owned()));
        while let Some(base) = next {
            if chain.len() > prefabs::MAX_PREFAB_DEPTH {
                return Err(format!("The prefab {base} is made of itself"));
            }
            let prefab = Document::load_alone(&prefabs::locate(&self.root, &base)?)?;
            let root = prefab.entities.first().ok_or_else(|| format!("The prefab {base} is empty"))?;
            next = root.base.clone();
            chain.push(prefab);
        }
        let mut given: Vec<Given> = Vec::new();
        for prefab in chain.iter().rev() {
            let root = &prefab.entities[0];
            let removed: Vec<&str> = root.removed_names().collect();
            given.retain(|it| !removed.contains(&&*it.name));
            for component in &root.components {
                if !given.iter().any(|it| it.name == component.name) {
                    given.push(Given { kind: component.kind.clone(), name: component.name.clone() });
                }
            }
        }
        Ok(given)
    }

    /// What the scripts of the project declare.
    fn project(&self) -> &Declared {
        self.project.get_or_init(|| {
            let is_script = |path: &PathBuf| Category::path(path) == Some(Category::Scripts);
            let files = horizon_agent::files::below(&self.root).into_iter().filter(is_script);
            let texts: Vec<String> = files.filter_map(|path| std::fs::read_to_string(path).ok()).collect();
            let scripts = texts.iter().flat_map(|text| script_components(text)).collect();
            let enums = texts.iter().flat_map(|text| script_enums(text)).collect();
            Declared { texts, scripts, enums }
        })
    }

    /// The world place of what is above an entity.
    fn above(&self, id: usize) -> Affine3A {
        self.document.entities[id].parent.map_or(Affine3A::IDENTITY, |parent| self.document.world3(parent))
    }

    /// Where an entity is in the world.
    fn world_of(&self, id: usize) -> Vec3 {
        if self.is_3d() { self.document.world3(id).translation.into() } else { self.document.world(id).translation.extend(0.0) }
    }

    /// Where an entity stands in its parent.
    fn place_of(&self, id: usize) -> Place3 {
        self.document.entities[id].place(&self.document.source)
    }
}

/// The scenes and prefabs of a project, those that are played first.
pub(crate) fn scenes(root: &Path) -> Vec<PathBuf> {
    let is_scene = |path: &PathBuf| path.to_string_lossy().ends_with(".scene.hor");
    let mut all: Vec<PathBuf> = horizon_agent::files::below(root).into_iter().filter(is_scene).collect();
    let entry = super::publish::entry_scene(root).map(|entry| root.join(entry));
    all.sort_by_key(|path| (Some(path) != entry.as_ref(), path.clone()));
    all
}

/// Whether a path that was asked for stays inside of the project. A drive such as `C:` is a plain name outside of Windows, and is
/// refused there too, so that a call means the same everywhere.
fn stays_inside(name: &str) -> bool {
    !name.contains(':') && Path::new(name).components().all(|part| matches!(part, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const YARD: &str = "scene 3d\n\nentity Ground {\n    position: (0, 0, 0),\n    PrototypeBlock3D block {\n        size: (40, 1, 40),\n    },\n}\n\nentity Lamps {\n    position: (10, 0, 0),\n    entity Lamp: prefabs.lamp {\n        position: (1, 0, 3),\n        tags: [street, night],\n    },\n    entity Lamp: prefabs.lamp {\n        position: (2, 0, 3),\n    },\n    entity Lamp: prefabs.lamp {\n        position: (3, 0, 3),\n    },\n    entity Lamp: prefabs.lamp {\n        position: (4, 0, 3),\n    },\n    entity Lamp: prefabs.lamp {\n        position: (5, 0, 3),\n    },\n}\n";
    const LAMP: &str = "prefab 3d\nentity Lamp {\n    Mesh3D mesh {\n        asset: \"models/lamp.glb\",\n    },\n    OmniLight3D bulb {\n        intensity: 300,\n    },\n}\n";

    /// A project with a scene and a prefab in a folder that goes when it is dropped.
    pub(super) fn project(scene: &str) -> (tempfile::TempDir, Scene) {
        let folder = tempfile::tempdir().expect("a folder");
        let root = horizon_agent::place::real(folder.path()).expect("it is there");
        for (file, text) in [("project.hor", "project {}\n"), ("prefabs/lamp.prefab.hor", LAMP), ("scripts/Doors.hor", "component Door {\n    speed: float = 2,\n    side: text = \"left\",\n}\n")] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
            std::fs::write(path, text).expect("written");
        }
        let scene = Scene::read(&root, &root.join("Yard.scene.hor"), scene).expect("a scene");
        (folder, scene)
    }

    #[test]
    fn a_tree_says_much_in_few_lines() {
        let (_folder, scene) = project(YARD);
        let tree = scene.tree(None, 2, 80).expect("a tree");
        assert_eq!(
            tree,
            "Yard.scene.hor is a scene in 3D with 7 entities:\n  Ground [PrototypeBlock3D] (0, 0, 0)\n  Lamps (10, 0, 0)\n    \
             Lamp: prefabs.lamp (1, 0, 3) tags street, night\n    Lamp#1: prefabs.lamp (2, 0, 3)\n    Lamp#2: prefabs.lamp (3, 0, 3)\n    \
             and 2 more like these, Lamp#3 to Lamp#4"
        );
        assert!(scene.tree(None, 1, 80).expect("a tree").contains("Lamps (10, 0, 0) (5 inside)"));
        assert!(scene.tree(None, 2, 1).expect("a tree").contains("... 5 more."));
    }

    #[test]
    fn an_entity_is_found_by_its_path_or_its_only_name() {
        let (_folder, scene) = project(YARD);
        assert_eq!(scene.line_of("Ground"), Ok(3));
        assert_eq!(scene.line_of("Lamps/Lamp#1"), Ok(16));
        assert_eq!(scene.line_of("Lamp"), Ok(12), "the first has the name without a number");
        assert!(scene.line_of("Grond").expect_err("a slip").contains("Near it: Ground."));
        assert!(scene.find("night", 10).contains("Lamps/Lamp: prefabs.lamp"));
        assert!(scene.find("prefabs.lamp", 10).starts_with("5 of 7"));
    }

    #[test]
    fn one_entity_says_what_it_has_and_what_its_prefab_gives() {
        let (_folder, scene) = project(YARD);
        let lamp = scene.entity("Lamps/Lamp#1", 1, 40).expect("a lamp");
        assert!(lamp.starts_with("Lamps/Lamp#1 at Yard.scene.hor:16\nat (2, 0, 3), in the world at (12, 0, 3)"), "{lamp}");
        assert!(lamp.contains("gives it Mesh3D mesh, OmniLight3D bulb."), "{lamp}");
        let ground = scene.entity("Ground", 1, 40).expect("the ground");
        assert!(ground.contains("PrototypeBlock3D block { size: (40, 1, 40) }"), "{ground}");
    }
}
