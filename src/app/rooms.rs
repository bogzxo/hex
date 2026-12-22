//! Rooms between the lines: the code opens under a line and shows a definition, a change, a
//! problem or a failed test there, and closes up again on `Escape`. One room at a time, and only
//! the editor itself decides its size.
//!
//! A definition's room is a real editor. What is typed in it goes into the file's tab, which is
//! opened behind the current one if need be, so saving and undoing work as they do anywhere.

use std::path::{Path, PathBuf};

use horizon::ui::editor::CodeEditor;
use horizon::ui::editor::{LineChange, LineChangeKind};
use horizon_text::TextPosition;
use horizon_tooling::DiagnosticSeverity;

use super::HexApp;
use super::engine_mode::{position, replacement};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::TabId;

/// Lines kept in sight above a definition, and lines a definition's room asks for.
const BEFORE: usize = 2;
const LINES: usize = 18;
/// One line of a room, and the space around them, in logical pixels.
const LINE_HEIGHT: f32 = 20.0;
const PADDING: f32 = 12.0;
/// About how many letters fit a room's row, to size a room for wrapped words.
const WRAP_GUESS: usize = 90;

#[derive(Debug, Default)]
pub(super) struct RoomsState {
    /// The file a peek was asked from, until the server answers.
    peek_from: Option<PathBuf>,
    /// The same for a peek at references.
    references_from: Option<PathBuf>,
    open: Option<OpenRoom>,
}

#[derive(Debug)]
struct OpenRoom {
    /// The tab whose editor the room is in.
    host: TabId,
    /// The file the room edits, for a definition.
    source: Option<Source>,
}

#[derive(Debug)]
struct Source {
    path: PathBuf,
    /// The versions of the room's text and of the file's tab when they last agreed. A file
    /// without a tab has none.
    room_version: u64,
    target_version: Option<u64>,
}

/// The lines of a change as they were and as they are, with the marks that tell them apart.
fn change_text(old: &str, new: &str) -> Option<(String, Vec<LineChange>)> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let most = old.len().min(new.len()) - head;
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[head..old.len() - tail];
    let added = &new[head..new.len() - tail];
    if removed.is_empty() && added.is_empty() {
        return None;
    }
    let mut text = String::new();
    for (sign, lines) in [('-', removed), ('+', added)] {
        for line in lines {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push(sign);
            text.push(' ');
            text.push_str(line);
        }
    }
    let marks = [
        (0, removed.len(), LineChangeKind::Removed),
        (removed.len(), added.len(), LineChangeKind::Added),
    ]
    .into_iter()
    .filter(|&(_, count, _)| count > 0)
    .map(|(line, count, kind)| LineChange { line, count, kind })
    .collect();
    Some((text, marks))
}

impl HexApp {
    pub(super) fn rooms_commands() -> Vec<CommandDescriptor> {
        [
            ("editor.peek_definition", "Peek Definition", "Alt+F12"),
            ("editor.peek_references", "Peek References", "Alt+Shift+F12"),
            ("editor.peek_change", "Peek Change at Caret", ""),
            ("editor.peek_problem", "Peek Problem at Caret", "Alt+F8"),
            ("editor.peek_test", "Peek Failed Test at Caret", ""),
        ]
        .into_iter()
        .map(|(id, label, shortcut)| CommandDescriptor {
            id,
            label,
            category: "Editor",
            shortcut,
            action: AppAction::RunCommand(id.to_owned()),
        })
        .collect()
    }

    /// The room commands other than the definition's, which asks the language server first.
    pub(super) fn rooms_run_command(&mut self, id: &str) -> bool {
        match id {
            "editor.peek_change" => self.rooms_peek_change(None),
            "editor.peek_problem" => self.rooms_peek_problem(),
            "editor.peek_test" => self.rooms_peek_test(),
            _ => return false,
        }
        true
    }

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
        if self.editor.active_path() != Some(from.as_path()) {
            return true;
        }
        let open = self.rooms_on_path(path, |code| {
            (
                code.document().text(),
                code.read_only,
                code.document().version(),
            )
        });
        let (text, locked, target_version) = match open {
            Some((text, locked, version)) => (text, locked, Some(version)),
            None => match std::fs::read_to_string(path) {
                Ok(text) => (text, false, None),
                Err(_) => {
                    self.set_status(format!("Could not read {}", path.display()), true);
                    return true;
                }
            },
        };
        // What lies outside the project, such as a library's source, is only there to be read.
        let outside = self
            .primary_root()
            .is_some_and(|root| !path.starts_with(root));
        let mut room = CodeEditor::new(&text);
        self.preferences_style_editor(&mut room);
        room.read_only = locked || outside;
        room.check_syntax = false;
        room.set_minimap(false);
        room.set_file_path(&path.to_string_lossy());
        room.set_scroll_pixels(line.saturating_sub(BEFORE) as f32 * LINE_HEIGHT);
        room.document_mut()
            .move_to(TextPosition::new(line, 0), false);
        let height = LINES as f32 * LINE_HEIGHT + PADDING;
        let room_version = room.document().version();
        let source = Source {
            path: path.to_path_buf(),
            room_version,
            target_version,
        };
        if self.rooms_open(height, room, Some(source)) {
            self.set_status(
                format!("{}:{} \u{b7} Escape closes", path.display(), line + 1),
                false,
            );
        }
        true
    }

    /// The next references the server answers with go into a room.
    pub(super) fn rooms_await_references(&mut self) {
        self.rooms_state.references_from = self.editor.active_path().map(Path::to_path_buf);
    }

    /// Lists `places` (file and 0-based line) with what each line says, in a room under the
    /// caret. `false` when no peek asked for them.
    pub(super) fn rooms_take_references(&mut self, places: &[(PathBuf, usize)]) -> bool {
        let Some(from) = self.rooms_state.references_from.take() else {
            return false;
        };
        if self.editor.active_path() != Some(from.as_path()) {
            return true;
        }
        let root = self.primary_root();
        let mut read: Option<(&Path, String)> = None;
        let mut list = String::new();
        for (path, line) in places {
            if read.as_ref().is_none_or(|(at, _)| *at != path.as_path()) {
                let text = self
                    .rooms_on_path(path, |code| code.document().text())
                    .or_else(|| std::fs::read_to_string(path).ok())
                    .unwrap_or_default();
                read = Some((path, text));
            }
            let said = read
                .as_ref()
                .and_then(|(_, text)| text.lines().nth(*line))
                .unwrap_or_default();
            let shown = root
                .as_deref()
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path);
            if !list.is_empty() {
                list.push('\n');
            }
            list.push_str(&format!(
                "{}:{}  {}",
                shown.display(),
                line + 1,
                said.trim()
            ));
        }
        let Some(caret) = self.with_mounted_editor(|code| code.caret_position().line) else {
            return true;
        };
        let room = self.rooms_text(&list);
        let count = places.len();
        self.rooms_show(caret, &list, room, &format!("{count} reference(s)"));
        true
    }

    /// Shows the lines of the change at `line`, or at the caret, as they were and as they are.
    pub(super) fn rooms_peek_change(&mut self, line: Option<usize>) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let Some((caret, text)) =
            self.with_mounted_editor(|code| (code.caret_position().line, code.document().text()))
        else {
            return;
        };
        let line = line.unwrap_or(caret);
        let reverted = self.vcs.borrow().text_before_change(&path, &text, line);
        let Some((shown, marks)) = reverted.and_then(|old| change_text(&old, &text)) else {
            self.set_status("There is no change on this line.", false);
            return;
        };
        let mut room = self.rooms_text(&shown);
        room.set_line_changes(marks);
        self.rooms_show(line, &shown, room, "Change not yet staged");
    }

    fn rooms_peek_problem(&mut self) {
        let found = self.with_mounted_editor(|code| {
            let caret = code.caret_position().line;
            let mut text = String::new();
            for problem in code.services().diagnostics() {
                if caret < problem.range.start.line || caret > problem.range.end.line {
                    continue;
                }
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(match problem.severity {
                    DiagnosticSeverity::Error => "Error",
                    DiagnosticSeverity::Warning => "Warning",
                    _ => "Note",
                });
                for part in [&problem.code, &problem.source].into_iter().flatten() {
                    text.push(' ');
                    text.push_str(part);
                }
                text.push('\n');
                text.push_str(&problem.message);
                for related in &problem.related {
                    text.push_str(&format!(
                        "\n  see {}:{}",
                        related.uri,
                        related.range.start.line + 1
                    ));
                }
            }
            (caret, text)
        });
        match found {
            Some((line, text)) if !text.is_empty() => {
                let room = self.rooms_text(&text);
                self.rooms_show(line, &text, room, "Problem");
            }
            // A line without a diagnostic may still be a test that failed.
            _ => self.rooms_peek_test(),
        }
    }

    fn rooms_peek_test(&mut self) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let Some((caret, lines)) = self.with_mounted_editor(|code| {
            (code.caret_position().line, code.document().lines().to_vec())
        }) else {
            return;
        };
        match self.testing_failure_report(&path, &lines, caret) {
            Some((line, text)) => {
                let room = self.rooms_text(&text);
                self.rooms_show(line, &text, room, "Failed test");
            }
            None => self.set_status("No problem or failed test on this line.", false),
        }
    }

    /// A room's editor for words that are only read.
    fn rooms_text(&mut self, text: &str) -> CodeEditor {
        let mut room = CodeEditor::new(text);
        self.preferences_style_editor(&mut room);
        room.read_only = true;
        room.check_syntax = false;
        room.line_numbers = false;
        room.set_minimap(false);
        room.set_word_wrap(true);
        room
    }

    fn rooms_show(&mut self, line: usize, text: &str, room: CodeEditor, what: &str) {
        let rows: usize = text
            .lines()
            .map(|line| line.chars().count().div_ceil(WRAP_GUESS).max(1))
            .sum();
        let height = rows.max(1) as f32 * LINE_HEIGHT + PADDING;
        self.with_mounted_editor(|code| {
            code.document_mut()
                .move_to(TextPosition::new(line, 0), false);
        });
        if self.rooms_open(height, room, None) {
            self.set_status(format!("{what} \u{b7} Escape closes"), false);
        }
    }

    /// Opens `room` under the caret's line of the editor in front, closing the room there was.
    fn rooms_open(&mut self, height: f32, room: CodeEditor, source: Option<Source>) -> bool {
        self.rooms_close();
        let Some(host) = self.mounted_tab else {
            return false;
        };
        let opened = self.with_mounted_editor(|code| {
            let caret = code.caret_position().line;
            code.open_room(caret, height, room)
        });
        if opened != Some(true) {
            return false;
        }
        self.rooms_state.open = Some(OpenRoom { host, source });
        self.ui.request_redraw();
        true
    }

    fn rooms_close(&mut self) {
        if let Some(open) = self.rooms_state.open.take() {
            self.rooms_on_tab(open.host, CodeEditor::close_room);
        }
    }

    /// Runs `work` on the editor of a tab, wherever that editor is mounted.
    fn rooms_on_tab<R>(&mut self, id: TabId, work: impl FnOnce(&mut CodeEditor) -> R) -> Option<R> {
        if self.mounted_tab == Some(id) {
            return self.with_mounted_editor(work);
        }
        if self.documents_split_tab() == Some(id) {
            return self.documents_with_split_editor(work);
        }
        let (index, tab) = self.editor.tab_by_id(id)?;
        if tab.is_diff() || tab.is_placeholder() {
            return None;
        }
        Some(work(self.editor.tab_mut(index)?.editor_mut()))
    }

    fn rooms_on_path<R>(
        &mut self,
        path: &Path,
        work: impl FnOnce(&mut CodeEditor) -> R,
    ) -> Option<R> {
        let index = self.editor.index_of_path(path)?;
        let id = self.editor.tab(index)?.id();
        self.rooms_on_tab(id, work)
    }

    /// Keeps a definition's room and its file the same. Called every frame.
    pub(super) fn rooms_sync(&mut self) {
        let Some(open) = &self.rooms_state.open else {
            return;
        };
        let host = open.host;
        if self.mounted_tab != Some(host) {
            if self.editor.tab_by_id(host).is_none() {
                self.rooms_state.open = None;
            }
            return;
        }
        let seen = self.with_mounted_editor(|code| {
            if code.take_room_closed() || !code.room_is_open() {
                return None;
            }
            Some(
                code.room_content_mut::<CodeEditor>()
                    .map(|room| room.document().version()),
            )
        });
        let Some(Some(room_version)) = seen else {
            self.rooms_state.open = None;
            return;
        };
        let (Some(room_version), Some(source)) = (
            room_version,
            self.rooms_state
                .open
                .as_ref()
                .and_then(|open| open.source.as_ref()),
        ) else {
            return;
        };
        if room_version != source.room_version {
            let path = source.path.clone();
            self.rooms_push(&path);
        } else if let Some(known) = source.target_version {
            let path = source.path.clone();
            let changed = self
                .rooms_on_path(&path, |code| code.document().version())
                .is_some_and(|version| version != known);
            if changed {
                self.rooms_pull(&path);
            }
        }
    }

    /// The room was typed in: the file's tab gets the same change.
    fn rooms_push(&mut self, path: &Path) {
        let Some(text) = self.with_mounted_editor(|code| {
            code.room_content_mut::<CodeEditor>()
                .map(|room| (room.document().text(), room.document().version()))
        }) else {
            return;
        };
        let Some((text, room_version)) = text else {
            return;
        };
        if self.editor.index_of_path(path).is_none() && self.editor.open_background(path).is_none()
        {
            self.set_status(format!("Could not open {}", path.display()), true);
            return;
        }
        let version = self.rooms_on_path(path, |code| {
            adopt(code, &text);
            code.document().version()
        });
        if let Some(source) = self
            .rooms_state
            .open
            .as_mut()
            .and_then(|open| open.source.as_mut())
        {
            source.room_version = room_version;
            source.target_version = version;
        }
        self.tabs_dirty = true;
        self.ui.request_redraw();
    }

    /// The file changed beside the room, as by typing above it: the room follows.
    fn rooms_pull(&mut self, path: &Path) {
        let Some((text, version)) = self.rooms_on_path(path, |code| {
            (code.document().text(), code.document().version())
        }) else {
            return;
        };
        let room_version = self.with_mounted_editor(|code| {
            code.room_content_mut::<CodeEditor>().map(|room| {
                adopt(room, &text);
                room.document().version()
            })
        });
        if let Some(source) = self
            .rooms_state
            .open
            .as_mut()
            .and_then(|open| open.source.as_mut())
        {
            source.target_version = Some(version);
            if let Some(Some(room_version)) = room_version {
                source.room_version = room_version;
            }
        }
        self.ui.request_redraw();
    }

    /// Saves the file a room edits, when the keyboard is in the room and the file is not the one
    /// the room is in. `false` leaves saving to the tab in front.
    pub(super) fn rooms_save(&mut self) -> bool {
        let Some(path) = self
            .rooms_state
            .open
            .as_ref()
            .and_then(|open| open.source.as_ref())
            .map(|source| source.path.clone())
        else {
            return false;
        };
        if self.with_mounted_editor(|code| code.room_has_focus()) != Some(true)
            || self.editor.active_path() == Some(path.as_path())
        {
            return false;
        }
        let Some(index) = self.editor.index_of_path(&path) else {
            return true;
        };
        match self.editor.save_tab(index) {
            Ok(_) => self.set_status(format!("Saved {}", path.display()), false),
            Err(error) => self.set_status(error.to_string(), true),
        }
        self.tabs_dirty = true;
        true
    }
}

/// Makes `code` say `text`, as one edit of the part that differs.
fn adopt(code: &mut CodeEditor, text: &str) {
    let current = code.document().text();
    if current == text {
        return;
    }
    let (start, end, new) = replacement(&current, text);
    code.replace_range(position(&current, start), position(&current, end), new);
}

#[cfg(test)]
mod tests {
    use horizon::ui::editor::CodeEditor;
    use horizon_core::Rect;
    use horizon_input::InputState;
    use horizon_text::TextPosition;

    use super::change_text;
    use crate::HexApp;
    use crate::app::args::LaunchOptions;

    /// Types `text` at the start of the room's `line`, as the keyboard would.
    fn type_in_room(app: &mut HexApp, line: usize, text: &str) {
        app.with_mounted_editor(|code| {
            let room = code
                .room_content_mut::<CodeEditor>()
                .expect("a room with an editor");
            let at = TextPosition::new(line, 0);
            assert!(room.replace_range(at, at, text));
        });
        app.rooms_sync();
    }

    #[test]
    fn typing_in_a_definitions_room_changes_the_file_behind_the_front_tab() {
        let dir = std::env::temp_dir().join(format!("hex-rooms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        let front = dir.join("front.txt");
        let other = dir.join("other.txt");
        std::fs::write(&front, "one\ntwo\n").expect("front written");
        std::fs::write(&other, "alpha\nbeta\ngamma\n").expect("other written");

        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(front.clone(), None, None);
        app.sync_editor_tabs();
        app.mount_active_editor();
        app.ui.update(
            &InputState::default(),
            Rect::new(0.0, 0.0, 1440.0, 900.0),
            0.016,
        );

        app.rooms_await_peek();
        assert!(app.rooms_take_definition(&other, 1));
        assert!(app.editor.index_of_path(&other).is_none(), "no tab to read");

        type_in_room(&mut app, 1, "// ");
        let index = app.editor.index_of_path(&other).expect("a tab behind");
        assert_eq!(app.editor.active_path(), Some(front.as_path()));
        let tab = app.editor.tab(index).expect("the tab");
        assert_eq!(tab.editor().document().text(), "alpha\n// beta\ngamma\n");
        assert!(tab.is_dirty());
        assert_eq!(
            std::fs::read_to_string(&other).expect("still there"),
            "alpha\nbeta\ngamma\n",
            "nothing is written until it is saved"
        );

        // The same file as the one in front: the room and the code follow each other.
        app.rooms_await_peek();
        assert!(app.rooms_take_definition(&front, 0));
        type_in_room(&mut app, 0, "0 ");
        let shown = app
            .with_mounted_editor(|code| code.document().text())
            .expect("the front editor");
        assert_eq!(shown, "0 one\ntwo\n");
        app.with_mounted_editor(|code| {
            let at = TextPosition::new(1, 0);
            assert!(code.replace_range(at, at, "2 "));
        });
        app.rooms_sync();
        let in_room = app
            .with_mounted_editor(|code| {
                code.room_content_mut::<CodeEditor>()
                    .map(|room| room.document().text())
            })
            .flatten()
            .expect("the room");
        assert_eq!(in_room, "0 one\n2 two\n");

        let _ = std::fs::remove_file(front);
        let _ = std::fs::remove_file(other);
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn a_change_room_shows_what_went_and_what_came() {
        let (text, marks) = change_text("a\nb\nc\n", "a\nB\nB2\nc\n").expect("a change");
        assert_eq!(text, "- b\n+ B\n+ B2");
        assert_eq!((marks[0].line, marks[0].count), (0, 1));
        assert_eq!((marks[1].line, marks[1].count), (1, 2));
        assert!(change_text("a\n", "a\n").is_none());
    }
}
