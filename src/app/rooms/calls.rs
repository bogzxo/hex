//! Who calls a function and what it calls, and what a type is made from and what is made from it: a tree in the list of a
//! peek. Every row is a function or a type, with the line of the call or of the declaration beside it. A row opens to the
//! same about its own function or type, asked for only then, so a deep tree costs no more than what is looked at.

use std::ops::Range;
use std::path::{Path, PathBuf};

use horizon::ui::editor::{PeekPart, PeekPlace};
use horizon_tooling::lsp_encoding::column_to_byte;
use horizon_tooling::{Answer, Call, HierarchyItem, Place, PositionEncodingKind};

use super::peek::{HINT, Part};
use super::{HexApp, Reference};
use crate::tools::LspCompleted;
use crate::tools::lsp::{Hierarchy, RequestId};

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
}

#[derive(Debug, Clone)]
struct Row {
    depth: usize,
    /// The function or the type at the other end, on the first row of its calls only.
    function: Option<HierarchyItem>,
    state: State,
    place: Reference,
    /// The line of code, without its indentation, and where the name is in it.
    code: String,
    marked: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Closed,
    Open,
    Leaf,
}

impl Hierarchy {
    /// The name of the list, and what one row of it is.
    fn listed(self) -> &'static str {
        match self {
            Self::Callers => "caller",
            Self::Callees => "call",
            Self::Supertypes => "supertype",
            Self::Subtypes => "subtype",
        }
    }

    /// What is said about `count` rows below `name`.
    fn said(self, count: usize, name: &str) -> String {
        match (self, count) {
            (Self::Callers, 0) if name.contains(" on ") || name.starts_with("on ") => {
                format!("{name} is called by the engine.")
            }
            (Self::Callers, 0) => format!("{name} has no callers."),
            (Self::Callers, 1) => format!("1 caller of {name}"),
            (Self::Callers, _) => format!("{count} callers of {name}"),
            (Self::Callees, 0) => format!("{name} calls no functions of this project."),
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
            let indent = code.len() - code.trim_start().len();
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
                marked: start.saturating_sub(indent)..end.saturating_sub(indent),
            });
        }
    }
    rows
}

impl CallTree {
    /// The rows for the list of a peek, and their places.
    fn listed(&self) -> (Part, PeekPart) {
        let of = |row: &Row| {
            let is_open = match row.state {
                State::Closed => Some(false),
                State::Open => Some(true),
                State::Leaf => None,
            };
            let (code, marked) = match &row.function {
                Some(function) => (title(function), 0..0),
                // Another call by the same function stands below it.
                None => (row.code.clone(), row.marked.clone()),
            };
            // What doesn't open stands where the names beside it begin, behind their arrows.
            let depth = row.depth + usize::from(is_open.is_none());
            PeekPlace { code, marked, says: row.place.said(&self.from), depth, opens: is_open }
        };
        let functions = self.rows.iter().filter(|row| row.depth == 0 && row.function.is_some()).count();
        let part = Part::new(self.lists.listed(), self.rows.iter().map(|row| row.place.clone()).collect());
        let mut shown = PeekPart::new(part.title(), self.rows.iter().map(of).collect());
        shown.says = functions.to_string();
        (part, shown)
    }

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

}

impl HexApp {
    /// Asks for the tree of the function or of the type at the caret.
    pub(super) fn rooms_ask_calls(&mut self, lists: Hierarchy) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        match self.tools.lsp.prepare_hierarchy(&mark.path, mark.lsp, lists) {
            Some(id) => self.rooms_state.asked.root = Some((id, mark.path, lists)),
            None if lists.is_of_types() => self.tools_notify_no_server(&mark.path, "Type Hierarchy"),
            None => self.tools_notify_no_server(&mark.path, "Call Hierarchy"),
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
    pub(super) fn rooms_take_calls(&mut self, done: &LspCompleted) -> bool {
        let asked = &mut self.rooms_state.asked;
        if asked.root.as_ref().is_some_and(|(id, ..)| *id == done.id) {
            let Some((_, from, lists)) = asked.root.take() else {
                return true;
            };
            match &done.answer {
                Answer::Hierarchy(items) => match items.first() {
                    Some(item) => self.rooms_ask_calls_of(from, item.clone(), lists, None),
                    None if lists.is_of_types() => self.set_status("No type at the cursor", false),
                    None => self.set_status("No function at the cursor", false),
                },
                Answer::Failed(error) => self.set_status(format!("Language server error: {error}"), true),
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
            Answer::Failed(error) => self.set_status(format!("Language server error: {error}"), true),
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
            },
        };
        let first = asked.row.is_none().then(|| said.clone());
        self.rooms_draw_calls(tree, first);
        if count == 0 {
            self.set_status(said, false);
        } else {
            self.set_status(format!("{said} \u{b7} Right: expand \u{b7} {HINT}"), false);
        }
    }

    /// Puts the tree into the list of the peek there is, or into a new one that says `first` at its top.
    fn rooms_draw_calls(&mut self, tree: CallTree, first: Option<String>) {
        let (part, shown) = tree.listed();
        if first.is_some() {
            self.rooms_open_peek(title(&tree.root), first, (vec![part], vec![shown]), (0, 0));
        } else {
            self.rooms_with_peek(|peek| peek.set_parts(vec![shown]));
            if let Some(open) = &mut self.rooms_state.open {
                open.parts = vec![part];
            }
        }
        if let Some(open) = &mut self.rooms_state.open {
            open.calls = Some(tree);
        }
    }

    /// Opens a row, which asks for what is below it, or takes that away again.
    pub(super) fn rooms_open_calls(&mut self, row: usize, opens: bool) {
        let open = self.rooms_state.open.as_mut();
        let Some(mut tree) = open.and_then(|open| open.calls.take()) else {
            return;
        };
        let of = tree.rows.get(row).and_then(|row| Some((row.function.clone()?, row.state)));
        let asks = match of {
            Some((of, State::Closed)) if opens => Some((tree.from.clone(), of, tree.lists)),
            Some((_, State::Open)) if !opens => {
                tree.close(row);
                // The row that an answer still to come is about may be another now.
                self.rooms_state.asked.calls = None;
                self.rooms_draw_calls(tree, None);
                return;
            }
            _ => None,
        };
        if let Some(open) = &mut self.rooms_state.open {
            open.calls = Some(tree);
        }
        if let Some((from, of, lists)) = asks {
            self.rooms_ask_calls_of(from, of, lists, Some(row));
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_tooling::{LspPosition, LspRange};

    use super::super::tests::press;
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
        assert_eq!(rows.iter().map(|row| &*row.code).collect::<Vec<_>>(), ["struct Shape {};", "struct Solid : Shape {};"]);
        let tree = CallTree { from: "cube.cpp".into(), root: types[0].clone(), lists: Hierarchy::Supertypes, rows };
        let (_, shown) = tree.listed();
        let listed: Vec<_> = shown.places.iter().map(|place| (&*place.code, &*place.says, place.opens)).collect();
        assert_eq!(shown.name, "Supertypes");
        assert_eq!(listed, [("Shape", "shapes.cpp 1", Some(false)), ("Solid", "shapes.cpp 3", Some(false))]);
        assert_eq!(Hierarchy::Supertypes.said(2, "Cube"), "2 supertypes of Cube");
        assert_eq!(Hierarchy::Callers.said(0, "Door on ready"), "Door on ready is called by the engine.");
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
        press(&mut app, horizon_input::Key::Left);
        assert_eq!(states(&app), Some(vec![State::Closed]));
        let _ = std::fs::remove_dir_all(dir);
    }
}
