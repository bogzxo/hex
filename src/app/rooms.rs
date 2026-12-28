//! Rooms between the lines: the code opens under a line and shows a definition, a change, a
//! problem or a failed test there, and closes up again on `Escape`. One room at a time, and only
//! the editor itself decides its size.
//!
//! The code of a peek is a real editor. What is typed in it goes into the file's tab, which is
//! opened behind the current one if need be, so saving and undoing work as they do anywhere.

mod calls;
mod peek;

use std::path::{Path, PathBuf};

use horizon::ui::editor::CodeEditor;
use horizon::ui::editor::{LineChange, LineChangeKind, PeekView};
use horizon_text::TextPosition;
use horizon_tooling::lsp_encoding::{byte_to_column, column_to_byte};
use horizon_tooling::{DiagnosticSeverity, PositionEncodingKind};

use super::HexApp;
use super::engine_mode::{position, replacement};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::TabId;
use crate::tools::LspCompleted;
use crate::tools::lsp::{Hierarchy, RequestId};

/// Lines a peek asks for.
const LINES: usize = 18;
/// One line of a room, and the space around them, in logical pixels.
const LINE_HEIGHT: f32 = 20.0;
const PADDING: f32 = 12.0;
/// How every hint about the keys of a room ends.
const CLOSES: &str = "Escape closes";
/// About how many letters fit a room's row, to size a room for wrapped words.
const WRAP_GUESS: usize = 90;

#[derive(Debug, Default)]
pub(super) struct RoomsState {
    /// The file a peek was asked from, until the server answers.
    peek_from: Option<PathBuf>,
    /// The definition that was asked for is to come up beside the file in use.
    goes_beside: bool,
    /// Where the name of the definition in the room is used, asked and not answered yet.
    uses: Option<RequestId>,
    /// The calls a language server was asked for.
    asked: calls::CallsAsked,
    open: Option<OpenRoom>,
}

#[derive(Debug)]
struct OpenRoom {
    /// The tab whose editor the room is in.
    host: TabId,
    /// The file whose code the room shows. Words that are only read have none.
    source: Option<Source>,
    /// Where the places of its list are.
    parts: Vec<peek::Part>,
    /// The tree of calls the list shows.
    calls: Option<calls::CallTree>,
}

/// One place a name is used. The columns are the server's until the line is read, then bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reference {
    pub(super) path: PathBuf,
    pub(super) line: usize,
    pub(super) columns: std::ops::Range<usize>,
}

/// A file with references, and the row that its first line is on.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReferenceFile {
    pub(super) row: usize,
    pub(super) name: String,
    /// The folder it is in, `""` for one in the project's own folder.
    pub(super) folder: String,
    pub(super) places: usize,
}

/// The lines of a list of references: the code without its indentation, each with where the name is in
/// it, and the files they are in.
pub(super) struct ReferenceLines {
    pub(super) text: String,
    pub(super) numbers: Vec<u32>,
    pub(super) names: Vec<(usize, usize, usize)>,
    pub(super) files: Vec<ReferenceFile>,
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
        out.files.push(ReferenceFile {
            row,
            name: shown.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            folder: shown.parent().unwrap_or(Path::new("")).to_string_lossy().into_owned(),
            places: of_file.len(),
        });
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

    /// Takes the answers this module asked for. `false` for all others.
    pub(super) fn rooms_take_answer(&mut self, done: &LspCompleted) -> bool {
        self.rooms_take_uses(done) || self.rooms_take_calls(done)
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

    fn rooms_line_of(&mut self, path: &Path, line: usize) -> String {
        let as_saved = || Some(std::fs::read_to_string(path).ok()?.lines().nth(line)?.to_owned());
        self.rooms_on_path(path, |code| code.document().line_at(line).to_owned()).or_else(as_saved).unwrap_or_default()
    }

    /// The byte that a column of a language server or a compiler is at. They count the letters of a line, each in its own way.
    pub(super) fn rooms_byte_at(&mut self, path: &Path, line: usize, column: usize) -> usize {
        let text = self.rooms_line_of(path, line);
        column_to_byte(&text, column as u32, self.tools.lsp.position_encoding_of(path))
    }

    /// The other way round.
    pub(super) fn rooms_column_at(&mut self, path: &Path, line: usize, byte: usize) -> usize {
        let text = self.rooms_line_of(path, line);
        byte_to_column(&text, byte, self.tools.lsp.position_encoding_of(path)) as usize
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
        let height = rows.max(1) as f32 * LINE_HEIGHT + PADDING + PeekView::HEAD;
        self.rooms_with_host(|code| {
            code.document_mut()
                .move_to(TextPosition::new(line, 0), false);
        });
        let peek = PeekView::new(what, room).with_place(format!("line {}", line + 1));
        if self.rooms_open(height, peek, None) {
            self.set_status(CLOSES, false);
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

    fn rooms_open(&mut self, height: f32, room: PeekView, source: Option<Source>) -> bool {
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
            parts: Vec::new(),
            calls: None,
        });
        self.ui.request_redraw();
        true
    }

    fn rooms_close(&mut self) {
        self.rooms_state.uses = None;
        if let Some(open) = self.rooms_state.open.take() {
            self.rooms_on_tab(open.host, CodeEditor::close_room);
            self.rooms_forget_keys();
        }
    }

    /// The status bar says the keys of a room only while there is one.
    fn rooms_forget_keys(&mut self) {
        if self.status.message.ends_with(CLOSES) {
            self.set_status("", false);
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

    /// Whether the room was closed or typed in, or its file changed beside it. Only looks, so that an open room doesn't have
    /// the window drawn all the time.
    fn rooms_have_news(&self, open: &OpenRoom) -> bool {
        if self.mounted_tab != Some(open.host) {
            return true;
        }
        let shown = self.rooms_read_host(|code| {
            let room = code.room_content::<PeekView>().filter(|_| code.room_is_open())?;
            Some((room.code().document().version(), code.document().version()))
        });
        let Some(Some((in_room, in_front))) = shown else {
            return true;
        };
        let Some(source) = &open.source else {
            return false;
        };
        if in_room != source.room_version {
            return true;
        }
        let index = self.editor.index_of_path(&source.path);
        let Some(tab) = index.and_then(|index| self.editor.tab(index)) else {
            return false;
        };
        let now = if tab.id() == open.host {
            in_front
        } else if self.documents_split_tab() == Some(tab.id()) {
            return true;
        } else {
            tab.editor().document().version()
        };
        source.target_version.is_some_and(|known| known != now)
    }

    /// Keeps the code of a peek and its file the same. Called every frame.
    pub(super) fn rooms_sync(&mut self) {
        let Some(open) = &self.rooms_state.open else {
            return;
        };
        let host = open.host;
        if !self.rooms_have_news(open) {
            return;
        }
        self.rooms_host();
        if self.mounted_tab != Some(host) {
            if self.editor.tab_by_id(host).is_none() {
                self.rooms_state.open = None;
                self.rooms_forget_keys();
            }
            return;
        }
        let seen = self.rooms_with_host(|code| {
            if code.take_room_closed() || !code.room_is_open() {
                return None;
            }
            Some(
                code.room_content::<PeekView>()
                    .map(|room| room.code().document().version()),
            )
        });
        let Some(Some(room_version)) = seen else {
            self.rooms_state.open = None;
            self.rooms_forget_keys();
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
            let room = code.room_content::<PeekView>()?.code().document();
            Some((room.text(), room.version()))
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
            code.room_content_mut::<PeekView>().map(|room| {
                let room = room.code_mut();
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
    /// the room is in. `false` leaves saving to the tab in front, as from the list of a peek in whose
    /// file nothing was typed.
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
        let index = self.editor.index_of_path(&path);
        let is_changed = index.and_then(|index| self.editor.tab(index)).is_some_and(|tab| tab.is_dirty());
        let in_room = self.rooms_with_host(|code| {
            let in_code = code.room_content::<PeekView>().is_some_and(PeekView::is_in_code);
            code.room_has_focus() && (in_code || is_changed)
        });
        if in_room != Some(true) || self.editor.active_path() == Some(path.as_path()) {
            return false;
        }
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
    use horizon::ui::editor::PeekView;
    use horizon_core::Rect;
    use horizon_input::InputState;
    use horizon_text::TextPosition;

    use std::path::Path;

    use horizon_tooling::PositionEncodingKind;

    use super::{CLOSES, Reference, change_text, reference_lines};
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::bridge::AppAction;

    /// Where a definition is, on a line of its own.
    fn line_of(path: &Path, line: usize) -> Reference {
        Reference { path: path.to_path_buf(), line, columns: 0..0 }
    }

    fn peek_at(app: &mut HexApp, path: &Path, line: usize) {
        app.rooms_await_peek();
        assert!(app.rooms_take_definition(line_of(path, line), PositionEncodingKind::Utf8));
    }

    /// A key as the room gets it while the keyboard is in it.
    pub(super) fn press(app: &mut HexApp, key: horizon_input::Key) {
        use horizon::ui::{EventCtx, Widget};
        use horizon_input::{Event, InputEvent, Modifiers};
        let bounds = Rect::new(0.0, 0.0, 800.0, 200.0);
        let font = horizon_graphics::Font::mono();
        let mut ctx = EventCtx::new(bounds, bounds, true, false, false, true, font);
        let event = Event { time: 0.0, event: InputEvent::key(key, true), modifiers: Modifiers::default(), mouse: bounds.center() };
        app.rooms_with_peek(|peek| peek.event(&mut ctx, &event)).expect("a peek");
        app.rooms_answer();
    }

    /// Types `text` at the start of the room's `line`, as the keyboard would.
    fn type_in_room(app: &mut HexApp, line: usize, text: &str) {
        app.with_mounted_editor(|code| {
            let room = code
                .room_content_mut::<PeekView>()
                .expect("a room with a peek")
                .code_mut();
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

        peek_at(&mut app, &other, 1);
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
        peek_at(&mut app, &front, 0);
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
                code.room_content::<PeekView>()
                    .map(|room| room.code().document().text())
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
        app.rooms_list_places("reference", vec![place(0), place(2)], PositionEncodingKind::Utf16);
        assert!(app.rooms_state.open.is_some(), "the list is open");
        assert!(app.status.message.ends_with(CLOSES), "{}", app.status.message);

        app.queue.drain().for_each(drop);
        app.unmount_active_editor();
        press(&mut app, horizon_input::Key::Enter);
        assert!(app.rooms_state.open.is_none(), "Enter closes the list");
        assert_eq!(app.status.message, "", "nothing is there for the keys any more");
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

        peek_at(&mut app, &other, 1);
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
        assert!(app.asked().is_some(), "Hex asks which counts");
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
        let files: Vec<_> = lines.files.iter().map(|file| (file.row, &*file.name, &*file.folder, file.places)).collect();
        assert_eq!(files, [(0, "a.hor", "scripts", 2), (2, "b.hor", "", 1)]);
    }
}
