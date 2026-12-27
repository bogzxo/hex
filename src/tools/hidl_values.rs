//! The HIDL Values pane, the Rust Hex counterpart of what `HexRunning` shows on the right of a HIDL
//! file in the C# Hex: the values the program has, as a tree, with what changed since the last stop
//! marked.
//!
//! The C# Hex runs the file in-process and reads its runtime. The Rust Hex has no HIDL runtime of its
//! own; it reads what a real session says and nothing it would have to guess:
//!
//! - **Live values** (`hidl/liveValues`): the HIDL server runs the open file for a moment and says
//!   what every value was at the end ([`HidlValues::apply_live`]). When it can't, the reason is shown
//!   as the pane's status ([`HidlValues::mark_unavailable`]) rather than made up.
//! - **The debug session's variables**, the scopes of the frame it is stopped in
//!   ([`HidlValues::refresh_from_debug`]), expanded lazily like the Variables section.
//!
//! The model is plain data, and a list of Horizon UI shows it (`app/tools/logs.rs`).

use std::collections::{HashMap, HashSet};

use horizon_tooling::{LiveValue, LiveValuesResult};

use crate::tools::debug::{DebugManager, shown_value};

/// The deepest a value tree is followed.
const MAX_DEPTH: usize = 8;
/// The most rows kept.
const MAX_ROWS: usize = 4_000;

/// Where the rows came from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ValuesSource {
    /// Nothing yet.
    #[default]
    None,
    /// The variables of a HIDL debug session stopped in a frame.
    Debug,
    /// `hidl/liveValues`.
    Live,
    /// Neither is available, and why.
    Unavailable(String),
}

/// One row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueRow {
    pub depth: usize,
    pub name: String,
    pub value: String,
    pub type_name: Option<String>,
    /// The debugger's reference to ask for what is inside, 0 for a leaf.
    pub reference: i32,
    pub expanded: bool,
    /// The value is not what it was at the previous stop.
    pub changed: bool,
    /// The path of names from the scope, for keeping what it was and for the Copy menu.
    pub path: String,
}

impl ValueRow {
    /// `name = value`.
    pub fn line(&self) -> String {
        format!("{} = {}", self.name, shown_value(&self.value, self.type_name.as_deref()))
    }
}

/// What the pane shows.
#[derive(Debug, Clone, Default)]
pub struct HidlValues {
    source: ValuesSource,
    rows: Vec<ValueRow>,
    previous: HashMap<String, String>,
    expanded: HashSet<i32>,
    tick: Option<u64>,
    revision: u64,
}

impl HidlValues {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn source(&self) -> &ValuesSource {
        &self.source
    }

    pub fn rows(&self) -> &[ValueRow] {
        &self.rows
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The tick the values are of, when the server said.
    pub fn tick(&self) -> Option<u64> {
        self.tick
    }

    /// A line for the pane's header.
    pub fn status(&self) -> String {
        match &self.source {
            ValuesSource::None => "No values yet. Start a HIDL debug session and stop in a frame.".into(),
            ValuesSource::Debug => match self.tick {
                Some(tick) => format!("Variables of the stopped frame (tick {tick})"),
                None => "Variables of the stopped frame".into(),
            },
            ValuesSource::Live => match self.tick {
                Some(tick) => format!("Live values (tick {tick})"),
                None => "Live values".into(),
            },
            ValuesSource::Unavailable(reason) => reason.clone(),
        }
    }

    pub fn changed_count(&self) -> usize {
        self.rows.iter().filter(|r| r.changed).count()
    }

    pub fn clear(&mut self) {
        self.source = ValuesSource::None;
        self.rows.clear();
        self.previous.clear();
        self.expanded.clear();
        self.tick = None;
        self.revision += 1;
    }

    /// Says live values are not available (the server has no session attached, or no server runs).
    /// What was shown before from the debugger is left, so the pane does not go blank.
    pub fn mark_unavailable(&mut self, reason: impl Into<String>) {
        if self.source != ValuesSource::Debug {
            self.rows.clear();
            self.source = ValuesSource::Unavailable(reason.into());
        }
        self.revision += 1;
    }

    /// Takes what `hidl/liveValues` answered.
    pub fn apply_live(&mut self, result: &LiveValuesResult) {
        let before = std::mem::take(&mut self.previous);
        let mut next = HashMap::new();
        self.rows = result
            .in_order()
            .into_iter()
            .take(MAX_ROWS)
            .map(|(name, value)| live_row(name, value, &before, &mut next))
            .collect();
        self.previous = next;
        self.tick = result.tick();
        self.source = ValuesSource::Live;
        self.revision += 1;
    }

    /// Rebuilds the tree from the debug session's scopes and the variables it has already been asked
    /// for. Returns the references of expanded nodes that have not been asked for yet, for the host
    /// to request (`DebugManager::request_variables`).
    pub fn refresh_from_debug(&mut self, debug: &DebugManager) -> Vec<i32> {
        if !debug.is_stopped() || debug.scopes().is_empty() {
            return Vec::new();
        }
        let before = std::mem::take(&mut self.previous);
        let mut next = HashMap::new();
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for scope in debug.scopes() {
            let expanded = self.expanded.contains(&scope.reference);
            rows.push(ValueRow {
                depth: 0,
                name: scope.name.clone(),
                value: String::new(),
                type_name: None,
                reference: scope.reference,
                expanded,
                changed: false,
                path: scope.name.clone(),
            });
            if expanded {
                self.push_children(
                    debug,
                    scope.reference,
                    1,
                    &scope.name,
                    &before,
                    &mut next,
                    &mut rows,
                    &mut missing,
                );
            }
        }
        self.previous = next;
        self.rows = rows;
        self.tick = debug.timeline().map(|t| t.tick);
        self.source = ValuesSource::Debug;
        self.revision += 1;
        missing
    }

    #[allow(clippy::too_many_arguments)]
    fn push_children(
        &self,
        debug: &DebugManager,
        reference: i32,
        depth: usize,
        parent: &str,
        before: &HashMap<String, String>,
        next: &mut HashMap<String, String>,
        rows: &mut Vec<ValueRow>,
        missing: &mut Vec<i32>,
    ) {
        if depth > MAX_DEPTH || rows.len() >= MAX_ROWS {
            return;
        }
        let children = debug.cached_variables(reference);
        if children.is_empty() && !missing.contains(&reference) {
            missing.push(reference);
            return;
        }
        for child in children {
            let path = format!("{parent}/{}", child.name);
            let expanded = child.reference > 0 && self.expanded.contains(&child.reference);
            let changed = before.get(&path).is_some_and(|old| *old != child.value);
            next.insert(path.clone(), child.value.clone());
            rows.push(ValueRow {
                depth,
                name: child.name.clone(),
                value: child.value.clone(),
                type_name: child.type_name.clone(),
                reference: child.reference,
                expanded,
                changed,
                path: path.clone(),
            });
            if expanded {
                self.push_children(
                    debug,
                    child.reference,
                    depth + 1,
                    &path,
                    before,
                    next,
                    rows,
                    missing,
                );
            }
        }
    }

    /// Opens or closes a node. True when it was opened, so the host asks for its children.
    pub fn toggle(&mut self, reference: i32) -> bool {
        if reference <= 0 {
            return false;
        }
        if self.expanded.remove(&reference) {
            self.revision += 1;
            false
        } else {
            self.expanded.insert(reference);
            self.revision += 1;
            true
        }
    }

    pub fn is_expanded(&self, reference: i32) -> bool {
        self.expanded.contains(&reference)
    }

    /// The tree as text, for Copy.
    pub fn text(&self) -> String {
        self.rows
            .iter()
            .map(|row| format!("{}{}", "  ".repeat(row.depth), row.line()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn live_row(
    name: &str,
    value: &LiveValue,
    before: &HashMap<String, String>,
    next: &mut HashMap<String, String>,
) -> ValueRow {
    let text = value.display();
    let changed = before.get(name).is_some_and(|old| *old != text);
    next.insert(name.to_owned(), text.clone());
    ValueRow {
        depth: 0,
        name: name.to_owned(),
        value: text,
        type_name: value.type_name.clone(),
        reference: 0,
        expanded: false,
        changed,
        path: name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_values_mark_what_changed() {
        let first: LiveValuesResult = serde_json::from_value(json!({
            "ok": true,
            "liveValues": {
                "hp": { "value": "10", "type": "int", "line": 7, "tick": 4 },
                "speed": { "value": "2.5", "type": "float", "line": 3, "tick": 4 }
            }
        }))
        .unwrap();
        let second: LiveValuesResult = serde_json::from_value(json!({
            "ok": true,
            "liveValues": {
                "hp": { "value": "9", "type": "int", "line": 7, "tick": 5 },
                "speed": { "value": "2.5", "type": "float", "line": 3, "tick": 5 }
            }
        }))
        .unwrap();
        let mut values = HidlValues::new();
        values.apply_live(&first);
        assert_eq!(values.changed_count(), 0);
        values.apply_live(&second);
        assert_eq!(values.changed_count(), 1);
        let lines: Vec<String> = values.rows().iter().map(ValueRow::line).collect();
        assert_eq!(lines, ["speed = 2.5", "hp = 9"], "in the order of the text");
        assert_eq!(values.tick(), Some(5));
    }

    #[test]
    fn unavailable_says_why() {
        let mut values = HidlValues::new();
        values.mark_unavailable("No HIDL debug session is attached");
        assert_eq!(values.status(), "No HIDL debug session is attached");
        assert!(values.rows().is_empty());
    }
}
