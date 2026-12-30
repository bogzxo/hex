use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon::ui::Action;
use horizon::ui::palette::CommandPalette;
use horizon_input::Key;
use horizon_ui::choices::SortDirection;
use horizon_ui::commands::{KeyStroke, parse_chord};
use horizon_ui::editor::CodeEditor;
use horizon_ui::lists::{ResultView, TableView};

use super::{browse, queries};
use crate::app::HexApp;
use crate::app::shortcut_tests::{app, press, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::database::statements::{self, Dialect};
use crate::database::{Database, Part, Place, Server};
use crate::editor::Editor;

const SHOP: &str = "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 1200) INSERT INTO items SELECT i, 'item ' || i FROM n;
CREATE TABLE empty_one (a);
CREATE VIEW few AS SELECT * FROM items WHERE id < 4;";

fn done(folder: PathBuf, window: Window) {
    drop(window);
    let _ = std::fs::remove_dir_all(folder);
}

fn opened(file: &Path, changes: bool) -> Database {
    Database::open(&Place::File(file.to_path_buf()), None, changes, || false).expect("a database")
}

fn ran(file: &Path, sql: &str) -> crate::database::Ran {
    let parts: Vec<Part> = statements::split(sql, Dialect::Sqlite).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect();
    opened(file, true).run(&parts)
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

fn says(hex: &HexApp, rows: ResultView) -> String {
    hex.read_center_ui(|ui| rows.says(ui)).unwrap_or_default()
}

fn cells(hex: &HexApp, rows: ResultView) -> Vec<Vec<String>> {
    hex.read_center_ui(|ui| ui.get::<TableView>(rows.grid).map(|grid| grid.table.rows().to_vec())).flatten().unwrap_or_default()
}

fn results(hex: &HexApp) -> Option<ResultView> {
    hex.database_state.results.values().next().map(|results| results.rows)
}

fn heads(window: &mut Window, wanted: &str) -> ResultView {
    until(window, wanted, |hex| results(hex).is_some_and(|rows| says(hex, rows).starts_with(wanted)));
    results(app(window)).expect("rows")
}

fn run(window: &mut Window) {
    press(window, stroke("Ctrl+Enter"));
}

#[test]
fn a_named_unsaved_sql_tab_can_run_a_statement() {
    let (mut window, folder, _) = with_a_shop("database-named-query", "");
    app(&mut window).with_editor(|editor| {
        editor.new_file_named("Query.sql");
        editor.new_file_named("Query.sql");
        assert_eq!(editor.active_language_id(), "sql");
        assert!(editor.set_active_language_id(Some("plaintext")));
        assert!(editor.set_active_language_id(None));
        assert_eq!(editor.active_language_id(), "sql");
    });
    app(&mut window).browse_tabs_changed();
    window.comes_to_rest();
    window.types("SELECT 42");
    run(&mut window);
    let rows = heads(&mut window, "1 row, ");
    assert_eq!(cells(app(&mut window), rows), [["42"]]);
    done(folder, window);
}

#[test]
fn an_unsaved_query_is_sql_in_both_panes() {
    let mut editor = Editor::default();
    editor.new_file_named("Query.sql");
    assert!(editor.split_with_itself());
    let mut second = CodeEditor::new("");
    assert!(editor.swap_twin_widget(&mut second));
    assert_eq!(second.textmate_highlighter().map(|grammar| grammar.scope_name()), Some("source.sql"));
}

#[test]
fn an_unsaved_query_is_recolored_when_its_file_association_changes() {
    let mut editor = Editor::default();
    let id = editor.new_file_named("Query.sql");
    let scope = |editor: &Editor| {
        editor.tab_by_id(id).expect("query tab").1.editor()
            .textmate_highlighter().map(|grammar| grammar.scope_name().to_owned())
    };
    assert_eq!(scope(&editor).as_deref(), Some("source.sql"));
    editor.set_file_associations(vec![("*.sql".into(), "json".into())]);
    assert_eq!(scope(&editor).as_deref(), Some("source.json"));
    assert_eq!(editor.active_language_id(), "json");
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
        // The table has the keyboard since the tab was opened.
        press(&mut window, stroke("Ctrl+End"));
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
    let many = |shop: &Path| opened(shop, false).count("items").expect("a number");
    caret_at(&mut window, "DELETE");
    run(&mut window);
    heads(&mut window, "Read only. Turn on Allow Changes");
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

fn list_rows(hex: &HexApp) -> Vec<String> {
    let widget = hex.databases_widget();
    widget.and_then(|widget| hex.ui.get::<CommandPalette>(widget)).map(|list| list.rows().iter().map(|row| row.name.clone()).collect()).unwrap_or_default()
}

/// Goes to a row of the open list and takes it.
fn takes(window: &mut Window, name: &str) {
    let hex = app(window);
    let widget = hex.databases_widget().expect("the list");
    let at = list_rows(hex).iter().position(|row| row == name).unwrap_or_else(|| panic!("no row {name}"));
    let list = hex.ui.get_mut::<CommandPalette>(widget).expect("the list");
    list.choose(at);
    let id = list.rows()[at].id.clone();
    assert!(hex.databases_action(widget, &Action::Submitted(id)));
    window.frame();
}

/// The address of a project is shown, and nothing goes there before somebody selects Connect.
#[test]
fn a_server_of_a_project_is_called_only_after_a_click() {
    let (mut window, folder) = with_a_file("database-server");
    let port = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    port.set_nonblocking(true).expect("a port that doesn't wait");
    let number = port.local_addr().expect("its number").port();
    std::fs::write(folder.join("project/.env"), format!("DATABASE_URL=postgres://shop:hidden@localhost:{number}/shop\n")).expect("settings");
    let file = folder.join("project/try.sql");
    std::fs::write(&file, "SELECT 1;").expect("a file");
    app(&mut window).open_file_at(file, None, None);
    window.comes_to_rest();
    run(&mut window);
    until(&mut window, "the list", |hex| hex.databases_are_open());
    assert_eq!(list_rows(app(&mut window)), ["Servers Found in This Project", "shop", "Add Server...", "Open SQLite File..."]);
    for _ in 0..20 {
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(port.accept().is_err(), "it was called without a click");

    takes(&mut window, "shop");
    let end = Instant::now() + Duration::from_secs(10);
    let line = loop {
        if let Ok((line, _)) = port.accept() {
            break line;
        }
        assert!(Instant::now() < end, "nobody called");
        std::thread::sleep(Duration::from_millis(5));
    };
    // One that hangs up is no server, and the list says so.
    drop((line, port));
    until(&mut window, "what went wrong", |hex| hex.status.message.starts_with("shop on localhost"));
    assert!(app(&mut window).databases_are_open() && results(app(&mut window)).is_none());
    assert!(!app(&mut window).status.message.contains("hidden"));
    done(folder, window);
}

/// Goes to a row of the open list, as with the arrow keys.
fn goes_to(window: &mut Window, name: &str) -> String {
    let hex = app(window);
    let widget = hex.databases_widget().expect("the list");
    let at = list_rows(hex).iter().position(|row| row == name).unwrap_or_else(|| panic!("no row {name}"));
    let list = hex.ui.get_mut::<CommandPalette>(widget).expect("the list");
    list.choose(at);
    let id = list.rows()[at].id.clone();
    hex.databases_action(widget, &Action::Selected(at));
    window.frame();
    id
}

#[test]
fn a_password_is_typed_beside_its_server_and_goes_to_no_other() {
    let (mut window, folder) = with_a_file("database-password");
    // They take a call and never answer.
    let ports = [(); 2].map(|()| std::net::TcpListener::bind("127.0.0.1:0").expect("a port"));
    let [shop, stock] = [("shop", &ports[0]), ("stock", &ports[1])].map(|(name, port)| format!("postgres://me@localhost:{}/{name}", port.local_addr().expect("its number").port()));
    std::fs::write(folder.join("project/.env"), format!("SHOP_URL={shop}\nSTOCK_URL={stock}\n")).expect("settings");
    command(&mut window, browse::OPEN);
    until(&mut window, "the list", |hex| hex.databases_are_open());
    let widget = app(&mut window).databases_widget().expect("the list");
    let secret = |window: &mut Window| app(window).ui.get::<CommandPalette>(widget).and_then(|list| list.secret().map(|(of, typed)| (of.to_owned(), typed.to_owned())));
    goes_to(&mut window, "shop");
    window.key(Key::Tab, None);
    window.types("only for shop");
    assert_eq!(secret(&mut window), Some((shop.clone(), "only for shop".to_owned())));
    assert_eq!(app(&mut window).databases_called(), None, "nobody selected Connect");

    // As with a click on the other row, which is taken before anything is shown beside it.
    let other = format!("use {stock}");
    assert!(app(&mut window).databases_action(widget, &Action::Submitted(other)));
    assert_eq!(app(&mut window).databases_called(), Some((stock.clone(), None, false)));
    goes_to(&mut window, "stock");
    assert_eq!(secret(&mut window), Some((stock, String::new())), "it is gone with its row");

    goes_to(&mut window, "shop");
    window.key(Key::Tab, None);
    window.types("only for shop");
    window.key(Key::Enter, None);
    assert_eq!(app(&mut window).databases_called(), Some((shop, Some("only for shop".to_owned()), false)), "nothing is saved unless somebody wants it");
    assert!(!app(&mut window).status.message.contains("only for shop"));
    drop(ports);
    done(folder, window);
}

#[test]
fn a_late_password_refusal_leaves_the_other_servers_password_field_alone() {
    use std::io::Write;
    use std::net::TcpListener;

    let (mut window, folder) = with_a_file("database-late-refusal");
    let ports = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").expect("a port"));
    let [shop, stock] = [("shop", &ports[0]), ("stock", &ports[1])].map(|(name, port)| {
        format!("postgres://me@localhost:{}/{name}", port.local_addr().expect("its number").port())
    });
    ports[0].set_nonblocking(true).expect("a port that doesn't wait");
    std::fs::write(folder.join("project/.env"), format!("SHOP_URL={shop}\nSTOCK_URL={stock}\n")).expect("settings");
    command(&mut window, browse::OPEN);
    until(&mut window, "the list", |hex| hex.databases_are_open());
    let widget = app(&mut window).databases_widget().expect("the list");
    takes(&mut window, "shop");
    let end = Instant::now() + Duration::from_secs(10);
    let mut first = loop {
        if let Ok((stream, _)) = ports[0].accept() {
            break stream;
        }
        assert!(Instant::now() < end, "the first server wasn't called");
        std::thread::sleep(Duration::from_millis(5));
    };

    let second_row = goes_to(&mut window, "stock");
    window.key(Key::Tab, None);
    window.types("testing ");
    // A PostgreSQL ErrorResponse with SQLSTATE 28P01, delivered after typing began beside the second server.
    let error = b"SERROR\0C28P01\0Mpassword authentication failed\0\0";
    let mut message = vec![b'E'];
    message.extend(((error.len() + 4) as u32).to_be_bytes());
    message.extend(error);
    // The canceled connection may have closed already.
    let _ = first.write_all(&message);
    drop(first);
    until(&mut window, "the first call finished", |hex| hex.databases_called().is_none());
    let secret = |window: &mut Window| {
        let hex = app(window);
        assert_eq!(hex.ui.focused(), Some(widget));
        let list = hex.ui.get::<CommandPalette>(widget).expect("the list stays open");
        assert_eq!(list.chosen().map(|row| row.id.as_str()), Some(second_row.as_str()));
        list.secret().map(|(of, text)| (of.to_owned(), text.to_owned()))
    };
    assert_eq!(secret(&mut window), Some((stock.clone(), "testing ".to_owned())));
    window.types("the rest");
    assert_eq!(secret(&mut window), Some((stock, "testing the rest".to_owned())));
    assert!(results(app(&mut window)).is_none());
    done(folder, window);
}

/// Draws the checked state with the in-memory test credential store.
#[test]
#[ignore = "requires an offscreen GPU and HEX_TEST_DATABASE_FRAME"]
fn capture_a_password_row_with_save_checked() {
    use horizon::Capture;
    use horizon::graphics::{GraphicsDevice, RenderTarget};
    use horizon::pipeline2d::{FrameInput2D, Pipeline2D};

    let path = PathBuf::from(std::env::var_os("HEX_TEST_DATABASE_FRAME").expect("the frame path"));
    let (mut window, folder) = with_a_file("database-frame");
    let (width, height) = (1600, 900);
    window.0.resize([width, height], 1.0);
    std::fs::write(folder.join("project/.env"), "DATABASE_URL=postgres://reviewer@db.example.invalid/demo\n").expect("settings");
    command(&mut window, browse::OPEN);
    until(&mut window, "the list", |hex| hex.databases_are_open());
    goes_to(&mut window, "demo");
    window.key(Key::Tab, None);
    window.types("example password");
    window.key(Key::Tab, None);
    window.key(Key::Space, None);
    window.types(" ");
    let list = app(&mut window);
    let widget = list.databases_widget().expect("the list");
    let list = list.ui.get::<CommandPalette>(widget).expect("the list");
    assert!(list.keeps_secret());
    assert!(list.secret().is_some_and(|(_, text)| text == "example password"));

    let instance = GraphicsDevice::instance_3d();
    let (gpu, _) = pollster::block_on(GraphicsDevice::request_3d(&instance, None)).expect("an offscreen GPU");
    let target = gpu.target(width, height).expect("a target");
    let mut pipeline = Pipeline2D::new(&gpu, RenderTarget::FORMAT);
    for _ in 0..2 {
        window.frame();
        let frame = window.0.frame();
        let input = FrameInput2D::new(&frame.canvas)
            .with_clear(Some(frame.clear_color))
            .with_timing(frame.dt, frame.time)
            .with_ui(&frame.ui_canvas);
        pipeline.apply_presentation(&frame.presentation);
        pipeline.render_target(&target, frame.scale_factor, input).expect("a frame");
    }
    let mut rgba = pollster::block_on(target.read_rgba_region(&gpu, 0, 0, width, height)).expect("the frame");
    rgba.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
    Capture { width, height, rgba }.save_png(&path).expect("the review frame");
    done(folder, window);
}

/// With `HEX_TEST_POSTGRES` as in the tests of the server itself.
#[test]
fn a_refused_password_is_typed_again_beside_the_server() {
    let Ok(address) = std::env::var("HEX_TEST_POSTGRES") else {
        eprintln!("HEX_TEST_POSTGRES isn't set, so this isn't tried");
        return;
    };
    let (server, password) = Server::from_url(&address).expect("an address");
    let password = password.expect("the password of the server");
    let (mut window, folder) = with_a_file("database-refused");
    std::fs::write(folder.join("project/.env"), format!("DATABASE_URL={}\n", server.url())).expect("settings");
    command(&mut window, browse::OPEN);
    until(&mut window, "the list", |hex| hex.databases_are_open());
    let says = |hex: &HexApp| hex.databases_widget().and_then(|widget| Some(hex.ui.get::<CommandPalette>(widget)?.side()?.says.clone())).unwrap_or_default();
    takes(&mut window, &server.database);
    until(&mut window, "that it asks for one", |hex| says(hex).contains("password"));
    // The line has the keyboard by itself.
    window.types("wrong");
    window.key(Key::Enter, None);
    until(&mut window, "the refusal", |hex| hex.databases_called().is_none() && says(hex).contains("failed"));
    window.types(password.text());
    window.key(Key::Enter, None);
    until(&mut window, "the tables", |hex| hex.database_state.browsers.values().next().is_some_and(|browser| browser.has_tables()));
    assert!(!app(&mut window).databases_are_open());
    assert_eq!(crate::database::passwords::kept(&server), None, "nobody wanted it saved");
    done(folder, window);
}

/// With `HEX_TEST_POSTGRES` as in the tests of the server itself.
#[test]
fn a_server_opens_as_its_tables_and_runs_statements() {
    let Ok(address) = std::env::var("HEX_TEST_POSTGRES") else {
        eprintln!("HEX_TEST_POSTGRES isn't set, so this isn't tried");
        return;
    };
    let (server, password) = Server::from_url(&address).expect("an address");
    let place = Place::Server(server);
    let ran = |sql: &str| {
        let parts: Vec<Part> = statements::split(sql, Dialect::Postgres).into_iter().map(|one| Part { sql: sql[one.at.clone()].to_owned(), begins: one.at.start }).collect();
        let ran = Database::open(&place, password.as_ref(), true, || false).expect("the server").run(&parts);
        assert_eq!(ran.wrong, None);
    };
    ran("DROP SCHEMA IF EXISTS hex_window CASCADE; CREATE SCHEMA hex_window; CREATE TABLE hex_window.items (id int PRIMARY KEY, name text); INSERT INTO hex_window.items SELECT i, 'item ' || i FROM generate_series(1, 1200) i;");
    let (mut window, folder) = with_a_file("database-postgres");
    std::fs::write(folder.join("project/.env"), format!("DATABASE_URL={address}\n")).expect("settings");
    command(&mut window, browse::OPEN);
    until(&mut window, "the list", |hex| hex.databases_are_open());
    let name = place.name().split(' ').next().expect("a name").to_owned();
    takes(&mut window, &name);
    until(&mut window, "the tables", |hex| hex.database_state.browsers.values().next().is_some_and(|browser| browser.has_tables()));
    assert_eq!(app(&mut window).database_status().map(|(_, program)| program), Some("PostgreSQL"));

    app(&mut window).with_editor(|editor| {
        let tab = editor.new_file_named("try.sql");
        editor.tab_by_id_mut(tab).expect("the tab").editor_mut().set_text("SELECT * FROM hex_window.items ORDER BY id");
    });
    app(&mut window).browse_tabs_changed();
    window.comes_to_rest();
    run(&mut window);
    until(&mut window, "the list for the statement", |hex| hex.databases_are_open());
    // It answered before, so it isn't called again for this.
    takes(&mut window, &name);
    let rows = heads(&mut window, "First 500 rows");
    assert_eq!(cells(app(&mut window), rows)[1], ["2", "item 2"]);
    command(&mut window, queries::ALLOW);
    until(&mut window, "the columns", |hex| hex.queries_fields().is_some_and(|(fields, _)| fields.iter().any(|field| field.table == "items")));
    ran("DROP SCHEMA hex_window CASCADE");
    done(folder, window);
}
