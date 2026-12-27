//! What the panel knows of the debugger, copied when the debugger spoke.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use horizon_ui::theme::Tone;

use crate::tools::Tools;
use crate::tools::debug::{BreakpointSpec, DapFrame, DapScope, DapState, DapThread, DapVariable, DebugManager, ValueChange, WatchEntry};

/// Something that can be started, for the list beside F5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub name: String,
    /// What it is and where, like `HIDL, project.hor`.
    pub says: String,
    pub is_chosen: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Seen {
    pub state: Option<DapState>,
    /// Why it stopped, as the debugger says it.
    pub reason: String,
    /// Where it is in its history, like `tick 412`.
    pub position: Option<String>,
    pub is_hidl: bool,
    /// Numbers are shown in hexadecimal.
    pub is_hex: bool,
    pub is_game: bool,
    /// A game that stands still at no line of a script.
    pub is_held: bool,
    pub threads: Vec<DapThread>,
    pub thread: i32,
    pub frames: Vec<DapFrame>,
    /// Whether each of them is code of the project.
    pub own: Vec<bool>,
    pub frame: usize,
    /// The entity of a game whose script stands still.
    pub entity: Option<String>,
    pub scopes: Vec<DapScope>,
    /// What is in the scopes and in what is open.
    pub variables: BTreeMap<i32, Vec<DapVariable>>,
    pub open: HashSet<i32>,
    pub changed: HashSet<(i32, usize)>,
    pub changes: Vec<ValueChange>,
    pub watches: Vec<WatchEntry>,
    pub stops: Vec<BreakpointSpec>,
    pub functions: Vec<String>,
    /// What else it stops at: its number, its name, and whether it does.
    pub filters: Vec<(String, String, bool)>,
    /// The values it stops for when they change, in the same way.
    pub watched: Vec<(String, String, bool)>,
    pub fault: Option<String>,
}

impl Seen {
    pub fn of(tools: &Tools) -> Self {
        let debug = &tools.debug;
        let scopes = debug.scopes().to_vec();
        let open = debug.open_values().clone();
        let variables = scopes.iter().map(|scope| scope.reference).chain(open.iter().copied());
        let variables = variables
            .filter(|&number| number > 0 && !debug.cached_variables(number).is_empty())
            .map(|number| (number, debug.cached_variables(number).to_vec()))
            .collect();
        let frames = debug.frames().to_vec();
        let own = frames.iter().map(|frame| is_own(frame, tools)).collect();
        Self {
            state: debug.state(),
            reason: debug.stop_reason().to_owned(),
            position: position(debug),
            is_hidl: debug.is_hidl(),
            is_hex: debug.hex_locals(),
            is_game: debug.is_game(),
            is_held: debug.is_held_game(),
            threads: debug.threads().to_vec(),
            thread: debug.active_thread_id(),
            frames,
            own,
            frame: debug.active_frame_index(),
            entity: debug.stopped_in().map(|entity| entity.name.clone()),
            scopes,
            variables,
            open,
            changed: debug.changed_values().clone(),
            changes: debug.value_changes(),
            watches: debug.watches().to_vec(),
            stops: debug.all_breakpoints().into_iter().cloned().collect(),
            functions: debug.function_breakpoints().to_vec(),
            filters: debug.exception_filters().map(|(filter, on)| (filter.id.clone(), filter.label.clone(), on)).collect(),
            watched: debug.watched_changes(),
            fault: debug.trap_text(),
        }
    }

    pub fn is_debugging(&self) -> bool {
        matches!(self.state, Some(DapState::Starting | DapState::Running | DapState::Stopped))
    }

    pub fn is_stopped(&self) -> bool {
        self.state == Some(DapState::Stopped)
    }

    /// The mistake that it stands at.
    pub fn fault(&self) -> Option<&str> {
        self.fault.as_deref().filter(|_| self.is_stopped())
    }

    /// How it is, in words and what they mean. Nothing while nothing runs.
    pub fn says(&self) -> Option<(&'static str, Tone)> {
        Some(match self.state? {
            DapState::Ended => return None,
            DapState::Starting => ("Starting...", Tone::Neutral),
            DapState::Running if self.is_held => ("Paused", Tone::Warning),
            DapState::Running => ("Running", Tone::Success),
            DapState::Stopped if self.fault.is_some() => ("Stopped at an error", Tone::Danger),
            DapState::Stopped => (reason(&self.reason), Tone::Warning),
        })
    }
}

/// Where a program that stands still is in its history.
pub(super) fn position(debug: &DebugManager) -> Option<String> {
    (debug.is_stopped() || debug.is_held_game()).then(|| debug.said_position()).flatten()
}

/// Why a program stopped. Debuggers have these words from the protocol, and some add their own to them.
fn reason(said: &str) -> &'static str {
    let said = said.to_ascii_lowercase();
    let has = |word: &str| said.contains(word);
    if has("data breakpoint") || has("changed") {
        "Paused where a value changed"
    } else if has("breakpoint") {
        "Paused at a breakpoint"
    } else if has("exception") || has("error") {
        "Stopped at an error"
    } else if has("entry") {
        "Paused at the start"
    } else if has("step") {
        "Paused after a step"
    } else {
        "Paused"
    }
}

fn is_own(frame: &DapFrame, tools: &Tools) -> bool {
    let Some(file) = frame.file.as_deref() else {
        return false;
    };
    let plain = |path: &str| path.replace('\\', "/").to_ascii_lowercase();
    let (file, roots) = (plain(file), tools.workspace_roots());
    let is_in = |root: &Path| {
        let root = plain(&root.to_string_lossy());
        file.strip_prefix(root.trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/'))
    };
    roots.is_empty() || roots.iter().any(|root| is_in(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_why_a_program_stands_still() {
        let said = |state, why: &str, fault: Option<&str>| {
            let seen = Seen { state: Some(state), reason: why.into(), fault: fault.map(Into::into), ..Seen::default() };
            seen.says().map(|(said, _)| said)
        };
        assert_eq!(said(DapState::Stopped, "breakpoint", None), Some("Paused at a breakpoint"));
        assert_eq!(said(DapState::Stopped, "data breakpoint", None), Some("Paused where a value changed"));
        assert_eq!(said(DapState::Stopped, "step", None), Some("Paused after a step"));
        assert_eq!(said(DapState::Stopped, "", None), Some("Paused"));
        assert_eq!(said(DapState::Stopped, "exception", Some("Division by zero")), Some("Stopped at an error"));
        assert_eq!(said(DapState::Running, "breakpoint", None), Some("Running"));
        assert_eq!(said(DapState::Ended, "", None), None);
        assert_eq!(Seen::default().says(), None);
    }
}
