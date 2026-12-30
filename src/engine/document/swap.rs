//! Another prefab or model in the place of what is chosen. Where it stands, its name, its tags and the children that are its own
//! stay. A copy of a prefab also keeps what it says of the parts that the new prefab has as well.

use std::ops::Range;
use std::rc::Rc;

use glam::Vec3;
use serde::Deserialize;

use super::{
    Block, Document, Parts, base_label, block_text, entity_head, field_value, joined, quoted,
    triple,
};
use crate::engine::{pipeline, prefabs, schema3d};

/// What takes the place of an entity, by its path in the project.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) enum With<'a> {
    Prefab(&'a str),
    Model(&'a str),
    Art(Art<'a>),
    RestoreBlocks,
}

pub(in crate::engine) type Bounds = [Vec3; 2];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::engine) enum Fit {
    #[default]
    None,
    Uniform,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Art<'a> {
    pub file: &'a str,
    pub prefab: bool,
    pub fit: Fit,
    pub bounds: Option<Bounds>,
    pub targets: &'a [Option<Bounds>],
}

/// What came of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::engine) struct Swapped {
    /// Where the entities are now, in the order in which they were given.
    pub entities: Vec<usize>,
    /// What didn't fit, by the name of the entity: `Lamp2.bulb`.
    pub lost: Vec<String>,
}

const MESH: &str = "Mesh3D";

/// What belongs to a model and not to the entity that has it. The pieces of something that breaks are those of its model.
const OF_A_MODEL: &[&str] = &[
    "PrototypeBlock3D",
    "BlockMesh3D",
    "FloorPlan3D",
    "Material3D",
    "Breakable3D",
];
const BLOCKS: &[&str] = &["BlockMesh3D", "FloorPlan3D", "PrototypeBlock3D"];
const ART_CHILD: &str = "Art for ";

impl Parts {
    /// The kind of the component that `key` of a copy says something of, as in `light.range` or `Arm.light.range`. Of a child
    /// itself, as in `Arm.position`, it is empty.
    fn reached(&self, key: &str) -> Option<&str> {
        let (first, rest) = key.split_once('.')?;
        if let Some((kind, _)) = self
            .components
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(first))
        {
            return Some(kind);
        }
        let (_, child) = self
            .children
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(first))?;
        if rest.contains('.') {
            child.reached(rest)
        } else {
            Some("")
        }
    }

    fn child(&self, name: &str) -> Option<&Self> {
        self.children
            .iter()
            .find(|(own, _)| own == name)
            .map(|(_, parts)| parts)
    }
}

/// The changes of one entity.
#[derive(Default)]
struct Swap {
    edits: Vec<(Range<usize>, String)>,
    lost: Vec<String>,
}

impl Document {
    /// Puts a prefab or a model in the place of each of `chosen`. It is one step of undo, or nothing if one of them can't be
    /// replaced.
    pub fn swap_all(&mut self, chosen: &[usize], with: With<'_>) -> Result<Swapped, String> {
        if chosen.is_empty() {
            return Err("Can't replace, nothing is selected".into());
        }
        let paths = chosen
            .iter()
            .map(|id| self.only_path(*id))
            .collect::<Result<Vec<_>, _>>()?;
        if matches!(with, With::Art(_) | With::RestoreBlocks) {
            if !self.solid {
                return Err("Replace with Art is available for 3D blocks.".into());
            }
            if let With::Art(art) = with {
                if art.fit != Fit::None
                    && (art.bounds.is_none()
                        || art.targets.len() != paths.len()
                        || art.targets.iter().any(Option::is_none))
                {
                    return Err("The art and each block need bounds to fit by size.".into());
                }
                if art.prefab {
                    self.parts_of(art.file, true)?;
                }
            }
            self.as_one_edit(|document| {
                for (index, path) in paths.iter().enumerate() {
                    let id = document
                        .at_path(path)
                        .ok_or("Entity to replace not found")?;
                    match with {
                        With::Art(art) => {
                            document.put_art(id, art, art.targets.get(index).copied().flatten())?
                        }
                        With::RestoreBlocks => document.restore_block(id)?,
                        _ => unreachable!(),
                    }
                }
                Ok(())
            })?;
            return Ok(Swapped {
                entities: paths.iter().filter_map(|path| self.at_path(path)).collect(),
                lost: vec![],
            });
        }
        let new = match with {
            With::Prefab(prefab) => self.parts_of(prefab, true)?,
            With::Model(_) if !self.solid => return Err("Can't use a model in a 2D scene".into()),
            With::Model(_) => Parts::default(),
            With::Art(_) | With::RestoreBlocks => unreachable!(),
        };
        // What stands in another one of them first, as that one can lose it. Those of the same depth don't touch each other.
        let mut depths: Vec<usize> = paths.iter().map(Vec::len).collect();
        depths.sort_unstable();
        depths.dedup();
        let mut lost = Vec::new();
        self.as_one_edit(|document| {
            for depth in depths.into_iter().rev() {
                let level: Vec<_> = paths.iter().filter(|path| path.len() == depth).collect();
                let mut edits = Vec::new();
                for path in &level {
                    let index = document
                        .at_path(path)
                        .ok_or("Entity to replace not found")?;
                    let swap = document.swap(index, with, &new)?;
                    edits.extend(swap.edits);
                    lost.extend(swap.lost);
                }
                document.patch(edits, false)?;
                if let With::Model(model) = with {
                    let mut edits = Vec::new();
                    for path in &level {
                        let index = document
                            .at_path(path)
                            .ok_or("Entity to replace not found")?;
                        edits.extend(document.give_model(index, model));
                    }
                    document.patch(edits, false)?;
                }
            }
            Ok(())
        })?;
        Ok(Swapped {
            entities: paths.iter().filter_map(|path| self.at_path(path)).collect(),
            lost,
        })
    }

    fn put_art(&mut self, id: usize, art: Art<'_>, target: Option<Bounds>) -> Result<(), String> {
        if self.is_part_of_a_copy(id) {
            return Err("Replace the block in the prefab that owns it.".into());
        }
        let node = self.entities.get(id).ok_or("The block was removed.")?;
        let block = BLOCKS
            .iter()
            .find_map(|kind| {
                node.components.iter().position(|part| {
                    part.kind == *kind
                        && field_value(&part.fields, &self.source, &["enabled"]) != Some("false")
                })
            })
            .ok_or("Select a block that can be replaced with art.")?;
        let name = format!("{ART_CHILD}{}", node.components[block].name);
        if self
            .children_of(id)
            .any(|child| self.entities[child].name == name)
        {
            return Err("This block already has a replacement child with that name.".into());
        }
        let pose = match target.zip(art.bounds) {
            Some((target, bounds)) => placement(target, bounds, art.fit)?,
            None => super::Place3::default(),
        };
        self.preview_field(id, Some(block), "enabled", "false".into())?;
        let mut fields = vec![
            format!("position: {}", triple(pose.position)),
            format!("scale: {}", triple(pose.scale)),
        ];
        let reference = art.prefab.then_some(art.file);
        if reference.is_none() {
            fields.push(block_text(
                "Mesh3D mesh",
                &[format!("asset: {}", quoted(art.file))],
            ));
        }
        let child = block_text(&entity_head(&name, reference), &fields);
        self.patch(self.insertion(Some(id), &child), false)
    }

    fn restore_block(&mut self, id: usize) -> Result<(), String> {
        let (block, art) = self
            .art_replacement(id)
            .ok_or("The block has no replacement to restore.")?;
        let gone = self.removals(
            &self.entities[id].block,
            vec![self.entities[art].range.clone()],
        );
        let mut edits = joined(gone)
            .into_iter()
            .map(|range| (range, String::new()))
            .collect::<Vec<_>>();
        edits.extend(self.field_edits(
            self.fields_of(id, Some(block)),
            [("enabled", "true".into())],
        ));
        self.patch(edits, false)
    }

    pub fn art_replacement(&self, id: usize) -> Option<(usize, usize)> {
        let node = self.entities.get(id)?;
        node.components
            .iter()
            .enumerate()
            .find_map(|(index, part)| {
                if !BLOCKS.contains(&part.kind.as_str())
                    || field_value(&part.fields, &self.source, &["enabled"]) != Some("false")
                {
                    return None;
                }
                let name = format!("{ART_CHILD}{}", part.name);
                self.children_of(id)
                    .find(|&child| {
                        let entity = &self.entities[child];
                        entity.name == name
                            && (entity.base.is_some() || entity.component(MESH).is_some())
                    })
                    .map(|child| (index, child))
            })
    }

    /// What a prefab gives. As a `new` one it must fit this document and can't lead back to it.
    fn parts_of(&self, prefab: &str, new: bool) -> Result<Parts, String> {
        let root = self
            .root
            .clone()
            .or_else(|| prefabs::base_dir(None, &self.path))
            .ok_or("Can't use a prefab outside a project")?;
        let own = self.path.canonicalize().ok();
        let mut is_first = new;
        Parts::of(prefab, &mut |name| {
            let path = prefabs::locate(&root, name)?;
            if new && own.is_some() && path.canonicalize().ok() == own {
                return Err(format!("Can't use {prefab} here, it contains this prefab"));
            }
            let found = Self::load_alone(&path)?;
            if std::mem::take(&mut is_first) && found.solid != self.solid {
                let (its, own) = if found.solid {
                    ("3D", "2D")
                } else {
                    ("2D", "3D")
                };
                return Err(format!(
                    "Can't use the {its} prefab {prefab} in a {own} document"
                ));
            }
            Ok(Rc::new(found))
        })
    }

    fn swap(&self, index: usize, with: With<'_>, new: &Parts) -> Result<Swap, String> {
        let node = &self.entities[index];
        if matches!(with, With::Model(_)) && self.is_part_of_a_copy(index) {
            return Err(format!(
                "Can't replace {}, it belongs to the prefab of {}. Replace it in the prefab.",
                node.name,
                self.entities[node.parent.unwrap_or(index)].name
            ));
        }
        // One whose file is gone is replaced for that very reason. Then nothing is known of what it changes.
        let old = node
            .base
            .as_deref()
            .and_then(|base| self.parts_of(base, false).ok());
        let label = match with {
            With::Prefab(prefab) => format!(": {} ", base_label(prefab)),
            With::Model(_) => " ".to_owned(),
            With::Art(_) | With::RestoreBlocks => unreachable!(),
        };
        let mut swap = Swap {
            edits: vec![(node.name_range.end..node.block.start - 1, label)],
            lost: vec![],
        };
        let mut gone = Vec::new();
        for component in &node.components {
            let is_change = old.as_ref().is_some_and(|old| old.has(component));
            let is_of_engine = schema3d::all_fields(&component.kind).is_some();
            let stays = match with {
                // What was added to a copy stays with it. What an entity was made of gives way to the prefab.
                With::Prefab(_) if node.base.is_some() && !is_change => {
                    !new.gives(&component.name) || new.has(component)
                }
                With::Prefab(_) => node.base.is_some() && new.has(component),
                With::Model(_) => !is_change && !OF_A_MODEL.contains(&&*component.kind),
                With::Art(_) | With::RestoreBlocks => unreachable!(),
            };
            if !stays {
                gone.push(component.range.clone());
                if is_change || !is_of_engine || node.base.is_some() {
                    swap.lost.push(format!("{}.{}", node.name, component.name));
                }
            }
        }
        self.swap_inside(
            index,
            &old.unwrap_or_default(),
            new,
            gone,
            &node.name,
            &mut swap,
        );
        Ok(swap)
    }

    /// Takes out what an entity says of parts that the new prefab doesn't have, there and in the children it changes.
    fn swap_inside(
        &self,
        index: usize,
        old: &Parts,
        new: &Parts,
        mut gone: Vec<Range<usize>>,
        name: &str,
        swap: &mut Swap,
    ) {
        let node = &self.entities[index];
        for field in node.fields.iter().filter(|field| field.name.contains('.')) {
            let (was, is) = (old.reached(&field.name), new.reached(&field.name));
            if is.is_none() || was.is_some() && was != is {
                gone.push(field.start..field.value.end);
                swap.lost.push(format!("{name}.{}", field.name));
            }
        }
        let removals = node.removed.iter().filter(|(_, part)| !new.gives(part));
        gone.extend(removals.map(|(range, _)| range.clone()));
        for child in self.children_of(index) {
            let own = &self.entities[child];
            let path = format!("{name}.{}", own.name);
            match (old.child(&own.name), new.child(&own.name)) {
                // It has a prefab of its own, which stays the same.
                (Some(_), Some(_)) if own.base.is_some() => {}
                (Some(was), Some(is)) => {
                    let mut parts = Vec::new();
                    for component in own.components.iter().filter(|part| {
                        was.has(part) && !is.has(part)
                            || !was.has(part) && is.gives(&part.name) && !is.has(part)
                    }) {
                        parts.push(component.range.clone());
                        swap.lost.push(format!("{path}.{}", component.name));
                    }
                    self.swap_inside(child, was, is, parts, &path, swap);
                }
                (Some(_), None) => {
                    gone.push(own.range.clone());
                    swap.lost.push(path);
                }
                // The new prefab has another one of that name, which this one isn't.
                (None, Some(_)) => {
                    let is_taken = |name: &str| {
                        new.gives(name)
                            || self
                                .children_of(index)
                                .any(|other| self.entities[other].name == name)
                    };
                    let stem = own.name.trim_end_matches(|c: char| c.is_ascii_digit());
                    let free = (2..)
                        .map(|number| format!("{stem}{number}"))
                        .find(|name| !is_taken(name))
                        .unwrap_or_default();
                    swap.edits
                        .push((own.name_range.clone(), super::entity_label(&free)));
                }
                (None, None) => {}
            }
        }
        swap.edits.extend(self.without(&node.block, gone));
    }

    /// Whether a prefab gives this entity to a copy above it, which only says what is different in it.
    fn is_part_of_a_copy(&self, index: usize) -> bool {
        let (mut path, mut at) = (vec![], index);
        while self.entities[at].base.is_none() {
            let Some(parent) = self.entities[at].parent else {
                return false;
            };
            path.push(self.entities[at].name.as_str());
            at = parent;
        }
        let Some(parts) = self.entities[at]
            .base
            .as_deref()
            .and_then(|base| self.parts_of(base, false).ok())
        else {
            return false;
        };
        !path.is_empty()
            && path
                .iter()
                .rev()
                .try_fold(&parts, |parts, name| parts.child(name))
                .is_some()
    }

    fn without(&self, block: &Block, gone: Vec<Range<usize>>) -> Vec<(Range<usize>, String)> {
        if gone.is_empty() {
            return vec![];
        }
        joined(self.removals(block, gone))
            .into_iter()
            .map(|range| (range, String::new()))
            .collect()
    }

    /// Lets an entity show a model, in the mesh it has or in a new one.
    fn give_model(&self, index: usize, model: &str) -> Vec<(Range<usize>, String)> {
        let node = &self.entities[index];
        match node
            .components
            .iter()
            .position(|component| component.kind == MESH)
        {
            Some(mesh) => self.field_edits(
                self.fields_of(index, Some(mesh)),
                [("asset", quoted(model))],
            ),
            None => {
                let name = super::instance_name(MESH, &node.components);
                self.append(
                    &node.block,
                    &[block_text(
                        &format!("{MESH} {name}"),
                        &[format!("asset: {}", quoted(model))],
                    )],
                )
            }
        }
    }
}

fn placement([low, high]: Bounds, [from, to]: Bounds, fit: Fit) -> Result<super::Place3, String> {
    let size = high - low;
    let art = to - from;
    if !size.is_finite() || !art.is_finite() || size.min_element() < 0.0 || art.min_element() < 0.0
    {
        return Err("The art or block bounds are invalid.".into());
    }
    let ratio = |before: f32, after: f32| {
        if before > 0.0001 && after > 0.0001 {
            after / before
        } else {
            1.0
        }
    };
    let size_ratio = Vec3::new(
        ratio(art.x, size.x),
        ratio(art.y, size.y),
        ratio(art.z, size.z),
    );
    let scale =
        match fit {
            Fit::None => Vec3::ONE,
            Fit::Uniform => {
                let mut ratios = art.to_array().into_iter().zip(size.to_array()).filter_map(
                    |(before, after)| (before > 0.0001 && after > 0.0001).then_some(after / before),
                );
                Vec3::splat(
                    ratios
                        .next()
                        .map_or(1.0, |first| ratios.fold(first, f32::min)),
                )
            }
            Fit::Stretch => size_ratio,
        };
    let corner = |low: Vec3, high: Vec3| ((low + high) * 0.5).with_y(low.y);
    Ok(super::Place3 {
        position: corner(low, high) - corner(from, to) * scale,
        scale,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {

    use super::*;

    const LAMP: &str = "prefab 3d\nentity Lamp {\n    Mesh3D mesh {\n        asset: \"lamp.glb\",\n    },\n    OmniLight3D light {\n        range: 8,\n    },\n\n    \
        entity Hook {\n        position: (0, 3, 0),\n    },\n\n    entity Sign {},\n}\n";
    const TORCH: &str = "prefab 3d\nentity Torch {\n    Mesh3D mesh {\n        asset: \"torch.glb\",\n    },\n    SpotLight3D light {},\n\n    entity Hook {},\n\n    entity Flame {},\n}\n";
    const POST: &str = "prefab 3d\nentity Post {\n    OmniLight3D light {},\n}\n";

    /// A project with those prefabs and a scene in it, which isn't written.
    struct Project(tempfile::TempDir);

    impl Project {
        fn new(name: &str) -> Self {
            let dir = tempfile::Builder::new()
                .prefix(&format!("hex-swap-{name}-"))
                .tempdir()
                .unwrap();
            let root = dir.path();
            std::fs::create_dir_all(root.join("prefabs")).unwrap();
            std::fs::write(
                root.join("project.hor"),
                "project {\n  name: \"Mine\",\n  namespace: Mine.Game,\n  layers: [world],\n}\n",
            )
            .unwrap();
            let flat = "prefab 2d\nentity Coin {}\n";
            let inner = "prefab 3d\nentity Row {\n    entity First: prefabs.lamp {},\n}\n";
            for (name, text) in [
                ("lamp", LAMP),
                ("torch", TORCH),
                ("post", POST),
                ("coin", flat),
                ("row", inner),
            ] {
                std::fs::write(root.join(format!("prefabs/{name}.prefab.hor")), text).unwrap();
            }
            Self(dir)
        }

        fn scene(&self, text: &str) -> Document {
            Document::parse(
                self.0.path().join("Yard.scene.hor"),
                format!("scene 3d\n\n{text}"),
            )
            .unwrap()
        }
    }

    const BLOCK: &str = "entity Crate { // by the door\n    position: (3, 0.5, 0),\n    rotation: (0, 45, 0),\n    scale: (2, 2, 2),\n    tags: [loot],\n    \
        PrototypeBlock3D block {},\n    Material3D material {},\n    Opens opens {},\n\n    entity Label {\n        position: (0, 1, 0),\n    },\n}\n";

    #[test]
    fn a_block_becomes_a_prefab_and_keeps_its_place_its_name_and_its_children() {
        let project = Project::new("block");
        let mut scene = project.scene(BLOCK);
        let before = scene.source.clone();
        let swapped = scene
            .swap_all(&[0], With::Prefab("prefabs/lamp.prefab.hor"))
            .unwrap();
        assert_eq!(
            swapped,
            Swapped {
                entities: vec![0],
                lost: vec!["Crate.opens".into()]
            },
            "a script is said, what it looked like isn't"
        );
        let expected = "scene 3d\n\nentity Crate: prefabs.lamp { // by the door\n    position: (3, 0.5, 0),\n    rotation: (0, 45, 0),\n    scale: (2, 2, 2),\n    \
            tags: [loot],\n\n    entity Label {\n        position: (0, 1, 0),\n    },\n}\n";
        assert_eq!(scene.source, expected);
        scene.undo();
        assert_eq!(scene.source, before, "it is one step");
    }

    #[test]
    fn many_become_a_model_in_one_step() {
        let project = Project::new("model");
        let mut scene = project.scene(
            "entity Crate {\n    position: (3, 0.5, 0),\n    PrototypeBlock3D block {},\n    Opens opens {},\n}\n\n\
             entity Barrel {\n    Mesh3D shape {\n        asset: \"barrel.glb\",\n        cast_shadows: off,\n    },\n    Material3D paint {},\n\n    \
             entity Lid {\n        Mesh3D mesh {\n            asset: \"lid.glb\",\n        },\n    },\n}\n\nentity Light: prefabs.lamp {\n    position: (1, 0, 0),\n    light.range: 3,\n}\n",
        );
        let before = scene.source.clone();
        let swapped = scene
            .swap_all(&[0, 1, 3], With::Model("models/box.glb"))
            .unwrap();
        assert_eq!(
            (swapped.entities, swapped.lost),
            (vec![0, 1, 3], vec!["Light.light.range".to_owned()])
        );
        assert_eq!(
            scene.source.matches("models/box.glb").count(),
            3,
            "{}",
            scene.source
        );
        assert!(
            scene.source.contains("Opens opens {}")
                && scene.source.contains("cast_shadows: off")
                && scene.source.contains("lid.glb"),
            "{}",
            scene.source
        );
        assert!(
            ![
                "block {}",
                "paint",
                "barrel.glb",
                "prefabs.lamp",
                "light.range"
            ]
            .iter()
            .any(|gone| scene.source.contains(gone)),
            "{}",
            scene.source
        );
        scene.undo();
        assert_eq!(scene.source, before);
    }

    const COPY: &str = "entity Lamp7: prefabs.lamp {\n    position: (5, 0, 0),\n    mesh.tint: 0xff0000,\n    light.range: 3,\n    Hook.position: (0, 2, 0),\n    remove Sign,\n    \
        Swings swings {},\n\n    entity Hook {\n        rotation: (0, 90, 0),\n    },\n\n    entity Flame {},\n}\n";

    #[test]
    fn a_copy_keeps_the_changes_that_the_new_prefab_has_a_place_for() {
        let project = Project::new("copy");
        let mut scene = project.scene(COPY);
        let swapped = scene
            .swap_all(&[0], With::Prefab("prefabs/torch.prefab.hor"))
            .unwrap();
        assert_eq!(
            swapped.lost,
            ["Lamp7.light.range"],
            "its light is another kind"
        );
        for kept in [
            "entity Lamp7: prefabs.torch {",
            "mesh.tint: 0xff0000",
            "Hook.position: (0, 2, 0)",
            "Swings swings {}",
            "rotation: (0, 90, 0)",
            "entity Flame2 {}",
        ] {
            assert!(scene.source.contains(kept), "{kept} in {}", scene.source);
        }
        assert!(
            !scene.source.contains("remove Sign"),
            "there is none any more: {}",
            scene.source
        );

        let mut scene = project.scene(COPY);
        let swapped = scene
            .swap_all(&[0], With::Prefab("prefabs/post.prefab.hor"))
            .unwrap();
        assert_eq!(
            swapped.lost,
            ["Lamp7.mesh.tint", "Lamp7.Hook.position", "Lamp7.Hook"]
        );
        assert!(
            scene.source.contains("light.range: 3") && scene.source.contains("entity Flame {}"),
            "{}",
            scene.source
        );
    }

    #[test]
    fn what_cannot_be_replaced_changes_nothing() {
        let project = Project::new("refused");
        let mut scene = project.scene(COPY);
        let before = scene.source.clone();
        let (hook, whole) = (1, With::Model("box.glb"));
        for (chosen, with, says) in [
            (
                vec![0],
                With::Prefab("prefabs/none.prefab.hor"),
                "not found",
            ),
            (
                vec![0],
                With::Prefab("prefabs/coin.prefab.hor"),
                "2D prefab",
            ),
            (vec![hook], whole, "belongs to the prefab of Lamp7"),
            (vec![], whole, "nothing is selected"),
        ] {
            let why = scene.swap_all(&chosen, with).unwrap_err();
            assert!(why.contains(says), "{why}");
            assert_eq!(scene.source, before);
        }
        // A prefab that has this one in it would never end.
        let path = project.0.path().join("prefabs/lamp.prefab.hor");
        let mut lamp = Document::load(&path).unwrap();
        for with in ["prefabs/lamp.prefab.hor", "prefabs/row.prefab.hor"] {
            let why = lamp.swap_all(&[2], With::Prefab(with)).unwrap_err();
            assert!(why.contains("contains this prefab"), "{why}");
        }
        assert_eq!(lamp.source, LAMP);
    }
    #[test]
    fn art_fits_the_block_and_restore_is_a_single_step() {
        let project = Project::new("art");
        let mut scene = project.scene(BLOCK);
        let before = scene.source.clone();
        let targets = [Some([Vec3::splat(-1.0), Vec3::ONE])];
        let art = Art {
            file: "models/chest.glb",
            prefab: false,
            fit: Fit::Stretch,
            bounds: Some([Vec3::ZERO, Vec3::new(1.0, 4.0, 2.0)]),
            targets: &targets,
        };
        scene.swap_all(&[0], With::Art(art)).unwrap();
        assert!(scene.art_replacement(0).is_some());
        assert!(scene.source.contains("scale: (2, 0.5, 1)"));
        assert!(scene.source.contains("enabled: false"));
        let placed = scene.source.clone();
        scene.swap_all(&[0], With::RestoreBlocks).unwrap();
        assert!(scene.art_replacement(0).is_none());
        assert!(scene.source.contains("Opens opens"));
        scene.undo();
        assert_eq!(scene.source, placed);
        scene.undo();
        assert_eq!(scene.source, before);
    }
}
