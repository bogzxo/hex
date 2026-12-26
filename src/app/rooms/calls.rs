//! Who calls a function and what it calls, and what a type is made from and what is made from it: a tree in a room under
//! the caret. Every row is a line of code, with a call in it or with the declaration of a type. A row opens to the same
//! about its own function or type, asked for only then, so a deep tree costs no more than what is looked at.

use std::path::{Path, PathBuf};

use horizon::ui::editor::{CodeEditor, CodeLensItem, RangeHighlight};
use horizon_input::{InputState, Key, MouseButton};
use horizon_text::TextPosition;
use horizon_tooling::lsp_encoding::column_to_byte;
use horizon_tooling::{Answer, Call, HierarchyItem, Place, PositionEncodingKind};

use super::{HexApp, LINE_HEIGHT, LINES, PADDING, Reference};
use crate::bridge::AppAction;
use crate::tools::LspCompleted;
use crate::tools::lsp::{Hierarchy, RequestId};

const CLOSED: &str = "\u{25b8} ";
const OPEN: &str = "\u{25be} ";
/// As wide as the marks above, for a row that does not open.
const LEAF: &str = "  ";
const INDENT: &str = "    ";

/// What was asked and has not been answered yet.
#[derive(Debug, Default)]
pub(super) struct CallsAsked {
    /// The function or the type at the caret, asked from this file.
    root: Option<(RequestId, PathBuf, Hierarchy)>,
    calls: Option<Asked>,
}

#[derive(Debug)]
struct Asked {
    id: RequestId,
    /// The file in front when it was asked, whose server answers.
    from: PathBuf,
    of: HierarchyItem,
    lists: Hierarchy,
    /// The row that opens, or `None` for a new tree.
    row: Option<usize>,
}

/// The tree a room shows.
#[derive(Debug)]
pub(super) struct CallTree {
    from: PathBuf,
    root: HierarchyItem,
    lists: Hierarchy,
    rows: Vec<Row>,
    /// The row the caret was in, which Left and Right are about.
    at: usize,
    /// A room shows it already, whose place in the list is kept.
    drawn: bool,
}

#[derive(Debug, Clone)]
struct Row {
    depth: usize,
    /// The function or the type at the other end, on the first row of its calls only.
    function: Option<HierarchyItem>,
    state: State,
    place: Reference,
    /// The line of code, without its indentation.
    code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Closed,
    Open,
    Leaf,
}

impl Hierarchy {
    /// The line above the tree.
    fn heading(self, name: &str) -> String {
        match self {
            Self::Callers => format!("What calls {name}"),
            Self::Callees => format!("What {name} calls"),
            Self::Supertypes => format!("Supertypes of {name}"),
            Self::Subtypes => format!("Subtypes of {name}"),
        }
    }

    /// What the status bar says about `count` rows below `name`.
    fn said(self, count: usize, name: &str) -> String {
        match (self, count) {
            (Self::Callers, 0) if name.contains(" on ") || name.starts_with("on ") => {
                format!("The game itself calls {name}.")
            }
            (Self::Callers, 0) => format!("Nothing calls {name}."),
            (Self::Callers, 1) => format!("1 caller of {name}"),
            (Self::Callers, _) => format!("{count} callers of {name}"),
            (Self::Callees, 0) => format!("{name} calls no function of this project."),
            (Self::Callees, 1) => format!("{name} calls 1 function"),
            (Self::Callees, _) => format!("{name} calls {count} functions"),
            (Self::Supertypes, 0) => format!("{name} has no supertypes."),
            (Self::Supertypes, 1) => format!("1 supertype of {name}"),
            (Self::Supertypes, _) => format!("{count} supertypes of {name}"),
            (Self::Subtypes, 0) => format!("{name} has no subtypes."),
            (Self::Subtypes, 1) => format!("1 subtype of {name}"),
            (Self::Subtypes, _) => format!("{count} subtypes of {name}"),
        }
    }
}

/// A type is where it's declared. No line refers to it like a call does.
fn as_calls(types: &[HierarchyItem]) -> Vec<Call> {
    types.iter().map(|other| Call { other: other.clone(), sites: Vec::new() }).collect()
}

/// A function or a type as a row says it, with what it is in.
fn title(of: &HierarchyItem) -> String {
    if of.detail.is_empty() || of.detail.contains(['/', '\\', ' ']) {
        of.name.clone()
    } else {
        // `Door.open`, and `Door on ready` for what the engine calls.
        let between = if of.name.starts_with("on ") { ' ' } else { '.' };
        format!("{}{between}{}", of.detail, of.name)
    }
}

impl Row {
    fn opens(&self) -> &'static str {
        match self.state {
            State::Closed => CLOSED,
            State::Open => OPEN,
            State::Leaf => LEAF,
        }
    }

    /// How much of the row's text opens it when it is clicked.
    fn handle(&self) -> usize {
        self.depth * INDENT.len() + self.opens().len()
    }
}

/// The rows of `calls`, `depth` deep. `read` gives a file's text.
fn rows_of(
    calls: Vec<Call>,
    lists: Hierarchy,
    depth: usize,
    encoding: PositionEncodingKind,
    mut read: impl FnMut(&Path) -> String,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut last: Option<(PathBuf, String)> = None;
    for call in calls {
        // Where it is called from is what is looked for, and of what it calls where that is written.
        let mut places: Vec<Place> = if lists == Hierarchy::Callers && !call.sites.is_empty() {
            call.sites
        } else {
            vec![call.other.declared.clone()]
        };
        // Two calls in one line are one row.
        places.dedup_by_key(|at| (at.path.clone(), at.range.start.line));
        for (index, at) in places.into_iter().enumerate() {
            let path = PathBuf::from(&at.path);
            if last.as_ref().is_none_or(|(known, _)| *known != path) {
                last = Some((path.clone(), read(&path)));
            }
            let text = last.as_ref().map_or("", |(_, text)| text);
            let line = at.range.start.line as usize;
            let code = text.lines().nth(line).unwrap_or_default();
            let byte = |column: u32| column_to_byte(code, column, encoding);
            let start = byte(at.range.start.character);
            let end = if at.range.end.line == at.range.start.line {
                byte(at.range.end.character).max(start)
            } else {
                start
            };
            rows.push(Row {
                depth,
                function: (index == 0).then(|| call.other.clone()),
                state: if index == 0 {
                    State::Closed
                } else {
                    State::Leaf
                },
                place: Reference {
                    path,
                    line,
                    columns: start..end,
                },
                code: code.trim().to_owned(),
            });
        }
    }
    rows
}

/// The text of the room, the bytes of each row that name a function, and the row's line numbers.
fn tree_text(rows: &[Row]) -> (String, Vec<(usize, usize, usize)>, Vec<u32>) {
    let mut text = String::new();
    let mut names = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        let start = text.len();
        text.push_str(&INDENT.repeat(row.depth));
        text.push_str(row.opens());
        if let Some(function) = &row.function {
            let name = title(function);
            names.push((index, text.len() - start, name.len()));
            text.push_str(&name);
            if let Some(file) = row.place.path.file_name() {
                // A call from outside of all functions already has the file as its name.
                if file.to_string_lossy() != name {
                    text.push_str("  \u{b7}  ");
                    text.push_str(&file.to_string_lossy());
                }
            }
            text.push_str("  \u{b7}  ");
        }
        text.push_str(&row.code);
    }
    let numbers = rows.iter().map(|row| row.place.line as u32 + 1).collect();
    (text, names, numbers)
}

impl CallTree {
    /// Takes the rows below `row` away.
    fn close(&mut self, row: usize) {
        let depth = self.rows[row].depth;
        // Its other calls, on the rows right behind it, stay.
        let first = row + 1 + self.more_calls(row);
        let count = self.rows[first..]
            .iter()
            .take_while(|below| below.depth > depth)
            .count();
        self.rows.drain(first..first + count);
        self.rows[row].state = State::Closed;
    }

    fn open(&mut self, row: usize, below: Vec<Row>) {
        self.rows[row].state = if below.is_empty() {
            State::Leaf
        } else {
            State::Open
        };
        let first = row + 1 + self.more_calls(row);
        self.rows.splice(first..first, below);
    }

    fn more_calls(&self, row: usize) -> usize {
        self.rows[row + 1..]
            .iter()
            .take_while(|more| more.function.is_none())
            .count()
    }

    /// The row with the name of the function `row` belongs to.
    fn named(&self, row: usize) -> usize {
        (0..=row)
            .rev()
            .find(|&row| self.rows[row].function.is_some())
            .unwrap_or(0)
    }

    fn parent(&self, row: usize) -> Option<usize> {
        let depth = self.rows[row].depth;
        (0..row)
            .rev()
            .find(|&above| self.rows[above].depth < depth && self.rows[above].function.is_some())
    }
}

impl HexApp {
    /// Asks for the tree of the function or of the type at the caret.
    pub(super) fn rooms_ask_calls(&mut self, lists: Hierarchy) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        match self.tools.lsp.prepare_hierarchy(&mark.path, mark.lsp, lists) {
            Some(id) => self.rooms_state.asked.root = Some((id, mark.path, lists)),
            None if lists.is_of_types() => self.tools_notify_no_server(&mark.path, "The type hierarchy"),
            None => self.tools_notify_no_server(&mark.path, "The call hierarchy"),
        }
    }

    fn rooms_ask_calls_of(
        &mut self,
        from: PathBuf,
        of: HierarchyItem,
        lists: Hierarchy,
        row: Option<usize>,
    ) {
        if let Some(id) = self.tools.lsp.hierarchy(&from, &of, lists) {
            self.rooms_state.asked.calls = Some(Asked {
                id,
                from,
                of,
                lists,
                row,
            });
        }
    }

    /// Takes the answers this module asked for. `false` for all others.
    pub(in crate::app) fn rooms_take_calls(&mut self, done: &LspCompleted) -> bool {
        let asked = &mut self.rooms_state.asked;
        if asked.root.as_ref().is_some_and(|(id, ..)| *id == done.id) {
            let Some((_, from, lists)) = asked.root.take() else {
                return true;
            };
            match &done.answer {
                Answer::Hierarchy(items) => match items.first() {
                    Some(item) => self.rooms_ask_calls_of(from, item.clone(), lists, None),
                    None if lists.is_of_types() => self.set_status("There is no type here.", false),
                    None => self.set_status("There is no function here.", false),
                },
                Answer::Failed(error) => self.set_status(format!("LSP error: {error}"), true),
                _ => {}
            }
            return true;
        }
        if asked.calls.as_ref().is_none_or(|asked| asked.id != done.id) {
            return false;
        }
        let Some(asked) = asked.calls.take() else {
            return true;
        };
        match &done.answer {
            Answer::Calls(calls) => self.rooms_show_calls(asked, calls.clone()),
            Answer::Hierarchy(types) => self.rooms_show_calls(asked, as_calls(types)),
            Answer::Failed(error) => self.set_status(format!("LSP error: {error}"), true),
            _ => {}
        }
        true
    }

    fn rooms_show_calls(&mut self, asked: Asked, calls: Vec<Call>) {
        // The answer to a question from a file that is no longer in front has nowhere to go.
        if self.editor.active_path() != Some(asked.from.as_path()) {
            return;
        }
        let encoding = self.tools.lsp.position_encoding_of(&asked.from);
        let depth = match (asked.row, &self.rooms_state.open) {
            (Some(row), Some(open)) => {
                match open.calls.as_ref().and_then(|tree| tree.rows.get(row)) {
                    Some(row) => row.depth + 1,
                    None => return,
                }
            }
            (Some(_), None) => return,
            (None, _) => 0,
        };
        let count = calls.len();
        let rows = rows_of(calls, asked.lists, depth, encoding, |path| {
            self.rooms_text_of(path)
        });
        let name = title(&asked.of);
        let said = asked.lists.said(count, &name);
        let tree = match asked.row {
            Some(row) => {
                let open = self.rooms_state.open.as_mut();
                let Some(mut tree) = open.and_then(|open| open.calls.take()) else {
                    return;
                };
                tree.open(row, rows);
                tree
            }
            None if rows.is_empty() => {
                self.set_status(said, false);
                return;
            }
            None => CallTree {
                from: asked.from,
                root: asked.of,
                lists: asked.lists,
                rows,
                at: 0,
                drawn: false,
            },
        };
        self.rooms_draw_calls(tree);
        if count == 0 {
            self.set_status(said, false);
        } else {
            self.set_status(
                format!(
                    "{said} \u{b7} Right opens a row \u{b7} Enter goes there \u{b7} Escape closes"
                ),
                false,
            );
        }
    }

    /// Puts the tree into a room, in the place of the one there was.
    fn rooms_draw_calls(&mut self, mut tree: CallTree) {
        let (text, names, numbers) = tree_text(&tree.rows);
        let scrolled = self
            .rooms_with_host(|code| {
                code.room_content_mut::<CodeEditor>()
                    .map(|room| room.scroll_pixels())
            })
            .flatten()
            .filter(|_| tree.drawn);
        let mut room = self.rooms_text(&text);
        room.set_file_path(&tree.from.to_string_lossy());
        room.set_word_wrap(false);
        room.sticky_scroll = false;
        room.line_numbers = true;
        room.set_diff_line_numbers(Some((Vec::new(), numbers)));
        let color = self.theme.colors().accent.with_alpha(0.28);
        let names = names
            .into_iter()
            .map(|(line, column, length)| RangeHighlight {
                line,
                column,
                length,
                color,
            });
        room.set_range_highlights(names.collect());
        let name = title(&tree.root);
        room.set_lenses(vec![CodeLensItem {
            line: 0,
            title: tree.lists.heading(&name),
            above: true,
            command: String::new(),
        }]);
        if let Some(scrolled) = scrolled {
            room.set_scroll_pixels(scrolled);
        }
        room.document_mut()
            .move_to(TextPosition::new(tree.at, 0), false);
        room.reveal_caret();
        let rows = (tree.rows.len() + 1).min(LINES);
        if self.rooms_open(rows as f32 * LINE_HEIGHT + PADDING, room, None)
            && let Some(open) = &mut self.rooms_state.open
        {
            tree.drawn = true;
            open.calls = Some(tree);
        }
    }

    /// Opens and closes rows and goes to the one that was chosen. Once a frame, after the UI has had
    /// the input.
    pub(in crate::app) fn rooms_walk_calls(&mut self, input: &InputState) {
        let shown = |open: &super::OpenRoom| open.calls.is_some();
        if !self.rooms_state.open.as_ref().is_some_and(shown) {
            return;
        }
        let right = input.pressed(Key::Right);
        let left = input.pressed(Key::Left);
        let entered = input.pressed(Key::Enter) || input.pressed(Key::KeypadEnter);
        let clicked = input.button(MouseButton::Left).released;
        let caret = self
            .rooms_with_host(|code| {
                let inside = code.room_has_focus() && (!clicked || code.room_contains(input.mouse));
                code.room_content_mut::<CodeEditor>()
                    .filter(|room| inside && !(clicked && room.document().has_selection()))
                    .map(|room| room.caret_position())
            })
            .flatten();
        let open = self.rooms_state.open.as_mut();
        let (Some(caret), Some(tree)) = (caret, open.and_then(|open| open.calls.as_mut())) else {
            return;
        };
        // Left and Right moved the caret too, which at the end of a row takes it to another.
        let line = if left || right { tree.at } else { caret.line };
        let row = line.min(tree.rows.len() - 1);
        tree.at = row;
        let named = tree.named(row);
        let toggled = clicked && caret.column < tree.rows[row].handle();
        let state = tree.rows[named].state;
        if state == State::Closed && (right || toggled) {
            let of = tree.rows[named].function.clone();
            let (from, lists) = (tree.from.clone(), tree.lists);
            if let Some(of) = of {
                self.rooms_ask_calls_of(from, of, lists, Some(named));
            }
        } else if state == State::Open && (left || toggled) {
            tree.close(named);
            tree.at = named;
            // The row that an answer still to come is about may be another now.
            self.rooms_state.asked.calls = None;
            self.rooms_redraw_calls();
            return;
        } else if left {
            tree.at = tree.parent(row).unwrap_or(row);
        } else if (entered || clicked) && !toggled {
            let place = tree.rows[row].place.clone();
            self.rooms_close();
            self.queue.push(AppAction::OpenFileAt {
                path: place.path,
                line: place.line,
                column: place.columns.start,
            });
            return;
        }
        if left || right {
            let at = TextPosition::new(self.rooms_calls_row(), 0);
            self.rooms_with_host(|code| {
                if let Some(room) = code.room_content_mut::<CodeEditor>() {
                    room.document_mut().move_to(at, false);
                    room.reveal_caret();
                }
            });
        }
    }

    fn rooms_calls_row(&self) -> usize {
        let open = self.rooms_state.open.as_ref();
        open.and_then(|open| open.calls.as_ref())
            .map_or(0, |tree| tree.at)
    }

    fn rooms_redraw_calls(&mut self) {
        let open = self.rooms_state.open.as_mut();
        if let Some(tree) = open.and_then(|open| open.calls.take()) {
            self.rooms_draw_calls(tree);
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_tooling::{LspPosition, LspRange};

    use super::super::tests::pressed;
    use super::*;
    use crate::app::args::LaunchOptions;

    fn call(file: &Path, name: &str, line: u32) -> Call {
        let range = LspRange::new(LspPosition::new(line, 0), LspPosition::new(line, 3));
        let place = Place {
            path: file.to_string_lossy().into_owned(),
            range,
        };
        Call {
            other: HierarchyItem {
                name: name.to_owned(),
                detail: String::new(),
                kind: 12,
                declared: place.clone(),
                raw: Default::default(),
            },
            sites: vec![place],
        }
    }

    #[test]
    fn a_type_stands_at_its_declaration() {
        let file = Path::new("shapes.cpp");
        let types = [call(file, "Shape", 0).other, call(file, "Solid", 2).other];
        let read = |_: &Path| "struct Shape {};\n\n  struct Solid : Shape {};\n".to_owned();
        let rows = rows_of(as_calls(&types), Hierarchy::Supertypes, 0, PositionEncodingKind::Utf16, read);
        let text = "\u{25b8} Shape  \u{b7}  shapes.cpp  \u{b7}  struct Shape {};\n\
                    \u{25b8} Solid  \u{b7}  shapes.cpp  \u{b7}  struct Solid : Shape {};";
        assert_eq!(tree_text(&rows).0, text);
        assert_eq!(Hierarchy::Supertypes.said(2, "Cube"), "2 supertypes of Cube");
        assert_eq!(Hierarchy::Callers.said(0, "Door on ready"), "The game itself calls Door on ready.");
    }

    #[test]
    fn the_callers_open_and_take_the_keys_while_their_editor_is_back_in_the_tab() {
        let dir = std::env::temp_dir().join(format!("hex-calls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temporary folder");
        let file = dir.join("front.txt");
        std::fs::write(&file, "one\ntwo\nsix\n").expect("a file");
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        app.sync_editor_tabs();
        app.mount_active_editor();
        let answer = |row| Asked {
            id: RequestId::next(),
            from: file.clone(),
            of: call(&file, "one", 0).other,
            lists: Hierarchy::Callers,
            row,
        };
        let states = |app: &HexApp| {
            let open = app.rooms_state.open.as_ref();
            let tree = open.and_then(|open| open.calls.as_ref());
            tree.map(|tree| tree.rows.iter().map(|row| row.state).collect::<Vec<_>>())
        };

        app.unmount_active_editor();
        app.rooms_show_calls(answer(None), vec![call(&file, "two", 1)]);
        assert_eq!(states(&app), Some(vec![State::Closed]));
        app.unmount_active_editor();
        app.rooms_show_calls(answer(Some(0)), vec![call(&file, "six", 2)]);
        assert_eq!(states(&app), Some(vec![State::Open, State::Closed]));
        app.unmount_active_editor();
        app.rooms_walk_calls(&pressed(Key::Left));
        assert_eq!(states(&app), Some(vec![State::Closed]));
        let _ = std::fs::remove_dir_all(dir);
    }
}
