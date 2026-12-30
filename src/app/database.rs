//! Databases in the window: a file or a server as its tables ([`browse`]), the statements of a `.sql` file with their rows below them
//! ([`queries`]), and the list to choose from ([`choosing`]).
//!
//! What a database is and how it is asked is in [`crate::database`]. Here nothing waits for one: each question has a thread, and its
//! answer is looked for in each frame.

mod browse;
pub(super) mod choosing;
mod queries;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::{Action, Ui, WidgetId};
use horizon_ui::lists::ResultView;

use super::HexApp;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::database::Trouble;
use crate::dock::DockWorkbenchHost;
use crate::editor::TabId;

#[derive(Default)]
pub(super) struct DatabaseState {
    browsers: HashMap<TabId, browse::Browser>,
    /// Stand-ins for a file that isn't a database any more.
    failed: HashSet<TabId>,
    results: HashMap<TabId, queries::Results>,
    choosing: choosing::Choosing,
}

/// An answer that is on its way.
type Waits<T> = Option<Receiver<Result<T, Trouble>>>;

/// An answer that was asked for.
enum Heard<T> {
    NotYet,
    Said(Result<T, Trouble>),
    /// It was stopped.
    Nothing,
}

/// Takes the answer out of `waits` once there is one, or once there can't be one.
fn heard<T>(waits: &mut Waits<T>) -> Heard<T> {
    let Some(receiver) = waits else { return Heard::NotYet };
    let said = match receiver.try_recv() {
        Ok(said) => Heard::Said(said),
        Err(TryRecvError::Disconnected) => Heard::Nothing,
        Err(TryRecvError::Empty) => return Heard::NotYet,
    };
    *waits = None;
    said
}

fn placed(at: Rect) -> Style {
    Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), position: at.min(), size: at.size(), fill: Fill::None, ..Style::default() }
}

/// The middle of the window, where the files are. Whoever only looks takes `HexApp::read_center_ui`, as this draws a frame.
fn middle(ui: &mut Ui, host: Option<WidgetId>) -> Option<&mut Ui> {
    Some(ui.get_mut::<DockWorkbenchHost>(host?)?.ensure_center_ui())
}

/// How an order is written that somebody chose with a click on the name of a column.
fn order_by(ui: &Ui, rows: ResultView) -> Option<String> {
    let (at, is_last_first) = rows.order(ui)?;
    Some(format!(" ORDER BY {}{}", at + 1, if is_last_first { " DESC" } else { "" }))
}

const COMMANDS: [(&str, &str, &str); 8] = [
    (queries::RUN, "SQL: Run Statement", "Ctrl+Enter"),
    (queries::RUN_ALL, "SQL: Run All Statements", ""),
    (queries::STOP, "SQL: Stop", ""),
    (queries::ALLOW, "SQL: Toggle Allow Changes", ""),
    (queries::CHOOSE, "SQL: Select Database...", ""),
    (queries::CLOSE, "SQL: Close Results", ""),
    (browse::REFRESH, "Database: Refresh", ""),
    (browse::OPEN, "Database: Connect...", ""),
];

impl HexApp {
    pub(super) fn database_commands() -> Vec<CommandDescriptor> {
        let command = |(id, label, shortcut): (&'static str, &'static str, &'static str)| CommandDescriptor {
            id,
            label,
            category: if id == browse::REFRESH || id == browse::OPEN { "Database" } else { "SQL" },
            shortcut,
            action: AppAction::RunCommand(id.to_owned()),
        };
        COMMANDS.into_iter().map(command).collect()
    }

    /// Whether `id` can run now.
    pub(super) fn database_command_available(&self, id: &str) -> bool {
        match id {
            browse::OPEN => true,
            browse::REFRESH => self.database_covers_editor(),
            _ => self.queries_can(id),
        }
    }

    /// Runs a command of a database. Answers whether `id` was one.
    pub(super) fn database_run_command(&mut self, id: &str) -> bool {
        if id == browse::REFRESH {
            self.browse_refresh();
            return true;
        }
        if id == browse::OPEN {
            self.databases_look(choosing::Purpose::Tables);
            return true;
        }
        self.queries_run_command(id)
    }

    /// Per frame: takes what the databases answered, puts everything where its tab is, and lets go of what closed tabs had.
    pub(super) fn database_tick(&mut self) {
        self.databases_tick();
        self.browse_tick();
        self.queries_tick();
    }

    /// Does what a button or a table asks for. Answers whether it was one of these.
    pub(super) fn database_handle_center_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        self.browse_handle_action(widget, action) || self.queries_handle_action(widget, action)
    }

    /// Gives everything the colors of the theme.
    pub(super) fn database_apply_theme(&mut self) {
        let state = &self.database_state;
        let all: Vec<ResultView> = state.browsers.values().map(|browser| browser.rows).chain(state.results.values().map(|results| results.rows)).collect();
        if all.is_empty() {
            return;
        }
        if let Some(ui) = middle(&mut self.ui, self.workbench_host) {
            all.into_iter().for_each(|rows| rows.apply_theme(ui));
        }
    }
}
