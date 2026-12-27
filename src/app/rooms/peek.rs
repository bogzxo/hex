//! The peek in a room: the code of one place, and beside it the places it was chosen from. The arrows and the mouse choose
//! another one, Enter or two clicks go there, and Tab or a click goes to the code.

use std::path::{Path, PathBuf};

use horizon::ui::editor::{CodeEditor, PeekAnswer, PeekPart, PeekPlace, PeekView};
use horizon_tooling::{Answer, Place, PositionEncodingKind};

use super::{HexApp, LINE_HEIGHT, LINES, PADDING, Reference, Source};
use crate::bridge::AppAction;
use crate::dock::DockWorkbenchHost;
use crate::tools::LspCompleted;
use crate::words::counted;

/// Said while a list has the keyboard.
pub(super) const HINT: &str = "Enter goes there \u{b7} Tab goes to the code \u{b7} Escape closes";

/// Places of one kind, as they are listed.
#[derive(Debug, Clone)]
pub(super) struct Part {
    /// One of them, such as `reference`.
    what: &'static str,
    pub(super) places: Vec<Reference>,
}

impl Part {
    pub(super) const fn new(what: &'static str, places: Vec<Reference>) -> Self {
        Self { what, places }
    }

    /// `Definition`, `References`.
    pub(super) fn title(&self) -> String {
        let mut title = self.what.to_owned();
        title[..1].make_ascii_uppercase();
        if self.places.len() != 1 {
            title.push('s');
        }
        title
    }
}

/// `1 definition, 2 references`.
fn said(parts: &[Part]) -> String {
    let of_each: Vec<_> = parts.iter().map(|part| counted(part.places.len(), part.what)).collect();
    of_each.join(", ")
}

impl From<&Place> for Reference {
    fn from(place: &Place) -> Self {
        let (start, end) = (place.range.start, place.range.end);
        // A name is on one line. A longer range is marked at its start.
        let until = if end.line == start.line { end.character } else { start.character };
        Self {
            path: PathBuf::from(&place.path),
            line: start.line as usize,
            columns: start.character as usize..until as usize,
        }
    }
}

impl Reference {
    fn is_at(&self, other: &Self) -> bool {
        self.path == other.path && self.line == other.line
    }

    /// `line 12`, and for another file than `from` its name too.
    pub(super) fn said(&self, from: &Path) -> String {
        match self.path.file_name() {
            Some(name) if self.path != from => format!("{} {}", name.to_string_lossy(), self.line + 1),
            _ => format!("line {}", self.line + 1),
        }
    }

    /// `PlayerController.hor, line 12`.
    fn in_full(&self) -> String {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        format!("{name}, line {}", self.line + 1)
    }
}

impl HexApp {
    /// Shows `at` in a room under the caret, if a peek asked for it, and asks where else its name is used. `false` when none
    /// did, and the caller goes there as usual.
    pub(in crate::app) fn rooms_take_definition(&mut self, at: Reference, encoding: PositionEncodingKind) -> bool {
        let Some(from) = self.rooms_state.peek_from.take() else {
            return false;
        };
        // The answer to a peek from a file that is no longer in front has nowhere to go.
        if self.editor.active_path() != Some(from.as_path()) {
            return true;
        }
        let name = self.rooms_name_here();
        let (part, shown) = self.rooms_part("definition", vec![at], encoding, &from);
        if !self.rooms_open_peek(name, None, (vec![part], vec![shown]), (0, 0)) {
            return true;
        }
        self.set_status(HINT, false);
        if let Some(mark) = self.tools_request_origin(None) {
            let (line, character) = (mark.lsp.line, mark.lsp.character);
            self.rooms_state.uses = self.tools.request_references(&mark.path, line, character, false);
        }
        true
    }

    /// Takes where the name of a definition is used, for the peek at it. `false` for all other answers.
    pub(super) fn rooms_take_uses(&mut self, done: &LspCompleted) -> bool {
        if self.rooms_state.uses != Some(done.id) {
            return false;
        }
        self.rooms_state.uses = None;
        let (Answer::Places(places), Some(open)) = (&done.answer, &self.rooms_state.open) else {
            return true;
        };
        let known: Vec<_> = open.parts.iter().flat_map(|part| part.places.clone()).collect();
        let uses: Vec<_> = (places.iter().map(Reference::from))
            .filter(|place| !known.iter().any(|known| known.is_at(place)))
            .collect();
        let Some(from) = self.editor.active_path().map(Path::to_path_buf).filter(|_| !uses.is_empty()) else {
            return true;
        };
        let encoding = self.tools.lsp.position_encoding_of(&from);
        let (part, shown) = self.rooms_part("reference", uses, encoding, &from);
        let Some(open) = &mut self.rooms_state.open else { return true };
        open.parts.push(part);
        let says = said(&open.parts);
        self.rooms_with_peek(|peek| {
            let mut parts = peek.parts().to_vec();
            parts.push(shown);
            peek.set_parts(parts);
            peek.set_says(says);
        });
        true
    }

    /// Lists `places` in a room under the caret, with the code of the one that is chosen. `what` is what one of them is.
    pub(in crate::app) fn rooms_list_places(
        &mut self,
        what: &'static str,
        places: Vec<Reference>,
        encoding: PositionEncodingKind,
    ) {
        let Some(from) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        let Some(caret) = self.rooms_with_host(|code| code.caret_position()) else {
            return;
        };
        let name = self.rooms_name_here();
        let (part, shown) = self.rooms_part(what, places, encoding, &from);
        let under_caret = |at: &Reference| {
            at.path == from && at.line == caret.line && (at.columns.start..=at.columns.end).contains(&caret.column)
        };
        let here = part.places.iter().position(under_caret).unwrap_or(0);
        if self.rooms_open_peek(name, None, (vec![part], vec![shown]), (0, here)) {
            self.set_status(HINT, false);
        }
    }

    /// Reads the lines of `places` and puts them in order.
    fn rooms_part(
        &mut self,
        what: &'static str,
        mut places: Vec<Reference>,
        encoding: PositionEncodingKind,
        from: &Path,
    ) -> (Part, PeekPart) {
        let lines = self.rooms_reference_lines(&mut places, encoding, from);
        let listed = (places.iter().zip(lines.text.split('\n')).zip(lines.names)).map(|((place, code), (_, start, long))| PeekPlace {
            code: code.to_owned(),
            marked: start..start + long,
            says: place.said(from),
            ..PeekPlace::default()
        });
        let listed = listed.collect();
        let part = Part::new(what, places);
        let shown = PeekPart::new(part.title(), listed);
        (part, shown)
    }

    /// The word at the caret, which is what a peek is about.
    fn rooms_name_here(&mut self) -> String {
        let name = self.rooms_with_host(|code| {
            let (text, at) = (code.document(), code.caret_position());
            let (start, end) = text.word_at(at);
            text.line_at(at.line).get(start..end).unwrap_or_default().to_owned()
        });
        name.filter(|name| name.contains(char::is_alphanumeric)).unwrap_or_default()
    }

    /// The code of a file as its tab has it, or else as it is saved.
    fn rooms_code_of(&mut self, path: &Path) -> Option<(CodeEditor, Source)> {
        let open = self.rooms_on_path(path, |code| (code.document().text(), code.read_only, code.document().version()));
        let (text, locked, target_version) = match open {
            Some((text, locked, version)) => (text, locked, Some(version)),
            None => match std::fs::read_to_string(path) {
                Ok(text) => (text, false, None),
                Err(_) => {
                    self.set_status(format!("Could not read {}", path.display()), true);
                    return None;
                }
            },
        };
        // What lies outside the project, such as a library's source, is only there to be read.
        let outside = self.primary_root().is_some_and(|root| !path.starts_with(root));
        let mut code = CodeEditor::new(&text);
        self.preferences_style_editor(&mut code);
        code.read_only = locked || outside;
        code.check_syntax = false;
        code.set_minimap(false);
        code.set_file_path(&path.to_string_lossy());
        let source = Source { path: path.to_path_buf(), room_version: code.document().version(), target_version };
        Some((code, source))
    }

    /// Opens a peek about `name` with the code of the place that `chosen` is, by the number of its part and its own there.
    /// `says` stands at the right instead of how many places there are.
    pub(super) fn rooms_open_peek(
        &mut self,
        name: String,
        says: Option<String>,
        (parts, shown): (Vec<Part>, Vec<PeekPart>),
        chosen: (usize, usize),
    ) -> bool {
        let place = parts.get(chosen.0).and_then(|part| part.places.get(chosen.1)).cloned();
        let Some(place) = place else { return false };
        let Some((code, source)) = self.rooms_code_of(&place.path) else {
            return false;
        };
        let says = says.unwrap_or_else(|| said(&parts));
        let mut peek = PeekView::new(name, code).with_place(place.in_full()).with_says(says);
        peek.set_parts(shown);
        peek.choose(chosen.0, chosen.1);
        peek.show(place.line, place.columns, self.theme.ui_theme());
        let high = LINES as f32 * LINE_HEIGHT + PADDING + PeekView::HEAD;
        if !self.rooms_open(high, peek, Some(source)) {
            return false;
        }
        if let Some(open) = &mut self.rooms_state.open {
            open.parts = parts;
        }
        true
    }

    pub(super) fn rooms_with_peek<R>(&mut self, work: impl FnOnce(&mut PeekView) -> R) -> Option<R> {
        self.rooms_with_host(|code| code.room_content_mut::<PeekView>().map(work)).flatten()
    }

    /// Reads the editor in front without having the window drawn again. `None` while it is back in its tab.
    pub(super) fn rooms_read_host<R>(&self, work: impl FnOnce(&CodeEditor) -> R) -> Option<R> {
        self.mounted_tab?;
        let slot = self.editor_slot?;
        let host = self.ui.get::<DockWorkbenchHost>(self.workbench_host?)?;
        host.read_center_ui(|ui| ui.get::<CodeEditor>(slot).map(work)).flatten()
    }

    /// Does what was chosen in the list of a peek. Once a frame, after the UI has had the input.
    pub(in crate::app) fn rooms_answer(&mut self) {
        if self.rooms_state.open.as_ref().is_none_or(|open| open.parts.is_empty()) {
            return;
        }
        let asks = self.rooms_read_host(|code| code.room_content::<PeekView>().is_some_and(PeekView::has_answers));
        if asks == Some(false) {
            return;
        }
        for answer in self.rooms_with_peek(PeekView::take_answers).unwrap_or_default() {
            match answer {
                PeekAnswer::Shows(part, place) => self.rooms_show_place(part, place),
                PeekAnswer::Opens(_, row, opens) => self.rooms_open_calls(row, opens),
                PeekAnswer::Goes(part, place) => {
                    let Some(place) = self.rooms_place(part, place) else { continue };
                    // What was typed just now is in the tab before the room goes.
                    self.rooms_sync();
                    self.rooms_close();
                    self.queue.push(AppAction::OpenFileAt {
                        path: place.path,
                        line: place.line,
                        column: place.columns.start,
                    });
                    return;
                }
            }
        }
    }

    fn rooms_place(&self, part: usize, place: usize) -> Option<Reference> {
        self.rooms_state.open.as_ref()?.parts.get(part)?.places.get(place).cloned()
    }

    /// Shows the code of another place of the list.
    fn rooms_show_place(&mut self, part: usize, place: usize) {
        // What was typed just now is in the tab before other code takes its place.
        self.rooms_sync();
        let Some(place) = self.rooms_place(part, place) else { return };
        let is_shown = |source: &Source| source.path == place.path;
        let open = self.rooms_state.open.as_ref();
        let other = if open.and_then(|open| open.source.as_ref()).is_some_and(is_shown) {
            None
        } else {
            let Some((code, source)) = self.rooms_code_of(&place.path) else { return };
            if let Some(open) = &mut self.rooms_state.open {
                open.source = Some(source);
            }
            Some(code)
        };
        let theme = *self.theme.ui_theme();
        self.rooms_with_peek(|peek| {
            if let Some(code) = other {
                peek.set_code(code);
            }
            peek.set_place(place.in_full());
            peek.show(place.line, place.columns.clone(), &theme);
        });
        self.ui.request_redraw();
    }
}
