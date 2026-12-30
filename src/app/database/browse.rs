//! A database in a tab: its tables and views at the left, and the rows of the chosen one at the right. It is only read.
//!
//! The tab of a file stands for it without its text, as that of an image does, so the session, Copy Path and Reopen Closed Tab know
//! it. That of a server doesn't come back with the session, as nothing is called before somebody asks for it.

use std::collections::HashSet;
use std::path::Path;

use horizon::prelude::*;
use horizon::ui::{Action, Ui, Widget, WidgetId};
use horizon_ui::theme::Tone;
use horizon_ui::containers::{SplitAxis, Splitter};
use horizon_ui::controls::{TextBox, Tool, Toolbar};
use horizon_ui::lists::{LineList, LineSign, ListLine, ResultView, TableView};
use horizon_ui::look::{Icon, Ink, height, space};
use horizon_ui::panels::Panel;

use super::super::HexApp;
use super::choosing::Purpose;
use super::{Heard, Waits, heard, middle, order_by, placed};
use crate::database::{self, Connection, PAGE, Page, Place, Secret, Server, Table};
use crate::editor::TabId;
use crate::words::counted;

pub(super) const REFRESH: &str = "database.refresh";
pub(super) const OPEN: &str = "database.connect";
const STOP: &str = "database.stop";
const QUERY: &str = "database.query";
/// What stands beside the name in the tab of a server.
const NOTE: &str = "PostgreSQL";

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
    /// The name of the database, which opens the list of all.
    head: WidgetId,
    filter: WidgetId,
    list: WidgetId,
    line: WidgetId,
    pub(super) rows: ResultView,
    tables: Vec<Table>,
    /// The table of each line, or the schema that the line is the name of.
    lines: Vec<Result<usize, String>>,
    /// The schemas whose tables are shown.
    opened: HashSet<String>,
    /// The table whose rows are there.
    shown: Option<Table>,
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
    fn mount(ui: &mut Ui, place: Place, password: Option<Secret>) -> Self {
        let mut ground = Panel::new();
        ground.color = Some(ui.theme.panel());
        let ground = ui.add(ground);
        let tool = Tool::opens(OPEN, place.name()).with_icon(Some(Icon::DATABASE)).with_tip(format!("{}. Click to open another database.", place.whole()));
        let head = ui.add_child(ground, Toolbar::new(vec![tool]));
        let filter = ui.add_child(ground, TextBox::search("Filter tables"));
        let list = ui.add_child(ground, LineList::new("No tables"));
        // Only the cells are in the font of the code.
        for words in [head, filter, list] {
            ui.set_font(words, Some(Font::ui()));
        }
        let rows = ResultView::mount(ui);
        let line = ui.add(Splitter::new(SplitAxis::Horizontal, SHARE).with_least(LEAST[0], LEAST[1]));
        let mut browser = Self {
            connection: Connection::new(place, password),
            ground,
            head,
            filter,
            list,
            line,
            rows,
            tables: Vec::new(),
            lines: Vec::new(),
            opened: HashSet::new(),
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
    pub(super) const fn has_tables(&self) -> bool {
        !self.tables.is_empty()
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
        let sql = table.query(order.as_deref());
        (self.rest, self.is_held) = (rest, false);
        self.waits_rows = Some(self.connection.ask(move |database| database.rows(&sql, from, PAGE)));
    }

    /// Shows the rows of a table from the first one. They are there before anybody counted them, which can take long.
    fn choose(&mut self, table: Table, order: Option<String>, rest: Rest) {
        self.connection.stop();
        (self.many, self.wrong) = (None, None);
        self.shown = Some(table);
        self.ask_rows(0, order, rest);
        self.ask_many();
    }

    fn ask_many(&mut self) {
        let Some(name) = self.shown.as_ref().map(Table::quoted) else { return };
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
        let name = table.called();
        (many.map_or_else(|| name.clone(), |many| format!("{name}, {many}")), Tone::Neutral)
    }

    fn tools_now(&self) -> Vec<Tool> {
        let last = if self.is_busy() {
            Tool::new(STOP, "").with_icon(Some(Icon::STOP)).with_tip("Stop reading")
        } else {
            Tool::new(REFRESH, "").with_icon(Some(Icon::REFRESH)).with_tip("Read the tables and rows again")
        };
        vec![Tool::words("Read only"), Tool::new(QUERY, "New Query").with_tip("Open a .sql file for this database"), last]
    }

    /// The lines for what is typed in the filter. A server has its tables below their schemas.
    fn lay_out(&mut self, typed: &str) -> Vec<ListLine> {
        let typed = typed.trim().to_lowercase();
        let mut lines = Vec::new();
        self.lines.clear();
        let mut schema = "";
        for (at, table) in self.tables.iter().enumerate().filter(|(_, table)| table.called().to_lowercase().contains(&typed)) {
            let is_open = table.schema.is_empty() || !typed.is_empty() || self.opened.contains(&table.schema);
            if table.schema != schema {
                schema = &table.schema;
                lines.push(ListLine { name: schema.to_owned(), opens: Some(is_open), is_summary: true, ..ListLine::default() });
                self.lines.push(Err(schema.to_owned()));
            }
            if !is_open {
                continue;
            }
            let says = if table.is_view { Some("view".to_owned()) } else { table.about.map(about) };
            lines.push(ListLine {
                sign: Some(LineSign::Icon(if table.is_view { Icon::EYE } else { Icon::TABLE }, Ink::default())),
                name: table.name.clone(),
                says: says.into_iter().map(|says| (says, Tone::Neutral)).collect(),
                depth: usize::from(!table.schema.is_empty()),
                ..ListLine::default()
            });
            self.lines.push(Ok(at));
        }
        lines
    }

    /// Shows the tables again, with the line of the chosen one marked.
    fn show_lines(&mut self, ui: &mut Ui) {
        let typed = ui.get::<TextBox>(self.filter).map(|filter| filter.text().to_owned()).unwrap_or_default();
        let lines = self.lay_out(&typed);
        let shown = self.shown.as_ref();
        let at = self.lines.iter().position(|line| line.as_ref().is_ok_and(|at| shown.is_some_and(|shown| shown.is_same(&self.tables[*at]))));
        if let Some(list) = ui.get_mut::<LineList>(self.list) {
            list.set_lines(lines);
            list.mark(at);
        }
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
                // Those of the first schema are seen at once. Whoever closed it doesn't want that again.
                if self.opened.is_empty() {
                    self.opened.extend(self.tables.first().map(|table| table.schema.clone()));
                }
                let stays = self.shown.as_ref().and_then(|shown| self.tables.iter().find(|table| table.is_same(shown)));
                let is_same = stays.is_some();
                match stays.or_else(|| self.tables.first()).cloned() {
                    Some(table) => {
                        let order = if is_same { order_by(ui, self.rows) } else { None };
                        self.choose(table, order, if is_same { Rest::Same } else { Rest::New });
                    }
                    None => {
                        self.shown = None;
                        self.wrong = None;
                        self.rows.show(ui, Page::default(), true);
                    }
                }
                self.show_lines(ui);
            }
        }
        match rows {
            Heard::NotYet | Heard::Nothing => {}
            Heard::Said(Err(wrong)) => self.wrong = Some(wrong.says),
            Heard::Said(Ok(page)) => match self.rest {
                Rest::Behind => self.rows.add(ui, page),
                rest => self.rows.show(ui, page, rest == Rest::New),
            },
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
        let (wide, high) = ((left.width - space::NEAR * 2.0).max(0.0), ui.theme.row_height(height::BUTTON));
        let bar = ui.get::<Toolbar>(self.head).map_or(Vec2::ZERO, |bar| bar.measure(&Font::ui(), vec2(wide, height::BAR)));
        ui.set_style(self.head, placed(Rect::new(space::NEAR, (height::HEAD - bar.y) * 0.5, bar.x.min(wide), bar.y)));
        ui.set_style(self.filter, placed(Rect::new(space::NEAR, height::HEAD, wide, high)));
        let top = height::HEAD + high + space::NEAR;
        ui.set_style(self.list, placed(Rect::new(space::NEAR, top, wide, (left.height - top - space::NEAR).max(0.0))));
        self.rows.place(ui, line.second_rect(at));
        self.place = Some((at, share));
    }
}

/// A number that is an old count, so only its first digits say something.
fn about(many: u64) -> String {
    let round = 10_u64.pow(many.max(1).ilog10().saturating_sub(1));
    if many < 100 { format!("about {many}") } else { format!("about {}", (many + round / 2) / round * round) }
}

impl HexApp {
    /// Opens a database in a tab of its own. Answers whether the file is one.
    pub(in crate::app) fn database_open(&mut self, path: &Path) -> bool {
        if self.workbench_host.is_none() || !database::is_database(path) {
            return false;
        }
        let tab = self.with_editor(|editor| editor.open_placeholder(path));
        self.browse_mount(tab, Place::File(path.to_path_buf()), None);
        self.previews_after_open(path, None);
        true
    }

    /// Opens the tables of a server that answered in a tab of its own.
    pub(super) fn browse_open_server(&mut self, server: Server, password: Option<Secret>) {
        let place = Place::Server(server);
        let is_there = self.database_state.browsers.iter().find(|(_, browser)| browser.connection.place().is_same(&place)).map(|(tab, _)| *tab);
        let tab = match (is_there, &place) {
            (Some(tab), _) => self.with_editor(|editor| {
                editor.select_tab_id(tab);
                tab
            }),
            (None, Place::Server(server)) => self.with_editor(|editor| editor.open_stand_in(server.database.clone(), NOTE)),
            (None, Place::File(_)) => return,
        };
        self.browse_mount(tab, place, password);
        self.browse_tabs_changed();
    }

    pub(super) fn browse_tabs_changed(&mut self) {
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        (self.tabs_dirty, self.layout_dirty) = (true, true);
    }

    fn browse_mount(&mut self, tab: TabId, place: Place, password: Option<Secret>) {
        if self.database_state.browsers.contains_key(&tab) {
            return;
        }
        if let Some(ui) = middle(&mut self.ui, self.workbench_host) {
            let browser = Browser::mount(ui, place, password);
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
        Some((counted(tables, "table"), if matches!(browser.connection.place(), Place::File(_)) { "SQLite" } else { "PostgreSQL" }))
    }

    pub(super) fn browse_refresh(&mut self) {
        let Some(tab) = self.editor.active_tab().map(|tab| tab.id()) else { return };
        if let Some(browser) = self.database_state.browsers.get_mut(&tab) {
            browser.refresh();
        }
    }

    /// Statements have changed the database, so what shows it reads it again.
    pub(super) fn browse_changed(&mut self, place: &Place) {
        for browser in self.database_state.browsers.values_mut().filter(|browser| browser.connection.place().is_same(place)) {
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
            self.browse_mount(id, Place::File(path), None);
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
        let (mut is_news, mut is_new_in_front) = (false, false);
        let front = self.editor.active_tab().map(|tab| tab.id());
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
            // With an answer the table is another one than was looked at.
            if answers.is_none() && at.is_some() && wants_page && !browser.is_held && !browser.is_busy() && browser.wrong.is_none() {
                let order = self.workbench_host.and_then(|host| self.ui.get::<crate::dock::DockWorkbenchHost>(host)).and_then(|host| host.read_center_ui(|ui| order_by(ui, browser.rows))).flatten();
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
                browser.rows.set_tools(ui, tools.clone());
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
            is_new_in_front |= !is_seen && at.is_some() && front == Some(tab);
        }
        if is_news {
            self.status_cache = None;
        }
        // What isn't visible takes no keyboard, so it gets it only now.
        if is_new_in_front {
            self.keyboard_to_text();
        }
    }

    pub(super) fn browse_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let is_it = |browser: &&mut Browser| [browser.head, browser.filter, browser.list, browser.rows.bar, browser.rows.grid, browser.line].contains(&widget);
        let Some(browser) = self.database_state.browsers.values_mut().find(is_it) else { return false };
        match action {
            Action::Selected(at) if widget == browser.list => {
                let Some(Ok(at)) = browser.lines.get(*at) else { return true };
                if browser.shown.as_ref().is_none_or(|shown| !shown.is_same(&browser.tables[*at])) {
                    browser.choose(browser.tables[*at].clone(), None, Rest::New);
                }
            }
            Action::Command(at) if widget == browser.list => {
                if let Some(Err(schema)) = usize::try_from(*at).ok().and_then(|at| browser.lines.get(at)).cloned()
                    && let Some(ui) = middle(&mut self.ui, self.workbench_host)
                {
                    if !browser.opened.remove(&schema) {
                        browser.opened.insert(schema);
                    }
                    browser.show_lines(ui);
                }
            }
            Action::Changed if widget == browser.filter => {
                if let Some(ui) = middle(&mut self.ui, self.workbench_host) {
                    browser.show_lines(ui);
                }
            }
            Action::Custom(id) if id == OPEN => self.databases_look(Purpose::Tables),
            Action::Custom(id) if id == QUERY => {
                let (place, password) = (browser.connection.place().clone(), browser.connection.password().cloned());
                let tab = self.with_editor(|editor| editor.new_file_named("Query.sql"));
                self.browse_tabs_changed();
                self.queries_use(tab, super::queries::Wants::Nothing, place, password);
            }
            Action::Custom(id) if id == REFRESH => browser.refresh(),
            Action::Custom(id) if id == STOP => browser.stop(),
            Action::Changed if widget == browser.rows.grid => {
                let order = middle(&mut self.ui, self.workbench_host).and_then(|ui| order_by(ui, browser.rows));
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
