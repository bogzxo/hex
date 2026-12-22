//! What the language servers answered, kept for the editor's popups, and the guarded ways to act
//! on it: accepting a completion or a code action, confirming a rename, applying a formatting or a
//! rename edit, proposing and applying a HIDL migration.
//!
//! Every answer is kept with the version of the document it was asked about ([`RequestMark`]).
//! An edit that comes from a server is applied only to the text it was written for: when the
//! document has moved on, it is refused with [`IntelligenceRefusal::Stale`] instead of landing in
//! the wrong place. The one exception is a completion, which follows typing on its own line
//! (type to filter) as long as the text before the word it completes is unchanged.
//!
//! The columns the editor counts in are UTF-8 bytes; servers count in the encoding they agreed to
//! (UTF-16 unless they said otherwise). Every position is converted on the way in and out.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use horizon::ui::editor_services::{apply_lsp_edits, lsp_position_to_text_position};
use horizon_text::{TextEdit as DocEdit, TextPosition};
use horizon_tooling::lsp_encoding::column_to_byte;
use horizon_tooling::{
    CodeAction, Completion, LspPosition, LspRange, PositionEncodingKind, RequestId, WorkspaceEdit,
};

use crate::tools::{ExtensionEvent, HidlLayoutNode, HidlMigration, MigrationRefusal};

/// The most requests whose marks are kept; answers to older ones are applied without a stale check
/// of their own (the edit still has to fit the text).
const MAX_MARKS: usize = 64;
/// The most extension events kept for the designer to take.
const MAX_EXTENSION_EVENTS: usize = 64;

/// The text a request was asked about.
#[derive(Debug, Clone)]
pub(in crate::app) struct RequestMark {
    pub(in crate::app) path: PathBuf,
    /// `TextDocument::version()` when the request was made.
    pub(in crate::app) doc_version: u64,
    pub(in crate::app) line_count: usize,
    /// Where the caret was, as the editor counts it (UTF-8 byte column).
    pub(in crate::app) at: TextPosition,
    /// The same place as the server counts it.
    pub(in crate::app) lsp: LspPosition,
    /// The byte column the word being completed starts at (`at.column` for anything else).
    pub(in crate::app) word_start: usize,
    /// The same column as the server counts it.
    pub(in crate::app) word_start_lsp: u32,
    /// The text of the caret's line when it was asked.
    pub(in crate::app) line_text: String,
}

/// A completion list on offer for the caret it was asked at.
#[derive(Debug, Clone)]
pub(in crate::app) struct CompletionSession {
    pub(in crate::app) mark: RequestMark,
    pub(in crate::app) items: Vec<Completion>,
    /// The server only sent some of it and wants asking again as more is typed.
    pub(in crate::app) incomplete: bool,
    pub(in crate::app) selected: usize,
}

/// What a hover said, with where.
#[derive(Debug, Clone)]
pub(in crate::app) struct HoverSession {
    pub(in crate::app) mark: RequestMark,
    pub(in crate::app) text: String,
}

/// Code actions on offer for the caret they were asked at.
#[derive(Debug, Clone)]
pub(in crate::app) struct CodeActionsSession {
    pub(in crate::app) mark: RequestMark,
    pub(in crate::app) actions: Vec<CodeAction>,
}

/// A rename the server said can be made, waiting for the new name.
#[derive(Debug, Clone)]
pub(in crate::app) struct RenameSession {
    pub(in crate::app) mark: RequestMark,
    /// The name as it is now, for the prompt.
    pub(in crate::app) placeholder: String,
    pub(in crate::app) range: Option<LspRange>,
}

/// The component tree the HIDL server last gave for a document.
#[derive(Debug, Clone)]
pub(in crate::app) struct LayoutSnapshot {
    pub(in crate::app) path: PathBuf,
    pub(in crate::app) version: Option<i32>,
    pub(in crate::app) stale: bool,
    pub(in crate::app) nodes: Vec<HidlLayoutNode>,
}

/// A migration the server proposed. The document is unchanged until the user applies it.
#[derive(Debug, Clone)]
pub(in crate::app) struct MigrationProposal {
    pub(in crate::app) migration: HidlMigration,
    pub(in crate::app) stale: bool,
}

/// What the kept answers and requests of the language servers are, in one place for [`super::ToolsState`].
#[derive(Debug, Default)]
pub(in crate::app) struct IntelligenceState {
    pub(in crate::app) marks: HashMap<RequestId, RequestMark>,
    pub(in crate::app) completion: Option<CompletionSession>,
    pub(in crate::app) hover: Option<HoverSession>,
    pub(in crate::app) code_actions: Option<CodeActionsSession>,
    pub(in crate::app) rename: Option<RenameSession>,
    pub(in crate::app) layout: Option<LayoutSnapshot>,
    pub(in crate::app) migration: Option<MigrationProposal>,
    pub(in crate::app) extension_events: Vec<ExtensionEvent>,
}

impl IntelligenceState {
    pub(in crate::app) fn remember(&mut self, id: RequestId, mark: RequestMark) {
        if self.marks.len() >= MAX_MARKS {
            // Ids only grow, the oldest ones are the smallest
            if let Some(oldest) = self.marks.keys().min().copied() {
                self.marks.remove(&oldest);
            }
        }
        self.marks.insert(id, mark);
    }

    pub(in crate::app) fn push_extension_event(&mut self, event: ExtensionEvent) {
        if self.extension_events.len() >= MAX_EXTENSION_EVENTS {
            self.extension_events.remove(0);
        }
        self.extension_events.push(event);
    }

    /// Lets go of every popup's worth of answers (the caret moved away, Escape).
    pub(in crate::app) fn clear_popups(&mut self) {
        self.completion = None;
        self.hover = None;
        self.code_actions = None;
        self.rename = None;
    }
}

/// Why an answer of a server was not acted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum IntelligenceRefusal {
    /// There is nothing on offer (it was dismissed, or never asked).
    NoSession,
    /// The choice is not one of those on offer.
    BadChoice,
    /// The document changed after the server answered about it.
    Stale,
    /// The file is not open in the editor, so an edit to it cannot be checked or undone.
    NotOpen(Vec<PathBuf>),
    /// The server sent something that cannot be applied as it is, and why.
    Unusable(String),
    /// The new name is empty or the one it has.
    BadName,
    /// No language server runs for the document.
    NoServer,
    /// A HIDL migration was refused.
    Migration(MigrationRefusal),
}

impl fmt::Display for IntelligenceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSession => f.write_str("nothing to accept"),
            Self::BadChoice => f.write_str("that is not one of the choices"),
            Self::Stale => f.write_str("the document changed since the server answered; ask again"),
            Self::NotOpen(files) => write!(
                f,
                "open {} file(s) first, the edit touches files that are not open",
                files.len()
            ),
            Self::Unusable(why) => write!(f, "the server's edit cannot be applied: {why}"),
            Self::BadName => f.write_str("give a new name different from the current one"),
            Self::NoServer => f.write_str("no language server runs for this document"),
            Self::Migration(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for IntelligenceRefusal {}

/// What was done when a completion was accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct AcceptedCompletion {
    /// Edits that came with it elsewhere (an import) that were left out because the text had
    /// changed since they were written.
    pub(in crate::app) additional_skipped: usize,
}

/// Where the caret of a document is and what it is made of, taken for a request or a check.
struct Snapshot {
    version: u64,
    line_count: usize,
    caret: TextPosition,
    caret_line: String,
}

impl super::super::HexApp {
    fn tools_snapshot(&mut self, path: &Path) -> Option<Snapshot> {
        self.with_editor(|ed| {
            let tab = (0..ed.tab_count())
                .filter_map(|i| ed.tab(i))
                .find(|t| t.path() == Some(path))?;
            let doc = tab.document();
            let caret = tab.caret();
            Some(Snapshot {
                version: doc.version(),
                line_count: doc.line_count(),
                caret,
                caret_line: doc.line_at(caret.line).to_owned(),
            })
        })
    }

    /// The caret of the active document as a server counts it, with the mark to keep with the
    /// request. `word_of` finds where the word before a column starts (completion); `None` for
    /// requests that are not about a word.
    pub(in crate::app) fn tools_request_origin(
        &mut self,
        word_of: Option<fn(&str, usize) -> usize>,
    ) -> Option<RequestMark> {
        let (path, snapshot, lsp) = {
            let path = self.with_editor(|ed| {
                ed.active_tab()
                    .and_then(|t| t.path().map(Path::to_path_buf))
            })?;
            let snapshot = self.tools_snapshot(&path)?;
            let encoding = self.tools.lsp.position_encoding_of(&path);
            let lsp = {
                let at = snapshot.caret;
                let line = snapshot.caret_line.clone();
                character_of(&line, at, encoding)
            };
            (path, snapshot, lsp)
        };
        let encoding = self.tools.lsp.position_encoding_of(&path);
        let word_start = word_of.map_or(snapshot.caret.column, |find| {
            find(&snapshot.caret_line, snapshot.caret.column)
        });
        let word_start_lsp = character_of(
            &snapshot.caret_line,
            TextPosition::new(snapshot.caret.line, word_start),
            encoding,
        )
        .character;
        Some(RequestMark {
            word_start,
            word_start_lsp,
            line_text: snapshot.caret_line,
            line_count: snapshot.line_count,
            doc_version: snapshot.version,
            at: snapshot.caret,
            lsp,
            path,
        })
    }

    /// Keeps `mark` for the answer to request `id`. A request that was not made keeps nothing.
    pub(in crate::app) fn tools_keep_mark(&mut self, id: Option<RequestId>, mark: RequestMark) {
        if let Some(id) = id {
            self.tools_state.intelligence.remember(id, mark);
        }
    }

    /// Whether the document of `mark` is still the text it was made for.
    pub(in crate::app) fn tools_mark_is_current(&mut self, mark: &RequestMark) -> bool {
        self.tools_snapshot(&mark.path)
            .is_some_and(|s| s.version == mark.doc_version)
    }

    // -- accepting what is on offer -------------------------------------------------------

    /// Moves the highlighted completion by `delta`, wrapping. Returns the new index.
    pub(in crate::app) fn tools_completion_move(&mut self, delta: isize) -> Option<usize> {
        let session = self.tools_state.intelligence.completion.as_mut()?;
        let len = session.items.len() as isize;
        if len == 0 {
            return None;
        }
        session.selected = (session.selected as isize + delta).rem_euclid(len) as usize;
        Some(session.selected)
    }

    /// Writes the completion `index` (the highlighted one when `None`) into the document and
    /// dismisses the list. Replaces from the start of the word being completed to the caret, or
    /// the range the server gave, and brings the edits that came with it (an import) when the text is
    /// as it was. Typing since the request is followed on its line; any other change is
    /// [`IntelligenceRefusal::Stale`].
    pub(in crate::app) fn tools_accept_completion(
        &mut self,
        index: Option<usize>,
    ) -> Result<AcceptedCompletion, IntelligenceRefusal> {
        let session = self
            .tools_state
            .intelligence
            .completion
            .clone()
            .ok_or(IntelligenceRefusal::NoSession)?;
        let item = session
            .items
            .get(index.unwrap_or(session.selected))
            .cloned()
            .ok_or(IntelligenceRefusal::BadChoice)?;
        let mark = session.mark;
        let encoding = self.tools.lsp.position_encoding_of(&mark.path);
        let result = self.with_editor(|ed| {
            let tab = tab_index(ed, &mark.path)
                .and_then(|i| ed.tab_mut(i))
                .ok_or_else(|| IntelligenceRefusal::NotOpen(vec![mark.path.clone()]))?;
            let caret = tab.caret();
            let doc = tab.document_mut();
            let unchanged = doc.version() == mark.doc_version;
            // Where the replacement starts and, for the text as it was, ends, on the line it was asked on
            let start_column = match item
                .replacement_start
                .filter(|p| p.line as usize == mark.at.line)
            {
                Some(p) => column_to_byte(&mark.line_text, p.character, encoding),
                None => mark.word_start,
            };
            let end_column = if unchanged {
                match item
                    .replacement_end
                    .filter(|p| p.line as usize == mark.at.line)
                {
                    Some(p) => column_to_byte(&mark.line_text, p.character, encoding),
                    None => mark.at.column,
                }
            } else {
                // Typed since: the caret now ends what was typed, if it is still on the line
                if caret.line != mark.at.line
                    || doc.line_count() != mark.line_count
                    || caret.column < start_column
                    || !doc.line_at(mark.at.line).as_bytes().starts_with(
                        &mark.line_text.as_bytes()[..start_column.min(mark.line_text.len())],
                    )
                {
                    return Err(IntelligenceRefusal::Stale);
                }
                caret.column
            };
            let line = mark.at.line;
            let text = item
                .insert_text
                .clone()
                .unwrap_or_else(|| item.text.clone());
            let mut batch = vec![DocEdit {
                start: TextPosition::new(line, start_column),
                end: TextPosition::new(line, end_column),
                text,
            }];
            let mut skipped = 0;
            if unchanged {
                for extra in &item.additional_edits {
                    let start = lsp_position_to_text_position(doc, extra.range.start, encoding);
                    let end = lsp_position_to_text_position(doc, extra.range.end, encoding);
                    batch.push(DocEdit {
                        start,
                        end,
                        text: extra.new_text.clone(),
                    });
                }
            } else {
                skipped = item.additional_edits.len();
            }
            if doc.apply_edits(&batch) {
                Ok(AcceptedCompletion {
                    additional_skipped: skipped,
                })
            } else {
                Err(IntelligenceRefusal::Unusable(
                    "the completion's range does not fit the text".into(),
                ))
            }
        });
        if result.is_ok() {
            self.tools_state.intelligence.completion = None;
            self.tabs_dirty = true;
            self.mount_active_editor();
        }
        result
    }

    /// Applies the code action `index`: its edits, checked against the text they were written for,
    /// then its command, if it has one, asked of the server it came from. Dismisses the list.
    pub(in crate::app) fn tools_accept_code_action(
        &mut self,
        index: usize,
    ) -> Result<usize, IntelligenceRefusal> {
        let session = self
            .tools_state
            .intelligence
            .code_actions
            .clone()
            .ok_or(IntelligenceRefusal::NoSession)?;
        let action = session
            .actions
            .get(index)
            .cloned()
            .ok_or(IntelligenceRefusal::BadChoice)?;
        if !self.tools_mark_is_current(&session.mark) {
            return Err(IntelligenceRefusal::Stale);
        }
        let files = self.tools_apply_workspace_edit(&action.edit)?;
        if let Some(command) = &action.command
            && let Some(key) = self.tools.lsp.server_key_of_document(&session.mark.path)
        {
            let _ = self.tools.lsp.execute_command(&key, command);
        }
        self.tools_state.intelligence.code_actions = None;
        Ok(files)
    }

    /// Asks the server to rename the symbol the rename session was prepared at, to `new_name`.
    /// The edit comes back through the normal response path and is applied only if the document
    /// is still the one the rename was prepared on.
    pub(in crate::app) fn tools_confirm_rename(
        &mut self,
        new_name: &str,
    ) -> Result<RequestId, IntelligenceRefusal> {
        let session = self
            .tools_state
            .intelligence
            .rename
            .clone()
            .ok_or(IntelligenceRefusal::NoSession)?;
        let name = new_name.trim();
        if name.is_empty() || name == session.placeholder {
            return Err(IntelligenceRefusal::BadName);
        }
        if !self.tools_mark_is_current(&session.mark) {
            return Err(IntelligenceRefusal::Stale);
        }
        let mark = session.mark;
        let id = self
            .tools
            .request_rename(&mark.path, mark.lsp.line, mark.lsp.character, name)
            .ok_or(IntelligenceRefusal::NoServer)?;
        self.tools_keep_mark(Some(id), mark);
        self.tools_state.intelligence.rename = None;
        Ok(id)
    }

    /// Lets go of every completion, hover, action and rename on offer.
    pub(in crate::app) fn tools_dismiss_intelligence(&mut self) {
        self.tools_state.intelligence.clear_popups();
    }

    // -- applying edits a server sent -------------------------------------------------

    /// Applies edits to one open document, all against the text they were written for. The
    /// document is untouched when any of them does not fit.
    pub(in crate::app) fn tools_apply_text_edits(
        &mut self,
        path: &Path,
        edits: &[horizon_tooling::TextEdit],
    ) -> Result<(), IntelligenceRefusal> {
        if edits.is_empty() {
            return Ok(());
        }
        let encoding = self.tools.lsp.position_encoding_of(path);
        let applied = self.with_editor(|ed| {
            let tab = tab_index(ed, path)
                .and_then(|i| ed.tab_mut(i))
                .ok_or_else(|| IntelligenceRefusal::NotOpen(vec![path.to_path_buf()]))?;
            if apply_lsp_edits(tab.document_mut(), edits, encoding) {
                Ok(())
            } else {
                Err(IntelligenceRefusal::Unusable(format!(
                    "an edit does not fit {}",
                    path.display()
                )))
            }
        });
        if applied.is_ok() {
            self.tabs_dirty = true;
            self.mount_active_editor();
        }
        applied
    }

    /// Applies a workspace edit to the open documents, all or none: every file must be open,
    /// at the revision the server wrote the edit for (when it said one), and every edit must fit.
    /// Returns how many files changed. Creating, renaming and deleting files is not done here.
    pub(in crate::app) fn tools_apply_workspace_edit(
        &mut self,
        edit: &WorkspaceEdit,
    ) -> Result<usize, IntelligenceRefusal> {
        if edit.invalid {
            return Err(IntelligenceRefusal::Unusable(
                "the server sent a malformed edit".into(),
            ));
        }
        if !edit.operations.is_empty() {
            return Err(IntelligenceRefusal::Unusable(
                "it creates, renames or deletes files".into(),
            ));
        }
        for (raw, revision) in &edit.versions {
            let path = PathBuf::from(raw);
            if self.tools.lsp.document_version_of(&path) != Some(*revision) {
                return Err(IntelligenceRefusal::Stale);
            }
        }
        let paths: Vec<PathBuf> = edit.edits.keys().map(PathBuf::from).collect();
        let open: Vec<PathBuf> = self.with_editor(|ed| {
            (0..ed.tab_count())
                .filter_map(|i| ed.tab(i).and_then(|t| t.path().map(Path::to_path_buf)))
                .collect()
        });
        let missing: Vec<PathBuf> = paths
            .iter()
            .filter(|p| !open.contains(p))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(IntelligenceRefusal::NotOpen(missing));
        }
        // One undo step per file; when a later file does not fit, the earlier ones are taken back
        let mut done: Vec<&Path> = Vec::new();
        for (raw, edits) in &edit.edits {
            let path = Path::new(raw);
            if let Err(refusal) = self.tools_apply_text_edits(path, edits) {
                self.with_editor(|ed| {
                    for applied in &done {
                        if let Some(tab) = tab_index(ed, applied).and_then(|i| ed.tab_mut(i)) {
                            tab.document_mut().undo();
                        }
                    }
                });
                self.tabs_dirty = true;
                self.mount_active_editor();
                return Err(refusal);
            }
            if !edits.is_empty() {
                done.push(path);
            }
        }
        Ok(done.len())
    }

    // -- HIDL designer ---------------------------------------------------------------------

    /// Applies the HIDL migration the server proposed, as one edit, once the user has asked for it.
    /// `user_confirmed` must be true only for an explicit action of the user (the Apply button or
    /// command), never for the arrival of the proposal. Refused when the document changed since.
    pub(in crate::app) fn tools_hidl_apply_migration(
        &mut self,
        user_confirmed: bool,
    ) -> Result<(), IntelligenceRefusal> {
        let proposal = self
            .tools_state
            .intelligence
            .migration
            .clone()
            .ok_or(IntelligenceRefusal::NoSession)?;
        let path = proposal.migration.path.clone();
        let lines: Vec<String> = self
            .with_editor(|ed| {
                (0..ed.tab_count())
                    .filter_map(|i| ed.tab(i))
                    .find(|t| t.path() == Some(path.as_path()))
                    .map(|t| t.document().lines().to_vec())
            })
            .ok_or_else(|| IntelligenceRefusal::NotOpen(vec![path.clone()]))?;
        let edit = self
            .tools
            .hidl_migration_edit(&proposal.migration, &lines, user_confirmed)
            .map_err(IntelligenceRefusal::Migration)?;
        self.tools_apply_text_edits(&path, &[edit])?;
        self.tools_state.intelligence.migration = None;
        Ok(())
    }
}

fn tab_index(ed: &crate::editor::Editor, path: &Path) -> Option<usize> {
    (0..ed.tab_count()).find(|&i| ed.tab(i).and_then(|t| t.path()) == Some(path))
}

/// A position in a line as a server counts it.
fn character_of(line: &str, at: TextPosition, encoding: PositionEncodingKind) -> LspPosition {
    let column = at.column.min(line.len());
    let prefix = &line[..floor_boundary(line, column)];
    let character = match encoding {
        PositionEncodingKind::Utf8 => prefix.len() as u32,
        PositionEncodingKind::Utf16 => prefix.encode_utf16().count() as u32,
        PositionEncodingKind::Utf32 => prefix.chars().count() as u32,
    };
    LspPosition::new(at.line as u32, character)
}

fn floor_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}
