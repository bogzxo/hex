//! Helpers that route `terminal` events into `HexApp` actions and diagnostics.

use std::path::PathBuf;

use crate::bridge::{AppAction, DiagnosticItem, Severity};
use horizon_ui::terminal_tabs::TerminalEvent;

/// Convert a [`TerminalEvent`] into host [`AppAction`]s and optional terminal diagnostics.
pub fn route_terminal_event(
    event: TerminalEvent,
    actions: &mut Vec<AppAction>,
    terminal_problems: &mut Vec<DiagnosticItem>,
    problems_dirty: &mut bool,
) {
    match event {
        TerminalEvent::Problem(p) => {
            terminal_problems.push(DiagnosticItem {
                length: 0,
                path: PathBuf::from(p.path),
                // Already counted from 0, unlike the line and column of a link.
                line: p.line,
                column: p.column,
                message: p.message,
                severity: Severity::of(!p.warning),
                source: String::new(),
            });
            *problems_dirty = true;
        }
        TerminalEvent::ProblemsCleared => {
            if !terminal_problems.is_empty() {
                terminal_problems.clear();
                *problems_dirty = true;
            }
        }
        TerminalEvent::FileLinkRequested(link) => {
            let path = link.file.unwrap_or(link.target);
            actions.push(AppAction::OpenFileAt {
                path: PathBuf::from(path),
                line: link.line.saturating_sub(1),
                column: link.column.saturating_sub(1),
            });
        }
        TerminalEvent::StatusMessage { text, error } => {
            actions.push(AppAction::StatusMessage {
                text,
                is_error: error,
            });
        }
        TerminalEvent::TaskFinished { code, .. } => {
            actions.push(AppAction::StatusMessage {
                text: format!("Task exited with code {code}"),
                is_error: code != 0,
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_problem_keeps_its_line_and_column() {
        let mut problems = Vec::new();
        let mut dirty = false;
        let problem = horizon_ui::terminal_tabs::TerminalProblem {
            path: "src/main.rs".into(),
            line: 3,
            column: 17,
            message: "mismatched types (E0308)".into(),
            warning: false,
            matcher: "rustc".into(),
        };
        route_terminal_event(
            TerminalEvent::Problem(problem),
            &mut Vec::new(),
            &mut problems,
            &mut dirty,
        );
        assert!(dirty);
        assert_eq!((problems[0].line, problems[0].column), (3, 17));
    }
}
