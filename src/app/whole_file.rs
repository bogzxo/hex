//! What the language server does to all of a file, for a command or before the file is saved. It repairs what it can,
//! puts the imports in order and formats.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use horizon_text::{TextDocument, TextPosition};
use horizon_tooling::{Answer, LspPosition, LspRange, PositionEncodingKind};
use web_time::Instant;

use super::HexApp;
use super::tools::CodeActionsSession;
use super::tools::sessions::character_of;
use crate::editor::{EditorTab, TabId};
use crate::tools::lsp::{LspCompleted, RequestId};
use crate::workspace::paths_same;

/// How long a save waits for the formatting before it writes the file as it is. VS Code waits as long.
const FORMAT_WAIT: Duration = Duration::from_millis(750);
/// The same for repairs and imports, for which a server may have to look at other files too.
const ACTION_WAIT: Duration = Duration::from_millis(1500);
/// The most late answers remembered so they are dropped rather than applied to a saved file. Save All can leave one behind
/// for each file.
const MOST_LATE: usize = 1024;

/// What a command asks of the server for all of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WholeFile {
    name: &'static str,
    kind: &'static str,
    /// What is said when there is nothing to do.
    nothing: &'static str,
}

const FIX_ALL: WholeFile =
    WholeFile { name: "Fix All", kind: "source.fixAll", nothing: "No automatic fixes for this file" };
const FIX_PERFORMANCE: WholeFile =
    WholeFile { name: "Fix All Performance Issues", kind: "source.fixAll.hidl", nothing: FIX_ALL.nothing };
const ORGANIZE: WholeFile =
    WholeFile { name: "Organize Imports", kind: "source.organizeImports", nothing: "Imports are already organized" };

/// What happens to a file before it is saved, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Actions(WholeFile),
    Format,
}

/// A file that the language server gets ready for a save.
struct FileSteps {
    request: RequestId,
    step: Step,
    left: VecDeque<Step>,
    tab: TabId,
    path: PathBuf,
    /// `TextDocument::version()` it was asked about. After more typing the answer is about another text.
    version: u64,
    deadline: Instant,
}

/// What follows when the files are ready.
enum Then {
    Save(TabId),
    /// It is in its new file already. What the steps changed comes after it.
    SavedAs(TabId),
    SaveAll,
    /// What closes these tabs, or the window with them, is done again and saves them.
    Close(Vec<TabId>, Box<dyn FnOnce(&mut HexApp)>),
}

/// A save that waits for the language server.
struct WaitingSave {
    files: Vec<FileSteps>,
    then: Then,
    /// Why a step didn't happen.
    refused: Option<String>,
}

#[derive(Default)]
pub(super) struct WholeFileState {
    save: Option<WaitingSave>,
    /// The tabs that close now and went through their steps.
    ready_to_close: Vec<TabId>,
    /// Requests whose save went ahead without them.
    late: Vec<RequestId>,
    asked: Option<(RequestId, WholeFile)>,
    /// A chosen action whose edit the server is still preparing.
    preparing: Option<(RequestId, CodeActionsSession)>,
}

/// All of a text, as a server counts it.
fn all_of(document: &TextDocument, encoding: PositionEncodingKind) -> LspRange {
    let last = document.lines().len().saturating_sub(1);
    let line = document.line_at(last);
    LspRange::new(LspPosition::new(0, 0), character_of(line, TextPosition::new(last, line.len()), encoding))
}

impl HexApp {
    // -- the commands --------------------------------------------------------------------------

    /// `lsp.fix_all`, `lsp.organize_imports` and `hidl.fix_all_performance`. False for any other command.
    pub(super) fn whole_file_command(&mut self, id: &str) -> bool {
        let what = match id {
            "lsp.fix_all" => FIX_ALL,
            "lsp.organize_imports" => ORGANIZE,
            "hidl.fix_all_performance" => FIX_PERFORMANCE,
            _ => return false,
        };
        let Some(mark) = self.tools_request_origin(None) else {
            return true;
        };
        self.mount_active_editor();
        if what == FIX_PERFORMANCE && mark.path.extension().is_none_or(|end| end != "hor") {
            self.set_status(format!("{} supports only HIDL files (.hor)", what.name), true);
            return true;
        }
        match self.whole_file_ask(&mark.path, what.kind) {
            Some(request) => {
                self.tools_keep_mark(Some(request), mark);
                self.whole_file.asked = Some((request, what));
            }
            None if self.tools.lsp.server_key_of_document(&mark.path).is_some() => {
                self.set_status(format!("The language server of this file doesn't support {}", what.name), true);
            }
            None => self.tools_notify_no_server(&mark.path, what.name),
        }
        true
    }

    /// Asks for what a server can do of a kind to the file in front.
    fn whole_file_ask(&mut self, path: &Path, kind: &str) -> Option<RequestId> {
        // The answer has to be about the text as it is now, also when it changed in this frame.
        self.documents_follow_typing();
        let encoding = self.tools.lsp.position_encoding_of(path);
        let range = self.with_editor(|ed| {
            let tab = ed.tabs().iter().find(|tab| !tab.is_diff() && tab.path().is_some_and(|it| paths_same(it, path)))?;
            Some(all_of(tab.document(), encoding))
        });
        self.mount_active_editor();
        self.tools.request_code_actions(path, range?, Some(kind))
    }

    fn whole_file_take(&mut self, done: &LspCompleted, what: WholeFile) {
        let mark = self.tools_state.intelligence.marks.remove(&done.id);
        let action = match &done.answer {
            Answer::Actions(actions) => actions.first().cloned(),
            Answer::Failed(error) => {
                self.set_status(format!("Language server error: {error}"), true);
                return;
            }
            _ => return,
        };
        let (Some(action), Some(mark)) = (action, mark) else {
            self.set_status(what.nothing, false);
            return;
        };
        if !self.tools_mark_is_current(&mark) {
            self.set_status(format!("The file has changed. Run {} again.", what.name), true);
            return;
        }
        self.tools_state.intelligence.code_actions = Some(CodeActionsSession { mark, actions: vec![action] });
        self.intelligence_run_action(0);
        self.mount_active_editor();
    }

    // -- actions that the server prepares later ------------------------------------------------

    /// Asks for the edit of an action that has none yet. Servers name what they could do and work it out only for the
    /// one that is chosen. False when it has what it needs.
    pub(super) fn whole_file_prepare(&mut self, session: &CodeActionsSession, index: usize) -> bool {
        let Some(action) = session.actions.get(index) else {
            return false;
        };
        let Some(item) = action.resolve_item.clone().filter(|_| action.edit.is_empty()) else {
            return false;
        };
        let Some(request) = self.tools.resolve_code_action_item(&session.mark.path, item) else {
            return false;
        };
        let chosen = CodeActionsSession { mark: session.mark.clone(), actions: vec![action.clone()] };
        self.whole_file.preparing = Some((request, chosen));
        true
    }

    fn whole_file_prepared(&mut self, done: &LspCompleted, mut session: CodeActionsSession) {
        let Answer::ActionResolved(Some(ready)) = &done.answer else {
            self.set_status("The language server couldn't prepare this fix. Request quick fixes again.", true);
            return;
        };
        let action = &mut session.actions[0];
        action.edit = ready.edit.clone();
        action.command = ready.command.clone().or(action.command.take());
        action.resolve_item = None;
        self.tools_state.intelligence.code_actions = Some(session);
        self.intelligence_run_action(0);
        self.mount_active_editor();
    }

    // -- before a save -------------------------------------------------------------------------

    /// Save (Ctrl+S) of the file in front when the settings want something of the server first. Each of it is one
    /// step to undo. An answer that comes late or for a text that was typed into meanwhile is dropped.
    ///
    /// False, and nothing done, when no setting wants anything or no server can do it: the caller saves straight
    /// away. The same goes for the others below. Auto Save and the saves before a build or a run never come here, the
    /// first because a text that is typed isn't rewritten under the caret, the second because the build waits for the files.
    pub(super) fn whole_file_before_save(&mut self) -> bool {
        let Some(tab) = self.editor.active_tab().map(EditorTab::id) else {
            return false;
        };
        let now = self.whole_file_version(tab);
        let waits = self.whole_file.save.as_ref().is_some_and(|save| {
            matches!(save.then, Then::Save(of) | Then::SavedAs(of) if of == tab) && save.files.iter().all(|file| Some(file.version) == now)
        });
        waits || self.whole_file_start(&[tab], Then::Save(tab))
    }

    /// Save All.
    pub(super) fn whole_file_before_save_all(&mut self) -> bool {
        if self.whole_file.save.as_ref().is_some_and(|save| matches!(save.then, Then::SaveAll)) {
            return true;
        }
        let changed: Vec<TabId> = self.with_editor(|ed| ed.tabs().iter().filter(|tab| tab.is_dirty()).map(EditorTab::id).collect());
        self.mount_active_editor();
        self.whole_file_start(&changed, Then::SaveAll)
    }

    /// Save As. The server only knows the file under its new name, so this comes after it and saves once more.
    pub(super) fn whole_file_after_save_as(&mut self) {
        if let Some(tab) = self.editor.active_tab().map(EditorTab::id) {
            self.whole_file_start(&[tab], Then::SavedAs(tab));
        }
    }

    /// The tabs are saved because they close. Whatever closes them is done again when they are ready.
    pub(super) fn whole_file_before_close(&mut self, tabs: &[TabId]) -> bool {
        if self.whole_file.ready_to_close == tabs {
            return false;
        }
        let Some(again) = self.done_again_later() else {
            return false;
        };
        self.whole_file_start(tabs, Then::Close(tabs.to_vec(), again))
    }

    /// Whether a save waits for its steps.
    pub(super) fn whole_file_waits(&self) -> bool {
        self.whole_file.save.is_some()
    }

    /// Whether these tabs close as soon as their files are ready.
    pub(super) fn whole_file_closes(&self, tabs: &[TabId]) -> bool {
        self.whole_file.save.as_ref().is_some_and(|save| matches!(&save.then, Then::Close(of, _) if of == tabs))
    }

    /// Asks for the first step of each file. Another save that waits goes ahead with its files as they are.
    fn whole_file_start(&mut self, tabs: &[TabId], then: Then) -> bool {
        let steps: VecDeque<Step> = {
            let settings = self.settings.borrow();
            let wanted = [
                (settings.fix_all_on_save, Step::Actions(FIX_ALL)),
                (settings.organize_imports_on_save, Step::Actions(ORGANIZE)),
                (settings.format_on_save, Step::Format),
            ];
            wanted.into_iter().filter(|(on, _)| *on).map(|(_, step)| step).collect()
        };
        if steps.is_empty() {
            return false;
        }
        if let Some(before) = self.whole_file.save.take() {
            for file in &before.files {
                self.whole_file_forget(file.request);
            }
            if !matches!((&before.then, &then), (Then::Save(of), Then::Save(tab)) if of == tab) {
                self.whole_file_go_on(before.then, before.refused);
            }
        }
        let known: Vec<(TabId, PathBuf)> = self.with_editor(|ed| {
            let of = |id: &TabId| {
                let (_, tab) = ed.tab_by_id(*id)?;
                let path = tab.path().filter(|_| !tab.is_diff() && !tab.is_read_only())?;
                Some((*id, path.to_path_buf()))
            };
            tabs.iter().filter_map(of).collect()
        });
        self.mount_active_editor();
        let mut files = Vec::new();
        for (tab, path) in known {
            let mut left = steps.clone();
            if let Some((step, request, version)) = self.whole_file_next(tab, &path, &mut left) {
                files.push(FileSteps { request, step, left, tab, path, version, deadline: Instant::now() + step.wait() });
            }
        }
        if files.is_empty() {
            return false;
        }
        self.whole_file.save = Some(WaitingSave { files, then, refused: None });
        true
    }

    /// Asks for the first of the steps that the server knows.
    fn whole_file_next(&mut self, tab: TabId, path: &Path, left: &mut VecDeque<Step>) -> Option<(Step, RequestId, u64)> {
        let tab_size = self.settings.borrow().tab_size.max(1) as u32;
        let known = self.with_editor(|ed| {
            let document = ed.tab_by_id(tab)?.1.document();
            Some((document.version(), super::formatting::steps_of(document, tab_size)))
        });
        self.mount_active_editor();
        let (version, (size, spaces)) = known?;
        while let Some(step) = left.pop_front() {
            let request = match step {
                Step::Actions(what) => self.whole_file_ask(path, what.kind),
                Step::Format => self.tools.request_format(path, size, spaces),
            };
            if let Some(request) = request {
                return Some((step, request, version));
            }
        }
        None
    }

    /// For `tools_handle_lsp_response`, first thing. True when the answer was for one of the commands here, for an action
    /// that was being prepared or for a save.
    pub(super) fn whole_file_answered(&mut self, done: &LspCompleted) -> bool {
        if self.convert_all_answered(done) {
            return true;
        }
        if let Some((_, what)) = self.whole_file.asked.take_if(|asked| asked.0 == done.id) {
            self.whole_file_take(done, what);
            return true;
        }
        if let Some((_, session)) = self.whole_file.preparing.take_if(|asked| asked.0 == done.id) {
            self.whole_file_prepared(done, session);
            return true;
        }
        if let Some(at) = self.whole_file.late.iter().position(|id| *id == done.id) {
            self.whole_file.late.remove(at);
            return true;
        }
        let is_for = |file: &FileSteps| file.request == done.id;
        let Some(mut save) = self.whole_file.save.take_if(|save| save.files.iter().any(is_for)) else {
            return false;
        };
        let at = save.files.iter().position(is_for).expect("just seen");
        let (next, refused) = self.whole_file_go_through(save.files.swap_remove(at), &done.answer);
        save.files.extend(next);
        save.refused = refused.or(save.refused);
        if save.files.is_empty() {
            self.whole_file_go_on(save.then, save.refused);
        } else {
            self.whole_file.save = Some(save);
        }
        true
    }

    /// Writes an answer into its file and asks for the next step: the file if there is one, and why this step didn't happen.
    fn whole_file_go_through(&mut self, mut file: FileSteps, answer: &Answer) -> (Option<FileSteps>, Option<String>) {
        // It was closed or typed into while the server thought about it.
        if self.whole_file_version(file.tab) != Some(file.version) {
            return (None, None);
        }
        let mut refused = None;
        match self.whole_file_step(&file.path, answer) {
            Ok(Some(request)) => {
                file.request = request;
                return (Some(file), None);
            }
            Ok(None) => {}
            Err(why) => {
                let step = match file.step {
                    Step::Actions(what) => what.name,
                    Step::Format => "Format",
                };
                let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                refused = Some(format!("Saved {name} without {step}: {why}"));
            }
        }
        if !file.left.is_empty() && self.whole_file_version(file.tab) != Some(file.version) {
            // The next answer has to be about the text as it is now.
            let lines = self.with_editor(|ed| ed.tab_by_id(file.tab).map(|(_, tab)| tab.document().lines().to_vec()));
            self.mount_active_editor();
            if let Some(lines) = lines {
                self.tools_on_document_edited(&file.path, lines);
            }
        }
        let next = self.whole_file_next(file.tab, &file.path, &mut file.left);
        let next = next.map(|(step, request, version)| {
            let deadline = Instant::now() + step.wait();
            FileSteps { request, step, version, deadline, ..file }
        });
        (next, refused)
    }

    fn whole_file_version(&mut self, tab: TabId) -> Option<u64> {
        let version = self.with_editor(|ed| ed.tab_by_id(tab).map(|(_, tab)| tab.document().version()));
        self.mount_active_editor();
        version
    }

    /// Writes into the text what a server answered. The number of a request when the edit is still to come, or why it
    /// can't be.
    fn whole_file_step(&mut self, path: &Path, answer: &Answer) -> Result<Option<RequestId>, String> {
        let action = match answer {
            Answer::Edits(Some(edits)) => {
                return self.tools_apply_text_edits(path, edits).map(|()| None).map_err(|refusal| refusal.to_string());
            }
            Answer::Actions(actions) => actions.first(),
            Answer::ActionResolved(action) => action.as_ref(),
            _ => None,
        };
        let Some(action) = action else {
            return Ok(None);
        };
        let edit = &action.edit;
        if edit.is_empty()
            && let Some(item) = &action.resolve_item
        {
            return Ok(self.tools.resolve_code_action_item(path, item.clone()));
        }
        // A save changes the file that is saved and no other.
        let own = |name: &String| paths_same(Path::new(name), path);
        if edit.invalid || !edit.operations.is_empty() || !edit.edits.keys().all(own) {
            return Err("it would also change other files".to_owned());
        }
        for edits in edit.edits.values() {
            self.tools_apply_text_edits(path, edits).map_err(|refusal| refusal.to_string())?;
        }
        Ok(None)
    }

    /// Per frame: a file whose server hasn't answered is saved as it is. The steps that are left for it are skipped too,
    /// because the server has its hands full.
    pub(super) fn whole_file_tick(&mut self) {
        let now = Instant::now();
        let is_late = |file: &FileSteps| now >= file.deadline;
        let Some(mut save) = self.whole_file.save.take_if(|save| save.files.iter().any(is_late)) else {
            return;
        };
        for file in save.files.extract_if(.., |file| is_late(file)) {
            self.whole_file_forget(file.request);
        }
        if save.files.is_empty() {
            self.whole_file_go_on(save.then, save.refused);
        } else {
            self.whole_file.save = Some(save);
        }
    }

    /// When a waiting save goes ahead by itself. An idle window has to wake for it.
    pub(super) fn whole_file_due(&self) -> Option<Duration> {
        let first = self.whole_file.save.as_ref()?.files.iter().map(|file| file.deadline).min()?;
        Some(first.saturating_duration_since(Instant::now()))
    }

    fn whole_file_forget(&mut self, request: RequestId) {
        let late = &mut self.whole_file.late;
        if late.len() >= MOST_LATE {
            late.remove(0);
        }
        late.push(request);
    }

    /// Saves, now that the files are ready or have waited long enough.
    fn whole_file_go_on(&mut self, then: Then, refused: Option<String>) {
        match then {
            Then::Save(tab) => self.documents_save_tab(tab),
            Then::SavedAs(tab) => {
                let is_dirty = self.with_editor(|ed| ed.tab_by_id(tab).is_some_and(|(_, tab)| tab.is_dirty()));
                self.mount_active_editor();
                if is_dirty {
                    self.documents_save_tab(tab);
                }
            }
            Then::SaveAll => self.save_all(),
            Then::Close(tabs, again) => {
                self.whole_file.ready_to_close = tabs;
                again(self);
                self.whole_file.ready_to_close.clear();
            }
        }
        if let Some(why) = refused {
            self.set_status(why, true);
        }
    }
}

impl Step {
    fn wait(self) -> Duration {
        match self {
            Self::Actions(_) => ACTION_WAIT,
            Self::Format => FORMAT_WAIT,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};

    use super::*;
    use crate::app::shortcut_tests::{TEXT, app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;
    use crate::tools::lsp::ServerOverPipes;

    /// A window with a file that a server knows.
    fn served(name: &str) -> (Window, PathBuf, PathBuf, ServerOverPipes) {
        let (mut window, folder) = with_a_file(name);
        let file = folder.join("project/main.rs");
        let lines = TEXT.split('\n').map(str::to_owned).collect();
        let server = app(&mut window).tools.lsp.open_over_pipes(&file, lines);
        assert_eq!(server.text(), TEXT);
        (window, folder, file, server)
    }

    fn until(window: &mut Window, what: &str, done: impl Fn(&mut HexApp) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(app(window)) {
            assert!(Instant::now() < end, "{what} never comes, {:?}", app(window).status_info().message);
            std::thread::sleep(Duration::from_millis(2));
            window.frame();
        }
    }

    fn text(hex: &mut HexApp) -> String {
        hex.with_mounted_editor(|code| code.document().text()).expect("the file")
    }

    fn is_dirty(hex: &mut HexApp) -> bool {
        let dirty = hex.with_editor(|editor| editor.active_tab().expect("a tab").is_dirty());
        hex.mount_active_editor();
        dirty
    }

    fn saves(window: &mut Window) {
        app(window).dispatch(AppAction::SaveActive);
        until(window, "the save", |hex| hex.whole_file.save.is_none() && !is_dirty(hex));
        app(window).editor.finish_saves();
        window.frame();
    }

    /// Each step of this server writes a word at the start of the file, so the last one stands first.
    #[test]
    fn a_save_repairs_then_sorts_the_imports_then_formats() {
        let (mut window, folder, file, _server) = served("save-steps");
        {
            let mut settings = app(&mut window).settings.borrow_mut();
            (settings.fix_all_on_save, settings.organize_imports_on_save, settings.format_on_save) = (true, true, true);
        }
        saves(&mut window);
        let saved = fs::read_to_string(&file).expect("the file");
        let rest = format!("sorted repaired {TEXT}");
        assert!(saved.strip_suffix(&rest).is_some_and(|formatted| formatted.ends_with(" project ")), "{saved}");

        // Each of them is one step to take back.
        for left in [format!("sorted repaired {TEXT}"), format!("repaired {TEXT}"), TEXT.to_owned()] {
            app(&mut window).dispatch(AppAction::Undo);
            assert_eq!(text(app(&mut window)), left);
        }
        window.frame();
        app(&mut window).settings.borrow_mut().format_on_save = false;
        app(&mut window).settings.borrow_mut().fix_all_on_save = false;
        saves(&mut window);
        assert_eq!(fs::read_to_string(&file).expect("the file"), format!("sorted {TEXT}"));
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_save_waits_neither_for_a_busy_server_nor_against_new_text() {
        let (mut window, folder, file, server) = served("save-late");
        {
            let mut settings = app(&mut window).settings.borrow_mut();
            (settings.fix_all_on_save, settings.organize_imports_on_save, settings.format_on_save) = (true, true, true);
        }
        window.types("x");
        let typed = text(app(&mut window));
        let held = server.hold_back();
        let hex = app(&mut window);
        hex.dispatch(AppAction::SaveActive);
        let save = hex.whole_file.save.as_mut().expect("the pending code action");
        assert_eq!(save.files[0].step, Step::Actions(FIX_ALL));
        save.files[0].deadline = Instant::now();
        hex.whole_file_tick();
        assert!(hex.whole_file.save.is_none(), "the first timeout skips the remaining steps");
        hex.editor.finish_saves();
        assert_eq!(fs::read_to_string(&file).expect("the file"), typed);

        // What was typed while the server thought is saved, and its answer is not for this text.
        window.types("y");
        app(&mut window).dispatch(AppAction::SaveActive);
        assert!(app(&mut window).whole_file.save.is_some(), "it waits");
        window.types("z");
        let typed = text(app(&mut window));
        drop(held);
        until(&mut window, "the save", |hex| hex.whole_file.save.is_none());
        app(&mut window).editor.finish_saves();
        for _ in 0..20 {
            window.frame();
        }
        assert_eq!(fs::read_to_string(&file).expect("the file"), typed);
        assert_eq!(text(app(&mut window)), typed);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// `main.rs` and `other.rs`, both changed and both known to a server, `other.rs` in front.
    fn two_changed(name: &str) -> (Window, PathBuf, [PathBuf; 2], [ServerOverPipes; 2]) {
        let (mut window, folder, main, first) = served(name);
        window.types("x");
        let other = folder.join("project/other.rs");
        fs::write(&other, TEXT).expect("a file");
        app(&mut window).open_file_at(other.clone(), None, None);
        let lines = TEXT.split('\n').map(str::to_owned).collect();
        let second = app(&mut window).tools.lsp.open_over_pipes(&other, lines);
        window.frame();
        window.click(800.0, 300.0);
        window.types("y");
        {
            let mut settings = app(&mut window).settings.borrow_mut();
            (settings.fix_all_on_save, settings.organize_imports_on_save) = (true, true);
        }
        (window, folder, [main, other], [first, second])
    }

    /// Files with a new name in `project` go to the server that already runs there. Tests start none, so the program that is named
    /// for it is only one that exists.
    fn serve_new_files(window: &mut Window, project: &Path) {
        let mut spec = crate::tools::catalog::default_server_catalog().remove(0);
        (spec.extensions, spec.args) = (vec![".rs".to_owned()], vec!["--list".to_owned()]);
        spec.needs_patterns.clear();
        let program = std::env::current_exe().expect("this program").display().to_string();
        let hex = app(window);
        hex.tools_trust(&[project.to_path_buf()]);
        hex.tools.catalog.set_command_override(spec.name.clone(), program);
        hex.tools.catalog.register_server(spec);
    }

    /// What the steps made of a file, which has `letter` typed into it.
    fn is_repaired_and_sorted(file: &Path, letter: char) -> bool {
        let text = fs::read_to_string(file).expect("the file");
        text.strip_prefix("sorted repaired ").is_some_and(|rest| rest != TEXT && rest.replacen(letter, "", 1) == TEXT)
    }

    #[test]
    fn save_all_repairs_and_sorts_every_file() {
        let (mut window, folder, [main, other], servers) = two_changed("save-all-steps");
        app(&mut window).dispatch(AppAction::SaveAll);
        until(&mut window, "the saves", |hex| hex.whole_file.save.is_none());
        app(&mut window).editor.finish_saves();
        window.frame();
        assert!(is_repaired_and_sorted(&main, 'x') && is_repaired_and_sorted(&other, 'y'));

        // A server that is busy holds back none of them for long.
        let held = servers[1].hold_back();
        window.types("z");
        let start = Instant::now();
        app(&mut window).dispatch(AppAction::SaveAll);
        until(&mut window, "the saves", |hex| hex.whole_file.save.is_none());
        assert!(start.elapsed() < ACTION_WAIT + FORMAT_WAIT, "one wait and not one for each step");
        app(&mut window).editor.finish_saves();
        assert!(fs::read_to_string(&other).expect("the file").contains('z'));
        drop(held);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_that_closes_is_repaired_and_sorted_when_it_is_saved() {
        let (mut window, folder, [main, other], _servers) = two_changed("save-close-steps");
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        window.frame();
        app(&mut window).answer("Save");
        assert_eq!(app(&mut window).editor.tabs().len(), 2, "it waits for the server");
        // Whoever closes it again meanwhile isn't asked again.
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        assert!(app(&mut window).asked().is_none());
        until(&mut window, "the end of the tab", |hex| hex.editor.tabs().len() == 1);
        assert!(app(&mut window).asked().is_none());
        assert!(is_repaired_and_sorted(&other, 'y'));
        assert_eq!(fs::read_to_string(&main).expect("the file"), TEXT, "only what closes is saved");

        // Nothing is repaired in a file whose changes are thrown away.
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        window.frame();
        app(&mut window).answer("Don't Save");
        assert!(app(&mut window).editor.tabs().is_empty() && app(&mut window).whole_file.save.is_none());
        assert_eq!(fs::read_to_string(&main).expect("the file"), TEXT);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_with_a_new_name_is_repaired_and_sorted() {
        let dialogs = Arc::new(InjectableDialogs::default());
        let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
        let (mut window, folder, [_, other], _servers) = two_changed("save-as-steps");
        serve_new_files(&mut window, &folder.join("project"));
        let new = folder.join("project/new.rs");
        dialogs.push_save_file(Some(new.to_string_lossy().into_owned()));
        app(&mut window).dispatch(AppAction::SaveActiveAs);
        until(&mut window, "the save", |hex| hex.whole_file.save.is_none() && !is_dirty(hex));
        app(&mut window).editor.finish_saves();
        window.frame();
        assert!(is_repaired_and_sorted(&new, 'y'));
        assert_eq!(fs::read_to_string(&other).expect("the file"), TEXT);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// The server names the action and works its edit out only when it is chosen.
    #[test]
    fn a_fix_that_the_server_prepares_later_is_asked_for() {
        let (mut window, folder, _, _server) = served("later-fix");
        app(&mut window).dispatch(AppAction::RunCommand("lsp.code_actions".to_owned()));
        until(&mut window, "the menu", |hex| hex.shell_tab_menu_open());
        crate::app::tab_tests::tap(&mut window, horizon_input::Key::Enter);
        until(&mut window, "the fix", |hex| text(hex) == format!("prepared {TEXT}"));

        for (command, word) in [("lsp.organize_imports", "sorted"), ("lsp.fix_all", "repaired")] {
            let before = text(app(&mut window));
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            until(&mut window, command, |hex| text(hex) == format!("{word} {before}"));
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
