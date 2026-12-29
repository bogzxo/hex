//! Databases in the window: a SQLite file as its tables ([`browse`]), and the statements of a `.sql` file with their rows below them
//! ([`queries`]).
//!
//! What a database is and how it is asked is in [`crate::database`]. Here nothing waits for one: each question has a thread, and its
//! answer is looked for in each frame.

mod browse;
mod queries;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::{Action, Ui, Widget, WidgetId};
use horizon_ui::theme::Tone;
use horizon_ui::choices::{Align, CellStyle, Column, Table};
use horizon_ui::controls::{Label, Toolbar};
use horizon_ui::lists::{CellStyler, TableView};
use horizon_ui::look::{height, space};
use horizon_ui::panels::Panel;

use super::HexApp;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::database::{Page, Trouble};
use crate::dock::DockWorkbenchHost;
use crate::editor::TabId;

/// How wide a column is at the least and at the most when its cells say how wide.
const COLUMN: [f32; 2] = [64.0, 320.0];

#[derive(Default)]
pub(super) struct DatabaseState {
    browsers: HashMap<TabId, browse::Browser>,
    /// Stand-ins for a file that isn't a database any more.
    failed: HashSet<TabId>,
    results: HashMap<TabId, queries::Results>,
    looks: Option<queries::Looks>,
    /// The tab that somebody chooses a database for.
    chooses: Option<(TabId, queries::Wants)>,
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

/// A row of words and buttons over rows of a database.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Rows {
    panel: WidgetId,
    says: WidgetId,
    bar: WidgetId,
    grid: WidgetId,
}

fn placed(at: Rect) -> Style {
    Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), position: at.min(), size: at.size(), fill: Fill::None, ..Style::default() }
}

fn columns(page: &Page) -> Vec<Column> {
    let numbers = page.numeric.iter().copied().chain(std::iter::repeat(false));
    let column = |(at, (name, is_numeric)): (usize, (&String, bool))| Column::new(at.to_string(), name, COLUMN[0]).with_align(if is_numeric { Align::Right } else { Align::Left });
    page.columns.iter().zip(numbers).enumerate().map(column).collect()
}

/// A value that isn't there is fainter than one that is.
fn cell_style(ui: &Ui) -> CellStyler {
    let quiet = ui.theme.quiet();
    CellStyler::new(move |row, column| if row.get(column).is_some_and(|cell| cell == "NULL") { CellStyle::colored(quiet) } else { CellStyle::default() })
}

impl Rows {
    fn mount(ui: &mut Ui) -> Self {
        let mut grid = TableView::new(Table::new(Vec::new(), Vec::new())).with_row_numbers(true).with_editable(true).as_page(true);
        grid.set_read_only(true);
        grid.set_cell_style(Some(cell_style(ui)));
        let mut panel = Panel::new();
        panel.color = Some(ui.theme.window());
        let panel = ui.add(panel);
        let mut says = Label::new("");
        says.size = horizon_ui::look::text::SMALL;
        let (says, bar, grid) = (ui.add_child(panel, says), ui.add_child(panel, Toolbar::new(Vec::new())), ui.add_child(panel, grid));
        // Only the cells are in the font of the code.
        for words in [says, bar] {
            ui.set_font(words, Some(Font::ui()));
        }
        Self { panel, says, bar, grid }
    }

    /// The colors of the theme, for a new one.
    fn apply_theme(self, ui: &mut Ui) {
        let (ground, style) = (ui.theme.window(), cell_style(ui));
        if let Some(panel) = ui.get_mut::<Panel>(self.panel) {
            panel.color = Some(ground);
        }
        if let Some(grid) = ui.get_mut::<TableView>(self.grid) {
            grid.set_cell_style(Some(style));
        }
    }

    /// Puts it at a place, with the words and the buttons in one row above the grid.
    fn place(self, ui: &mut Ui, at: Rect) {
        let wide = (at.width - space::EDGE - space::INNER).max(0.0);
        let size = ui.get::<Toolbar>(self.bar).map_or(Vec2::ZERO, |bar| bar.measure(&Font::ui(), vec2(wide, height::BAR)));
        let line = Font::ui().line_height(horizon_ui::look::text::SMALL);
        ui.set_style(self.panel, placed(at));
        ui.set_style(self.bar, placed(Rect::new(at.width - size.x - space::INNER, (height::HEAD - size.y) * 0.5, size.x, size.y)));
        ui.set_style(self.says, placed(Rect::new(space::EDGE, (height::HEAD - line) * 0.5, (wide - size.x).max(0.0), line)));
        ui.set_style(self.grid, placed(Rect::new(0.0, height::HEAD, at.width, (at.height - height::HEAD).max(0.0))));
    }

    fn say(self, ui: &mut Ui, text: &str, tone: Tone) {
        let color = if tone == Tone::Neutral { ui.theme.quiet() } else { ui.theme.tone(tone) };
        if ui.get::<Label>(self.says).is_some_and(|label| label.text() == text && label.color == Some(color)) {
            return;
        }
        if let Some(label) = ui.get_mut::<Label>(self.says) {
            label.color = Some(color);
            label.set_text(text.to_owned());
        }
    }

    /// The first rows of something new, or of the same in another order.
    fn show(self, ui: &mut Ui, page: Page, is_new: bool) {
        let Some(grid) = ui.get_mut::<TableView>(self.grid) else { return };
        let names = columns(&page);
        if is_new {
            grid.set_first_page(Some(names), page.rows, page.has_more);
            grid.fit_columns(COLUMN[0], COLUMN[1]);
        } else {
            grid.set_first_page(None, page.rows, page.has_more);
        }
    }

    /// Rows that no others follow. The table sorts them itself.
    fn show_all(self, ui: &mut Ui, page: Page) {
        let Some(grid) = ui.get_mut::<TableView>(self.grid) else { return };
        let names = columns(&page);
        grid.set_all_rows(names, page.rows);
        grid.fit_columns(COLUMN[0], COLUMN[1]);
    }

    fn add(self, ui: &mut Ui, page: Page) {
        if let Some(grid) = ui.get_mut::<TableView>(self.grid) {
            grid.add_page(page.rows, page.has_more);
        }
    }
}

/// The middle of the window, where the files are. Whoever only looks takes `HexApp::read_center_ui`, as this draws a frame.
fn middle(ui: &mut Ui, host: Option<WidgetId>) -> Option<&mut Ui> {
    Some(ui.get_mut::<DockWorkbenchHost>(host?)?.ensure_center_ui())
}

/// How an order is written that somebody chose with a click on the name of a column.
fn order_by(ui: &Ui, grid: WidgetId) -> Option<String> {
    use horizon_ui::choices::SortDirection;
    let sort = ui.get::<TableView>(grid)?.table.sort_state()?;
    match sort.direction {
        SortDirection::None => None,
        SortDirection::Asc => Some(format!(" ORDER BY {}", sort.column + 1)),
        SortDirection::Desc => Some(format!(" ORDER BY {} DESC", sort.column + 1)),
    }
}

const COMMANDS: [(&str, &str, &str); 7] = [
    (queries::RUN, "SQL: Run Statement", "Ctrl+Enter"),
    (queries::RUN_ALL, "SQL: Run All Statements", ""),
    (queries::STOP, "SQL: Stop", ""),
    (queries::ALLOW, "SQL: Toggle Allow Changes", ""),
    (queries::CHOOSE, "SQL: Select Database...", ""),
    (queries::CLOSE, "SQL: Close Results", ""),
    (browse::REFRESH, "Database: Refresh", ""),
];

impl HexApp {
    pub(super) fn database_commands() -> Vec<CommandDescriptor> {
        let command = |(id, label, shortcut): (&'static str, &'static str, &'static str)| CommandDescriptor {
            id,
            label,
            category: if id == browse::REFRESH { "Database" } else { "SQL" },
            shortcut,
            action: AppAction::RunCommand(id.to_owned()),
        };
        COMMANDS.into_iter().map(command).collect()
    }

    /// Whether `id` can run now.
    pub(super) fn database_command_available(&self, id: &str) -> bool {
        if id == browse::REFRESH { self.database_covers_editor() } else { self.queries_can(id) }
    }

    /// Runs a command of a database. Answers whether `id` was one.
    pub(super) fn database_run_command(&mut self, id: &str) -> bool {
        if id == browse::REFRESH {
            self.browse_refresh();
            return true;
        }
        self.queries_run_command(id)
    }

    /// Per frame: takes what the databases answered, puts everything where its tab is, and lets go of what closed tabs had.
    pub(super) fn database_tick(&mut self) {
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
        let all: Vec<Rows> = state.browsers.values().map(|browser| browser.rows).chain(state.results.values().map(|results| results.rows)).collect();
        if all.is_empty() {
            return;
        }
        if let Some(ui) = middle(&mut self.ui, self.workbench_host) {
            all.into_iter().for_each(|rows| rows.apply_theme(ui));
        }
    }
}
