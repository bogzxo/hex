//! The project as the tools for code see it, with what is open in the window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon_agent::place::real;
use horizon_agent::{Cancel, Change, Changed, Folders, Level, NewText, NoServer, Problem, Project, Served, code};
use horizon_tooling::{Answer as Reply, LanguageServer, PendingRequest, PositionEncodingKind, WorkspaceEdit};
use serde_json::Value;

use super::change::written_beside;
use super::host::{Host, caller};
use crate::app::HexApp;
use crate::bridge::Severity;
use crate::editor::read_document_file;
use crate::tools::lifecycle::{DocumentLifecycleOutcome, ServerSelection};
use crate::workspace::paths_same;

/// The most files that are open in a language server only for the tools.
const MOST_OPENED: usize = 40;
/// How long rustup and others may take to say whether a server is there.
const FOR_A_PROGRAM: Duration = Duration::from_secs(20);

/// One chat's view of the project.
pub(super) struct Desk {
    pub(super) host: Arc<Host>,
    pub(super) chat: Option<u64>,
}

/// Whether a language server has a file.
pub(super) enum Serving {
    Here(Served),
    /// It isn't known yet whether the server is installed.
    Asking,
    No(NoServer),
}

/// The text of a file on the disk with `\n` line endings.
pub(super) fn read_disk(path: &Path) -> Result<String, String> {
    let file = read_document_file(path).map_err(|why| why.to_string())?;
    if file.contains_nul {
        return Err(format!("{} isn't text.", path.file_name().unwrap_or_default().to_string_lossy()));
    }
    Ok(file.text.to_string())
}

fn hash_of(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn lines_of(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_owned).collect()
}

impl Project for Desk {
    fn folders(&self) -> Folders {
        self.host.folders()
    }

    fn text(&self, path: &Path) -> Result<String, String> {
        let asked = path.to_path_buf();
        match self.host.in_window(move |hex| hex.agent_unsaved_text(&asked))? {
            Some(text) => Ok(text),
            None => read_disk(path),
        }
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        let unsaved = self.host.in_window(|hex| hex.agent_unsaved()).unwrap_or_default();
        unsaved.into_iter().map(|path| real(&path).unwrap_or(path)).collect()
    }

    fn server(&self, path: &Path) -> Result<Served, NoServer> {
        let text = read_disk(path).map_err(NoServer::Off)?;
        let end = Instant::now() + FOR_A_PROGRAM;
        loop {
            let (asked, text) = (path.to_path_buf(), text.clone());
            match self.host.in_window(move |hex| hex.agent_serve(&asked, &text)).map_err(NoServer::Off)? {
                Serving::Here(served) => return Ok(served),
                Serving::No(why) => return Err(why),
                Serving::Asking if Instant::now() >= end => {
                    return Err(NoServer::Off("It isn't known yet whether the language server is installed. Ask again in a moment.".to_owned()));
                }
                Serving::Asking => std::thread::sleep(Duration::from_millis(150)),
            }
        }
    }

    fn servers(&self) -> Vec<Arc<LanguageServer>> {
        self.host.in_window(|hex| hex.tools.lsp.servers()).unwrap_or_default()
    }

    fn busy(&self, path: &Path) -> Option<String> {
        let path = path.to_path_buf();
        self.host.in_window(move |hex| hex.tools.lsp.work_of(&path).map(str::to_owned)).ok().flatten()
    }

    fn problems(&self, path: Option<&Path>) -> Vec<Problem> {
        let found = self.host.in_window(|hex| hex.tools.lsp.diagnostics_as_items()).unwrap_or_default();
        // Servers write a path in their own way.
        let mut places: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut problems = Vec::with_capacity(found.len());
        for item in found {
            let place = places.entry(item.path).or_insert_with_key(|path| real(path).unwrap_or_else(|| path.clone()));
            if path.is_some_and(|path| path != place) {
                continue;
            }
            problems.push(Problem {
                path: place.clone(),
                line: u32::try_from(item.line + 1).unwrap_or(u32::MAX),
                column: u32::try_from(item.column + 1).unwrap_or(u32::MAX),
                level: match item.severity {
                    Severity::Error => Level::Error,
                    Severity::Warning => Level::Warning,
                    Severity::Info | Severity::Hint => Level::Hint,
                },
                message: item.message,
                source: item.source,
            });
        }
        problems
    }

    fn has_seen(&self, path: &Path) {
        self.host.touched().seen(path, caller(self.chat));
    }

    fn meanwhile(&self, path: &Path) -> Option<String> {
        let (path, who) = (path.to_path_buf(), caller(self.chat));
        self.host.in_window(move |hex| hex.agent_meanwhile(&path, who)).ok().flatten()
    }

    fn is_checked(&self, path: &Path) -> bool {
        let path = path.to_path_buf();
        // When the window is gone nothing gets checked any more, so nobody should wait for it.
        self.host.in_window(move |hex| hex.tools.lsp.is_checked(&path)).unwrap_or(true)
    }

    fn change(&self, change: Change) -> Result<Changed, String> {
        let who = caller(self.chat);
        match change {
            Change::Texts(texts) => self.write(texts),
            Change::Server { edit, encoding } => self.make_edit(*edit, encoding),
            Change::Move { from, to } => self.rename_file(&from, &to),
            Change::Delete { path, before } => self.host.in_window(move |hex| hex.agent_delete(&path, &before, who))?.map(|()| Changed::default()),
        }
    }

    fn run_command(&self, served: &Served, command: &Value, cancel: &Cancel) -> Result<Changed, String> {
        let who = caller(self.chat);
        self.host.in_window(move |hex| hex.agent_tools.command = Some((who, Changed::default())))?;
        let ran = code::answer_of(served.server.execute_command(command), cancel);
        let changed = self.host.in_window(|hex| hex.agent_tools.command.take())?;
        ran?;
        Ok(changed.map(|(_, changed)| changed).unwrap_or_default())
    }
}

impl Desk {
    /// Gives files their new texts. The slow part of it is done here and not in the window.
    fn write(&self, mut texts: Vec<NewText>) -> Result<Changed, String> {
        let formatted = if self.host.in_window(|hex| hex.settings.borrow().format_on_save)? { formatted(&mut texts) } else { Vec::new() };
        let (ready, who) = (written_beside(&texts), caller(self.chat));
        let changed = self.host.in_window(move |hex| {
            hex.editor.ready = ready;
            let changed = hex.agent_write(texts, who);
            hex.editor.ready.clear();
            changed
        })?;
        changed.map(|changed| Changed { formatted, ..changed })
    }

    /// Makes the change that a language server wants.
    fn make_edit(&self, edit: WorkspaceEdit, encoding: PositionEncodingKind) -> Result<Changed, String> {
        let who = caller(self.chat);
        if !edit.operations.is_empty() {
            return self.host.in_window(move |hex| hex.agent_make_edit(&edit, encoding, who))?;
        }
        self.write(self.host.in_window(move |hex| hex.agent_texts_of(&edit, encoding))??)
    }

    /// A file gets another name, and then everything that names it, as the language servers say.
    fn rename_file(&self, from: &Path, to: &Path) -> Result<Changed, String> {
        let (old, new) = (from.to_path_buf(), to.to_path_buf());
        let is_folder = from.is_dir();
        let files = vec![(old.clone(), new.clone(), is_folder)];
        let asked: Vec<(PositionEncodingKind, PendingRequest)> = self.host.in_window(move |hex| hex.agent_move(&old, &new, is_folder))??;
        let mut changed = Changed { files: vec![to.to_path_buf()], ..Changed::default() };
        for (encoding, asked) in asked {
            let Ok(Some(Reply::Rename(Some(mut edit)))) = code::answer_of(Some(asked), &Cancel::default()) else {
                continue;
            };
            crate::app::tools::follow(&mut edit, &files);
            if edit.is_empty() {
                continue;
            }
            let followed = self.make_edit(edit, encoding).map_err(|why| format!("The file has its new name, but what names it doesn't: {why}"))?;
            changed.files.extend(followed.files);
            changed.not_saved.extend(followed.not_saved);
        }
        changed.files.sort();
        changed.files.dedup();
        Ok(changed)
    }
}

/// Brings what is written in HIDL into the form that saving gives it, and says which files that changed. One with a mistake stays as
/// it is, and so does one with text that the person hasn't saved.
fn formatted(texts: &mut [NewText]) -> Vec<PathBuf> {
    let is_hidl = |new: &&mut NewText| new.path.extension().is_some_and(|end| end == "hor");
    let is_saved = |new: &&mut NewText| new.before.as_ref().is_none_or(|before| read_disk(&new.path).is_ok_and(|disk| disk == *before));
    let mut changed = Vec::new();
    for new in texts.iter_mut().filter(is_hidl).filter(is_saved) {
        if let Ok(text) = hidl_syntax::formatter::format_bytes(new.text.as_bytes())
            && text != new.text
        {
            new.text = text;
            changed.push(new.path.clone());
        }
    }
    changed
}

impl HexApp {
    /// The files with text that isn't saved.
    fn agent_unsaved(&self) -> Vec<PathBuf> {
        let tabs = self.editor.tabs().iter().filter(|tab| !tab.is_diff() && !tab.is_placeholder() && self.documents_is_unsaved(tab));
        let mut all: Vec<PathBuf> = tabs.filter_map(|tab| tab.path().map(Path::to_path_buf)).collect();
        all.extend(self.engine_unsaved());
        all
    }

    /// The text of a file in its tab or in the Engine workspace, if it isn't saved.
    pub(in crate::app) fn agent_unsaved_text(&mut self, path: &Path) -> Option<String> {
        if let Some(text) = self.engine_unsaved_text(path) {
            return Some(text);
        }
        if !self.agent_unsaved().iter().any(|it| paths_same(it, path)) {
            return None;
        }
        let text = self.with_editor(|editor| Some(crate::app::tools::tab_of(editor, path)?.document().text()));
        self.mount_active_editor();
        text
    }

    /// Makes sure that the language server of a file has its present text. `disk` is the one on the disk.
    fn agent_serve(&mut self, path: &Path, disk: &str) -> Serving {
        self.documents_follow_typing();
        let has_tab = crate::app::tools::tab_of(&self.editor, path).is_some();
        if self.tools.lsp.document_server_key(path).is_none() {
            let lang = crate::app::tools::tab_of(&self.editor, path).map(|tab| tab.language_id().to_string());
            match self.tools.select_server_for_document(path, lang.as_deref()) {
                ServerSelection::NoServer => return Serving::No(NoServer::NotKnown),
                ServerSelection::Disabled { server_name } => {
                    return Serving::No(NoServer::Off(format!("{server_name} is switched off in the settings of Hex.")));
                }
                ServerSelection::Selected { spec, located: None, .. } => {
                    let install = spec.install.clone().or_else(|| spec.releases_page());
                    return Serving::No(NoServer::Missing { name: spec.name, install });
                }
                ServerSelection::Selected { .. } => {}
            }
            let text = self.agent_unsaved_text(path).unwrap_or_else(|| disk.to_owned());
            let now = self.tools.on_document_opened(path, || lines_of(&text), lang.as_deref(), true);
            if let Some(why) = refused(&now) {
                return why;
            }
            if !has_tab {
                self.agent_opened(path, hash_of(&text));
            }
        } else if !has_tab {
            // Only the server has it open, so nobody tells it when another program writes the file.
            let hash = hash_of(disk);
            let known = self.agent_tools.opened.iter().find(|(it, _)| paths_same(it, path)).map(|(_, hash)| *hash);
            if known != Some(hash) {
                let now = self.now_ms();
                self.tools.lsp.mark_document_edited(path, lines_of(disk), now);
                self.agent_opened(path, hash);
            }
        }
        self.tools.lsp.flush_document(path);
        match self.tools.lsp.served(path) {
            Some((server, path)) => Serving::Here(Served { server, path }),
            None => Serving::No(NoServer::Off("The language server stopped.".to_owned())),
        }
    }

    /// Remembers a file that only the tools have open, and closes the oldest when there are many.
    fn agent_opened(&mut self, path: &Path, hash: u64) {
        let opened = &mut self.agent_tools.opened;
        opened.retain(|(it, _)| !paths_same(it, path));
        opened.push((path.to_path_buf(), hash));
        if opened.len() > MOST_OPENED {
            let (oldest, _) = opened.remove(0);
            if crate::app::tools::tab_of(&self.editor, &oldest).is_none() {
                self.tools.on_document_closed(&oldest);
            }
        }
    }

    /// Tells the server of a file that only the tools have open what was written into it.
    pub(super) fn agent_wrote_behind(&mut self, path: &Path, text: &str) {
        if self.tools.lsp.document_server_key(path).is_some() {
            let now = self.now_ms();
            self.tools.lsp.mark_document_edited(path, lines_of(text), now);
            self.tools.lsp.flush_document(path);
            self.agent_opened(path, hash_of(text));
        }
    }

    /// Gives a file another name and asks the servers what that changes elsewhere.
    fn agent_move(&mut self, from: &Path, to: &Path, is_folder: bool) -> Result<Vec<(PositionEncodingKind, PendingRequest)>, String> {
        self.documents_follow_typing();
        self.tools_move_on_disk(from, to).map_err(|refusal| refusal.to_string())?;
        Ok(self.tools.lsp.ask_renamed(&[(from.to_path_buf(), to.to_path_buf(), is_folder)]))
    }
}

/// Why a server doesn't have a file, from what came of opening it.
fn refused(outcome: &DocumentLifecycleOutcome) -> Option<Serving> {
    let off = |why: String| Some(Serving::No(NoServer::Off(why)));
    match outcome {
        DocumentLifecycleOutcome::Started { .. } => None,
        DocumentLifecycleOutcome::Asking { .. } => Some(Serving::Asking),
        DocumentLifecycleOutcome::NeedsTrust { .. } => off("This folder isn't trusted, so no language server runs here. The person can trust it in Hex.".to_owned()),
        DocumentLifecycleOutcome::Missing(notice) => {
            let missing = NoServer::Missing { name: notice.server_name.clone(), install: notice.install_hint.clone() };
            Some(Serving::No(missing))
        }
        DocumentLifecycleOutcome::MissingAlreadyNotified { server_name } => {
            Some(Serving::No(NoServer::Missing { name: server_name.clone(), install: None }))
        }
        DocumentLifecycleOutcome::SkippedNoServer => Some(Serving::No(NoServer::NotKnown)),
        DocumentLifecycleOutcome::SkippedDisabled { server_name } => off(format!("{server_name} isn't there or is switched off.")),
        DocumentLifecycleOutcome::SkippedMissingProject { server_name, .. } => {
            off(format!("{server_name} needs the file of a project, and there is none around this file."))
        }
        DocumentLifecycleOutcome::SkippedDeferred => off("The language server isn't started in this run.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_right_hidl_that_is_saved_gets_another_form() {
        let folder = tempfile::tempdir().expect("a folder");
        let there = folder.path().join("There.hor");
        std::fs::write(&there, "func a() { }\n").expect("written");
        let new = |name: &str, before: Option<&str>, text: &str| NewText { path: folder.path().join(name), before: before.map(str::to_owned), text: text.to_owned() };
        let untidy = "func  add(a:int,b:int):int{\nreturn a+b;}\n";
        let mut texts = [
            new("New.hor", None, untidy),
            new("There.hor", Some("func a() { }\n"), untidy),
            new("There.hor", Some("not on the disk yet"), untidy),
            new("Wrong.hor", None, "func  add(a:int {\n"),
            new("New.rs", None, "fn  main( ){}\n"),
        ];
        let before = texts.clone();
        assert_eq!(formatted(&mut texts), [folder.path().join("New.hor"), there]);
        assert!(texts[0].text.starts_with("func add(a: int, b: int): int {\n    return a + b;\n}"), "{}", texts[0].text);
        assert_eq!(texts[2..], before[2..]);
    }
}
