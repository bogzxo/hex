//! A SQLite file in a tab: its tables and views at the left, and the rows of the chosen one at the right. It is only read.
//!
//! The tab stands for the file without its text, as that of an image does, so the session, Copy Path and Reopen Closed Tab know it.

use std::path::{Path, PathBuf};

use horizon::prelude::*;
use horizon::ui::{Action, Ui, WidgetId};
use horizon_ui::theme::Tone;
use horizon_ui::containers::{SplitAxis, Splitter};
use horizon_ui::controls::{Tool, Toolbar};
use horizon_ui::lists::{LineList, LineSign, ListLine, TableView};
use horizon_ui::look::{Icon, Ink, space};
use horizon_ui::panels::Panel;

use super::super::HexApp;
use super::{Heard, Rows, Waits, heard, middle, order_by, placed};
use crate::database::{self, Connection, PAGE, Page, Table, quoted};
use crate::editor::TabId;
use crate::words::counted;

pub(super) const REFRESH: &str = "database.refresh";
const STOP: &str = "database.stop";

/// The share of the width that the names of the tables have at first, and the least that they and the rows get.
const SHARE: f32 = 0.22;
const LEAST: [f32; 2] = [140.0, 200.0];

/// What came for the tables, the rows and their number.
type Answers = (Heard<Vec<Table>>, Heard<Page>, Heard<u64>);

/// What is done with rows that were asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rest {
    /// They are of another table.
    New,
    /// They are of the same one, in another order or read again.
    Same,
    /// They go behind the others.
    Behind,
}

pub(super) struct Browser {
    connection: Connection,
    /// Below everything else, with the names of the tables.
    ground: WidgetId,
    list: WidgetId,
    line: WidgetId,
    pub(super) rows: Rows,
    tables: Vec<Table>,
    /// The table whose rows are there, by its name.
    shown: Option<String>,
    many: Option<u64>,
    wrong: Option<String>,
    waits_tables: Waits<Vec<Table>>,
    waits_rows: Waits<Page>,
    rest: Rest,
    waits_many: Waits<u64>,
    /// Somebody stopped it, so no further rows are read until they ask for some.
    is_held: bool,
    place: Option<(Rect, f32)>,
    tools: Vec<Tool>,
}

impl Browser {
    fn mount(ui: &mut Ui, path: PathBuf) -> Self {
        let mut ground = Panel::new();
        ground.color = Some(ui.theme.panel());
        let ground = ui.add(ground);
        let list = ui.add_child(ground, LineList::new("No tables"));
        let rows = Rows::mount(ui);
        let line = ui.add(Splitter::new(SplitAxis::Horizontal, SHARE).with_least(LEAST[0], LEAST[1]));
        let mut browser = Self {
            connection: Connection::new(path),
            ground,
            list,
            line,
            rows,
            tables: Vec::new(),
            shown: None,
            many: None,
            wrong: None,
            waits_tables: None,
            waits_rows: None,
            rest: Rest::New,
            waits_many: None,
            is_held: false,
            place: None,
            tools: Vec::new(),
        };
        browser.refresh();
        browser
    }

    #[cfg(test)]
    pub(super) const fn list(&self) -> WidgetId {
        self.list
    }

    const fn widgets(&self) -> [WidgetId; 3] {
        [self.ground, self.rows.panel, self.line]
    }

    const fn is_busy(&self) -> bool {
        self.waits_tables.is_some() || self.waits_rows.is_some() || self.waits_many.is_some()
    }

    /// Reads everything again.
    fn refresh(&mut self) {
        self.connection.stop();
        (self.waits_rows, self.waits_many) = (None, None);
        self.waits_tables = Some(self.connection.ask(|database| database.tables()));
    }

    fn ask_rows(&mut self, from: usize, order: Option<String>, rest: Rest) {
        let Some(table) = &self.shown else { return };
        let sql = format!("SELECT * FROM {}{}", quoted(table), order.unwrap_or_default());
        (self.rest, self.is_held) = (rest, false);
        self.waits_rows = Some(self.connection.ask(move |database| database.rows(&sql, from, PAGE)));
    }

    /// Shows the rows of a table from the first one. They are there before anybody counted them, which can take long.
    fn choose(&mut self, table: String, order: Option<String>, rest: Rest) {
        self.connection.stop();
        (self.many, self.wrong) = (None, None);
        self.shown = Some(table);
        self.ask_rows(0, order, rest);
        self.ask_many();
    }

    fn ask_many(&mut self) {
        let Some(name) = self.shown.as_deref().map(quoted) else { return };
        self.waits_many = Some(self.connection.ask(move |database| database.count(&name)));
    }

    fn stop(&mut self) {
        self.connection.stop();
        (self.waits_tables, self.waits_rows, self.waits_many) = (None, None, None);
        self.is_held = true;
    }

    /// What the head of the rows says.
    fn says(&self) -> (String, Tone) {
        if let Some(wrong) = &self.wrong {
            return (wrong.clone(), Tone::Danger);
        }
        let Some(table) = &self.shown else { return (String::new(), Tone::Neutral) };
        let many = self.many.map(|many| counted(usize::try_from(many).unwrap_or(usize::MAX), "row"));
        (many.map_or_else(|| table.clone(), |many| format!("{table}, {many}")), Tone::Neutral)
    }

    fn tools_now(&self) -> Vec<Tool> {
        if self.is_busy() {
            return vec![Tool::new(STOP, "").with_icon(Some(Icon::STOP)).with_tip("Stop reading")];
        }
        vec![Tool::new(REFRESH, "").with_icon(Some(Icon::REFRESH)).with_tip("Read the tables and rows again")]
    }

    fn lines(&self) -> Vec<ListLine> {
        let line = |table: &Table| ListLine {
            sign: Some(LineSign::Icon(if table.is_view { Icon::EYE } else { Icon::LIST }, Ink::default())),
            name: table.name.clone(),
            says: if table.is_view { vec![("view".to_owned(), Tone::Neutral)] } else { Vec::new() },
            ..ListLine::default()
        };
        self.tables.iter().map(line).collect()
    }

    /// What the database answered since the last frame, if there is anything.
    fn listen(&mut self) -> Option<Answers> {
        let answers = (heard(&mut self.waits_tables), heard(&mut self.waits_rows), heard(&mut self.waits_many));
        (!matches!(answers, (Heard::NotYet, Heard::NotYet, Heard::NotYet))).then_some(answers)
    }

    fn hear(&mut self, ui: &mut Ui, (tables, rows, many): Answers) {
        match tables {
            Heard::NotYet | Heard::Nothing => {}
            Heard::Said(Err(wrong)) => self.wrong = Some(wrong.says),
            Heard::Said(Ok(tables)) => {
                self.tables = tables;
                let is_there = |name: &String| self.tables.iter().any(|table| table.name == *name);
                let stays = self.shown.clone().filter(is_there);
                let shown = stays.clone().or_else(|| self.tables.first().map(|table| table.name.clone()));
                let at = shown.as_ref().and_then(|name| self.tables.iter().position(|table| table.name == *name));
                let lines = self.lines();
                if let Some(list) = ui.get_mut::<LineList>(self.list) {
                    list.set_lines(lines);
                    list.mark(at);
                }
                match shown {
                    Some(name) => {
                        let order = if stays.is_some() { order_by(ui, self.rows.grid) } else { None };
                        self.choose(name, order, if stays.is_some() { Rest::Same } else { Rest::New });
                    }
                    None => {
                        self.shown = None;
                        self.wrong = None;
                        self.rows.show(ui, Page::default(), true);
                    }
                }
            }
        }
        match rows {
            Heard::NotYet | Heard::Nothing => {}
            Heard::Said(Err(wrong)) => self.wrong = Some(wrong.says),
            Heard::Said(Ok(page)) => {
                let has_same_columns = || {
                    let shown = ui.get::<TableView>(self.rows.grid).map(|grid| grid.table.columns());
                    shown.is_some_and(|shown| shown.len() == page.columns.len() && shown.iter().zip(&page.columns).all(|(one, name)| one.title == *name))
                };
                match self.rest {
                    Rest::Behind => self.rows.add(ui, page),
                    Rest::Same if has_same_columns() => self.rows.show(ui, page, false),
                    _ => self.rows.show(ui, page, true),
                }
            }
        }
        // The rows say what is wrong with a view.
        if let Heard::Said(Ok(many)) = many {
            self.many = Some(many);
        }
    }

    fn place(&mut self, ui: &mut Ui, at: Rect, share: f32) {
        let line = Splitter::new(SplitAxis::Horizontal, share).with_least(LEAST[0], LEAST[1]);
        let left = line.first_rect(at);
        ui.set_style(self.line, placed(at));
        ui.set_style(self.ground, placed(left));
        ui.set_style(self.list, placed(Rect::new(space::NEAR, space::NEAR, (left.width - space::NEAR * 2.0).max(0.0), (left.height - space::NEAR * 2.0).max(0.0))));
        self.rows.place(ui, line.second_rect(at));
        self.place = Some((at, share));
    }
}

impl HexApp {
    /// Opens a database in a tab of its own. Answers whether the file is one.
    pub(in crate::app) fn database_open(&mut self, path: &Path) -> bool {
        if self.workbench_host.is_none() || !database::is_database(path) {
            return false;
        }
        let tab = self.with_editor(|editor| editor.open_placeholder(path));
        self.browse_mount(tab, path);
        self.previews_after_open(path, None);
        true
    }

    fn browse_mount(&mut self, tab: TabId, path: &Path) {
        if self.database_state.browsers.contains_key(&tab) {
            return;
        }
        if let Some(ui) = middle(&mut self.ui, self.workbench_host) {
            let browser = Browser::mount(ui, path.to_path_buf());
            for widget in browser.widgets() {
                ui.set_visible(widget, false);
            }
            self.database_state.browsers.insert(tab, browser);
        }
    }

    /// Whether the tab shows a database.
    pub(in crate::app) fn database_is_of(&self, tab: TabId) -> bool {
        self.database_state.browsers.contains_key(&tab)
    }

    pub(in crate::app) fn database_covers_editor(&self) -> bool {
        self.editor.active_tab().is_some_and(|tab| self.database_is_of(tab.id()))
    }

    /// The rows of the database in a tab, which have the keyboard there.
    pub(in crate::app) fn database_widget(&self, tab: TabId) -> Option<WidgetId> {
        self.database_state.browsers.get(&tab).map(|browser| browser.rows.grid)
    }

    pub(in crate::app) fn database_focus_target(&self) -> Option<WidgetId> {
        self.database_widget(self.editor.active_tab()?.id())
    }

    /// What the status bar says in place of the line and the language.
    pub(in crate::app) fn database_status(&self) -> Option<(String, &'static str)> {
        let browser = self.database_state.browsers.get(&self.editor.active_tab()?.id())?;
        let tables = browser.tables.iter().filter(|table| !table.is_view).count();
        Some((counted(tables, "table"), "SQLite"))
    }

    pub(super) fn browse_refresh(&mut self) {
        let Some(tab) = self.editor.active_tab().map(|tab| tab.id()) else { return };
        if let Some(browser) = self.database_state.browsers.get_mut(&tab) {
            browser.refresh();
        }
    }

    /// Statements have changed the database, so what shows it reads it again.
    pub(super) fn browse_changed(&mut self, path: &Path) {
        for browser in self.database_state.browsers.values_mut().filter(|browser| browser.connection.path() == path) {
            browser.refresh();
        }
    }

    /// A tab that came back with the session or with Reopen Closed Tab has no database yet.
    fn browse_adopt(&mut self) {
        let Some(tab) = self.editor.active_tab().filter(|tab| tab.is_placeholder() && !tab.is_diff()) else { return };
        let id = tab.id();
        let state = &self.database_state;
        let Some(path) = tab.path().filter(|path| database::is_named_like_one(path) && !state.browsers.contains_key(&id) && !state.failed.contains(&id)) else { return };
        let path = path.to_path_buf();
        if database::is_database(&path) {
            self.browse_mount(id, &path);
        } else {
            self.database_state.failed.insert(id);
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.set_status(format!("{name} isn't a SQLite database"), true);
        }
    }

    pub(super) fn browse_tick(&mut self) {
        self.browse_adopt();
        if self.database_state.browsers.is_empty() {
            return;
        }
        let gone: Vec<TabId> = self.database_state.browsers.keys().copied().filter(|tab| self.editor.tab_by_id(*tab).is_none()).collect();
        for tab in gone {
            let browser = self.database_state.browsers.remove(&tab);
            if let (Some(browser), Some(ui)) = (browser, middle(&mut self.ui, self.workbench_host)) {
                browser.widgets().into_iter().for_each(|widget| _ = ui.remove(widget));
            }
        }
        let is_covered = self.extensions_overlay_active();
        let groups = [0, 1].map(|group| self.editor.shown_in_group(group).filter(|_| !is_covered).map(|tab| (tab, self.documents_text_place(group))));
        let place_of = |tab: TabId| groups.iter().flatten().find(|(shown, at)| *shown == tab && at.width > 1.0 && at.height > 1.0).map(|(_, at)| *at);
        let mut is_news = false;
        let tabs: Vec<TabId> = self.database_state.browsers.keys().copied().collect();
        for tab in tabs {
            let at = place_of(tab);
            let Some(browser) = self.database_state.browsers.get(&tab) else { continue };
            // Looked at first, as whatever is changed draws a frame.
            let looked = self.read_center_ui(|ui| {
                let grid = ui.get::<TableView>(browser.rows.grid);
                (ui.is_visible(browser.ground), ui.get::<Splitter>(browser.line).map_or(SHARE, |line| line.ratio), grid.is_some_and(TableView::wants_page), grid.map_or(0, |grid| grid.table.row_count()))
            });
            let Some((is_seen, share, wants_page, many)) = looked else { continue };
            let Some(browser) = self.database_state.browsers.get_mut(&tab) else { continue };
            let is_moved = at.is_some() && browser.place != at.map(|at| (at, share));
            let answers = browser.listen();
            if at.is_some() && wants_page && !browser.is_held && !browser.is_busy() && browser.wrong.is_none() {
                let order = self.workbench_host.and_then(|host| self.ui.get::<crate::dock::DockWorkbenchHost>(host)).and_then(|host| host.read_center_ui(|ui| order_by(ui, browser.rows.grid))).flatten();
                browser.ask_rows(many, order, Rest::Behind);
            }
            let is_other = browser.tools != browser.tools_now();
            if !(is_moved || answers.is_some() || is_other || is_seen != at.is_some()) {
                continue;
            }
            let Some(ui) = middle(&mut self.ui, self.workbench_host) else { return };
            if let Some(answers) = answers {
                browser.hear(ui, answers);
                is_news = true;
            }
            let (tools, (says, tone)) = (browser.tools_now(), browser.says());
            browser.rows.say(ui, &says, tone);
            let is_other = browser.tools != tools;
            if is_other {
                if let Some(bar) = ui.get_mut::<Toolbar>(browser.rows.bar) {
                    bar.set_tools(tools.clone());
                }
                browser.tools = tools;
            }
            for widget in browser.widgets() {
                if ui.is_visible(widget) != at.is_some() {
                    ui.set_visible(widget, at.is_some());
                }
            }
            if let Some(at) = at.filter(|_| is_moved || is_other) {
                browser.place(ui, at, share);
            }
        }
        if is_news {
            self.status_cache = None;
        }
    }

    pub(super) fn browse_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let is_it = |browser: &&mut Browser| [browser.list, browser.rows.bar, browser.rows.grid, browser.line].contains(&widget);
        let Some(browser) = self.database_state.browsers.values_mut().find(is_it) else { return false };
        match action {
            Action::Selected(at) if widget == browser.list => {
                if let Some(table) = browser.tables.get(*at).map(|table| table.name.clone()).filter(|name| browser.shown.as_ref() != Some(name)) {
                    browser.choose(table, None, Rest::New);
                }
            }
            Action::Custom(id) if id == REFRESH => browser.refresh(),
            Action::Custom(id) if id == STOP => browser.stop(),
            Action::Changed if widget == browser.rows.grid => {
                let order = middle(&mut self.ui, self.workbench_host).and_then(|ui| order_by(ui, browser.rows.grid));
                browser.connection.stop();
                browser.ask_rows(0, order, Rest::Same);
                if browser.many.is_none() {
                    browser.ask_many();
                }
            }
            _ => {}
        }
        true
    }
}
