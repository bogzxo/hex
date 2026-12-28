//! The box for a new name, at the name itself, and every place the name is used beneath it, as it
//! will read afterwards. A breakpoint asks for its condition in the same box.

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use glam::{Vec2, vec2};
use horizon_core::{Origin, Rect};
use horizon_input::{Key, Modifiers};
use horizon_layout::Style;
use horizon_syntax::{Highlighter, LineState};
use horizon_tooling::{Place, PositionEncodingKind};
use horizon_ui::lists::{LineNumber, LineSign, LineSource, ListLine};
use horizon_ui::look::files::kind_of;
use horizon_ui::look::space;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx, WidgetId};

use super::HexApp;
use super::rooms::{Reference, ReferenceFile, ReferenceLines};
use crate::words::counted;

const WIDTH: f32 = 460.0;
const LIST_WIDTH: f32 = 640.0;
/// The most of the list that is in view.
const LIST_ROWS: usize = 10;
/// Between the card and the line of the name.
const GAP: f32 = space::TIGHT;

const NAME: &str = "name";
const HINT: &str = "hint";
const PLACES: &str = "places";

/// What the card says when it is left without an answer.
pub(super) const DISMISS: &str = "dismiss";

/// A line of code with a name in it, or the file that the ones below it are in.
enum Row {
    File(ReferenceFile),
    Line { number: usize, code: String, names: Vec<Range<usize>> },
}

/// The places of a name with the lines they are on, a line once however often it has the name.
struct RenameList {
    rows: Vec<Row>,
    /// The largest number of a line.
    most: usize,
    files: usize,
    places: usize,
}

impl RenameList {
    fn new(lines: ReferenceLines) -> Self {
        let places = lines.names.len();
        let mut rows: Vec<Row> = Vec::new();
        let mut files = lines.files.into_iter().peekable();
        let (mut many, mut most) = (0, 0);
        for ((code, number), (row, start, length)) in lines.text.split('\n').zip(lines.numbers).zip(lines.names) {
            let (name, now) = (start..start + length, number as usize);
            most = most.max(now);
            if let Some(file) = files.next_if(|file| file.row == row) {
                many += 1;
                rows.push(Row::File(file));
            } else if let Some(Row::Line { number, names, .. }) = rows.last_mut()
                && *number == now
            {
                names.push(name);
                continue;
            }
            rows.push(Row::Line { number: now, code: code.to_owned(), names: vec![name] });
        }
        Self { rows, most, files: many, places }
    }

    fn hint(&self) -> String {
        let places = counted(self.places, "place");
        let files = counted(self.files, "file");
        format!("{places} in {files} \u{b7} Enter renames \u{b7} Escape cancels")
    }
}

/// `code` with `name` in every one of its places, and where it is then.
fn with_name(code: &str, places: &[Range<usize>], name: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::new();
    let mut from = 0;
    let mut names = Vec::new();
    for place in places {
        text.push_str(&code[from..place.start]);
        names.push(text.len()..text.len() + name.len());
        text.push_str(name);
        from = place.end;
    }
    text.push_str(&code[from..]);
    (text, names)
}

/// The list with the name as it was typed so far.
struct Renamed {
    list: Rc<RenameList>,
    name: String,
    /// The colors of the language that the name is in.
    reader: Option<Highlighter>,
}

impl LineSource for Renamed {
    fn count(&self) -> usize {
        self.list.rows.len()
    }

    fn line(&self, at: usize) -> ListLine {
        match &self.list.rows[at] {
            Row::File(file) => ListLine {
                sign: Some(LineSign::File(kind_of(Path::new(&file.name)).0)),
                name: file.name.clone(),
                is_bold: true,
                note: file.folder.clone(),
                says: vec![(file.places.to_string(), Tone::Neutral)],
                ..ListLine::default()
            },
            Row::Line { number, code, names } => {
                let (name, mut places) = with_name(code, names, &self.name);
                let read = |reader: &Highlighter| reader.highlight_line(&name, &LineState::default()).spans;
                ListLine {
                    number: Some(LineNumber { now: *number, most: self.list.most }),
                    is_code: true,
                    spans: self.reader.as_ref().map(read).unwrap_or_default(),
                    marked: places.remove(0),
                    also_marked: places,
                    name,
                    ..ListLine::default()
                }
            }
        }
    }

    fn is_head(&self, _at: usize) -> bool {
        false
    }

    /// It stays where it is while the name is typed.
    fn id(&self, at: usize) -> Option<u64> {
        Some(at as u64)
    }

    fn parent(&self, _at: usize) -> Option<usize> {
        None
    }
}

pub(super) type RenameCard = View<NewName>;

/// What is typed in place of `original`, and what that does.
pub(super) struct NewName {
    original: String,
    typed: String,
    hint: String,
    /// It stands over the name instead of beneath it, with the field at its foot.
    is_above: bool,
    list: Option<Rc<Renamed>>,
    asks: Asks,
}

impl NewName {
    fn new(original: String, is_above: bool) -> Self {
        let mut asks = Asks::default();
        asks.keyboard(NAME);
        Self { typed: original.clone(), original, hint: "Looking for the places\u{2026}".to_owned(), is_above, list: None, asks }
    }

    fn set_list(&mut self, list: RenameList, reader: Option<Highlighter>) {
        self.hint = list.hint();
        self.list = Some(Rc::new(Renamed { list: Rc::new(list), name: self.name().to_owned(), reader }));
    }

    /// What the places are called now, the old name while there is no other.
    fn name(&self) -> &str {
        Some(self.typed.trim()).filter(|typed| !typed.is_empty()).unwrap_or(&self.original)
    }

    fn types(&mut self, typed: String) {
        self.typed = typed;
        if let Some(before) = &self.list {
            let (list, reader) = (Rc::clone(&before.list), before.reader.clone());
            self.list = Some(Rc::new(Renamed { list, name: self.name().to_owned(), reader }));
        }
    }
}

impl ViewModel for NewName {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        parts.stands_over_the_rest();
        let field = |parts: &mut Parts| parts.field(NAME, Field { hint: "New name", ..Field::new(&self.typed) });
        if !self.is_above {
            field(parts);
            parts.words(HINT, self.hint.as_str(), Tone::Neutral);
        }
        if let Some(list) = &self.list {
            parts.list(PLACES, Rows::new(Rc::clone(list) as Rc<dyn LineSource>));
        }
        if self.is_above {
            parts.words(HINT, self.hint.as_str(), Tone::Neutral);
            field(parts);
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match (part, said) {
            (NAME, Said::Typed(typed)) => self.types(typed),
            (NAME, Said::Entered) => ctx.emit(Action::Submitted(self.typed.clone())),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    /// The arrow keys move the list while the name keeps the keyboard.
    fn key(&mut self, spot: Spot, key: Key, _mods: Modifiers, ctx: &mut EventCtx) -> bool {
        match key {
            Key::Escape => ctx.emit(Action::Custom(DISMISS.to_owned())),
            Key::Up if spot == Spot::Field(NAME) => self.asks.scroll(PLACES, -1.0),
            Key::Down if spot == Spot::Field(NAME) => self.asks.scroll(PLACES, 1.0),
            _ => return false,
        }
        true
    }

    fn pressed_beside(&mut self, ctx: &mut EventCtx) -> bool {
        ctx.emit(Action::Custom(DISMISS.to_owned()));
        true
    }
}

/// What is on the screen while a new name is typed.
pub(super) struct RenamePrompt {
    pub(super) card: WidgetId,
    /// The name on the screen, from which the card hangs.
    name_at: Rect,
    pub(super) previous_focus: Option<WidgetId>,
    /// The name as it is now.
    pub(super) original: String,
}

impl HexApp {
    /// Opens the box over the name `original` at `name_at`, all of it selected.
    pub(super) fn rename_open(&mut self, original: String, name_at: Rect) -> RenamePrompt {
        let previous_focus = self.ui.focused();
        let viewport = self.ui.viewport();
        let mut card = RenameCard::of(NewName::new(original.clone(), false));
        // Where all of the list would fit, whether there will be one or not: the card must not jump.
        let most = card.height_with(LIST_WIDTH, 0) + LIST_ROWS as f32 * self.ui.theme.rows().list;
        let beneath = viewport.bottom() - name_at.bottom() - GAP;
        card.is_above = beneath < most && name_at.y > beneath;
        card.set_code_font(&self.theme.code_font_face());
        let card = self.ui.add(card);
        let z = self.popup_next_z();
        self.ui.set_z(card, z);
        self.ui.set_modal(card, true);
        self.ui.set_keyboard_focus(Some(card));
        let prompt = RenamePrompt { card, name_at, previous_focus, original };
        self.rename_place(&prompt);
        prompt
    }

    /// What the card says beneath the box.
    pub(super) fn rename_set_hint(&mut self, prompt: &RenamePrompt, hint: &str) {
        if let Some(card) = self.ui.get_mut::<RenameCard>(prompt.card) {
            hint.clone_into(&mut card.hint);
        }
    }

    /// Hangs the card from the name.
    pub(super) fn rename_place(&mut self, prompt: &RenamePrompt) {
        let viewport = self.ui.viewport();
        let Some(card) = self.ui.get::<RenameCard>(prompt.card) else { return };
        let (at, is_above) = (prompt.name_at, card.is_above);
        let room = if is_above { at.y - viewport.y } else { viewport.bottom() - at.bottom() };
        let width = if card.list.is_some() { LIST_WIDTH } else { WIDTH };
        let width = width.min(viewport.width - GAP * 2.0);
        let height = card.height_with(width, LIST_ROWS).min(room - GAP * 2.0).max(card.height_with(width, 0));
        // The new name stands right beneath the old one.
        let x = (at.x - space::EDGE - space::NEAR).min(viewport.right() - width - GAP).max(viewport.x + GAP);
        let y = if is_above { at.y - GAP - height } else { at.bottom() + GAP };
        self.rename_put(prompt.card, vec2(x, y), vec2(width, height));
    }

    fn rename_put(&mut self, id: WidgetId, position: Vec2, size: Vec2) {
        let there = |style: &Style| style.position == position && style.size == size;
        if self.ui.style(id).is_some_and(there) {
            return;
        }
        let style = Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position,
            size,
            min: size,
            max: size,
            ..Style::default()
        };
        self.ui.set_style(id, style);
    }

    /// Shows the places a server found, or that it did not say.
    pub(super) fn rename_take_places(
        &mut self,
        prompt: &RenamePrompt,
        places: &[Place],
        encoding: PositionEncodingKind,
        from: &Path,
    ) {
        let mut references: Vec<Reference> = places
            .iter()
            .filter(|place| place.range.start.line == place.range.end.line)
            .map(Reference::from)
            .collect();
        let list = (!references.is_empty()).then(|| RenameList::new(self.rooms_reference_lines(&mut references, encoding, from)));
        if let Some(card) = self.ui.get_mut::<RenameCard>(prompt.card) {
            let ending = from.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
            match list {
                Some(list) => card.set_list(list, Highlighter::for_extension(ending)),
                None => "Enter renames \u{b7} Escape cancels".clone_into(&mut card.hint),
            }
        }
        self.rename_place(prompt);
    }

    #[cfg(test)]
    pub(super) fn rename_list_text(&self, prompt: &RenamePrompt) -> String {
        let card = self.ui.get::<RenameCard>(prompt.card).expect("the card");
        let list = card.list.as_ref().expect("the list");
        let lines = (0..list.count()).map(|at| list.line(at)).filter(|line| line.is_code);
        lines.map(|line| line.name).collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_replaced_in_all_of_its_places_in_a_line() {
        let file = |row, name: &str, places| ReferenceFile { row, name: name.to_owned(), folder: "src".to_owned(), places };
        let list = RenameList::new(ReferenceLines {
            text: "run(run(1))\nrun(run(1))\nrun()".to_owned(),
            numbers: vec![4, 4, 2],
            names: vec![(0, 0, 3), (1, 4, 3), (2, 0, 3)],
            files: vec![file(0, "a.rs", 2), file(2, "b.rs", 1)],
        });
        assert_eq!(list.hint(), "3 places in 2 files \u{b7} Enter renames \u{b7} Escape cancels");
        let mut name = NewName::new("run".to_owned(), false);
        name.set_list(list, None);
        name.types("start".to_owned());
        let lines = |name: &NewName| -> Vec<ListLine> {
            let list = name.list.as_ref().expect("the list");
            (0..list.count()).map(|at| list.line(at)).collect()
        };
        let seen = lines(&name);
        let names: Vec<_> = seen.iter().map(|line| line.name.as_str()).collect();
        assert_eq!(names, ["a.rs", "start(start(1))", "b.rs", "start()"]);
        assert!(seen[0].sign == Some(LineSign::File(kind_of(Path::new("a.rs")).0)), "it is a file of Rust");
        assert_eq!((seen[0].note.as_str(), &*seen[0].says), ("src", &[("2".to_owned(), Tone::Neutral)][..]));
        assert_eq!((seen[1].marked.clone(), seen[1].also_marked.clone()), (0..5, vec![6..11]));
        // Without a name it reads as before.
        name.types(" ".to_owned());
        assert_eq!(lines(&name)[3].name, "run()");
    }
}
