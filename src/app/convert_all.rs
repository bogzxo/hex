//! "Convert All in Project": rewrites the old fields of all materials of a project after an update, all files or none of them.
//!
//! The language server makes the edits, see `quickfix.project` of the HIDL server. It is offered with the quick fixes of an old field,
//! in the Problems panel and where such an error keeps the game from starting. Hex lists the files first and writes them only
//! after "Convert". Undo on the message that follows gives all of them their old text.

use std::path::{Path, PathBuf};
use std::time::Duration;

use hidl_compiler::gameplay::schema;
use horizon_agent::{Folders, NewText};
use horizon_tooling::{Answer, CodeAction, LspPosition, LspRange, PositionEncodingKind, WorkspaceEdit};
use web_time::Instant;

use super::HexApp;
use super::ask::Question;
use super::shell::{NoticeAction, NoticeSeverity};
use crate::bridge::{AppAction, DiagnosticItem};
use crate::tools::lsp::{LspCompleted, RequestId};
use crate::words::counted;

/// Finds an old field in the project and offers to convert them all.
pub(crate) const CONVERT_ALL: &str = "hidl.convert_all";
pub(crate) const CONVERT_ALL_SAYS: &str = "Convert All in Project";
/// Gives the files of the last conversion their old text.
const UNDO: &str = "hidl.undo_convert_all";
/// What the server calls a fix for all files.
const KIND: &str = "quickfix.project";
/// How long the server may take to start and to read the project.
const PATIENCE: Duration = Duration::from_secs(20);
/// How often Hex looks whether the server is ready.
const LOOKS: Duration = Duration::from_millis(50);

/// Whether a problem is an old field that the server can rewrite in the whole project.
pub(crate) fn is_old_field(problem: &DiagnosticItem) -> bool {
    if !problem.is_error() || problem.code() != "P007" {
        return false;
    }
    let members = schema::members("Material3D");
    let mut words = problem.message.split(['\'', '`']).skip(1).step_by(2);
    words.any(|word| {
        word == "triplanar" || schema::in_a_group(members, word).is_some_and(|(group, field)| problem.message.contains(&format!("{}.{}", group.name, field.name)))
    })
}

#[derive(Default)]
pub(super) struct ConvertAll {
    /// A file with an old field that the server hasn't open yet, and until when it may take.
    waits_for: Option<(DiagnosticItem, Instant)>,
    asked: Option<RequestId>,
    /// The new texts that take the last conversion back.
    back: Vec<NewText>,
}

impl HexApp {
    pub(super) fn convert_all_command(&mut self, id: &str) -> bool {
        match id {
            CONVERT_ALL => self.convert_all_start(),
            UNDO => self.convert_all_undo(),
            _ => return false,
        }
        true
    }

    fn convert_all_start(&mut self) {
        let old: Vec<_> = self.tools.all_diagnostics().into_iter().filter(is_old_field).collect();
        let Some(first) = old.first().cloned() else {
            self.set_status("No old material fields in this project", false);
            return;
        };
        // The server answers for a file it has open. Any of them will do.
        let open = old.into_iter().find(|item| self.intelligence_server_ready(&item.path));
        if open.is_none() {
            self.dispatch(AppAction::OpenFileAt { path: first.path.clone(), line: first.line, column: first.column });
        }
        self.convert_all.waits_for = Some((open.unwrap_or(first), Instant::now() + PATIENCE));
        self.convert_all_tick();
    }

    /// Asks the server as soon as it has the file. Once a frame.
    pub(super) fn convert_all_tick(&mut self) {
        let Some((item, until)) = self.convert_all.waits_for.take() else { return };
        self.documents_follow_typing();
        if self.intelligence_server_ready(&item.path) && !self.tools.lsp.change_pending(&item.path) {
            let place = |column: usize| LspPosition::new(u32::try_from(item.line).unwrap_or(u32::MAX), u32::try_from(column).unwrap_or(u32::MAX));
            let range = LspRange::new(place(item.column), place(item.column + item.length));
            self.convert_all.asked = self.tools.request_code_actions(&item.path, range, None);
            if self.convert_all.asked.is_some() {
                return;
            }
        }
        if Instant::now() < until {
            self.convert_all.waits_for = Some((item, until));
        } else {
            self.set_status("The HIDL language server isn't running, so the project can't be converted", true);
        }
    }

    /// When to look again whether the server is ready. Nothing that is drawn changes until then.
    pub(super) fn convert_all_due(&self) -> Option<Duration> {
        self.convert_all.waits_for.is_some().then_some(LOOKS)
    }

    /// Whether the answer of a server was for this.
    pub(super) fn convert_all_answered(&mut self, done: &LspCompleted) -> bool {
        if self.convert_all.asked.take_if(|asked| *asked == done.id).is_none() {
            return false;
        }
        match &done.answer {
            Answer::Actions(actions) => match actions.iter().find(|action| action.kind == KIND) {
                // Every HIDL file counts its columns the same way.
                Some(action) => self.convert_all_offer(&action.edit, PositionEncodingKind::Utf16),
                None => self.set_status("No automatic fix for this field", true),
            },
            Answer::Failed(error) => self.set_status(format!("Language server error: {error}"), true),
            _ => {}
        }
        true
    }

    /// Takes an action that is about the whole project from the menu of quick fixes. `false` for any other.
    pub(super) fn convert_all_takes(&mut self, action: &CodeAction, encoding: PositionEncodingKind) -> bool {
        let is_it = action.kind == KIND;
        if is_it {
            self.convert_all_offer(&action.edit, encoding);
        }
        is_it
    }

    /// Lists the files. Nothing is written before the answer.
    fn convert_all_offer(&mut self, edit: &WorkspaceEdit, encoding: PositionEncodingKind) {
        let folders = Folders::new(self.workspace_folders());
        let texts = match self.texts_with(edit, encoding, &folders) {
            Ok(texts) => texts,
            Err(why) => {
                self.set_status(format!("{CONVERT_ALL_SAYS}: {why}"), true);
                return;
            }
        };
        self.mount_active_editor();
        let changed = |path: &Path, new: &NewText| {
            let lines = new.before.as_deref().unwrap_or_default().lines().count().abs_diff(new.text.lines().count());
            let places = edit.edits.iter().filter(|(of, _)| crate::workspace::paths_same(Path::new(of), path)).map(|(_, edits)| edits.len()).sum::<usize>();
            counted(places.max(lines).max(1), "change")
        };
        let facts = texts.iter().map(|new| (folders.show(&new.path), changed(&new.path, new))).collect();
        let heading = format!("Convert {}?", counted(texts.len(), "File"));
        let message = "Rewrites the old fields of all materials in the project the way this version reads them. Files with unsaved changes stay unsaved.";
        let question = Question::new(CONVERT_ALL, heading, message, ["Convert", "Cancel"]).with_facts(facts);
        self.ask_if(question, move |app| app.convert_all_write(texts));
    }

    fn convert_all_write(&mut self, texts: Vec<NewText>) {
        match self.write_all(texts) {
            Ok(back) => {
                let done = format!("Converted the materials in {}.", counted(back.len(), "file"));
                self.convert_all.back = back;
                self.tools_start_goes_on();
                self.shell_notify(NoticeSeverity::Info, done, vec![NoticeAction::new("Undo", AppAction::RunCommand(UNDO.to_owned()))]);
            }
            Err(why) => self.shell_notify(NoticeSeverity::Error, format!("Can't convert the project. {why}"), Vec::new()),
        }
    }

    fn convert_all_undo(&mut self) {
        let back = std::mem::take(&mut self.convert_all.back);
        if back.is_empty() {
            self.set_status("No conversion to undo", false);
            return;
        }
        let kept = back.clone();
        match self.write_all(back) {
            Ok(done) => self.set_status(format!("Undone, {}", counted(done.len(), "file")), false),
            Err(why) => {
                self.convert_all.back = kept;
                self.shell_notify(NoticeSeverity::Error, format!("Can't undo the conversion. {why}"), Vec::new());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::bridge::Severity;

    const OLD: &str = "scene 3d\nentity Wall {\n    Material3D look { triplanar: true, emissive: 0xff8000 },\n}\n";
    const NEW: &str = "scene 3d\nentity Wall {\n    Material3D look { tile_size: 1, emission: { color: 0xff8000 }, },\n}\n";

    fn problem(message: &str) -> DiagnosticItem {
        DiagnosticItem { path: PathBuf::from("a.scene.hor"), line: 2, column: 4, length: 3, message: message.to_owned(), severity: Severity::Error, source: "hidl".to_owned() }
    }

    #[test]
    fn only_old_fields_of_a_material_are_offered() {
        for (message, is_old) in [
            ("Material3D has no 'emissive'. Use 'emission.color'. (P007)", true),
            ("Material3D has no field 'triplanar'. `tile_size` projects the textures from three sides. (P007)", true),
            ("Use 'fog' instead of 'mist'. (P007)", false),
            ("Material3D has no field 'emissive'. (T019)", false),
        ] {
            assert_eq!(is_old_field(&problem(message)), is_old, "{message}");
        }
    }

    /// The edit that the server sends for these files.
    fn edit(paths: &[&PathBuf]) -> WorkspaceEdit {
        let line = OLD.lines().nth(2).expect("the material");
        let at = |text: &str| u32::try_from(line.find(text).expect("the text")).expect("a column");
        let one = |from: u32, to: u32, new: &str| horizon_tooling::TextEdit { range: LspRange::new(LspPosition::new(2, from), LspPosition::new(2, to)), new_text: new.to_owned() };
        let edits = vec![one(at("triplanar"), at(", emissive"), "tile_size: 1"), one(at("emissive"), at(" },"), "emission: { color: 0xff8000 },")];
        WorkspaceEdit { edits: paths.iter().map(|path| (path.to_string_lossy().into_owned(), edits.clone())).collect(), ..WorkspaceEdit::default() }
    }

    #[test]
    fn a_project_is_converted_after_a_yes_and_taken_back_at_once() {
        let (mut window, folder) = with_a_file("convert-all");
        let project = folder.join("project");
        let files = ["Main.scene.hor", "Post.prefab.hor", "Open.scene.hor"].map(|name| project.join(name));
        files.iter().for_each(|path| fs::write(path, OLD).expect("a file"));
        let read = || files.each_ref().map(|path| fs::read_to_string(path).expect("the file"));
        app(&mut window).editor.open_background(&files[2]).expect("a tab");
        let tabs = app(&mut window).editor.tabs().len();
        let whole = edit(&files.each_ref());

        app(&mut window).convert_all_offer(&whole, PositionEncodingKind::Utf16);
        let asked = app(&mut window).asked().expect("a question");
        assert!(asked.contains("Convert 3 Files?") && files.iter().all(|path| asked.contains(&*path.file_name().expect("a name").to_string_lossy())), "{asked}");
        app(&mut window).answer("Cancel");
        assert_eq!(read(), [OLD; 3], "nothing without the yes");

        app(&mut window).convert_all_offer(&whole, PositionEncodingKind::Utf16);
        app(&mut window).answer("Convert");
        app(&mut window).editor.finish_saves();
        window.frame();
        assert_eq!(read(), [NEW; 3]);
        assert_eq!(app(&mut window).editor.tabs().len(), tabs, "no file is opened for it");
        assert!(app(&mut window).shell_said().contains("Converted the materials in 3 files."));

        app(&mut window).dispatch(AppAction::RunCommand(UNDO.to_owned()));
        app(&mut window).editor.finish_saves();
        window.frame();
        assert_eq!(read(), [OLD; 3]);

        // All or none: one file that somebody changed in the meantime keeps the others as they are.
        app(&mut window).convert_all_offer(&whole, PositionEncodingKind::Utf16);
        assert!(app(&mut window).asked().is_some());
        fs::write(&files[1], "prefab 3d\n").expect("the file");
        app(&mut window).answer("Convert");
        app(&mut window).editor.finish_saves();
        assert_eq!(read(), [OLD, "prefab 3d\n", OLD]);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
