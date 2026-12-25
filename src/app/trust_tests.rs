//! What can run code of a folder waits until that folder is trusted, and goes on by itself after a yes.

use std::fs;
use std::path::Path;

use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::tools::lifecycle::{DocumentLifecycleOutcome, ServerSelection};

const YES: &str = "debug.trust_workspace_and_run";

fn waits(window: &mut Window) -> bool {
    app(window).tools_state.after_trust.is_some()
}

fn server_is_trusted(window: &mut Window, file: &Path) -> bool {
    match app(window).tools.select_server_for_document(file, None) {
        ServerSelection::Selected { trusted, .. } => trusted,
        other => panic!("no server for {}: {other:?}", file.display()),
    }
}

#[test]
fn a_language_server_starts_only_where_the_folder_is_trusted() {
    let (mut window, folder) = with_a_file("trust-server");
    let file = folder.join("project/main.rs");
    let elsewhere = folder.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("Cargo.toml"), "[package]\nname = \"other\"\nversion = \"0.1.0\"\n").unwrap();
    fs::write(elsewhere.join("lib.rs"), "").unwrap();
    assert!(!server_is_trusted(&mut window, &file));
    let outcome = app(&mut window).tools.on_document_opened(&file, Vec::new, None, true);
    assert!(!matches!(outcome, DocumentLifecycleOutcome::Started { .. }), "{outcome:?}");

    app(&mut window).tools.trust_workspace(true);
    assert!(server_is_trusted(&mut window, &file));
    // The yes was for the open folder alone.
    assert!(!server_is_trusted(&mut window, &elsewhere.join("lib.rs")));
    app(&mut window).tools.trust_workspace(false);
    assert!(!server_is_trusted(&mut window, &file));
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_test_run_waits_for_the_yes_and_then_goes_on() {
    let (mut window, folder) = with_a_file("trust-tests");
    let project = folder.join("project");
    assert!(!waits(&mut window));
    app(&mut window).testing_run_command("test.run_all");
    assert!(waits(&mut window));
    assert!(!app(&mut window).tools.policy.trusts(&project));
    // Asked again it is still one question.
    app(&mut window).testing_run_command("test.run_all");
    assert!(waits(&mut window));

    app(&mut window).tools_handle_command(YES);
    assert!(app(&mut window).tools.policy.trusts(&project));
    assert!(!waits(&mut window));
    app(&mut window).testing_run_command("test.run_all");
    assert!(!waits(&mut window));
    let _ = fs::remove_dir_all(&folder);
}
