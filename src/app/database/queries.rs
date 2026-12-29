//! The statements of a `.sql` file: they run in a SQLite database, and their rows are shown below the text.
//!
//! Which database it is, somebody chooses once for each tab, unless the open folders have only one. The connection only reads until
//! Allow Changes is on. What removes or changes everything in a table is asked about before it runs.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use horizon::prelude::*;
use horizon::ui::dialogs::FileFilter;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::{Action, Ui, WidgetId};
use horizon_ui::theme::Tone;
use horizon_ui::containers::{SplitAxis, Splitter};
use horizon_ui::controls::{Tool, Toolbar};
use horizon_ui::lists::TableView;
use horizon_ui::look::Icon;

use super::super::HexApp;
use super::super::ask::Question;
use super::{Heard, Rows, Waits, heard, middle, order_by, placed};
use crate::answers;
use crate::bridge::{AppAction, DiagnosticItem, Severity};
use crate::database::statements::{self, Danger};
use crate::database::{self, Connection, ENDINGS, PAGE, Page, Part, Ran, Trouble};
use crate::editor::TabId;
use crate::palette::PaletteCommand;
use crate::testing::model::format_duration;
use crate::words::counted;

pub(super) const RUN: &str = "sql.run";
pub(super) const RUN_ALL: &str = "sql.run_all";
pub(super) const STOP: &str = "sql.stop";
pub(super) const ALLOW: &str = "sql.allow_changes";
pub(super) const CHOOSE: &str = "sql.choose_database";
pub(super) const CLOSE: &str = "sql.close";
/// With the path of the database behind it.
const USE: &str = "sql.use:";
const BROWSE: &str = "sql.browse";

/// Who found a problem of a `.sql` file.
const SOURCE: &str = "SQLite";
/// The share of the height that the text has at first, and the least that it and the rows get.
const SHARE: f32 = 0.6;
const LEAST: [f32; 2] = [80.0, 100.0];

/// What follows once a tab has its database.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Wants {
    Nothing,
    Statement,
    All,
}

/// The databases of the open folders that are being looked for, for a tab without one.
pub(super) struct Looks {
    tab: TabId,
    wants: Wants,
    found: Receiver<Vec<PathBuf>>,
}

/// Statements that wait for the answer to a question, and for how many rows each of them is about.
struct Careful {
    parts: Vec<Part>,
    dangers: Vec<Danger>,
    many: Waits<Vec<Option<u64>>>,
}

/// What the statements did, for the head of the rows.
#[derive(Default)]
struct Did {
    done: usize,
    changed: u64,
    rows: Option<(usize, bool)>,
    took: std::time::Duration,
    wrong: Option<String>,
    was_stopped: bool,
}

pub(super) struct Results {
    connection: Connection,
    pub(super) rows: Rows,
    line: WidgetId,
    ratio: f32,
    /// What ran last or runs now, as it was in the text.
    parts: Vec<Part>,
    /// The query whose rows come in pages.
    paged: Option<String>,
    /// Whether the next page goes behind the rows that are there.
    is_behind: bool,
    waits: Waits<Ran>,
    waits_page: Waits<Page>,
    careful: Option<Careful>,
    did: Option<Did>,
    /// A `BEGIN` without its end.
    is_open: bool,
    is_stopping: bool,
    place: Option<(Rect, f32)>,
    tools: Vec<Tool>,
}

fn line_at(ratio: f32) -> Splitter {
    Splitter::new(SplitAxis::Vertical, ratio).with_least(LEAST[0], LEAST[1])
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// What a statement does, as a heading, as a sentence and on the button that does it.
fn spoken(danger: &Danger, many: Option<u64>) -> [String; 3] {
    let many = many.map(|many| counted(usize::try_from(many).unwrap_or(usize::MAX), "row"));
    let of = |rows: &str| many.as_ref().map_or_else(|| format!("{rows} of the table"), |many| format!("{rows} of the table, {many}"));
    match danger {
        Danger::DeletesAll(name) => [format!("Delete all rows of {name}?"), format!("The statement has no WHERE clause, so it deletes {}.", of("every row")), "Delete All Rows".to_owned()],
        Danger::ChangesAll(name) => [format!("Update all rows of {name}?"), format!("The statement has no WHERE clause, so it updates {}.", of("every row")), "Update All Rows".to_owned()],
        Danger::Drops(kind, name) => {
            let holds = many.map_or_else(String::new, |many| format!(" It has {many}."));
            let mut button = kind.clone();
            button.get_mut(..1).into_iter().for_each(str::make_ascii_uppercase);
            [format!("Drop the {kind} {name}?"), format!("The statement removes the {kind} {name} from the database.{holds}"), format!("Drop {button}")]
        }
    }
}

fn careful(tab: TabId, dangers: &[Danger], many: &[Option<u64>]) -> Question {
    let key = format!("sql {tab:?}");
    let all: Vec<[String; 3]> = dangers.iter().zip(many).map(|(danger, many)| spoken(danger, *many)).collect();
    if let [[heading, message, button]] = all.as_slice() {
        return Question::careful(key, heading, message, [button, "Cancel"]);
    }
    let facts = dangers.iter().zip(many).map(|(danger, many)| {
        let what = match danger {
            Danger::DeletesAll(name) => format!("Delete all rows of {name}"),
            Danger::ChangesAll(name) => format!("Update all rows of {name}"),
            Danger::Drops(kind, name) => format!("Drop the {kind} {name}"),
        };
        (what, many.map_or_else(String::new, |many| counted(usize::try_from(many).unwrap_or(usize::MAX), "row")))
    });
    let heading = format!("Run {} that remove or change whole tables?", counted(dangers.len(), "statement"));
    Question::careful(key, heading, "Statements that ran before an error keep their changes.", ["Run All", "Cancel"]).with_facts(facts.collect())
}

impl Results {
    fn mount(ui: &mut Ui, path: PathBuf) -> Self {
        let rows = Rows::mount(ui);
        let line = ui.add(line_at(SHARE));
        Self {
            connection: Connection::new(path),
            rows,
            line,
            ratio: SHARE,
            parts: Vec::new(),
            paged: None,
            is_behind: false,
            waits: None,
            waits_page: None,
            careful: None,
            did: None,
            is_open: false,
            is_stopping: false,
            place: None,
            tools: Vec::new(),
        }
    }

    const fn is_busy(&self) -> bool {
        self.waits.is_some() || self.waits_page.is_some() || self.careful.is_some()
    }

    /// Goes on in another database, from the beginning.
    fn connect(&mut self, path: PathBuf) {
        self.connection = Connection::new(path);
        (self.waits, self.waits_page, self.careful, self.did, self.paged) = (None, None, None, None, None);
        (self.is_open, self.is_stopping) = (false, false);
    }

    fn start(&mut self, parts: Vec<Part>) {
        self.parts.clone_from(&parts);
        (self.careful, self.waits_page, self.did, self.paged) = (None, None, None, None);
        self.waits = Some(self.connection.ask(move |database| Ok(database.run(&parts))));
    }

    /// Stops what runs, and asks whether a transaction is open after it.
    fn stop(&mut self) {
        let has_run = self.waits.is_some();
        self.connection.stop();
        (self.waits, self.waits_page, self.careful) = (None, None, None);
        if has_run {
            self.is_stopping = true;
            self.waits = Some(self.connection.ask(|database| Ok(database.run(&[]))));
        }
    }

    fn ask_page(&mut self, from: usize, order: Option<String>, is_behind: bool) {
        let Some(sql) = &self.paged else { return };
        // The line of its own ends a comment behind the query.
        let sql = order.map_or_else(|| sql.clone(), |order| format!("SELECT * FROM ({}\n){order}", sql.trim_end().trim_end_matches(';')));
        self.is_behind = is_behind;
        self.waits_page = Some(self.connection.ask(move |database| database.rows(&sql, from, PAGE)));
    }

    fn says(&self) -> (String, Tone) {
        if self.careful.is_some() {
            return ("Counting rows...".to_owned(), Tone::Neutral);
        }
        if self.waits.is_some() {
            return (if self.is_stopping { "Stopping..." } else { "Running..." }.to_owned(), Tone::Neutral);
        }
        let Some(did) = &self.did else { return ("Ctrl+Enter runs the statement at the cursor".to_owned(), Tone::Neutral) };
        let mut says = Vec::new();
        if did.was_stopped {
            says.push("Stopped".to_owned());
        } else if let Some(wrong) = &did.wrong {
            says.push(wrong.clone());
        } else {
            if did.done > 1 || did.rows.is_none() && did.changed == 0 {
                says.push(format!("Ran {}", counted(did.done, "statement")));
            }
            says.extend(did.rows.map(|(many, has_more)| if has_more { format!("First {}", counted(many, "row")) } else { counted(many, "row") }));
            if did.changed > 0 {
                says.push(format!("{} changed", counted(usize::try_from(did.changed).unwrap_or(usize::MAX), "row")));
            }
            says.push(format_duration(did.took));
        }
        if self.is_open {
            says.push("transaction open".to_owned());
        }
        (says.join(", "), if did.wrong.is_some() { Tone::Danger } else { Tone::Neutral })
    }

    fn tools_now(&self) -> Vec<Tool> {
        let path = self.connection.path();
        let mut tools = Vec::new();
        if self.is_busy() {
            tools.push(Tool::new(STOP, "").with_icon(Some(Icon::STOP)).with_tip("Stop the statement"));
        }
        tools.push(Tool::opens(CHOOSE, name_of(path)).with_tip(format!("{}. Click to select another database.", path.display())));
        tools.push(Tool::switch(ALLOW, "Allow Changes", self.connection.allows_changes()).with_tip("Statements can change the database. Off, the file is opened for reading only."));
        tools.push(Tool::new(CLOSE, "").with_icon(Some(Icon::CLOSE)).with_tip("Close the results"));
        tools
    }

    /// Takes what the statements did. Answers what was wrong, for its place in the text.
    fn hear_ran(&mut self, ui: &mut Ui, ran: Ran) -> Option<Trouble> {
        let was_stopped = std::mem::take(&mut self.is_stopping);
        self.is_open = ran.is_open;
        let mut did = Did { done: ran.done, changed: ran.changed, took: ran.took, was_stopped, ..Did::default() };
        if was_stopped {
            self.did = Some(did);
            return None;
        }
        did.wrong = ran.wrong.as_ref().map(|wrong| if wrong.wants_changes { "This connection only reads. Turn on Allow Changes to run this statement.".to_owned() } else { wrong.says.clone() });
        let (sql, page) = ran.rows.unwrap_or_default();
        if !page.columns.is_empty() {
            did.rows = Some((page.rows.len(), page.has_more));
        }
        // Only a query can be asked again for more. Anything else would do once more what it did.
        self.paged = (page.has_more && statements::is_query(&sql)).then_some(sql);
        if self.paged.is_some() {
            self.rows.show(ui, page, true);
        } else {
            self.rows.show_all(ui, page);
        }
        self.did = Some(did);
        ran.wrong
    }

    fn hear_page(&mut self, ui: &mut Ui, page: Result<Page, Trouble>) {
        let did = self.did.get_or_insert_default();
        match page {
            Err(wrong) => did.wrong = Some(wrong.says),
            Ok(page) => {
                let before = if self.is_behind { did.rows.map_or(0, |(many, _)| many) } else { 0 };
                (did.rows, did.was_stopped) = (Some((before + page.rows.len(), page.has_more)), false);
                if self.is_behind {
                    self.rows.add(ui, page);
                } else {
                    self.rows.show(ui, page, false);
                }
            }
        }
    }

    fn place(&mut self, ui: &mut Ui, at: Rect, ratio: f32) {
        ui.set_style(self.line, placed(at));
        self.rows.place(ui, line_at(ratio).second_rect(at));
        self.place = Some((at, ratio));
    }
}

impl HexApp {
    /// Whether the active tab has statements that can run.
    pub(in crate::app) fn queries_is_sql(&self) -> bool {
        self.editor.active_tab().is_some_and(|tab| !tab.is_placeholder() && !tab.is_diff() && tab.language_id() == "sql")
    }

    pub(super) fn queries_can(&self, id: &str) -> bool {
        let results = self.editor.active_tab().and_then(|tab| self.database_state.results.get(&tab.id()));
        self.queries_is_sql()
            && match id {
                RUN | RUN_ALL | CHOOSE => true,
                STOP => results.is_some_and(Results::is_busy),
                _ => results.is_some(),
            }
    }

    pub(super) fn queries_run_command(&mut self, id: &str) -> bool {
        if id == BROWSE {
            self.queries_browse();
            return true;
        }
        if let Some(path) = id.strip_prefix(USE) {
            self.queries_use(Path::new(path));
            return true;
        }
        if ![RUN, RUN_ALL, STOP, ALLOW, CHOOSE, CLOSE].contains(&id) {
            return false;
        }
        match self.editor.active_tab().map(|tab| tab.id()).filter(|_| self.queries_is_sql()) {
            Some(tab) => self.queries_do(tab, id),
            None => self.set_status("Open a .sql file to run its statements", false),
        }
        true
    }

    fn queries_do(&mut self, tab: TabId, id: &str) {
        match id {
            RUN => self.queries_run(tab, Wants::Statement),
            RUN_ALL => self.queries_run(tab, Wants::All),
            CHOOSE => self.queries_look(tab, Wants::Nothing),
            STOP => {
                if let Some(results) = self.database_state.results.get_mut(&tab) {
                    results.stop();
                }
            }
            ALLOW => {
                let allows = self.database_state.results.get(&tab).is_some_and(|results| results.connection.allows_changes());
                self.queries_let_go(tab, move |app| {
                    if let Some(results) = app.database_state.results.get_mut(&tab) {
                        results.connection.allow_changes(!allows);
                        results.is_open = false;
                    }
                });
            }
            CLOSE => self.queries_let_go(tab, move |app| app.queries_drop(tab)),
            _ => {}
        }
    }

    /// Does what ends the connection of a tab as it is. Whoever has a transaction open is asked first.
    fn queries_let_go(&mut self, tab: TabId, then: impl FnOnce(&mut Self) + 'static) {
        let Some(results) = self.database_state.results.get(&tab) else {
            then(self);
            return;
        };
        if results.waits.is_some() {
            self.set_status("A statement is still running. Stop it first.", true);
            return;
        }
        if !results.is_open || !results.connection.allows_changes() {
            then(self);
            return;
        }
        let question = Question::careful(format!("sql open {tab:?}"), "Roll back the open transaction?", "The changes since BEGIN aren't in the database yet. Run COMMIT to keep them.", ["Roll Back", "Cancel"]);
        self.ask_if(question, then);
    }

    fn queries_drop(&mut self, tab: TabId) {
        let Some(results) = self.database_state.results.remove(&tab) else { return };
        if let Some(ui) = middle(&mut self.ui, self.workbench_host) {
            ui.remove(results.rows.panel);
            ui.remove(results.line);
        }
        self.layout_dirty = true;
        self.keyboard_to_text();
    }

    // Which database

    /// Looks for the databases of the open folders on another thread.
    fn queries_look(&mut self, tab: TabId, wants: Wants) {
        let mut folders = self.workspace_folders();
        if folders.is_empty() {
            folders.extend(self.editor.tab_by_id(tab).and_then(|(_, tab)| tab.path()?.parent().map(Path::to_path_buf)));
        }
        let (tell, found) = answers::channel();
        std::thread::spawn(move || tell.send(database::found_in(&folders)));
        self.database_state.looks = Some(Looks { tab, wants, found });
    }

    fn queries_found(&mut self) {
        let Some(found) = self.database_state.looks.as_ref().and_then(|looks| looks.found.try_recv().ok()) else { return };
        let Some(Looks { tab, wants, .. }) = self.database_state.looks.take() else { return };
        self.database_state.chooses = Some((tab, wants));
        if let ([only], false) = (found.as_slice(), wants == Wants::Nothing) {
            self.queries_use(&only.clone());
            return;
        }
        let now = self.database_state.results.get(&tab).map(|results| results.connection.path().to_path_buf());
        let root = self.primary_root();
        let row = |id: String, title: String, icon: &str| {
            let mut row = PaletteCommand::new(id.clone(), title, AppAction::RunCommand(id));
            row.icon = icon.to_owned();
            row
        };
        let mut rows: Vec<PaletteCommand> = found
            .iter()
            .map(|path| {
                let mut entry = row(format!("{USE}{}", path.display()), name_of(path), "database");
                let inside = root.as_ref().and_then(|root| path.parent()?.strip_prefix(root).ok()).unwrap_or(path);
                entry.detail = if now.as_ref() == Some(path) { super::super::dawn_extras::CURRENT.to_owned() } else { inside.display().to_string() };
                entry
            })
            .collect();
        rows.push(row(BROWSE.to_owned(), "Browse...".to_owned(), "folder-opened"));
        self.dawn_pick_command(if found.is_empty() { "No SQLite database in this folder" } else { "Select a SQLite database" }, rows);
    }

    fn queries_browse(&mut self) {
        let from = self.primary_root().unwrap_or_else(std::env::temp_dir).to_string_lossy().into_owned();
        let kinds = ENDINGS.map(|ending| format!("*.{ending}")).join(";");
        let request = FileDialogRequest::open("Select SQLite Database", from).with_filters(vec![FileFilter::new("SQLite databases", &kinds), FileFilter::all()]);
        self.pick(&request, |app, picked| app.queries_use(Path::new(&picked)));
    }

    /// Takes a database for the tab that one was chosen for, and goes on with what waited for it.
    fn queries_use(&mut self, path: &Path) {
        let Some((tab, wants)) = self.database_state.chooses.take().filter(|(tab, _)| self.editor.tab_by_id(*tab).is_some()) else { return };
        if !database::is_database(path) {
            self.set_status(format!("{} isn't a SQLite database", name_of(path)), true);
            return;
        }
        if self.database_state.results.get(&tab).is_some_and(|results| results.connection.path() == path) {
            return;
        }
        let path = path.to_path_buf();
        self.queries_let_go(tab, move |app| {
            if let Some(results) = app.database_state.results.get_mut(&tab) {
                results.connect(path);
            } else if let Some(ui) = middle(&mut app.ui, app.workbench_host) {
                let results = Results::mount(ui, path);
                app.database_state.results.insert(tab, results);
                app.layout_dirty = true;
            }
            if wants != Wants::Nothing {
                app.queries_run(tab, wants);
            }
        });
    }

    // Running

    fn queries_run(&mut self, tab: TabId, wants: Wants) {
        let Some(results) = self.database_state.results.get(&tab) else {
            self.queries_look(tab, wants);
            return;
        };
        if results.waits.is_some() || results.careful.is_some() {
            self.set_status("A statement is still running. Stop it first.", true);
            return;
        }
        if self.editor.active_tab().is_none_or(|active| active.id() != tab) {
            return;
        }
        let read = self.with_mounted_editor(|editor| {
            let document = editor.document();
            let chosen = document.selections().pop().map_or((0, 0), |chosen| (document.offset_of(chosen.start()), document.offset_of(chosen.end())));
            (document.text(), chosen)
        });
        let Some((text, (from, to))) = read else { return };
        let (slice, begins) = if wants == Wants::Statement && from < to { (&text[from..to], from) } else { (text.as_str(), 0) };
        let mut all = statements::split(slice);
        if wants == Wants::Statement && from == to {
            all = statements::at(&all, from).cloned().into_iter().collect();
        }
        if all.is_empty() {
            self.set_status("There is no SQL statement to run", false);
            return;
        }
        let dangers: Vec<Danger> = all.iter().filter_map(|one| one.danger.clone()).collect();
        let parts = all.into_iter().map(|one| Part { begins: begins + one.at.start, sql: slice[one.at].to_owned() }).collect();
        let Some(results) = self.database_state.results.get_mut(&tab) else { return };
        // Without Allow Changes nothing can happen to the rows, and SQLite says that by itself.
        if dangers.is_empty() || !results.connection.allows_changes() {
            results.start(parts);
            return;
        }
        let tables: Vec<Option<String>> = dangers
            .iter()
            .map(|danger| match danger {
                Danger::DeletesAll(name) | Danger::ChangesAll(name) => Some(name.quoted()),
                Danger::Drops(kind, name) => (kind == "table").then(|| name.quoted()),
            })
            .collect();
        // One that can't be counted is asked about without a number.
        let many = Some(results.connection.ask(move |database| Ok(tables.iter().map(|table| database.count(table.as_ref()?).ok()).collect())));
        results.careful = Some(Careful { parts, dangers, many });
    }

    /// Puts the caret where a statement is wrong, and the problem into the list of all problems.
    fn queries_point(&mut self, tab: TabId, parts: &[Part], wrong: Option<&Trouble>) {
        let path = self.editor.tab_by_id(tab).and_then(|(_, tab)| tab.path().map(Path::to_path_buf));
        if let Some(path) = &path {
            self.tools.forget_build_problems_of(path);
        }
        let Some((wrong, at)) = wrong.filter(|wrong| !wrong.wants_changes).and_then(|wrong| Some((wrong, wrong.at?))) else { return };
        // The text may be another one by now.
        let is_as_it_was = |text: &str| parts.iter().any(|part| (part.begins..=part.begins + part.sql.len()).contains(&at) && text.get(part.begins..part.begins + part.sql.len()) == Some(&part.sql));
        let place = self.documents_read_text(tab, |document| is_as_it_was(&document.text()).then(|| document.position_of(at))).flatten();
        let Some(place) = place else { return };
        if self.editor.active_tab().is_some_and(|active| active.id() == tab) {
            self.with_mounted_editor(|editor| {
                editor.document_mut().set_caret(place, place);
                editor.reveal_caret();
            });
        }
        if let Some(path) = path {
            let problem = DiagnosticItem { path, line: place.line, column: place.column, length: 0, message: wrong.says.clone(), severity: Severity::Error, source: SOURCE.to_owned() };
            self.tools.add_build_problems(vec![problem]);
        }
    }

    // Per frame

    /// The group whose text the results of a tab are below. A tab can be in both.
    fn queries_group_of(&self, tab: TabId) -> Option<usize> {
        (0..2).find(|group| self.editor.shown_in_group(*group) == Some(tab))
    }

    /// How much of the lower end of a group the results have, with the line above them.
    pub(in crate::app) fn queries_height(&self, group: usize, whole: Rect) -> f32 {
        let results = self.editor.shown_in_group(group).filter(|tab| self.queries_group_of(*tab) == Some(group)).and_then(|tab| self.database_state.results.get(&tab));
        results.map_or(0.0, |results| whole.height - line_at(results.ratio).first_rect(whole).height)
    }

    pub(super) fn queries_tick(&mut self) {
        self.queries_found();
        let gone: Vec<TabId> = self.database_state.results.keys().copied().filter(|tab| self.editor.tab_by_id(*tab).is_none()).collect();
        for tab in gone {
            if self.database_state.results.get(&tab).is_some_and(|results| results.is_open && results.connection.allows_changes()) {
                self.set_status("The open transaction was rolled back, as its tab is closed", true);
            }
            self.queries_drop(tab);
        }
        let is_covered = self.extensions_overlay_active();
        let tabs: Vec<TabId> = self.database_state.results.keys().copied().collect();
        for tab in tabs {
            let at = self.queries_group_of(tab).filter(|_| !is_covered).map(|group| self.documents_whole_text_place(group)).filter(|at| at.width > 1.0 && at.height > 1.0);
            self.queries_follow(tab, at);
        }
    }

    fn queries_follow(&mut self, tab: TabId, at: Option<Rect>) {
        let Some(results) = self.database_state.results.get(&tab) else { return };
        // Looked at first, as whatever is changed draws a frame.
        let looked = self.read_center_ui(|ui| {
            let grid = ui.get::<TableView>(results.rows.grid);
            (ui.is_visible(results.rows.panel), ui.get::<Splitter>(results.line).map_or(SHARE, |line| line.ratio), grid.is_some_and(TableView::wants_page), grid.map_or(0, |grid| grid.table.row_count()))
        });
        let Some((is_seen, ratio, wants_page, many)) = looked else { return };
        let order = if wants_page { self.read_center_ui(|ui| order_by(ui, results.rows.grid)).flatten() } else { None };
        let Some(results) = self.database_state.results.get_mut(&tab) else { return };
        results.ratio = ratio;
        let can_go_on = results.did.as_ref().is_some_and(|did| did.wrong.is_none() && !did.was_stopped);
        if at.is_some() && wants_page && can_go_on && !results.is_busy() {
            results.ask_page(many, order, true);
        }
        let ran = heard(&mut results.waits);
        let page = heard(&mut results.waits_page);
        let counted = results.careful.as_mut().and_then(|careful| match heard(&mut careful.many) {
            Heard::NotYet => None,
            Heard::Said(said) => Some(said),
            Heard::Nothing => Some(Err(Trouble::default())),
        });
        let is_news = !matches!((&ran, &page), (Heard::NotYet, Heard::NotYet)) || counted.is_some();
        let is_moved = at.is_some() && results.place != at.map(|at| (at, ratio));
        let is_other = results.tools != results.tools_now();
        let mut question = None;
        if let Some((Careful { parts, dangers, .. }, many)) = counted.and_then(|many| Some((results.careful.take()?, many))) {
            question = Some((careful(tab, &dangers, &many.unwrap_or_else(|_| vec![None; dangers.len()])), parts));
        }
        if !(is_moved || is_news || is_other || is_seen != at.is_some()) {
            return;
        }
        let Some(ui) = middle(&mut self.ui, self.workbench_host) else { return };
        let mut heard_ran = None;
        match ran {
            Heard::NotYet => {}
            Heard::Nothing => results.is_stopping = false,
            Heard::Said(Err(wrong)) => {
                results.is_stopping = false;
                results.did = Some(Did { wrong: Some(wrong.says), ..Did::default() });
            }
            Heard::Said(Ok(ran)) => {
                let may_have_changed = results.connection.allows_changes() && results.parts.iter().any(|part| !statements::is_query(&part.sql));
                let wrong = results.hear_ran(ui, ran);
                heard_ran = Some((wrong, may_have_changed.then(|| results.connection.path().to_path_buf()), results.parts.clone()));
            }
        }
        if let Heard::Said(page) = page {
            results.hear_page(ui, page);
        }
        let (tools, (says, tone)) = (results.tools_now(), results.says());
        results.rows.say(ui, &says, tone);
        let is_other = results.tools != tools;
        if is_other {
            if let Some(bar) = ui.get_mut::<Toolbar>(results.rows.bar) {
                bar.set_tools(tools.clone());
            }
            results.tools = tools;
        }
        for widget in [results.rows.panel, results.line] {
            if ui.is_visible(widget) != at.is_some() {
                ui.set_visible(widget, at.is_some());
            }
        }
        if let Some(at) = at.filter(|_| is_moved || is_other) {
            results.place(ui, at, ratio);
        }
        if let Some((question, parts)) = question {
            self.ask_if(question, move |app| {
                if let Some(results) = app.database_state.results.get_mut(&tab).filter(|results| results.connection.allows_changes() && !results.is_busy()) {
                    results.start(parts);
                }
            });
        }
        if let Some((wrong, changed, parts)) = heard_ran {
            self.queries_point(tab, &parts, wrong.as_ref());
            if let Some(path) = changed {
                self.browse_changed(&path);
            }
        }
    }

    pub(super) fn queries_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let is_it = |results: &Results| [results.rows.bar, results.rows.grid, results.line].contains(&widget);
        let Some((tab, is_grid)) = self.database_state.results.iter().find(|(_, results)| is_it(results)).map(|(tab, results)| (*tab, results.rows.grid == widget)) else { return false };
        match action {
            Action::Custom(id) if !is_grid => self.queries_do(tab, id),
            Action::Changed if is_grid => {
                let order = self.read_center_ui(|ui| order_by(ui, widget)).flatten();
                if let Some(results) = self.database_state.results.get_mut(&tab).filter(|results| results.paged.is_some() && results.waits.is_none()) {
                    results.connection.stop();
                    results.ask_page(0, order, false);
                }
            }
            _ => {}
        }
        true
    }
}
