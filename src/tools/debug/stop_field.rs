//! What a breakpoint can be given besides its line, and what the box says that somebody types it into.

use std::path::Path;

use super::{BreakpointSpec, DebugManager, parse_hit_condition};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopField {
    Condition,
    Message,
    Count,
}

impl StopField {
    pub const ALL: [Self; 3] = [Self::Condition, Self::Count, Self::Message];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Condition => "condition",
            Self::Message => "message",
            Self::Count => "count",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.name() == name)
    }

    /// The entry of a menu that opens it.
    pub const fn entry(self) -> &'static str {
        match self {
            Self::Condition => "Edit Condition...",
            Self::Message => "Edit Logpoint...",
            Self::Count => "Edit Hit Count...",
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Self::Condition => "Breaks only when the expression is true, for example speed > 4",
            Self::Message => "Logs a message instead of breaking. {speed} inserts a value.",
            Self::Count => "5 breaks on the 5th hit, >=5 from the 5th hit on, %5 on every 5th hit",
        }
    }

    pub fn text_in(self, stop: &BreakpointSpec) -> String {
        match self {
            Self::Condition => stop.condition.clone().unwrap_or_default(),
            Self::Message => stop.log_message.clone().unwrap_or_default(),
            Self::Count => stop.hit_condition.map(|count| count.to_string()).unwrap_or_default(),
        }
    }

    /// Gives it to the breakpoint of a line, which is made if there is none. An empty text takes it away. The error says what
    /// is wrong with a count.
    pub fn set(self, debug: &mut DebugManager, path: &Path, line: u32, text: &str) -> Result<(), String> {
        let text = text.trim();
        let count = if self == Self::Count { parse_hit_condition(text)? } else { None };
        if debug.breakpoint_at(path, line).is_none() {
            if text.is_empty() {
                return Ok(());
            }
            debug.toggle_breakpoint(path, line);
        }
        let given = (!text.is_empty()).then(|| text.to_owned());
        match self {
            Self::Condition => _ = debug.set_breakpoint_condition(path, line, given),
            Self::Message => _ = debug.set_breakpoint_log_message(path, line, given),
            Self::Count => _ = debug.set_breakpoint_hit_condition(path, line, count),
        }
        Ok(())
    }
}
