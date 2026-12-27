//! Quick Note (C# `DawnScene.QuickNote`, `Ctrl+K N`): a bottom-right translucent Liquid Glass
//! note card (`368×262`) that floats above the editor, inspector, and active toasts. Notes persist
//! globally to `quick_note.md` in the Rust Hex data folder. `+ Cite line` inserts a clickable
//! `[FileName:Line]` chip. `Ctrl+K N` or `Esc` puts it away and restores editor focus.

use horizon::prelude::*;
use horizon_core::{Color, Insets};
use horizon_input::{InputState, Key};
use horizon_layout::{Fill, Style};
use horizon_ui::controls::{Button, Label};
use horizon_ui::editor::CodeEditor;
use horizon_ui::panels::Panel;
use horizon_ui::{Action, WidgetId};

use super::super::HexApp;
use super::data_folder;

/// How long the typing has to stop before the note is written.
const SETTLE_SECS: f32 = 0.8;
const WIDTH: f32 = 368.0;
const HEIGHT: f32 = 262.0;
const BOTTOM_MARGIN: f32 = 16.0;
const NOTE_Z: i32 = 72;
/// Bottom-right Hot Corner trigger box and dwell delay revealing the peek chip.
const HOT_CORNER_SIZE: f32 = 14.0;
const HOT_DWELL_SECS: f32 = 0.16;
const PEEK_W: f32 = 124.0;
const PEEK_H: f32 = 30.0;

struct Widgets {
    panel: WidgetId,
    cite_btn: WidgetId,
    close_btn: WidgetId,
    chip_bar: Vec<(WidgetId, String, usize)>,
    editor: WidgetId,
}

#[derive(Default)]
pub(super) struct NoteState {
    widgets: Option<Widgets>,
    peek_chip: Option<WidgetId>,
    dwell: f32,
    peek_shown: bool,
    shown: bool,
    /// The document version last written (or read).
    saved_version: u64,
    settle: f32,
    dirty: bool,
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
        let colors = self.theme.colors();
        let glass_fill = colors.popup_bg.with_alpha(0.88);
        let panel = self.ui.add(
            Panel::new()
                .with_color(glass_fill)
                .with_radius(12.0)
                .with_outline(Color::rgba(1.0, 1.0, 1.0, 0.16)),
        );
        let bottom = self.chrome_float_floor() + BOTTOM_MARGIN;
        self.ui.set_style(
            panel,
            Style {
                anchor: Origin::BottomRight,
                pivot: Some(Origin::BottomRight),
                position: vec2(-16.0, -bottom),
                size: vec2(WIDTH, HEIGHT),
                ..Style::default()
            },
        );
        self.ui.set_z(panel, NOTE_Z);
        let title = self.ui.add_child(panel, Label::new("Quick Note"));
        self.ui.set_style(
            title,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: vec2(12.0, 8.0),
                ..Style::default()
            },
        );
        let mut cite = Button::new("+ Cite line");
        cite.set_variant(horizon_ui::look::Variant::Ghost);
        let cite_btn = self.ui.add_child(panel, cite);
        self.ui.set_style(
            cite_btn,
            Style {
                anchor: Origin::TopRight,
                pivot: Some(Origin::TopRight),
                position: vec2(-38.0, 4.0),
                size: vec2(84.0, 24.0),
                ..Style::default()
            },
        );
        let mut close = Button::new("\u{00D7}");
        close.set_variant(horizon_ui::look::Variant::Ghost);
        let close_btn = self.ui.add_child(panel, close);
        self.ui.set_style(
            close_btn,
            Style {
                anchor: Origin::TopRight,
                pivot: Some(Origin::TopRight),
                position: vec2(-6.0, 4.0),
                size: vec2(26.0, 24.0),
                ..Style::default()
            },
        );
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
        let editor = self.ui.add_child(panel, note);
        self.ui.set_style(
            editor,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                fill: Fill::Both,
                margin: Insets::new(8.0, 32.0, 8.0, 8.0),
                ..Style::default()
            },
        );
        self.ui.set_visible(panel, false);
        let st = &mut self.dawn_state.note;
        st.widgets = Some(Widgets {
            panel,
            cite_btn,
            close_btn,
            chip_bar: Vec::new(),
            editor,
        });
        st.saved_version = version;
        self.dawn_note_sync_chips();
    }

    /// Parses `[FileName:Line]` citations in the note text into clickable jump-back chip buttons.
    fn dawn_note_sync_chips(&mut self) {
        let Some((panel, editor, old_chips)) = self
            .dawn_state
            .note
            .widgets
            .as_mut()
            .map(|w| (w.panel, w.editor, std::mem::take(&mut w.chip_bar)))
        else {
            return;
        };
        for (id, _, _) in old_chips {
            self.ui.remove(id);
        }
        let text = self
            .ui
            .get::<CodeEditor>(editor)
            .map(|e| e.document().text())
            .unwrap_or_default();
        let mut parsed: Vec<(String, usize)> = Vec::new();
        let mut rest = text.as_str();
        while let Some(open) = rest.find('[') {
            let after = &rest[open + 1..];
            let Some(close) = after.find(']') else {
                break;
            };
            let inside = &after[..close];
            if let Some((file, line_str)) = inside.rsplit_once(':')
                && let Ok(line) = line_str.parse::<usize>()
                && !file.is_empty()
                && line > 0
                && parsed.len() < 4
            {
                parsed.push((file.to_owned(), line));
            }
            rest = &after[close + 1..];
        }
        let mut chips = Vec::new();
        let mut x = 8.0;
        for (file, line) in parsed {
            let label = format!("{file}:{line}");
            let w = (label.len() as f32 * 6.5 + 16.0).clamp(56.0, 140.0);
            if x + w > WIDTH - 8.0 {
                break;
            }
            let mut btn = Button::new(&label);
            btn.set_variant(horizon_ui::look::Variant::Ghost);
            let id = self.ui.add_child(panel, btn);
            self.ui.set_style(
                id,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    position: vec2(x, 32.0),
                    size: vec2(w, 20.0),
                    ..Style::default()
                },
            );
            chips.push((id, file, line));
            x += w + 4.0;
        }
        let editor_top = if chips.is_empty() { 32.0 } else { 56.0 };
        if let Some(mut style) = self.ui.style(editor).cloned() {
            style.margin.top = editor_top;
            self.ui.set_style(editor, style);
        }
        if let Some(w) = self.dawn_state.note.widgets.as_mut() {
            w.chip_bar = chips;
        }
    }

    /// Ensures the `124×30` `"Quick Note"` Hot Corner peek chip exists.
    fn dawn_note_ensure_peek(&mut self) -> WidgetId {
        if let Some(id) = self.dawn_state.note.peek_chip {
            return id;
        }
        let mut btn = Button::new("Quick Note");
        btn.set_variant(horizon_ui::look::Variant::Primary);
        let id = self.ui.add(btn);
        let bottom = self.chrome_float_floor() + 8.0;
        self.ui.set_style(
            id,
            Style {
                anchor: Origin::BottomRight,
                pivot: Some(Origin::BottomRight),
                position: vec2(-12.0, -bottom),
                size: vec2(PEEK_W, PEEK_H),
                ..Style::default()
            },
        );
        self.ui.set_z(id, NOTE_Z - 1);
        self.ui.set_visible(id, false);
        self.dawn_state.note.peek_chip = Some(id);
        id
    }

    /// Jumps the active editor to a `[FileName:Line]` citation chip.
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
            self.set_status(format!("Open {file} to jump to line {line}."), false);
        }
    }

    /// `Ctrl+K N`.
    pub(super) fn dawn_note_toggle(&mut self) {
        self.dawn_note_build();
        let Some((panel, editor)) = self.dawn_state.note.widgets.as_ref().map(|w| (w.panel, w.editor)) else {
            return;
        };
        if self.dawn_state.note.shown {
            self.dawn_note_hide();
            return;
        }
        let bottom = self.chrome_float_floor() + BOTTOM_MARGIN;
        if let Some(mut style) = self.ui.style(panel).cloned() {
            style.position = vec2(-16.0, -bottom);
            self.ui.set_style(panel, style);
        }
        self.ui.set_visible(panel, true);
        self.ui.set_keyboard_focus(Some(editor));
        self.dawn_state.note.shown = true;
    }

    /// Appends a clickable `[FileName:Line]` citation chip for the active editor caret.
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
        self.dawn_note_sync_chips();
        self.ui.request_redraw();
    }

    fn dawn_note_hide(&mut self) {
        self.dawn_note_save();
        if let Some(panel) = self.dawn_state.note.widgets.as_ref().map(|w| w.panel) {
            self.ui.set_visible(panel, false);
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
        st.dirty = false;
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

    /// Every frame: updates the `14×14` bottom-right Hot Corner `0.16s` dwell trigger revealing
    /// the `124×30` `"Quick Note"` peek chip, and writes the note once typing stops.
    pub(super) fn dawn_note_tick(&mut self, dt: f32) {
        // Hot-corner dwell peek when the note itself is hidden.
        if !self.dawn_state.note.shown {
            let vp = self.ui.viewport();
            let pos = Vec2::new(-1.0, -1.0);
            let in_corner = pos.x >= vp.width - HOT_CORNER_SIZE && pos.y >= vp.height - HOT_CORNER_SIZE;
            let on_peek = self
                .dawn_state
                .note
                .peek_chip
                .and_then(|id| self.ui.bounds(id))
                .is_some_and(|r| r.contains(pos));
            if in_corner || (self.dawn_state.note.peek_shown && on_peek) {
                self.dawn_state.note.dwell += dt;
                if self.dawn_state.note.dwell >= HOT_DWELL_SECS && !self.dawn_state.note.peek_shown {
                    let id = self.dawn_note_ensure_peek();
                    self.ui.set_visible(id, true);
                    self.dawn_state.note.peek_shown = true;
                    self.ui.request_redraw();
                }
            } else {
                self.dawn_state.note.dwell = 0.0;
                if self.dawn_state.note.peek_shown {
                    if let Some(id) = self.dawn_state.note.peek_chip {
                        self.ui.set_visible(id, false);
                    }
                    self.dawn_state.note.peek_shown = false;
                    self.ui.request_redraw();
                }
            }
            return;
        }
        if self.dawn_state.note.peek_shown {
            if let Some(id) = self.dawn_state.note.peek_chip {
                self.ui.set_visible(id, false);
            }
            self.dawn_state.note.peek_shown = false;
        }
        let Some(editor) = self.dawn_state.note.widgets.as_ref().map(|w| w.editor) else {
            return;
        };
        let version = self.ui.get_mut::<CodeEditor>(editor).map(|e| e.document().version());
        let st = &mut self.dawn_state.note;
        if version.is_some_and(|v| v != st.saved_version) {
            st.dirty = true;
            st.settle += dt;
            if st.settle >= SETTLE_SECS {
                st.settle = 0.0;
                self.dawn_note_save();
                self.dawn_note_sync_chips();
            }
        } else {
            st.settle = 0.0;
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

    /// An action of the note's widgets (including peek chip and citation chips) is theirs.
    pub(super) fn dawn_note_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.dawn_state.note.peek_chip == Some(widget) {
            if matches!(action, Action::Pressed) {
                self.dawn_note_toggle();
            }
            return true;
        }
        let Some((panel, cite_btn, close_btn, editor, chips)) = self
            .dawn_state
            .note
            .widgets
            .as_ref()
            .map(|w| (w.panel, w.cite_btn, w.close_btn, w.editor, w.chip_bar.clone()))
        else {
            return false;
        };
        if let Some((_, file, line)) = chips.into_iter().find(|(id, _, _)| *id == widget) {
            if matches!(action, Action::Pressed) {
                self.dawn_note_jump_to(&file, line);
            }
            return true;
        }
        if widget == cite_btn {
            if matches!(action, Action::Pressed) {
                self.dawn_note_cite_line();
            }
            return true;
        }
        if widget == close_btn {
            if matches!(action, Action::Pressed) {
                self.dawn_note_hide();
            }
            return true;
        }
        panel == widget || editor == widget
    }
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
            let (card, text) = hex.dawn_state.note.widgets.as_ref().map(|note| (note.panel, note.editor)).expect("the note");
            let [card, text] = [card, text].map(|id| hex.ui.bounds(id).expect("its place"));
            assert!(text.height > 100.0, "it has no room, {text:?}");
            assert!(text.bottom() <= card.bottom(), "the text goes to {}, the card to {}, scale {scale}", text.bottom(), card.bottom());
            drop(window);
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}
