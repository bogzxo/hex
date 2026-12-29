//! What can run code of a folder waits until that folder is trusted, and goes on by itself after a yes.

use std::fs;
use std::path::Path;

use horizon_ui::panels::StatusBar;

use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::tools::lifecycle::{DocumentLifecycleOutcome, MissingServerNotice, ServerSelection};
use crate::tools::{Checked, Help};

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

/// Nobody may close Hex in order any more after that.
#[test]
fn a_yes_and_what_is_taken_back_are_in_the_file_at_once() {
    let (mut window, folder) = with_a_file("trust-kept");
    let there = || {
        let files = fs::read_dir(folder.join("data")).expect("the data folder").flatten().map(|file| file.path());
        files.filter(|file| file.is_file()).any(|file| fs::read_to_string(file).is_ok_and(|text| text.contains("trusted")))
    };
    assert!(!there());
    app(&mut window).tools_handle_command("tools.trust_workspace");
    assert!(app(&mut window).tools.is_workspace_trusted() && there());
    app(&mut window).tools_handle_command("tools.untrust_workspace");
    assert!(!app(&mut window).tools.is_workspace_trusted() && !there());
    let _ = fs::remove_dir_all(&folder);
}

/// The list of problems offered to set up a server that is there and only waits for a yes. The status bar says the same.
#[test]
fn a_file_whose_server_waits_for_trust_is_helped_with_trust() {
    let (mut window, folder) = with_a_file("trust-checked");
    let file = folder.join("project/main.rs");
    let notice = MissingServerNotice {
        path: file.clone(),
        server_name: "rust".to_owned(),
        language_id: "rust".to_owned(),
        command: "rust-analyzer".to_owned(),
        message: String::new(),
        install_hint: None,
        can_quiet: false,
        needs_trust: true,
        failure: None,
    };
    app(&mut window).tools.note_opened(&file, &DocumentLifecycleOutcome::NeedsTrust { notice });
    window.comes_to_rest();
    let hex = app(&mut window);
    let Checked::No { why, helps } = hex.checked().clone() else { panic!("{:?}", hex.checked()) };
    assert_eq!((why.as_str(), helps), ("The Rust language server is blocked until you trust this folder", Some(Help::Trust)));
    let bar = hex.ui.get::<StatusBar>(hex.status_bar.expect("a status bar")).expect("the status bar");
    let item = &bar.items()[hex.status_slots.diagnostics];
    assert_eq!(item.text, "Not checked");
    assert!(item.tooltip.starts_with(&why), "{}", item.tooltip);

    assert!(!waits(&mut window));
    app(&mut window).dispatch(AppAction::RunCommand("tools.start_language_server".to_owned()));
    window.frame();
    assert!(waits(&mut window), "the button asks with a card");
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
