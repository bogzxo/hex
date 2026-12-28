//! The card in which somebody makes a kind of marker or changes one. It stands beside the list of the markers and the scene stays in
//! use. Nothing is written before its button is pressed, and what is wrong is said right above that.

use hidl_compiler::markers::{ICONS, Shape};
use horizon_core::Color;
use horizon_input::{Key, Modifiers};
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page, PageRow};
use horizon_ui::dialogs::color_to_hex;
use horizon_ui::look::{Icon, Variant};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Said, Spot, View, ViewModel};

use super::super::color_value::Written;
use super::super::markers3d::{COLORS, color_of, icon_of};
use super::super::prefabs::parse_tint;
use super::super::project_names::why_no_name;
use super::{Draft, TYPES, Type, Value, can_be_each};
use crate::hidl_reference::view::colored;

const PAGE: &str = "page";
const FAULT: &str = "fault";
const FOOT: &str = "foot";

const BEGIN: &str = "begin";
const RULE: &str = "rule";
const NAME: &str = "name";
const ABOUT: &str = "about";
const ICON: &str = "icon";
const COLOR: &str = "color";
const SHAPE: &str = "shape";
const EACH: &str = "each";
const ADD: &str = "add";
const SCRIPT: &str = "script";
const CANCEL: &str = "cancel";
const WRITE: &str = "write";

/// The parts of a value.
const TYPE: &str = "type";
const USUAL: &str = "usual";
const LOW: &str = "low";
const HIGH: &str = "high";
const CHOICES: &str = "choices";

/// What a kind can begin with. The first one is empty.
const BEGINS: [&str; 5] = ["Nothing", "Player Start", "Kill Zone", "Sound Place", "Checkpoint"];

const SHAPES: [(Shape, &str, &str); 3] = [
    (Shape::Point, "Point", "Only the icon stands there"),
    (Shape::Figure, "Figure", "A figure of 1.8 m that shows which way it looks"),
    (Shape::Volume, "Volume", "A box that notices who comes in"),
];

/// What the card wants of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wants {
    Close,
    Write,
    /// A value shall go, unless a place of the project gives it.
    Remove(usize),
}

#[derive(Default)]
pub(crate) struct KindCard {
    pub(super) draft: Draft,
    /// The script it goes into, as the project calls it.
    file: String,
    /// The value that is open to be changed.
    open: Option<usize>,
    shows_icons: bool,
    shows_script: bool,
    fault: Option<String>,
    wants: Vec<Wants>,
    asks: Asks,
}

pub(crate) type KindView = View<KindCard>;

/// `value 2 name`, for one of the rows of a value.
fn of_value(at: usize, part: &str) -> String {
    format!("value {at} {part}")
}

/// The number behind a word, as in `icon 7`.
fn number_of(id: &str, word: &str) -> Option<usize> {
    id.strip_prefix(word)?.strip_prefix(' ')?.parse().ok()
}

/// Which value a row is about, and which part of it.
fn part_of(id: &str) -> Option<(usize, &str)> {
    let (at, part) = id.strip_prefix("value ")?.split_once(' ')?;
    Some((at.parse().ok()?, part))
}

fn large(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn written(text: &str, hint: &str) -> Holds {
    Holds::Text { text: text.to_owned(), hint: hint.to_owned(), is_code: false, is_wrong: false }
}

fn in_code(text: &str, hint: &str, is_wrong: bool) -> Holds {
    Holds::Text { text: text.to_owned(), hint: hint.to_owned(), is_code: true, is_wrong }
}

fn choice<'a>(names: impl IntoIterator<Item = &'a str>, chosen: usize) -> Holds {
    Holds::Choice { names: names.into_iter().map(str::to_owned).collect(), chosen }
}

fn color(color: Color, has_opacity: bool) -> Holds {
    let offers = COLORS.iter().map(|(_, rgb)| color_of(*rgb)).collect();
    Holds::Color { color, usual: String::new(), has_opacity, offers, title: "Colors of markers".to_owned() }
}

impl KindCard {
    pub(super) fn of(draft: Draft, file: String) -> Self {
        let mut card = Self { draft, file, ..Self::default() };
        card.begin();
        card
    }

    /// The keyboard goes to the name when the card opens.
    pub(crate) fn begin(&mut self) {
        self.asks.keyboard_in(PAGE, NAME);
    }

    pub(crate) const fn title(&self) -> &'static str {
        if self.draft.old.is_some() { "Kind of Marker" } else { "New Kind of Marker" }
    }

    /// Whether something would be lost with it.
    pub(crate) fn is_changed(&self) -> bool {
        self.draft.is_changed()
    }

    pub(crate) const fn has_wants(&self) -> bool {
        !self.wants.is_empty()
    }

    pub(crate) fn take_wants(&mut self) -> Vec<Wants> {
        std::mem::take(&mut self.wants)
    }

    /// Says why something can't be done.
    pub(crate) fn refuse(&mut self, why: String) {
        self.fault = Some(why);
    }

    pub(crate) fn remove(&mut self, at: usize) {
        self.draft.remove(at);
        (self.open, self.fault) = (None, None);
        self.asks.keyboard_in(PAGE, ADD);
    }

    fn page(&self) -> Page {
        let (draft, kind) = (&self.draft, &self.draft.kind);
        let mut blocks = Vec::new();
        let mut row = |id: &str, name: &str, holds: Holds, help: &str| {
            blocks.push(Block::Row(PageRow::new(id, name, holds).helped(help)));
        };
        if draft.old.is_none() {
            row(BEGIN, "Begin With", choice(BEGINS, draft.ready.map_or(0, |(which, _)| which + 1)), "");
            if let Some((_, goes_along)) = draft.ready {
                row(RULE, "Its Script", Holds::Switch(goes_along), "A script that makes it work goes along with each one you place");
            }
        }
        let is_wrong = !kind.name.is_empty() && draft.name_is_wrong().is_some();
        row(NAME, "Name", in_code(&kind.name, "SpawnPoint", is_wrong), "");
        row(ABOUT, "Description", written(&kind.about, "Where a team begins"), "");
        let name = ICONS[kind.icon];
        let button = Tool::opens(ICON, large(name)).with_icon(Icon::named(icon_of(name)));
        let mut icon = PageRow::new("icon row", "Icon", Holds::Button(button));
        if self.shows_icons {
            let icons = ICONS.iter().enumerate().map(|(at, name)| {
                let icon = Icon::named(icon_of(name));
                Tool::new(format!("{ICON} {at}"), "").with_icon(icon).with_tip(large(name)).chosen(at == kind.icon)
            });
            icon = icon.with_below(vec![Block::Tools(icons.collect())]);
        }
        blocks.push(Block::Row(icon));
        let mut row = |id: &str, name: &str, holds: Holds, help: &str| {
            blocks.push(Block::Row(PageRow::new(id, name, holds).helped(help)));
        };
        row(COLOR, "Color", color(color_of(kind.color), false), "");
        let shape = SHAPES.iter().position(|(shape, ..)| *shape == kind.shape).unwrap_or(0);
        row(SHAPE, "Shape", choice(SHAPES.map(|(_, name, _)| name), shape), SHAPES[shape].2);
        let each = self.can_be_each();
        if !each.is_empty() {
            let chosen = each.iter().position(|at| Some(*at) == kind.each).map_or(0, |at| at + 1);
            let names = std::iter::once("Nothing").chain(each.iter().map(|at| &*kind.values[*at].name));
            let help = if chosen > 0 { "A scene without a place for each of them is marked as wrong" } else { "" };
            row(EACH, "One for Each", choice(names, chosen), help);
        }
        blocks.push(Block::noted("Values", if kind.values.is_empty() { "what each place has its own of" } else { "" }));
        for (at, value) in kind.values.iter().enumerate() {
            blocks.push(Block::Row(self.value(at, value)));
        }
        blocks.push(Block::Tools(vec![Tool::new(ADD, "Add a Value").with_icon(Some(Icon::ADD))]));
        let mut goes = format!("Goes into {} as a component.", self.file);
        if !draft.renamed().is_empty() {
            goes.push_str(" You see every file that says an old name before anything is written.");
        }
        blocks.push(Block::quiet(goes));
        blocks.push(Block::Tools(vec![Tool::new(SCRIPT, if self.shows_script { "Hide the Script" } else { "Show the Script" })]));
        if self.shows_script {
            let lines: Vec<String> = draft.shown().lines().map(str::to_owned).collect();
            blocks.push(Block::Code { lines: colored(&lines), is_framed: true });
        }
        Page { is_small: true, blocks, ..Page::new("kind", "", "") }
    }

    /// The values that a scene can have one place for each of.
    fn can_be_each(&self) -> Vec<usize> {
        let values = self.draft.kind.values.iter().enumerate();
        values.filter(|(_, value)| !value.name.is_empty() && can_be_each(value)).map(|(at, _)| at).collect()
    }

    /// The row of a value, with all that can be changed below it while it is open.
    fn value(&self, at: usize, value: &Value) -> PageRow {
        let name = if value.name.is_empty() { "New value" } else { &*value.name };
        let is_open = self.open == Some(at);
        let begins = if value.ty == Type::OneOf { value.choices.trim() } else { value.usual.trim() };
        let says = if begins.is_empty() { value.ty.is_called().to_owned() } else { format!("{}, {begins}", value.ty.is_called()) };
        let button = Tool::opens(format!("value {at}"), says).with_tip(if is_open { "Close it again" } else { "Change it" }).chosen(is_open);
        let gone = Tool::new(format!("remove {at}"), "").with_icon(Some(Icon::TRASH)).with_tip(format!("Remove {}", name.to_lowercase()));
        let row = PageRow::new(format!("value row {at}"), name, Holds::Button(button)).with_tool(gone);
        if is_open { row.with_below(self.parts_of(at, value)) } else { row }
    }

    fn parts_of(&self, at: usize, value: &Value) -> Vec<Block> {
        let mut rows = Vec::new();
        let mut row = |part: &str, name: &str, holds: Holds, help: &str| {
            rows.push(Block::Row(PageRow::new(of_value(at, part), name, holds).helped(help)));
        };
        let is_wrong = !value.name.is_empty() && why_no_name(&value.name).is_some();
        row(NAME, "Name", in_code(&value.name, "team", is_wrong), "");
        match &value.ty {
            Type::Other(ty) => {
                let says = Holds::Value { says: ty.clone(), tone: None, place: String::new() };
                row(TYPE, "Type", says, "Only the text of the script changes this one");
            }
            ty => {
                let chosen = TYPES.iter().position(|(one, _)| one == ty).unwrap_or(0);
                row(TYPE, "Type", choice(TYPES.iter().map(|(_, name)| *name), chosen), "");
            }
        }
        let words = value.words();
        if value.ty == Type::OneOf {
            row(CHOICES, "Choices", in_code(&value.choices, "red, blue", false), "With a comma between them");
        }
        let usual = value.usual.trim();
        let holds = match &value.ty {
            Type::YesNo => Some(Holds::Switch(usual == "true")),
            Type::OneOf if words.is_empty() => None,
            Type::OneOf => {
                let chosen = words.iter().position(|word| word == usual).unwrap_or(0);
                Some(choice(words.iter().map(String::as_str), chosen))
            }
            Type::Color => match parse_tint(if usual.is_empty() { value.ty.begins() } else { usual }) {
                Some(tint) => Some(color(tint, tint.a < 1.0)),
                None => Some(in_code(usual, value.ty.begins(), true)),
            },
            Type::Text => Some(written(&value.usual, "")),
            Type::File(_) => Some(in_code(&value.usual, "a file of the project", false)),
            Type::Number | Type::Whole | Type::Other(_) => Some(in_code(&value.usual, value.ty.begins(), false)),
        };
        if let Some(holds) = holds {
            row(USUAL, "Usually", holds, "");
        }
        if value.ty.is_number() {
            row(LOW, "Smallest", in_code(&value.low, "any", false), "");
            row(HIGH, "Largest", in_code(&value.high, "any", false), "");
        }
        row(ABOUT, "Description", written(&value.hint, "Stands in the Inspector"), "");
        rows
    }

    fn pressed(&mut self, id: &str) {
        match id {
            CANCEL => self.wants.push(Wants::Close),
            WRITE => self.wants.push(Wants::Write),
            ICON => self.shows_icons = !self.shows_icons,
            SCRIPT => self.shows_script = !self.shows_script,
            ADD => {
                let at = self.draft.add();
                (self.open, self.fault) = (Some(at), None);
                self.asks.keyboard_in(PAGE, of_value(at, NAME));
            }
            _ => {
                if let Some(at) = number_of(id, ICON) {
                    self.draft.kind.icon = at.min(ICONS.len() - 1);
                    self.shows_icons = false;
                    self.asks.keyboard_in(PAGE, ICON);
                } else if let Some(at) = number_of(id, "remove") {
                    self.wants.push(Wants::Remove(at));
                } else if let Some(at) = number_of(id, "value") {
                    self.open = Some(at).filter(|at| self.open != Some(*at));
                }
            }
        }
    }

    fn changed(&mut self, event: DetailsEvent) {
        match event {
            DetailsEvent::Pressed(id) => return self.pressed(&id),
            DetailsEvent::Entered(_) => return self.wants.push(Wants::Write),
            DetailsEvent::Picked(_) | DetailsEvent::Left(_) | DetailsEvent::Number(..) => return,
            DetailsEvent::Chose(id, at) => self.chose(&id, at),
            DetailsEvent::Switched(id, is_on) if id == RULE => {
                self.draft.ready = self.draft.ready.map(|(which, _)| (which, is_on));
            }
            DetailsEvent::Switched(id, is_on) => self.set(&id, is_on.to_string()),
            DetailsEvent::Typed(id, text) => self.set(&id, text),
            DetailsEvent::Colored(id, color) if id == COLOR => {
                // A marker is never seen through, so what follows the six digits doesn't matter.
                let digits = color_to_hex(color);
                let rgb = digits.get(1..7).and_then(|digits| u32::from_str_radix(digits, 16).ok());
                self.draft.kind.color = rgb.unwrap_or(self.draft.kind.color);
            }
            DetailsEvent::Colored(id, color) => {
                let was = part_of(&id).and_then(|(at, _)| self.draft.kind.values.get(at)).map_or("", |value| &*value.usual);
                let form = Written::of(if was.trim().is_empty() { Type::Color.begins() } else { was });
                self.set(&id, form.write(color));
            }
        }
        self.fault = None;
        self.draft.name_enums();
    }

    fn chose(&mut self, id: &str, at: usize) {
        match id {
            BEGIN => {
                self.draft.begin_with(at.checked_sub(1));
                (self.open, self.shows_icons) = (None, false);
            }
            SHAPE => self.draft.kind.shape = SHAPES[at.min(SHAPES.len() - 1)].0,
            EACH => self.draft.kind.each = at.checked_sub(1).and_then(|at| self.can_be_each().get(at).copied()),
            _ => match part_of(id) {
                Some((of, TYPE)) => {
                    self.draft.set_type(of, TYPES[at.min(TYPES.len() - 1)].0.clone());
                    // The words to choose from are asked for at once.
                    let asks = self.draft.kind.values.get(of).is_some_and(|value| value.ty == Type::OneOf && value.choices.is_empty());
                    if asks {
                        self.asks.keyboard_in(PAGE, of_value(of, CHOICES));
                    }
                }
                Some((of, _)) => {
                    let word = self.draft.kind.values.get(of).and_then(|value| value.words().get(at).cloned());
                    self.set(id, word.unwrap_or_default());
                }
                None => {}
            },
        }
    }

    /// Another text for the kind or for a part of a value.
    fn set(&mut self, id: &str, text: String) {
        let kind = &mut self.draft.kind;
        match id {
            // A kind begins with a capital letter, so nobody has to think of that.
            NAME if kind.name.is_empty() => kind.name = large(&text),
            NAME => kind.name = text,
            ABOUT => kind.about = text,
            _ => {
                let Some((value, part)) = part_of(id).and_then(|(at, part)| Some((kind.values.get_mut(at)?, part))) else { return };
                match part {
                    NAME => value.name = text,
                    USUAL => value.usual = text,
                    LOW => value.low = text,
                    HIGH => value.high = text,
                    CHOICES => value.choices = text,
                    ABOUT => value.hint = text,
                    _ => {}
                }
            }
        }
    }
}

impl ViewModel for KindCard {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        parts.details(PAGE, self.page());
        if let Some(fault) = &self.fault {
            parts.words(FAULT, fault.as_str(), Tone::Danger);
        }
        let does = if self.draft.old.is_some() { "Save" } else { "Add the Kind" };
        let write = Tool::new(WRITE, does).with_variant(Variant::Primary).with_tip("Writes the script, and one undo takes it back (Enter)");
        let leave = Tool::new(CANCEL, "Cancel").with_variant(Variant::Secondary).with_tip("Close it without writing (Esc)");
        parts.foot(FOOT, "", vec![leave, write]);
        parts.without_ground();
    }

    fn heard(&mut self, _part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match said {
            Said::Pressed(button) => self.pressed(&button),
            Said::Details(event) => self.changed(event),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, _spot: Spot, key: Key, _mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        let leaves = key == Key::Escape;
        if leaves {
            self.wants.push(Wants::Close);
        }
        leaves
    }
}

#[cfg(test)]
impl KindCard {
    /// Begins with a ready kind and wants it written, as two presses do.
    pub(crate) fn begin_with(&mut self, which: usize) {
        self.changed(DetailsEvent::Chose(BEGIN.to_owned(), which + 1));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::Kind;
    use super::*;

    fn typed(card: &mut KindCard, id: &str, text: &str) {
        card.changed(DetailsEvent::Typed(id.to_owned(), text.to_owned()));
    }

    /// All rows of the card, also those below others, with what they hold.
    fn rows(card: &KindCard) -> Vec<PageRow> {
        fn all(blocks: Vec<Block>, found: &mut Vec<PageRow>) {
            for block in blocks {
                if let Block::Row(mut row) = block {
                    let below = std::mem::take(&mut row.below);
                    found.push(row);
                    all(below, found);
                }
            }
        }
        let mut found = Vec::new();
        all(card.page().blocks, &mut found);
        found
    }

    fn holds(card: &KindCard, id: &str) -> Holds {
        let rows = rows(card);
        rows.iter().find(|row| row.id == id).unwrap_or_else(|| panic!("no row {id}")).holds.clone()
    }

    #[test]
    fn a_kind_is_made_from_nothing_with_a_value_to_choose_from() {
        let mut card = KindCard::of(Draft::default(), "scripts/Markers.hor".into());
        assert!(!card.is_changed());
        // The first letter is a capital, and so the whole name.
        typed(&mut card, NAME, "g");
        typed(&mut card, NAME, "Gate");
        typed(&mut card, ABOUT, "Where a team begins");
        card.pressed(ADD);
        typed(&mut card, "value 0 name", "side");
        let choice = TYPES.iter().position(|(ty, _)| *ty == Type::OneOf).unwrap();
        card.changed(DetailsEvent::Chose("value 0 type".into(), choice));
        assert!(rows(&card).iter().all(|row| row.id != "value 0 usual"), "there is nothing to choose from yet");
        typed(&mut card, "value 0 choices", "red, blue");
        card.changed(DetailsEvent::Chose("value 0 usual".into(), 1));
        card.changed(DetailsEvent::Chose(EACH.into(), 1));
        card.changed(DetailsEvent::Chose(SHAPE.into(), 1));
        card.changed(DetailsEvent::Colored(COLOR.into(), color_of(0xE8655F)));
        card.pressed(ICON);
        card.pressed(&format!("{ICON} 0"));
        assert!(!card.shows_icons && card.is_changed());
        let text = card.draft.script("").unwrap();
        for part in [
            "enum Side { red, blue }",
            "/// Where a team begins",
            "@marker(icon: person, color: 0xE8655F, shape: figure)",
            "@needs(each: side)",
            "component Gate {",
            "side: Side = blue,",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert_eq!(card.draft.wrong(), None);
    }

    #[test]
    fn a_value_shows_only_what_its_type_has() {
        let mut card = KindCard::of(Draft::default(), String::new());
        card.pressed(ADD);
        let parts = |card: &KindCard| {
            let rows = rows(card);
            let parts = rows.iter().filter_map(|row| part_of(&row.id)).filter(|(_, part)| part.parse::<usize>().is_err());
            parts.map(|(_, part)| part.to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(parts(&card), [NAME, TYPE, USUAL, LOW, HIGH, ABOUT]);
        for (ty, wanted) in [
            (Type::YesNo, vec![NAME, TYPE, USUAL, ABOUT]),
            (Type::OneOf, vec![NAME, TYPE, CHOICES, ABOUT]),
            (Type::Color, vec![NAME, TYPE, USUAL, ABOUT]),
        ] {
            let at = TYPES.iter().position(|(one, _)| *one == ty).unwrap();
            card.changed(DetailsEvent::Chose("value 0 type".into(), at));
            assert_eq!(parts(&card), wanted, "{ty:?}");
        }
        // A color is picked, and written as the file has it.
        assert!(matches!(holds(&card, "value 0 usual"), Holds::Color { .. }));
        card.changed(DetailsEvent::Colored("value 0 usual".into(), color_of(0x5AA9E6)));
        assert_eq!(card.draft.kind.values[0].usual.to_ascii_uppercase(), "0X5AA9E6");
        // A press on its row closes it.
        card.pressed("value 0");
        assert_eq!(parts(&card), Vec::<String>::new());
        // Without it nothing is left to have one for each of.
        card.remove(0);
        assert!(card.draft.kind.values.is_empty() && rows(&card).iter().all(|row| row.id != EACH));
    }

    #[test]
    fn a_ready_kind_brings_its_script_unless_somebody_leaves_it_out() {
        let mut card = KindCard::of(Draft::default(), String::new());
        card.begin_with(3);
        assert!(!card.is_changed(), "nothing is lost that isn't back with one press");
        assert!(card.draft.script("").unwrap().contains("behaviour CheckpointRule()"));
        card.changed(DetailsEvent::Switched(RULE.into(), false));
        assert!(!card.draft.script("").unwrap().contains("behaviour"));
        card.changed(DetailsEvent::Chose(BEGIN.into(), 0));
        assert_eq!(card.draft.kind, Kind::empty());
        // One that is there already begins with itself.
        let old = Kind { name: "Gate".into(), ..Kind::empty() };
        let draft = Draft::new(old.clone(), Some((old, "Markers.hor".into(), String::new())), BTreeMap::new());
        let card = KindCard::of(draft, "Markers.hor".into());
        assert!(rows(&card).iter().all(|row| row.id != BEGIN) && !card.is_changed());
    }

    #[test]
    fn every_icon_of_a_kind_is_in_the_font() {
        for name in ICONS {
            assert!(Icon::named(icon_of(name)).is_some(), "{name}");
        }
    }
}
