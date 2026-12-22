//! Rooms between the lines: `Alt+F12` opens the definition under the caret's line, the code
//! closes up again on `Escape`. One room at a time, and only the editor itself decides its size.

use std::path::{Path, PathBuf};

use horizon::ui::editor::CodeEditor;

use super::HexApp;

/// Lines shown above the target and in all.
const BEFORE: usize = 2;
const LINES: usize = 18;
/// One line of the room, and the space around them, in logical pixels.
const LINE_HEIGHT: f32 = 20.0;
const PADDING: f32 = 12.0;

#[derive(Debug, Default)]
pub(super) struct RoomsState {
    /// The file a peek was asked from, until the server answers.
    peek_from: Option<PathBuf>,
}

/// The lines of `text` around `line`, which the room shows.
fn excerpt(text: &str, line: usize) -> String {
    let mut out = String::new();
    for row in text.lines().skip(line.saturating_sub(BEFORE)).take(LINES) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(row);
    }
    out
}

impl HexApp {
    /// The next definition the server answers with goes into a room, not to another tab.
    pub(super) fn rooms_await_peek(&mut self) {
        self.rooms_state.peek_from = self.editor.active_path().map(Path::to_path_buf);
    }

    /// Forgets a peek that was asked for, so `F12` goes to the definition again.
    pub(super) fn rooms_forget_peek(&mut self) {
        self.rooms_state.peek_from = None;
    }

    /// Opens `line` of `path` in a room under the caret, if a peek asked for it. `false` when it
    /// did not, and the caller goes there as usual.
    pub(super) fn rooms_take_definition(&mut self, path: &Path, line: usize) -> bool {
        let Some(from) = self.rooms_state.peek_from.take() else {
            return false;
        };
        // The answer to a peek from a file that is no longer in front has nowhere to go.
        let Some(slot) = self
            .editor_slot
            .filter(|_| self.editor.active_path() == Some(from.as_path()))
        else {
            return true;
        };
        let own = (from == path)
            .then(|| {
                self.read_center_ui(|ui| {
                    ui.get::<CodeEditor>(slot)
                        .map(|editor| editor.document().text())
                })
                .flatten()
            })
            .flatten();
        let Some(text) = own.or_else(|| std::fs::read_to_string(path).ok()) else {
            self.set_status(format!("Could not read {}", path.display()), true);
            return true;
        };
        let shown = excerpt(&text, line);
        let height = shown.lines().count().max(1) as f32 * LINE_HEIGHT + PADDING;
        let mut room = CodeEditor::new(&shown);
        self.preferences_style_editor(&mut room);
        room.read_only = true;
        room.check_syntax = false;
        room.line_numbers = false;
        room.set_minimap(false);
        room.set_file_path(&path.to_string_lossy());
        self.with_center_ui(|ui| {
            if let Some(editor) = ui.get_mut::<CodeEditor>(slot) {
                let caret = editor.caret_position().line;
                editor.open_room(caret, height, room);
            }
        });
        self.set_status(
            format!("{}:{} \u{b7} Escape closes", path.display(), line + 1),
            false,
        );
        self.ui.request_redraw();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn a_room_shows_the_lines_around_the_definition() {
        let text: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let shown = excerpt(&text, 10);
        assert!(shown.starts_with("line 8\n"), "{shown}");
        assert_eq!(shown.lines().count(), super::LINES);
        assert!(excerpt(&text, 0).starts_with("line 0\n"));
    }
}
