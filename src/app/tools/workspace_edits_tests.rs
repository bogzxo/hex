//! Renames and other edits of language servers that reach further than the file in front, and what servers ask.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon_tooling::lsp_features::parse_workspace_edit;
use horizon_tooling::{Answer, PositionEncodingKind, WorkspaceEdit, file_uri};
use serde_json::{Value, json};

use super::sessions::IntelligenceRefusal;
use super::workspace_edits::Edited;
use crate::app::shortcut_tests::{TEXT, app, with_a_file};
use crate::app::typing_tests::Window;
use crate::tools::lsp::{LspCompleted, LspRequestKind, RequestId, ServerOverPipes};
use crate::workspace::ExplorerPanel;

/// A window with `main.rs` in front, and other files of its project that aren't open.
fn with_files(name: &str, files: &[(&str, &str)]) -> (Window, PathBuf) {
    let (window, folder) = with_a_file(name);
    let project = folder.join("project");
    for (name, text) in files {
        fs::write(project.join(name), text).expect("a file");
    }
    (window, project)
}

fn uri(path: &Path) -> String {
    file_uri(&path.to_string_lossy())
}

/// `text` in place of what stands in `line` from one column to the other.
fn put(line: u32, from: u32, to: u32, text: &str) -> Value {
    let at = |character: u32| json!({ "line": line, "character": character });
    json!({ "range": { "start": at(from), "end": at(to) }, "newText": text })
}

fn text_in(path: &Path, edit: &Value) -> Value {
    json!({ "textDocument": { "uri": uri(path), "version": null }, "edits": [edit] })
}

fn create(path: &Path) -> Value {
    json!({ "kind": "create", "uri": uri(path) })
}

fn rename(from: &Path, to: &Path) -> Value {
    json!({ "kind": "rename", "oldUri": uri(from), "newUri": uri(to) })
}

fn delete(path: &Path) -> Value {
    json!({ "kind": "delete", "uri": uri(path) })
}

fn edit_of(steps: &[Value]) -> WorkspaceEdit {
    parse_workspace_edit(&json!({ "documentChanges": steps }))
}

fn apply(window: &mut Window, steps: &[Value]) -> Result<Edited, IntelligenceRefusal> {
    app(window).tools_apply_workspace_edit(&edit_of(steps), PositionEncodingKind::Utf16)
}

/// The text of a file that is open.
fn text_of(window: &mut Window, path: &Path) -> Option<String> {
    let app = app(window);
    let text = app.with_editor(|editor| {
        let index = editor.index_of_path(path)?;
        Some(editor.tab(index)?.document().text())
    });
    app.mount_active_editor();
    text
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("the file")
}

#[test]
fn a_rename_reaches_files_that_are_not_open_and_is_undone_as_a_whole() {
    let old = "fn two() {}\n";
    let (mut window, project) = with_files("edit-closed", &[("other.rs", old)]);
    let (main, other) = (project.join("main.rs"), project.join("other.rs"));
    let rename = |window: &mut Window| {
        let edit = edit_of(&[text_in(&main, &put(2, 4, 7, "second")), text_in(&other, &put(0, 3, 6, "second"))]);
        let answer = Answer::Rename(Some(edit));
        let (id, kind, path) = (RequestId::next(), LspRequestKind::Rename, Some(main.clone()));
        app(window).tools_handle_lsp_response(LspCompleted { id, server_key: String::new(), path, kind, answer });
        window.frame();
        assert_eq!(text_of(window, &main), Some(TEXT.replace("two", "second")));
        assert_eq!(text_of(window, &other).as_deref(), Some("fn second() {}\n"));
    };
    rename(&mut window);
    assert_eq!(read(&other), old, "nothing changes on the disk unseen");
    assert_eq!(app(&mut window).editor.active_path(), Some(main.as_path()));
    let said = "Renamed 2 places in 2 files. 1 file was opened and has unsaved changes.";
    assert_eq!(app(&mut window).shell_cards(), [said]);

    app(&mut window).shell_press_card(Some("Undo"));
    window.frame();
    assert_eq!(window.text(), TEXT);
    assert_eq!(text_of(&mut window, &other), None, "it was only open for that");

    // Whoever goes on writing keeps what they wrote.
    rename(&mut window);
    window.types("x");
    let written = window.text();
    app(&mut window).shell_press_card(Some("Undo"));
    window.frame();
    assert_eq!(window.text(), written);
    let said = app(&mut window).status_info().message.clone();
    assert!(said.contains("changed or closed since"), "{said}");
}

#[test]
fn an_edit_that_does_not_fit_leaves_everything_as_it_was() {
    let (mut window, project) = with_files("edit-unfit", &[("other.rs", "one\n")]);
    let [main, other, new, moved] = ["main.rs", "other.rs", "new.rs", "moved.rs"].map(|name| project.join(name));
    let steps = [
        create(&new),
        text_in(&new, &put(0, 0, 0, "mod moved;\n")),
        text_in(&main, &put(0, 3, 7, "start")),
        rename(&other, &moved),
        text_in(&moved, &put(40, 0, 0, "there is no such line")),
    ];
    let refusal = apply(&mut window, &steps).expect_err("the last step doesn't fit").to_string();
    window.frame();
    assert!(refusal.contains("moved.rs"), "{refusal}");
    assert_eq!(window.text(), TEXT);
    assert_eq!(read(&other), "one\n");
    assert!(!new.exists() && !moved.exists());
    assert_eq!(app(&mut window).editor.tab_count(), 1);
}

#[test]
fn files_are_made_renamed_and_deleted_and_never_replaced() {
    let files = [("old.rs", "old\n"), ("gone.rs", "gone\n"), ("kept.rs", "kept\n")];
    let (mut window, project) = with_files("edit-files", &files);
    let place = |name: &str| project.join(name);
    let (old, gone, kept, new, renamed) = (place("old.rs"), place("gone.rs"), place("kept.rs"), place("new.rs"), place("Old.rs"));
    let renamed_to = place("renamed.rs");
    app(&mut window).open_file_at(old.clone(), None, None);
    window.frame();
    let mut skipped = create(&kept);
    skipped["options"] = json!({ "ignoreIfExists": true });
    let steps = [create(&new), text_in(&new, &put(0, 0, 0, "new\n")), rename(&old, &renamed_to), delete(&gone), skipped];
    let edited = apply(&mut window, &steps).expect("all of it can be done");
    window.frame();
    assert_eq!(text_of(&mut window, &new).as_deref(), Some("new\n"));
    assert_eq!(app(&mut window).editor.active_path(), Some(renamed_to.as_path()), "its tab goes along");
    assert_eq!([&new, &renamed_to, &old, &gone].map(|path| path.exists()), [true, true, false, false]);
    assert_eq!(read(&kept), "kept\n");

    app(&mut window).tools_say_edited("Moved".to_owned(), edited);
    window.frame();
    let said = "Moved. 3 files were created, renamed or deleted. 1 file was opened and has unsaved changes.";
    assert_eq!(app(&mut window).shell_cards(), [said]);
    app(&mut window).shell_press_card(Some("Undo"));
    window.frame();
    assert_eq!([&old, &gone].map(|path| read(path)), ["old\n", "gone\n"]);
    assert!(!new.exists() && !renamed_to.exists());

    // Windows and macOS find the file under the new name already.
    apply(&mut window, &[rename(&old, &renamed)]).expect("only the case of a letter changes");
    let names = fs::read_dir(&project).expect("the folder").map(|entry| entry.expect("a file").file_name());
    let names: Vec<_> = names.collect();
    assert!(names.contains(&"Old.rs".into()) && !names.contains(&"old.rs".into()), "{names:?}");

    let mut whole = delete(&project);
    whole["options"] = json!({ "recursive": true });
    let mut replaced = create(&kept);
    replaced["options"] = json!({ "overwrite": true });
    let outside = project.parent().expect("a folder").join("outside.rs");
    let up = project.join("..").join("outside.rs");
    for (step, why) in [
        (create(&kept), "kept.rs already exists"),
        (replaced, "kept.rs already exists"),
        (rename(&renamed, &kept), "kept.rs already exists"),
        (create(&outside), "is outside of the open folders"),
        (create(&up), "is outside of the open folders"),
        (delete(&project), "folder not empty"),
        (whole, "a workspace folder can't be deleted"),
    ] {
        let refusal = apply(&mut window, std::slice::from_ref(&step)).expect_err(why).to_string();
        assert!(refusal.contains(why), "{refusal}");
    }
    assert_eq!(read(&kept), "kept\n");
    assert!(!outside.exists());

    window.click(800.0, 300.0);
    window.types("x");
    let refusal = apply(&mut window, &[delete(&renamed)]).expect_err("it has unsaved text").to_string();
    assert!(refusal.contains("unsaved changes"), "{refusal}");
    assert!(renamed.exists());
}

/// Gives a file another name the way the file tree does.
fn rename_in_tree(window: &mut Window, path: &Path, name: &str) {
    let app = app(window);
    let tree = app.explorer_panel.expect("the file tree");
    let events = app.with_sidebar_ui(|ui| {
        let tree = ui.get_mut::<ExplorerPanel>(tree)?;
        tree.workspace_mut().rename_to(path, name).expect("it has another name");
        Some(tree.take_events())
    });
    app.workspace_handle_events(events.flatten().expect("the file tree"));
}

fn frames_until(window: &mut Window, is_so: impl Fn(&mut Window) -> bool) {
    let start = Instant::now();
    while !is_so(window) {
        assert!(start.elapsed() < Duration::from_secs(20), "{}", app(window).status.message);
        window.frame();
    }
}

#[test]
fn a_new_name_in_the_file_tree_reaches_the_other_files() {
    let two = "fn two() {}\n";
    let (mut window, project) = with_files("file-renamed", &[("named.rs", two)]);
    let (main, old, new) = (project.join("main.rs"), project.join("named.rs"), project.join("named-again.rs"));
    let lines = TEXT.split('\n').map(str::to_owned).collect();
    let server = app(&mut window).tools.lsp.open_over_pipes(&main, lines);
    assert_eq!(server.text(), TEXT);

    app(&mut window).shell_clear_cards_test();
    rename_in_tree(&mut window, &old, "named-again.rs");
    // The file has its name at once, whatever the server does.
    assert!(new.exists() && !old.exists());
    let changed = format!("renamed {TEXT}");
    frames_until(&mut window, |window| text_of(window, &main).as_deref() == Some(&changed));
    assert_eq!(text_of(&mut window, &new).as_deref(), Some("renamed fn two() {}\n"), "by its new name");
    assert_eq!(fs::read_to_string(&new).expect("the file"), two, "nothing changes on the disk unseen");
    let cards = app(&mut window).shell_cards();
    assert!(cards.iter().any(|card| card.contains("References updated in 2 places in 2 files.")), "{cards:?}");
    app(&mut window).tools_undo_workspace_edit();
    assert_eq!(text_of(&mut window, &main).as_deref(), Some(TEXT));
    assert!(new.exists());

    // Somebody writes before the answer is there.
    window.click(800.0, 300.0);
    let answer = server.hold_back();
    rename_in_tree(&mut window, &new, "named-last.rs");
    window.types("x");
    let written = text_of(&mut window, &main);
    drop(answer);
    frames_until(&mut window, |window| app(window).status.message.contains("changed during the rename"));
    assert_eq!(text_of(&mut window, &main), written);

    // The server only wants to know of files with certain names.
    let waiting = |window: &mut Window| app(window).tools_state.intelligence.renamed_files.len();
    let answer = server.hold_back();
    rename_in_tree(&mut window, &project.join("named-last.rs"), "other.rs");
    assert_eq!(waiting(&mut window), 1);
    rename_in_tree(&mut window, &project.join("other.rs"), "last.rs");
    assert_eq!(waiting(&mut window), 1);
    drop(answer);
}

/// What the server gets for an answer.
fn answer(window: &mut Window, server: &ServerOverPipes) -> Value {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        window.frame();
        if let Some(heard) = server.heard() {
            return serde_json::from_str(&heard).expect("an answer");
        }
    }
    panic!("the server waits for an answer");
}

#[test]
fn what_a_server_asks_for_is_done_and_answered() {
    let (mut window, project) = with_files("edit-asked", &[("other.rs", "fn two() {}\n")]);
    let (main, other) = (project.join("main.rs"), project.join("other.rs"));
    let lines = TEXT.split('\n').map(str::to_owned).collect();
    let server = app(&mut window).tools.lsp.open_over_pipes(&main, lines);
    assert_eq!(server.text(), TEXT);
    let key = app(&mut window).tools.lsp.server_key_of_document(&main).expect("its server");
    let ask = |window: &mut Window, method: &str, params: Value| {
        let command = json!({ "title": "Ask", "command": "ask", "arguments": [method, params] });
        app(window).tools.lsp.execute_command(&key, &command).expect("a server that carries out commands");
    };

    let edit = |edit: Value| json!({ "label": "Tidy", "edit": { "documentChanges": [text_in(&other, &edit)] } });
    ask(&mut window, "workspace/applyEdit", edit(put(0, 3, 6, "second")));
    assert_eq!(answer(&mut window, &server), json!({ "applied": true }));
    assert_eq!(text_of(&mut window, &other).as_deref(), Some("fn second() {}\n"));
    ask(&mut window, "workspace/applyEdit", edit(put(40, 0, 0, "there is no such line")));
    let refused = answer(&mut window, &server);
    assert_eq!(refused["applied"], json!(false));
    assert!(refused["failureReason"].as_str().is_some_and(|why| why.contains("other.rs")), "{refused}");

    let question = json!({ "type": 3, "message": "Fetch it?", "actions": [{ "title": "Yes" }, { "title": "No" }] });
    let is_asked = |window: &mut Window| {
        app(window).shell_clear_cards_test();
        ask(window, "window/showMessageRequest", question.clone());
        let start = Instant::now();
        while !app(window).shell_cards().iter().any(|card| card.contains("Fetch it?")) {
            assert!(start.elapsed() < Duration::from_secs(20), "the question isn't asked");
            window.frame();
        }
    };
    is_asked(&mut window);
    app(&mut window).shell_press_card(Some("Yes"));
    assert_eq!(answer(&mut window, &server), json!({ "title": "Yes" }));
    is_asked(&mut window);
    app(&mut window).shell_press_card(None);
    assert_eq!(answer(&mut window, &server), Value::Null);
    is_asked(&mut window);
    app(&mut window).tools.lsp.stop_server(&key);
    window.frame();
    assert_eq!(app(&mut window).shell_cards(), Vec::<String>::new(), "nobody waits for the answer any more");
}
