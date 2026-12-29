//! Branches, tags and a merge that stops, in a real window with a real repository in a scratch folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use horizon::ui::Action;
use horizon::ui::controls::{Tool, ToolShape};
use horizon::ui::dialogs::Dialog;
use horizon_input::Key;
use horizon_ui::compare::CompareLook;
use horizon_ui::rich_text::RichText;

use crate::HexApp;
use crate::app::shortcut_tests::{app, list_answers, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::editor::EditorTab;
use crate::vcs::test_repository::make;
use crate::vcs::{
    GitGraphCommit, GitOperation, MergeConflictView, NameFor, Notice, NoticeKind, RefKind, RepositoryState, SectionKind, SourceControlAction, commit_row_menu,
};

fn git(folder: &Path, arguments: &[&str]) -> String {
    let nowhere = folder.join("no-such-config");
    let mut command = std::process::Command::new("git");
    command.arg("-C").arg(folder).args(arguments).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", nowhere);
    let said = command.output().expect("git runs");
    assert!(said.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&said.stderr));
    String::from_utf8_lossy(&said.stdout).trim().to_owned()
}

fn commit(project: &Path, text: &str, message: &str) {
    fs::write(project.join("main.rs"), text).unwrap();
    git(project, &["add", "-A"]);
    git(project, &["commit", "-q", "-m", message]);
}

/// A window on a repository where `other` has changed the line that `main` has changed too.
fn with_branches(name: &str) -> (Window, PathBuf, PathBuf) {
    let (mut window, folder) = with_a_file(name);
    let project = folder.join("project");
    make(&project, &[
        ("main", "one", &[("main.rs", "one\n")]),
        ("other", "theirs", &[("main.rs", "theirs\n")]),
        ("main", "ours", &[("main.rs", "ours\n")]),
    ]);
    app(&mut window).vcs_attach(vec![project.clone()]);
    until(&mut window, |app| state(app, |repo| repo.status.is_some()));
    (window, folder, project)
}

fn state(app: &HexApp, is: impl Fn(&RepositoryState) -> bool) -> bool {
    app.vcs.borrow().repositories().first().is_some_and(is)
}

fn until(window: &mut Window, done: impl Fn(&mut HexApp) -> bool) {
    // Less than what nextest gives a test, so that it can still say what it waited for.
    let end = Instant::now() + Duration::from_secs(45);
    while !done(app(window)) {
        assert!(Instant::now() < end, "it takes too long, {:?}", app(window).status_info().message);
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
}

fn is_on(window: &mut Window, branch: &str) {
    until(window, |app| state(app, |repo| repo.status.as_ref().and_then(|status| status.branch.as_deref()) == Some(branch)));
}

/// Picks the first row that this finds.
fn picks(window: &mut Window, command: &str, typed: &str) {
    assert!(app(window).vcs_run_command(command));
    until(window, |app| app.dawn_picker_open());
    window.types(typed);
    window.key(Key::Enter, None);
    window.frame();
}

fn answers(window: &mut Window, button: &str) {
    until(window, |app| app.vcs_state.offer.is_some());
    let app = app(window);
    let widget = app.vcs_state.offer.as_ref().unwrap().widget;
    assert!(app.vcs_offer_answered(widget, &Action::Submitted(button.to_owned())));
}

#[test]
fn github_is_asked_only_about_a_trusted_folder_whose_repository_is_known() {
    let (mut window, folder, project) = with_branches("github");
    let hex = app(&mut window);
    assert!(!hex.vcs_may_ask_github(&project));
    assert_eq!(hex.vcs_ci_status_item(), "");
    hex.tools.trust_workspace(true);
    assert!(hex.vcs_may_ask_github(&project));
    // The repository around it is another one.
    assert!(!hex.vcs_may_ask_github(&folder));

    // A setting that Hex doesn't know is a question of its own, whatever the folder is.
    git(&project, &["config", "hexs.own", "test"]);
    hex.vcs.borrow_mut().request_refresh(project.clone());
    until(&mut window, |app| state(app, |repo| repo.asks.is_some()));
    assert!(!app(&mut window).vcs_may_ask_github(&project));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Its file was still open when Source Control was told that the folder is gone, so the branch stayed in the status bar.
#[test]
fn a_closed_folder_takes_its_branch_along() {
    let (mut window, folder, project) = with_branches("closed-folder");
    app(&mut window).dispatch(AppAction::OpenFolder(project.clone()));
    app(&mut window).dispatch(AppAction::OpenFile(project.join("main.rs")));
    is_on(&mut window, "main");
    assert!(app(&mut window).workspace_close());
    assert!(app(&mut window).editor.is_empty(), "its file goes too");
    assert!(app(&mut window).vcs.borrow().repositories().is_empty(), "and its repository at once");

    // The look at the disk that was asked for before doesn't bring it back.
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
    assert!(app(&mut window).vcs.borrow().repositories().is_empty());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn changes_are_staged_committed_and_discarded_from_the_palette() {
    let (mut window, folder, project) = with_branches("palette");
    let main = project.join("main.rs");
    let run = |window: &mut Window, id: &str| {
        assert!(app(window).vcs_run_command(id));
        window.frame();
        app(window).status_info().message.clone()
    };
    // Waits until Hex knows of so many staged files and of so many with other changes.
    let knows = |window: &mut Window, staged: usize, others: usize| {
        app(window).vcs.borrow_mut().request_refresh(project.clone());
        until(window, |app| {
            let files = |kind| app.vcs.borrow().paths_in(&project, kind, None).len();
            (files(SectionKind::Staged), files(SectionKind::Changes)) == (staged, others)
        });
    };
    let last = || git(&project, &["log", "-1", "--format=%s"]);
    // The tab takes the text of a file that changed on disk at some time, and says so where the next message is expected.
    let reads = |window: &mut Window, whole: &str| {
        until(window, |app| {
            let tab = app.editor.active_tab().expect("main.rs").id();
            app.documents_read_text(tab, |text| text.text() == whole) == Some(true)
        });
    };
    // The repository was made after the tab was opened.
    reads(&mut window, "ours\n");
    assert_eq!(run(&mut window, "vcs.stage_all"), "No unstaged changes");
    assert_eq!(run(&mut window, "vcs.open_changes"), "No changes in main.rs");

    fs::write(&main, "changed\n").unwrap();
    fs::write(project.join("new.rs"), "new\n").unwrap();
    knows(&mut window, 0, 2);
    reads(&mut window, "changed\n");
    assert_eq!(run(&mut window, "vcs.stage_file"), "Staged main.rs");
    knows(&mut window, 1, 1);
    assert_eq!(run(&mut window, "vcs.stage_file"), "No unstaged changes in main.rs");
    assert_eq!(run(&mut window, "vcs.unstage_all"), "Unstaged 1 file");
    knows(&mut window, 0, 2);

    // Without a message the caret goes to where it is typed.
    run(&mut window, "vcs.commit");
    window.types("from the palette");
    until(&mut window, |app| app.vcs.borrow().commit_draft_for(&project) == "from the palette");
    run(&mut window, "vcs.commit");
    answers(&mut window, "Commit All");
    until(&mut window, |_| last() == "from the palette");
    knows(&mut window, 0, 0);

    fs::write(&main, "lost\n").unwrap();
    knows(&mut window, 0, 1);
    run(&mut window, "vcs.discard_file");
    assert_eq!(fs::read_to_string(&main).unwrap(), "lost\n", "it asks first");
    answers(&mut window, "Discard");
    until(&mut window, |_| fs::read_to_string(&main).is_ok_and(|text| text == "changed\n"));
    fs::write(&main, "shown\n").unwrap();
    knows(&mut window, 0, 1);
    run(&mut window, "vcs.open_changes");
    until(&mut window, |app| app.editor.active_tab().is_some_and(crate::editor::EditorTab::is_diff));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_branch_is_picked_made_and_renamed() {
    let (mut window, folder, project) = with_branches("branches");
    assert!(app(&mut window).vcs_run_command("vcs.switch_branch"));
    until(&mut window, |app| app.dawn_picker_open());
    assert_eq!(app(&mut window).dawn_picker().hint(), "Select a branch or tag to switch to");
    let read = |app: &HexApp| app.vcs.borrow().repositories().first().map(|repo| [repo.branches_serial, repo.tags_serial]);
    let before = read(app(&mut window));
    window.types("other");
    window.key(Key::Enter, None);
    window.frame();
    is_on(&mut window, "other");
    assert_eq!(read(app(&mut window)), before, "the next list reads them, so a switch doesn't have to");
    assert_eq!(fs::read_to_string(project.join("main.rs")).unwrap(), "theirs\n");

    // The first row makes a new one, and git takes no spaces.
    picks(&mut window, "vcs.switch_branch", "New Branch");
    until(&mut window, |app| app.terminal_prompt_open());
    window.types("my new one");
    window.key(Key::Enter, None);
    is_on(&mut window, "my-new-one");

    assert!(app(&mut window).vcs_run_command("vcs.rename_branch"));
    window.frame();
    window.types("er");
    window.key(Key::Enter, None);
    is_on(&mut window, "my-new-oneer");
    assert_eq!(git(&project, &["branch", "--format=%(refname:short)"]), "main\nmy-new-oneer\nother");

    // The command in the palette asks for the name too, though the palette has the keyboard while it runs.
    app(&mut window).dispatch(AppAction::ToggleCommandPalette);
    window.frame();
    window.types("Git: New Branch");
    list_answers(&mut window);
    window.key(Key::Enter, None);
    until(&mut window, |app| app.terminal_prompt_open());
    window.types("one more");
    window.key(Key::Enter, None);
    is_on(&mut window, "one-more");

    // Git may need a while, and until then it is said.
    let vcs = Rc::clone(&app(&mut window).vcs);
    vcs.borrow_mut().switch_branch(project.clone(), "main".to_owned(), RefKind::Branch);
    let said = vcs.borrow().last_notice().cloned().expect("a notice");
    assert_eq!(said, Notice { text: "Switching to main...".to_owned(), kind: NoticeKind::UnderWay }, "it hasn't worked yet");
    is_on(&mut window, "main");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn what_git_refuses_comes_with_a_way_to_go_on() {
    let (mut window, folder, project) = with_branches("refused");
    fs::write(project.join("main.rs"), "not committed\n").unwrap();
    picks(&mut window, "vcs.switch_branch", "other");
    until(&mut window, |app| app.vcs_state.offer.is_some());
    window.frame();
    // The card says it all, so nothing says it once more beside it.
    let cards = app(&mut window).shell_cards();
    assert!(!cards.iter().any(|card| card.contains("switch to other")), "{cards:?}");
    let hex = app(&mut window);
    let offer = hex.vcs_state.offer.as_ref().unwrap();
    let (card, about) = (offer.widget, offer.about.as_ref().unwrap().0);
    let dialog = hex.ui.get::<Dialog>(card).unwrap();
    assert_eq!(dialog.heading(), "Can't switch to other");
    assert_eq!(dialog.message(), "This file has uncommitted changes. Switching would overwrite them.");
    let said = |hex: &HexApp| hex.ui.get::<RichText>(about).unwrap().plain_text();
    assert_eq!(said(hex), "main.rs\nShow Details");
    assert!(hex.vcs_offer_answered(about, &Action::Custom("details".to_owned())));
    assert!(said(hex).contains("Aborting"), "{}", said(hex));
    assert!(hex.vcs_offer_answered(about, &Action::Custom("details".to_owned())));
    assert_eq!(said(hex), "main.rs\nShow Details");
    // The file leads to its changes.
    assert!(hex.vcs_offer_answered(about, &Action::Custom("file:0".to_owned())));
    assert!(hex.vcs_state.offer.is_none());
    until(&mut window, |app| {
        let is_diff = app.with_editor(|ed| ed.active_tab().is_some_and(|tab| tab.is_diff()));
        app.mount_active_editor();
        is_diff
    });
    picks(&mut window, "vcs.switch_branch", "other");
    answers(&mut window, "Stash and Switch");
    is_on(&mut window, "other");
    assert_eq!(git(&project, &["stash", "list"]).lines().count(), 1, "nothing is lost");

    picks(&mut window, "vcs.delete_branch", "main");
    answers(&mut window, "Cancel");
    assert_eq!(git(&project, &["branch", "--list", "main"]), "main", "its commit is nowhere else");
    picks(&mut window, "vcs.delete_branch", "main");
    answers(&mut window, "Force Delete Branch");
    until(&mut window, |app| app.status_info().message.contains("Branch deleted: main"));
    assert_eq!(git(&project, &["branch", "--list", "main"]), "");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn changes_that_go_along_and_do_not_fit_stay_in_a_stash_that_the_card_names() {
    let (mut window, folder, project) = with_branches("along");
    fs::write(project.join("new.rs"), "new\n").unwrap();
    fs::write(project.join("main.rs"), "mine\n").unwrap();
    picks(&mut window, "vcs.switch_branch", "other");
    answers(&mut window, "Switch with Changes");
    // The line is another one there, so they don't fit.
    until(&mut window, |app| app.vcs_state.offer.is_some());
    let failure = app(&mut window).vcs.borrow().last_failure().cloned().unwrap();
    assert!(failure.why.starts_with("Your changes are in stash@{0} \"Stashed by Hex to switch to other\""), "{}", failure.why);
    assert_eq!(failure.actions.len(), 1, "a second stash is not offered, {:?}", failure.actions);
    assert_eq!(git(&project, &["show", "stash@{0}:main.rs"]), "mine");
    assert_eq!(git(&project, &["show", "stash@{0}^3:new.rs"]), "new");
    answers(&mut window, "Show Stash");
    let end = Instant::now() + Duration::from_secs(60);
    while !window.text().starts_with("stash@{0}\n") {
        assert!(Instant::now() < end, "the stash is not shown");
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }

    // Started from the panel, the card comes too.
    git(&project, &["reset", "-q", "--hard"]);
    git(&project, &["clean", "-q", "-f"]);
    fs::write(project.join("main.rs"), "mine again\n").unwrap();
    let action = SourceControlAction::StashAndSwitch { repo: project.clone(), name: "main".to_owned(), kind: RefKind::Branch, brings: true };
    app(&mut window).vcs.borrow_mut().dispatch(action);
    answers(&mut window, "Close");
    assert_eq!(git(&project, &["stash", "list"]).lines().count(), 2);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn changes_that_fit_come_along() {
    let (mut window, folder, project) = with_branches("fits");
    fs::write(project.join("other.rs"), "one\n").unwrap();
    git(&project, &["add", "-A"]);
    let action = SourceControlAction::StashAndSwitch { repo: project.clone(), name: "other".to_owned(), kind: RefKind::Branch, brings: true };
    app(&mut window).vcs_do(action);
    is_on(&mut window, "other");
    until(&mut window, |app| app.status_info().message.contains("stashed changes restored"));
    assert_eq!(git(&project, &["status", "--short"]), "A  other.rs");
    assert_eq!(git(&project, &["stash", "list"]), "");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_merge_that_stops_can_be_aborted_and_finished() {
    let (mut window, folder, project) = with_branches("stopped");
    let merging = |app: &mut HexApp| state(app, |repo| repo.operation == GitOperation::Merging);
    picks(&mut window, "vcs.merge_branch", "other");
    until(&mut window, merging);
    // How many files are changed stands behind it in the status bar.
    assert!(app(&mut window).vcs_branch_label().contains("(merging)"), "{}", app(&mut window).vcs_branch_label());
    let is_warned = |app: &mut HexApp| app.vcs.borrow().last_notice().is_some_and(|notice| notice.kind == NoticeKind::Warning);
    until(&mut window, is_warned);
    let said = app(&mut window).vcs.borrow().last_notice().unwrap().text.clone();
    assert_eq!(said, "git merge stopped: 1 conflicted file. Resolve it in Source Control, then continue or abort.");

    assert!(app(&mut window).vcs_run_command("vcs.abort"));
    answers(&mut window, "Cancel");
    assert!(project.join(".git/MERGE_HEAD").exists(), "a no keeps the merge");
    assert!(app(&mut window).vcs_run_command("vcs.abort"));
    answers(&mut window, "Abort Merge");
    until(&mut window, |app| state(app, |repo| repo.operation == GitOperation::None));
    assert_eq!(fs::read_to_string(project.join("main.rs")).unwrap(), "ours\n");

    picks(&mut window, "vcs.merge_branch", "other");
    until(&mut window, merging);
    fs::write(project.join("main.rs"), "both\n").unwrap();
    git(&project, &["add", "-A"]);
    assert!(app(&mut window).vcs_run_command("vcs.continue"));
    until(&mut window, |app| state(app, |repo| repo.operation == GitOperation::None));
    assert_eq!(git(&project, &["rev-list", "--count", "HEAD"]), "4", "one, ours, theirs and the merge");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_commit_of_the_graph_gets_a_tag_and_a_merge_offers_no_cherry_pick() {
    let (mut window, folder, project) = with_branches("tags");
    let first = git(&project, &["rev-parse", "HEAD~1"]);
    let mut row = GitGraphCommit {
        hash: first.clone(),
        short_hash: first[..8].to_owned(),
        parents: vec!["a".to_owned()],
        author: String::new(),
        date_raw: String::new(),
        timestamp_secs: 0,
        subject: "one".to_owned(),
        refs: Vec::new(),
        is_head: false,
    };
    let menu = commit_row_menu(&project, &row);
    let tag = menu.iter().find(|item| item.label.starts_with("New Tag")).unwrap().action.clone();
    assert!(menu.iter().any(|item| item.label == "Cherry-Pick"));
    row.parents.push("b".to_owned());
    assert!(!commit_row_menu(&project, &row).iter().any(|item| matches!(item.label.as_str(), "Cherry-Pick" | "Revert")));

    assert_eq!(tag, SourceControlAction::AskForName { repo: project.clone(), name: NameFor::Tag { at: Some(first.clone()) } });
    app(&mut window).vcs_do(tag);
    until(&mut window, |app| app.terminal_prompt_open());
    window.types("v1");
    window.key(Key::Enter, None);
    until(&mut window, |app| app.status_info().message.contains("Tag v1 created"));
    assert_eq!(git(&project, &["rev-parse", "v1"]), first);

    // A tag is switched to without a branch, and the branch of the same name isn't meant.
    git(&project, &["branch", "v1"]);
    let switch = SourceControlAction::SwitchBranch { repo: project.clone(), name: "v1".to_owned(), kind: RefKind::Tag };
    app(&mut window).vcs_do(switch);
    until(&mut window, |app| app.status_info().message.contains("Switched to the tag v1"));
    assert_eq!(git(&project, &["branch", "--show-current"]), "");
    assert_eq!(git(&project, &["rev-parse", "HEAD"]), first);
    // It has commits that the tag is behind of, which Git asks about.
    git(&project, &["branch", "-D", "v1"]);
    picks(&mut window, "vcs.switch_branch", "main");
    is_on(&mut window, "main");
    // The list has a heading for each kind, and the branch that is checked out at the top.
    assert!(app(&mut window).vcs_run_command("vcs.switch_branch"));
    until(&mut window, |app| app.dawn_picker_open());
    let rows = app(&mut window).dawn_picker_rows();
    assert_eq!(rows, ["New Branch...", "Branches", "main", "other", "Tags", "v1"]);
    window.key(Key::Escape, None);

    picks(&mut window, "vcs.delete_tag", "v1");
    until(&mut window, |app| app.status_info().message.contains("Tag deleted: v1"));
    assert_eq!(git(&project, &["tag"]), "");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_merge_editor_is_written_in_like_a_file() {
    use crate::app::shortcut_tests::press;
    use crate::bridge::AppAction;
    use horizon_ui::commands::KeyStroke;

    let (mut window, folder, project) = with_branches("merge-editor");
    let file = project.join("main.rs");
    let font = |window: &mut Window| app(window).read_center_ui(|center| center.font.id());
    let code_font = font(&mut window);
    app(&mut window).queue.push(AppAction::RunCommand("file.close_tab".to_owned()));
    until(&mut window, |app| app.editor.is_empty());
    window.frame();
    assert_ne!(font(&mut window), code_font, "there is no code on show");

    let merge = std::process::Command::new("git").arg("-C").arg(&project).args(["merge", "other"]).output();
    assert!(!merge.expect("git runs").status.success(), "both changed the line");
    app(&mut window).vcs.borrow_mut().request_open_merge(project.clone(), file.clone());
    until(&mut window, |app| app.vcs_merge_visible());
    window.frame();
    window.frame();
    assert_eq!(font(&mut window), code_font);

    // With the file itself open in a tab beside it, whose keys these are too.
    app(&mut window).queue.push(AppAction::OpenFile(file.clone()));
    until(&mut window, |app| !app.vcs_merge_visible() && app.editor.active_path() == Some(file.as_path()));
    let beside = app(&mut window).editor.active_tab().expect("the file").id();
    let text_beside = |window: &mut Window| app(window).documents_read_text(beside, |text| text.text()).expect("the file");
    let markers = text_beside(&mut window);
    assert!(markers.contains("<<<<<<<"), "{markers}");
    assert!(app(&mut window).vcs_run_command("vcs.show_merge"));
    until(&mut window, |app| app.vcs_merge_visible());
    window.frame();
    assert_eq!(app(&mut window).editor.active_tab().map(EditorTab::note), Some("merge"));
    let result = |window: &mut Window| {
        let of = |view: &mut MergeConflictView| (view.result_text(), view.unresolved_count());
        app(window).vcs_merge_mut(of).expect("the merge editor")
    };
    let stroke = |key: Key| KeyStroke { key, control: false, shift: false, alt: false, raw_control: false };
    let with_control = |key: Key| KeyStroke { control: true, ..stroke(key) };
    // An open conflict holds the lines of this side. It used to be those from before, which neither side has any more.
    assert_eq!(result(&mut window), ("ours\n".to_owned(), 1));
    window.types("x");
    assert_eq!(result(&mut window), ("xours\n".to_owned(), 0));
    press(&mut window, with_control(Key::Z));
    assert_eq!(result(&mut window), ("ours\n".to_owned(), 1));
    press(&mut window, KeyStroke { alt: true, ..stroke(Key::Number2) });
    assert_eq!(result(&mut window), ("theirs\n".to_owned(), 0));
    press(&mut window, with_control(Key::Z));

    let at = app(&mut window).read_center_ui(|center| {
        let id = center.focused().expect("it has the keyboard");
        let (bounds, view) = (center.bounds(id)?, center.get::<MergeConflictView>(id)?);
        view.place_on_screen(bounds, &center.font, horizon_text::TextPosition::new(0, 2))
    });
    let at = at.flatten().expect("the line is on show");
    window.click(at.x, at.y - 5.0);
    window.types("!");
    assert_eq!(result(&mut window), ("ou!rs\n".to_owned(), 0), "where the click was");
    window.frame();
    let place = app(&mut window).shown_status[3].clone();
    assert_eq!(place, "Line 1, column 4", "of the result and not of the file behind it");
    assert_eq!(text_beside(&mut window), markers);

    // Escape is for the card of the conflict. The merge is a tab now and closes like one, with its draft kept.
    window.key(Key::Escape, None);
    window.frame();
    assert!(app(&mut window).vcs_merge_visible());
    press(&mut window, with_control(Key::S));
    until(&mut window, |app| !app.vcs_has_active_merge());
    assert_eq!(fs::read_to_string(&file).unwrap(), "ou!rs\n");
    window.frame();
    let tabs = app(&mut window).editor.tabs().iter().map(|tab| tab.id()).collect::<Vec<_>>();
    assert_eq!(tabs, [beside], "its tab closes with it");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_repository_is_cloned_into_a_new_folder_and_opened_from_the_card() {
    let (mut window, folder, project) = with_branches("clone");
    let beside = folder.join("copies");
    fs::create_dir(&beside).unwrap();
    assert!(app(&mut window).vcs_run_command("vcs.clone"));
    assert!(app(&mut window).terminal_prompt_open(), "the address is asked for");
    window.key(Key::Escape, None);
    window.frame();

    let from = project.display().to_string();
    let hex = app(&mut window);
    hex.vcs_clone_into(&from, &beside);
    assert!(hex.vcs_cloning().is_some_and(|text| text.starts_with("Cloning project")), "{:?}", hex.vcs_cloning());
    // Only one at a time.
    assert!(hex.vcs_run_command("vcs.clone"));
    assert!(!hex.terminal_prompt_open());
    assert!(hex.shell_said().contains("Still cloning project"));
    let has_card = |window: &mut Window, text: &str| until(window, |app| app.shell_cards().iter().any(|card| card.contains(text)));
    has_card(&mut window, "Cloned project into");
    assert!(app(&mut window).vcs_cloning().is_none());
    assert_eq!(fs::read_to_string(beside.join("project/main.rs")).unwrap().trim(), "ours");
    // The card that it was being cloned is gone.
    until(&mut window, |app| !app.shell_cards().iter().any(|card| card.starts_with("Cloning")));
    app(&mut window).shell_press_card(Some("Open"));
    until(&mut window, |app| app.workspace_folders() == [beside.join("project")]);

    // The folder that is there stays what it is.
    app(&mut window).shell_clear_cards_test();
    app(&mut window).vcs_clone_into(&from, &beside);
    has_card(&mut window, "Cloned project-2 into");
    assert!(beside.join("project-2/.git").is_dir());

    app(&mut window).shell_clear_cards_test();
    app(&mut window).vcs_clone_into(&folder.join("nowhere").display().to_string(), &beside);
    has_card(&mut window, "Can't clone nowhere");
    assert!(!beside.join("nowhere").exists());
    app(&mut window).shell_press_card(Some("Retry"));
    until(&mut window, |app| app.terminal_prompt_open());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// The comparison in the window, of the file that `with_branches` has.
fn compares(window: &mut Window, project: &Path, staged: bool) {
    let (root, file) = (project.to_path_buf(), project.join("main.rs"));
    app(window).vcs_state.pending_diff = Some((root.clone(), file.clone(), staged));
    app(window).vcs.borrow_mut().request_diff(root, file, staged);
    until(window, |app| app.documents_shown_diff_of_git(false).is_some_and(|(_, is_staged)| is_staged == staged));
    window.frame();
}

#[test]
fn a_comparison_asked_for_twice_keeps_its_tab() {
    let (mut window, folder, project) = with_branches("keeps comparison");
    fs::write(project.join("main.rs"), "fn other() {}\n").expect("written");
    for keeps in [false, true] {
        let mut vcs = app(&mut window).vcs.borrow_mut();
        vcs.dispatch(SourceControlAction::OpenDiff { repo: project.clone(), path: project.join("main.rs"), staged: false });
        if keeps {
            vcs.keep_comparison();
        }
        drop(vcs);
        window.frame();
        until(&mut window, |app| app.vcs_state.pending_diff.is_none() && app.documents_shown_diff_of_git(false).is_some());
        let is_preview = app(&mut window).editor.active_tab().map(crate::editor::EditorTab::is_preview);
        assert_eq!(is_preview, Some(!keeps));
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Asks for a commit and waits for the tab that has its name.
fn shows_commit(window: &mut Window, project: &Path, revision: &str, stays: bool) -> String {
    let hash = git(project, &["rev-parse", revision]);
    let name = git(project, &["log", "-1", "--format=%h %s", revision]);
    let mut vcs = app(window).vcs.borrow_mut();
    vcs.show_commit(project.to_path_buf(), hash);
    if stays {
        vcs.keep_commit();
    }
    drop(vcs);
    until(window, |app| app.editor.active_tab().is_some_and(|tab| tab.name() == name));
    window.frame();
    name
}

#[test]
fn a_commit_has_a_tab_with_its_name_that_the_next_one_takes_over() {
    let (mut window, folder, project) = with_branches("commit tabs");
    let names = |window: &mut Window| app(window).editor.tabs().iter().map(|tab| tab.name().to_owned()).collect::<Vec<_>>();
    let before = names(&mut window);
    let shows = |window: &mut Window, revision, stays| shows_commit(window, &project, revision, stays);
    shows(&mut window, "main", false);
    let is_so = app(&mut window).with_editor(|editor| editor.active_tab().map(|tab| (tab.is_preview(), tab.is_read_only(), tab.is_dirty())));
    assert_eq!(is_so, Some((true, true, false)), "one to look at, that nobody writes in");
    let first = shows(&mut window, "main~1", false);
    assert_eq!(names(&mut window), [before.clone(), vec![first.clone()]].concat());

    // One that was asked for twice stays, and comes to the front when it is asked for again.
    let other = shows(&mut window, "other", true);
    let main = shows(&mut window, "main", false);
    shows(&mut window, "other", false);
    let mut now = names(&mut window);
    now.retain(|name| !before.contains(name));
    now.sort();
    let mut wanted = [other, main];
    wanted.sort();
    assert_eq!(now, wanted);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_file_of_a_commit_is_compared_side_by_side() {
    let (mut window, folder, project) = with_branches("commit files");
    let name = shows_commit(&mut window, &project, "main", false);
    window.frame();
    let titles = app(&mut window).with_mounted_editor(|code| code.lenses().iter().map(|lens| lens.title.clone()).collect::<Vec<_>>());
    assert_eq!(titles.expect("the commit"), ["Compare main.rs Side by Side"]);

    app(&mut window).dispatch(AppAction::GoToDefinition);
    until(&mut window, |app| app.documents_with_shown_diff(|_| ()).is_some());
    let hex = app(&mut window);
    let texts = hex.documents_with_shown_diff(|diff| [diff.left_editor(), diff.right_editor()].map(|editor| editor.document().text()));
    assert_eq!(texts.expect("a comparison"), ["one\n", "ours\n"]);
    let short = git(&project, &["rev-parse", "main"])[..7].to_owned();
    let tab = hex.editor.active_tab().expect("a comparison");
    assert_eq!((tab.name(), tab.is_preview()), (format!("main.rs ({short})").as_str(), true));
    // The commit has its tab still, though it was only looked at.
    assert!(hex.editor.tabs().iter().any(|tab| tab.name() == name && !tab.is_preview()));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

fn runs(window: &mut Window, command: &str) {
    app(window).dispatch(AppAction::RunCommand(command.to_owned()));
    window.frame();
}

/// How many changes the comparison shows, and what Git has staged of the file.
fn shows(window: &mut Window, project: &Path, changes: usize, staged: &str) {
    until(window, |app| app.documents_with_shown_diff(|diff| diff.hunks().len()) == Some(changes));
    assert_eq!(git(project, &["show", ":main.rs"]), staged.trim());
}

/// A file with three changes that are far from each other, and between them lines that stay.
fn lines(all: [&str; 3]) -> String {
    all.join("\nb\nb\nb\nb\nb\nb\nb\nb\n") + "\n"
}

/// The comparison of such a file, whose first text is what Git has.
fn with_three_changes(name: &str, staged: bool) -> (Window, PathBuf, PathBuf, [String; 2]) {
    let (mut window, folder, project) = with_branches(name);
    let (first, last) = (lines(["one", "two", "three"]), lines(["1", "2", "3"]));
    commit(&project, &first, "three lines");
    fs::write(project.join("main.rs"), &last).unwrap();
    if staged {
        git(&project, &["add", "main.rs"]);
    }
    app(&mut window).vcs.borrow_mut().request_refresh(project.clone());
    compares(&mut window, &project, staged);
    shows(&mut window, &project, 3, if staged { &last } else { &first });
    (window, folder, project, [first, last])
}

fn goes_to(window: &mut Window, change: usize) {
    app(window).documents_with_shown_diff(|diff| diff.go_to_hunk(change)).flatten().expect("the change");
}

#[test]
fn single_changes_are_staged_in_the_comparison() {
    let (mut window, folder, project, [first, last]) = with_three_changes("hunks", false);
    goes_to(&mut window, 1);
    runs(&mut window, "vcs.stage_change");
    shows(&mut window, &project, 2, &lines(["one", "2", "three"]));
    goes_to(&mut window, 0);
    runs(&mut window, "vcs.stage_change");
    shows(&mut window, &project, 1, &lines(["1", "2", "three"]));
    // Another program stages something, and the comparison shows it.
    fs::write(project.join("main.rs"), &first).unwrap();
    git(&project, &["add", "main.rs"]);
    fs::write(project.join("main.rs"), &last).unwrap();
    app(&mut window).vcs.borrow_mut().request_refresh(project.clone());
    shows(&mut window, &project, 3, &first);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_file_whose_changes_are_all_staged_is_staged() {
    let (mut window, folder, project, _) = with_three_changes("all-hunks", false);
    for left in [2, 1, 0] {
        goes_to(&mut window, 0);
        runs(&mut window, "vcs.stage_change");
        until(&mut window, |app| app.documents_with_shown_diff(|diff| diff.hunks().len()) == Some(left));
    }
    assert_eq!(git(&project, &["status", "--porcelain"]), "M  main.rs", "all of the file is staged");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn single_changes_are_unstaged_in_the_comparison() {
    let (mut window, folder, project, [_, last]) = with_three_changes("staged-hunks", true);
    goes_to(&mut window, 2);
    runs(&mut window, "vcs.revert_change");
    assert!(app(&mut window).status_info().message_is_error, "what is staged can't be edited");
    runs(&mut window, "vcs.unstage_change");
    shows(&mut window, &project, 2, &lines(["1", "2", "three"]));
    assert_eq!(fs::read_to_string(project.join("main.rs")).unwrap(), last, "the file itself stays as it is");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn nothing_is_staged_over_what_somebody_else_staged_meanwhile() {
    let (mut window, folder, project) = with_branches("meanwhile");
    commit(&project, "one\ntwo\n", "two lines");
    fs::write(project.join("main.rs"), "1\ntwo\n").unwrap();
    app(&mut window).vcs.borrow_mut().request_refresh(project.clone());
    compares(&mut window, &project, false);
    shows(&mut window, &project, 1, "one\ntwo\n");
    // The comparison doesn't know of this yet.
    fs::write(project.join("other.txt"), "one\ntwo\nthree\n").unwrap();
    let hash = git(&project, &["hash-object", "-w", "other.txt"]);
    git(&project, &["update-index", "--cacheinfo", &format!("100644,{hash},main.rs")]);
    let file = project.join("main.rs");
    let sent = app(&mut window).vcs.borrow_mut().stage_version(&file, false, "one\ntwo\n".into(), "1\ntwo\n".into(), false);
    assert!(sent);
    until(&mut window, |app| app.status_info().message_is_error);
    assert_eq!(git(&project, &["show", ":main.rs"]), "one\ntwo\nthree");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// The tools of a comparison are at the end of the row of tabs, and above the text stands what is compared.
#[test]
fn a_comparison_says_what_it_shows_and_has_its_tools_beside_the_tabs() {
    let (mut window, folder, _, _) = with_three_changes("compare-tools", false);
    let said = |window: &mut Window, id: &str| {
        let tools = app(window).chrome_compare_tools();
        let of = |tool: &&Tool| if id.is_empty() { tool.shape == ToolShape::Words } else { tool.id == id };
        tools.iter().find(of).map(|tool| (tool.text.clone(), tool.is_chosen))
    };
    window.frame();
    assert_eq!(said(&mut window, "").map(|(text, _)| text).as_deref(), Some("change 1 of 3"));
    app(&mut window).compare_use_tool("diff.next_change");
    window.frame();
    window.frame();
    assert_eq!(said(&mut window, "").map(|(text, _)| text).as_deref(), Some("change 2 of 3"));
    for (id, other, unified) in [("diff.unified", "diff.side_by_side", true), ("diff.side_by_side", "diff.unified", false)] {
        app(&mut window).compare_use_tool(id);
        window.frame();
        window.frame();
        assert_eq!([id, other].map(|id| said(&mut window, id).map(|tool| tool.1)), [Some(true), Some(false)]);
        assert_eq!(app(&mut window).settings.borrow().diff_unified, unified);
    }
    let sides = |app: &HexApp| app.documents_look_at_diff(false, |diff| diff.sides().clone().map(|side| (side.name, side.says)));
    until(&mut window, |app| sides(app).is_some_and(|[before, _]| before.1.starts_with("three lines, ")));
    let [before, now] = sides(app(&mut window)).expect("a comparison");
    assert_eq!((before.0.as_str(), before.1.as_str()), ("Before", "three lines, just now"));
    assert_eq!((now.0.as_str(), now.1.as_str()), ("Current", "saved just now"));
    let tab = app(&mut window).editor.active_tab().map(|tab| (tab.name().to_owned(), tab.note(), tab.long_name()));
    assert_eq!(tab, Some(("main.rs".to_owned(), "changes", "main.rs (changes)".to_owned())));
    // All of that is looked at in every frame, and none of it wakes the window for ever.
    window.comes_to_rest();
    until(&mut window, |app| !app.ui.needs_redraw());
    runs(&mut window, "diff.open_file");
    window.frame();
    window.frame();
    assert!(app(&mut window).chrome_compare_tools().is_empty(), "the file itself has the usual ones");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn how_a_comparison_looks_is_one_setting_for_all() {
    let (mut window, folder, project) = with_branches("look");
    commit(&project, "one\n", "one again");
    fs::write(project.join("main.rs"), "two\n").unwrap();
    app(&mut window).vcs.borrow_mut().request_refresh(project.clone());
    compares(&mut window, &project, false);
    let look = |window: &mut Window| app(window).documents_with_shown_diff(|diff| diff.look()).expect("a comparison");
    runs(&mut window, "diff.toggle_mode");
    window.frame();
    assert!(look(&mut window).unified);
    assert!(app(&mut window).settings.borrow().diff_unified);
    runs(&mut window, "diff.toggle_unchanged");
    runs(&mut window, "diff.toggle_whitespace");
    // What is the same is folded unless somebody wants to see it.
    let all = CompareLook { unified: true, ignore_space: true, hide_unchanged: false };
    assert_eq!(look(&mut window), all);
    // Another comparison looks like it from the start.
    git(&project, &["add", "-A"]);
    compares(&mut window, &project, true);
    assert_eq!(look(&mut window), all);
    // The file itself, at the line that is compared.
    runs(&mut window, "diff.open_file");
    window.frame();
    let app = app(&mut window);
    let is_file = app.with_editor(|editor| editor.active_tab().is_some_and(|tab| !tab.is_diff()));
    app.mount_active_editor();
    assert!(is_file, "the file is in front and not another comparison");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
