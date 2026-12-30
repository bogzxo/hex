//! The inspector for several chosen entities at once. It shows the lines of the last one chosen as far as all of them
//! have them. What is typed there is written into all of them, and a number that is pulled changes by the same in each,
//! so that five lamps keep their steps in height.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::document::{
    Component, Document, Entity, FileChange, Parts, Write, as_document, field_value, is_place, measure, quoted, unquote,
};
use super::assets_dock::Category;
use super::inspector::{self, Kind, Property, parts};
use super::{EngineWorkspaceView, document, path3d, place_write, prefabs};

/// The prefabs that entities are copies of, each read once.
#[derive(Default)]
pub(super) struct Bases(HashMap<String, Option<(PathBuf, Document)>>);

impl Bases {
    pub fn of(&mut self, doc: &Document, id: usize, root: Option<&Path>) -> Option<&Document> {
        let base = doc.entities[id].base.as_deref()?;
        if !self.0.contains_key(base) {
            let path = root.and_then(|root| prefabs::locate(root, base).ok());
            let read = path.and_then(|path| Some((path.clone(), Document::load(&path).ok()?)));
            self.0.insert(base.to_owned(), read);
        }
        self.0[base].as_ref().map(|(_, prefab)| prefab).filter(|prefab| !prefab.entities.is_empty())
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.0.values().flatten().map(|(path, _)| path.as_path())
    }
}

/// An entity that is chosen beside the last one, and where it has the components of that one. The same component may
/// stand elsewhere in it, so it is found by its kind and by how many of that kind stand before it.
pub(super) struct Other {
    pub id: usize,
    components: Vec<Option<usize>>,
}

pub(super) fn others(doc: &Document, id: usize, also: &[usize]) -> Vec<Other> {
    let own = &doc.entities[id].components;
    let number = |at: usize| own[..at].iter().filter(|component| component.kind == own[at].kind).count();
    let wanted: Vec<_> = own.iter().enumerate().map(|(at, component)| (&*component.kind, number(at))).collect();
    let find = |node: &Entity, (kind, number): (&str, usize)| {
        let same = |(_, component): &(usize, &Component)| component.kind == kind;
        node.components.iter().enumerate().filter(same).nth(number).map(|(at, _)| at)
    };
    let other = |other: &usize| {
        let node = doc.entities.get(*other).filter(|_| *other != id)?;
        Some(Other { id: *other, components: wanted.iter().map(|wanted| find(node, *wanted)).collect() })
    };
    also.iter().filter_map(other).collect()
}

impl Other {
    /// Where it has a component of the last one chosen.
    pub fn component(&self, at: usize) -> Option<usize> {
        self.components.get(at).copied().flatten()
    }

    /// The component a field of entity `id` is in here, `Some(None)` for a field of the entity itself. `None` when it
    /// has no such field.
    fn place(&self, doc: &Document, id: usize, property: &Property) -> Option<Option<usize>> {
        if let Some(at) = property.component {
            return self.component(at).map(Some);
        }
        let (node, own) = (&doc.entities[self.id], &doc.entities[id]);
        match property.key.split_once('.') {
            // A value over the one of the prefab. One that has the component itself doesn't take it from there.
            Some((name, _)) => {
                let copies = node.base.is_some() && node.base == own.base;
                (copies && !node.components.iter().any(|component| component.name == name)).then_some(None)
            }
            // Two with one name can't be told apart.
            None => (&*property.key != "name").then_some(None),
        }
    }

    fn field(&self, doc: &Document, id: usize, property: &Property) -> Option<Property> {
        let component = self.place(doc, id, property)?;
        Some(Property { component, ..property.clone() })
    }
}

fn is_same(a: &str, b: &str) -> bool {
    a == b || matches!((measure(a), measure(b)), (Some(a), Some(b)) if a == b)
}

/// Which numbers of a field differ, a bit for each. A field with one value has the first bit.
fn differing(kind: Kind, a: &str, b: &str) -> u8 {
    let Some(count) = kind.axes() else { return u8::from(!is_same(a, b)) };
    let (mut a, mut b) = (parts(a), parts(b));
    let number = |axis: usize| u8::from(!is_same(a.next().unwrap_or("0"), b.next().unwrap_or("0"))) << axis;
    (0..count).map(number).fold(0, |all, one| all | one)
}

/// A field as the document has it, or as the prefab does, or as it is when nobody says it.
pub(super) fn shown(doc: &Document, id: usize, property: &Property, prefab: Option<&Document>) -> String {
    let own = || field_value(&doc.entities[id].fields, &doc.source, &[&*property.key]).is_some();
    if let Some(prefab) = prefab.filter(|_| property.component.is_none() && !matches!(&*property.key, "position" | "name"))
        && !own()
    {
        if !property.key.contains('.') {
            return inspector::value(prefab, 0, property);
        }
        if let Some(value) = inspector::inherited_from(prefab, property) {
            return value;
        }
    }
    inspector::value(doc, id, property)
}

/// Which numbers of a field differ among the chosen, a bit for each. `raw` is what the last one chosen has. `None` when
/// one of the others has no such field.
pub(super) fn mixed(
    (doc, id, root): (&Document, usize, Option<&Path>),
    property: &Property,
    raw: &str,
    others: &[Other],
    bases: &mut Bases,
) -> Option<u8> {
    let node = &doc.entities[id];
    let all = property.kind.axes().map_or(1, |count| (1 << count) - 1);
    let written = |node: &Entity, component: Option<usize>| {
        let fields = component.map_or(&node.fields, |at| &node.components[at].fields);
        field_value(fields, &doc.source, &[&*property.key]).map(str::to_owned)
    };
    let picture = |node: &Entity| {
        node.component("Sprite2D")
            .and_then(|sprite| field_value(&sprite.fields, &doc.source, &["asset"]))
            .map(str::to_owned)
    };
    let own = written(node, property.component);
    let mut found = 0;
    for other in others {
        let component = other.place(doc, id, property)?;
        if found == all {
            continue;
        }
        let that = &doc.entities[other.id];
        let theirs = written(that, component);
        // As large as its picture, which the file doesn't say.
        let plain = theirs.is_none() && property.component.is_none() && &*property.key == "size" && !doc.is_3d();
        if own == theirs && node.base == that.base {
            if plain && picture(node) != picture(that) {
                found = all;
            }
            // How metallic a sprite is without a value depends on its map.
            if own.is_some() || &*property.key != "metallic" {
                continue;
            }
        }
        let property = Property { component, ..property.clone() };
        found |= differing(property.kind, raw, &shown(doc, other.id, &property, bases.of(doc, other.id, root)));
    }
    Some(found)
}

/// How many are chosen, and their names.
pub(super) fn heading(doc: &Document, id: usize, others: &[Other]) -> (Rc<str>, Rc<str>) {
    const NAMED: usize = 12;
    let ids = others.iter().map(|other| other.id).chain([id]);
    let mut names: Vec<_> = ids.map(|id| doc.entities[id].name.as_str()).collect();
    let count = names.len();
    names.truncate(NAMED);
    let more = if count > NAMED { format!(" and {} more", count - NAMED) } else { String::new() };
    (format!("{count} entities").into(), format!("{}{more}", names.join(", ")).into())
}

/// `raw` with one of its numbers from `value`.
fn with_part(raw: &str, axis: usize, value: &str, count: usize) -> String {
    let mut numbers: Vec<_> = parts(raw).filter(|part| !part.is_empty()).collect();
    numbers.resize(count.max(axis + 1), "0");
    if let Some(number) = parts(value).nth(axis) {
        numbers[axis] = number;
    }
    format!("({})", numbers.join(", "))
}

/// By how much a field that has `raw` changes when it is pulled by `pixels`. Shift is `fine`.
pub(super) fn pull(property: &Property, raw: &str, pixels: f32, fine: bool, solid: bool) -> Option<f32> {
    // Metres are far larger than the pixels of a 2D scene, and degrees lie between.
    if property.kind.axes().is_some() {
        let unit = match &*property.key {
            _ if !solid => 1.0,
            "rotation" => 0.5,
            _ => 0.01,
        };
        return Some(pixels * unit * if fine { 0.1 } else { 1.0 });
    }
    let (value, _) = measure(raw)?;
    Some(if let Some((minimum, maximum)) = property.range {
        pixels * (maximum - minimum) * 0.01
    } else if solid {
        // A lamp has thousands and a roughness has less than one.
        pixels * (value.abs() * 0.01).max(0.01) * if fine { 0.1 } else { 1.0 }
    } else {
        pixels * if fine { 0.025 } else { 0.25 }
    })
}

/// `raw` with one of its numbers larger `by` so much.
pub(super) fn raised(property: &Property, raw: &str, axis: usize, by: f32, solid: bool) -> Option<String> {
    let round = |value: f32, steps: f32| (value * steps).round() / steps;
    if property.kind.axes().is_some() {
        let mut values: Vec<f32> = parts(raw).filter_map(document::number).collect();
        let value = values.get_mut(axis)?;
        *value += by;
        if solid {
            *value = round(*value, 1000.0);
        }
        let values: Vec<_> = values.iter().map(f32::to_string).collect();
        return Some(format!("({})", values.join(", ")));
    }
    let (value, unit) = measure(raw)?;
    let next = match property.range {
        // Who typed a value beyond the slider doesn't lose it at the first touch.
        Some(range) => {
            let next = property.unit.even(f64::from(value + by), [range.0, range.1].map(f64::from), inspector::whole(&property.key)) as f32;
            next.clamp(range.0.min(value), range.1.max(value))
        }
        None if solid => round(value + by, 1000.0),
        None => value + by,
    };
    Some(format!("{next}{unit}"))
}

/// What puts `value`, as a document has it, into a field.
fn write(doc: &Document, id: usize, property: &Property, value: String) -> Result<Write, String> {
    match (property.component, &*property.key) {
        (None, "position" | "rotation" | "scale" | "size" | "origin") => place_write(doc, id, &property.key, &value),
        (component, key) => Ok(Write::Fields(component, vec![(key.to_owned(), value)])),
    }
}

/// Whether a step gave a prefab what a copy of it had. One that made the prefab is another matter, as its file goes with it.
pub(super) fn is_of_a_prefab(changes: &[FileChange]) -> bool {
    let is_there = |change: &FileChange| !change.before.is_empty() && !change.after.is_empty();
    matches!(changes, [change] if is_there(change) && Category::path(&change.path) == Some(Category::Prefabs))
}

impl EngineWorkspaceView {
    /// The other chosen entities that have a field of `id`, each with the field as it is there. None when `id` isn't
    /// the one the inspector shows.
    pub(super) fn others_with(&self, id: usize, property: &Property) -> Vec<(usize, Property)> {
        let also = self.also();
        let is_of_chosen = !also.is_empty() && property.entity.is_none() && self.selected() == Some(id);
        let Some(doc) = self.document.as_ref().filter(|_| is_of_chosen) else {
            return vec![];
        };
        let others = others(doc, id, &also);
        let own = |other: &Other| Some((other.id, self.inspector.as_in(doc, other.id, other.field(doc, id, property)?)));
        others.iter().filter_map(own).collect()
    }

    /// The same with what each of them has there.
    pub(super) fn others_have(&self, id: usize, property: &Property) -> Vec<(usize, Property, String)> {
        let mut bases = Bases::default();
        let others = self.others_with(id, property).into_iter();
        others
            .filter_map(|(id, property)| {
                let value = self.value_of(id, &property, &mut bases)?;
                Some((id, property, value))
            })
            .collect()
    }

    /// What a field has, or would have if nothing is written.
    pub(super) fn value_of(&self, id: usize, property: &Property, bases: &mut Bases) -> Option<String> {
        let doc = self.document.as_ref()?;
        if let Some(value) = self.viewport_drag_value(doc, id, property.component, &property.key) {
            return Some(value);
        }
        let plain_size = (property.component.is_none() && &*property.key == "size")
            .then(|| self.viewport.plain_size(doc, id))
            .flatten();
        let over = || field_value(&doc.entities[id].fields, &doc.source, &[&*property.key]).is_some();
        let inherits = property.component.is_none() && property.key.contains('.') && !over();
        let inherited = inherits
            .then(|| inspector::inherited_from(bases.of(doc, id, self.project.as_deref())?, property))
            .flatten();
        let value = inherited
            .or_else(|| plain_size.map(|size| format!("({}, {})", size.x, size.y)))
            .unwrap_or_else(|| inspector::value(doc, id, property));
        // Numbers that stand in quotes are none to go on from.
        Some(match &property.plain {
            Some(plain) if property.kind.axes().is_some() && value.starts_with('"') => plain.to_string(),
            _ => value,
        })
    }

    /// What was typed as the document has it. `None` for nothing typed where there is nothing yet.
    fn typed_write(&self, id: usize, property: &Property, raw: &str, bases: &mut Bases) -> Result<Option<Write>, String> {
        let Some(doc) = &self.document else { return Ok(None) };
        if property.component.is_none() && matches!(&*property.key, "position" | "rotation" | "scale" | "size" | "origin") {
            return write(doc, id, property, raw.to_owned()).map(Some);
        }
        let now = self.value_of(id, property, bases).unwrap_or_default();
        let raw = match property.kind {
            // Whoever knows the script types `Mood.calm`, which is `calm` in a scene.
            _ if inspector::is_name(property, &now) => match as_document(unquote(raw).trim()) {
                "" if now.is_empty() => return Ok(None),
                "" => now,
                name => name.to_owned(),
            },
            Kind::Text | Kind::Reference => quoted(&unquote(raw)),
            // Who types `60` for `90deg` means degrees.
            Kind::Number | Kind::Bounded => {
                // A script says the unit too, where the scene has none or no number at all.
                let known = [Some(&*now), property.plain.as_deref()].into_iter().flatten();
                let unit = known.filter_map(measure).map(|(_, unit)| unit).find(|unit| !unit.is_empty());
                match (measure(raw), unit) {
                    (Some((_, "")), Some(unit)) => format!("{}{unit}", raw.trim()),
                    _ => raw.to_owned(),
                }
            }
            _ => raw.to_owned(),
        };
        let part = property.component.and_then(|at| doc.entities.get(id)?.components.get(at));
        let color = part.and_then(|part| field_value(&part.fields, &doc.source, &["base_color"]));
        let mut fields = vec![(property.key.to_string(), raw)];
        if &*property.key == "base_color_map"
            && part.is_some_and(|part| part.kind == "TerrainLayer3D")
            && color.is_some_and(|color| document::GROUND_COLORS.contains(&color.trim()))
        {
            fields.push(("base_color".into(), "0xffffff".into()));
        }
        Ok(Some(Write::Fields(property.component, fields)))
    }

    /// Which numbers of a field of `id` aren't the same in all that are chosen, a bit for each.
    pub(super) fn differs(&self, id: usize, property: &Property) -> u8 {
        let others = self.others_with(id, property);
        if others.is_empty() {
            return 0;
        }
        let mut bases = Bases::default();
        let Some(own) = self.value_of(id, property, &mut bases) else { return 0 };
        let mut found = 0;
        for (other, field) in others {
            let theirs = self.value_of(other, &field, &mut bases).unwrap_or_default();
            found |= differing(property.kind, &own, &theirs);
        }
        found
    }

    /// Writes what was typed into the field of all that are chosen, or only the number `part` of it. Returns why it
    /// can't be written, and then none of them has it.
    pub(super) fn write_typed(&mut self, id: usize, property: &Property, raw: &str, part: Option<usize>) -> Option<String> {
        let mut bases = Bases::default();
        let mut writes = vec![];
        let mut fault = None;
        for (at, field) in std::iter::once((id, property.clone())).chain(self.others_with(id, property)) {
            let of_part = part.zip(field.kind.axes()).filter(|_| at != id);
            let own = of_part.and_then(|(axis, count)| {
                Some(with_part(&self.value_of(at, &field, &mut bases)?, axis, raw, count))
            });
            match self.typed_write(at, &field, own.as_deref().unwrap_or(raw), &mut bases) {
                Ok(write) => writes.extend(write.map(|write| (at, write))),
                Err(error) => {
                    fault = Some(error);
                    break;
                }
            }
        }
        if fault.is_none() && writes.is_empty() {
            return None;
        }
        let doc = self.document.as_mut()?;
        let result = fault.map_or_else(|| doc.write_all(writes, true), Err);
        let fault = result.as_ref().err().cloned();
        self.result(result);
        fault
    }

    /// Writes a value into the field of all that are chosen, as part of a drag or as a step of its own.
    pub(super) fn write_everywhere(
        &mut self,
        id: usize,
        property: &Property,
        value: &str,
        record: bool,
    ) -> Result<(), String> {
        let all = std::iter::once((id, property.clone())).chain(self.others_with(id, property));
        let all = all.map(|(id, field)| (id, field, value.to_owned())).collect();
        self.write_each(all, record)
    }

    /// Writes a value of its own into the field of each.
    pub(super) fn write_each(&mut self, values: Vec<(usize, Property, String)>, record: bool) -> Result<(), String> {
        let Some(doc) = &mut self.document else { return Ok(()) };
        let writes = values.into_iter().map(|(id, field, value)| Ok((id, write(doc, id, &field, value)?)));
        let writes = writes.collect::<Result<Vec<_>, String>>()?;
        doc.write_all(writes, record)
    }

    /// Gives all that are chosen a component. One that has it keeps its own.
    pub(super) fn add_everywhere(&mut self, kind: &str) {
        let first = self.first_fields(kind);
        // A model doesn't turn white by it: its own material is what one goes on from.
        let of = |id: usize| if kind == "Material3D" { self.material_of(id) } else { Ok(Some(first.clone())) };
        let writes = added(kind, self.chosen().into_iter().map(|id| (id, of(id))));
        if let Some(doc) = &mut self.document {
            let result = writes.and_then(|writes| doc.write_all(writes, true));
            self.result(result);
        }
    }

    /// Where a script or a component goes, with the components that each entity lacks and it needs beside it. Nothing if it isn't a
    /// script or finds all it needs.
    pub(super) fn places_for_script(&self, kind: &str) -> Option<Vec<(usize, Vec<(String, String)>)>> {
        let doc = self.document.as_ref()?;
        let mut bases = Bases::default();
        let ids = self.chosen().into_iter().filter(|id| doc.entities[*id].component(kind).is_none());
        let places: Vec<_> = ids.map(|id| (id, self.lacking(doc, id, kind, &mut bases))).collect();
        places.iter().any(|(_, parts)| !parts.is_empty()).then_some(places)
    }

    /// What `kind` expects and an entity has neither itself nor from its prefab. A part that is a script may expect more.
    fn lacking(&self, doc: &Document, id: usize, kind: &str, bases: &mut Bases) -> Vec<(String, String)> {
        let of_name = |kind: &str| self.scripts.iter().map(|(script, _)| script).find(|script| script.name == kind);
        let of_engine = self.component_kinds();
        let node = &doc.entities[id];
        let prefab = bases.of(doc, id, self.project.as_deref()).map(|prefab| &prefab.entities[0]);
        let all = node.components.iter().chain(prefab.into_iter().flat_map(|prefab| &prefab.components));
        let mut has: Vec<(String, String)> = all.map(|part| (part.name.clone(), part.kind.clone())).collect();
        // Somebody took these out of a copy.
        has.extend(node.removed_names().map(|name| (name.to_owned(), String::new())));
        let mut parts = Vec::new();
        let mut asks = vec![kind.to_owned()];
        while let Some(kind) = asks.pop() {
            let expects = of_name(&kind).map_or_else(|| path3d::beside(&kind), |script| script.expects.clone());
            for part in &expects {
                let next = of_name(&part.1);
                // One of the kind under another name stays the only one, and the Problems panel says what it should be called.
                let is_there = has.iter().any(|(name, kind)| *name == part.0 || *kind == part.1);
                if !is_there && (next.is_some() || of_engine.contains(&part.1)) {
                    has.push(part.clone());
                    parts.push(part.clone());
                    asks.extend(next.map(|script| script.name.clone()));
                }
            }
        }
        parts
    }

    /// Takes a component of the last one chosen out of all that have it.
    pub(super) fn remove_everywhere(&mut self, component: usize) {
        let (Some(id), also) = (self.selected(), self.also()) else { return };
        let Some(doc) = &mut self.document else { return };
        let others = others(doc, id, &also);
        let theirs = others.iter().filter_map(|other| Some((other.id, Write::NoComponent(other.component(component)?))));
        let writes = std::iter::once((id, Write::NoComponent(component))).chain(theirs).collect();
        let result = doc.write_all(writes, true);
        self.result(result);
    }

    /// Waits for the prefabs of what is chosen if they are being written right now.
    fn wait_for_bases(&mut self) {
        let (Some(doc), Some(root)) = (&self.document, &self.project) else { return };
        let bases: HashSet<_> = self.chosen().into_iter().filter_map(|id| doc.entities[id].base.as_deref()).collect();
        let mut paths = bases.into_iter().filter_map(|base| prefabs::locate(root, base).ok());
        if paths.any(|path| self.saves.is_writing(&path)) {
            self.end_save(Ok(()), true);
        }
    }

    /// Takes a field out of all that are chosen, so that each has the value of the prefab it is a copy of, today's and
    /// every later one.
    pub(super) fn revert_property(&mut self, id: usize, property: &Property) -> Result<(), String> {
        self.wait_for_bases();
        let root = self.project.clone();
        let doc = self.document.as_ref().ok_or("No scene")?;
        if doc.entities[id].base.is_none() {
            return Err("No prefab instance".into());
        }
        let all: Vec<_> = std::iter::once((id, property.clone())).chain(self.others_with(id, property)).collect();
        // The name and the place are written in every copy, so these two get the value.
        if property.component.is_none() && matches!(&*property.key, "position" | "name") {
            let mut bases = Bases::default();
            let mut values = vec![];
            for (at, field) in all {
                if doc.entities[at].base.is_some() {
                    let prefab = bases.of(doc, at, root.as_deref()).ok_or("Can't read the prefab")?;
                    values.push((at, field.clone(), inspector::value(prefab, 0, &field)));
                }
            }
            return self.write_each(values, true);
        }
        let mut origins = Origins::new(root);
        let mut gone = vec![];
        for (at, field) in &all {
            let node = &doc.entities[*at];
            let Some(base) = &node.base else { continue };
            if let Some(own) = field.component
                && !origins.of(base)?.has(&node.components[own])
            {
                if *at == id {
                    return Err("The prefab doesn't have this component".into());
                }
                continue;
            }
            gone.push((*at, field.component, &*field.key));
        }
        self.document.as_mut().ok_or("No scene")?.take_fields_out(&gone)
    }

    /// Writes what a copy changes into its prefab, or only one field of it, and takes it out of the copy, which has it
    /// from the prefab from then on. The copy changes only once the prefab is written. One step back undoes both.
    pub(super) fn apply_changes(&mut self, id: usize, only: Option<&Property>) -> Result<(), String> {
        if self.is_preview() {
            // Stopping it takes the step away that could bring the prefab back.
            return Err("Stop the preview or use Keep Changes before applying".into());
        }
        self.wait_for_bases();
        let chosen = self.chosen();
        let doc = self.document.as_ref().ok_or("No scene")?;
        let base = doc.entities[id].base.clone().ok_or("No prefab instance")?;
        let root = self.project.clone().ok_or("No workspace")?;
        let path = prefabs::locate(&root, &base)?;
        Parts::forget_known();
        let mut prefab = Document::load(&path)?;
        if !prefab.format.prefab() || prefab.entities.is_empty() {
            return Err("The prefab has no editable root".into());
        }
        let before = prefab.source.clone();
        match only {
            None => doc.apply_to_prefab(id, &mut prefab)?,
            Some(field) => {
                let parts = Origins::new(Some(root.clone())).of(&base)?;
                let value = inspector::value(doc, id, field);
                doc.apply_field(id, (field.component, &field.key), value, &mut prefab, &parts)?;
            }
        }
        // Read as it will be, so that a prefab that would hold a copy of itself is never written.
        let after = prefab.source.clone();
        let mut origins = Origins::new(Some(root));
        origins.read.insert(base.clone(), Rc::new(prefab));
        let parts = origins.of(&base)?;
        if after != before {
            self.write_prefab(&path, &before, &after)?;
        }

        let doc = self.document.as_mut().ok_or("No scene")?;
        let scene = doc.source.clone();
        let changed = match only {
            None => doc.leave_to_prefab(id, parts, &chosen),
            Some(field) if field.component.is_none() && is_place(&field.key) => Ok(chosen),
            Some(field) => doc.take_fields_out(&[(id, field.component, &*field.key)]).map(|()| chosen),
        };
        match changed {
            Ok(now) => {
                if after != before {
                    doc.add_file_changes(&scene, vec![FileChange { path, before, after }]);
                }
                self.choose(now);
                Ok(())
            }
            Err(why) => {
                if after != before {
                    self.write_prefab(&path, &after, &before)?;
                }
                Err(why)
            }
        }
    }

    /// Writes the other files that belong to the next step back or forth. What is to be said of them, or why the step
    /// can't be done.
    pub(super) fn step_files(&mut self, redo: bool) -> Result<Option<String>, String> {
        let Some(changes) = self.document.as_ref().and_then(|doc| doc.next_file_changes(redo)) else { return Ok(None) };
        let change = match &*changes {
            [change] if is_of_a_prefab(&changes) => change,
            // A name that has another one in every file goes back in all of them or in none.
            all => return self.write_files(all, redo).map(|()| None),
        };
        let (from, to) = if redo { (&change.before, &change.after) } else { (&change.after, &change.before) };
        if let Err(why) = self.write_prefab(&change.path, from, to) {
            let is_as_it_was = std::fs::read_to_string(&change.path).is_ok_and(|text| text == *from);
            if redo || is_as_it_was {
                return Err(why);
            }
            // The copy gets its values back, so nothing is lost by leaving the newer file alone.
            return Ok(Some(format!("{why} Only the instance was undone.")));
        }
        Ok(None)
    }

    /// Lets all that are chosen follow their prefabs again, as one step.
    pub(super) fn revert_chosen(&mut self) -> Result<(), String> {
        self.wait_for_bases();
        let mut origins = Origins::new(self.project.clone());
        let chosen = self.chosen();
        let doc = self.document.as_mut().ok_or("No scene")?;
        let mut copies = vec![];
        for id in &chosen {
            if let Some(base) = &doc.entities[*id].base {
                copies.push((*id, origins.of(base)?));
            }
        }
        if copies.is_empty() {
            return Err("No prefab instance".into());
        }
        let now = doc.revert_copies(&copies, &chosen)?;
        self.choose(now);
        Ok(())
    }
}

/// What the prefabs of a project give their copies, each file read once.
struct Origins {
    root: Option<PathBuf>,
    read: HashMap<String, Rc<Document>>,
    parts: HashMap<String, Rc<Parts>>,
}

impl Origins {
    fn new(root: Option<PathBuf>) -> Self {
        Self { root, read: HashMap::new(), parts: HashMap::new() }
    }

    fn of(&mut self, base: &str) -> Result<Rc<Parts>, String> {
        if let Some(parts) = self.parts.get(base) {
            return Ok(Rc::clone(parts));
        }
        let (root, read) = (&self.root, &mut self.read);
        let parts = Parts::of(base, &mut |name| {
            if let Some(prefab) = read.get(name) {
                return Ok(Rc::clone(prefab));
            }
            let path = prefabs::locate(root.as_deref().ok_or("No workspace")?, name)?;
            let prefab = Rc::new(Document::load_alone(&path).map_err(|why| format!("Can't read the prefab {name}: {why}"))?);
            read.insert(name.to_owned(), Rc::clone(&prefab));
            Ok(prefab)
        })?;
        let parts = Rc::new(parts);
        self.parts.insert(base.to_owned(), Rc::clone(&parts));
        Ok(parts)
    }
}


/// Gives each of these a component with the fields that are its own. Who can't have one is left out, and why is only said if none can.
fn added(kind: &str, each: impl Iterator<Item = (usize, Result<Option<Vec<(String, String)>>, String>)>) -> Result<Vec<(usize, Write)>, String> {
    let (mut writes, mut fault) = (vec![], None);
    for (id, own) in each {
        match own {
            Ok(own) => writes.push((id, Write::Component(kind.to_owned(), own.unwrap_or_default()))),
            Err(why) => fault = Some(why),
        }
    }
    match fault {
        Some(why) if writes.is_empty() => Err(why),
        _ => Ok(writes),
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use horizon_input::{InputEvent, Key, MouseButton};

    use super::super::Hit;
    use super::super::script_saved_tests::{COMMAND, Shown};
    use super::*;

    const LAMPS: &str = "scene 3d

entity A {
    position: (0, 1, 0),
    OmniLight3D light {
        range: 6,
        energy: 2,
    },
}

entity B {
    position: (4, 2, 0),
    Collider3D wall {},
    OmniLight3D light {
        range: 8,
        energy: 2,
    },
}

entity C {
    position: (8, 3.5, 0),
    OmniLight3D glow {
        energy: 2,
    },
}

entity Stone {
    position: (0, 0, 0),
}
";

    fn view(shown: &mut Shown) -> &mut EngineWorkspaceView {
        let id = shown.id;
        shown.ui.get_mut(id).unwrap()
    }

    /// The last one of `names` has the handles.
    fn chosen(source: &str, names: &[&str]) -> Shown {
        let mut shown = Shown::new(source);
        let entities = &shown.view().document.as_ref().unwrap().entities;
        let at = |name: &&str| entities.iter().position(|node| node.name == **name).unwrap();
        let ids = names.iter().map(at).collect();
        view(&mut shown).choose(ids);
        // What undo goes back to, as at every click.
        view(&mut shown).remember_choice();
        shown.frame();
        shown
    }

    fn part(area: horizon_core::Rect, at: f32) -> Vec2 {
        Vec2::new(area.x + area.width * at, area.center().y)
    }

    fn drag(shown: &mut Shown, from: Vec2, to: Vec2) {
        shown.send(InputEvent::moved(from));
        shown.send(InputEvent::mouse(MouseButton::Left, true, from));
        shown.send(InputEvent::moved((from + to) * 0.5));
        shown.send(InputEvent::moved(to));
        shown.send(InputEvent::mouse(MouseButton::Left, false, to));
    }

    fn places(shown: &Shown) -> Vec<(String, glam::Vec3)> {
        let doc = shown.view().document.as_ref().unwrap();
        doc.entities.iter().map(|node| (node.name.clone(), node.place(&doc.source).position)).collect()
    }

    #[test]
    fn a_number_is_typed_for_all_and_undone_at_once() {
        let mut shown = chosen(LAMPS, &["A", "B", "C"]);
        shown.click(part(shown.field("position"), 0.5));
        let editor = shown.view().edit.as_ref().unwrap();
        assert_eq!((editor.text(), editor.differs), ("", true), "their heights differ");

        // Nothing typed is nothing written.
        shown.send(InputEvent::key(Key::Enter, true));
        assert_eq!((shown.source().as_str(), shown.view().edit.is_none()), (LAMPS, true));

        shown.click(part(shown.field("position"), 0.5));
        shown.type_in("5");
        shown.send(InputEvent::key(Key::Enter, true));
        let wanted = LAMPS.replace("(0, 1, 0)", "(0, 5, 0)").replace("(4, 2, 0)", "(4, 5, 0)").replace("(8, 3.5, 0)", "(8, 5, 0)");
        assert_eq!(shown.source(), wanted);
        view(&mut shown).history(false);
        assert_eq!(shown.source(), LAMPS, "it is one step");
        assert_eq!(shown.view().chosen(), [0, 1, 2]);
    }

    #[test]
    fn a_component_is_found_where_each_has_it() {
        let mut shown = chosen(LAMPS, &["A", "B", "C"]);
        // The lamp of B stands behind a collider, and C says no range.
        // The range has a slider, and its number is at the end of the field.
        let range = shown.field("range");
        shown.click(Vec2::new(range.right() - 12.0, range.center().y));
        shown.type_in("9");
        shown.send(InputEvent::key(Key::Enter, true));
        let source = shown.source();
        assert_eq!(source.matches("range: 9").count(), 3, "{source}");
        assert!(source.contains("    Collider3D wall {},\n"), "{source}");
    }

    #[test]
    fn what_one_of_them_lacks_isnt_shown() {
        let mut shown = chosen(LAMPS, &["Stone", "A"]);
        let has = |shown: &Shown, key: &str| {
            let hits = shown.view().hits.borrow();
            hits.iter().any(|region| matches!(&region.hit, Hit::Property(property) if &*property.key == key))
        };
        assert!(has(&shown, "position") && !has(&shown, "range") && !has(&shown, "name"));
        shown.click(part(shown.field("position"), 0.15));
        shown.type_in("7");
        shown.send(InputEvent::key(Key::Enter, true));
        assert_eq!(shown.source(), LAMPS.replace("(0, 1, 0)", "(7, 1, 0)").replace("(0, 0, 0)", "(7, 0, 0)"));
    }

    #[test]
    fn a_number_that_is_pulled_keeps_their_steps() {
        let mut shown = chosen(LAMPS, &["A", "B", "C"]);
        let from = part(shown.field("position"), 0.5);
        drag(&mut shown, from, from + Vec2::new(100.0, 0.0));
        let heights: Vec<_> = places(&shown).iter().map(|(_, at)| at.y).collect();
        assert_eq!(heights, [2.0, 3.0, 4.5, 0.0]);
        view(&mut shown).history(false);
        assert_eq!(shown.source(), LAMPS, "it is one step");
    }

    #[test]
    fn a_switch_that_differs_is_turned_on_first() {
        let source = LAMPS.replace("entity A {\n", "entity A {\n    enabled: false,\n");
        let mut shown = chosen(&source, &["A", "B"]);
        // Their lamps have a switch of that name as well.
        let switch = |shown: &Shown| {
            let own = |hit: &Hit| matches!(hit, Hit::Property(field) if &*field.key == "enabled" && field.component.is_none());
            shown.area(own).center()
        };
        shown.click(switch(&shown));
        assert_eq!(shown.source().matches("enabled: true").count(), 2, "{}", shown.source());
        shown.click(switch(&shown));
        assert_eq!(shown.source().matches("enabled: false").count(), 2, "{}", shown.source());
    }

    #[test]
    fn components_come_and_go_for_all() {
        let mut shown = chosen(LAMPS, &["A", "B", "C"]);
        view(&mut shown).remove_everywhere(0);
        assert!(!shown.source().contains("OmniLight3D") && shown.source().contains("Collider3D wall"), "{}", shown.source());
        view(&mut shown).history(false);
        assert_eq!(shown.source(), LAMPS);
        view(&mut shown).add_component("Collider3D");
        let doc = shown.view().document.as_ref().unwrap();
        let count = |id: usize| doc.entities[id].components.iter().filter(|part| part.kind == "Collider3D").count();
        assert_eq!([0, 1, 2, 3].map(count), [1, 1, 1, 0], "B had one");
        view(&mut shown).history(false);
        assert_eq!(shown.source(), LAMPS);
    }

    #[test]
    fn a_model_with_all_its_materials_is_left_out_when_others_get_one() {
        let source = "scene 3d\n\nentity A {\n    Material3D paint {\n        slot: \"Paint\",\n    },\n}\n\nentity B {\n    position: (1, 0, 0),\n}\n";
        let mut shown = chosen(source, &["A", "B"]);
        let full = || Err("Each material has one".to_owned());
        let next = Ok(Some(vec![("slot".to_owned(), "\"Wood\"".to_owned())]));
        let writes = added("Material3D", [(0, full()), (1, next)].into_iter()).unwrap();
        let doc = view(&mut shown).document.as_mut().unwrap();
        doc.write_all(writes, true).unwrap();
        let slots = |id: usize| -> Vec<_> {
            let own = doc.entities[id].components.iter().filter(|part| part.kind == "Material3D");
            own.map(|part| field_value(&part.fields, &doc.source, &["slot"])).collect()
        };
        assert_eq!((slots(0), slots(1)), (vec![Some("\"Paint\"")], vec![Some("\"Wood\"")]), "{}", doc.source);
        // If none of them can have one, somebody has to say why.
        assert_eq!(added("Material3D", [(0, full()), (1, full())].into_iter()).err().unwrap(), "Each material has one");
    }

    #[test]
    fn copies_go_back_to_what_their_prefabs_have() {
        let root = std::env::temp_dir().join(format!("hex-together-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let prefab = "prefab 2d\n\nentity Coin {\n    rotation: 10deg,\n    Sprite2D look {\n        tint: 0xff0000,\n    },\n}\n";
        std::fs::write(root.join("prefabs/coin.prefab.hor"), prefab).unwrap();
        let copy = |name: &str, x: u32, turn: u32| {
            format!("\nentity {name}: prefabs.coin {{\n    position: ({x}, 0),\n    rotation: {turn}deg,\n    look.tint: 0x00ff0{turn},\n}}\n")
        };
        let source = format!("scene 2d\n{}{}", copy("One", 1, 1), copy("Two", 2, 2));
        let mut shown = Shown::new(&source);
        let view = view(&mut shown);
        view.project = Some(root.clone());
        view.choose(vec![0, 1]);
        view.revert_chosen().unwrap();
        let plain = "scene 2d\n\nentity One: prefabs.coin {\n    position: (1, 0),\n}\n\nentity Two: prefabs.coin {\n    position: (2, 0),\n}\n";
        assert_eq!(view.document.as_ref().unwrap().source, plain, "where they are is their own");
        view.history(false);
        assert_eq!(view.document.as_ref().unwrap().source, source, "it is one step");

        // One field of both, which has the prefab's value from then on, also when that changes.
        view.choose(vec![0, 1]);
        let tint = Property::new(None, "look.tint", "0x000000");
        view.revert_property(1, &tint).unwrap();
        let text = &view.document.as_ref().unwrap().source;
        assert!(!text.contains("look.tint") && text.contains("rotation: 1deg") && text.contains("rotation: 2deg"), "{text}");
        for color in ["0xff0000", "0x0000ff"] {
            std::fs::write(root.join("prefabs/coin.prefab.hor"), prefab.replace("0xff0000", color)).unwrap();
            assert_eq!(view.value_of(0, &tint, &mut Bases::default()).as_deref(), Some(color));
        }

        // A component that says nothing else goes with its last field.
        let own = "scene 2d\n\nentity One: prefabs.coin {\n    position: (1, 0),\n    Sprite2D look {\n        tint: 0x00ff00,\n    },\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), own.into()).unwrap());
        view.choose(vec![0]);
        view.revert_property(0, &Property::new(Some(0), "tint", "0x00ff00")).unwrap();
        assert_eq!(view.document.as_ref().unwrap().source, "scene 2d\n\nentity One: prefabs.coin {\n    position: (1, 0),\n}\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    const FLAT: &str = "scene 2d

entity A {
    position: (0, 0),
}

entity B {
    position: (100, 0),
}

entity C {
    position: (0, 200),
}
";

    /// Where the middle of an entity is on the screen.
    fn on_screen(shown: &Shown, id: usize) -> Vec2 {
        let view = shown.view();
        view.viewport.screen_rect(view.layout(Shown::BOUNDS).view, view.document.as_ref().unwrap(), id).center()
    }

    #[test]
    fn several_are_chosen_in_the_2d_view() {
        let mut shown = chosen(FLAT, &["A"]);
        let [a, b, c] = [0, 1, 2].map(|id| on_screen(&shown, id));
        shown.click(b);
        assert_eq!(shown.view().chosen(), [1]);
        shown.send(InputEvent::key(COMMAND, true));
        shown.click(c);
        assert_eq!(shown.view().chosen(), [1, 2]);
        shown.click(b);
        assert_eq!(shown.view().chosen(), [2]);
        shown.send(InputEvent::key(COMMAND, false));

        // A frame around two of them, drawn from bare ground.
        let (low, high) = (a.min(b) - Vec2::splat(60.0), a.max(b) + Vec2::splat(60.0));
        drag(&mut shown, low, high);
        let mut found = shown.view().chosen();
        found.sort_unstable();
        assert_eq!(found, [0, 1]);
        // A click beside them chooses none.
        shown.click(low);
        assert!(shown.view().chosen().is_empty());
    }

    #[test]
    fn what_is_chosen_moves_together_in_2d() {
        let mut shown = chosen(FLAT, &["B", "A"]);
        view(&mut shown).viewport.snap = None;
        let from = on_screen(&shown, 0);
        drag(&mut shown, from, from + Vec2::new(30.0, 0.0));
        let doc = shown.view().document.as_ref().unwrap();
        let at: Vec<_> = doc.entities.iter().map(|node| node.transform(&doc.source).position).collect();
        assert!(at[0].x > 0.0, "it moved: {at:?}");
        assert!((at[1] - at[0] - Vec2::new(100.0, 0.0)).length() < 0.01, "{at:?}");
        assert_eq!(at[2], Vec2::new(0.0, 200.0));
        view(&mut shown).history(false);
        assert_eq!(shown.source(), FLAT, "it is one step");
    }

    /// How long one step of a pull takes with a thousand chosen. `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn a_thousand_at_once() {
        let lamp = |i: usize| format!("\nentity L{i} {{\n    position: ({i}, 1, 0),\n    OmniLight3D light {{\n        range: 6,\n    }},\n}}\n");
        let source: String = std::iter::once("scene 3d\n".to_owned()).chain((0..1000).map(lamp)).collect();
        let mut shown = Shown::new(&source);
        let view = view(&mut shown);
        view.choose((0..1000).collect());
        let property = Property::new(None, "position", "(0, 0, 0)");
        let others = view.others_have(999, &property);
        assert_eq!(others.len(), 999);
        let mut times = vec![];
        for step in 0..50 {
            let next = others.iter().map(|(id, property, raw)| {
                (*id, property.clone(), raised(property, raw, 1, step as f32 * 0.01, true).unwrap())
            });
            let next = next.collect();
            let start = std::time::Instant::now();
            view.write_each(next, false).unwrap();
            times.push(start.elapsed());
        }
        times.sort();
        println!("a step of a pull with 1000 chosen: {:?} in the middle, {:?} at most", times[25], times[49]);
        let start = std::time::Instant::now();
        shown.frame();
        println!("a frame after it: {:?}", start.elapsed());
    }
}
