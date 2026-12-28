//! File: what is opened, saved and closed, and the settings.

use std::path::{Path, PathBuf};

use super::NO_FILE;
use super::row::{Row, does, line, opens, run};
use super::state::MenuState;
use crate::bridge::AppAction;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let file = &state.file;
    let project = state.folder.as_deref().unwrap_or_default();
    let (can_save, nothing) = state.scene.map_or((file.is_open, NO_FILE), |scene| (scene.is_open, "no scene is open"));
    vec![
        run("New Scratchpad", "dawn.new_scratchpad"),
        run("New Scratchpad in...", "dawn.new_scratchpad_in"),
        does("New File...", AppAction::NewFile),
        run("New Project...", "project.new"),
        run("New Window", "file.new_window"),
        line(),
        does("Open...", AppAction::OpenFileDialog),
        does("Open Folder...", AppAction::OpenFolderDialog),
        opens("Open Recent", recent(state)).off_unless(!(state.recent_folders.is_empty() && state.recent_files.is_empty()), "nothing yet"),
        run("Clone Repository...", "vcs.clone"),
        line(),
        does("Save", AppAction::SaveActive).off_unless(can_save, nothing),
        does("Save As...", AppAction::SaveActiveAs).off_unless(can_save, nothing),
        does("Save All", AppAction::SaveAll).off_unless(state.has_unsaved, "nothing to save"),
        does("Revert File", AppAction::RevertActive)
            .off_unless(file.is_open, NO_FILE)
            .off_unless(file.is_unsaved && file.has_path, "nothing to revert"),
        line(),
        opens("This File", this_file(state)).off_unless(file.is_open, NO_FILE),
        does("Close Tab", AppAction::CloseActiveTab).off_unless(state.open_tabs > 0, NO_FILE),
        opens("Close", close(state)).off_unless(state.open_tabs > 0 || state.folder.is_some(), NO_FILE),
        run("Reopen Closed Tab", "documents.reopen_closed").off_unless(state.can_reopen, "none was closed"),
        line(),
        does("Settings...", AppAction::OpenSettings),
        run("Project Settings...", "hidl.project_settings").end(project).off_unless(state.folder.is_some(), super::NO_FOLDER),
        run("Keyboard Shortcuts...", "open_shortcuts"),
        run("Extensions...", "extensions.manager"),
        line(),
        does("Exit", AppAction::Quit),
    ]
}

/// What was open last, each with the folder it is in, since many projects have a `main.rs`.
fn recent(state: &MenuState) -> Vec<Row> {
    let row = |path: &PathBuf, action: fn(PathBuf) -> AppAction| {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        does(name.replace('&', "&&"), action(path.clone())).end(folder_of(path)).only_here()
    };
    let mut rows: Vec<_> = state.recent_folders.iter().map(|path| row(path, AppAction::OpenFolder)).collect();
    rows.push(line());
    rows.extend(state.recent_files.iter().map(|path| row(path, AppAction::OpenFile)));
    rows.extend([
        line(),
        run("More...", "file.open_recent").named("Open Recent..."),
        run("Clear", "file.clear_recent").named("Clear Recently Opened"),
    ]);
    rows
}

/// The folder that a path is in, by its last two names.
fn folder_of(path: &Path) -> String {
    let Some(folder) = path.parent() else { return String::new() };
    let mut names: Vec<_> = folder.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
    if names.len() <= 3 {
        return folder.display().to_string();
    }
    let last = names.split_off(names.len() - 2);
    format!("…{0}{1}", std::path::MAIN_SEPARATOR, last.join(std::path::MAIN_SEPARATOR_STR))
}

fn this_file(state: &MenuState) -> Vec<Row> {
    let on_disk = |row: Row| row.off_unless(state.file.has_path, "not saved yet");
    vec![
        on_disk(run("Copy Path", "file.copy_path")),
        on_disk(run("Copy Relative Path", "file.copy_relative_path")),
        on_disk(run("Reveal in File Explorer", "file.reveal")),
        line(),
        on_disk(run("Compare with Saved", "diff.compare_saved")),
        run("Compare with Clipboard", "diff.compare_clipboard"),
        on_disk(run("Time Machine", "dawn.time_machine")),
        line(),
        run(if state.file.is_pinned { "Unpin Tab" } else { "Pin Tab" }, "documents.pin").named("Pin or Unpin Tab"),
    ]
}

fn close(state: &MenuState) -> Vec<Row> {
    let with_others = |row: Row| row.off_unless(state.open_tabs > 1, "no other tab");
    vec![
        with_others(run("Other Tabs", "documents.close_others").named("Close Other Tabs")),
        with_others(run("Tabs to the Right", "documents.close_right").named("Close Tabs to the Right")),
        run("Saved Tabs", "documents.close_saved").named("Close Saved Tabs").off_unless(state.open_tabs > 0, NO_FILE),
        run("All Tabs", "documents.close_all").named("Close All Tabs").off_unless(state.open_tabs > 0, NO_FILE),
        line(),
        run("Folder", "file.close_folder").named("Close Folder").off_unless(state.folder.is_some(), super::NO_FOLDER),
    ]
}
