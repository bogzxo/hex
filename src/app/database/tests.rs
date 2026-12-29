use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon::ui::Action;
use horizon_ui::choices::SortDirection;
use horizon_ui::commands::{KeyStroke, parse_chord};
use horizon_ui::controls::Label;
use horizon_ui::lists::TableView;

use super::{Rows, browse, queries};
use crate::app::HexApp;
use crate::app::shortcut_tests::{app, press, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::database::{Database, Part, statements};

const SHOP: &str = "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 1200) INSERT INTO items SELECT i, 'item ' || i FROM n;
CREATE TABLE empty_one (a);
CREATE VIEW few AS SELECT * FROM items WHERE id < 4;";

fn done(folder: PathBuf, window: Window) {
    drop(window);
    let _ = std::fs::remove_dir_all(folder);
}

fn ran(file: &Path, sql: &str) -> crate::database::Ran {
    let parts: Vec<Part> = statements::split(sql).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect();
    Database::open(file, true).expect("a database").run(&parts)
}

/// A window with a folder that has a database, and a `.sql` file in front.
fn with_a_shop(name: &str, sql: &str) -> (Window, PathBuf, PathBuf) {
    let (mut window, folder) = with_a_file(name);
    let shop = folder.join("project").join("data").join("shop.db");
    std::fs::create_dir_all(shop.parent().expect("a folder")).expect("a folder");
    std::fs::write(&shop, "").expect("an empty file");
    assert_eq!(ran(&shop, SHOP).wrong, None);
    if !sql.is_empty() {
        let file = folder.join("project/try.sql");
        std::fs::write(&file, sql).expect("a file");
        app(&mut window).open_file_at(file, None, None);
        window.comes_to_rest();
    }
    (window, folder, shop)
}

fn until(window: &mut Window, what: &str, is_so: impl Fn(&mut HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !is_so(app(window)) {
        assert!(Instant::now() < end, "{what} didn't come");
        std::thread::sleep(Duration::from_millis(2));
        window.frame();
    }
    window.frame();
}

fn says(hex: &HexApp, rows: Rows) -> String {
    hex.read_center_ui(|ui| ui.get::<Label>(rows.says).map(|label| label.text().to_owned())).flatten().unwrap_or_default()
}

fn cells(hex: &HexApp, rows: Rows) -> Vec<Vec<String>> {
    hex.read_center_ui(|ui| ui.get::<TableView>(rows.grid).map(|grid| grid.table.rows().to_vec())).flatten().unwrap_or_default()
}

fn results(hex: &HexApp) -> Option<Rows> {
    hex.database_state.results.values().next().map(|results| results.rows)
}

fn heads(window: &mut Window, wanted: &str) -> Rows {
    until(window, wanted, |hex| results(hex).is_some_and(|rows| says(hex, rows).starts_with(wanted)));
    results(app(window)).expect("rows")
}

fn run(window: &mut Window) {
    press(window, stroke("Ctrl+Enter"));
}

fn stroke(keys: &str) -> KeyStroke {
    parse_chord(keys).expect("a shortcut").first
}

fn caret_at(window: &mut Window, text: &str) {
    app(window).with_mounted_editor(|code| {
        let at = code.document().text().find(text).expect("the text");
        let at = code.document().position_of(at);
        code.document_mut().set_caret(at, at);
    });
    window.frame();
}

fn command(window: &mut Window, id: &str) {
    app(window).dispatch(AppAction::RunCommand(id.to_owned()));
    window.frame();
}

#[test]
fn a_database_opens_as_its_tables_and_reads_on_as_somebody_scrolls() {
    let (mut window, folder, shop) = with_a_shop("database-tables", "");
    app(&mut window).open_file_at(shop.clone(), None, None);
    let rows = |hex: &HexApp| hex.database_state.browsers.values().next().map(|browser| browser.rows).expect("the database");
    // The first table by its name has no rows.
    until(&mut window, "the first table", |hex| says(hex, rows(hex)) == "empty_one, 0 rows");
    let status = app(&mut window).database_status().expect("a status");
    assert_eq!(status, ("2 tables".to_owned(), "SQLite"));
    assert!(app(&mut window).database_covers_editor() && app(&mut window).database_command_available(browse::REFRESH));

    let choose = |hex: &mut HexApp, at: usize| {
        let list = hex.database_state.browsers.values().next().expect("the database").list();
        assert!(hex.browse_handle_action(list, &Action::Selected(at)));
    };
    choose(app(&mut window), 1);
    until(&mut window, "the rows", |hex| says(hex, rows(hex)) == "items, 1200 rows");
    let shown = rows(app(&mut window));
    let first = cells(app(&mut window), shown);
    assert_eq!((first.len(), first[0].as_slice()), (500, ["1".to_owned(), "item 1".to_owned()].as_slice()));
    for wanted in [1000, 1200] {
        let grid = rows(app(&mut window)).grid;
        app(&mut window).with_center_ui(|ui| ui.get_mut::<TableView>(grid).map(|grid| grid.table.set_scroll_y(f32::MAX)));
        until(&mut window, "more rows", |hex| cells(hex, rows(hex)).len() == wanted);
    }

    // Somebody else writes into it, and Refresh shows that.
    assert_eq!(ran(&shop, "DELETE FROM items WHERE id > 2").changed, 1198);
    command(&mut window, browse::REFRESH);
    until(&mut window, "what is left", |hex| says(hex, rows(hex)) == "items, 2 rows");

    // The tab ends its database with it, and Reopen Closed Tab brings it back.
    let at = app(&mut window).editor.active_index().expect("the tab");
    app(&mut window).dispatch(AppAction::CloseTab(at));
    until(&mut window, "the end", |hex| hex.database_state.browsers.is_empty());
    done(folder, window);
}

#[test]
fn a_statement_runs_where_the_caret_is_and_its_rows_are_below_the_text() {
    let sql = "SELECT 1 AS one;\n\nSELECT id, name FROM items -- all of them\n;\nSELECT nme FROM items;\n";
    let (mut window, folder, _) = with_a_shop("database-query", sql);
    let whole = app(&mut window).documents_text_place(0);
    caret_at(&mut window, "one");
    run(&mut window);
    // The only database of the folder is taken without a question.
    let rows = heads(&mut window, "1 row, ");
    assert_eq!(cells(app(&mut window), rows), [["1"]]);
    let text = app(&mut window).documents_text_place(0);
    assert!(text.height > 60.0 && text.height < whole.height - 60.0, "{text:?} of {whole:?}");

    caret_at(&mut window, "name FROM");
    run(&mut window);
    let rows = heads(&mut window, "First 500 rows");
    // Another order is asked of the database, as the table has only the first rows.
    app(&mut window).with_center_ui(|ui| ui.get_mut::<TableView>(rows.grid).map(|grid| grid.sort_column(0, Some(SortDirection::Desc))));
    assert!(app(&mut window).queries_handle_action(rows.grid, &Action::Changed));
    until(&mut window, "the last row first", |hex| cells(hex, rows).first().is_some_and(|row| row[0] == "1200"));
    app(&mut window).with_center_ui(|ui| ui.get_mut::<TableView>(rows.grid).map(|grid| grid.table.set_scroll_y(f32::MAX)));
    heads(&mut window, "First 1000 rows");
    assert_eq!(cells(app(&mut window), rows)[999][0], "201");

    // What is wrong stands in the head, and the caret goes there.
    caret_at(&mut window, "FROM items;");
    run(&mut window);
    heads(&mut window, "No such column: nme");
    let caret = app(&mut window).with_mounted_editor(|code| code.document().offset_of(code.caret_position())).expect("the editor");
    assert_eq!(caret, sql.find("nme").expect("the name"));
    let problem = app(&mut window).tools.build_problems().first().cloned().expect("a problem");
    assert_eq!((problem.line, problem.column, problem.source.as_str()), (4, 7, "SQLite"));

    command(&mut window, queries::CLOSE);
    until(&mut window, "the whole text", |hex| hex.documents_text_place(0) == whole);
    done(folder, window);
}

#[test]
fn nothing_changes_before_somebody_allows_it_and_what_takes_everything_is_asked_about() {
    let (mut window, folder, shop) = with_a_shop("database-change", "DELETE FROM items;\nBEGIN;\nUPDATE items SET name = 'x' WHERE id = 1;\n");
    let many = |shop: &Path| Database::open(shop, false).expect("a database").count("items").expect("a number");
    caret_at(&mut window, "DELETE");
    run(&mut window);
    heads(&mut window, "This connection only reads. Turn on Allow Changes");
    assert!(app(&mut window).asked().is_none() && app(&mut window).tools.build_problems().is_empty());

    command(&mut window, queries::ALLOW);
    run(&mut window);
    until(&mut window, "the question", |hex| hex.asked().is_some());
    let asked = app(&mut window).asked().expect("a question");
    assert!(asked.starts_with("Delete all rows of items?\nThe statement has no WHERE clause, so it deletes every row of the table, 1200 rows."), "{asked}");
    app(&mut window).answer("Cancel");
    window.frame();
    assert_eq!(many(&shop), 1200);
    run(&mut window);
    until(&mut window, "the question", |hex| hex.asked().is_some());
    app(&mut window).answer("Delete All Rows");
    heads(&mut window, "1200 rows changed");
    assert_eq!(many(&shop), 0);

    // An open transaction isn't lost without a word.
    caret_at(&mut window, "BEGIN");
    run(&mut window);
    until(&mut window, "the transaction", |hex| results(hex).is_some_and(|rows| says(hex, rows).ends_with("transaction open")));
    command(&mut window, queries::CLOSE);
    let asked = app(&mut window).asked().expect("a question");
    assert!(asked.starts_with("Roll back the open transaction?"), "{asked}");
    app(&mut window).answer("Roll Back");
    until(&mut window, "the end", |hex| results(hex).is_none());
    done(folder, window);
}

#[test]
fn what_runs_for_long_is_stopped_and_the_window_goes_on() {
    let (mut window, folder, _) = with_a_shop("database-stop", "WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n;");
    run(&mut window);
    heads(&mut window, "Running...");
    let begun = Instant::now();
    window.frame();
    assert!(begun.elapsed() < Duration::from_secs(2), "the window waits for the database");
    assert!(app(&mut window).database_command_available(queries::STOP));
    command(&mut window, queries::STOP);
    heads(&mut window, "Stopped");
    assert!(!app(&mut window).database_command_available(queries::STOP));
    done(folder, window);
}
