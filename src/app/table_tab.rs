//! A `.csv` or `.tsv` file shown as a table in place of its text (`table.toggle`). Text and Table are the views of the file at the
//! right end of the tabs (`file_views.rs`).
//!
//! The text of the tab is the file. What is typed in a cell, and a row or a column that comes or goes, is an edit of that text, so
//! Undo, Save and the recovery of unsaved work know nothing of a table. When the text changes otherwise, the table is read again.

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::{Action, ContextMenuEntry, Ui, Widget, WidgetId};
use horizon_text::{TextDocument, TextEdit};
use horizon_ui::choices::{Column, Table};
use horizon_ui::controls::{Label, Tool, Toolbar};
use horizon_ui::lists::{CellEdit, TableView};
use horizon_ui::look::{Icon, height, space, text};
use horizon_ui::panels::Panel;

use super::HexApp;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::dock::DockWorkbenchHost;
use crate::editor::TabId;
use crate::notebooks::table::{Delimiter, TableText};
use crate::words::counted;

/// The command that shows the active tab as a table, and back.
const TOGGLE: &str = "table.toggle";
/// How wide a column is at the least and at the most when its text says how wide.
const COLUMN: [f32; 2] = [64.0, 320.0];

const ROW_ABOVE: &str = "table.row_above";
const ROW_BELOW: &str = "table.row_below";
const DELETE_ROWS: &str = "table.delete_rows";
const COLUMN_BEFORE: &str = "table.column_before";
const COLUMN_AFTER: &str = "table.column_after";
const RENAME_COLUMN: &str = "table.rename_column";
const DELETE_COLUMN: &str = "table.delete_column";
const WRITE_ORDER: &str = "table.write_order";

/// The table that stands over the editor of a tab.
pub(super) struct TableTab {
    tab: TabId,
    panel: WidgetId,
    /// How many rows and columns there are.
    count: WidgetId,
    bar: WidgetId,
    grid: WidgetId,
    /// The text of the tab as it was read last, with the places of its cells.
    read: TableText,
    /// Which text that was.
    seen: (u64, u64),
    place: Option<Rect>,
    /// Whether the menu offers to write the order into the file.
    offers_order: bool,
}

fn placed(at: Rect) -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        position: at.min(),
        size: at.size(),
        fill: Fill::None,
        ..Style::default()
    }
}

fn columns(read: &TableText) -> Vec<Column> {
    (0..read.width())
        .map(|index| {
            let column = Column::new(index.to_string(), read.cell(0, index), COLUMN[0]);
            if read.is_numeric(index) { column.with_align(horizon_ui::choices::Align::Right) } else { column }
        })
        .collect()
}

/// The rows below the names of the columns.
fn rows(read: &TableText) -> Vec<Vec<String>> {
    (1..read.height()).map(|row| read.row(row)).collect()
}

fn menu(is_sorted: bool) -> Vec<ContextMenuEntry> {
    let mut all = vec![
        ContextMenuEntry::new(ROW_ABOVE, "Insert Row Above"),
        ContextMenuEntry::new(ROW_BELOW, "Insert Row Below"),
        ContextMenuEntry::new(DELETE_ROWS, "Delete Rows"),
        ContextMenuEntry::new(COLUMN_BEFORE, "Insert Column Before").with_separator_before(true),
        ContextMenuEntry::new(COLUMN_AFTER, "Insert Column After"),
        ContextMenuEntry::new(RENAME_COLUMN, "Rename Column"),
        ContextMenuEntry::new(DELETE_COLUMN, "Delete Column"),
    ];
    if is_sorted {
        all.push(ContextMenuEntry::new(WRITE_ORDER, "Write This Order to the File").with_separator_before(true));
    }
    all
}

fn tools() -> Vec<Tool> {
    vec![
        Tool::new(ROW_BELOW, "Row").with_icon(Some(Icon::ADD)).with_tip("Insert a row below the chosen cell"),
        Tool::new(COLUMN_AFTER, "Column").with_icon(Some(Icon::ADD)).with_tip("Insert a column after the chosen cell"),
    ]
}

impl HexApp {
    /// `table.toggle` in the palette.
    pub(super) fn table_commands() -> Vec<CommandDescriptor> {
        vec![CommandDescriptor {
            id: TOGGLE,
            label: "Table: Show as Table or as Text (CSV, TSV)",
            category: "Table",
            shortcut: "",
            action: AppAction::RunCommand(TOGGLE.to_owned()),
        }]
    }

    /// Whether `id` can run now.
    pub(super) fn table_command_available(&self, id: &str) -> bool {
        id == TOGGLE && self.table_is_possible()
    }

    /// Whether the active tab has a file with cells.
    pub(super) fn table_is_possible(&self) -> bool {
        self.table_delimiter().is_some()
    }

    /// Runs `table.toggle`. Answers whether `id` was that.
    pub(super) fn table_run_command(&mut self, id: &str) -> bool {
        if id == TOGGLE {
            self.table_toggle();
        }
        id == TOGGLE
    }

    /// Whether the table, not the editor, is what the active tab shows.
    pub(super) fn table_covers_editor(&self) -> bool {
        self.editor.active_tab().is_some_and(|tab| self.table_is_of(tab.id()))
    }

    /// Whether the table shows the text of `tab`.
    pub(super) fn table_is_of(&self, tab: TabId) -> bool {
        self.table_tab.as_ref().is_some_and(|table| table.tab == tab)
    }

    /// The widget of the table that has the keyboard, when it shows the text of `tab`.
    pub(super) fn table_widget(&self, tab: TabId) -> Option<WidgetId> {
        self.table_tab.as_ref().filter(|table| table.tab == tab).map(|table| table.grid)
    }

    /// What is between the cells of the active tab, if it is a table file.
    fn table_delimiter(&self) -> Option<Delimiter> {
        Delimiter::for_path(&self.editor.active_tab()?.path()?.to_string_lossy())
    }

    /// Shows the active table file as a table, or goes back to its text.
    pub(super) fn table_toggle(&mut self) {
        if self.table_covers_editor() {
            self.table_close();
            return;
        }
        let Some((tab, delimiter)) = self.editor.active_tab().map(|tab| tab.id()).zip(self.table_delimiter()) else {
            self.set_status("Only a .csv or .tsv file can be shown as a table.", false);
            return;
        };
        self.table_close();
        let is_locked = self.editor.active_tab().is_some_and(|tab| tab.is_read_only());
        let Some((text, seen)) = self.documents_read_text(tab, |document| (document.text(), document.text_key())) else {
            return;
        };
        let read = TableText::read(text, delimiter);
        let mut view = TableView::new(Table::new(columns(&read), rows(&read))).with_row_numbers(true).with_editable(true).as_page(true);
        view.set_read_only(is_locked);
        view.set_menu(if is_locked { Vec::new() } else { menu(false) });
        view.fit_columns(COLUMN[0], COLUMN[1]);
        let mut bar = Toolbar::new(tools());
        if is_locked {
            bar.set_tools(Vec::new());
        }
        let Some(ui) = self.table_ui() else { return };
        let panel = ui.add(Panel::new());
        let mut count = Label::new("");
        count.size = text::SMALL;
        let (count, bar, grid) = (ui.add_child(panel, count), ui.add_child(panel, bar), ui.add_child(panel, view));
        // The words around the table are in the font of the interface, only its cells are in that of the code.
        for words in [count, bar] {
            ui.set_font(words, Some(Font::ui()));
        }
        ui.set_focus(Some(grid));
        self.table_tab = Some(TableTab { tab, panel, count, bar, grid, read, seen, place: None, offers_order: false });
        self.table_say_size();
        self.table_apply_theme();
        self.layout_dirty = true;
        self.table_tick();
    }

    /// Gives what is around the table the colors of the theme.
    pub(super) fn table_apply_theme(&mut self) {
        let Some((panel, count)) = self.table_tab.as_ref().map(|table| (table.panel, table.count)) else { return };
        let Some(ui) = self.table_ui() else { return };
        let (ground, quiet) = (ui.theme.window(), ui.theme.quiet());
        if let Some(panel) = ui.get_mut::<Panel>(panel) {
            panel.color = Some(ground);
        }
        if let Some(count) = ui.get_mut::<Label>(count) {
            count.color = Some(quiet);
        }
    }

    fn table_ui(&mut self) -> Option<&mut Ui> {
        let host = self.workbench_host?;
        Some(self.ui.get_mut::<DockWorkbenchHost>(host)?.ensure_center_ui())
    }

    /// Looks at the table without waking the window.
    fn table_look<R>(&self, look: impl FnOnce(&Ui, &TableView) -> R) -> Option<R> {
        let (host, grid) = (self.workbench_host?, self.table_tab.as_ref()?.grid);
        self.ui.get::<DockWorkbenchHost>(host)?.read_center_ui(|ui| ui.get(grid).map(|view| look(ui, view))).flatten()
    }

    fn table_view(&mut self) -> Option<&mut TableView> {
        let grid = self.table_tab.as_ref()?.grid;
        self.table_ui()?.get_mut(grid)
    }

    fn table_close(&mut self) {
        self.table_keep_typing();
        let Some(table) = self.table_tab.take() else { return };
        if let Some(ui) = self.table_ui() {
            ui.remove(table.panel);
        }
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.layout_dirty = true;
    }

    /// What is being typed in a cell goes into the text of the tab, before that is saved, closed or looked at.
    pub(super) fn table_keep_typing(&mut self) {
        if self.table_look(|_, view| view.is_typing() || view.has_edits()) == Some(true) {
            if let Some(view) = self.table_view() {
                view.finish_typing();
            }
            self.table_take_edits();
        }
    }

    /// Writes what was typed into the text.
    fn table_take_edits(&mut self) {
        let Some(view) = self.table_view() else { return };
        let mut edits = view.take_edits();
        for edit in &mut edits {
            // The row with the names of the columns is the first one of the file.
            edit.row += 1;
        }
        edits.extend(view.take_renamed().into_iter().map(|(column, text)| CellEdit { row: 0, column, text }));
        // The places of the cells have to be those of the text as it is now.
        self.table_read_again();
        let Some(table) = &self.table_tab else { return };
        let edits = table.read.set_cells(&edits);
        self.table_write(edits);
    }

    /// Edits the text of the tab and reads it again. Answers whether it was done.
    fn table_write(&mut self, edits: Vec<TextEdit>) -> bool {
        let Some(tab) = self.table_tab.as_ref().map(|table| table.tab).filter(|_| !edits.is_empty()) else {
            return false;
        };
        let done = self.with_editor(|editor| {
            editor.tab_by_id_mut(tab).is_some_and(|tab| !tab.is_read_only() && tab.document_mut().apply_edits(&edits))
        });
        self.table_read_again();
        self.tabs_dirty = true;
        done
    }

    /// Takes the text of the tab into the table, if it is another one than the last time.
    fn table_read_again(&mut self) {
        let Some(table) = &self.table_tab else { return };
        let (tab, delimiter) = (table.tab, table.read.delimiter());
        let seen = table.seen;
        let text = self.documents_read_text(tab, |document| {
            let key = document.text_key();
            (key != seen).then(|| (document.text(), key))
        });
        let Some((text, seen)) = text.flatten() else { return };
        let read = TableText::read(text, delimiter);
        let (names, new_rows) = (columns(&read), rows(&read));
        let is_as_shown = self.table_look(|_, view| {
            let shown = view.table.columns();
            view.table.rows() == new_rows && shown.len() == names.len() && shown.iter().zip(&names).all(|(a, b)| a.title == b.title)
        });
        if is_as_shown != Some(true)
            && let Some(view) = self.table_view()
        {
            let is_other = view.table.columns().len() != names.len();
            // Columns keep the width they have, unless there are others.
            let mut names = names;
            for (new, old) in names.iter_mut().zip(view.table.columns()) {
                new.width = old.width;
            }
            view.replace_cells(Some(names), new_rows);
            if is_other {
                view.fit_columns(COLUMN[0], COLUMN[1]);
            }
        }
        if let Some(table) = &mut self.table_tab {
            (table.read, table.seen) = (read, seen);
        }
        self.table_say_size();
    }

    fn table_say_size(&mut self) {
        let Some(table) = &self.table_tab else { return };
        let rows = counted(table.read.height().saturating_sub(1), "row");
        let said = format!("{rows}, {}", counted(table.read.width(), "column"));
        let count = table.count;
        if let Some(label) = self.table_ui().and_then(|ui| ui.get_mut::<Label>(count)) {
            label.set_text(said);
        }
    }

    /// Per frame: puts the table where the editor of its tab would be, reads a text that changed, and goes with the tab.
    pub(super) fn table_tick(&mut self) {
        let Some((tab, panel, count, bar, grid)) =
            self.table_tab.as_ref().map(|table| (table.tab, table.panel, table.count, table.bar, table.grid))
        else {
            return;
        };
        if self.editor.tab_by_id(tab).is_none() {
            self.table_tab = None;
            if let Some(ui) = self.table_ui() {
                ui.remove(panel);
            }
            return;
        }
        let group = [0, 1].into_iter().find(|group| self.editor.shown_in_group(*group) == Some(tab));
        let place = group.map(|group| self.documents_text_place(group)).filter(|place| place.width > 1.0 && place.height > 1.0);
        let is_seen = self.table_look(|ui, _| ui.is_visible(panel));
        let was = self.table_tab.as_ref().and_then(|table| table.place);
        if (is_seen != Some(place.is_some()) || (place.is_some() && place != was))
            && let Some(ui) = self.table_ui()
        {
            ui.set_visible(panel, place.is_some());
            if let Some(place) = place {
                let wide = place.width - space::EDGE - space::INNER;
                let size = ui.get::<Toolbar>(bar).map_or(Vec2::ZERO, |bar| bar.measure(&Font::ui(), vec2(wide, height::BAR)));
                let line = Font::ui().line_height(text::SMALL);
                ui.set_style(panel, placed(place));
                ui.set_style(bar, placed(Rect::new(place.width - size.x - space::INNER, (height::HEAD - size.y) * 0.5, size.x, size.y)));
                let left = (wide - size.x).max(0.0);
                ui.set_style(count, placed(Rect::new(space::EDGE, (height::HEAD - line) * 0.5, left, line)));
                ui.set_style(grid, placed(Rect::new(0.0, height::HEAD, place.width, (place.height - height::HEAD).max(0.0))));
            }
            if let Some(table) = &mut self.table_tab {
                table.place = place.or(was);
            }
        }
        if self.table_look(|_, view| view.has_edits()) == Some(true) {
            self.table_take_edits();
        }
        let key = self.documents_read_text(tab, TextDocument::text_key);
        if key.is_some() && self.table_tab.as_ref().map(|table| table.seen) != key {
            self.table_keep_typing();
            self.table_read_again();
        }
    }

    /// Does what a button, the menu or the table itself asks for. Answers whether the action was the table's.
    pub(super) fn table_handle_center_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(table) = self.table_tab.as_ref().filter(|table| [table.bar, table.grid].contains(&widget)) else {
            return false;
        };
        let offered = table.offers_order;
        match action {
            Action::Custom(id) => self.table_do(&id.clone()),
            Action::Changed => {
                let is_sorted = self.table_look(|_, view| view.table.sort_state().is_some()).unwrap_or(false);
                if is_sorted != offered {
                    if let Some(view) = self.table_view().filter(|view| !view.is_read_only()) {
                        view.set_menu(menu(is_sorted));
                    }
                    if let Some(table) = &mut self.table_tab {
                        table.offers_order = is_sorted;
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn table_do(&mut self, id: &str) {
        self.table_keep_typing();
        self.table_read_again();
        let Some((chosen, rows, order)) =
            self.table_look(|_, view| (view.current_cell(), view.chosen_rows(), view.table.visible_indices().to_vec()))
        else {
            return;
        };
        let Some(read) = self.table_tab.as_ref().map(|table| &table.read) else { return };
        // The rows of the view begin below the names of the columns.
        let (row, column) = chosen.map_or((0, 0), |(row, column)| (row + 1, column));
        let (edits, goes_to) = match id {
            ROW_ABOVE => (read.insert_row(row.max(1)), Some((row.max(1) - 1, column))),
            ROW_BELOW => (read.insert_row(row + 1), Some((row, column))),
            DELETE_ROWS => (read.delete_rows(&rows.iter().map(|row| row + 1).collect::<Vec<_>>()), None),
            COLUMN_BEFORE => (read.insert_column(column), Some((row.max(1) - 1, column))),
            COLUMN_AFTER => (read.insert_column(column + 1), Some((row.max(1) - 1, column + 1))),
            DELETE_COLUMN => (read.delete_column(column), None),
            WRITE_ORDER => (read.reorder(&order), None),
            RENAME_COLUMN => (Vec::new(), None),
            _ => return,
        };
        let done = self.table_write(edits);
        let grid = self.table_tab.as_ref().map(|table| table.grid);
        if let Some(view) = self.table_view() {
            if let Some((row, column)) = goes_to.filter(|_| done) {
                view.set_current_cell(row, column);
            }
            if id == RENAME_COLUMN || (done && [COLUMN_BEFORE, COLUMN_AFTER].contains(&id)) {
                // A new column has no name yet.
                let column = view.current_cell().map_or(column, |cell| cell.1);
                view.rename_column(column);
            }
            if id == WRITE_ORDER && done {
                view.table.clear_sort();
            }
        }
        if let Some(ui) = self.table_ui() {
            ui.set_focus(grid);
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::Key;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    fn opened(name: &str, text: &str) -> (Window, std::path::PathBuf) {
        let (mut window, folder) = with_a_file(name);
        let file = folder.join("project/points.csv");
        std::fs::write(&file, text).expect("a table file");
        app(&mut window).open_file_at(file.clone(), None, None);
        window.comes_to_rest();
        app(&mut window).dispatch(AppAction::RunCommand(TOGGLE.to_owned()));
        window.comes_to_rest();
        assert!(app(&mut window).table_covers_editor());
        (window, file)
    }

    fn text(window: &mut Window) -> String {
        window.text()
    }

    /// The table was read from the document of the tab, which is empty while an editor of the window has the text.
    #[test]
    fn the_table_shows_the_text_that_an_editor_of_the_window_has() {
        let (mut window, _) = opened("table-shown", "name,points\nAda,3\nBo,4\n");
        let rows = |window: &mut Window| app(window).table_look(|_, view| view.table.rows().to_vec()).expect("the table");
        assert_eq!(rows(&mut window), [["Ada", "3"], ["Bo", "4"]]);
        // The text is changed behind the table, as a program that writes the file does it.
        app(&mut window).with_mounted_editor(|code| code.document_mut().set_text("name,points\nCy,5\n".into()));
        window.comes_to_rest();
        assert_eq!(rows(&mut window), [["Cy", "5"]]);
    }

    /// The table was written anew for each edit, with other line ends, and the steps to undo were gone.
    #[test]
    fn a_cell_is_an_edit_of_the_text_that_is_undone_and_saved() {
        let before = "name,points\n\"Ada\",3\nBo,4\n";
        let (mut window, file) = opened("table-edit", before);
        window.key(Key::Right, None);
        window.types("7");
        assert_eq!(text(&mut window), before, "nothing is written while somebody types");
        window.key(Key::Enter, None);
        window.comes_to_rest();
        assert_eq!(text(&mut window), "name,points\n\"Ada\",7\nBo,4\n");
        app(&mut window).dispatch(AppAction::Undo);
        window.comes_to_rest();
        assert_eq!(text(&mut window), before);
        assert_eq!(app(&mut window).table_look(|_, view| view.table.rows()[0][1].clone()).as_deref(), Some("3"));

        // Saving takes along what is still being typed.
        window.types("9");
        app(&mut window).dispatch(AppAction::SaveActive);
        window.comes_to_rest();
        let saved = std::fs::read_to_string(&file).expect("the file");
        assert_eq!(saved, "name,points\n\"Ada\",3\nBo,9\n");
    }

    #[test]
    fn rows_and_columns_come_from_the_buttons_and_the_menu() {
        let (mut window, _) = opened("table-rows", "name,points\nAda,3\nBo,4\n");
        app(&mut window).table_do(ROW_BELOW);
        assert_eq!(text(&mut window), "name,points\nAda,3\n,\nBo,4\n");
        assert_eq!(app(&mut window).table_look(|_, view| view.current_cell()), Some(Some((1, 0))));
        app(&mut window).table_do(DELETE_ROWS);
        app(&mut window).table_do(COLUMN_AFTER);
        window.types("team");
        window.key(Key::Enter, None);
        window.comes_to_rest();
        assert_eq!(text(&mut window), "name,team,points\nAda,,3\nBo,,4\n");
        app(&mut window).table_do(DELETE_COLUMN);
        assert_eq!(text(&mut window), "name,points\nAda,3\nBo,4\n");
    }

    /// A click on the name of a column changed the file.
    #[test]
    fn sorting_leaves_the_file_until_somebody_writes_the_order() {
        let before = "name,points\nAda,30\nBo,4\n";
        let (mut window, _) = opened("table-sort", before);
        app(&mut window).table_view().expect("the table").sort_column(1, None);
        window.comes_to_rest();
        assert_eq!(text(&mut window), before);
        app(&mut window).table_do(WRITE_ORDER);
        assert_eq!(text(&mut window), "name,points\nBo,4\nAda,30\n");
    }

    #[test]
    fn a_table_that_nobody_touches_draws_nothing() {
        let (mut window, _) = opened("table-rest", "name,points\nAda,3\n");
        for _ in 0..5 {
            window.frame();
        }
        assert!(!app(&mut window).ui.needs_redraw());
    }

    #[test]
    fn what_is_around_the_table_has_the_colors_of_the_theme() {
        let (mut window, _) = opened("table-theme", "name,points\nAda,3\n");
        let colors = |window: &mut Window| {
            let app = app(window);
            let table = app.table_tab.as_ref().map(|table| (table.panel, table.count)).expect("the table");
            let ui = app.table_ui().expect("the middle of the window");
            let wanted = (ui.theme.window(), ui.theme.quiet());
            let has = (ui.get_mut::<Panel>(table.0).unwrap().color.unwrap(), ui.get_mut::<Label>(table.1).unwrap().color.unwrap());
            assert_eq!(has, wanted);
            has
        };
        let before = colors(&mut window);
        app(&mut window).preferences_select_theme("light");
        window.comes_to_rest();
        assert_ne!(colors(&mut window), before);
    }
}
