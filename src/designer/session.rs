//! The state of one layout open in the designer: its code, what the designer reads out of it, what is selected, and
//! the history of changes. The code is the document. What is in it comes from the HIDL server, and so does every
//! change of it: an edit of that text which the server made and checked.

use std::path::{Path, PathBuf};

use horizon_text::{TextDocument, TextEdit};
use horizon_ui::layout_script::is_layout_document;

use super::service::Change;
use super::shape::{LayoutPart, LayoutShape};
use super::values::{self, Literal};

/// How far the designer trusts the layout it has open. An untrusted layout is only ever read: shown as data from its
/// text, its code never run. The host decides, from what it knows of where the file came from (the workspace's trust).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trust {
    #[default]
    Untrusted,
    Trusted,
}

/// What went wrong in the code of a layout, where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    /// 1-based.
    pub line: usize,
    /// 1-based, in characters.
    pub column: usize,
    /// At least 1.
    pub length: usize,
}

/// A line for the status bar about what just happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
}

/// What became of code that changed under the designer (typed in the editor, changed on disk).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// It is what the designer already had.
    Unchanged,
    /// It is the code now. The components stay as they were until the server said what is in it.
    Adopted,
}

/// A row of the hierarchy: one component, how deep it is and whether anything is inside of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub name: String,
    pub kind: String,
    pub depth: usize,
    pub has_children: bool,
}

#[derive(Clone, Debug)]
struct Step {
    text: String,
    shape: LayoutShape,
    selection: Vec<String>,
    label: String,
}

const MAX_HISTORY: usize = 256;

/// One layout open in the designer.
#[derive(Debug)]
pub struct DesignerSession {
    path: Option<PathBuf>,
    text: String,
    shape: LayoutShape,
    saved: String,
    trust: Trust,
    selection: Vec<String>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    problems: Vec<Problem>,
    notice: Option<Notice>,
    revision: u64,
    code_revision: u64,
    doc_version: Option<u64>,
    /// The last step is a run of typing in the code view, which the next one joins.
    code_run: bool,
    /// The gesture the last step came from, such as a run of an arrow key.
    gesture: Option<u64>,
    /// Whether the server has said what is in a layout of this file.
    read: bool,
    /// Whether something is selected that only the next tree has.
    keep_selection: bool,
    /// The screen somebody chose to look at the layout on.
    screen: Option<(f32, f32)>,
}

impl DesignerSession {
    /// Opens a layout from its code. Nothing is run and nothing is written anywhere.
    pub fn open(text: impl Into<String>, path: Option<PathBuf>, trust: Trust) -> Self {
        let text = normalise_lines(&text.into());
        Self {
            path,
            saved: text.clone(),
            text,
            shape: LayoutShape::default(),
            trust,
            selection: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            problems: Vec::new(),
            notice: None,
            revision: 0,
            code_revision: 0,
            doc_version: None,
            code_run: false,
            gesture: None,
            read: false,
            keep_selection: false,
            screen: None,
        }
    }

    /* What is open */

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
    }

    /// The name of the layout for a tab: the file's name.
    pub fn title(&self) -> String {
        self.path.as_deref().and_then(Path::file_name).map_or_else(
            || "layout".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The layout as the server last read it.
    pub fn shape(&self) -> &LayoutShape {
        &self.shape
    }

    /// The gesture that the last step came from, such as a drag of a slider. The changes of one gesture are one step.
    pub fn gesture(&self) -> Option<u64> {
        self.gesture
    }

    /// Counts every change of the code or of the selection, for a view to know to draw again.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Counts the changes of the code only.
    pub fn code_revision(&self) -> u64 {
        self.code_revision
    }

    pub const fn trust(&self) -> Trust {
        self.trust
    }

    pub fn set_trust(&mut self, trust: Trust) {
        if self.trust != trust {
            self.trust = trust;
            self.revision += 1;
        }
    }

    /// Whether the file says it is a layout.
    pub fn is_layout(&self) -> bool {
        self.read || is_layout_document(&self.text)
    }

    /// Whether the code has changes that are not saved.
    pub fn is_modified(&self) -> bool {
        self.text != self.saved
    }

    /// Notes that the code was saved as it is.
    pub fn mark_saved(&mut self) {
        self.saved = self.text.clone();
        self.revision += 1;
    }

    /// Notes that the file was saved with `text` in it, when that is the code the designer has: the editor's tab is
    /// clean and its text is this. Says whether it was.
    pub fn mark_saved_as(&mut self, text: &str) -> bool {
        if normalise_lines(text) == self.text {
            if self.saved != self.text {
                self.mark_saved();
            }
            true
        } else {
            false
        }
    }

    /// The code as it was last saved (or opened).
    pub fn saved_text(&self) -> &str {
        &self.saved
    }

    /// Whether the server has said what is in the layout.
    pub fn is_read(&self) -> bool {
        self.read
    }

    /// Takes the server's tree as the layout. `has_errors` is the server's word for whether the code parses.
    pub fn adopt_shape(&mut self, shape: LayoutShape, has_errors: bool) {
        // Code with a mistake in it may read as nothing. What was there is shown until it is mended.
        let shape = if has_errors && shape.parts.is_empty() {
            self.shape.clone()
        } else {
            shape
        };
        let changed = !self.read || self.shape != shape;
        self.read = true;
        let problems_were = self.problems.len();
        self.problems = if has_errors {
            vec![Problem {
                message: "The HIDL language server reports errors in this layout".to_owned(),
                line: 1,
                column: 1,
                length: 1,
            }]
        } else {
            Vec::new()
        };
        if changed {
            self.shape = shape;
        }
        self.keep_selection = false;
        self.prune_selection();
        if changed || problems_were != self.problems.len() {
            self.revision += 1;
        }
    }

    /// Takes a text the server's edit made, as one step of the history, or as more of the last one when that was the
    /// same `gesture`. The server checked that it parses.
    pub fn adopt_edit(
        &mut self,
        text: &str,
        label: &str,
        select: Option<Vec<String>>,
        gesture: Option<u64>,
    ) {
        let text = normalise_lines(text);
        if text == self.text {
            return;
        }
        if gesture.is_none() || gesture != self.gesture || self.undo.is_empty() {
            let step = self.snapshot(label);
            self.remember(step);
        } else {
            self.redo.clear();
        }
        self.gesture = gesture;
        self.code_run = false;
        self.text = text;
        self.code_revision += 1;
        // What is new isn't in the shape before the server read the text again.
        if let Some(select) = select {
            self.selection = select;
            self.keep_selection = true;
        }
        self.revision += 1;
        self.say(label.to_owned(), false);
    }

    /// Puts the values that a change wrote into the shape, which is right before the server has read the text again.
    pub fn expect(&mut self, change: &Change) {
        if let Change::Clear { owner, key } = change {
            if let Some(part) = self.shape.parts.iter_mut().find(|part| part.name == *owner) {
                part.properties.retain(|(name, _)| name != key);
            }
            return;
        }
        for (owner, key, value) in change.values() {
            let Some(part) = self.shape.parts.iter_mut().find(|part| part.name == owner) else {
                continue;
            };
            let written = value.source();
            match part.properties.iter_mut().find(|(name, _)| name == key) {
                Some((_, value)) => *value = written,
                None => part.properties.push((key.to_owned(), written)),
            }
        }
    }

    /* What is wrong */

    pub fn is_broken(&self) -> bool {
        !self.problems.is_empty()
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// What just happened, once.
    pub fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take()
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    fn say(&mut self, text: impl Into<String>, is_error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            is_error,
        });
    }

    /* The selection */

    pub fn selection(&self) -> &[String] {
        &self.selection
    }

    /// The one that is selected, or the last of several.
    pub fn primary(&self) -> Option<&LayoutPart> {
        self.selection.last().and_then(|name| self.shape.find(name))
    }

    pub fn is_selected(&self, name: &str) -> bool {
        self.selection.iter().any(|selected| selected == name)
    }

    pub fn select(&mut self, name: Option<&str>) {
        let next: Vec<String> = name
            .filter(|name| self.shape.find(name).is_some())
            .map(|name| vec![name.to_owned()])
            .unwrap_or_default();
        if next != self.selection {
            self.selection = next;
            self.revision += 1;
        }
    }

    /// Selects all of these that are there, the last one first of all.
    pub fn select_these(&mut self, names: Vec<String>) {
        let names: Vec<_> = names.into_iter().filter(|name| self.shape.find(name).is_some()).collect();
        if names != self.selection {
            self.selection = names;
            self.revision += 1;
        }
    }

    /// Adds a component to the selection, or takes it out if it was in.
    pub fn toggle_selected(&mut self, name: &str) {
        if self.shape.find(name).is_none() {
            return;
        }
        match self.selection.iter().position(|selected| selected == name) {
            Some(at) => {
                self.selection.remove(at);
            }
            None => self.selection.push(name.to_owned()),
        }
        self.revision += 1;
    }

    pub fn clear_selection(&mut self) {
        if !self.selection.is_empty() {
            self.selection.clear();
            self.revision += 1;
        }
    }

    /// The component the selection moves to from the one now selected: the next or the one before in the order the
    /// hierarchy shows them.
    pub fn select_step(&mut self, forward: bool) {
        let rows = self.tree();
        if rows.is_empty() {
            return;
        }
        let at = self
            .selection
            .last()
            .and_then(|name| rows.iter().position(|row| &row.name == name));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => rows.len() - 1,
            (Some(at), true) => (at + 1).min(rows.len() - 1),
            (Some(at), false) => at.saturating_sub(1),
        };
        let name = rows[next].name.clone();
        self.select(Some(&name));
    }

    fn prune_selection(&mut self) {
        if !self.keep_selection {
            let shape = &self.shape;
            self.selection.retain(|name| shape.find(name).is_some());
        }
    }

    /* The hierarchy */

    /// Every component as a row of the hierarchy, each under what it is inside of, in the order they are declared.
    pub fn tree(&self) -> Vec<TreeRow> {
        let mut rows = Vec::with_capacity(self.shape.parts.len());
        let mut seen = vec![false; self.shape.parts.len()];
        self.walk(None, 0, &mut rows, &mut seen);
        // What hangs off a parent that is not there is shown at the top rather than lost
        for (at, part) in self.shape.parts.iter().enumerate() {
            if !seen[at] {
                seen[at] = true;
                rows.push(TreeRow {
                    name: part.name.clone(),
                    kind: part.kind.clone(),
                    depth: 0,
                    has_children: self
                        .shape
                        .children_of(Some(part.name.as_str()))
                        .next()
                        .is_some(),
                });
                self.walk(Some(part.name.as_str()), 1, &mut rows, &mut seen);
            }
        }
        rows
    }

    fn walk(&self, parent: Option<&str>, depth: usize, rows: &mut Vec<TreeRow>, seen: &mut [bool]) {
        if depth > 64 {
            return;
        }
        for part in self.shape.children_of(parent) {
            let Some(at) = self.shape.index_of(&part.name) else {
                continue;
            };
            if seen[at] {
                continue;
            }
            seen[at] = true;
            rows.push(TreeRow {
                name: part.name.clone(),
                kind: part.kind.clone(),
                depth,
                has_children: self
                    .shape
                    .children_of(Some(part.name.as_str()))
                    .next()
                    .is_some(),
            });
            self.walk(Some(part.name.as_str()), depth + 1, rows, seen);
        }
    }

    /// The screen the layout is looked at on, if somebody chose one. A layout doesn't say which it was made for.
    pub fn screen(&self) -> Option<(f32, f32)> {
        self.screen
    }

    pub fn set_screen(&mut self, screen: Option<(f32, f32)>) {
        if self.screen != screen {
            self.screen = screen;
            self.revision += 1;
        }
    }

    /// A property of a component as the literal it is written as.
    pub fn literal(&self, name: &str, key: &str) -> Option<Literal> {
        self.shape
            .find(name)
            .and_then(|part| part.value(key))
            .map(values::parse_literal)
    }

    /* Changes */

    /// Whether there is a change to take back or to do again.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// What the next undo takes back.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|step| step.label.as_str())
    }

    fn snapshot(&self, label: &str) -> Step {
        Step {
            text: self.text.clone(),
            shape: self.shape.clone(),
            selection: self.selection.clone(),
            label: label.to_owned(),
        }
    }

    fn remember(&mut self, step: Step) {
        self.undo.push(step);
        if self.undo.len() > MAX_HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        let now = self.snapshot(&step.label);
        self.redo.push(now);
        self.restore(step.clone());
        self.say(format!("Undid {}", step.label), false);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        let now = self.snapshot(&step.label);
        self.undo.push(now);
        self.restore(step.clone());
        self.say(format!("Redid {}", step.label), false);
        true
    }

    fn restore(&mut self, step: Step) {
        self.text = step.text;
        self.code_revision += 1;
        self.shape = step.shape;
        self.selection = step.selection;
        self.prune_selection();
        self.code_run = false;
        self.gesture = None;
        self.revision += 1;
    }

    /* The code changed under the designer */

    /// Takes code that changed somewhere else (typed in the editor, changed on disk). The server's tree is asked for
    /// again; until it comes the last one stands.
    pub fn sync_text(&mut self, text: &str) -> SyncOutcome {
        let text = normalise_lines(text);
        if text == self.text {
            return SyncOutcome::Unchanged;
        }

        if !self.code_run {
            let step = self.snapshot("edit code");
            self.remember(step);
        } else {
            self.redo.clear();
        }
        self.code_run = true;
        self.gesture = None;
        self.text = text;
        self.code_revision += 1;
        self.revision += 1;
        SyncOutcome::Adopted
    }

    /// Takes the file as it is on disk after it changed there.
    pub fn reload(&mut self, text: &str) -> SyncOutcome {
        let outcome = self.sync_text(text);
        self.saved = normalise_lines(text);
        self.revision += 1;
        if outcome == SyncOutcome::Adopted {
            self.say("Reloaded from disk", false);
        }
        outcome
    }

    /* The editor's document */

    /// Takes the editor's text if it changed since this last looked or wrote.
    pub fn pull_from(&mut self, document: &TextDocument) -> SyncOutcome {
        let version = document.version();
        if self.doc_version == Some(version) {
            return SyncOutcome::Unchanged;
        }
        self.doc_version = Some(version);
        let text = document.text();
        self.sync_text(&text)
    }

    /// Writes the code into the editor's document as one change, the smallest one that gets there, so the editor's own
    /// undo takes the designer's change back in one step and the caret and folds elsewhere in the file stay put.
    /// Says whether the document changed.
    pub fn push_to(&mut self, document: &mut TextDocument) -> bool {
        let changed = write_into(document, &self.text, false);
        self.doc_version = Some(document.version());
        changed
    }
}

/// Writes `text` into a document as one change, the smallest one that gets there. It is one step of the document's undo, or
/// more of the last one with `goes_on`. Says whether the document changed. For a host that cannot lend the session and the
/// document at once.
pub fn write_into(document: &mut TextDocument, text: &str, goes_on: bool) -> bool {
    if document.text_equals(text) {
        return false;
    }
    let old = document.text();
    let (start, old_end, replacement) = smallest_edit(&old, text);
    let edit = TextEdit {
        start: document.position_of(start),
        end: document.position_of(old_end),
        text: replacement.to_owned(),
    };
    if goes_on {
        document.continue_undo_group();
    } else {
        document.begin_undo_group();
    }
    document.apply_text_edit(&edit);
    document.end_undo_group();
    if !document.text_equals(text) {
        document.replace(text);
    }
    true
}

/// The smallest change from `old` to `new`: where it starts and ends in `old` and what goes there.
fn smallest_edit<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while prefix > 0 && !(old.is_char_boundary(prefix) && new.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let room = a.len().min(b.len()) - prefix;
    let mut suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(room)
        .take_while(|(x, y)| x == y)
        .count();
    while suffix > 0
        && !(old.is_char_boundary(a.len() - suffix) && new.is_char_boundary(b.len() - suffix))
    {
        suffix -= 1;
    }

    (prefix, a.len() - suffix, &new[prefix..b.len() - suffix])
}

fn normalise_lines(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_on_is_one_step_of_the_document() {
        let mut document = TextDocument::from_text("size: 1");
        for (text, goes_on) in [("size: 2", false), ("size: 30", true), ("size: 4", true)] {
            assert!(write_into(&mut document, text, goes_on));
            assert_eq!(document.text(), text);
        }
        document.undo();
        assert_eq!(document.text(), "size: 1");
        // What comes after an undo belongs to nothing.
        write_into(&mut document, "size: 5", true);
        document.undo();
        assert_eq!(document.text(), "size: 1");
        write_into(&mut document, "size: 6", false);
        write_into(&mut document, "size: 7", false);
        document.undo();
        assert_eq!(document.text(), "size: 6");
    }
}
