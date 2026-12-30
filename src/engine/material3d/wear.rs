//! The column for the wear of a material: the effects on it with the uppermost first, the settings of the one that is open, and cards to
//! add another one, each with this material as it would look then.

use std::rc::Rc;
use std::sync::Arc;

use horizon::assets2d::PropertyKind;
use horizon::assets3d::{AssetPath, WearKind, WearLook, WearPlace};
use horizon::components3d::{MOST_EFFECTS, Material3D, Materials3D, WearEffect3D, WearPreset3D};
use horizon::hidl::Value;
use horizon::hidl::documents::{PresetKind, PresetListEdit, edit_preset_list, set_preset_field, set_preset_list_field};
use horizon_core::Color;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page, PageRow};
use horizon_ui::lists::{Card, CardSource, Landing, LineSource, LineTool, LineValue, ListLine};
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;
use horizon_ui::units::Unit;
use horizon_ui::view::{Cards, Parts, Rows, Said};

use super::super::schema3d;
use super::file::Texts;
use super::shots::Shots;
use super::{Bench, Done};
use crate::words::counted;

const WEAR: &str = "wear";
const EFFECTS: &str = "effects";
const EFFECT: &str = "effect";
const RULE: &str = "wear rule";
const ADD: &str = "add wear";
pub(super) const KINDS: &str = "wear kinds";
/// The field with the list of the effects.
const LIST: &str = "wear.effects";
const MORE: &str = "more";
/// Before the name of a field, for the button that takes it back.
const RESET: &str = "reset ";

/// The effects with their names, in the order of the cards.
const ALL: [(WearKind, &str, &str); 9] = [
    (WearKind::Scratches, "Scratches", "Thin lines that go down to what lies below"),
    (WearKind::Scuffs, "Scuffs", "Many fine scratches beside each other"),
    (WearKind::WornEdges, "Worn Edges", "What sticks out is rubbed off"),
    (WearKind::Creases, "Creases", "Folds where the material bends, such as at elbows and knees"),
    (WearKind::Cracks, "Cracks", "A net of dark cracks"),
    (WearKind::Stains, "Stains", "Dark spots with soft borders"),
    (WearKind::Dust, "Dust and Dirt", "Lies on what faces up"),
    (WearKind::Rust, "Rust", "Rough brown spots"),
    (WearKind::PeelingPaint, "Peeling Paint", "Flakes are missing, with the bare material below"),
];

const PRESETS: [(WearPreset3D, &str); 3] = [(WearPreset3D::Light, "Light"), (WearPreset3D::Used, "Used"), (WearPreset3D::Old, "Old")];

/// Where an effect can be. Paint is last so it can be shown only on effects that already use it.
const PLACES: [(WearPlace, &str); 6] = [
    (WearPlace::Everywhere, "Everywhere"),
    (WearPlace::Edges, "Edges"),
    (WearPlace::Joints, "Joints"),
    (WearPlace::Low, "Low"),
    (WearPlace::High, "High"),
    (WearPlace::Paint, "Paint"),
];

fn places_of(effect: &WearEffect3D) -> &'static [(WearPlace, &'static str)] {
    let count = PLACES.len() - usize::from(effect.place != Some(WearPlace::Paint));
    &PLACES[..count]
}

/// A number of an effect: its field, its name, its slider and its tooltip.
type Row = (&'static str, &'static str, [f64; 2], Unit, &'static str);

/// Those that are always there, and those that only some ask for.
const FIRST: [Row; 1] = [("amount", "Amount", [0.0, 1.0], Unit::PERCENT, "How much of its place the effect takes at full wear")];
const REST: [Row; 9] = [
    ("size", "Size", [0.0001, 0.2], Unit::MILLIMETRES, "How wide a scratch is, or how far cracks, creases and spots are from each other"),
    ("length", "Length", [0.005, 0.5], Unit::CENTIMETRES, "Length of a scratch or a crease"),
    ("direction", "Direction", [-90.0, 90.0], Unit::DEGREES, "Angle to the horizontal direction of the texture coordinates"),
    ("spread", "Spread", [0.0, 1.0], Unit::PERCENT, "How far the lines turn from their direction. 100 % is every direction."),
    ("depth", "Depth", [0.0, 0.003], Unit::MILLIMETRES, "Distance between the surface and the deepest spot"),
    ("roughness", "Roughness", [0.0, 1.0], Unit::NONE, "Roughness of what shows"),
    ("metallic", "Metallic", [0.0, 1.0], Unit::NONE, "1 for bare metal"),
    ("opacity", "Opacity", [0.0, 1.0], Unit::PERCENT, "How much the effect hides of the material"),
    ("seed", "Pattern", [0.0, 100.0], Unit::NONE, "Another number gives another pattern"),
];

fn name_of(kind: WearKind) -> &'static str {
    ALL.iter().find(|(own, ..)| *own == kind).map_or("", |(_, name, _)| name)
}

fn word_of<T: PartialEq + Copy>(value: T, all: &[(T, &'static str)]) -> &'static str {
    all.iter().find(|(own, _)| *own == value).map_or("Paint", |(_, name)| name)
}

/// Whether a number does something for this effect.
fn counts(field: &str, kind: WearKind) -> bool {
    let has_lines = matches!(kind, WearKind::Scratches | WearKind::Scuffs | WearKind::Creases);
    has_lines || !matches!(field, "length" | "direction" | "spread")
}

/// What the effect sets itself.
fn own<'a>(effect: &'a mut WearEffect3D, field: &str) -> Option<&'a mut Option<f32>> {
    Some(match field {
        "amount" => &mut effect.amount,
        "size" => &mut effect.size,
        "length" => &mut effect.length,
        "direction" => &mut effect.direction,
        "spread" => &mut effect.spread,
        "depth" => &mut effect.depth,
        "roughness" => &mut effect.roughness,
        "metallic" => &mut effect.metallic,
        "opacity" => &mut effect.opacity,
        _ => return None,
    })
}

/// What it is like with its preset.
fn now(look: &WearLook, field: &str) -> f64 {
    let value = match field {
        "amount" => look.amount,
        "size" => look.size,
        "length" => look.length,
        "direction" => look.direction.to_degrees(),
        "spread" => look.spread,
        "depth" => look.depth,
        "roughness" => look.roughness,
        "metallic" => look.metallic,
        "opacity" => look.opacity,
        _ => look.seed as f32,
    };
    (f64::from(value) * 1e5).round() / 1e5
}

/// The fields explicitly set on an effect made by the editor.
fn effect_fields(effect: &WearEffect3D) -> Vec<(&'static str, String)> {
    let word = |field: &str, at: usize| {
        let kind = WearEffect3D::FIELDS.iter().find(|own| own.name == field).map(|own| own.kind);
        if let Some(PropertyKind::Choice(words)) = kind { words.get(at).copied().unwrap_or_default() } else { "" }
    };
    let mut says = vec![("effect", word("effect", effect.effect as usize).to_owned())];
    let usual = WearEffect3D::default();
    if effect.preset != usual.preset {
        says.push(("preset", word("preset", effect.preset as usize).to_owned()));
    }
    if !effect.enabled {
        says.push(("enabled", "false".into()));
    }
    says.extend(effect.place.map(|place| ("place", word("place", place as usize).to_owned())));
    let mut effect = effect.clone();
    for field in ["amount", "size", "length", "direction", "spread", "depth", "roughness", "metallic", "opacity"] {
        let unit = if field == "direction" { "deg" } else { "" };
        says.extend(own(&mut effect, field).and_then(|own| *own).map(|value| (field, format!("{value}{unit}"))));
    }
    let color = effect.color.map(|color| schema3d::written(&Value::Vector(vec![color.r, color.g, color.b, 1.0]), PropertyKind::Color));
    says.extend(color.map(|color| ("color", color)));
    if effect.seed != 0 {
        says.push(("seed", effect.seed.to_string()));
    }
    if !effect.mask.is_empty() {
        says.push(("mask", horizon::hidl::write_value(&Value::String(effect.mask.as_str().to_owned()))));
    }
    says
}

fn written_effect(effect: &WearEffect3D) -> String {
    let fields: Vec<_> = effect_fields(effect).into_iter().map(|(name, value)| format!("{name}: {value}")).collect();
    format!("{{ {} }}", fields.join(", "))
}

/// An inherited list is written out when the material first gives it a value of its own.
fn written(effects: &[WearEffect3D]) -> String {
    let line = |effect| format!("        {},\n", written_effect(effect));
    if effects.is_empty() { "[]".to_owned() } else { format!("[\n{}    ]", effects.iter().map(line).collect::<String>()) }
}

/// The cards with which an effect is added.
struct Kinds {
    material: AssetPath,
    look: Arc<Material3D>,
    all: Arc<Materials3D>,
    shots: Option<Rc<Shots>>,
}

impl CardSource for Kinds {
    fn count(&self) -> usize {
        ALL.len()
    }

    fn card(&self, at: usize, pixels: f32) -> Card {
        let Some((kind, name, _)) = ALL.get(at) else { return Card::new("") };
        let mut look = Material3D::clone(&self.look);
        look.wear.amount = 1.0;
        look.wear.effects = vec![WearEffect3D::of(*kind, WearPreset3D::Old)];
        let name_of_shot = format!("{}#{name}", self.material.as_str());
        let shown = self.shots.as_ref().and_then(|shots| shots.ball(&name_of_shot, &Arc::new(look), &self.all).shot);
        let card = Card::new(*name);
        match shown {
            Some(shot) => card.with_image(shot.over(pixels).clone()),
            None => card,
        }
    }

    fn tip(&self, at: usize) -> Option<String> {
        ALL.get(at).map(|(_, _, says)| format!("{says}\nDouble-click to add it"))
    }
}

impl Bench {
    fn effects(&self) -> &[WearEffect3D] {
        self.look().map_or(&[], |look| &look.wear.effects)
    }

    /// The number of the effect in a line. The uppermost one is the last in the file.
    fn at_line(&self, line: usize) -> Option<usize> {
        self.effects().len().checked_sub(line + 1)
    }

    pub fn build_wear(&self, parts: &mut Parts<'_>) {
        let Some((path, look)) = self.chosen.as_ref().zip(self.look()) else { return };
        let effects = self.effects();
        if !effects.is_empty() {
            parts.head(WEAR, "Wear", vec![Tool::words(counted(effects.len(), "effect"))]);
            let line = |effect: &WearEffect3D| {
                let look = effect.look(look.surface);
                let eye = if effect.enabled { LineTool::new(Icon::EYE, "Hide this effect") } else { LineTool::new(Icon::EYE_OFF, "Show this effect") };
                ListLine {
                    name: name_of(effect.effect).to_owned(),
                    second: Some(format!("{} \u{b7} {}", word_of(effect.preset, &PRESETS), word_of(look.place, &PLACES).to_lowercase())),
                    value: Some(LineValue::new(format!("{:.0} %", look.amount * 100.0)).in_tone(Tone::Neutral)),
                    tools: vec![LineTool::new(Icon::CLOSE, "Remove"), LineTool { is_kept: true, ..eye.on(!effect.enabled) }],
                    is_quiet: !effect.enabled,
                    ..ListLine::default()
                }
            };
            let lines: Vec<_> = effects.iter().rev().map(line).collect();
            let chosen = self.effect.and_then(|at| (effects.len() - 1).checked_sub(at));
            parts.list(EFFECTS, Rows::new(Rc::new(lines) as Rc<dyn LineSource>).chosen(chosen));
            if let Some((at, effect)) = self.effect.and_then(|at| Some((at, effects.get(at)?))) {
                parts.details(EFFECT, self.effect_page(at, effect, look));
            }
            parts.rule(RULE);
        }
        let why = if effects.len() >= MOST_EFFECTS { format!("{MOST_EFFECTS} effects are the most") } else { "Double-click to add".to_owned() };
        parts.head(ADD, "Add Wear", vec![Tool::words(why)]);
        let kinds = Kinds { material: path.clone(), look: look.clone(), all: self.read.clone(), shots: self.shots.clone() };
        parts.cards(KINDS, Cards::new(Rc::new(kinds)));
    }

    fn effect_page(&self, at: usize, effect: &WearEffect3D, on: &Material3D) -> Page {
        let look = effect.look(on.surface);
        let choice = |names: Vec<&'static str>, chosen: Option<usize>| Holds::Choice { names: names.into_iter().map(str::to_owned).collect(), chosen: chosen.unwrap_or(0) };
        let reset = |field: &str| Tool::new(format!("{RESET}{field}"), "").with_icon(Some(Icon::RESET)).with_tip("Reset to the value of the preset");
        let marked = |row: PageRow, is_own: bool| {
            let tool = reset(&row.id);
            Block::Row(if is_own { row.changed(true).with_tool(tool) } else { row })
        };
        let number = |(field, name, range, unit, tip): Row| {
            let is_own = if field == "seed" { effect.seed != 0 } else { own(&mut effect.clone(), field).is_some_and(|own| own.is_some()) };
            let holds = Holds::Number { value: now(&look, field), range, step: if field == "seed" { 1.0 } else { 0.0 }, unit, has_slider: true, is_whole: field == "seed" };
            marked(PageRow::new(field, name, holds).tipped(tip), is_own)
        };
        let preset = choice(PRESETS.map(|(_, name)| name).to_vec(), PRESETS.iter().position(|(own, _)| *own == effect.preset));
        let places = places_of(effect);
        let place = choice(places.iter().map(|&(_, name)| name).collect(), places.iter().position(|(own, _)| *own == look.place));
        let mut blocks: Vec<_> = FIRST.into_iter().map(number).collect();
        blocks.push(Block::Row(PageRow::new("preset", "Preset", preset).tipped("Sets all values that aren't set below")));
        blocks.push(marked(PageRow::new("place", "Where", place).tipped("Part of the object that has the effect"), effect.place.is_some()));
        let is_open = self.open.get(MORE).copied().unwrap_or(false);
        blocks.push(Block::Fold { id: MORE.into(), title: "More".into(), note: String::new(), is_open });
        if is_open {
            let [r, g, b] = look.color;
            let color = effect.color.unwrap_or_else(|| Color { r, g, b, a: 1.0 }.srgb());
            let color = Holds::Color { color, usual: String::new(), has_opacity: false, offers: vec![], title: "Color".into() };
            blocks.push(marked(PageRow::new("color", "Color", color).tipped("Color of what shows, such as the metal below the paint"), effect.color.is_some()));
            blocks.extend(REST.into_iter().filter(|(field, ..)| counts(field, effect.effect)).map(number));
        }
        Page { blocks, is_small: true, ..Page::new(format!("effect {at}"), name_of(effect.effect), "") }
    }

    fn put_effect(&mut self, now: &mut Texts, at: usize, field: &str, effects: &[WearEffect3D]) -> Done {
        if effects[at] == self.effects()[at] {
            return Done::Looked;
        }
        let name = field.strip_prefix(RESET).unwrap_or(field);
        let value = effect_fields(&effects[at]).into_iter().find(|(key, _)| *key == name).map(|(_, value)| value);
        self.edit_effects(now, &format!("{LIST} {at} {field}"), effects, |text| {
            set_preset_list_field(PresetKind::Material, text, LIST, at, name, value.as_deref())
        })
    }

    fn edit_effects(
        &mut self, now: &mut Texts, about: &str, effects: &[WearEffect3D],
        edit: impl FnOnce(&str) -> Result<Option<String>, horizon::hidl::DataError>,
    ) -> Done {
        self.edit_text(now, about, |text| {
            match edit(text).ok()? {
                Some(new) => Some(new),
                None => set_preset_field(PresetKind::Material, text, LIST, Some(&written(effects))).ok(),
            }
        })
    }

    /// Something other than a value, which is always a step of its own.
    fn rearrange(&mut self, now: &mut Texts, edit: PresetListEdit<'_>, change: impl FnOnce(&mut Vec<WearEffect3D>)) -> Done {
        let mut effects = self.effects().to_vec();
        change(&mut effects);
        match self.edit_effects(now, LIST, &effects, |text| edit_preset_list(PresetKind::Material, text, LIST, edit)) {
            Done::Changed(_) => Done::Changed(None),
            done => done,
        }
    }

    fn add(&mut self, now: &mut Texts, kind: WearKind) -> Done {
        if self.effects().len() >= MOST_EFFECTS {
            return Done::Looked;
        }
        let effect = WearEffect3D::of(kind, WearPreset3D::Used);
        let text = written_effect(&effect);
        let done = self.rearrange(now, PresetListEdit::Append(&text), |effects| effects.push(effect));
        self.effect = self.effects().len().checked_sub(1);
        done
    }

    pub(super) fn wear_heard(&mut self, now: &mut Texts, part: &'static str, said: Said) -> Done {
        match (part, said) {
            (KINDS, Said::Took(card, _)) => {
                if let Some((kind, ..)) = ALL.get(card) {
                    return self.add(now, *kind);
                }
            }
            (EFFECTS, Said::Chose(line)) => self.effect = line.and_then(|line| self.at_line(line)),
            (EFFECTS, Said::Took(line, _)) => self.effect = self.at_line(line),
            (EFFECTS, Said::Tool(line, tool)) => {
                let Some(at) = self.at_line(line) else { return Done::Looked };
                if tool != 0 {
                    let mut effects = self.effects().to_vec();
                    effects[at].enabled = !effects[at].enabled;
                    return match self.put_effect(now, at, "enabled", &effects) {
                        Done::Changed(_) => Done::Changed(None),
                        done => done,
                    };
                }
                self.effect = None;
                return self.rearrange(now, PresetListEdit::Remove(at), |effects| drop(effects.remove(at)));
            }
            (EFFECTS, Said::Lifted(line)) => self.lifts = self.at_line(line),
            (EFFECTS, Said::Dropped { lands, .. }) => {
                let Some(from) = self.lifts.take() else { return Done::Looked };
                // Before a line is above it, and above is later in the file.
                let (line, is_above) = match lands {
                    Landing::Before(line) | Landing::Line(line) => (line, true),
                    Landing::After(line) => (line, false),
                    Landing::All => return Done::Looked,
                };
                let Some(at) = self.at_line(line) else { return Done::Looked };
                let to = at + usize::from(is_above);
                let to = if to > from { to - 1 } else { to };
                let done = self.rearrange(now, PresetListEdit::Move { from, to }, |effects| {
                    let moved = effects.remove(from);
                    effects.insert(to, moved);
                });
                self.effect = Some(to);
                return done;
            }
            (EFFECT, Said::Details(of)) => return self.effect_wanted(now, of),
            _ => {}
        }
        Done::Looked
    }

    fn effect_wanted(&mut self, now: &mut Texts, of: DetailsEvent) -> Done {
        let Some(at) = self.effect.filter(|at| *at < self.effects().len()) else { return Done::Looked };
        let mut effects = self.effects().to_vec();
        let effect = &mut effects[at];
        let field = match of {
            DetailsEvent::Pressed(id) if id == MORE => {
                let is_open = self.open.get(MORE).copied().unwrap_or(false);
                self.open.insert(MORE, !is_open);
                return Done::Looked;
            }
            DetailsEvent::Pressed(id) => {
                let Some(field) = id.strip_prefix(RESET) else { return Done::Looked };
                match field {
                    "place" => effect.place = None,
                    "color" => effect.color = None,
                    "seed" => effect.seed = 0,
                    _ => {
                        if let Some(own) = own(effect, field) {
                            *own = None;
                        }
                    }
                }
                id
            }
            DetailsEvent::Number(id, value) => {
                match own(effect, &id) {
                    Some(own) => *own = Some(((value * 1e5).round() / 1e5) as f32),
                    None => effect.seed = value.max(0.0) as u32,
                }
                id
            }
            DetailsEvent::Chose(id, chosen) => {
                match &*id {
                    "preset" => effect.preset = PRESETS.get(chosen).map_or(effect.preset, |(preset, _)| *preset),
                    "place" => {
                        if let Some(&(place, _)) = places_of(effect).get(chosen) {
                            effect.place = Some(place);
                        }
                    }
                    _ => return Done::Looked,
                }
                id
            }
            DetailsEvent::Colored(id, color) => {
                effect.color = Some(color);
                id
            }
            DetailsEvent::Picked(_) | DetailsEvent::Left(_) | DetailsEvent::Entered(_) => return Done::Changed(None),
            _ => return Done::Looked,
        };
        self.put_effect(now, at, &field, &effects)
    }

    /// Whether a line can be dragged to another place, with its name.
    pub fn carries(&self, list: &str, line: usize) -> Option<String> {
        let effect = self.effects().get(self.at_line(line).filter(|_| list == EFFECTS)?)?;
        Some(name_of(effect.effect).to_owned())
    }

    /// Where an effect that is dragged lands.
    pub fn lands(&self, list: &str, over: Option<(usize, f32)>) -> Option<Landing> {
        self.lifts.filter(|_| list == EFFECTS)?;
        match over {
            Some((line, share)) if share < 0.5 => Some(Landing::Before(line)),
            Some((line, _)) => Some(Landing::After(line)),
            None => self.effects().len().checked_sub(1).map(Landing::After),
        }
    }

    pub(super) fn wear_tip(&self, list: &str, line: usize) -> Option<String> {
        match list {
            KINDS => ALL.get(line).map(|(_, _, says)| format!("{says}\nDouble-click to add it")),
            EFFECTS => Some("Click to change it, drag to change the order".to_owned()),
            _ => None,
        }
    }

    /// The effect that is open goes with the key Delete.
    pub fn remove_effect(&mut self, now: &mut Texts) -> Done {
        let Some(at) = self.effect.take().filter(|at| *at < self.effects().len()) else { return Done::Looked };
        self.rearrange(now, PresetListEdit::Remove(at), |effects| drop(effects.remove(at)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_one_wear_value_keeps_the_other_effects_as_written() {
        let folder = tempfile::tempdir().unwrap();
        let material = AssetPath::new("worn.material.hor");
        let file = folder.path().join(material.as_str());
        let original = "// Door finish\r\nmaterial Worn {\r\n  wear: { effects: [\r\n    { opacity: 0.200, /* keep */ effect: dust },\r\n    { amount: 0.300, effect: scratches }, // handle\r\n  ] },\r\n\r\n  roughness: 0.800,\r\n}\r\n";
        std::fs::write(&file, original).unwrap();
        let mut now = Texts::new();
        let mut bench = Bench { root: folder.path().to_owned(), ..Bench::default() };
        bench.learn([(material.clone(), Rc::from(original))].into_iter().collect(), &mut now);
        bench.choose(material);
        bench.effect = Some(1);
        let done = bench.effect_wanted(&mut now, DetailsEvent::Number("amount".into(), 0.75));
        assert!(matches!(done, Done::Changed(_)), "{done:?}");
        assert_eq!(bench.save(&now), Ok(1));
        assert_eq!(std::fs::read(file).unwrap(), original.replace("0.300", "0.75").as_bytes());
    }

    #[test]
    fn painted_wear_shows_its_placement() {
        let bench = Bench::default();
        let material = Material3D::default();
        let effect = WearEffect3D { place: Some(WearPlace::Paint), ..WearEffect3D::default() };
        let where_row = |effect: &WearEffect3D| {
            bench.effect_page(0, effect, &material).blocks.into_iter().find_map(|block| {
                if let Block::Row(row) = block && row.id == "place" { Some(row.holds) } else { None }
            }).unwrap()
        };
        let Holds::Choice { names, chosen } = where_row(&effect) else { panic!("missing placement choices") };
        assert_eq!(names[chosen], "Paint");
        let Holds::Choice { names, .. } = where_row(&WearEffect3D::default()) else { panic!("missing placement choices") };
        assert!(!names.iter().any(|name| name == "Paint"));
    }

    #[test]
    fn effects_are_written_as_the_engine_reads_them() {
        let rust = WearEffect3D {
            place: Some(WearPlace::Joints),
            amount: Some(0.4),
            direction: Some(30.0),
            color: Some(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }),
            seed: 4,
            enabled: false,
            mask: AssetPath::new("textures/spots.png"),
            ..WearEffect3D::of(WearKind::Rust, WearPreset3D::Old)
        };
        let all = ALL.map(|(kind, ..)| WearEffect3D::of(kind, WearPreset3D::Light));
        let effects: Vec<_> = std::iter::once(rust).chain(all).collect();
        let text = format!("material Steel {{\n    wear: {{\n        effects: {},\n    }},\n}}\n", written(&effects));
        let path = AssetPath::new("steel.material.hor");
        let (read, wrong) = Materials3D::load(&["steel.material.hor".into()], |_| Ok(text.clone()));
        assert!(wrong.is_empty(), "{wrong:?}\n{text}");
        assert_eq!(read.get(&path).unwrap().wear.effects, effects, "{text}");
        assert_eq!(written(&[]), "[]");
    }
}
