//! The merge editor of Horizon UI for a file that Git has a conflict in: what it is opened with, what is kept of it when another
//! file comes in its place, and what is saved.
//!
//! It never writes files and never runs git. `Ctrl+S` makes a [`MergeSaveRequest`], which the app takes with
//! [`OpenMerge::take_save_requests`].

use std::path::{Path, PathBuf};

use horizon_ui::merge::{MergeModel, MergeQuestion, MergeSide, MergeView, MergeWork};
use horizon_ui::{Action, EventCtx};

use super::merge::{DiskStamp, GitUnmergedFile, LineEnding, MergeBinarySides, MergeSaveRequest, MergeSessionData, MergeSides};
use super::status::path_key;
use crate::preview::file_size_text;

pub type MergeConflictView = MergeView<OpenMerge>;

/// Identity of a conflict file for draft bookkeeping: repository root plus file path, so the same
/// relative file in two repositories (or a nested repository) never shares a draft.
#[must_use]
pub fn merge_draft_key(repo: Option<&Path>, path: &Path) -> String {
    format!("{}|{}", repo.map(path_key).unwrap_or_default(), path_key(path))
}

/// Unsaved resolution choices and edits for one conflict file, kept so closing the editor or
/// opening another conflict never silently discards work. A draft is only restorable into a
/// session built from the same index stages and the same working-tree file.
#[derive(Clone, Debug)]
pub struct MergeDraft {
    /// Repository the conflict belongs to; a draft is never restored into another repository.
    pub repo: Option<PathBuf>,
    pub path: PathBuf,
    pub stages: Option<GitUnmergedFile>,
    pub disk: DiskStamp,
    pub work: MergeWork,
}

impl MergeDraft {
    /// Repository + file identity of this draft (see [`merge_draft_key`]).
    #[must_use]
    pub fn key(&self) -> String {
        merge_draft_key(self.repo.as_deref(), &self.path)
    }
}

/// The file whose merge is open, and what the app has to do for it.
#[derive(Debug, Default)]
pub struct OpenMerge {
    session: Option<MergeSessionData>,
    save_requests: Vec<MergeSaveRequest>,
    /// Why the last save came to nothing, for the app to say.
    not_saved: Option<String>,
}

impl OpenMerge {
    #[must_use]
    pub const fn session(&self) -> Option<&MergeSessionData> {
        self.session.as_ref()
    }

    /// Records the working-tree fingerprint of the file after the app wrote this session's
    /// result, so a retry (for example of a failed `git add`) verifies against what is on disk now.
    pub fn set_disk_stamp(&mut self, stamp: DiskStamp) {
        if let Some(session) = &mut self.session {
            session.disk = stamp;
        }
    }

    /// Whether there is something for the app to take: a request to save, or why there is none.
    #[must_use]
    pub const fn asks_host(&self) -> bool {
        !self.save_requests.is_empty() || self.not_saved.is_some()
    }

    /// Why a save that was asked for never became a request, once.
    pub fn take_not_saved(&mut self) -> Option<String> {
        self.not_saved.take()
    }

    pub fn take_save_requests(&mut self) -> Vec<MergeSaveRequest> {
        std::mem::take(&mut self.save_requests)
    }

    /// Asks for `text` to be written, or for the file to be deleted.
    fn request(&mut self, text: String, bytes: Vec<u8>, unresolved_count: usize, delete_file: bool, stage_after: bool) {
        let Some(session) = &self.session else { return };
        self.save_requests.push(MergeSaveRequest {
            repo: session.repo.clone(),
            path: session.path.clone(),
            text,
            bytes,
            encoding: session.file.encoding,
            line_ending: session.file.line_ending,
            delete_file,
            stage_after,
            expected_stages: session.stages.clone(),
            expected_disk: session.disk,
            unresolved_count,
        });
    }
}

const SAVE: &str = "vcs:merge_save";

impl MergeModel for OpenMerge {
    fn saves(view: &mut MergeConflictView, ctx: &mut EventCtx) {
        if view.queue_save(true) {
            ctx.emit(Action::Custom(SAVE.to_owned()));
        }
    }

    fn takes(view: &mut MergeConflictView, side: MergeSide, ctx: &mut EventCtx) {
        if view.queue_side(side) {
            ctx.emit(Action::Custom(SAVE.to_owned()));
        }
    }
}

/// What a merge editor does for a file of a repository.
pub trait MergeSession {
    /// Opens a merge session, replacing any previous session state.
    fn set_session(&mut self, session: MergeSessionData);
    fn clear_session(&mut self);
    /// Copies the unsaved choices and edits so they can outlive this session, or `None` when
    /// there is nothing to keep.
    fn draft(&self) -> Option<MergeDraft>;
    /// Puts a previously taken draft back into the open session. Succeeds only when the session is
    /// for the same file, built from the same index stages, over the same working-tree content;
    /// otherwise the draft is stale and the session is left untouched.
    fn restore_draft(&mut self, draft: &MergeDraft) -> bool;
    /// Emits an explicit [`MergeSaveRequest`] for the current text result (preserving encoding & EOL).
    fn queue_save(&mut self, stage_after: bool) -> bool;
    /// Emits an explicit [`MergeSaveRequest`] choosing `side` in a binary/delete-modify conflict.
    fn queue_side(&mut self, side: MergeSide) -> bool;
    /// The language of the result, its encoding and the end of its lines, as the status bar names them.
    fn format(&self) -> Option<(&'static str, &'static str, &'static str)>;
}

impl MergeSession for MergeConflictView {
    fn set_session(&mut self, session: MergeSessionData) {
        let path = session.path.to_string_lossy();
        match &session.file.of {
            MergeSides::Texts(texts) => self.open(&path, texts.clone(), session.sides.clone()),
            MergeSides::Files(files) => self.ask(&path, question(&session, files), session.sides.clone()),
        }
        self.session = Some(session);
    }

    fn clear_session(&mut self) {
        self.close();
        self.session = None;
    }

    fn draft(&self) -> Option<MergeDraft> {
        let session = self.session()?;
        Some(MergeDraft {
            work: self.work()?,
            repo: session.repo.clone(),
            path: session.path.clone(),
            stages: session.stages.clone(),
            disk: session.disk,
        })
    }

    fn restore_draft(&mut self, draft: &MergeDraft) -> bool {
        let is_same = self.session().is_some_and(|session| {
            merge_draft_key(session.repo.as_deref(), &session.path) == draft.key() && session.stages == draft.stages && session.disk.matches(&draft.disk)
        });
        is_same && self.put_back(&draft.work)
    }

    fn queue_save(&mut self, stage_after: bool) -> bool {
        let Some(session) = self.session().filter(|_| self.has_texts()) else { return false };
        let (text, bytes) = session.file.encode_result(&self.result_text());
        let open = self.unresolved_count();
        match bytes {
            Ok(bytes) => self.request(text, bytes, open, false, stage_after),
            Err(error) => {
                self.not_saved = Some(format!("The merge wasn't saved: {error}"));
                return false;
            }
        }
        true
    }

    fn queue_side(&mut self, side: MergeSide) -> bool {
        let Some(session) = self.session() else { return false };
        let MergeSides::Files(files) = &session.file.of else { return false };
        let (is_deleted, bytes) = match side {
            MergeSide::Mine => (session.mine_deleted, files.mine.clone()),
            MergeSide::Theirs => (session.theirs_deleted, files.theirs.clone()),
        };
        self.request(String::new(), bytes, 0, is_deleted, true);
        true
    }

    fn format(&self) -> Option<(&'static str, &'static str, &'static str)> {
        let session = self.session().filter(|_| self.has_texts())?;
        let ending = match session.file.line_ending {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
            LineEnding::Cr => "CR",
        };
        Some((self.language().name(), session.file.encoding.label(), ending))
    }
}

/// What is asked about a file that has no lines to merge, or that one side has deleted.
fn question(session: &MergeSessionData, files: &MergeBinarySides) -> MergeQuestion {
    let [mine, theirs, _] = session.sides.each_ref().map(|side| side.name.as_str());
    let file = &session.title;
    let keep = |name: &str| format!("Keep the File of {name}");
    let delete = || "Delete the File".to_owned();
    let nobody = "Nobody but you can know which of the two is right.".to_owned();
    if session.mine_deleted {
        return MergeQuestion { title: format!("{mine} deleted {file}, {theirs} changed it"), says: nobody, answers: [delete(), keep(theirs)] };
    }
    if session.theirs_deleted {
        return MergeQuestion { title: format!("{mine} changed {file}, {theirs} deleted it"), says: nobody, answers: [keep(mine), delete()] };
    }
    let size = |bytes: &[u8]| file_size_text(bytes.len() as u64);
    MergeQuestion {
        title: format!("Both sides changed {file}"),
        says: format!("It has no lines that could be merged. {mine} has {}, {theirs} has {}.", size(&files.mine), size(&files.theirs)),
        answers: [keep(mine), keep(theirs)],
    }
}

#[cfg(test)]
mod tests {
    use horizon_ui::compare::CompareSide;
    use horizon_ui::merge::MergeChoice;

    use super::*;
    use crate::vcs::merge::MergeFile;

    fn session_of(file: MergeFile) -> MergeSessionData {
        MergeSessionData {
            repo: None,
            path: PathBuf::from("a.rs"),
            title: "a.rs".to_owned(),
            sides: [("main", "yours"), ("gate", "theirs"), ("Before", "")].map(|(name, says)| CompareSide::new(name, says)),
            file,
            stages: None,
            mine_deleted: false,
            theirs_deleted: false,
            disk: DiskStamp::default(),
        }
    }

    fn open(file: MergeFile) -> MergeConflictView {
        let mut view = MergeConflictView::default();
        view.set_session(session_of(file));
        view
    }

    #[test]
    fn a_result_is_written_like_the_own_file() {
        let mut view = open(MergeFile::from_three_bytes(b"a\nb", b"a\r\nmine", b"a\ntheirs\n"));
        assert_eq!(view.format(), Some(("Rust", "UTF-8", "CRLF")));
        assert_eq!(view.unresolved_count(), 1);
        view.accept_open(MergeChoice::BothMineFirst);
        assert!(view.queue_save(false));
        let saved = view.take_save_requests();
        assert_eq!((saved[0].bytes.as_slice(), saved[0].unresolved_count, saved[0].stage_after), (&b"a\r\nmine\r\ntheirs"[..], 0, false));
        assert!(!view.asks_host());
    }

    #[test]
    fn a_draft_comes_back_only_over_the_file_it_was_made_for() {
        let file = || MergeFile::from_three_bytes(b"a\n", b"b\n", b"c\n");
        let mut view = open(file());
        assert!(view.draft().is_none(), "nobody has done anything yet");
        view.accept_selected(MergeChoice::Theirs);
        let draft = view.draft().expect("something to keep");
        view.clear_session();
        assert!(view.draft().is_none() && !view.restore_draft(&draft));
        view.set_session(session_of(file()));
        view.set_disk_stamp(DiskStamp { len: 1, ..DiskStamp::default() });
        assert!(!view.restore_draft(&draft), "the file on the disk is another one now");
        view.set_disk_stamp(draft.disk);
        assert!(view.restore_draft(&draft));
        assert_eq!((view.result_text().as_str(), draft.work.text().as_str()), ("c\n", "c\n"));
    }

    #[test]
    fn one_side_of_a_file_without_lines_is_kept_or_deleted() {
        for (deleted, side, bytes, title) in [
            ([false, false], MergeSide::Mine, vec![0, 1], "Both sides changed a.rs"),
            ([false, false], MergeSide::Theirs, vec![0, 1, 2], "Both sides changed a.rs"),
            ([true, false], MergeSide::Mine, vec![0, 1], "main deleted a.rs, gate changed it"),
            ([false, true], MergeSide::Theirs, vec![0, 1, 2], "main changed a.rs, gate deleted it"),
        ] {
            let mut session = session_of(MergeFile::binary(vec![0], vec![0, 1], vec![0, 1, 2]));
            [session.mine_deleted, session.theirs_deleted] = deleted;
            let MergeSides::Files(files) = &session.file.of else { panic!("no lines") };
            assert_eq!(question(&session, files).title, title);
            let mut view = MergeConflictView::default();
            view.set_session(session);
            assert!(!view.queue_save(true) && view.format().is_none());
            assert!(view.queue_side(side));
            let saved = view.take_save_requests();
            assert_eq!((saved[0].delete_file, &saved[0].bytes), (deleted != [false, false], &bytes));
        }
    }

    #[test]
    fn a_file_with_markers_is_opened_too() {
        let marked = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\ntoo\n>>>>>>> other\nb\n";
        let mut view = open(MergeFile::from_markers(marked, crate::editor::TextEncoding::Utf8));
        assert_eq!((view.result_text().as_str(), view.unresolved_count()), ("a\nmine\nb\n", 1));
        view.accept_open(MergeChoice::Theirs);
        assert_eq!(view.result_text(), "a\ntheirs\ntoo\nb\n");
    }
}
