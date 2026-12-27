//! Commit, stage, unstage, discard and the diff from the palette, for all changes or for the file in front.

use std::path::PathBuf;

use super::branches::CANCEL;
use crate::app::HexApp;
use crate::bridge::SidebarView;
use crate::vcs::{SectionKind, SourceControlAction, SourceControlView};

impl HexApp {
    /// `false` when `id` is none of these commands.
    pub(super) fn vcs_run_change_command(&mut self, id: &str) -> bool {
        let of_file = id.ends_with("_file") || id == "vcs.open_changes";
        let kind = match id {
            "vcs.commit" => {
                self.vcs_commit_from_here();
                return true;
            }
            "vcs.open_changes" | "vcs.stage_file" | "vcs.stage_all" | "vcs.discard_file" | "vcs.discard_all" => SectionKind::Changes,
            "vcs.unstage_file" | "vcs.unstage_all" => SectionKind::Staged,
            _ => return false,
        };
        let file = self.editor.active_path().map(PathBuf::from).filter(|_| of_file);
        if of_file && file.is_none() {
            self.set_status("No file is open.", true);
            return true;
        }
        let repo = match &file {
            Some(file) => self.vcs.borrow().repo_for_path(file).map(|repo| repo.root.clone()),
            None => self.vcs_active_repo_root(),
        };
        let Some(repo) = repo else {
            self.set_status(if of_file { "This file isn't in a Git repository." } else { "No Git repository is open." }, true);
            return true;
        };
        let of = |kind| self.vcs.borrow().paths_in(&repo, kind, file.as_deref());
        let paths = of(kind);
        let name = file.as_ref().and_then(|file| Some(file.file_name()?.to_string_lossy().into_owned()));
        if let ("vcs.open_changes", Some(path)) = (id, file.clone()) {
            // The staged ones when there are no others.
            let staged = paths.is_empty() && !of(SectionKind::Staged).is_empty();
            if paths.is_empty() && !staged {
                self.set_status(format!("{} has no changes.", name.unwrap_or_default()), false);
            } else {
                self.vcs_do(SourceControlAction::OpenDiff { repo, path, staged });
            }
            return true;
        }
        if paths.is_empty() {
            let conflict = of_file && !of(SectionKind::Conflicts).is_empty();
            let why = match (name, kind) {
                (Some(name), _) if conflict => format!("{name} has a conflict. Resolve it first."),
                (Some(name), SectionKind::Staged) => format!("{name} has no staged changes."),
                (Some(name), _) => format!("{name} has no changes that aren't staged."),
                (None, SectionKind::Staged) => "Nothing is staged.".to_owned(),
                (None, _) => "There are no changes that aren't staged.".to_owned(),
            };
            self.set_status(why, false);
            return true;
        }
        let what = name.unwrap_or_else(|| if paths.len() == 1 { "1 file".to_owned() } else { crate::words::counted(paths.len(), "file") });
        if id.starts_with("vcs.discard") {
            // One new file among them, and git would leave all of them as they are.
            let paths: Vec<PathBuf> = paths.into_iter().filter(|path| self.vcs.borrow().file_state(path).can_go_back()).collect();
            let Some(first) = paths.first() else {
                self.set_status("Git doesn't know the new files yet, so they have nothing to go back to.", false);
                return true;
            };
            let what = match paths.as_slice() {
                [_] => first.file_name().map_or(what, |name| name.to_string_lossy().into_owned()),
                _ => crate::words::counted(paths.len(), "file"),
            };
            let label = if of_file { "Discard" } else { "Discard All" };
            let ways = vec![(label.to_owned(), SourceControlAction::Discard { repo, paths })];
            let text = "The files go back to what is staged or committed, and this can't be undone. New files stay as they are.";
            self.vcs_offer(&format!("Discard the changes in {what}?"), text, ways, CANCEL, None);
            return true;
        }
        let (action, done) = match kind {
            SectionKind::Staged => (SourceControlAction::Unstage { repo, paths }, "Unstaged"),
            _ => (SourceControlAction::Stage { repo, paths }, "Staged"),
        };
        self.vcs_do(action);
        self.set_status(format!("{done} {what}"), false);
        true
    }

    /// Commits like the button in the panel. Without a message the panel comes up for one.
    fn vcs_commit_from_here(&mut self) {
        let vcs = self.vcs.borrow();
        let commit = vcs.commit_box();
        let Some(repo) = commit.repo else {
            drop(vcs);
            self.set_status("No Git repository is open.", true);
            return;
        };
        let has_message = !vcs.commit_draft_for(&repo).trim().is_empty();
        let (no_verify, sign_off) = (commit.no_verify, commit.sign_off);
        let action = vcs.with_all_if_none_staged(SourceControlAction::Commit { repo, no_verify, sign_off });
        let asks = vcs.asks_before_all();
        drop(vcs);
        if !has_message {
            self.reveal_sidebar_view(SidebarView::SourceControl);
            let panel = self.vcs_panel;
            self.sidebar_take_keyboard(panel);
            self.with_sidebar_ui(|ui| {
                if let Some(view) = panel.and_then(|id| ui.get_mut::<SourceControlView>(id)) {
                    view.type_message();
                }
            });
            self.set_status("Type the commit message, then commit.", false);
            return;
        }
        match &action {
            SourceControlAction::CommitAll { paths, .. } if asks => {
                let what = if paths.len() == 1 { "the change".to_owned() } else { format!("all {} changes", paths.len()) };
                let ways = vec![("Commit All".to_owned(), action.clone())];
                self.vcs_offer("Nothing is staged", &format!("Commit {what}?"), ways, CANCEL, None);
            }
            _ => self.vcs_do(action),
        }
    }
}
