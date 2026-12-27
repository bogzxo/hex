//! Rooms between the lines: the code opens under a line and shows a definition, a change, a
//! problem or a failed test there, and closes up again on `Escape`. One room at a time, and only
//! the editor itself decides its size.
//!
//! A definition's room is a real editor. What is typed in it goes into the file's tab, which is
//! opened behind the current one if need be, so saving and undoing work as they do anywhere.

mod calls;

use std::path::{Path, PathBuf};

use horizon::ui::editor::CodeEditor;
use horizon::ui::editor::{CodeLensItem, LineChange, LineChangeKind, RangeHighlight};
use horizon_input::{InputState, Key, MouseButton};
use horizon_text::TextPosition;
use horizon_tooling::lsp_encoding::column_to_byte;
use horizon_tooling::{DiagnosticSeverity, PositionEncodingKind};

use super::HexApp;
use super::engine_mode::{position, replacement};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::TabId;
use crate::tools::lsp::Hierarchy;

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
    /// The definition that was asked for is to come up beside the file in use.
    goes_beside: bool,
    /// The calls a language server was asked for.
    asked: calls::CallsAsked,
    open: Option<OpenRoom>,
}

#[derive(Debug)]
struct OpenRoom {
    /// The tab whose editor the room is in.
    host: TabId,
    /// The file the room edits, for a definition.
    source: Option<Source>,
    /// Where the lines of the room are, for a list of references.
    places: Vec<Reference>,
    /// The tree of calls the room shows.
    calls: Option<calls::CallTree>,
}

/// One place a name is used. The columns are the server's until the line is read, then bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reference {
    pub(super) path: PathBuf,
    pub(super) line: usize,
    pub(super) columns: std::ops::Range<usize>,
}

/// The lines of a list of references: the code without its indentation, each with where the name is in
/// it, and what stands above the first line of every file.
pub(super) struct ReferenceLines {
    pub(super) text: String,
    pub(super) numbers: Vec<u32>,
    pub(super) names: Vec<(usize, usize, usize)>,
    pub(super) files: Vec<(usize, String)>,
}

/// `read` gives the text of a file, `root` is what the paths are shown without. The columns of `places`
/// come counted as `encoding` says and are bytes afterwards.
fn reference_lines(
    places: &mut [Reference],
    encoding: PositionEncodingKind,
    root: Option<&Path>,
    mut read: impl FnMut(&Path) -> String,
) -> ReferenceLines {
    let mut out = ReferenceLines {
        text: String::new(),
        numbers: Vec::new(),
        names: Vec::new(),
        files: Vec::new(),
    };
    let mut row = 0;
    for of_file in places.chunk_by_mut(|a, b| a.path == b.path) {
        let path = of_file[0].path.clone();
        let path = path.as_path();
        let text = read(path);
        let lines: Vec<&str> = text.lines().collect();
        let shown = root
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path);
        let name = shown.file_name().unwrap_or_default().to_string_lossy();
        let folder = shown.parent().map(Path::to_string_lossy);
        let folder = folder.filter(|folder| !folder.is_empty());
        out.files.push((
            row,
            [Some(name), folder]
                .into_iter()
                .flatten()
                .chain([of_file.len().to_string().into()])
                .collect::<Vec<_>>()
                .join("  \u{b7}  "),
        ));
        for place in of_file {
            let line = lines.get(place.line).copied().unwrap_or_default();
            let byte = |column: usize| column_to_byte(line, column as u32, encoding);
            place.columns = byte(place.columns.start)..byte(place.columns.end);
            let said = line.trim();
            let indent = line.len() - line.trim_start().len();
            if row > 0 {
                out.text.push('\n');
            }
            out.text.push_str(said);
            out.numbers.push(place.line as u32 + 1);
            let start = place.columns.start.saturating_sub(indent).min(said.len());
            let end = place.columns.end.saturating_sub(indent).min(said.len());
            out.names.push((row, start, end.saturating_sub(start)));
            row += 1;
        }
    }
    out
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
            ("editor.definition_to_side", "Open Definition to the Side", "Ctrl+K F12"),
            ("editor.callers", "Show Incoming Calls", "Alt+Shift+H"),
            ("editor.called", "Show Outgoing Calls", ""),
            ("editor.supertypes", "Show Supertypes", ""),
            ("editor.subtypes", "Show Subtypes", ""),
            ("editor.peek_change", "Peek Change at Cursor", ""),
            ("editor.peek_problem", "Peek Problem at Cursor", "Alt+F8"),
            ("editor.peek_test", "Peek Failed Test at Cursor", ""),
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
            "editor.callers" => self.rooms_ask_calls(Hierarchy::Callers),
            "editor.called" => self.rooms_ask_calls(Hierarchy::Callees),
            "editor.supertypes" => self.rooms_ask_calls(Hierarchy::Supertypes),
            "editor.subtypes" => self.rooms_ask_calls(Hierarchy::Subtypes),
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

    /// The next definition the server answers with comes up beside the file in use.
    pub(super) fn rooms_await_beside(&mut self) {
        self.rooms_state.goes_beside = true;
    }

    /// Forgets what a definition was asked for, so `F12` goes to it again.
    pub(super) fn rooms_forget_peek(&mut self) {
        self.rooms_state.peek_from = None;
        self.rooms_state.goes_beside = false;
    }

    /// What goes to a definition, beside the file in use if that was asked for.
    pub(super) fn rooms_way_to_definition(&mut self, path: PathBuf, line: usize, column: usize) -> AppAction {
        if std::mem::take(&mut self.rooms_state.goes_beside) {
            AppAction::OpenBeside { path, at: Some((line, column)) }
        } else {
            AppAction::OpenFileAt { path, line, column }
        }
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

    /// Puts `places` in order and reads their lines.
    pub(super) fn rooms_reference_lines(
        &mut self,
        places: &mut Vec<Reference>,
        encoding: PositionEncodingKind,
        from: &Path,
    ) -> ReferenceLines {
        // The file in front first, then by name.
        places.sort_by(|a, b| {
            let key =
                |at: &Reference| (at.path != from, at.path.clone(), at.line, at.columns.start);
            key(a).cmp(&key(b))
        });
        places.dedup();
        let root = self.primary_root();
        reference_lines(places, encoding, root.as_deref(), |path| {
            self.rooms_text_of(path)
        })
    }

    /// The text of a file as its tab has it, or else as it is saved.
    fn rooms_text_of(&mut self, path: &Path) -> String {
        self.rooms_on_path(path, |code| code.document().text())
            .or_else(|| std::fs::read_to_string(path).ok())
            .unwrap_or_default()
    }

    /// Lists `places` in a room under the caret, each with its line in the colours of the code. The
    /// arrows and the mouse choose one, Enter or a click goes there and Escape closes the list.
    pub(super) fn rooms_list_references(
        &mut self,
        mut places: Vec<Reference>,
        encoding: PositionEncodingKind,
    ) {
        let Some(from) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let Some(caret) = self.rooms_with_host(|code| code.caret_position()) else {
            return;
        };
        let lines = self.rooms_reference_lines(&mut places, encoding, &from);
        let here = places
            .iter()
            .position(|at| {
                at.path == from
                    && at.line == caret.line
                    && (at.columns.start..=at.columns.end).contains(&caret.column)
            })
            .unwrap_or(0);

        let mut room = self.rooms_text(&lines.text);
        room.set_file_path(&from.to_string_lossy());
        room.set_word_wrap(false);
        room.sticky_scroll = false;
        room.line_numbers = true;
        room.set_diff_line_numbers(Some((Vec::new(), lines.numbers)));
        let color = self.theme.colors().accent.with_alpha(0.28);
        room.set_range_highlights(
            lines
                .names
                .into_iter()
                .map(|(line, column, length)| RangeHighlight {
                    line,
                    column,
                    length,
                    color,
                })
                .collect(),
        );
        let files = lines.files.len();
        room.set_lenses(
            lines
                .files
                .into_iter()
                .map(|(line, title)| CodeLensItem {
                    line,
                    title,
                    above: true,
                    command: String::new(),
                })
                .collect(),
        );
        room.document_mut()
            .move_to(TextPosition::new(here, 0), false);
        room.reveal_caret();
        let rows = (places.len() + files).min(LINES);
        let count = places.len();
        if self.rooms_open(rows as f32 * LINE_HEIGHT + PADDING, room, None) {
            if let Some(open) = &mut self.rooms_state.open {
                open.places = places;
            }
            let places = if count == 1 { "place" } else { "places" };
            self.set_status(
                format!("{count} {places} \u{b7} Enter goes there \u{b7} Escape closes"),
                false,
            );
        }
    }

    /// Goes to the place that Enter or a click chose in a list of references. Once a frame, after the
    /// UI has had the input.
    pub(super) fn rooms_choose(&mut self, input: &InputState) {
        let entered = input.pressed(Key::Enter) || input.pressed(Key::KeypadEnter);
        let clicked = input.button(MouseButton::Left).released;
        let listed = |open: &OpenRoom| !open.places.is_empty();
        if !(entered || clicked) || !self.rooms_state.open.as_ref().is_some_and(listed) {
            return;
        }
        let row = self.rooms_with_host(|code| {
            if !code.room_has_focus() {
                return None;
            }
            let inside = code.room_contains(input.mouse);
            code.room_content_mut::<CodeEditor>()
                .filter(|room| entered || inside && !room.document().has_selection())
                .map(|room| room.caret_position().line)
        });
        let Some(row) = row.flatten() else {
            return;
        };
        let place = self
            .rooms_state
            .open
            .as_ref()
            .and_then(|open| open.places.get(row).cloned());
        if let Some(place) = place {
            self.rooms_close();
            self.queue.push(AppAction::OpenFileAt {
                path: place.path,
                line: place.line,
                column: place.columns.start,
            });
        }
    }

    /// Shows the lines of the change at `line`, or at the caret, as they were and as they are.
    pub(super) fn rooms_peek_change(&mut self, line: Option<usize>) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let Some((caret, text)) =
            self.rooms_with_host(|code| (code.caret_position().line, code.document().text()))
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
        let found = self.rooms_with_host(|code| {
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
        let Some((caret, lines)) = self
            .rooms_with_host(|code| (code.caret_position().line, code.document().lines().to_vec()))
        else {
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
    pub(super) fn rooms_text(&mut self, text: &str) -> CodeEditor {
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
        self.rooms_with_host(|code| {
            code.document_mut()
                .move_to(TextPosition::new(line, 0), false);
        });
        if self.rooms_open(height, room, None) {
            self.set_status(format!("{what} \u{b7} Escape closes"), false);
        }
    }

    /// Opens `room` under the caret's line of the editor in front, closing the room there was.
    /// Runs `work` on the editor in front, which has the room in it. A part of the frame has it back
    /// in its tab, when problems arrive or the find bar is open, and what a room is asked or told in
    /// that part would be lost.
    fn rooms_with_host<R>(&mut self, work: impl FnOnce(&mut CodeEditor) -> R) -> Option<R> {
        self.rooms_host();
        self.with_mounted_editor(work)
    }

    fn rooms_host(&mut self) {
        if self.mounted_tab.is_none() {
            self.mount_active_editor();
        }
    }

    fn rooms_open(&mut self, height: f32, room: CodeEditor, source: Option<Source>) -> bool {
        self.rooms_host();
        self.rooms_close();
        let Some(host) = self.mounted_tab else {
            return false;
        };
        let opened = self.rooms_with_host(|code| {
            let caret = code.caret_position().line;
            code.open_room(caret, height, room)
        });
        if opened != Some(true) {
            return false;
        }
        self.rooms_state.open = Some(OpenRoom {
            host,
            source,
            places: Vec::new(),
            calls: None,
        });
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
            return self.rooms_with_host(work);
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
        self.rooms_host();
        if self.mounted_tab != Some(host) {
            if self.editor.tab_by_id(host).is_none() {
                self.rooms_state.open = None;
            }
            return;
        }
        let seen = self.rooms_with_host(|code| {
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
        let Some(text) = self.rooms_with_host(|code| {
            code.room_content_mut::<CodeEditor>()
                .map(|room| (room.document().text(), room.document().version()))
        }) else {
            return;
        };
        let Some((text, room_version)) = text else {
            return;
        };
        if self.editor.index_of_path(path).is_none() {
            self.editor.open_background(path);
            if self.editor.index_of_path(path).is_none() {
                self.set_status(format!("Could not open {}", path.display()), true);
                return;
            }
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
        let room_version = self.rooms_with_host(|code| {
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
        if self.rooms_with_host(|code| code.room_has_focus()) != Some(true)
            || self.editor.active_path() == Some(path.as_path())
        {
            return false;
        }
        let index = self.editor.index_of_path(&path);
        if let Some(tab) = index.and_then(|index| self.editor.tab(index)) {
            // The file may be in the second pane, whose editor has to be back in its tab for this.
            self.documents_save_tab(tab.id());
            self.tabs_dirty = true;
        }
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
    use horizon_input::{InputEvent, InputState, Key};
    use horizon_text::TextPosition;

    use std::path::Path;

    use horizon_tooling::PositionEncodingKind;

    use super::{Reference, change_text, reference_lines};
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::bridge::AppAction;

    /// The input of a frame in which `key` went down.
    pub(super) fn pressed(key: Key) -> InputState {
        let mut input = InputState::default();
        input.push(InputEvent::Key {
            key,
            down: true,
            repeat: false,
        });
        input
    }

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
    fn a_list_opens_and_takes_enter_while_its_editor_is_back_in_the_tab() {
        let dir = std::env::temp_dir().join(format!("hex-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        let front = dir.join("front.txt");
        std::fs::write(&front, "one\ntwo\none\n").expect("a file");
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(front.clone(), None, None);
        app.sync_editor_tabs();
        app.mount_active_editor();

        let place = |line| Reference {
            path: front.clone(),
            line,
            columns: 0..3,
        };
        app.unmount_active_editor();
        app.rooms_list_references(vec![place(0), place(2)], PositionEncodingKind::Utf16);
        assert!(app.rooms_state.open.is_some(), "the list is open");

        app.queue.drain().for_each(drop);
        app.unmount_active_editor();
        app.rooms_choose(&pressed(Key::Enter));
        assert!(app.rooms_state.open.is_none(), "Enter closes the list");
        assert!(
            app.queue
                .drain()
                .any(|action| matches!(action, AppAction::OpenFileAt { line: 0, .. })),
            "and goes to the place"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_room_saves_the_file_that_is_open_in_the_second_pane() {
        let dir = std::env::temp_dir().join(format!("hex-side-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        let front = dir.join("front.txt");
        let other = dir.join("other.txt");
        std::fs::write(&front, "one\n").expect("front written");
        std::fs::write(&other, "alpha\nbeta\n").expect("other written");
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(other.clone(), None, None);
        app.open_file_at(front.clone(), None, None);
        app.sync_editor_tabs();
        let index = app.editor.index_of_path(&other).expect("a tab");
        app.documents_open_to_side(index);
        let index = app.editor.index_of_path(&front).expect("a tab");
        app.select_tab(index);
        app.mount_active_editor();
        assert_eq!(app.editor.active_path(), Some(front.as_path()));
        assert!(app.documents_split_tab().is_some(), "both are in view");

        app.rooms_await_peek();
        assert!(app.rooms_take_definition(&other, 1));
        type_in_room(&mut app, 1, "// ");
        assert!(app.rooms_save(), "the room takes the save");
        app.editor.finish_saves();
        let saved = std::fs::read_to_string(&other).expect("still there");
        assert_eq!(saved, "alpha\n// beta\n");

        // Another program changed it since: nothing is written over that, and Hex asks.
        std::fs::write(&other, "from outside, and longer\n").expect("other written");
        type_in_room(&mut app, 0, "0 ");
        assert!(app.rooms_save());
        app.editor.finish_saves();
        let kept = std::fs::read_to_string(&other).expect("still there");
        assert_eq!(kept, "from outside, and longer\n");
        assert!(app.documents_question().is_some(), "HexRS asks which counts");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_change_room_shows_what_went_and_what_came() {
        let (text, marks) = change_text("a\nb\nc\n", "a\nB\nB2\nc\n").expect("a change");
        assert_eq!(text, "- b\n+ B\n+ B2");
        assert_eq!((marks[0].line, marks[0].count), (0, 1));
        assert_eq!((marks[1].line, marks[1].count), (1, 2));
        assert!(change_text("a\n", "a\n").is_none());
    }

    #[test]
    fn references_are_listed_by_file_with_the_name_marked() {
        let place = |path: &str, line, from| Reference {
            path: path.into(),
            line,
            columns: from..from + 5,
        };
        // The server counts in UTF-16, and what is in front of the name is longer in bytes.
        let mut places = [
            place("/p/scripts/a.hor", 0, 4),
            place("/p/scripts/a.hor", 2, 9),
            place("/p/b.hor", 0, 0),
        ];
        let lines = reference_lines(
            &mut places,
            PositionEncodingKind::Utf16,
            Some(Path::new("/p")),
            |path| match path.file_name().and_then(|name| name.to_str()) {
                Some("a.hor") => "let speed = 1;\n\n    \"\u{e4}\", speed\n".to_owned(),
                _ => "speed: 2".to_owned(),
            },
        );
        assert_eq!(lines.text, "let speed = 1;\n\"\u{e4}\", speed\nspeed: 2");
        assert_eq!(lines.numbers, [1, 3, 1]);
        for (row, start, length) in lines.names {
            let line = lines.text.lines().nth(row).expect("a row");
            assert_eq!(&line[start..start + length], "speed");
        }
        let files: Vec<_> = lines
            .files
            .iter()
            .map(|(row, name)| (*row, name.as_str()))
            .collect();
        assert_eq!(
            files,
            [
                (0, "a.hor  \u{b7}  scripts  \u{b7}  2"),
                (2, "b.hor  \u{b7}  1")
            ]
        );
    }
}
