//! Changes that an agent makes to a scene or a prefab, as a list of steps by the names of entities.

use std::path::{Path, PathBuf};

use glam::{Affine3A, Vec2, Vec3};
use hidl_compiler::gameplay::schema;
use hidl_compiler::markers::{self, Shape};
use horizon::assets2d::Loading;
use horizon::components3d::WearEffect3D;
use horizon::scatter::{Repeat, mirrored};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::super::document::{COMPONENTS, Place3, SEVERAL, Write, block_text, entries_of, instance_name, quoted};
use super::super::cutting::{self, CUT};
use super::super::environment3d::{self, ENVIRONMENT, WEATHERS};
use super::super::inspector::LOADING;
use super::super::viewport3d::surface::maps_of;
use super::super::{path3d, prefabs, schema3d, ways};
use super::values::{Takes, blocks, flat};
use super::{Scene, last_word, near, stays_inside};

mod breaking;
mod building;
mod scatter;

const BLOCK: &str = "PrototypeBlock3D";
const MATERIAL: &str = "Material3D";

/// What a step does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Do {
    #[default]
    Add,
    Set,
    Remove,
    Move,
    Copy,
    Group,
    Rename,
    Material,
    Attach,
    Detach,
    Marker,
    Environment,
    Scatter,
    Break,
    Drop,
    FloorPlan,
    Block,
    Replace,
    Kit,
    CutRegion,
    Ruin,
}

/// One change, as a call has it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Step {
    #[serde(rename = "do")]
    pub what: Do,
    pub entity: Option<String>,
    pub entities: Vec<String>,
    pub name: Option<String>,
    pub parent: Option<String>,
    pub prefab: Option<String>,
    pub component: Option<String>,
    pub components: Map<String, Value>,
    pub fields: Map<String, Value>,
    pub tags: Vec<String>,
    /// Of the world, as `measure` answers with.
    pub position: Option<Vec<f32>>,
    /// In its parent, in degrees.
    pub rotation: Option<Vec<f32>>,
    pub scale: Option<Vec<f32>>,
    #[serde(deserialize_with = "stands")]
    pub on_ground: Stands,
    pub material: Option<String>,
    pub slot: Option<String>,
    /// Another scene that a copy is taken from.
    pub from: Option<String>,
    /// How many there are after a copy, with the original.
    pub count: Option<usize>,
    /// From one copy to the next, in metres.
    pub step: Option<Vec<f32>>,
    /// The point that copies go around, or that a mirror goes through.
    pub around: Option<Vec<f32>>,
    /// How far around they go, in degrees.
    pub angle: Option<f32>,
    /// The axis that a mirror looks along.
    pub mirror: Option<String>,
    /// What happens to a copy of something that breaks, and which files are written of it.
    pub simulate: Option<breaking::Simulate>,
    pub bake: Option<breaking::Bakes>,
    pub fit: Option<super::super::document::Fit>,
}

/// What something is to stand on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Stands {
    #[default]
    AsItIs,
    /// The terrain, or the floor of a scene that has none.
    Ground,
    /// These entities, and the terrain beside them.
    On(Vec<String>),
}

/// `true`, a name or a list of names.
fn stands<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Stands, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "on_ground is true, or the name of what it stands on")]
    enum Said {
        Is(bool),
        On(String),
        OnOneOf(Vec<String>),
    }
    Ok(match Said::deserialize(from)? {
        Said::Is(false) => Stands::AsItIs,
        Said::Is(true) => Stands::Ground,
        Said::On(name) => Stands::On(vec![name]),
        Said::OnOneOf(names) => Stands::On(names),
    })
}

/// An entity that is to stand on something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lands {
    pub path: String,
    /// What was named for it, empty for the ground.
    pub on: Vec<String>,
}

/// What came of all steps.
#[derive(Debug, Default)]
pub(crate) struct Edited {
    /// What each step did, with the paths of what is there now.
    pub done: Vec<String>,
    /// Those that are to stand on the ground, which only somebody who knows the models can say.
    pub on_ground: Vec<Lands>,
    /// All that the steps have put somewhere. None of it is the ground of another, unless a step names it.
    pub placed: Vec<String>,
    /// The groups that things are scattered for, which takes the ground and the models as well.
    pub scattered: Vec<String>,
    /// What is to break, by its path, which takes the models as well.
    pub broken: Vec<(String, super::super::breaking::Order)>,
    /// Entities whose authored regions need to be baked.
    pub cut: Vec<String>,
    /// Entities whose ruin recipe needs to be baked, with optional growth kinds.
    pub ruin: Vec<(String, String)>,
    /// One group per step, so that the things in each group fall together.
    pub dropped: Vec<Vec<String>>,
    /// Sidecar asset files written to disk by the steps (such as `.block.json` shapes).
    pub written: Vec<PathBuf>,
}

fn three(numbers: &[f32], what: &str) -> Result<Vec3, String> {
    match numbers {
        [x, y, z] if numbers.iter().all(|number| number.is_finite()) => Ok(Vec3::new(*x, *y, *z)),
        // One number for all sides.
        [one] if what == "scale" && one.is_finite() => Ok(Vec3::splat(*one)),
        _ => Err(format!("{what} is three numbers here, [x, y, z]")),
    }
}

fn two(numbers: &[f32], what: &str) -> Result<Vec2, String> {
    match numbers {
        [x, y] if numbers.iter().all(|number| number.is_finite()) => Ok(Vec2::new(*x, *y)),
        [one] if what == "scale" && one.is_finite() => Ok(Vec2::splat(*one)),
        _ => Err(format!("{what} is two numbers in a 2D scene, [x, y]")),
    }
}

/// A name from the file of a prefab, `StreetLamp` for `street_lamp`.
fn name_of(reference: &str) -> String {
    let stem = reference.rsplit(['/', '.']).find(|part| !matches!(*part, "hor" | "prefab")).unwrap_or(reference);
    let words = stem.split(['_', '-', ' ']).filter(|word| !word.is_empty());
    words.map(|word| word.chars().next().map(|first| first.to_uppercase().collect::<String>() + &word[first.len_utf8()..]).unwrap_or_default()).collect()
}

/// The fields of a component as a file has them.
type Fields = Vec<(String, String)>;

impl Scene {
    /// Does all steps or, when one fails, none, and then says which one it was.
    pub(crate) fn change(&mut self, steps: &[Step]) -> Result<Edited, String> {
        let (before, mut edited) = (self.document.clone(), Edited::default());
        for (number, step) in steps.iter().enumerate() {
            let result = match step.what {
                Do::Break => self.break_all(step, &mut edited),
                Do::CutRegion => self.cut_region(step, &mut edited),
                Do::Ruin => self.ruin_entity(step, &mut edited),
                _ => self.step(step),
            };
            match result {
                Ok((done, stands)) => {
                    edited.done.push(done);
                    if matches!(step.what, Do::Add | Do::Marker | Do::Move | Do::Copy | Do::Scatter | Do::FloorPlan | Do::Replace) {
                        edited.placed.extend(stands.iter().cloned());
                    }
                    if step.what == Do::Drop {
                        edited.dropped.push(stands);
                    } else if let (Do::Scatter, [group, rest @ ..]) = (step.what, stands.as_slice()) {
                        edited.strews(group.clone(), !rest.is_empty());
                    } else if step.on_ground != Stands::AsItIs {
                        let on = if let Stands::On(names) = &step.on_ground { names.clone() } else { vec![] };
                        edited.on_ground.extend(stands.into_iter().map(|path| Lands { path, on: on.clone() }));
                    }
                }
                Err(why) => {
                    self.document = before;
                    self.shapes.clear();
                    return Err(format!("Step {} of {} failed, so nothing was changed. {}", number + 1, steps.len(), sentence(&why)));
                }
            }
        }
        let shapes = std::mem::take(&mut self.shapes);
        for (reference, (file, _)) in shapes {
            if self.document.source.contains(&quoted(&reference)) {
                if let Err(error) = file.write() {
                    self.document = before;
                    return Err(format!("The edited shape could not be saved. {error}"));
                }
                edited.written.push(file.path());
            }
        }
        Ok(edited)
    }

    fn cut_region(&mut self, step: &Step, edited: &mut Edited) -> Result<(String, Vec<String>), String> {
        if !self.is_3d() {
            return Err("Cut regions need a 3D scene.".to_owned());
        }
        let index = self.at(step.entity.as_deref().ok_or("Give the entity to cut.")?)?;
        let path = self.path_of(index);
        let fields = self.fields_of(CUT, &step.fields)?;
        if fields.iter().any(|(field, _)| matches!(field.as_str(), "model" | "baked" | "enabled")) {
            return Err("The cut tool sets model and baked and applies an enabled region.".to_owned());
        }
        if !fields.iter().any(|(field, _)| field == "center" || field == "points") {
            return Err("Give the region's center or stroke points in model space.".to_owned());
        }
        let fields: Vec<_> = fields.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
        cutting::add(&mut self.document, index, &fields)?;
        if !edited.cut.contains(&path) {
            edited.cut.push(path.clone());
        }
        Ok((format!("Cut a region of {path}."), vec![]))
    }

    fn ruin_entity(&mut self, step: &Step, edited: &mut Edited) -> Result<(String, Vec<String>), String> {
        if !self.is_3d() {
            return Err("Ruins need a 3D scene.".to_owned());
        }
        let index = self.at(step.entity.as_deref().ok_or("Give the entity to ruin.")?)?;
        let path = self.path_of(index);
        let mut raw = step.fields.clone();
        let kinds = match raw.remove("kinds") {
            Some(Value::String(text)) => {
                super::super::ruining::parse_kinds(&text)?;
                text
            }
            Some(Value::Array(items)) => {
                let mut names = Vec::with_capacity(items.len());
                for item in items {
                    let Some(name) = item.as_str() else {
                        return Err("kinds list items must be growth kind names (None, Moss, Ivy, Lichen, Grass).".to_owned());
                    };
                    names.push(name.to_owned());
                }
                let joined = names.join(", ");
                super::super::ruining::parse_kinds(&joined)?;
                joined
            }
            Some(_) => return Err("kinds must be a string or a list of growth names (None, Moss, Ivy, Lichen, Grass).".to_owned()),
            // Without kinds a ruin keeps the growth that it has.
            None => edited.ruin.iter().find(|(known, _)| *known == path).map_or_else(
                || super::super::ruining::detect_kinds(&self.document, index),
                |(_, kinds)| kinds.clone(),
            ),
        };
        let fields = self.fields_of(super::super::cutting::RUIN, &raw)?;
        if fields.iter().any(|(field, _)| matches!(field.as_str(), "model" | "baked" | "enabled")) {
            return Err("The ruin tool sets model and baked and applies an enabled ruin.".to_owned());
        }
        let pairs: Vec<_> = fields.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
        super::super::ruining::set(&mut self.document, index, &pairs)?;
        edited.ruin.retain(|(known, _)| known != &path);
        edited.ruin.push((path.clone(), kinds));
        Ok((format!("Turned {path} into a ruin."), vec![]))
    }

    /// Moves entities up or down, each by some metres.
    pub(crate) fn lift(&mut self, by: &[(String, f32)]) -> Result<(), String> {
        for (name, by) in by {
            let id = self.at(name)?;
            let at = self.world_of(id) + Vec3::Y * *by;
            self.put(id, Some(at), None, None)?;
        }
        Ok(())
    }

    /// Lets everything that a step names break, and keeps for later what the models are needed for.
    fn break_all(&mut self, step: &Step, edited: &mut Edited) -> Result<(String, Vec<String>), String> {
        let names: Vec<&String> = step.entity.iter().chain(&step.entities).collect();
        if names.is_empty() {
            return Err("Which entities? Give entity or entities.".to_owned());
        }
        let mut paths = Vec::with_capacity(names.len());
        for name in names {
            let (path, order) = self.break_up(self.at(name)?, step)?;
            edited.broken.retain(|(known, _)| *known != path);
            edited.broken.push((path.clone(), order));
            paths.push(path);
        }
        Ok((format!("breakable: {}", paths.join(", ")), vec![]))
    }

    /// Answers with what was done and the paths of the entities that it was done to.
    fn step(&mut self, step: &Step) -> Result<(String, Vec<String>), String> {
        let one = |scene: &Self| scene.at(step.entity.as_deref().or(step.entities.first().map(String::as_str)).ok_or("Which entity? Give entity.")?);
        let all = |scene: &Self| -> Result<Vec<usize>, String> {
            let names = step.entity.iter().chain(&step.entities);
            let mut ids = names.map(|name| scene.at(name)).collect::<Result<Vec<_>, _>>()?;
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() { Err("Which entities? Give entity or entities.".to_owned()) } else { Ok(ids) }
        };
        let count = |count: usize| if count == 1 { "1 entity".to_owned() } else { format!("{count} entities") };
        Ok(match step.what {
            Do::Add => {
                let path = self.add(step)?;
                (format!("added {path}"), vec![path])
            }
            Do::Marker => {
                let path = self.add_marker(step)?;
                (format!("added the marker {path}"), vec![path])
            }
            Do::Set => {
                let mut said = Vec::new();
                let ids = all(self)?;
                for id in &ids {
                    said.extend(self.set(*id, step)?);
                }
                let paths: Vec<String> = ids.iter().map(|id| self.path_of(*id)).collect();
                said.dedup();
                (format!("set {} of {}", said.join(", "), paths.join(", ")), paths)
            }
            Do::Move => {
                let ids = all(self)?;
                if step.position.is_none() && step.rotation.is_none() && step.scale.is_none() && step.parent.is_none() && step.on_ground == Stands::AsItIs {
                    return Err("Where to? Give position, rotation, scale, parent or on_ground.".to_owned());
                }
                let paths = self.go(&ids, step)?;
                (format!("moved {}", paths.join(", ")), paths)
            }
            Do::Copy if step.from.is_some() => {
                let paths = self.copy_from(step)?;
                (format!("copied {} from {} to {}", count(paths.len()), step.from.as_deref().unwrap_or_default(), paths.join(", ")), paths)
            }
            Do::Copy if step.count.is_some() || step.mirror.is_some() => {
                let ids = all(self)?;
                let paths = self.repeat(&ids, step)?;
                (format!("made {} of {}: {}", if paths.len() == 1 { "1 copy".to_owned() } else { format!("{} copies", paths.len()) }, count(ids.len()), paths.join(", ")), paths)
            }
            Do::Copy => {
                let id = one(self)?;
                let copy = self.document.copy_to_drag(id)?;
                if let Some(name) = &step.name {
                    let name = self.free(self.document.entities[copy].parent, name);
                    self.document.rename(copy, &name)?;
                }
                let paths = self.go(&[copy], step)?;
                if !step.fields.is_empty() || !step.tags.is_empty() {
                    let copy = self.at(&paths[0])?;
                    self.set(copy, step)?;
                }
                (format!("copied {} to {}", step.entity.as_deref().unwrap_or("it"), paths[0]), paths)
            }
            Do::Remove => {
                let ids = all(self)?;
                self.document.delete_all(&ids)?;
                (format!("removed {}", count(ids.len())), vec![])
            }
            Do::Group => {
                let ids = all(self)?;
                if !self.is_3d() {
                    return Err("Groups are only made in 3D scenes. In a 2D one add an entity and move the others into it with parent.".to_owned());
                }
                let places: Vec<Vec3> = ids.iter().map(|id| self.world_of(*id)).collect();
                let middle = places.iter().sum::<Vec3>() / places.len() as f32;
                let lowest = places.iter().map(|at| at.y).fold(f32::MAX, f32::min);
                let at = step.position.as_deref().map(|at| three(at, "position")).transpose()?;
                let group = self.document.group(&ids, at.unwrap_or(middle.with_y(lowest)))?;
                if let Some(name) = &step.name {
                    let name = self.free(self.document.entities[group].parent, name);
                    self.document.rename(group, &name)?;
                }
                let path = self.path_of(group);
                (format!("put {} into {path}", count(ids.len())), vec![path])
            }
            Do::Rename => {
                let id = one(self)?;
                let name = step.name.as_deref().map(str::trim).filter(|name| !name.is_empty()).ok_or("Which name? Give name.")?;
                let (was, parent) = (self.path_of(id), self.document.entities[id].parent);
                if self.document.entities.iter().enumerate().any(|(other, node)| other != id && node.parent == parent && node.name == name) {
                    return Err(format!("There is a {name} beside it already."));
                }
                self.document.rename(id, name)?;
                let path = self.path_of(id);
                (format!("renamed {was} to {path}"), vec![path])
            }
            Do::Material => {
                let id = one(self)?;
                let said = self.cover(id, step)?;
                let path = self.path_of(id);
                (format!("gave {path} {said}"), vec![path])
            }
            Do::Attach => {
                let ids = all(self)?;
                let mut asked: Vec<(&str, &Map<String, Value>)> = step.component.iter().map(|kind| (kind.as_str(), &step.fields)).collect();
                for (kind, fields) in &step.components {
                    asked.push((kind, fields.as_object().ok_or_else(|| format!("The fields of {kind} are an object."))?));
                }
                if asked.is_empty() {
                    return Err("Which component? Give component and its fields.".to_owned());
                }
                let mut kinds: Vec<String> = vec![];
                for (kind, fields) in &asked {
                    let mut said = String::new();
                    for id in &ids {
                        said = self.attach(*id, kind, step.name.as_deref(), fields)?;
                    }
                    kinds.push(said);
                }
                let paths: Vec<String> = ids.iter().map(|id| self.path_of(*id)).collect();
                (format!("gave {} {}", paths.join(", "), kinds.join(", ")), paths)
            }
            Do::Detach => {
                let ids = all(self)?;
                let name = step.component.as_deref().ok_or("Which component? Give component.")?;
                for id in &ids {
                    let at = self.own_component(*id, name)?;
                    self.document.write_all(vec![(*id, Write::NoComponent(at))], true)?;
                }
                (format!("took {name} from {}", count(ids.len())), vec![])
            }
            Do::Scatter => {
                let (path, is_low) = self.scatter(step)?;
                // Named twice, it is put on the ground first.
                (format!("wrote the recipe of {path}"), vec![path; 1 + usize::from(is_low)])
            }
            Do::FloorPlan => {
                let path = self.house(step)?;
                (format!("built {path} from a floor plan"), vec![path])
            }
            Do::Block => {
                let id = one(self)?;
                (self.polygon(id, step)?, vec![])
            }
            Do::Replace => {
                let targets = all(self)?;
                let (paths, lost) = self.replace(&targets, step)?;
                let mut done = format!("replaced {}", paths.join(", "));
                if !lost.is_empty() {
                    done.push_str(&format!(". Could not keep {}", lost.join(", ")));
                }
                (done, paths)
            }
            Do::Kit => {
                let count = self.kit(step)?;
                (format!("placed {count} kit pieces"), vec![])
            }
            Do::Break => return Err("A break is a step of its own.".to_owned()),
            Do::CutRegion => return Err("A cut is a step of its own.".to_owned()),
            Do::Ruin => return Err("A ruin is a step of its own.".to_owned()),
            Do::Drop => {
                if !self.is_3d() {
                    return Err("Only things in 3D scenes can be dropped.".to_owned());
                }
                let paths: Vec<_> = all(self)?.into_iter().map(|id| self.path_of(id)).collect();
                (format!("drop: {}", paths.join(", ")), paths)
            }
            Do::Environment => {
                self.environment(step)?;
                let path = environment3d::entity(&self.document).map(|id| self.path_of(id)).unwrap_or_default();
                (format!("changed the environment, {path}"), vec![])
            }
        })
    }

    fn free(&self, parent: Option<usize>, name: &str) -> String {
        self.document.free_name(parent, name.trim())
    }

    // -- entities ------------------------------------------------------------------------

    fn add(&mut self, step: &Step) -> Result<String, String> {
        let parent = step.parent.as_deref().map(|parent| self.at(parent)).transpose()?;
        let mut parts: Vec<(String, Fields)> = Vec::new();
        for (kind, fields) in &step.components {
            let fields = match fields {
                Value::Null => Map::new(),
                Value::Object(fields) => fields.clone(),
                _ => return Err(format!("The fields of {kind} are an object, such as {{\"size\": [2, 1, 2]}}.")),
            };
            self.check_kind(kind)?;
            parts.push((kind.clone(), self.fields_of(kind, &fields)?));
        }
        if let Some(kind) = &step.component {
            self.check_kind(kind)?;
            parts.push((kind.clone(), self.fields_of(kind, &step.fields)?));
        }
        let base = step.prefab.as_deref().map(|prefab| self.prefab(prefab)).transpose()?;
        let main = parts.first().map(|(kind, _)| last_word(kind).trim_end_matches("3D").trim_end_matches("2D").to_owned());
        let name = step.name.clone().or_else(|| base.as_deref().map(name_of)).or(main).unwrap_or_else(|| "Entity".to_owned());
        self.make(&name, parent, step, base.as_deref(), parts)
    }

    /// Writes a new entity and answers with its path.
    fn make(&mut self, name: &str, parent: Option<usize>, step: &Step, base: Option<&str>, parts: Vec<(String, Fields)>) -> Result<String, String> {
        let position = step.position.as_deref().unwrap_or(if self.is_3d() { &[0.0; 3] } else { &[0.0; 2] });
        let reference = base.map(|base| ("prefab", base));
        let under = self.document.place_for(parent);
        let name = self.free(under, name);
        if self.is_3d() {
            let above = under.map_or(Affine3A::IDENTITY, |id| self.document.world3(id));
            if above.matrix3.determinant().abs() < 1e-9 {
                return Err("The scale of its parent is 0, so it would have no place.".to_owned());
            }
            let at = above.inverse().transform_point3(three(position, "position")?);
            // Given as one with a parent, so that nothing is worked out a second time.
            self.document.create_3d(under, &name, None, at, reference)?;
        } else {
            let at = two(position, "position")?;
            let above = under.map(|id| self.document.world(id)).filter(|above| above.matrix2.determinant().abs() > 1e-5);
            self.document.create(under, &name, None, above.map_or(at, |above| above.inverse().transform_point2(at)), reference)?;
        }
        let made = |scene: &Self| scene.document.entities.iter().rposition(|node| node.parent == under && node.name == name).ok_or("What was added can't be found.");
        let id = made(self)?;
        self.put(id, None, step.rotation.as_deref(), step.scale.as_deref())?;
        if !step.tags.is_empty() {
            let tags = Value::from(step.tags.clone());
            self.document.write_field(id, None, "tags", Takes::Words.written(&tags, "")?)?;
        }
        // Some of the engine's components need another one beside them.
        let beside = parts.iter().flat_map(|(kind, _)| path3d::beside(kind)).filter(|(_, kind)| !parts.iter().any(|(own, _)| own == kind));
        let mut beside: Vec<(String, String)> = beside.collect();
        beside.dedup();
        let mut texts: Vec<String> = beside.into_iter().map(|(name, kind)| block_text(&format!("{kind} {name}"), &[])).collect();
        let (mut known, own) = (Vec::new(), if step.component.is_none() { step.fields.clone() } else { Map::new() });
        for (kind, fields) in &parts {
            let mut instance = instance_name(kind, &[]);
            let nth = known.iter().filter(|other| **other == instance).count();
            known.push(instance.clone());
            if nth > 0 {
                instance = format!("{instance}{}", nth + 1);
            }
            let fields = fields.iter().map(|(name, value)| (name.as_str(), value.clone())).collect();
            texts.push(block_text(&format!("{kind} {instance}"), &entries_of(fields, schema3d::has_groups(kind))));
        }
        if !texts.is_empty() {
            self.document.add_parts(id, &texts)?;
        }
        if !own.is_empty() {
            self.set_fields(id, None, &own)?;
        }
        Ok(self.path_of(made(self)?))
    }

    /// The path of a prefab in the project, if its file is there.
    fn prefab(&self, name: &str) -> Result<String, String> {
        let name = name.trim();
        let named = |name: String| {
            let path = prefabs::locate(&self.root, &name).ok()?;
            Some(path.strip_prefix(&self.root).ok()?.to_string_lossy().replace('\\', "/"))
        };
        let short = name.trim_end_matches(".hor").trim_end_matches(".prefab");
        let plain = short.rsplit(['/', '\\']).next().unwrap_or(short);
        if let Some(found) = named(name.to_owned()).or_else(|| named(plain.to_owned())) {
            return Ok(found);
        }
        let files = horizon_agent::files::below(&self.root);
        let names: Vec<String> = files.iter().filter_map(|path| path.file_name()?.to_str()?.strip_suffix(".prefab.hor").map(str::to_owned)).collect();
        let near = near(plain, names.iter().map(String::as_str), 6);
        let there = if near.is_empty() { String::new() } else { format!(" Near it: {}.", near.join(", ")) };
        Err(format!("There is no prefab {name}.{there}"))
    }

    /// Puts an entity to a place of the world, turned and scaled in its parent.
    fn put(&mut self, id: usize, at: Option<Vec3>, rotation: Option<&[f32]>, scale: Option<&[f32]>) -> Result<(), String> {
        if at.is_none() && rotation.is_none() && scale.is_none() {
            return Ok(());
        }
        if self.is_3d() {
            let mut place: Place3 = self.place_of(id);
            if let Some(at) = at {
                let above = self.above(id);
                if above.matrix3.determinant().abs() < 1e-9 {
                    return Err("The scale of its parent is 0, so it can't be put anywhere.".to_owned());
                }
                place.position = above.inverse().transform_point3(at);
            }
            place.rotation = rotation.map_or(Ok(place.rotation), |turn| three(turn, "rotation"))?;
            place.scale = scale.map_or(Ok(place.scale), |scale| three(scale, "scale"))?;
            return self.document.set_place(id, place, true);
        }
        let mut place = self.document.entities[id].transform(&self.document.source);
        if let Some(at) = at {
            let above = self.document.entities[id].parent.map(|parent| self.document.world(parent)).filter(|above| above.matrix2.determinant().abs() > 1e-5);
            place.position = above.map_or(at.truncate(), |above| above.inverse().transform_point2(at.truncate()));
        }
        if let Some(turn) = rotation {
            let [turn] = turn else { return Err("rotation is one number of degrees in a 2D scene, [90]".to_owned()) };
            place.rotation = *turn;
        }
        place.scale = scale.map_or(Ok(place.scale), |scale| two(scale, "scale"))?;
        self.document.transform(id, place, true)
    }

    /// Puts entities somewhere else and answers with their paths. Several keep their places to each other.
    fn go(&mut self, ids: &[usize], step: &Step) -> Result<Vec<String>, String> {
        let mut paths: Vec<String> = ids.iter().map(|id| self.path_of(*id)).collect();
        if let Some(parent) = &step.parent {
            // An empty name is the top of the scene.
            let parent = Some(parent.trim()).filter(|name| !name.is_empty());
            for path in &mut paths {
                let below = parent.map(|parent| self.at(parent)).transpose()?;
                let now = self.document.reparent(self.at(path)?, below, None, false)?;
                *path = self.path_of(now);
            }
        }
        let to = match &step.position {
            None => None,
            Some(at) if self.is_3d() => Some(three(at, "position")?),
            Some(at) => Some(two(at, "position")?.extend(0.0)),
        };
        // The first one goes there, and the others come along.
        let from = self.world_of(self.at(&paths[0])?);
        for path in &paths {
            let id = self.at(path)?;
            let at = to.map(|to| self.world_of(id) - from + to);
            self.put(id, at, step.rotation.as_deref(), step.scale.as_deref())?;
        }
        Ok(paths)
    }

    /// Copies entities several times, in a line or around a point, or once behind a mirror.
    fn repeat(&mut self, ids: &[usize], step: &Step) -> Result<Vec<String>, String> {
        const MOST: usize = 1000;
        if step.position.is_some() || step.rotation.is_some() || step.scale.is_some() || step.name.is_some() || step.parent.is_some() {
            return Err("With count or mirror the copies follow from step or around. position, rotation, scale, name and parent are for one copy.".to_owned());
        }
        let around = step.around.as_deref().map(|at| three(at, "around")).transpose()?;
        let by = if let Some(axis) = &step.mirror {
            let normal = match axis.trim() {
                "x" | "X" => Vec3::X,
                "y" | "Y" => Vec3::Y,
                "z" | "Z" => Vec3::Z,
                _ => return Err("mirror is the axis it looks along: x, y or z.".to_owned()),
            };
            vec![mirrored(around.ok_or("Where is the mirror? Give around, a point it goes through.")?, normal)]
        } else {
            let count = step.count.unwrap_or(2);
            if !(2..=MOST).contains(&count) {
                return Err(format!("count is from 2 to {MOST}, with the original."));
            }
            match (around, &step.step) {
                (Some(center), None) => Repeat::Ring { center, axis: Vec3::Y, sweep: step.angle.unwrap_or(360.0).to_radians() }.copies(count),
                (None, Some(by)) => Repeat::Line { step: three(by, "step")? }.copies(count),
                _ => return Err("How do the copies go on? Give either step, the way from one to the next, or around, a point.".to_owned()),
            }
        };
        let made = self.document.copy_by(ids, &by)?;
        Ok(made.into_iter().map(|id| self.path_of(id)).collect())
    }

    /// Copies entities out of the file of another scene or prefab. They stand where they stood there, or at the place of the step.
    fn copy_from(&mut self, step: &Step) -> Result<Vec<String>, String> {
        let from = step.from.as_deref().unwrap_or_default().trim();
        if step.count.is_some() || step.mirror.is_some() {
            return Err("Copy from the other scene first, and repeat or mirror it in a step of its own.".to_owned());
        }
        if !stays_inside(from) {
            return Err(format!("from is a scene or prefab of this project, such as scenes/main.scene.hor, and {from} isn't."));
        }
        let path = self.root.join(from);
        let text = std::fs::read_to_string(&path).map_err(|why| format!("{from} can't be read: {why}"))?;
        let other = Self::read(&self.root, &path, &text)?;
        let names = step.entity.iter().chain(&step.entities);
        let ids = names.map(|name| other.at(name)).collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Err("Which entities? Give entity or entities, by their names in the other scene.".to_owned());
        }
        let parent = step.parent.as_deref().map(str::trim).filter(|name| !name.is_empty()).map(|name| self.at(name)).transpose()?;
        let new = self.document.paste(&other.document.copied_text(&ids)?, parent)?;
        self.go(&new, &Step { parent: None, ..step.clone() })
    }

    // -- components ----------------------------------------------------------------------

    /// Whether an entity of this scene can have such a component.
    fn check_kind(&self, kind: &str) -> Result<(), String> {
        let is_engine = schema3d::all_fields(kind).is_some();
        let (wrong, other) = if self.is_3d() { ("2D", "3D") } else { ("3D", "2D") };
        if is_engine && kind.ends_with(wrong) {
            let twin = format!("{}{other}", kind.trim_end_matches(wrong));
            let twin = if schema3d::all_fields(&twin).is_some() { format!(" {twin} is the one for {other}.") } else { String::new() };
            return Err(format!("{kind} is for {wrong}, and this is {other}.{twin}"));
        }
        if self.project().scripts.iter().any(|script| script.name == last_word(kind)) {
            return Ok(());
        }
        if is_engine {
            return schema::not_yet(kind).map_or(Ok(()), Err);
        }
        let own = self.project().scripts.iter().map(|script| script.name.as_str());
        let solid = schema3d::components();
        let of_engine: Vec<&str> = if self.is_3d() { solid.iter().map(String::as_str).collect() } else { COMPONENTS.to_vec() };
        let near = near(kind, of_engine.into_iter().chain(own), 6);
        let there = if near.is_empty() { String::new() } else { format!(" Near it: {}.", near.join(", ")) };
        Err(format!("There is no component {kind}.{there}"))
    }

    /// The fields that a call gives a component, as a file has them.
    fn fields_of(&self, kind: &str, given: &Map<String, Value>) -> Result<Fields, String> {
        let mut all = Vec::new();
        flat(given, "", &mut all);
        all.into_iter().map(|(name, value)| Ok((name.clone(), self.value_of(kind, &name, value)?))).collect()
    }

    fn value_of(&self, kind: &str, name: &str, value: &Value) -> Result<String, String> {
        let wrong = |what: String| format!("{name} of {kind} takes {what}, and {value} isn't that.");
        if let Some(fields) = schema3d::all_fields(kind) {
            let Some(field) = fields.iter().find(|field| field.name == name) else {
                return Err(self.no_field(kind, name, &fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>()));
            };
            if kind == MATERIAL && name == "wear.effects" {
                return blocks(value, &WearEffect3D::FIELDS).map_err(wrong);
            }
            return Takes::Engine(field.kind).written(value, &field.value).map_err(wrong);
        }
        let short = last_word(kind);
        let Some(script) = self.project().scripts.iter().find(|script| script.name == short) else {
            return Err(self.check_kind(kind).err().unwrap_or_default());
        };
        let given: Vec<&str> = script.fields.iter().filter(|field| field.is_given).map(|field| field.name.as_str()).collect();
        let Some(field) = script.fields.iter().find(|field| field.is_given && field.name == name) else {
            return Err(self.no_field(kind, name, &given));
        };
        let words = self.project().enums.get(&field.of).map(Vec::as_slice);
        Takes::Script(field, words).written(value, &field.value).map_err(wrong)
    }

    fn no_field(&self, kind: &str, name: &str, known: &[&str]) -> String {
        let near = near(name, known.iter().copied(), 6);
        let there = match (near.is_empty(), known.len()) {
            (false, _) => format!("Near it: {}.", near.join(", ")),
            (true, 0) => "It has none that a scene can set.".to_owned(),
            (true, ..=30) => format!("It has {}.", known.join(", ")),
            _ => "docs with its name lists them.".to_owned(),
        };
        format!("{kind} has no field {name}. {there}")
    }

    /// The place among an entity's own components of the one with a name or of a kind.
    fn own_component(&self, id: usize, name: &str) -> Result<usize, String> {
        let node = &self.document.entities[id];
        let is_it = |kind: &str, own: &str| own == name || kind == name || last_word(kind) == name;
        let found: Vec<usize> = (0..node.components.len()).filter(|at| is_it(&node.components[*at].kind, &node.components[*at].name)).collect();
        match found.as_slice() {
            [one] => Ok(*one),
            [] if node.base.as_deref().and_then(|base| self.given(base).ok()).is_some_and(|given| given.iter().any(|it| is_it(&it.kind, &it.name))) => {
                Err(format!("{name} comes from the prefab of {}. Change the prefab, or set its fields here.", node.name))
            }
            [] => {
                let own: Vec<String> = node.components.iter().map(|component| format!("{} {}", component.kind, component.name)).collect();
                Err(format!("{} has no component {name}. It has {}.", node.name, if own.is_empty() { "none".to_owned() } else { own.join(", ") }))
            }
            several => {
                let names: Vec<&str> = several.iter().map(|at| &*node.components[*at].name).collect();
                Err(format!("{} has {} of {name}. Say which one: {}.", node.name, several.len(), names.join(", ")))
            }
        }
    }

    /// Answers with the kind, and with the name and the part of what an entity can have several of.
    fn attach(&mut self, id: usize, kind: &str, name: Option<&str>, fields: &Map<String, Value>) -> Result<String, String> {
        self.check_kind(kind)?;
        let mut fields = self.fields_of(kind, fields)?;
        let mut lies = String::new();
        // A second layer of the base would never be seen, and a rule by slope or altitude does nothing there.
        if kind == ways::LAYER && !fields.iter().any(|(name, _)| name == "paint") && self.document.entities[id].components.iter().any(|part| part.kind == kind) {
            let free = ways::free_part(&self.document, id);
            let free = free.ok_or_else(|| format!("{} has a layer for each part of its mask, which is the most. Change one of them with set.", self.document.entities[id].name))?;
            fields.insert(0, ("paint".to_owned(), free.to_owned()));
            lies = format!(" on {free}");
        }
        let has = |scene: &Self, kind: &str| scene.document.entities[id].components.iter().filter(|component| component.kind == kind).count();
        let mut beside: Vec<String> = path3d::beside(kind).into_iter().filter(|(_, part)| has(self, part) == 0).map(|(name, part)| block_text(&format!("{part} {name}"), &[])).collect();
        if let Some(name) = name.filter(|_| SEVERAL.contains(&kind)) {
            if !name.starts_with(|letter: char| letter.is_alphabetic()) || !name.chars().all(|letter| letter.is_alphanumeric() || letter == '_') {
                return Err(format!("{name} can't be the name of a component. Use letters, digits and _."));
            }
            let node = &self.document.entities[id];
            if node.components.iter().any(|part| part.name == name) {
                return Err(format!("{} has a component {name} already. Change it with set.", node.name));
            }
            let entries = entries_of(fields.iter().map(|(key, value)| (key.as_str(), value.clone())).collect(), true);
            beside.push(block_text(&format!("{kind} {name}"), &entries));
            self.document.add_parts(id, &beside)?;
            return Ok(format!("{kind} {name}{lies}"));
        }
        let count = has(self, kind);
        if !beside.is_empty() {
            self.document.add_parts(id, &beside)?;
        }
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        self.document.add_component_with_fields(id, kind, &fields)?;
        if has(self, kind) == count {
            return Err(format!("{} has a {kind} already. Change it with set.", self.document.entities[id].name));
        }
        Ok(format!("{kind}{lies}"))
    }

    /// Sets what a step names. Answers with the names of the fields.
    fn set(&mut self, id: usize, step: &Step) -> Result<Vec<String>, String> {
        let at = match &step.position {
            None => None,
            Some(at) if self.is_3d() => Some(three(at, "position")?),
            Some(at) => Some(two(at, "position")?.extend(0.0)),
        };
        let mut said = self.set_fields(id, step.component.as_deref(), &step.fields)?;
        for (kind, fields) in &step.components {
            let fields = fields.as_object().ok_or_else(|| format!("The fields of {kind} are an object."))?;
            said.extend(self.set_fields(id, Some(kind), fields)?);
        }
        if !step.tags.is_empty() {
            self.document.write_field(id, None, "tags", Takes::Words.written(&Value::from(step.tags.clone()), "")?)?;
            said.push("tags".to_owned());
        }
        self.put(id, at, step.rotation.as_deref(), step.scale.as_deref())?;
        let placed = [("position", at.is_some()), ("rotation", step.rotation.is_some()), ("scale", step.scale.is_some())];
        said.extend(placed.iter().filter(|(_, is_set)| *is_set).map(|(name, _)| (*name).to_owned()));
        if said.is_empty() {
            return Err("What is to be set? Give fields, with component if they belong to one.".to_owned());
        }
        Ok(said)
    }

    /// Writes fields of a component, of a component that comes from the prefab, or of the entity itself. `null` takes one away,
    /// so that it is what the prefab or the engine says.
    fn set_fields(&mut self, id: usize, component: Option<&str>, given: &Map<String, Value>) -> Result<Vec<String>, String> {
        let mut all = Vec::new();
        flat(given, "", &mut all);
        let mut said = Vec::new();
        for (name, value) in all {
            let (of, field, kind) = self.place_of_field(id, component, &name)?;
            let key = match (&of, &kind) {
                // A copy writes what its prefab gives it with the name of the component before it.
                (None, Some((_, instance))) => format!("{instance}.{field}"),
                _ => field.clone(),
            };
            // A number that the engine works out itself has `null` as a value.
            let has_null = |kind: &str| schema3d::field(kind, &field, |known| known.value == "null").unwrap_or(false);
            if value.is_null() && !kind.as_ref().is_some_and(|(kind, _)| has_null(kind)) {
                self.document.reset_field(id, of, &key)?;
                said.push(format!("{field} back"));
                continue;
            }
            let text = match &kind {
                Some((kind, _)) => self.value_of(kind, &field, value)?,
                None => self.own_value(&field, value)?,
            };
            self.document.write_field(id, of, &key, text)?;
            said.push(field);
        }
        Ok(said)
    }

    /// Where a field is: the place of its component among the entity's own, the field's name in it, and the component's kind and
    /// name. No kind means that the field is one of the entity itself.
    #[expect(clippy::type_complexity, reason = "it is taken apart where it is asked for")]
    fn place_of_field(&self, id: usize, component: Option<&str>, name: &str) -> Result<(Option<usize>, String, Option<(String, String)>), String> {
        let node = &self.document.entities[id];
        let given = node.base.as_deref().map(|base| self.given(base)).transpose()?.unwrap_or_default();
        let is_it = |wanted: &str, kind: &str, own: &str| own == wanted || kind == wanted || last_word(kind) == wanted;
        if let Some(wanted) = component {
            if let Some(it) = given.iter().find(|it| is_it(wanted, &it.kind, &it.name)).filter(|_| !node.components.iter().any(|own| is_it(wanted, &own.kind, &own.name))) {
                return Ok((None, name.to_owned(), Some((it.kind.clone(), it.name.clone()))));
            }
            let at = self.own_component(id, wanted)?;
            let own = &node.components[at];
            return Ok((Some(at), name.to_owned(), Some((own.kind.clone(), own.name.clone()))));
        }
        if self.is_own_field(name) {
            return Ok((None, name.to_owned(), None));
        }
        // `bulb.intensity`, as the file of a copy has it.
        if let Some((first, rest)) = name.split_once('.')
            && (node.components.iter().any(|own| own.name == first) || given.iter().any(|it| it.name == first))
        {
            return self.place_of_field(id, Some(first), rest);
        }
        let has = |kind: &str| match schema3d::all_fields(kind) {
            Some(fields) => fields.iter().any(|field| field.name == name),
            None => self.project().scripts.iter().any(|script| script.name == last_word(kind) && script.fields.iter().any(|field| field.is_given && field.name == name)),
        };
        let mut found: Vec<&str> = node.components.iter().filter(|own| has(&own.kind)).map(|own| &*own.name).collect();
        found.extend(given.iter().filter(|it| has(&it.kind)).map(|it| &*it.name));
        found.dedup();
        match found.as_slice() {
            [one] => self.place_of_field(id, Some(one), name),
            [] => {
                let kinds = node.components.iter().map(|own| own.kind.as_str()).chain(given.iter().map(|it| it.kind.as_str()));
                let kinds: Vec<&str> = kinds.collect();
                let has = if kinds.is_empty() { "It has no component.".to_owned() } else { format!("It has {}.", kinds.join(", ")) };
                Err(format!("{} has no field {name}, and none of its components has one. {has}", node.name))
            }
            several => Err(format!("Several components of {} have a field {name}. Say which one with component: {}.", node.name, several.join(", "))),
        }
    }

    /// Whether a field belongs to an entity itself.
    fn is_own_field(&self, name: &str) -> bool {
        let flat = ["size", "origin", "layer"];
        matches!(name, "position" | "rotation" | "scale" | "enabled" | "locked" | "tags")
            || if self.is_3d() { name == LOADING } else { flat.contains(&name) }
    }

    fn own_value(&self, name: &str, value: &Value) -> Result<String, String> {
        use horizon::assets2d::PropertyKind::{Bool, Int, Vec2, Vec3};
        let written = match name {
            "tags" => Takes::Words.written(value, ""),
            "enabled" | "locked" => Takes::Engine(Bool).written(value, "true"),
            LOADING => {
                let word = value.as_str().and_then(Loading::of_name);
                word.map(|loading| loading.name().to_owned()).ok_or_else(|| "auto, always or near".to_owned())
            }
            "layer" => Takes::Engine(Int).written(value, "0"),
            "rotation" if !self.is_3d() => Takes::Engine(horizon::assets2d::PropertyKind::Angle).written(value, "0deg"),
            "origin" => value.as_str().map(str::to_owned).ok_or_else(|| "a word such as center".to_owned()),
            _ if self.is_3d() => Takes::Engine(Vec3).written(value, ""),
            _ => Takes::Engine(Vec2).written(value, ""),
        };
        written.map_err(|what| format!("{name} takes {what}, and {value} isn't that."))
    }

    // -- surfaces, markers and the environment ----------------------------------------------

    /// Gives an entity a surface: a word of a block, the pictures of a material, or fields.
    fn cover(&mut self, id: usize, step: &Step) -> Result<String, String> {
        if !self.is_3d() {
            return Err("Materials belong to 3D. In 2D set the texture and color of the Sprite2D.".to_owned());
        }
        let kinds = |scene: &Self| -> Vec<String> {
            let node = &scene.document.entities[id];
            let given = node.base.as_deref().and_then(|base| scene.given(base).ok()).unwrap_or_default();
            node.components.iter().map(|own| own.kind.clone()).chain(given.into_iter().map(|it| it.kind)).collect()
        };
        let is_block = kinds(self).iter().any(|kind| kind == BLOCK);
        let mut said = Vec::new();
        if let Some(material) = step.material.as_deref().map(str::trim).filter(|material| !material.is_empty()) {
            let word = schema3d::choices(BLOCK, "material").filter(|_| is_block).is_some_and(|words| words.contains(&material));
            if word {
                self.set_fields(id, Some(BLOCK), &Map::from_iter([("material".to_owned(), Value::from(material))]))?;
            } else {
                let maps = self.maps(material)?;
                let maps: Vec<(&str, String)> = maps.iter().map(|(field, path)| (*field, quoted(path))).collect();
                match step.slot.as_deref() {
                    Some(slot) => {
                        let mut fields: Vec<(&str, &str)> = maps.iter().map(|(field, path)| (*field, path.as_str())).collect();
                        let name = quoted(slot);
                        self.forget_slot(id, slot)?;
                        fields.insert(0, ("slot", &name));
                        self.document.add_component_with_fields(id, MATERIAL, &fields)?;
                    }
                    None => self.document.cover(id, &maps, is_block)?,
                }
            }
            said.push(material.to_owned());
        }
        if !step.fields.is_empty() {
            let fields = self.fields_of(MATERIAL, &step.fields)?;
            let at = self.material_of(id, step.slot.as_deref());
            match at {
                Some(at) => self.document.write_fields(id, Some(at), fields)?,
                None => {
                    let slot = step.slot.as_deref().map(quoted);
                    let fields = slot.iter().map(|slot| ("slot", slot.as_str())).chain(fields.iter().map(|(name, value)| (name.as_str(), value.as_str()))).collect::<Vec<_>>();
                    self.document.add_component_with_fields(id, MATERIAL, &fields)?;
                }
            }
            said.push("its own material".to_owned());
        }
        if said.is_empty() {
            return Err("Which one? Give material, or fields of a Material3D.".to_owned());
        }
        Ok(said.join(" and "))
    }

    /// The material of an entity that is for a slot of its model.
    fn material_of(&self, id: usize, slot: Option<&str>) -> Option<usize> {
        let node = &self.document.entities[id];
        node.components.iter().position(|component| {
            let own = super::field_value(&component.fields, &self.document.source, &["slot"]).unwrap_or("\"\"");
            component.kind == MATERIAL && own.trim_matches('"') == slot.unwrap_or_default()
        })
    }

    fn forget_slot(&mut self, id: usize, slot: &str) -> Result<(), String> {
        match self.material_of(id, Some(slot)) {
            Some(at) => self.document.write_all(vec![(id, Write::NoComponent(at))], true),
            None => Ok(()),
        }
    }

    /// The pictures of a surface, by one of them, each with its field and its path in the project.
    fn maps(&self, material: &str) -> Result<Vec<(&'static str, String)>, String> {
        let files = horizon_agent::files::below(&self.root);
        let shown = |path: &Path| path.strip_prefix(&self.root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        let wanted = material.replace('\\', "/").to_lowercase();
        let is_it = |path: &&PathBuf| {
            let name = shown(path).to_lowercase();
            name == wanted || name.ends_with(&format!("/{wanted}")) || name.rsplit('/').next().is_some_and(|file| file.starts_with(&wanted))
        };
        let mut found: Vec<_> = files.iter().filter(is_it).filter(|path| !maps_of(path, &files).0.is_empty()).collect();
        found.sort_by_key(|path| shown(path).len());
        let Some(first) = found.first() else {
            let words = schema3d::choices(BLOCK, "material").unwrap_or_default().join(", ");
            return Err(format!("There is no texture {material} in the project. assets with kind material lists them. A PrototypeBlock3D also takes one of {words}."));
        };
        Ok(maps_of(first, &files).0.into_iter().map(|(field, path)| (field, shown(&path))).collect())
    }

    /// A place with a component that the project's scripts call a marker.
    fn add_marker(&mut self, step: &Step) -> Result<String, String> {
        let wanted = step.component.as_deref().or(step.name.as_deref()).ok_or("Which marker? Give its kind as component.")?;
        let project = self.project();
        let asts = project.texts.iter().map(|text| hidl_syntax::parse(text, Default::default()).ast);
        let kinds: Vec<(String, Shape)> = asts.flat_map(|ast| markers::kinds(&ast, &project.enums)).map(|kind| (kind.name, kind.marker.shape)).collect();
        let Some((kind, shape)) = kinds.iter().find(|(name, _)| name == wanted).cloned() else {
            let names: Vec<&str> = kinds.iter().map(|(name, _)| name.as_str()).collect();
            let there = if names.is_empty() {
                "The project has none yet. A component with @marker(icon: person, color: 0x5AA9E6, shape: figure) in a script makes one.".to_owned()
            } else {
                format!("There are {}.", names.join(", "))
            };
            return Err(format!("There is no marker {wanted}. {there}"));
        };
        let mut parts: Vec<(String, Fields)> = vec![(kind.clone(), self.fields_of(&kind, &step.fields)?)];
        if shape == Shape::Volume {
            let fields = [("shape", "box"), ("size", "(4, 2, 4)"), ("offset", "(0, 1, 0)"), ("sensor", "true")];
            parts.push(("Collider3D".to_owned(), fields.map(|(name, value)| (name.to_owned(), value.to_owned())).into()));
        }
        for (kind, fields) in &step.components {
            self.check_kind(kind)?;
            let fields = self.fields_of(kind, fields.as_object().ok_or_else(|| format!("The fields of {kind} are an object."))?)?;
            match parts.iter_mut().find(|(known, _)| known == kind) {
                Some((_, known)) => {
                    known.retain(|(name, _)| !fields.iter().any(|(new, _)| new == name));
                    known.extend(fields);
                }
                None => parts.push((kind.clone(), fields)),
            }
        }
        // A behaviour that wants just what the marker has belongs to it.
        let there: Vec<(String, String)> = parts.iter().map(|(kind, _)| (instance_name(kind, &[]), kind.clone())).collect();
        let belongs = |script: &&super::super::document::Script| {
            let needs_nothing = script.target.is_none() && script.fields.iter().all(|field| !field.is_needed);
            needs_nothing && script.expects.iter().any(|(_, ty)| *ty == kind) && script.expects.iter().all(|part| there.contains(part))
        };
        let rules: Vec<(String, Fields)> = self.project().scripts.iter().filter(belongs).map(|script| (script.name.clone(), Vec::new())).collect();
        parts.extend(rules.into_iter().filter(|(rule, _)| !there.iter().any(|(_, kind)| kind == rule)));
        let parent = step.parent.as_deref().map(|parent| self.at(parent)).transpose()?;
        let name = step.name.clone().unwrap_or_else(|| kind.clone());
        let plain = Step { fields: Map::new(), component: None, ..step.clone() };
        self.make(&name, parent, &plain, None, parts)
    }

    /// Weather, light of the sky, fog and the look of the camera, which one entity of the scene has.
    fn environment(&mut self, step: &Step) -> Result<(), String> {
        if !self.is_3d() {
            return Err("Only 3D scenes have an environment. In 2D add a RenderPipeline2D and Light2D.".to_owned());
        }
        if let Some(weather) = &step.name {
            let known = || WEATHERS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
            environment3d::add_weather(&mut self.document, weather).ok_or_else(|| format!("There is no weather {weather}. There are {}.", known()))??;
        }
        if environment3d::entity(&self.document).is_none() {
            self.document.create_with("Environment", Vec3::ZERO, None, &[(ENVIRONMENT, vec![])])?;
        }
        let id = environment3d::entity(&self.document).ok_or("The environment can't be found.")?;
        if step.fields.is_empty() && step.name.is_none() {
            return Err("What of it? Give fields such as {\"fog\": {\"density\": 0.02}}.".to_owned());
        }
        self.set_fields(id, Some(ENVIRONMENT), &step.fields).map(drop)
    }
}

fn sentence(why: &str) -> String {
    if why.ends_with(['.', '?', '!']) { why.to_owned() } else { format!("{why}.") }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::{YARD, project};
    use super::*;

    fn steps(value: Value) -> Vec<Step> {
        serde_json::from_value(value).expect("steps")
    }

    /// The scene after some steps, which all have to be written as `hidl fmt` has it.
    fn after(source: &str, value: Value) -> (Edited, Scene, tempfile::TempDir) {
        let (folder, mut scene) = project(source);
        let edited = scene.change(&steps(value)).unwrap_or_else(|why| panic!("{why}"));
        (edited, scene, folder)
    }

    fn refused(value: Value) -> String {
        let (_folder, mut scene) = project(YARD);
        let why = scene.change(&steps(value)).expect_err("it can't be done");
        assert_eq!(scene.text(), YARD, "half of it was done");
        why
    }

    #[test]
    fn replace_can_change_two_models_or_use_a_prefab_and_reports_lost_overrides() {
        let source = "scene 3d\n\nentity Lamp: prefabs.lamp {\n    position: (2, 1, 0),\n    bulb.intensity: 400,\n}\n\nentity Stand {}\n";
        let (folder, mut scene) = project(source);
        std::fs::write(folder.path().join("post.obj"), "o Post\n").unwrap();
        let edited = scene.change(&steps(json!([
            { "do": "replace", "entities": ["Lamp", "Stand"], "fields": { "model": "post" } },
            { "do": "replace", "entity": "Stand", "prefab": "lamp" },
        ]))).unwrap();
        assert_eq!(edited.placed, ["Lamp", "Stand", "Stand"]);
        assert!(edited.done[0].contains("Lamp.bulb.intensity"), "{:?}", edited.done);
        assert_eq!(scene.world_of(scene.at("Lamp").unwrap()), Vec3::new(2.0, 1.0, 0.0));
        assert!(scene.text().contains("asset: \"post.obj\""));
        assert!(scene.text().contains("entity Stand: prefabs.lamp"));
        assert!(refused(json!([{ "do": "replace", "entity": "Ground", "prefab": "lamp", "fields": { "model": "post" } }])).contains("either prefab"));
    }

    #[test]
    fn a_named_tube_attachment_adds_its_path_once() {
        let (_, scene, _folder) = after(YARD, json!([
            {"do": "add", "name": "Bridge"},
            {"do": "attach", "entity": "Bridge", "component": "Tube3D", "name": "cable", "fields": {"radius": 0.035}},
            {"do": "attach", "entity": "Bridge", "component": "Tube3D", "name": "pipe"},
            {"do": "add", "name": "Railway"},
            {"do": "attach", "entity": "Railway", "component": "PathMesh3D", "name": "rails", "fields": {"model": "rails.glb"}}
        ]));
        assert_eq!(scene.text().matches("Path3D").count(), 2, "{}", scene.text());
        assert!(scene.text().contains("PathMesh3D rails"), "{}", scene.text());
        assert!(scene.text().contains("Tube3D cable") && scene.text().contains("Tube3D pipe"), "{}", scene.text());
    }

    #[test]
    fn hair_is_set_by_the_names_that_the_inspector_has() {
        let attach = json!({ "do": "attach", "entity": "Ground", "component": "Hair3D", "fields": { "groom": "models/figure.groom", "wave": 0.4 } });
        let set = json!({ "do": "set", "entity": "Ground", "component": "Hair3D", "fields": { "length": 0.8, "color": "0x102030", "fringe": { "density": 1.4, "length": 0.6 }, "tail": { "length": 0.5 } } });
        let (_, scene, _folder) = after(YARD, json!([attach.clone(), set]));
        let text: String = scene.text().split_whitespace().collect::<Vec<_>>().join(" ");
        for wanted in ["wave: 0.4", "length: 0.8", "color: 0x102030", "density: 1.4", "tail: { length: 0.5, }"] {
            assert!(text.contains(wanted), "{wanted} in {text}");
        }
        let why = refused(json!([attach, { "do": "set", "entity": "Ground", "component": "Hair3D", "fields": { "fringe": { "colour": 1 } } }]));
        assert!(why.contains("no field"), "{why}");
    }

    #[test]
    fn a_cut_command_stages_model_space_points_and_rejects_a_managed_path() {
        let step = json!({ "do": "cut_region", "entity": "Ground", "fields": { "shape": "stroke", "points": [[0, 0, 0], [1, 2, 3]], "size": [0.2, 0.2, 0.2] } });
        let (edited, scene, folder) = after(YARD, json!([step.clone()]));
        assert_eq!(edited.cut, ["Ground"]);
        assert!(scene.text().contains("points: [(0, 0, 0), (1, 2, 3)]"));
        assert!(!folder.path().join("ruins").exists());
        let why = refused(json!([step, { "do": "cut_region", "entity": "Ground", "fields": { "center": [0, 0, 1], "baked": "models/ground.glb" } }]));
        assert!(why.contains("cut tool sets model and baked"), "{why}");
    }

    #[test]
    fn a_ruin_command_stages_recipe_fields_and_rejects_managed_paths() {
        let step = json!({ "do": "ruin", "entity": "Ground", "fields": { "amount": 0.65, "missing": 0.55, "lean": 0.3, "seed": 12, "kinds": ["Moss", "Grass"] } });
        let (edited, scene, folder) = after(YARD, json!([step.clone()]));
        assert_eq!(edited.ruin, [("Ground".to_owned(), "Moss, Grass".to_owned())]);
        assert!(scene.text().contains("Ruin3D ruin"), "{}", scene.text());
        assert!(scene.text().contains("amount: 0.65"), "{}", scene.text());
        assert!(scene.text().contains("seed: 12"), "{}", scene.text());
        assert!(!folder.path().join("ruins").exists());
        let why = refused(json!([step, { "do": "ruin", "entity": "Ground", "fields": { "baked": "ruins/ground.glb" } }]));
        assert!(why.contains("ruin tool sets model and baked"), "{why}");
        let bad_kind = refused(json!([{ "do": "ruin", "entity": "Ground", "fields": { "kinds": "Fern" } }]));
        assert!(bad_kind.contains("Unknown growth kind") && bad_kind.contains("Moss"), "{bad_kind}");
        let non_text = refused(json!([{ "do": "ruin", "entity": "Ground", "fields": { "kinds": ["Moss", 42] } }]));
        assert!(non_text.contains("growth kind names") && non_text.contains("Grass"), "{non_text}");
    }

    #[test]
    fn a_ruin_command_without_kinds_keeps_the_growth_of_the_ruin() {
        let again = json!({ "do": "ruin", "entity": "Wall", "fields": { "amount": 0.4 } });
        let kinds = |source: &str, steps| after(source, steps).0.ruin;
        let wall = |parts: &str| format!("scene 3d\nentity Wall {{ PrototypeBlock3D block {{ size: (3, 2, 0.3) }} {parts} }}\n");
        let is = |names: &str| [("Wall".to_owned(), names.to_owned())];
        assert_eq!(kinds(&wall(""), json!([again.clone()])), is("Moss, Grass"));
        let ivy = wall("Ruin3D ruin { amount: 0.7 } Growth3D ruin_ivy { amount: 0.5 }");
        assert_eq!(kinds(&ivy, json!([again.clone()])), is("Ivy"));
        let first = json!({ "do": "ruin", "entity": "Wall", "fields": { "kinds": "Lichen" } });
        assert_eq!(kinds(&wall(""), json!([first, again])), is("Lichen"));
    }

    #[test]
    fn one_step_makes_a_row_a_ring_or_a_mirrored_copy() {
        let crate_at = |x: f32| json!({ "do": "add", "name": "Crate", "position": [x, 0, 0], "component": "PrototypeBlock3D" });
        let (edited, scene, _folder) = after(
            YARD,
            json!([
                crate_at(1.0),
                { "do": "copy", "entity": "Crate", "count": 4, "step": [0, 0, 2.5], "on_ground": true },
                { "do": "copy", "entity": "Crate", "mirror": "x", "around": [0, 0, 0] },
            ]),
        );
        assert_eq!(edited.done[1], "made 3 copies of 1 entity: Crate2, Crate3, Crate4");
        let lands = |path: &str| Lands { path: path.to_owned(), on: vec![] };
        assert_eq!(edited.on_ground, ["Crate2", "Crate3", "Crate4"].map(lands));
        assert_eq!(edited.placed, ["Crate", "Crate2", "Crate3", "Crate4", "Crate5"]);
        let at = |name: &str| scene.world_of(scene.at(name).unwrap());
        assert!(at("Crate4").distance(Vec3::new(1.0, 0.0, 7.5)) < 1e-3 && at("Crate5").distance(Vec3::NEG_X) < 1e-3, "{}", scene.text());

        let (_, scene, _folder) = after(YARD, json!([crate_at(4.0), { "do": "copy", "entity": "Crate", "count": 4, "around": [0, 0, 0] }]));
        let sum: Vec3 = ["Crate", "Crate2", "Crate3", "Crate4"].iter().map(|name| scene.world_of(scene.at(name).unwrap())).sum();
        assert!(sum.length() < 1e-3, "{}", scene.text());

        assert!(refused(json!([{ "do": "copy", "entity": "Ground", "count": 3 }])).contains("either step"));
        assert!(refused(json!([{ "do": "copy", "entity": "Ground", "mirror": "x" }])).contains("Where is the mirror"));
        assert!(refused(json!([{ "do": "copy", "entity": "Ground", "count": 5000, "step": [1, 0, 0] }])).contains("from 2 to 1000"));
    }

    #[test]
    fn entities_are_copied_out_of_another_scene() {
        let (folder, mut scene) = project(YARD);
        std::fs::write(folder.path().join("Other.scene.hor"), "scene 3d\n\nentity Camp {\n    position: (5, 0, 5),\n\n    entity Fire {\n        position: (1, 0, 0),\n        OmniLight3D light {},\n    }\n}\n").unwrap();
        let copy = |name: &str, from: &str| steps(json!([{ "do": "copy", "from": from, "entity": name, "position": [20, 0, 0] }]));
        let edited = scene.change(&copy("Camp", "Other.scene.hor")).unwrap();
        assert_eq!(edited.done, ["copied 1 entity from Other.scene.hor to Camp"]);
        assert!(scene.world_of(scene.at("Camp/Fire").unwrap()).distance(Vec3::new(21.0, 0.0, 0.0)) < 1e-3, "{}", scene.text());
        for outside in ["../Other.scene.hor", "C:/Other.scene.hor"] {
            assert!(scene.change(&copy("Camp", outside)).unwrap_err().contains("of this project"), "{outside}");
        }
        assert!(scene.change(&copy("Tent", "Other.scene.hor")).is_err());
    }

    #[test]
    fn things_are_added_at_a_place_of_the_world() {
        let (edited, scene, _folder) = after(
            YARD,
            json!([
                { "do": "add", "prefab": "lamp", "parent": "Lamps", "position": [12, 0, 7], "rotation": [0, 90, 0], "tags": ["night"] },
                { "do": "add", "name": "Crate", "position": [1, 1, 2], "components": { "PrototypeBlock3D": { "size": [1, 1, 1], "material": "wood" }, "RigidBody3D": {} } },
                { "do": "add", "component": "OmniLight3D", "fields": { "color": "#ffcc88", "range": 6 }, "position": [0, 3, 0], "on_ground": true },
            ]),
        );
        assert_eq!(edited.done, ["added Lamps/Lamp2", "added Crate", "added OmniLight"]);
        assert_eq!(edited.on_ground, [Lands { path: "OmniLight".to_owned(), on: vec![] }]);
        let text = scene.text();
        assert!(text.contains("entity Lamp2: prefabs.lamp {\n        position: (2, 0, 7),\n        rotation: (0, 90, 0),\n        tags: [night],\n    }"), "{text}");
        assert!(text.contains("PrototypeBlock3D prototypeBlock3D {\n        material: \"wood\",\n        size: (1, 1, 1),\n    },\n    RigidBody3D rigidBody3D {},"), "{text}");
        assert!(text.contains("color: 0xffcc88,\n        range: 6,"), "{text}");
    }

    #[test]
    fn fields_go_where_they_belong() {
        let (edited, scene, _folder) = after(
            YARD,
            json!([
                { "do": "set", "entities": ["Lamps/Lamp", "Lamps/Lamp#1"], "fields": { "intensity": 500 } },
                { "do": "set", "entity": "Ground", "component": "PrototypeBlock3D", "fields": { "size": [60, 1, 60] } },
                { "do": "set", "entity": "Ground", "fields": { "enabled": false }, "position": [0, -1, 0] },
                { "do": "attach", "entity": "Ground", "component": "Door", "fields": { "speed": 3 } },
            ]),
        );
        assert_eq!(edited.done[0], "set intensity of Lamps/Lamp, Lamps/Lamp#1");
        let text = scene.text();
        assert_eq!(text.matches("bulb.intensity: 500").count(), 2, "{text}");
        assert!(text.contains("size: (60, 1, 60)") && text.contains("enabled: false") && text.contains("position: (0, -1, 0)"), "{text}");
        assert!(text.contains("Door door {\n        speed: 3,\n    }"), "{text}");
        // The wear of a material is a list of blocks.
        let mut scene = scene;
        let wear = json!({ "wear": { "amount": 0.5, "effects": [{ "effect": "scratches", "preset": "old" }, { "effect": "dust", "amount": 0.3 }] } });
        scene.change(&steps(json!([{ "do": "material", "entity": "Ground", "fields": wear }]))).expect("worn");
        let text = scene.text();
        assert!(
            text.contains("wear: {") && text.contains("amount: 0.5,")
                && text.contains("[{ effect: scratches, preset: old }, { effect: dust, amount: 0.3 }]"),
            "{text}"
        );
        // What was set on a copy goes back to what the prefab says.
        scene.change(&steps(json!([{ "do": "set", "entity": "Lamps/Lamp", "fields": { "intensity": null } }]))).expect("taken away");
        assert_eq!(scene.text().matches("bulb.intensity: 500").count(), 1);
    }

    #[test]
    fn things_move_copy_and_go_into_groups() {
        let (edited, scene, _folder) = after(
            YARD,
            json!([
                { "do": "copy", "entity": "Ground", "name": "Roof", "position": [0, 5, 0] },
                { "do": "move", "entities": ["Ground", "Roof"], "position": [10, 0, 0] },
                { "do": "group", "entities": ["Ground", "Roof"], "name": "House" },
                { "do": "remove", "entities": ["Lamps/Lamp#3", "Lamps/Lamp#4"] },
                { "do": "rename", "entity": "Lamps", "name": "Lights" },
                { "do": "detach", "entity": "House/Roof", "component": "PrototypeBlock3D" },
            ]),
        );
        assert_eq!(edited.done[0], "copied Ground to Roof");
        assert_eq!(edited.done[2], "put 2 entities into House");
        let tree = scene.tree(None, 2, 80).expect("a tree");
        assert!(tree.contains("House (10, 0, 0)\n    Ground [PrototypeBlock3D] (0, 0, 0)\n    Roof (0, 5, 0)"), "{tree}");
        assert!(tree.contains("Lights (10, 0, 0)") && tree.contains("Lamp#2") && !tree.contains("Lamp#3"), "{tree}");
    }

    #[test]
    fn a_step_that_fails_says_why_and_takes_the_others_back() {
        let first = json!({ "do": "remove", "entity": "Ground" });
        let with = |step: Value| refused(json!([first.clone(), step]));
        assert!(with(json!({ "do": "set", "entity": "Lamps/Lamp", "fields": { "intenstiy": 5 } })).starts_with("Step 2 of 2 failed, so nothing was changed. Lamp has no field intenstiy"));
        let why = with(json!({ "do": "set", "entity": "Lamps/Lamp", "component": "bulb", "fields": { "intenstiy": 5 } }));
        assert!(why.contains("OmniLight3D has no field intenstiy. Near it: intensity"), "{why}");
        assert!(with(json!({ "do": "add", "prefab": "lapm" })).contains("Near it: lamp."));
        assert!(with(json!({ "do": "add", "component": "OmniLight2D" })).contains("There is no component OmniLight2D"));
        assert!(with(json!({ "do": "add", "component": "Collider2D" })).contains("Collider3D is the one for 3D."));
        for &kind in schema::NOT_YET {
            assert!(with(json!({ "do": "add", "component": kind })).contains(&format!("`{kind}` isn't supported by the engine yet.")));
        }
        assert!(with(json!({ "do": "detach", "entity": "Lamps/Lamp", "component": "OmniLight3D" })).contains("comes from the prefab"));
        assert!(with(json!({ "do": "rename", "entity": "Lamps/Lamp", "name": "Lamp" })).contains("already"));
        assert!(with(json!({ "do": "add", "component": "Door", "fields": { "speed": "fast" } })).contains("speed of Door takes a number"));
        assert!(with(json!({ "do": "add", "position": [1, 2] })).contains("position is three numbers"));
        assert!(serde_json::from_value::<Vec<Step>>(json!([{ "do": "add", "positon": [1, 2, 3] }])).is_err());
    }

    #[test]
    fn a_scene_has_one_environment() {
        let (_, scene, _folder) = after(
            YARD,
            json!([
                { "do": "environment", "name": "Rain" },
                { "do": "environment", "fields": { "fog": { "density": 0.02 }, "exposure.ev": null } },
            ]),
        );
        let text = scene.text();
        assert_eq!(text.matches("Environment3D").count(), 1, "{text}");
        assert!(text.contains("rain: 0.6") && text.contains("density: 0.02"), "{text}");
    }

    #[test]
    fn a_layer_has_a_name_and_a_part_of_the_mask_of_its_own() {
        const LAND: &str = "scene 3d\nentity Land {\n    Terrain3D ground { size: (32, 32) },\n    TerrainLayer3D grass {},\n}\n";
        let layer = |name: &str| json!({ "do": "attach", "entity": "Land", "component": "TerrainLayer3D", "name": name, "fields": { "slope_min": 30 } });
        let (edited, mut scene, _folder) = after(LAND, json!([layer("rock"), layer("cliff")]));
        assert_eq!(edited.done, ["gave Land TerrainLayer3D rock on green", "gave Land TerrainLayer3D cliff on blue"]);
        assert!(scene.text().contains("TerrainLayer3D rock {\n        paint: green,\n        slope_min: 30deg,"), "{}", scene.text());
        assert!(scene.change(&steps(json!([layer("rock")]))).expect_err("twice").contains("already"));
        assert!(scene.change(&steps(json!([layer("snow"), layer("sand")]))).expect_err("a fifth one").contains("which is the most"));
        assert!(scene.change(&steps(json!([layer("wet sand")]))).expect_err("two words").contains("can't be the name"));
    }

    #[test]
    fn a_marker_brings_what_belongs_to_it() {
        let (folder, mut scene) = project(YARD);
        let script = "@marker(icon: danger, color: 0xE8655F, shape: volume)\ncomponent KillZone {\n    harm: int = 1,\n}\n\nbehaviour Kills {\n    expects { killZone: KillZone }\n}\n";
        std::fs::write(folder.path().join("scripts/Kill.hor"), script).expect("written");
        let done = scene.change(&steps(json!([{ "do": "marker", "component": "KillZone", "fields": { "harm": 5 }, "position": [3, 0, 0], "components": { "Collider3D": { "size": [9, 2, 9] } } }])));
        assert_eq!(done.expect("a marker").done, ["added the marker KillZone"]);
        let text = scene.text();
        assert!(text.contains("harm: 5") && text.contains("size: (9, 2, 9)") && text.contains("sensor: true") && text.contains("Kills kills {}"), "{text}");
        let why = scene.change(&steps(json!([{ "do": "marker", "component": "Spawn" }]))).expect_err("there is none");
        assert!(why.contains("There are KillZone."), "{why}");
    }
}
