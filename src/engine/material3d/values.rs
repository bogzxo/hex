//! The right panel: every value of a material, in groups. One that the file sets itself has a mark, and a button that takes it back to
//! the value of the material that this one builds on.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use horizon::assets2d::PropertyKind;
use horizon::assets3d::AssetPath;
use horizon::components3d::{MaterialField3D, field_help, field_measure};
use horizon::hidl::Value;
use horizon_core::Color;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page, PagePicture, PageRow, PictureChoice};
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Variant;
use horizon_ui::units::Unit;

use super::super::schema3d;
use super::super::thumbs::Thumb;
use super::file::{ENDING, Texts, name_of};
use super::{Bench, Done, KIND};
use crate::words::counted;

struct Group {
    id: &'static str,
    title: &'static str,
    /// Each with the name that stands before it.
    fields: &'static [(&'static str, &'static str)],
    /// It is open without anything in it, too.
    is_open: bool,
}

const fn group(id: &'static str, title: &'static str, is_open: bool, fields: &'static [(&'static str, &'static str)]) -> Group {
    Group { id, title, fields, is_open }
}

const GROUPS: [Group; 14] = [
    group("group surface", "Surface", true, &[
        ("surface", "Made Of"),
        ("base_color", "Color"),
        ("roughness", "Roughness"),
        ("metallic", "Metallic"),
        ("tile_size", "Tile Size"),
    ]),
    group("group maps", "Maps", false, &[
        ("maps.base_color", "Color"),
        ("maps.normal", "Normal"),
        ("maps.orm", "ORM"),
        ("maps.roughness", "Roughness"),
        ("maps.metallic", "Metallic"),
        ("maps.occlusion", "Occlusion"),
        ("maps.height", "Height"),
        ("normal_strength", "Normal Scale"),
        ("occlusion", "AO Strength"),
        ("uv_scale", "UV Scale"),
    ]),
    group("group fabric", "Fabric", false, &[
        ("fabric.weave", "Weave"),
        ("fabric.thread", "Thread"),
        ("fabric.uneven", "Uneven Yarn"),
        ("fabric.fuzz", "Fuzz"),
        ("fabric.fuzz_tint", "Fuzz Tint"),
    ]),
    group("group detail", "Detail", false, &[
        ("detail.normal", "Normal"),
        ("detail.roughness", "Roughness"),
        ("detail.tile_size", "Tile Size"),
        ("detail.strength", "Strength"),
    ]),
    group("group wear", "Wear", false, &[("wear.amount", "Amount"), ("wear.tile_size", "Tile Size")]),
    group("group layer", "Layer", false, &[
        ("layer.material", "Material"),
        ("layer.from", "From"),
        ("layer.amount", "Amount"),
        ("layer.sharpness", "Sharpness"),
        ("layer.reach", "Reach"),
        ("layer.mask", "Mask"),
    ]),
    group("group weather", "Weather", false, &[("weather.soaks", "Soaks")]),
    group("group coat", "Coat", false, &[("coat.strength", "Strength"), ("coat.roughness", "Roughness")]),
    group("group sheer", "Sheer", false, &[("sheer.denier", "Denier"), ("sheer.coverage", "Coverage")]),
    group("group displacement", "Displacement", false, &[("displacement.mode", "Mode"), ("displacement.depth", "Depth")]),
    group("group emission", "Emission", false, &[("maps.emissive", "Map"), ("emission.color", "Color"), ("emission.strength", "Strength")]),
    group("group glass", "Glass", false, &[("glass.opacity", "Opacity"), ("glass.ior", "Refraction")]),
    group("group skin", "Skin", false, &[("skin.depth", "Depth"), ("skin.oil", "Oil")]),
    group("group rendering", "Rendering", false, &[
        ("brushed.strength", "Brushed"),
        ("brushed.angle", "Brush Direction"),
        ("translucency", "Translucency"),
        ("alpha_cutout", "Alpha Cutout"),
        ("two_sided", "Two-Sided"),
        ("unlit", "Unlit"),
    ]),
];

const PICTURE: f32 = 172.0;
/// Before the id of a row, for the button that takes back its change.
const RESET: &str = "reset ";
const MAP_CHOICE: &str = "map image ";
/// The first choice of a row for a file.
const NONE: &str = "None";
/// How much water a material takes in that says so for the first time.
const SOAKS: f64 = 0.5;

/// Every value of a material, by the name of its field.
type Values = BTreeMap<&'static str, MaterialField3D>;

/// Whether the engine takes another value without any file.
fn is_unusual(field: &MaterialField3D) -> bool {
    schema3d::field(KIND, field.name, |known| known.value != schema3d::written(&field.value, field.kind)).unwrap_or(false)
}

fn kind_of(field: &str) -> Option<PropertyKind> {
    schema3d::field(KIND, field, |field| field.kind)
}

/// `brick.png` for `textures/brick.png`, and `brick` for a material.
fn short(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(ENDING).unwrap_or(file).to_owned()
}

/// A value in a few words, for a tooltip.
fn said(field: &str, value: &Value) -> String {
    let unit = field_measure(KIND, field).map_or(Unit::NONE, |(_, unit)| unit);
    match value {
        Value::Null => "the value of the surface".to_owned(),
        Value::Number(number) | Value::Measure(number, _) => unit.say(*number),
        Value::Bool(on) => if *on { "on" } else { "off" }.to_owned(),
        Value::String(text) if text.is_empty() => "none".to_owned(),
        Value::String(text) => short(text),
        value => kind_of(field).map_or_else(String::new, |kind| schema3d::written(value, kind)),
    }
}

fn color_of(numbers: &[f32]) -> Color {
    let part = |at: usize| numbers.get(at).copied().unwrap_or(1.0);
    Color { r: part(0), g: part(1), b: part(2), a: part(3) }
}

/// 0.15 and not 0.15000000596.
fn tidy(value: f64) -> f64 {
    (value * 1e5).round() / 1e5
}

impl Bench {
    fn values(&self) -> Values {
        let fields = self.chosen.as_ref().map_or_else(Vec::new, |path| self.read.fields(path));
        fields.into_iter().map(|field| (field.name, field)).collect()
    }

    fn is_open(&self, group: &Group, values: &Values) -> bool {
        let has_something = |(field, _): &(&str, &str)| values.get(*field).is_some_and(|field| field.is_set || is_unusual(field));
        self.open.get(group.id).copied().unwrap_or_else(|| group.is_open || group.fields.iter().any(has_something))
    }

    pub(super) fn values_page(&self, now: &Texts, path: &AssetPath) -> Page {
        let (base, values) = (self.read.base(path), self.values());

        let mut blocks = vec![Block::Picture(PagePicture {
            image: self.shot(path).shot.map(|shot| shot.over(f32::MAX).clone()),
            high: PICTURE,
            ..PagePicture::default()
        })];
        if let Some(why) = self.problem() {
            blocks.push(Block::Words { says: why.to_owned(), tone: Some(horizon_ui::theme::Tone::Danger) });
        }
        for group in &GROUPS {
            // Without an effect there is nothing to set about the wear, and the first one comes from the list of them.
            if group.id == "group wear" && self.look().is_none_or(|look| look.wear.effects.is_empty()) {
                continue;
            }
            let is_open = self.is_open(group, &values);
            let fields = || group.fields.iter().filter_map(|(field, _)| values.get(field));
            let own = fields().filter(|field| field.is_set).count();
            let has_something = fields().any(is_unusual);
            let note = match own {
                0 if has_something && base.is_some() => "from base".to_owned(),
                0 if is_open || group.is_open => String::new(),
                0 => "off".to_owned(),
                _ if is_open => String::new(),
                own => format!("{} set", counted(own, "value")),
            };
            blocks.push(Block::Fold { id: group.id.into(), title: group.title.into(), note, is_open });
            if !is_open {
                continue;
            }
            if group.id == "group maps" {
                let pictures: Vec<_> = group.fields.iter().filter(|(field, _)| field.starts_with("maps.") && counts(field, &values))
                    .filter_map(|(field, name)| self.map_choice(now, values.get(field)?, name)).collect();
                blocks.push(Block::PictureChoices(pictures));
            }
            for (field, name) in group.fields.iter().filter(|(field, _)| counts(field, &values)) {
                if group.id == "group maps" && field.starts_with("maps.") {
                    continue;
                }
                let Some(of) = values.get(field) else { continue };
                let Some(row) = self.row(now, of, name) else { continue };
                let mut row = row.tipped(field_help(KIND, field).unwrap_or_default()).changed(of.is_set);
                if of.is_set {
                    let from = base.map_or_else(String::new, |base| format!(" from {}", name_of(base)));
                    let reset = Tool::new(format!("{RESET}{field}"), "").with_icon(Some(Icon::RESET));
                    row = row.with_tool(reset.with_tip(format!("Reset to {}{from}", said(field, &of.base))));
                }
                blocks.push(Block::Row(row));
            }
        }
        let says = base.map_or_else(|| "base material".to_owned(), |base| format!("based on {}", name_of(base)));
        Page { blocks, is_small: true, ..Page::new(path.as_str(), name_of(path), says) }
    }

    /// The files that a field can have.
    fn files_for(&self, now: &Texts, of: &MaterialField3D) -> Vec<String> {
        let mut files: Vec<_> = if of.name == "layer.material" {
            let own = self.chosen.as_ref();
            now.keys().filter(|path| Some(*path) != own).map(|path| path.as_str().to_owned()).collect()
        } else {
            self.images.as_deref().unwrap_or_default().to_vec()
        };
        // One that isn't there is still what the file says.
        if let Value::String(path) = &of.value
            && !path.is_empty()
            && !files.contains(path)
        {
            files.insert(0, path.clone());
        }
        files
    }

    fn map_choice(&self, now: &Texts, of: &MaterialField3D, name: &str) -> Option<PictureChoice> {
        let Value::String(path) = &of.value else { return None };
        let files = self.files_for(now, of);
        let chosen = if of.is_set { files.iter().position(|file| file == path).map_or(1, |at| at + 2) } else { 0 };
        let default = if self.chosen.as_ref().and_then(|path| self.read.base(path)).is_some() { "From Base" } else { "Default" };
        let names = [default.to_owned(), NONE.to_owned()].into_iter().chain(files.iter().map(|path| short(path))).collect();
        let file = Path::new(path);
        let image = if !path.is_empty() && file.components().all(|part| matches!(part, Component::Normal(_))) {
            match self.map_images.of(&self.root.join(file)) {
                Thumb::Ready(shot) => Some(shot.small),
                _ => None,
            }
        } else {
            None
        };
        let caption = match name {
            "Roughness" => "Rough",
            "Metallic" => "Metal",
            "Occlusion" => "Occl.",
            name => name,
        };
        let says = if path.is_empty() { format!("Choose {name} map") } else { format!("{path}\nChoose another {name} map") };
        let picture = PagePicture { image, name: name.to_owned(), says, ..PagePicture::default() };
        Some(PictureChoice { id: format!("{MAP_CHOICE}{}", of.name), picture, caption: caption.to_owned(), names, chosen })
    }

    fn row(&self, now: &Texts, of: &MaterialField3D, name: &str) -> Option<PageRow> {
        let field = of.name;
        let holds = match (of.kind, &of.value) {
            (PropertyKind::Choice(words), Value::String(word)) => Holds::Choice {
                names: words.iter().map(|&word| word.to_owned()).collect(),
                chosen: words.iter().position(|own| **own == **word).unwrap_or(0),
            },
            (PropertyKind::Bool, Value::Bool(on)) => Holds::Switch(*on),
            (PropertyKind::Color, Value::Vector(numbers)) => {
                let title = name.to_owned();
                Holds::Color { color: color_of(numbers), usual: String::new(), has_opacity: false, offers: vec![], title }
            }
            (PropertyKind::Vec2, Value::Vector(numbers)) => match numbers[..] {
                [x, y] if x == y => number(field, f64::from(x), None),
                [x, y] => Holds::Value { says: format!("{x} \u{d7} {y}"), tone: None, place: String::new() },
                _ => return None,
            },
            (PropertyKind::Asset, Value::String(path)) => {
                let files = self.files_for(now, of);
                let chosen = files.iter().position(|own| **own == **path).map_or(0, |at| at + 1);
                let names = std::iter::once(NONE.to_owned()).chain(files.iter().map(|path| short(path))).collect();
                Holds::Choice { names, chosen }
            }
            (_, Value::Null) => Holds::Button(Tool::new(field, "From the surface").with_variant(Variant::Secondary)),
            (_, Value::Number(value) | Value::Measure(value, _)) => number(field, *value, field_measure(KIND, field)),
            _ => return None,
        };
        Some(PageRow::new(field, name, holds))
    }

    /// Somebody wants another value.
    pub(super) fn value_wanted(&mut self, now: &mut Texts, of: DetailsEvent) -> Done {
        match of {
            DetailsEvent::Pressed(id) => {
                if let Some(field) = id.strip_prefix(RESET) {
                    let done = self.edit(now, field, field, None);
                    // The next change of the same value is another step.
                    return if done == Done::Looked { done } else { Done::Changed(None) };
                }
                if let Some(group) = GROUPS.iter().find(|group| group.id == id) {
                    let is_open = self.is_open(group, &self.values());
                    self.open.insert(group.id, !is_open);
                    return Done::Looked;
                }
                self.set(now, &id, &Value::Number(SOAKS))
            }
            DetailsEvent::Switched(field, on) => self.set(now, &field, &Value::Bool(on)),
            DetailsEvent::Chose(field, at) => {
                if let Some(field) = field.strip_prefix(MAP_CHOICE) {
                    if at == 0 {
                        return self.edit(now, field, field, None);
                    }
                    let Some(of) = self.values().remove(field) else { return Done::Looked };
                    let path = at.checked_sub(2).and_then(|at| self.files_for(now, &of).get(at).cloned()).unwrap_or_default();
                    return self.set(now, field, &Value::String(path));
                }
                let word = match kind_of(&field) {
                    Some(PropertyKind::Choice(words)) => words.get(at).map(|&word| word.to_owned()),
                    _ => {
                        let files = self.values().get(&*field).map_or_else(Vec::new, |of| self.files_for(now, of));
                        Some(at.checked_sub(1).and_then(|at| files.get(at).cloned()).unwrap_or_default())
                    }
                };
                word.map_or(Done::Looked, |word| self.set(now, &field, &Value::String(word)))
            }
            DetailsEvent::Number(field, number) => {
                let number = tidy(number);
                let value = match kind_of(&field) {
                    Some(PropertyKind::Vec2) => Value::Vector(vec![number as f32; 2]),
                    Some(PropertyKind::Angle) => Value::Measure(number, horizon::hidl::Unit::Degrees),
                    _ => Value::Number(number),
                };
                self.set(now, &field, &value)
            }
            DetailsEvent::Colored(field, color) => {
                // What the opacity was stays.
                let there = self.values().remove(&*field).map(|of| of.value);
                let opacity = if let Some(Value::Vector(numbers)) = there { color_of(&numbers).a } else { 1.0 };
                self.set(now, &field, &Value::Vector(vec![color.r, color.g, color.b, opacity]))
            }
            // The next change of the same value is another step.
            DetailsEvent::Picked(_) | DetailsEvent::Left(_) | DetailsEvent::Entered(_) => Done::Changed(None),
            DetailsEvent::Typed(..) => Done::Looked,
        }
    }
}

fn number(field: &str, value: f64, measure: Option<(Option<[f64; 2]>, Unit)>) -> Holds {
    let (range, unit) = measure.or_else(|| field_measure(KIND, field)).unwrap_or((None, Unit::NONE));
    Holds::Number { value, range: range.unwrap_or([0.0, 1000.0]), step: 0.0, unit, has_slider: range.is_some(), is_whole: false }
}

/// Whether a field does anything beside the others.
fn counts(field: &str, values: &Values) -> bool {
    let value = |field: &str| values.get(field).map(|field| &field.value);
    let is_set = |field: &str| matches!(value(field), Some(Value::String(path)) if !path.is_empty());
    let is_zero = |field: &str| matches!(value(field), Some(Value::Number(number)) if *number == 0.0);
    let has_one = |fields: &[&str]| fields.iter().any(|field| is_set(field));
    match field {
        // One map has all three, or each has its own.
        "maps.roughness" | "maps.metallic" | "maps.occlusion" => !is_set("maps.orm") || is_set(field),
        "maps.orm" => is_set(field) || !has_one(&["maps.roughness", "maps.metallic", "maps.occlusion"]),
        "normal_strength" => has_one(&["maps.normal", "maps.height"]),
        "occlusion" => has_one(&["maps.occlusion", "maps.orm"]),
        // A size in meters takes its place.
        "uv_scale" => is_zero("tile_size"),
        "layer.from" | "layer.amount" | "layer.sharpness" | "layer.mask" => is_set("layer.material"),
        "layer.reach" => is_set("layer.material") && matches!(value("layer.from"), Some(Value::String(from)) if matches!(&**from, "below" | "edges")),
        "sheer.coverage" => is_zero("sheer.denier"),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_of_a_material_has_a_row() {
        let known: Vec<_> = schema3d::all_fields(KIND).unwrap().iter().map(|field| field.name.clone()).collect();
        let shown: Vec<_> = GROUPS.iter().flat_map(|group| group.fields).map(|(field, _)| *field).collect();
        for field in &known {
            let is_elsewhere = matches!(&**field, "slot" | "material" | "model_maps" | "wear.effects");
            assert!(is_elsewhere != shown.contains(&&**field), "{field}");
        }
        for field in shown {
            assert!(known.iter().any(|known| known == field), "{field}");
            assert!(field_help(KIND, field).is_some(), "{field} has no tooltip");
        }
    }
}
