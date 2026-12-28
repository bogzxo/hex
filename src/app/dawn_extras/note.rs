//! Quick Note (`Ctrl+K N`): a page for what comes to mind, in a card at the lower right corner over whatever is open. It is one note
//! for all projects, kept in `notes/quick_note.md` in the folder of Hex. "Cite This Line" writes down where the caret is, as
//! `[file:line]`, and each such place has a button that goes there.

use horizon::prelude::*;
use horizon_core::Insets;
use horizon_input::{InputState, Key};
use horizon_layout::{Fill, Style};
use horizon_ui::controls::Button;
use horizon_ui::editor::CodeEditor;
use horizon_ui::look::{Variant, height, space};
use horizon_ui::{Action, FloatingCard, Widget as _, WidgetId};

use super::super::HexApp;
use super::data_folder;

/// How long the typing has to stop before the note is written.
const SETTLE_SECS: f32 = 0.8;
const SIZE: Vec2 = Vec2::new(368.0, 264.0);
const LEAST: Vec2 = Vec2::new(260.0, 160.0);
pub(in crate::app) const NOTE_Z: i32 = 72;
/// The row of buttons below the text.
const FOOT: f32 = height::BUTTON + space::INNER * 2.0;
const CITE: &str = "Insert Line Reference";
/// So many places of the note have a button.
const PLACES: usize = 4;

struct Widgets {
    card: WidgetId,
    cite: WidgetId,
    /// The buttons that go to a file and a line of it.
    places: Vec<(WidgetId, String, usize)>,
    editor: WidgetId,
}

#[derive(Default)]
pub(super) struct NoteState {
    widgets: Option<Widgets>,
    shown: bool,
    /// The document version last written (or read).
    saved_version: u64,
    settle: f32,
}

impl HexApp {
    /// Global `quick_note.md` file in the Rust Hex data folder.
    fn dawn_note_file(&self) -> Option<std::path::PathBuf> {
        Some(data_folder("notes")?.join("quick_note.md"))
    }

    fn dawn_note_build(&mut self) {
        if self.dawn_state.note.widgets.is_some() {
            return;
        }
        let mut card = FloatingCard::new("Quick Note");
        card.sits_below = true;
        let card = self.ui.add(card);
        self.ui.set_z(card, NOTE_Z);
        self.ui.set_visible(card, false);
        let text = self
            .dawn_note_file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        let mut note = CodeEditor::new(&text);
        self.preferences_style_editor(&mut note);
        note.check_syntax = false;
        note.set_minimap(false);
        note.set_file_path("quick_note.md");
        note.set_word_wrap(true);
        let version = note.document().version();
        let editor = self.ui.add_child(card, note);
        let above_the_foot = Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            fill: Fill::Both,
            margin: Insets::new(0.0, 0.0, 0.0, FOOT),
            ..Style::default()
        };
        self.ui.set_style(editor, above_the_foot);
        let cite = self.dawn_note_button(card, CITE, space::INNER);
        let st = &mut self.dawn_state.note;
        st.widgets = Some(Widgets { card, cite: cite.0, places: Vec::new(), editor });
        st.saved_version = version;
        self.dawn_note_show_places();
    }

    /// A quiet button in the row below the text that begins at `x`, and where the next one does.
    fn dawn_note_button(&mut self, card: WidgetId, label: &str, x: f32) -> (WidgetId, f32) {
        let mut button = Button::new(label);
        button.set_variant(Variant::Ghost);
        let wide = button.measure(&self.ui.font, Vec2::INFINITY).x;
        let id = self.ui.add_child(card, button);
        let style = Style {
            anchor: Origin::BottomLeft,
            pivot: Some(Origin::BottomLeft),
            position: vec2(x, -space::INNER),
            size: vec2(wide, height::BUTTON),
            ..Style::default()
        };
        self.ui.set_style(id, style);
        (id, x + wide + space::TIGHT)
    }

    /// Gives the places in the note their buttons, as many as have room beside the first one.
    fn dawn_note_show_places(&mut self) {
        let Some((card, cite, editor, old)) =
            self.dawn_state.note.widgets.as_mut().map(|w| (w.card, w.cite, w.editor, std::mem::take(&mut w.places)))
        else {
            return;
        };
        for (id, _, _) in old {
            self.ui.remove(id);
        }
        let text = self.ui.get::<CodeEditor>(editor).map(|e| e.document().text()).unwrap_or_default();
        let room = self.dawn_note_size().x - FloatingCard::AROUND.x - space::INNER;
        let mut x = self.ui.style(cite).map_or(0.0, |style| style.position.x + style.size.x + space::TIGHT);
        let mut places = Vec::new();
        for (file, line) in places_in(&text) {
            let (id, next) = self.dawn_note_button(card, &format!("{file}:{line}"), x);
            if next > room {
                self.ui.remove(id);
                break;
            }
            places.push((id, file, line));
            x = next;
        }
        if let Some(w) = self.dawn_state.note.widgets.as_mut() {
            w.places = places;
        }
    }

    /// How wide it is while it is open, for what stands beside it.
    pub(in crate::app) fn dawn_note_width(&self) -> Option<f32> {
        self.dawn_state.note.shown.then(|| self.dawn_note_size().x)
    }

    /// As large as somebody made it, but never larger than the window.
    fn dawn_note_size(&self) -> Vec2 {
        let card = self.dawn_state.note.widgets.as_ref().and_then(|w| self.ui.get::<FloatingCard>(w.card));
        card.and_then(FloatingCard::wanted).unwrap_or(SIZE).min(self.dawn_note_most())
    }

    fn dawn_note_most(&self) -> Vec2 {
        let window = self.ui.viewport().size();
        (window - vec2(space::EDGE * 2.0, self.chrome_float_floor() + self.shell_frame_insets().top + space::EDGE * 2.0)).max(LEAST)
    }

    /// Keeps it in its corner and in its size.
    fn dawn_note_place(&mut self) {
        let Some(card) = self.dawn_state.note.widgets.as_ref().map(|w| w.card) else {
            return;
        };
        let style = Style {
            anchor: Origin::BottomRight,
            pivot: Some(Origin::BottomRight),
            position: vec2(-space::EDGE, -self.chrome_float_floor() - space::EDGE),
            size: self.dawn_note_size(),
            ..Style::default()
        };
        let is_wider = self.ui.style(card).is_some_and(|before| before.size.x != style.size.x);
        if self.ui.style(card) == Some(&style) {
            return;
        }
        self.ui.set_style(card, style);
        let most = self.dawn_note_most();
        if let Some(card) = self.ui.get_mut::<FloatingCard>(card) {
            card.between = [LEAST, most];
        }
        if is_wider {
            self.dawn_note_show_places();
        }
        self.ui.request_redraw();
    }

    /// Goes to a place of the note.
    fn dawn_note_jump_to(&mut self, file: &str, line: usize) {
        let target = self
            .editor
            .tabs()
            .iter()
            .enumerate()
            .find(|(_, tab)| tab.name().eq_ignore_ascii_case(file))
            .map(|(i, _)| i);
        if let Some(index) = target {
            let _ = self.with_editor(|ed| {
                ed.select_tab(index);
                ed.go_to_line(line);
            });
            self.mount_active_editor();
            self.focus_editor_slot();
            self.set_status(format!("Jumped to {file}:{line}"), false);
        } else {
            self.set_status(format!("Open {file} to go to line {line}"), false);
        }
    }

    /// `Ctrl+K N`.
    pub(super) fn dawn_note_toggle(&mut self) {
        self.dawn_note_build();
        if self.dawn_state.note.shown {
            self.dawn_note_hide();
            return;
        }
        self.dawn_note_place();
        let Some((card, editor)) = self.dawn_state.note.widgets.as_ref().map(|w| (w.card, w.editor)) else {
            return;
        };
        self.ui.set_visible(card, true);
        self.ui.set_keyboard_focus(Some(editor));
        self.dawn_state.note.shown = true;
    }

    /// Writes the place of the caret at the end of the note.
    fn dawn_note_cite_line(&mut self) {
        let Some(editor_id) = self.dawn_state.note.widgets.as_ref().map(|w| w.editor) else {
            return;
        };
        let chip = self
            .editor
            .active_tab()
            .map(|tab| format!("[{}:{}] ", tab.name(), tab.caret().line + 1));
        let Some(chip) = chip else {
            return;
        };
        if let Some(note) = self.ui.get_mut::<CodeEditor>(editor_id) {
            let mut text = note.document().text();
            if !text.is_empty() && !text.ends_with('\n') && !text.ends_with(' ') {
                text.push('\n');
            }
            text.push_str(&chip);
            note.document_mut().set_text(text);
        }
        self.dawn_note_save();
        self.dawn_note_show_places();
        self.ui.request_redraw();
    }

    fn dawn_note_hide(&mut self) {
        self.dawn_note_save();
        if let Some(card) = self.dawn_state.note.widgets.as_ref().map(|w| w.card) {
            self.ui.set_visible(card, false);
        }
        self.dawn_state.note.shown = false;
        self.focus_editor_slot();
    }

    /// Writes the note when it changed since it was written.
    fn dawn_note_save(&mut self) {
        let Some(editor) = self.dawn_state.note.widgets.as_ref().map(|w| w.editor) else {
            return;
        };
        let Some((text, version)) = self
            .ui
            .get_mut::<CodeEditor>(editor)
            .map(|e| (e.document().text(), e.document().version()))
        else {
            return;
        };
        let st = &mut self.dawn_state.note;
        if version == st.saved_version {
            return;
        }
        st.saved_version = version;
        let Some(path) = self.dawn_note_file() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }

    /// Every frame while it is open: its place, and its text is written once typing stops.
    pub(super) fn dawn_note_tick(&mut self, dt: f32) {
        if !self.dawn_state.note.shown {
            return;
        }
        self.dawn_note_place();
        let Some(editor) = self.dawn_state.note.widgets.as_ref().map(|w| w.editor) else {
            return;
        };
        let version = self.ui.get::<CodeEditor>(editor).map(|e| e.document().version());
        let st = &mut self.dawn_state.note;
        if version.is_none_or(|version| version == st.saved_version) {
            st.settle = 0.0;
            return;
        }
        st.settle += dt;
        if st.settle >= SETTLE_SECS {
            st.settle = 0.0;
            self.dawn_note_save();
            self.dawn_note_show_places();
        }
    }

    /// `Esc` in the note puts it away.
    pub(super) fn dawn_note_key(&mut self, input: &InputState) {
        if !self.dawn_state.note.shown || !input.pressed(Key::Escape) {
            return;
        }
        let in_note = self
            .dawn_state
            .note
            .widgets
            .as_ref()
            .is_some_and(|w| self.ui.focused() == Some(w.editor));
        if in_note {
            self.dawn_note_hide();
        }
    }

    /// An action of the note's widgets is theirs.
    pub(super) fn dawn_note_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(w) = self.dawn_state.note.widgets.as_ref() else {
            return false;
        };
        let is_pressed = matches!(action, Action::Pressed);
        if let Some((_, file, line)) = w.places.iter().find(|(id, _, _)| *id == widget).cloned() {
            if is_pressed {
                self.dawn_note_jump_to(&file, line);
            }
            return true;
        }
        if widget == w.cite {
            if is_pressed {
                self.dawn_note_cite_line();
            }
            return true;
        }
        if widget == w.card {
            if matches!(action, Action::Custom(what) if what == FloatingCard::CLOSED) {
                self.dawn_note_hide();
            }
            return true;
        }
        widget == w.editor
    }
}

/// The places that are written in a note as `[file:line]`, the first ones.
fn places_in(text: &str) -> Vec<(String, usize)> {
    let marked = text.split('[').skip(1).filter_map(|rest| rest.split_once(']'));
    let places = marked.filter_map(|(inside, _)| {
        let (file, line) = inside.rsplit_once(':')?;
        let line = line.parse().ok().filter(|line| *line > 0)?;
        (!file.is_empty()).then(|| (file.to_owned(), line))
    });
    places.take(PLACES).collect()
}

#[cfg(test)]
mod tests {
    use crate::app::panel_tests::with_an_edge;
    use crate::app::shortcut_tests::app;

    /// The last line of a long note is in the card and not below it.
    #[test]
    fn the_text_of_a_note_ends_in_its_card() {
        for scale in [1.0, 2.0] {
            let (mut window, folder, _) = with_an_edge("note-end", scale);
            app(&mut window).dawn_note_toggle();
            window.frame();
            window.frame();
            let hex = app(&mut window);
            let (card, text) = hex.dawn_state.note.widgets.as_ref().map(|note| (note.card, note.editor)).expect("the note");
            let [card, text] = [card, text].map(|id| hex.ui.bounds(id).expect("its place"));
            assert!(text.height > 100.0, "it has no room, {text:?}");
            assert!(text.bottom() <= card.bottom(), "the text goes to {}, the card to {}, scale {scale}", text.bottom(), card.bottom());
            drop(window);
            let _ = std::fs::remove_dir_all(folder);
        }
    }
    #[test]
    fn a_place_in_a_note_is_a_file_and_a_line() {
        let text = "[main.rs:12] and [not one] and [x:0], [C:\\a b\\c.hor:7]\n[open:3";
        assert_eq!(super::places_in(text), [("main.rs".to_owned(), 12), ("C:\\a b\\c.hor".to_owned(), 7)]);
    }

    /// Larger by its upper left corner, which stays so when it is opened again, and it keeps out of the title bar.
    #[test]
    fn a_note_stays_as_large_as_it_was_made() {
        use horizon_ui::FloatingCard;
        let (mut window, folder, _) = with_an_edge("note-size", 1.0);
        app(&mut window).dawn_note_toggle();
        window.frame();
        let hex = app(&mut window);
        let card = hex.dawn_state.note.widgets.as_ref().expect("the note").card;
        let before = hex.ui.bounds(card).expect("its place");
        hex.ui.get_mut::<FloatingCard>(card).expect("the card").set_wanted(Some(before.size() + 40.0));
        for _ in 0..2 {
            window.frame();
        }
        let now = app(&mut window).ui.bounds(card).expect("its place");
        assert_eq!((now.size(), now.right(), now.bottom()), (before.size() + 40.0, before.right(), before.bottom()));
        app(&mut window).ui.get_mut::<FloatingCard>(card).expect("the card").set_wanted(Some(before.size() * 90.0));
        for _ in 0..2 {
            window.frame();
        }
        let hex = app(&mut window);
        let most = hex.ui.bounds(card).expect("its place");
        assert!(most.y >= hex.shell_frame_insets().top && most.x >= 0.0, "{most:?}");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
