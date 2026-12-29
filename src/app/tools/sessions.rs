//! What the language servers answered, kept for the editor's popups, and the guarded ways to act
//! on it: accepting a completion or a code action, confirming a rename, applying a formatting or a
//! rename edit.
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

use horizon::ui::editor_services::apply_lsp_edits;
use horizon_text::TextPosition;
use horizon_tooling::{
    CodeAction, Completion, LspPosition, LspRange, PositionEncodingKind,
};

use super::renamed_files::RenamedFiles;
use super::workspace_edits::{Asked, Edited};
use crate::tools::lsp::RequestId;
use crate::tools::ExtensionEvent;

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

/// What the kept answers and requests of the language servers are, in one place for [`super::ToolsState`].
#[derive(Debug, Default)]
pub(in crate::app) struct IntelligenceState {
    pub(in crate::app) marks: HashMap<RequestId, RequestMark>,
    pub(in crate::app) completion: Option<CompletionSession>,
    pub(in crate::app) hover: Option<HoverSession>,
    pub(in crate::app) code_actions: Option<CodeActionsSession>,
    pub(in crate::app) rename: Option<RenameSession>,
    pub(in crate::app) extension_events: Vec<ExtensionEvent>,
    /// The questions of servers that wait on a card, and how many there have been.
    pub(in crate::app) asked: Vec<Asked>,
    pub(in crate::app) asked_so_far: u64,
    /// The last edit across files, for its Undo.
    pub(in crate::app) last_edit: Option<Edited>,
    /// What the servers were asked about files with a new name.
    pub(in crate::app) renamed_files: HashMap<RequestId, RenamedFiles>,
    /// An edit of a server makes, renames or deletes files just now.
    pub(in crate::app) is_changing_files: bool,
}

impl IntelligenceState {
    pub(in crate::app) fn remember(&mut self, id: RequestId, mark: RequestMark) {
        if self.marks.len() >= MAX_MARKS {
            // The numbers only grow, so the oldest one is the smallest.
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
    /// The edit was only for a file that isn't open in the editor any more.
    NotOpen,
    /// The server sent something that cannot be applied as it is, and why.
    Unusable(String),
    /// The new name is empty or the one it has.
    BadName,
    /// No language server runs for the document.
    NoServer,
}

impl fmt::Display for IntelligenceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSession => f.write_str("no candidate to accept"),
            Self::BadChoice => f.write_str("invalid choice"),
            Self::Stale => f.write_str("the document has changed since the server responded. Try again"),
            Self::NotOpen => f.write_str("the file is no longer open"),
            Self::Unusable(why) => write!(f, "can't apply the server's edit: {why}"),
            Self::BadName => f.write_str("enter a name that differs from the current one"),
            Self::NoServer => f.write_str("no language server running for this document"),
        }
    }
}

impl std::error::Error for IntelligenceRefusal {}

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
            let tab = ed.tab(tab_index(ed, path)?)?;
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

    /// Applies the code action `index`: its edits, checked against the text they were written for,
    /// then its command, if it has one, asked of the server it came from. Dismisses the list.
    pub(in crate::app) fn tools_accept_code_action(
        &mut self,
        index: usize,
    ) -> Result<Edited, IntelligenceRefusal> {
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
        let encoding = self.tools.lsp.position_encoding_of(&session.mark.path);
        let edited = self.tools_apply_workspace_edit(&action.edit, encoding)?;
        if let Some(command) = &action.command
            && let Some(key) = self.tools.lsp.server_key_of_document(&session.mark.path)
        {
            let _ = self.tools.lsp.execute_command(&key, command);
        }
        self.tools_state.intelligence.code_actions = None;
        Ok(edited)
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
                .ok_or(IntelligenceRefusal::NotOpen)?;
            if apply_lsp_edits(tab.document_mut(), edits, encoding) {
                Ok(())
            } else {
                Err(IntelligenceRefusal::Unusable(format!(
                    "an edit doesn't match the content of {}",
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
}

/// The tab in front if it shows `path`, which may be a comparison of it, else the one with its text.
fn tab_index(ed: &crate::editor::Editor, path: &Path) -> Option<usize> {
    let shows = |index: &usize| {
        let path_of = ed.tab(*index).and_then(|tab| tab.path());
        path_of.is_some_and(|it| crate::workspace::paths_same(it, path))
    };
    ed.active_index().filter(shows).or_else(|| ed.index_of_path(path))
}

/// A position in a line as a server counts it.
pub(in crate::app) fn character_of(line: &str, at: TextPosition, encoding: PositionEncodingKind) -> LspPosition {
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
