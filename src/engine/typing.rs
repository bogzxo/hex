//! What is typed in the Engine workspace: a field of the Inspector, a name in the Scene Tree, what a list is searched for.
//!
//! There is one at a time. It is drawn over what it is about ([`EngineWorkspaceView::edit_spot`]), or at the top of the list that
//! it is typed for (`menus.rs`).

use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_ui::settings::LineEdit;
use horizon_ui::{EventCtx, Paint, Theme};

use super::{Edit, EngineWorkspaceView, Hit, Region, environment3d, inspector, marker_list};
use horizon_ui::look::parts;
use horizon_ui::look::{Icon, State, corner, height, icon, line, space, text};

/// Two presses closer together than this are one that picks a word.
const AGAIN: f64 = 0.36;

/// A line of text that somebody types in, with what the pointer and the keys do in it.
pub(super) struct Field {
    line: LineEdit,
    /// What stood there when it was opened.
    before: String,
    /// The pointer was pressed on the text and is still down.
    is_held: bool,
    /// When the last press on the text was, and how many there were in a row.
    pressed: (f64, u8),
}

pub(super) struct Editor {
    pub kind: Edit,
    field: Field,
    /// Something was typed or deleted. Without it nothing is written.
    pub is_touched: bool,
    /// Which number of a field with several is typed, and all of them as they were.
    pub axis: Option<(usize, String)>,
    /// Why the document didn't take the text.
    pub fault: Option<String>,
    /// Those that are chosen have different values there. Nothing is written until somebody types one.
    pub differs: bool,
}

/// Where the text that is typed was drawn: the field, the room for the text in it, and how far that is scrolled.
#[derive(Clone, Copy)]
pub(super) struct Typed {
    pub field: Rect,
    room: Rect,
    scroll: f32,
}

impl Field {
    /// All of it is marked, so that the first letter takes its place.
    pub fn new(text: String) -> Self {
        let mut line = LineEdit::new(text.clone());
        line.select_all();
        Self { line, before: text, is_held: false, pressed: (f64::NEG_INFINITY, 0) }
    }

    pub fn text(&self) -> &str {
        self.line.text()
    }

    /// Whether what is typed next stands before everything else.
    pub fn is_at_start(&self) -> bool {
        self.line.selection().map_or(self.line.caret(), |(from, _)| from) == 0
    }

    /// Answers whether there was something to put in.
    pub fn insert(&mut self, typed: &str) -> bool {
        self.line.insert(typed)
    }

    /// What stood there when it was opened. Answers whether that is something else.
    pub fn take_back(&mut self) -> bool {
        if self.text() == self.before {
            return false;
        }
        self.line.set_text(self.before.clone());
        self.line.select_all();
        true
    }

    /// A key that edits the text or moves about in it. Answers whether the text is another one after it.
    pub fn key(&mut self, ctx: &mut EventCtx, key: Key, modifiers: Modifiers) -> bool {
        let before = self.line.len();
        if matches!(key, Key::C | Key::X) && modifiers.primary() {
            if self.line.selection().is_some() {
                ctx.copy_text(self.line.selected_text().to_owned());
                if key == Key::X {
                    self.line.insert("");
                }
            }
        } else {
            self.line.key(key, modifiers);
        }
        // Moving about in it changes nothing. A key that deletes always leaves less.
        self.line.len() != before
    }

    /// The pointer on the text: it puts the caret somewhere, marks a part, and twice in a row a word. Answers whether the
    /// event was for it.
    pub fn point(&mut self, ctx: &mut EventCtx, event: &Event, typed: Typed) -> bool {
        let InputEvent::Pointer(pointer) = &event.event else { return false };
        self.line.scroll = typed.scroll;
        let place = |line: &LineEdit| line.place_at(&Font::ui(), text::NAME, pointer.position.x - typed.room.x);
        match pointer.phase {
            Phase::Down if pointer.button == MouseButton::Left && typed.field.contains(pointer.position) => {
                let at = place(&self.line);
                let is_again = (0.0..AGAIN).contains(&(event.time - self.pressed.0));
                self.pressed = (event.time, if is_again { self.pressed.1 % 3 + 1 } else { 1 });
                match self.pressed.1 {
                    1 => self.line.move_to(at, event.modifiers.shift),
                    2 => self.mark_word(at),
                    _ => self.line.select_all(),
                }
                self.is_held = true;
                ctx.focus();
                ctx.capture();
            }
            Phase::Move if self.is_held => {
                // A word or the whole that was picked stays as it is.
                if self.pressed.1 == 1 {
                    let at = place(&self.line);
                    self.line.move_to(at, true);
                }
            }
            Phase::Up | Phase::Cancel if self.is_held => {
                self.is_held = false;
                ctx.release();
            }
            _ => return false,
        }
        ctx.consume();
        ctx.redraw();
        true
    }

    /// The word at a place of the text, or what stands there alone.
    fn mark_word(&mut self, at: usize) {
        let letters: Vec<char> = self.text().chars().collect();
        let is_word = |at: usize| letters.get(at).is_some_and(|letter| letter.is_alphanumeric() || matches!(letter, '_' | '.'));
        let (mut from, mut to) = (at.min(letters.len()), at.min(letters.len()));
        while from > 0 && is_word(from - 1) {
            from -= 1;
        }
        while is_word(to) {
            to += 1;
        }
        self.line.move_to(from, false);
        self.line.move_to(to, true);
    }

    /// Draws it into `area`, over what is there. `before` is where it was drawn the last time.
    pub fn paint(&self, (canvas, font, t): (&mut Canvas, &Font, &Theme), area: Rect, looks: Looks<'_>, before: Option<Typed>) -> Typed {
        // What was there doesn't shine through.
        canvas.rounded_rect(area, corner::FIELD, t.panel().with_alpha(1.0));
        parts::field(canvas, t, area, true, State::Pressed);
        if looks.is_wrong {
            canvas.stroke_rect(area, corner::FIELD, line::THIN, t.wrong());
        }
        let mut x = area.x + space::NEAR;
        if looks.searches {
            parts::sign(canvas, Rect::new(x, area.y, icon::USUAL, area.height), Icon::SEARCH, icon::USUAL, t.quiet());
            x += icon::USUAL + space::NEAR;
        }
        let room = Rect::new(x, area.y, (area.right() - space::NEAR - x).max(0.0), area.height);
        let scroll = parts::typed(canvas, font, t, room, &self.line, looks.hint, before.map_or(0.0, |typed| typed.scroll));
        Typed { field: area, room, scroll }
    }
}

/// What a field shows beside its text.
#[derive(Clone, Copy, Default)]
pub(super) struct Looks<'a> {
    /// While nothing is in it.
    pub hint: &'a str,
    pub searches: bool,
    pub is_wrong: bool,
}

impl Editor {
    pub fn new(kind: Edit, current: String) -> Self {
        Self { kind, field: Field::new(current), is_touched: false, axis: None, fault: None, differs: false }
    }

    pub fn text(&self) -> &str {
        self.field.text()
    }

    /// The value of the whole field. Who types all numbers of one at once can do so in any of them.
    pub fn value(&self, count: usize) -> String {
        let text = self.text().trim();
        match &self.axis {
            Some((axis, raw)) if !text.contains(['(', ',']) => {
                let mut values: Vec<_> = inspector::parts(raw).filter(|part| !part.is_empty()).collect();
                values.resize(count.max(axis + 1), "0");
                values[*axis] = text;
                format!("({})", values.join(", "))
            }
            Some(_) if !text.starts_with('(') => format!("({text})"),
            _ => self.text().to_owned(),
        }
    }

    /// What the field says while nothing is in it, or above it when something is there from the beginning.
    pub fn asks(&self) -> &str {
        match &self.kind {
            Edit::Name(_) => "Entity name",
            Edit::Tree => "Name, t:Component or tag:value",
            Edit::Assets => "Search assets",
            Edit::Values => "Search properties",
            Edit::Component => "Find a component",
            Edit::New => "Find what to make",
            Edit::File => "Find a file",
            Edit::State(_) => "New name of the snapshot",
            Edit::Tag => "Find or make a tag",
            Edit::Find => "Search places",
            Edit::Rename(..) => "New name in every file",
            Edit::DeclareTag => "New tag",
            Edit::Preset => "New preset",
            Edit::Field(_, property) => &property.key,
        }
    }

    /// What was pressed for it, and what it stands at when it has no list.
    pub fn opened_by(&self) -> Option<Hit> {
        match &self.kind {
            Edit::State(_) => Some(Hit::PlayMenu),
            Edit::DeclareTag => Some(Hit::Listed(marker_list::Press::DeclareTag)),
            Edit::Preset => Some(Hit::Environment(environment3d::Press::SavePreset)),
            _ => None,
        }
    }

    /// Whether something is looked for, and not written.
    pub fn searches(&self) -> bool {
        matches!(self.kind, Edit::Tree | Edit::Assets | Edit::Values | Edit::Component | Edit::New | Edit::File | Edit::Tag | Edit::Find)
    }
}

impl EngineWorkspaceView {
    pub(super) fn begin_edit(&mut self, kind: Edit, current: String) {
        self.popover = None;
        self.typed.set(None);
        self.menu_at.set(None);
        self.edit = Some(Editor::new(kind, current));
    }

    /// Where the field to type in is: over what is typed. `None` where that isn't on show.
    pub(super) fn edit_spot(&self, editor: &Editor, hits: &[Region]) -> Option<Rect> {
        let find = |hit: &Hit| hits.iter().rfind(|region| region.hit == *hit).map(|region| region.area);
        match &editor.kind {
            Edit::Name(id) => {
                let row = find(&Hit::Entity(*id))?;
                Some(Rect::new(row.x + 21.0, row.y + 1.0, (row.width - 63.0).max(40.0), row.height - 2.0))
            }
            Edit::Tree => find(&Hit::FilterTree),
            Edit::Assets => find(&Hit::AssetSearch),
            Edit::Values => find(&Hit::FindValues),
            Edit::Component | Edit::New | Edit::File | Edit::State(_) | Edit::Tag | Edit::DeclareTag | Edit::Preset => None,
            Edit::Find => find(&Hit::Listed(marker_list::Press::Search)),
            Edit::Rename(_, name) => find(&Hit::Listed(marker_list::Press::Show(marker_list::Show::Tag(name.clone())))),
            Edit::Field(_, property) => {
                let field = find(&Hit::Property(property.clone()))?;
                let Some((axis, count)) = editor.axis.as_ref().map(|part| part.0).zip(property.kind.axes()) else {
                    return Some(field);
                };
                // Wider than the number was, for one with more digits.
                let wide = (field.width / count as f32).max(84.0).min(field.width);
                let x = field.x + axis as f32 * field.width / count as f32;
                Some(Rect::new(x.min(field.right() - wide), field.y, wide, field.height))
            }
        }
    }

    /// The field with what is typed in it.
    pub(super) fn paint_typed(&self, ctx: &mut Paint<'_>, editor: &Editor, field: Rect) {
        let hint = if editor.differs { "Different" } else { editor.asks() };
        let looks = Looks { hint, searches: editor.searches(), is_wrong: editor.fault.is_some() };
        self.typed.set(Some(editor.field.paint((&mut *ctx.canvas, ctx.font, ctx.theme), field, looks, self.typed.get())));
    }

    /// Why what was typed isn't taken, below its field.
    pub(super) fn paint_fault(ctx: &mut Paint<'_>, field: Rect, area: Rect, fault: &str) {
        let wide = (ctx.font.measure(fault, text::SIDE).x + space::GAP * 2.0).min(area.width - space::INNER * 2.0);
        let x = field.x.min(area.right() - space::INNER - wide).max(area.x + space::INNER);
        let said = Rect::new(x, field.bottom() + space::TIGHT, wide, height::BUTTON);
        parts::plate(ctx.canvas, ctx.theme, said);
        ctx.canvas.stroke_rect(said, corner::FLOAT, line::THIN, ctx.theme.wrong());
        let room = Rect::new(said.x + space::GAP, said.y, said.width - space::GAP * 2.0, said.height);
        parts::word(ctx.canvas, ctx.font, room, fault, text::SIDE, ctx.theme.ink());
    }

    /// The pointer on the text that is typed.
    pub(super) fn point_at_text(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        self.edit.as_mut().zip(self.typed.get()).is_some_and(|(editor, typed)| editor.field.point(ctx, event, typed))
    }

    /// A key while something is typed.
    pub(super) fn type_key(&mut self, ctx: &mut EventCtx, key: Key, modifiers: Modifiers) {
        let Some(editor) = &mut self.edit else { return };
        let primary = modifiers.primary();
        match key {
            Key::Tab if editor.axis.is_some() => self.next_number(modifiers.shift),
            Key::Escape => (self.edit, self.popup) = (None, None),
            Key::Enter | Key::KeypadEnter => self.take_typed(),
            Key::Z if primary => {
                if editor.field.take_back() {
                    self.text_changed();
                    if let Some(editor) = &mut self.edit {
                        editor.is_touched = false;
                    }
                }
            }
            _ => {
                if editor.field.key(ctx, key, modifiers) {
                    self.text_changed();
                }
            }
        }
    }

    /// Typed or pasted text. Answers whether there is a field for it.
    pub(super) fn type_text(&mut self, typed: &str) -> bool {
        const MOST: usize = 2048;
        let Some(editor) = &mut self.edit else { return false };
        let typed = typed.char_indices().nth(MOST).map_or(typed, |(end, _)| typed.get(..end).unwrap_or(typed));
        if editor.field.insert(typed) {
            self.text_changed();
        }
        true
    }

    /// What follows from another text: a search shows what it finds, and a list begins at its top again.
    fn text_changed(&mut self) {
        self.menu_at.set(None);
        let Some(editor) = &mut self.edit else { return };
        editor.is_touched = true;
        editor.fault = None;
        let text = editor.field.text();
        match editor.kind {
            Edit::Tree => {
                text.clone_into(&mut self.tree.filter);
                self.tree.offset = 0.0;
            }
            Edit::Assets => {
                text.clone_into(&mut self.dock.search);
                self.dock.offset = 0.0;
            }
            Edit::Values => {
                text.clone_into(&mut self.inspector.filter);
                (self.inspector.scroll, self.environment.scroll) = (0.0, 0.0);
            }
            Edit::Find => {
                text.clone_into(&mut self.list.search);
                self.dock.offset = 0.0;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;
    use crate::engine::script_saved_tests::Shown;

    const SCENE: &str = "scene 2d\nentity A {\n  position: (1234, 2)\n}\n";

    /// The first number of the position, opened.
    fn opened() -> Shown {
        let mut shown = Shown::new(SCENE);
        let field = shown.field("position");
        shown.click(Vec2::new(field.x + field.width * 0.25, field.center().y));
        assert_eq!(text_of(&shown), "1234");
        shown
    }

    fn text_of(shown: &Shown) -> String {
        shown.view().edit.as_ref().expect("a field is open").text().to_owned()
    }

    fn press(shown: &mut Shown, keys: &[Key]) {
        for key in keys {
            shown.send(InputEvent::key(*key, true));
        }
        for key in keys.iter().rev() {
            shown.send(InputEvent::key(*key, false));
        }
    }

    #[test]
    fn a_letter_comes_where_the_caret_is() {
        let mut shown = opened();
        let room = shown.view().typed.get().expect("it was drawn").room;
        shown.click(Vec2::new(room.x, room.center().y));
        shown.type_in("9");
        assert_eq!(text_of(&shown), "91234", "a press on the text puts the caret there");
        press(&mut shown, &[Key::Right]);
        shown.type_in("5");
        press(&mut shown, &[Key::End]);
        press(&mut shown, &[Key::Backspace]);
        assert_eq!(text_of(&shown), "91523");
        press(&mut shown, &[Key::Enter]);
        assert!(shown.source().contains("position: (91523, 2)"), "{}", shown.source());
    }

    #[test]
    fn what_was_there_comes_back_and_then_nothing_is_written() {
        let mut shown = opened();
        press(&mut shown, &[Key::ControlLeft, Key::C]);
        assert_eq!(shown.ui.clipboard_text(), Some("1234"), "all of it is marked when a field opens");
        shown.type_in("7");
        press(&mut shown, &[Key::ControlLeft, Key::Z]);
        assert_eq!(text_of(&shown), "1234");
        let tree = shown.view().layout(Shown::BOUNDS).tree;
        shown.click(Vec2::new(tree.center().x, tree.bottom() - 4.0));
        assert!(shown.view().edit.is_none());
        assert_eq!(shown.source(), SCENE);
    }

    #[test]
    fn two_presses_mark_a_word() {
        let mut field = Field::new("t:Camera3D night_sky".into());
        for (at, wanted) in [(4, "Camera3D"), (2, "Camera3D"), (10, "Camera3D"), (13, "night_sky"), (20, "night_sky"), (0, "t")] {
            field.mark_word(at);
            assert_eq!(field.line.selected_text(), wanted, "at {at}");
        }
    }
}
