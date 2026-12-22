//! The state of one layout open in the designer: its code, what the designer reads out of it, what is selected, and
//! the history of changes. The code is the document. Every change made in the designer is an edit of that text by place
//! ([`rewrite`](super::rewrite)) that is checked before it is kept: the code that comes out has to parse and has to
//! build the layout that was asked for, or the change is turned down and the code is left as it was.
//!
//! Nothing here runs a layout. The designer reads components and values as text, so opening a layout that came from
//! somewhere else is safe; running one (a live preview with its handlers) is a separate step the host takes only for
//! a [`Trust::Trusted`] layout.

use std::path::{Path, PathBuf};

use horizon_text::{TextDocument, TextEdit};

use super::catalog;
use super::rewrite::rewrite;
use super::service::ModelSource;
use super::shape::{self, LayoutPart, LayoutShape, PARENT};
use super::source;
use super::values::{self, Field, Literal};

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

/// What the designer found to say about a component without running anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignIssue {
    pub component: String,
    pub message: String,
}

/// What became of code that changed under the designer (typed in the editor, changed on disk).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// It is what the designer already had.
    Unchanged,
    /// The designer read it. `dropped` are the selected components it no longer has.
    Adopted { dropped: Vec<String> },
    /// It does not parse. The designer keeps the last layout it could read and refuses changes until the code is fixed.
    Broken { problems: usize },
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
    /// The code as it was opened and what it was then, so a value put back is written the way it was.
    opened: (String, LayoutShape),
    saved: String,
    trust: Trust,
    selection: Vec<String>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    problems: Vec<Problem>,
    notice: Option<Notice>,
    revision: u64,
    doc_version: Option<u64>,
    /// The last step is a run of typing in the code view, which the next one joins.
    code_run: bool,
    /// The step of the last coalesced property change: gesture, component, property.
    gesture: Option<(u64, String, String)>,
    /// Where the components come from: the designer's own reading of the code, or the HIDL server's tree.
    source: ModelSource,
}

impl DesignerSession {
    /// Opens a layout from its code. Nothing is run and nothing is written anywhere.
    pub fn open(text: impl Into<String>, path: Option<PathBuf>, trust: Trust) -> Self {
        let text = normalise_lines(&text.into());
        let problems = problems_of(&text);
        // Whatever of a broken file reads is still shown, the rest waits for the code to be fixed
        let shape = LayoutShape::from_text(&text);
        Self {
            path,
            opened: (text.clone(), shape.clone()),
            saved: text.clone(),
            text,
            shape,
            trust,
            selection: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            problems,
            notice: None,
            revision: 0,
            doc_version: None,
            code_run: false,
            gesture: None,
            source: ModelSource::Local,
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

    /// The layout as the designer last read it. While the code is broken, the last good reading.
    pub fn shape(&self) -> &LayoutShape {
        &self.shape
    }

    /// Counts every change of the code or of the selection, for a view to know to draw again.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn trust(&self) -> Trust {
        self.trust
    }

    pub fn set_trust(&mut self, trust: Trust) {
        if self.trust != trust {
            self.trust = trust;
            self.revision += 1;
        }
    }

    /// Whether the file says it is a layout (legacy `#define layout` or HIDL v1 `layout;`,
    /// `expects { ... }`, or `screen` block).
    pub fn is_layout(&self) -> bool {
        self.is_service_model()
            || horizon_hidl::is_layout(&self.text)
            || is_hidl_v2_layout(&self.text)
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

    /// Where the components come from.
    pub fn source(&self) -> ModelSource {
        self.source
    }

    /// Whether the components are the HIDL server's tree and the server is the only way to change them.
    pub fn is_service_model(&self) -> bool {
        self.source == ModelSource::Service
    }

    /// Takes the server's tree as the layout, for code the designer can't read itself. `has_errors` is the server's
    /// word for whether the code parses (the designer's own parser reads another dialect of the language).
    pub fn adopt_service_shape(&mut self, shape: LayoutShape, has_errors: bool) {
        let changed = self.source != ModelSource::Service || self.shape != shape;
        self.source = ModelSource::Service;
        let problems_were = self.problems.len();
        self.problems = if has_errors {
            vec![Problem {
                message: "The HIDL server reports errors in this layout.".to_owned(),
                line: 1,
                column: 1,
                length: 1,
            }]
        } else {
            Vec::new()
        };
        if changed {
            self.shape = shape;
            self.prune_selection();
            self.revision += 1;
        } else if problems_were != self.problems.len() {
            self.revision += 1;
        }
    }

    /// Takes a text the server's edit made, as one step of the history. The server wrote it and checked that it
    /// parses; for code the designer reads itself it is read and checked here too.
    pub fn adopt_edit(
        &mut self,
        text: &str,
        label: &str,
        select: Option<Vec<String>>,
    ) -> Result<(), String> {
        let text = normalise_lines(text);
        if text == self.text {
            return Ok(());
        }
        if self.source == ModelSource::Local && horizon_hidl::check_syntax(&text).is_err() {
            return self.refuse("The server's edit doesn't parse here. Nothing was changed.");
        }
        let step = self.snapshot(label);
        self.remember(step);
        self.code_run = false;
        self.gesture = None;
        self.text = text;
        if self.source == ModelSource::Local {
            self.shape = LayoutShape::from_text(&self.text);
            self.problems = problems_of(&self.text);
        }
        if let Some(select) = select {
            self.selection = select;
        }
        self.prune_selection();
        self.revision += 1;
        self.say(label.to_owned(), false);
        Ok(())
    }

    /* What is wrong */

    pub fn is_broken(&self) -> bool {
        !self.problems.is_empty()
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// What the designer has to say about components it read, without running anything: a kind the language does not
    /// make, a property the kind does not take, a parent that is not a component.
    pub fn issues(&self) -> Vec<DesignIssue> {
        let mut issues = Vec::new();
        // The kinds and properties the designer knows are the engine's; a layout in the server's language has its own
        if self.is_service_model() {
            return issues;
        }
        for part in &self.shape.parts {
            if !catalog::is_known_kind(&part.kind) {
                issues.push(DesignIssue {
                    component: part.name.clone(),
                    message: format!(
                        "{} is not a kind of component the layout language makes",
                        part.kind
                    ),
                });
                continue;
            }
            for (key, _) in &part.properties {
                if !catalog::accepts(&part.kind, key) {
                    issues.push(DesignIssue {
                        component: part.name.clone(),
                        message: format!("{} doesn't take {key}", part.kind),
                    });
                }
            }
            if let Some(parent) = part.parent() {
                if self.shape.find(parent).is_none() {
                    issues.push(DesignIssue {
                        component: part.name.clone(),
                        message: format!("{parent} is not a component of this layout"),
                    });
                }
            }
        }
        issues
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

    fn refuse<T>(&mut self, why: impl Into<String>) -> Result<T, String> {
        let why = why.into();
        self.say(why.clone(), true);
        Err(why)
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

    fn prune_selection(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        let shape = &self.shape;
        self.selection.retain(|name| {
            let keep = shape.find(name).is_some();
            if !keep {
                dropped.push(name.clone());
            }
            keep
        });
        dropped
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

    /// The screen the layout was made for, `compositor.design({ size: vec(w, h) })`, if it says.
    pub fn design_size(&self) -> Option<(f32, f32)> {
        let statements = source::statements(&self.text);
        let design = statements
            .iter()
            .find(|statement| statement.call.as_deref() == Some("design"))?;
        let entry = design.entries.iter().find(|entry| entry.key == "size")?;
        values::parse_literal(entry.value.of(&self.text)).as_pair()
    }

    /// How the layout fits another screen, `"contain"` unless it says.
    pub fn design_fit(&self) -> String {
        let statements = source::statements(&self.text);
        statements
            .iter()
            .find(|statement| statement.call.as_deref() == Some("design"))
            .and_then(|design| design.entries.iter().find(|entry| entry.key == "fit"))
            .and_then(|entry| {
                values::parse_literal(entry.value.of(&self.text))
                    .as_text()
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "contain".to_owned())
    }

    /// Where a component is declared in the code, 0-based line and column in characters, to show it there.
    pub fn declaration_position(&self, name: &str) -> Option<(usize, usize)> {
        let statements = source::statements(&self.text);
        let statement = statements
            .iter()
            .find(|statement| statement.declares.as_deref() == Some(name))?;
        let before = self.text.get(..statement.start)?;
        let line = before.matches('\n').count();
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |last| last.chars().count());
        Some((line, column))
    }

    /// The component whose declaration a byte offset of the code is in: the innermost, when the code nests them.
    pub fn part_at_offset(&self, offset: usize) -> Option<String> {
        source::statements(&self.text)
            .iter()
            .filter(|statement| statement.start <= offset && offset <= statement.end)
            .filter_map(|statement| {
                statement
                    .declares
                    .as_deref()
                    .map(|name| (statement.end - statement.start, name))
            })
            .filter(|(_, name)| self.shape.find(name).is_some())
            .min_by_key(|(width, _)| *width)
            .map(|(_, name)| name.to_owned())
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
        self.shape = step.shape;
        self.selection = step.selection;
        if self.source == ModelSource::Local {
            self.problems = problems_of(&self.text);
        }
        self.prune_selection();
        self.code_run = false;
        self.gesture = None;
        self.revision += 1;
    }

    /// Changes the layout from `self.shape` to `after`, as edits of the code. Turned down with the reason, and nothing
    /// changed, when the code can not take it or what comes out does not build the layout that was asked for.
    fn commit(
        &mut self,
        after: LayoutShape,
        renames: &[(String, String)],
        label: String,
        select: Option<Vec<String>>,
        coalesce: Option<(u64, String, String)>,
    ) -> Result<(), String> {
        if self.is_service_model() {
            return self.refuse("This layout is changed through the HIDL server, and it can't take that change now.");
        }
        if self.is_broken() {
            return self.refuse(
                "The code has errors. Fix them in the code first, then the designer can change it.",
            );
        }

        let original = Some((self.opened.0.as_str(), &self.opened.1));
        let edited = match rewrite(&self.text, &self.shape, &after, renames, original) {
            Ok(edited) => edited,
            Err(why) => return self.refuse(format!("The designer can't make that change: {why}")),
        };
        if edited == self.text {
            return Ok(());
        }

        let derived = LayoutShape::from_text(&edited);
        if !derived.same_layout(&after) {
            return self.refuse("The designer can't make that change: the code that came out of it didn't build the same layout.");
        }
        if horizon_hidl::check_syntax(&edited).is_err() {
            return self.refuse(
                "The designer can't make that change: the code that came out of it doesn't parse.",
            );
        }

        let joins = match (&coalesce, &self.gesture) {
            (Some(now), Some(last)) => now == last && !self.undo.is_empty(),
            _ => false,
        };
        if !joins {
            let step = self.snapshot(&label);
            self.remember(step);
        } else {
            self.redo.clear();
        }
        self.gesture = coalesce;
        self.code_run = false;

        self.text = edited;
        self.shape = derived;
        if let Some(select) = select {
            self.selection = select;
        }
        for (from, to) in renames {
            for name in &mut self.selection {
                if name == from {
                    name.clone_from(to);
                }
            }
        }
        self.prune_selection();
        self.revision += 1;
        self.say(label, false);
        Ok(())
    }

    /// Sets a property of a component to a value written as code. A run of changes of the same property in one
    /// `gesture` (a drag, typing in one field) is one step of the history.
    pub fn set_property(
        &mut self,
        name: &str,
        key: &str,
        value: &str,
        gesture: Option<u64>,
    ) -> Result<(), String> {
        let Some(part) = self.shape.find(name) else {
            return self.refuse(format!("There is no component called {name}."));
        };
        if key == PARENT {
            return self.refuse("Move the component to change what it is inside of.");
        }
        if !catalog::accepts(&part.kind, key) {
            let kind = part.kind.clone();
            return self.refuse(format!("{kind} doesn't take {key}."));
        }
        if part
            .value(key)
            .is_some_and(|written| shape::squash(written) == shape::squash(value))
        {
            return Ok(());
        }

        let mut after = self.shape.clone();
        if let Some(at) = after.index_of(name) {
            after.parts[at] = after.parts[at].clone().with_value(key, value);
        }
        let coalesce = gesture.map(|gesture| (gesture, name.to_owned(), key.to_owned()));
        self.commit(after, &[], format!("{key} of {name}"), None, coalesce)
    }

    /// Sets several properties of a component as one step of the history (the size and the place of a component a
    /// handle dragged).
    pub fn set_properties(
        &mut self,
        name: &str,
        values: &[(String, String)],
        label: &str,
    ) -> Result<(), String> {
        let Some(part) = self.shape.find(name) else {
            return self.refuse(format!("There is no component called {name}."));
        };
        let mut after = self.shape.clone();
        let mut changed = false;
        for (key, value) in values {
            if key == PARENT {
                return self.refuse("Move the component to change what it is inside of.");
            }
            if !catalog::accepts(&part.kind, key) {
                let kind = part.kind.clone();
                return self.refuse(format!("{kind} doesn't take {key}."));
            }
            if part
                .value(key)
                .is_some_and(|written| shape::squash(written) == shape::squash(value))
            {
                continue;
            }
            if let Some(at) = after.index_of(name) {
                after.parts[at] = after.parts[at].clone().with_value(key, value);
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        self.commit(after, &[], label.to_owned(), None, None)
    }

    /// Sets properties of several components as one step of the history (aligning a selection).
    pub fn set_properties_of(
        &mut self,
        edits: &[(String, Vec<(String, String)>)],
        label: &str,
    ) -> Result<(), String> {
        let mut after = self.shape.clone();
        let mut changed = false;
        for (name, values) in edits {
            let Some(part) = self.shape.find(name) else {
                return self.refuse(format!("There is no component called {name}."));
            };
            for (key, value) in values {
                if key == PARENT {
                    return self.refuse("Move the component to change what it is inside of.");
                }
                if !catalog::accepts(&part.kind, key) {
                    let kind = part.kind.clone();
                    return self.refuse(format!("{kind} doesn't take {key}."));
                }
                if part
                    .value(key)
                    .is_some_and(|written| shape::squash(written) == shape::squash(value))
                {
                    continue;
                }
                if let Some(at) = after.index_of(name) {
                    after.parts[at] = after.parts[at].clone().with_value(key, value);
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(());
        }
        self.commit(after, &[], label.to_owned(), None, None)
    }

    /// Sets a property from what somebody typed into its field.
    pub fn set_from_field(
        &mut self,
        name: &str,
        key: &str,
        field: Field,
        typed: &str,
        gesture: Option<u64>,
    ) -> Result<(), String> {
        match values::from_field(field, typed) {
            Ok(written) => self.set_property(name, key, &written, gesture),
            Err(why) => self.refuse(why),
        }
    }

    /// Takes a property out of a component, back to how it starts out.
    pub fn clear_property(&mut self, name: &str, key: &str) -> Result<(), String> {
        let Some(part) = self.shape.find(name) else {
            return self.refuse(format!("There is no component called {name}."));
        };
        if part.value(key).is_none() {
            return Ok(());
        }
        let mut after = self.shape.clone();
        if let Some(at) = after.index_of(name) {
            after.parts[at] = after.parts[at].clone().without_value(key);
        }
        self.commit(after, &[], format!("clear {key} of {name}"), None, None)
    }

    /// Gives a component another name, in its declaration and everywhere the code uses it.
    pub fn rename(&mut self, name: &str, to: &str) -> Result<(), String> {
        let to = to.trim();
        if self.shape.find(name).is_none() {
            return self.refuse(format!("There is no component called {name}."));
        }
        if to == name {
            return Ok(());
        }
        if !shape::is_valid_name(to) {
            return self.refuse(format!("{to} can't be the name of a component."));
        }
        if self.shape.find(to).is_some() || !source::uses(&self.text, to).is_empty() {
            return self.refuse(format!("The code has a {to} in it already."));
        }

        let after = self.shape.renamed(name, to);
        self.commit(
            after,
            &[(name.to_owned(), to.to_owned())],
            format!("rename {name} to {to}"),
            None,
            None,
        )
    }

    /// Adds a component of a kind inside of another (or on the screen) at a place among what is there (the end when
    /// `index` is `None`), and selects it. Gives the name it got.
    pub fn add_component(
        &mut self,
        kind: &str,
        parent: Option<&str>,
        index: Option<usize>,
    ) -> Result<String, String> {
        if !catalog::is_known_kind(kind) {
            return self.refuse(format!(
                "{kind} is not a kind of component the layout language makes."
            ));
        }
        if let Some(parent) = parent {
            let Some(held) = self.shape.find(parent) else {
                return self.refuse(format!("There is no component called {parent}."));
            };
            if !catalog::is_container(&held.kind) {
                let kind = held.kind.clone();
                return self.refuse(format!("A {kind} can't hold other components."));
            }
        }

        let name = self.shape.unique_name(&self.text, kind);
        let mut properties = catalog::starting_properties(kind);
        if let Some(parent) = parent {
            properties.insert(0, (PARENT.to_owned(), parent.to_owned()));
        }

        let mut after = self.shape.clone();
        let at = place_among(&after, parent, index);
        after
            .parts
            .insert(at, LayoutPart::new(&name, kind, properties));
        self.commit(
            after,
            &[],
            format!("add {name}"),
            Some(vec![name.clone()]),
            None,
        )?;
        Ok(name)
    }

    /// Takes a component out of the layout with everything inside of it.
    pub fn delete_component(&mut self, name: &str) -> Result<(), String> {
        if self.shape.find(name).is_none() {
            return self.refuse(format!("There is no component called {name}."));
        }
        let gone = self.shape.subtree(name);
        let mut after = self.shape.clone();
        after.parts.retain(|part| !gone.contains(&part.name));
        let selection: Vec<String> = self
            .selection
            .iter()
            .filter(|selected| !gone.contains(selected))
            .cloned()
            .collect();
        self.commit(after, &[], format!("delete {name}"), Some(selection), None)
    }

    /// Takes every selected component out.
    pub fn delete_selected(&mut self) -> Result<(), String> {
        let names = self.selection.clone();
        if names.is_empty() {
            return Ok(());
        }
        let mut gone: Vec<String> = Vec::new();
        for name in &names {
            gone.extend(self.shape.subtree(name));
        }
        let mut after = self.shape.clone();
        after.parts.retain(|part| !gone.contains(&part.name));
        let label = if names.len() == 1 {
            format!("delete {}", names[0])
        } else {
            format!("delete {} components", names.len())
        };
        self.commit(after, &[], label, Some(Vec::new()), None)
    }

    /// Moves a component, with what is inside of it, into another one (or onto the screen) at a place among what is
    /// there. Moving it within what it is inside of changes its order.
    pub fn move_component(
        &mut self,
        name: &str,
        parent: Option<&str>,
        index: usize,
    ) -> Result<(), String> {
        let Some(moving) = self.shape.find(name) else {
            return self.refuse(format!("There is no component called {name}."));
        };
        let _ = moving;
        if let Some(parent) = parent {
            let Some(held) = self.shape.find(parent) else {
                return self.refuse(format!("There is no component called {parent}."));
            };
            if self.shape.is_inside(parent, name) {
                return self.refuse(format!("{name} can't go inside of itself."));
            }
            if !catalog::is_container(&held.kind) {
                let kind = held.kind.clone();
                return self.refuse(format!("A {kind} can't hold other components."));
            }
        }

        let inside = self.shape.subtree(name);
        let mut after = self.shape.clone();
        let mut moved: Vec<LayoutPart> = Vec::new();
        for part in &after.parts {
            if inside.contains(&part.name) {
                moved.push(part.clone());
            }
        }
        after.parts.retain(|part| !inside.contains(&part.name));
        if let Some(root) = moved.first_mut() {
            *root = match parent {
                Some(parent) => root.clone().with_value(PARENT, parent),
                None => root.clone().without_value(PARENT),
            };
        }

        let at = place_among(&after, parent, Some(index));
        let _ = after.parts.splice(at..at, moved);
        self.commit(after, &[], format!("move {name}"), None, None)
    }

    /// Copies a component with what is inside of it, next to the original. Handlers (`on_*`) are not copied. Gives the
    /// name the copy got and selects it.
    pub fn duplicate_component(&mut self, name: &str) -> Result<String, String> {
        if self.shape.find(name).is_none() {
            return self.refuse(format!("There is no component called {name}."));
        }
        let inside = self.shape.subtree(name);

        let mut after = self.shape.clone();
        let mut names: Vec<(String, String)> = Vec::new();
        let mut copies: Vec<LayoutPart> = Vec::new();
        for original in inside.iter().filter_map(|inner| self.shape.find(inner)) {
            let wanted = if original.name == name {
                format!("{name}_copy")
            } else {
                original.name.clone()
            };
            // A name nothing has, and none of the copies made so far
            let mut fresh = after.unique_name(&self.text, &wanted);
            let mut n = 2u32;
            while names.iter().any(|(_, to)| *to == fresh) {
                fresh = after.unique_name(&self.text, &format!("{wanted}_{n}"));
                n += 1;
            }
            names.push((original.name.clone(), fresh.clone()));

            let mut properties: Vec<(String, String)> = Vec::new();
            for (key, value) in &original.properties {
                if key.starts_with("on_") {
                    continue;
                }
                if key == PARENT {
                    let mapped = names
                        .iter()
                        .find(|(from, _)| from == value)
                        .map_or_else(|| value.clone(), |(_, to)| to.clone());
                    properties.push((key.clone(), mapped));
                } else {
                    properties.push((key.clone(), value.clone()));
                }
            }
            copies.push(LayoutPart::new(&fresh, &original.kind, properties));
        }

        let end = inside
            .iter()
            .filter_map(|inner| after.index_of(inner))
            .max()
            .map_or(after.parts.len(), |last| last + 1);
        let copy_name = names.first().map(|(_, to)| to.clone()).unwrap_or_default();
        let _ = after.parts.splice(end..end, copies);
        self.commit(
            after,
            &[],
            format!("duplicate {name}"),
            Some(vec![copy_name.clone()]),
            None,
        )?;
        Ok(copy_name)
    }

    /// Says what screen the layout is made for.
    pub fn set_design_size(&mut self, width: f32, height: f32) -> Result<(), String> {
        if !(width.is_finite() && height.is_finite() && width >= 1.0 && height >= 1.0) {
            return self.refuse("The screen has to be bigger than nothing either way.");
        }
        let call = format!(
            "compositor.design({{ size: {}, fit: {} }});",
            values::write_vector(&[f64::from(width.round()), f64::from(height.round())]),
            values::write_text(&self.design_fit())
        );
        let mut after = self.shape.clone();
        after.design = Some(call);
        self.commit(after, &[], "screen size".to_owned(), None, None)
    }

    /* The code changed under the designer */

    /// Takes code that changed somewhere else (typed in the editor, changed on disk). Code that reads becomes the
    /// layout, with the selection kept where the components are still there. Code that does not parse is kept as the
    /// code, and the designer holds the last layout it could read until the code is fixed.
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

        if self.is_service_model() {
            // The server's tree is asked for again; until it comes the last one stands
            let local = LayoutShape::from_text(&text);
            self.text = text;
            self.revision += 1;
            if !local.parts.is_empty() {
                self.source = ModelSource::Local;
                self.shape = local;
                self.problems = problems_of(&self.text);
                let dropped = self.prune_selection();
                return SyncOutcome::Adopted { dropped };
            }
            return SyncOutcome::Adopted {
                dropped: Vec::new(),
            };
        }

        let problems = problems_of(&text);
        self.text = text;
        self.revision += 1;
        if problems.is_empty() {
            self.shape = LayoutShape::from_text(&self.text);
            self.problems.clear();
            let dropped = self.prune_selection();
            SyncOutcome::Adopted { dropped }
        } else {
            let count = problems.len();
            self.problems = problems;
            SyncOutcome::Broken { problems: count }
        }
    }

    /// Takes the file as it is on disk after it changed there. Like [`sync_text`](Self::sync_text), and what the
    /// layout was opened as is now this, so values put back are written the way this file has them.
    pub fn reload(&mut self, text: &str) -> SyncOutcome {
        let outcome = self.sync_text(text);
        if !matches!(outcome, SyncOutcome::Unchanged) {
            self.opened = (self.text.clone(), self.shape.clone());
        }
        self.saved = normalise_lines(text);
        self.revision += 1;
        match &outcome {
            SyncOutcome::Adopted { dropped } if !dropped.is_empty() => {
                self.say(
                    format!("Reloaded. {} no longer there.", dropped.join(", ")),
                    false,
                );
            }
            SyncOutcome::Adopted { .. } => self.say("Reloaded from disk.", false),
            SyncOutcome::Broken { problems } => {
                self.say(format!("Reloaded, but the code has {problems} error(s). The designer shows the last layout it could read."), true);
            }
            SyncOutcome::Unchanged => {}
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
        let changed = write_into(document, &self.text);
        self.doc_version = Some(document.version());
        changed
    }
}

/// Writes `text` into a document as one change, the smallest one that gets there, in one group of its undo. Says
/// whether the document changed. For a host that cannot lend the session and the document at once.
pub fn write_into(document: &mut TextDocument, text: &str) -> bool {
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
    document.begin_undo_group();
    document.apply_text_edit(&edit);
    document.end_undo_group();
    if !document.text_equals(text) {
        document.replace(text);
    }
    true
}

/// Where in the parts of a shape a component goes to be at `index` among what is inside of `parent`, the end of it
/// when there is no such place.
fn place_among(shape: &LayoutShape, parent: Option<&str>, index: Option<usize>) -> usize {
    let siblings: Vec<usize> = shape
        .parts
        .iter()
        .enumerate()
        .filter(|(_, part)| part.parent() == parent)
        .map(|(at, _)| at)
        .collect();

    if let Some(index) = index {
        if let Some(&at) = siblings.get(index) {
            return at;
        }
    }

    if let Some(&last) = siblings.last() {
        let name = shape.parts[last].name.as_str();
        return shape
            .subtree(name)
            .iter()
            .filter_map(|inner| shape.index_of(inner))
            .max()
            .map_or(shape.parts.len(), |end| end + 1);
    }

    match parent.and_then(|parent| shape.index_of(parent)) {
        Some(at) => at + 1,
        None => shape.parts.len(),
    }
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

/// Recognises HIDL v1 layout files (`layout;` header, `expects { ... }`, or `screen` blocks)
/// so the designer accepts both legacy `#define layout` and HIDL v1 syntax.
fn is_hidl_v2_layout(text: &str) -> bool {
    let mut in_block_comment = false;
    for raw in text.lines() {
        let mut line = raw.trim();
        if in_block_comment {
            if let Some(end) = line.find("*/") {
                line = line[end + 2..].trim();
                in_block_comment = false;
            } else {
                continue;
            }
        }
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with("/*") {
            if let Some(end) = line.find("*/") {
                line = line[end + 2..].trim();
                if line.is_empty() {
                    continue;
                }
            } else {
                in_block_comment = true;
                continue;
            }
        }
        // Skip prose `# ...` comments that are not `#define` directives.
        if line.starts_with('#') && !line.starts_with("#define") {
            continue;
        }
        if line == "layout;" || line.starts_with("layout; ") || line.starts_with("layout;\t") {
            return true;
        }
        if line.starts_with("expects ") || line.starts_with("expects{") || line == "expects" {
            return true;
        }
        if (line.starts_with("screen ") || line.starts_with("screen\"")) && line.contains('{') {
            return true;
        }
    }
    false
}

/// What is wrong with the code, read without running it.
fn problems_of(text: &str) -> Vec<Problem> {
    let v2 = is_hidl_v2_layout(text);
    let (_, diagnostics) = horizon_hidl::parse_all(text);
    diagnostics
        .into_iter()
        .filter(|diagnostic| {
            // Do not surface the legacy `#define` directive complaint for HIDL v1 `layout;` files.
            !(v2 && diagnostic.message.contains("There is no #"))
        })
        .map(|diagnostic| Problem {
            message: diagnostic.message,
            line: diagnostic.line.max(1),
            column: diagnostic.column.max(1),
            length: diagnostic.length.max(1),
        })
        .collect()
}

/// Arranging, grouping and the clipboard (C# `Hex.Designer` order, group and copy commands).
impl DesignerSession {
    /// Moves a component one place later (drawn over its neighbour, `forward`) or earlier among what it is
    /// beside. Already at the end it says so and changes nothing.
    pub fn reorder(&mut self, name: &str, forward: bool) -> Result<(), String> {
        let Some(part) = self.shape.find(name) else {
            return self.refuse(format!("There is no component called {name}."));
        };
        let parent = part.parent().map(str::to_owned);
        let siblings: Vec<String> = self
            .shape
            .children_of(parent.as_deref())
            .map(|sibling| sibling.name.clone())
            .collect();
        let Some(at) = siblings.iter().position(|sibling| sibling == name) else {
            return Ok(());
        };
        let target = if forward { at + 1 } else { at.wrapping_sub(1) };
        if target >= siblings.len() {
            self.say(
                format!(
                    "{name} is already {}.",
                    if forward { "in front" } else { "at the back" }
                ),
                false,
            );
            return Ok(());
        }
        self.move_component(name, parent.as_deref(), target)
    }

    /// Moves a component in front of everything it is beside (`front`) or behind it.
    pub fn reorder_to_end(&mut self, name: &str, front: bool) -> Result<(), String> {
        let Some(part) = self.shape.find(name) else {
            return self.refuse(format!("There is no component called {name}."));
        };
        let parent = part.parent().map(str::to_owned);
        let count = self.shape.children_of(parent.as_deref()).count();
        let at = self
            .shape
            .children_of(parent.as_deref())
            .position(|sibling| sibling.name == name)
            .unwrap_or(0);
        if (front && at + 1 >= count) || (!front && at == 0) {
            return Ok(());
        }
        self.move_component(name, parent.as_deref(), if front { count } else { 0 })
    }

    /// Wraps the selected components, which must be beside each other in one container, in a new `kind` (a
    /// `stack` or a `panel`). The group takes the place of the first of them and they keep their order inside it.
    pub fn group_selection(&mut self, kind: &str) -> Result<String, String> {
        if !catalog::is_container(kind) {
            return self.refuse(format!("A {kind} can't hold other components."));
        }
        // Only the outermost of the selection moves, what is inside of it goes along
        let selected: Vec<String> = self.selection.clone();
        let outer: Vec<String> = selected
            .iter()
            .filter(|name| {
                !selected
                    .iter()
                    .any(|other| other != *name && self.shape.is_inside(name, other))
            })
            .cloned()
            .collect();
        if outer.is_empty() {
            return self.refuse("Select what to group first.");
        }
        let parent = self
            .shape
            .find(&outer[0])
            .and_then(|part| part.parent().map(str::to_owned));
        if outer
            .iter()
            .any(|name| self.shape.find(name).and_then(LayoutPart::parent) != parent.as_deref())
        {
            return self.refuse("Only components in the same container can be grouped.");
        }
        let siblings: Vec<String> = self
            .shape
            .children_of(parent.as_deref())
            .map(|sibling| sibling.name.clone())
            .collect();
        // In the order they are drawn, and the place of the first of them
        let ordered: Vec<String> = siblings
            .iter()
            .filter(|name| outer.contains(name))
            .cloned()
            .collect();
        let first = siblings
            .iter()
            .position(|name| outer.contains(name))
            .unwrap_or(0);

        let group = self.shape.unique_name(&self.text, kind);
        let mut properties = catalog::starting_properties(kind);
        if let Some(parent) = &parent {
            properties.insert(0, (PARENT.to_owned(), parent.clone()));
        }

        let mut after = self.shape.clone();
        let mut moved: Vec<LayoutPart> = Vec::new();
        for name in &ordered {
            let inside = after.subtree(name);
            let mut taken: Vec<LayoutPart> = after
                .parts
                .iter()
                .filter(|part| inside.contains(&part.name))
                .cloned()
                .collect();
            after.parts.retain(|part| !inside.contains(&part.name));
            if let Some(root) = taken.first_mut() {
                *root = root.clone().with_value(PARENT, &group);
            }
            moved.extend(taken);
        }
        let at = place_among(&after, parent.as_deref(), Some(first));
        let mut with_group = vec![LayoutPart::new(&group, kind, properties)];
        with_group.extend(moved);
        let _ = after.parts.splice(at..at, with_group);
        self.commit(
            after,
            &[],
            format!("group into {group}"),
            Some(vec![group.clone()]),
            None,
        )?;
        Ok(group)
    }

    /// The selected components with what is inside of them as the code that declares them, for the clipboard.
    /// `None` when nothing is selected.
    #[must_use]
    pub fn copy_text(&self) -> Option<String> {
        let selected = &self.selection;
        let mut lines: Vec<String> = Vec::new();
        for part in &self.shape.parts {
            let inside_selected = selected
                .iter()
                .any(|name| self.shape.is_inside(&part.name, name) || *name == part.name);
            if !inside_selected {
                continue;
            }
            // A selected component whose parent is not copied with it starts a copy of its own
            let root = selected.contains(&part.name)
                && !selected
                    .iter()
                    .any(|name| *name != part.name && self.shape.is_inside(&part.name, name));
            let properties: Vec<(String, String)> = part
                .properties
                .iter()
                .filter(|(key, _)| !(root && key == PARENT))
                .cloned()
                .collect();
            lines.push(shape::write_declaration(
                &part.name,
                &part.kind,
                &properties,
            ));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Adds the components that `text` declares (what [`copy_text`](Self::copy_text) gave, or any layout code) into
    /// `parent`, under names nothing has. Gives the names of the components that came in at the top.
    pub fn paste_text(&mut self, text: &str, parent: Option<&str>) -> Result<Vec<String>, String> {
        let copy = LayoutShape::from_text(text);
        if copy.parts.is_empty() {
            return self.refuse("There are no components to paste.");
        }
        if let Some(parent) = parent {
            match self.shape.find(parent) {
                None => return self.refuse(format!("There is no component called {parent}.")),
                Some(held) if !catalog::is_container(&held.kind) => {
                    let kind = held.kind.clone();
                    return self.refuse(format!("A {kind} can't hold other components."));
                }
                Some(_) => {}
            }
        }
        let mut after = self.shape.clone();
        let mut names: Vec<(String, String)> = Vec::new();
        let mut parts: Vec<LayoutPart> = Vec::new();
        let mut tops: Vec<String> = Vec::new();
        for original in &copy.parts {
            let mut fresh = after.unique_name(&self.text, &original.name);
            let mut n = 2u32;
            while names.iter().any(|(_, to)| *to == fresh) {
                fresh = after.unique_name(&self.text, &format!("{}_{n}", original.name));
                n += 1;
            }
            let held_in_copy = original
                .parent()
                .and_then(|inner| names.iter().find(|(from, _)| from == inner))
                .map(|(_, to)| to.clone());
            names.push((original.name.clone(), fresh.clone()));
            let mut properties: Vec<(String, String)> = original
                .properties
                .iter()
                .filter(|(key, _)| key != PARENT && !key.starts_with("on_"))
                .cloned()
                .collect();
            match (&held_in_copy, parent) {
                (Some(inner), _) => properties.insert(0, (PARENT.to_owned(), inner.clone())),
                (None, Some(parent)) => {
                    properties.insert(0, (PARENT.to_owned(), parent.to_owned()));
                    tops.push(fresh.clone());
                }
                (None, None) => tops.push(fresh.clone()),
            }
            parts.push(LayoutPart::new(&fresh, &original.kind, properties));
        }
        let at = place_among(&after, parent, None);
        let _ = after.parts.splice(at..at, parts);
        self.commit(after, &[], "paste".to_owned(), Some(tops.clone()), None)?;
        Ok(tops)
    }
}
