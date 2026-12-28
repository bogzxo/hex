//! Commands about the window and what is open in it as a whole: the recent folders and files, another window, closing
//! the folder, full screen, and walking with the keyboard from one part of the window to the next.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use horizon::ui::commands::Choice;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::platform::PlatformDialogs;

use super::HexApp;
use super::dawn_extras::DawnPick;
use crate::bridge::{AppAction, SidebarView};
use crate::dock::{BOTTOM_ID, SIDEBAR_ID};
use crate::settings::RecentFiles;

/// The parts F6 goes through, in the order it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Editor,
    Panel,
    SideBar,
}

impl HexApp {
    /// `true` when `command` was one of these.
    pub(super) fn window_command(&mut self, command: &str) -> bool {
        match command {
            "file.open_recent" => self.recent_pick(),
            "file.clear_recent" => {
                self.session_state.controller.clear_recent();
                self.start_forget(None);
                self.refresh_welcome_recents();
                self.set_status("The lists of recent files and folders are empty", false);
            }
            "file.new_window" => self.window_open_another(None),
            "file.open_folder_in_new_window" => {
                let start = self.primary_root().map(|root| root.to_string_lossy().into_owned()).unwrap_or_default();
                if let Some(folder) = PlatformDialogs::open_folder(&FileDialogRequest::folder("Open Folder in New Window", start)) {
                    self.window_open_another(Some(Path::new(&folder)));
                }
            }
            "file.close_folder" => {
                self.workspace_close();
            }
            super::session::OPEN_LEFT_OUT => self.session_open_left_out(),
            "workspace.add_folder" => self.workspace_add_folder_dialog(),
            "workspace.open" => self.workspace_open_workspace_dialog(),
            "workspace.save_as" => {
                let _ = self.workspace_save(true);
            }
            "view.full_screen" => self.chrome_toggle_full_screen(),
            "view.focus_editor" => self.focus_part(Part::Editor),
            "view.focus_panel" => self.focus_part(Part::Panel),
            "view.focus_side_bar" => self.focus_part(Part::SideBar),
            "view.focus_next_part" => self.focus_beside(true),
            "view.focus_previous_part" => self.focus_beside(false),
            _ => return false,
        }
        true
    }

    /// The recent folders and files in a list, without what is open already.
    fn recent_pick(&mut self) {
        let recent = &self.session_state.controller;
        let open = self.workspace_folders();
        let front = self.editor.active_path();
        let folders = rows(recent.recent_folders(), "folder", |path| open.iter().any(|open| open == path), DawnPick::OpenFolder);
        let files = rows(recent.recent_files(), "", |path| front == Some(path), DawnPick::OpenFile);
        let mut all = Vec::new();
        for (name, group) in [("Folders", folders), ("Files", files)] {
            if !group.is_empty() {
                let mut heading = Choice::new("", name);
                heading.header = true;
                all.push((heading, DawnPick::Nothing));
                all.extend(group);
            }
        }
        if all.is_empty() {
            return self.set_status("Nothing else was opened lately", false);
        }
        self.dawn_pick("Select a recent folder or file to open", all);
    }

    /// Says that a recent file or folder can't be opened since it is gone, and takes it out of the lists.
    pub(super) fn recent_is_gone(&mut self, path: &Path) -> bool {
        // Whether something is there can't always be told, and then it stays in the lists.
        if !path.try_exists().is_ok_and(|there| !there) {
            return false;
        }
        self.session_state.controller.forget_recent(path);
        self.start_forget(Some(path));
        self.refresh_welcome_recents();
        self.set_status(format!("{} isn't there any more", path.display()), true);
        true
    }

    pub(super) fn window_open_another(&mut self, folder: Option<&Path>) {
        let started = std::env::current_exe().and_then(|exe| {
            let mut command = Command::new(exe);
            command.args(another_window(folder)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command.spawn()
        });
        if let Err(why) = started {
            self.set_status(format!("Hex couldn't open another window: {why}"), true);
        }
    }

    /// Gives the keyboard to a part of the window and opens it if need be.
    fn focus_part(&mut self, part: Part) {
        match part {
            Part::Editor => self.focus_editor_slot(),
            Part::Panel if self.bottom_visible => self.bottom_take_keyboard(),
            Part::Panel => self.dispatch(AppAction::ShowBottomTab(self.bottom_tab)),
            Part::SideBar if self.keyboard_pane().as_deref() == Some(SIDEBAR_ID) => {}
            Part::SideBar => {
                let view = if self.sidebar_view == SidebarView::Settings { SidebarView::Explorer } else { self.sidebar_view };
                self.dispatch(AppAction::ShowSidebarView(view));
            }
        }
    }

    /// Gives the keyboard to the next part that is open, or to the one before.
    fn focus_beside(&mut self, forward: bool) {
        // The other workspaces have parts of their own.
        if self.engine_active() || self.dusk_active() || self.agentic_is_active() {
            return;
        }
        let mut parts = vec![Part::Editor];
        parts.extend(self.bottom_visible.then_some(Part::Panel));
        parts.extend(self.sidebar_visible.then_some(Part::SideBar));
        let now = match self.keyboard_pane().as_deref() {
            Some(BOTTOM_ID) => Part::Panel,
            Some(SIDEBAR_ID) => Part::SideBar,
            _ => Part::Editor,
        };
        let at = parts.iter().position(|part| *part == now).unwrap_or(0);
        let step = if forward { 1 } else { parts.len() - 1 };
        self.focus_part(parts[(at + step) % parts.len()]);
    }
}

fn rows(list: &RecentFiles, icon: &str, is_open: impl Fn(&Path) -> bool, pick: fn(PathBuf) -> DawnPick) -> Vec<(Choice, DawnPick)> {
    let shown = list.entries().iter().filter(|path| !is_open(path));
    let row = |path: &PathBuf| {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        let mut row = Choice::new("", name);
        row.detail = path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
        row.icon = if icon.is_empty() { crate::theme::file_icon_for_path(path).to_owned() } else { icon.to_owned() };
        (row, pick(path.clone()))
    };
    shown.map(row).collect()
}

/// How Hex is started for a window beside this one. It has nothing of this window open, see
/// [`crate::settings::SessionController::is_beside`].
fn another_window(folder: Option<&Path>) -> Vec<OsString> {
    let mut args = vec![OsString::from("--window")];
    if let Some(folder) = folder {
        args.extend(["--folder".into(), folder.as_os_str().to_owned()]);
    }
    args
}

#[cfg(test)]
#[path = "window_command_tests.rs"]
mod tests;
