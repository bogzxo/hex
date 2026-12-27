//! What is typed in the Engine workspace: a field of the Inspector, a name in the Scene Tree, what a list is searched for.
//!
//! There is one at a time. It is drawn over what it is about ([`EngineWorkspaceView::edit_spot`]), or at the top of the list that
//! it is typed for (`menus.rs`).

use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_ui::settings::LineEdit;
use horizon_ui::{EventCtx, Paint};

use super::{Edit, EngineWorkspaceView, Hit, Region, environment3d, inspector, marker_list};
use crate::look::parts;
use crate::look::{Icon, Look, State, corner, height, icon, line, space, text};

/// Two presses closer together than this are one that picks a word.
const AGAIN: f64 = 0.36;

pub(super) struct Editor {
    pub kind: Edit,
    pub line: LineEdit,
    /// What stood there when it was opened.
    before: String,
    /// Something was typed or deleted. Without it nothing is written.
    pub is_touched: bool,
    /// Which number of a field with several is typed, and all of them as they were.
    pub axis: Option<(usize, String)>,
    /// Why the document didn't take the text.
    pub fault: Option<String>,
    /// Those that are chosen have different values there. Nothing is written until somebody types one.
    pub differs: bool,
    /// The pointer was pressed on the text and is still down.
    is_held: bool,
    /// When the last press on the text was, and how many there were in a row.
    pressed: (f64, u8),
}

/// Where the text that is typed was drawn: the field, the room for the text in it, and how far that is scrolled.
#[derive(Clone, Copy)]
pub(super) struct Typed {
    pub field: Rect,
    room: Rect,
    scroll: f32,
}

impl Editor {
    pub fn new(kind: Edit, current: String) -> Self {
        let mut line = LineEdit::new(current.clone());
        line.select_all();
        Self {
            kind,
            line,
            before: current,
            is_touched: false,
            axis: None,
            fault: None,
            differs: false,
            is_held: false,
            pressed: (f64::NEG_INFINITY, 0),
        }
    }

    pub fn text(&self) -> &str {
        self.line.text()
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
        matches!(self.kind, Edit::Tree | Edit::Assets | Edit::Component | Edit::New | Edit::File | Edit::Tag | Edit::Find)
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
        let t = ctx.theme;
        // What was there doesn't shine through.
        ctx.canvas.rounded_rect(field, corner::FIELD, t.panel().with_alpha(1.0));
        parts::field(ctx.canvas, t, field, true, State::Pressed);
        if editor.fault.is_some() {
            ctx.canvas.stroke_rect(field, corner::FIELD, line::THIN, t.wrong());
        }
        let mut x = field.x + space::NEAR;
        if editor.searches() {
            parts::sign(ctx.canvas, Rect::new(x, field.y, icon::USUAL, field.height), Icon::Search, icon::USUAL, t.quiet());
            x += icon::USUAL + space::NEAR;
        }
        let room = Rect::new(x, field.y, (field.right() - space::NEAR - x).max(0.0), field.height);
        let scroll = self.typed.get().map_or(0.0, |typed| typed.scroll);
        let hint = if editor.differs { "Different" } else { editor.asks() };
        let scroll = parts::typed(ctx.canvas, ctx.font, t, room, &editor.line, hint, scroll);
        self.typed.set(Some(Typed { field, room, scroll }));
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

    /// The pointer on the text that is typed: it puts the caret somewhere, marks a part, and twice in a row a word.
    pub(super) fn point_at_text(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let (Some(editor), Some(typed)) = (&mut self.edit, self.typed.get()) else { return false };
        let InputEvent::Pointer(pointer) = &event.event else { return false };
        let place = |editor: &mut Editor| {
            editor.line.scroll = typed.scroll;
            editor.line.place_at(&Font::ui(), text::NAME, pointer.position.x - typed.room.x)
        };
        match pointer.phase {
            Phase::Down if pointer.button == MouseButton::Left && typed.field.contains(pointer.position) => {
                let at = place(editor);
                let is_again = (0.0..AGAIN).contains(&(event.time - editor.pressed.0));
                editor.pressed = (event.time, if is_again { editor.pressed.1 % 3 + 1 } else { 1 });
                match editor.pressed.1 {
                    1 => editor.line.move_to(at, event.modifiers.shift),
                    2 => editor.mark_word(at),
                    _ => editor.line.select_all(),
                }
                editor.is_held = true;
                ctx.focus();
                ctx.capture();
            }
            Phase::Move if editor.is_held => {
                // A word or the whole that was picked stays as it is.
                if editor.pressed.1 == 1 {
                    let at = place(editor);
                    editor.line.move_to(at, true);
                }
            }
            Phase::Up | Phase::Cancel if editor.is_held => {
                editor.is_held = false;
                ctx.release();
            }
            _ => return false,
        }
        ctx.consume();
        ctx.redraw();
        true
    }

    /// A key while something is typed.
    pub(super) fn type_key(&mut self, ctx: &mut EventCtx, key: Key, modifiers: Modifiers) {
        let Some(editor) = &mut self.edit else { return };
        let primary = modifiers.primary();
        match key {
            Key::Tab if editor.axis.is_some() => self.next_number(modifiers.shift),
            Key::Escape => (self.edit, self.popup) = (None, None),
            Key::Enter | Key::KeypadEnter => self.take_typed(),
            Key::C | Key::X if primary => {
                if editor.line.selection().is_some() {
                    ctx.copy_text(editor.line.selected_text().to_owned());
                    if key == Key::X {
                        editor.line.insert("");
                        self.text_changed();
                    }
                }
            }
            Key::Z if primary => {
                if editor.text() != editor.before {
                    editor.line.set_text(editor.before.clone());
                    editor.line.select_all();
                    self.text_changed();
                    if let Some(editor) = &mut self.edit {
                        editor.is_touched = false;
                    }
                }
            }
            _ => {
                let before = editor.line.len();
                editor.line.key(key, modifiers);
                // Moving about in it changes nothing. A key that deletes always leaves less.
                if editor.line.len() != before {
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
        if editor.line.insert(typed) {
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
        let text = editor.line.text();
        match editor.kind {
            Edit::Tree => {
                text.clone_into(&mut self.tree.filter);
                self.tree.offset = 0.0;
            }
            Edit::Assets => {
                text.clone_into(&mut self.dock.search);
                self.dock.offset = 0.0;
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
        let mut editor = Editor::new(Edit::Tree, "t:Camera3D night_sky".into());
        for (at, wanted) in [(4, "Camera3D"), (2, "Camera3D"), (10, "Camera3D"), (13, "night_sky"), (20, "night_sky"), (0, "t")] {
            editor.mark_word(at);
            assert_eq!(editor.line.selected_text(), wanted, "at {at}");
        }
    }
}
