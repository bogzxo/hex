//! The interactive side of language-server intelligence in Hex: the completion list, hover,
//! signature help, the rename prompt, the menu of quick fixes and the lightbulb. Translated from the
//! way C# `HexLanguages` (`Hex.Dawn/Languages`) shows what a server says, on top of what
//! `app/tools.rs` and `app/tools/sessions.rs` already keep.
//!
//! Solely owns `src/app/intelligence.rs`. The tools layer asks the servers and keeps every answer as
//! a session with the document version it was asked about (`self.tools_state.intelligence`); this
//! module turns those sessions into things the user can see and answer, and hands the answer back to
//! the guarded accept functions of the tools layer. Nothing here sends an edit to a document except
//! through them (`tools_accept_code_action`, `tools_confirm_rename`) or through the editor's own
//! completion popup, which checks the document version and caret it was fed at.
//!
//! The mounted editor stays authoritative. Reads and writes of the live `CodeEditor` go through the
//! widget in the editor slot (the one `tools_poll` already uses) after `mount_primary_editor` made
//! sure it is the active tab's, and anything that needs the document itself goes through
//! `with_editor` followed by `mount_active_editor`.
//!
//! # What the user gets
//! * Completion: the list is the editor's own popup (Up, Down, PageUp, PageDown, Enter, Tab, Escape
//!   and the pointer are the editor's), filled from the completion session with the server's
//!   replacement ranges and the edits that come with an item (an import). Typing closes it, as in
//!   the editor, and asks again after a short rest. Asked on its own only after an identifier
//!   character or a character the server completes after, only for a trusted workspace, only when a
//!   server runs for the document.
//! * Hover: the editor's popup at the caret, for the command (`lsp.hover`). A caret that is not on
//!   a word, and a server with nothing to say, are said in the status bar. A pointer that rests on a
//!   word for [`DWELL_MS`] asks too, and the answer hangs from that word (`CodeEditor::set_hover_at`)
//!   until the pointer leaves it or the text changes.
//! * Completion narrowing: the list is handed over with `CodeEditor::update_completions`, so each
//!   letter typed narrows it in the editor without closing and opening it; the answer asked after the
//!   typing rest replaces it in place.
//! * The extended answers (`ExtrasState`, inlay hints, code lenses): inline values while the debugger
//!   is stopped, inlay hints, code lenses and semantic highlighting are put on the editor of the
//!   active file once their answer is for the text that is there.
//! * Signature help: asked after `(`, `,` and `)` is typed, shown in the editor's popup, closed when the
//!   caret leaves the line or the popup is dismissed.
//! * Rename: the prepared rename (`lsp.rename`) opens a dialog with a text box holding the current
//!   name, selected. Enter or Rename sends the rename, Escape or Cancel drops it. The edit comes back
//!   through the tools layer, which applies it only to the text it was written for.
//! * Code actions: the command (`lsp.code_actions`) and a press on the lightbulb open a menu with
//!   the actions of the caret's line; choosing one applies it through `tools_accept_code_action`.
//!   The lightbulb itself is drawn only on a line with a diagnostic, after the caret rested 350 ms,
//!   when the server has a fix for it, as C# does.
//!
//! # Wiring in `app.rs` (the lead registers these)
//! ```ignore
//! mod intelligence;                                   // next to `mod tools;`
//! intelligence_state: intelligence::IntelligenceState, // field, `Default::default()` in `new`
//!
//! // update(), poll_background_modules, right after `self.tools_poll(c)`:
//! self.intelligence_poll();
//!
//! // drain_ui_actions, per (widget, action), next to `terminal_handle_ui_action`:
//! if self.intelligence_handle_ui_action(widget, &action) { continue; }
//!
//! // Command dispatch, before `if self.tools_handle_command(cmd)`:
//! if self.intelligence_handle_command(cmd) { /* handled */ }
//!
//! // tools_handle_lsp_response(&mut self, done: LspCompleted), first line:
//! if self.intelligence_handle_response(&done) { return; }
//!
//! // tools_poll, the lightbulb press (replaces `self.tools_request_code_actions()`):
//! if action_pressed { self.intelligence_request_code_actions(); }
//! // tools_poll(c), before `intelligence_poll` runs (done there, nothing to wire):
//! self.intelligence_note_pointer(c.input.mouse);
//! ```

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon::prelude::*;
use horizon::ui::editor::{CodeEditor, SymbolMark};
use horizon::ui::editor_services::{
    CompletionItem as EditorCompletion, HoverInfo, SemanticToken, SemanticTokenKind,
    SignatureHelp as EditorSignature, TextRange, lsp_position_to_text_position,
    lsp_range_to_text_range,
};
use horizon::ui::menus::MenuEntries;
use horizon::ui::{Action, WidgetId};
use horizon_syntax::{Unusual, UnusualCharacter};
use horizon_text::TextPosition;
use horizon_tooling::{
    Answer, Completion, CompletionTrigger, LspPosition, LspRange, PositionEncodingKind,
    SemanticKind, SemanticModifiers,
};

use super::commands::shortcut_for_command_id;
use super::hover_card::{CardFix, CardPlaces};
use super::rename::{DISMISS, RenamePrompt};
use super::tools::data_tip::TipState;
use super::tools::sessions::character_of;
use super::tools::{CodeActionsSession, CompletionSession, HoverSession, RequestMark};
use crate::bridge::{AppAction, DiagnosticItem};
use crate::database::{names, statements};
use crate::editor::TabId;
use crate::engine::thumbs::{Thumb, ThumbCache};
use crate::settings::keys_shown;
use crate::tools::Tools;
use crate::tools::lifecycle::ServerSelection;
use crate::tools::lsp::{LspCompleted, RequestId};
use crate::tools::{ExtensionEvent, ExtensionRoute, LspCodeAction};

/// How long the caret rests on a line with a problem before the lightbulb asks the server for fixes
/// (C# `HexLanguages.Lightbulb`).
const LIGHTBULB_REST_MS: u64 = 350;
/// How long typing rests before a list the server only sent a part of is asked for again.
const COMPLETION_REST_MS: u64 = 50;
/// How many of the completions taken last come before the others.
const RECENT_COMPLETIONS: usize = 32;
/// How many lightbulb answers are kept (C# keeps 64).
const LIGHTBULB_ANSWERS: usize = 64;
/// A request that was never answered is let go of after this long.
const REQUEST_PATIENCE_MS: u64 = 8000;
/// How long the pointer rests on a word before the server is asked what it is (C# hover delay).
const DWELL_MS: u64 = 450;
/// The pointer is at rest while it stays within this many pixels.
const DWELL_SLOP: f32 = 3.0;
/// How long the caret rests on a symbol before its other places are marked. Holding an arrow key marks nothing on
/// the way.
const SYMBOL_REST_MS: u64 = 120;
/// How long the text rests before inlay hints, lenses and semantic tokens are asked for again.
const EXTRAS_REST_MS: u64 = 600;

/// How far outside the hover card the pointer may be and still keep it.
const HOVER_REACH: f32 = 6.0;
/// Before the number of an action in the command its entry of the menu runs.
const RUN_ACTION: &str = "lsp.run_action:";

/// The title of an action as a menu shows it: without the marks around code, and `&` as itself.
fn action_title(title: &str) -> String {
    title.replace('`', "").replace('&', "&&")
}

type BulbKey = (TabId, u64, usize);

/// Where the signature help on show belongs.
#[derive(Clone, Copy)]
struct ShownSignature {
    tab: TabId,
    line: usize,
    /// The bracket of the call is in the same line, so its end is seen without the server.
    opened_here: bool,
}

/// How many round brackets are open at the end of `text`, which is a line up to the caret. Those in a string don't count.
fn open_brackets(text: &str) -> usize {
    let (mut open, mut within) = (0_usize, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if within => {
                chars.next();
            }
            '"' => within = !within,
            '(' if !within => open += 1,
            ')' if !within => open = open.saturating_sub(1),
            _ => {}
        }
    }
    open
}

/// Per-instance state of the intelligence UI. Cheap to make and holds nothing until a language server
/// has been used.
#[derive(Default)]
pub(super) struct IntelligenceState {
    last: Option<Last>,
    /// The editor's completion list was filled from the completion session.
    completion_fed: bool,
    /// Where the completion list was dismissed on purpose; an answer for it is not shown again.
    completion_dismissed: Option<(TabId, u64, TextPosition)>,
    completion_due: Option<Due>,
    auto_completion: Option<RequestId>,
    /// The completions taken, the last one first.
    recent: VecDeque<String>,
    resolving: Option<Resolving>,
    /// What the server knows about the items of the list that is up, by their number. `None` for no answer.
    resolved: HashMap<usize, bool>,
    /// The pictures of the files the list offers.
    pictures: ThumbCache,
    /// The name of the chosen item and its file.
    pictured: Option<(String, Option<PathBuf>)>,
    /// The imports of the item just taken, which the server is still finding.
    late_import: Option<(RequestId, TabId, u64, usize)>,
    hover_pending: Option<(RequestId, String, u64)>,
    hover_shown: Option<(TabId, u64, TextPosition)>,
    /// The line of a problem that the caret is on its way to, whose card comes up there, and since when.
    problem_card: Option<(PathBuf, usize, u64)>,
    /// The problem the button on the hover that is up would fix.
    pub(super) hover_fix: Option<DiagnosticItem>,
    pub(super) card_fix: CardFix,
    pub(super) card_places: CardPlaces,
    /// The marked characters that the hover's button replaces, before it would fix a problem.
    hover_unusual: Option<TextRange>,
    signature_due: Option<Due>,
    signature_pending: Option<SignatureRequest>,
    signature_shown: Option<ShownSignature>,
    actions_pending: Option<(RequestId, u64)>,
    bulb: Bulb,
    prompt: Option<RenamePrompt>,
    /// The places of the name being changed, until the server answers.
    rename_places: Option<RequestId>,
    /// What the menu of fixes lists.
    offered: Option<CodeActionsSession>,
    /// Widgets taken off the screen this frame; what they still said is not for anyone.
    closed: Vec<WidgetId>,
    /// Where the completion list was last handed to the editor (document version and caret).
    completion_fed_at: Option<(u64, TextPosition)>,
    /// The pointer, as the frame saw it, in the editor's coordinates.
    pointer: Vec2,
    pub(super) dwell: Dwell,
    symbol: SymbolTrack,
    extras: ExtrasTrack,
    standard_semantic_pending: Option<(PathBuf, TabId, u64)>,
    semantic_refresh: bool,
}

/// A question about one item of the list.
struct Resolving {
    id: RequestId,
    item: usize,
}

/// The pointer resting on the editor.
#[derive(Default)]
pub(super) struct Dwell {
    at: Vec2,
    since: u64,
    asked: bool,
    pending: Option<RequestId>,
    target: Option<DwellTarget>,
}

/// The caret resting on a symbol whose other places are marked.
#[derive(Default)]
struct SymbolTrack {
    at: Option<(TabId, u64, TextPosition)>,
    since: u64,
    /// Where the marks were last asked for. Not every answer has the symbol itself in it, and it isn't asked again.
    asked: Option<(TabId, u64, TextPosition)>,
    pending: Option<(RequestId, TabId, u64)>,
}

struct DwellTarget {
    tab: TabId,
    version: u64,
    range: TextRange,
    word: String,
    declaration: String,
    shown: bool,
    /// Where the caret was when the card came up.
    caret: Option<TextPosition>,
}

impl Dwell {
    /// The place the card on show is about, and where the caret was when it came up.
    pub(super) fn shown_at(&self) -> Option<(TextPosition, TextPosition)> {
        let target = self.target.as_ref().filter(|target| target.shown)?;
        Some((target.range.start, target.caret?))
    }
}

/// What of the extended answers is on the editor, and what was asked for the text that is there.
#[derive(Default)]
struct ExtrasTrack {
    /// The (tab, version) the editor-side decorations were last asked for.
    asked: Option<(TabId, u64)>,
    inlay_pending: Option<(RequestId, TabId, u64)>,
    /// Inlay hints that came while a button was held on the code. They move the words.
    inlays_held: Option<(LspCompleted, TabId, u64)>,
    lens_pending: Option<(RequestId, TabId, u64)>,
    semantic_for: Option<u64>,
    hidl_semantic_pending: Option<(RequestId, u64)>,
    /// The (tab, version) each kind of decoration on the editor is for.
    inlays_on: Option<(TabId, u64)>,
    lenses_on: Option<(TabId, u64)>,
    semantic_on: Option<u64>,
    /// The tab that was in front, to drop decorations when it changes.
    tab: Option<TabId>,
    /// The version the text last changed to and when, for the rest before asking again.
    rest: Option<(u64, u64)>,
    /// Lenses whose title was asked for: the request and the index in the kept answer.
    lens_resolving: Vec<(RequestId, usize)>,
    /// What the kept lenses say changed since they were put on the editor.
    lenses_dirty: bool,
}

#[derive(Clone, Copy)]
struct Last {
    tab: TabId,
    version: u64,
    caret: TextPosition,
    lines: u32,
}

#[derive(Clone, Copy)]
struct Due {
    at: u64,
    version: u64,
    ch: char,
}

struct SignatureRequest {
    id: RequestId,
    tab: TabId,
    line: usize,
    at: u64,
}

#[derive(Default)]
struct Bulb {
    key: Option<BulbKey>,
    rest_since: u64,
    pending: Option<BulbRequest>,
    /// The line the lightbulb is drawn on and whether it is for a preferred fix.
    shown: Option<(usize, bool)>,
    /// What the server said for a place: (any fix or preferred action, any preferred action).
    answers: VecDeque<(BulbKey, bool, bool)>,
}

struct BulbRequest {
    id: RequestId,
    key: BulbKey,
    at: u64,
}

/// What the live editor says this frame.
struct Snap {
    tab: TabId,
    path: PathBuf,
    version: u64,
    caret: TextPosition,
    selecting: bool,
    read_only: bool,
    lines: u32,
    /// The text of the caret's line.
    line: String,
    list_open: bool,
    /// The list was put away by hand since the last look.
    put_away: bool,
    hover_open: bool,
    signature_open: bool,
    /// The editor narrows the list it was handed as typing goes on.
    narrowing: bool,
}

impl Snap {
    fn of(ed: &mut CodeEditor, tab: TabId, path: PathBuf) -> Self {
        let put_away = ed.services_mut().take_put_away();
        let caret = ed.caret_position();
        let doc = ed.document();
        let version = doc.version();
        let selecting = doc.has_selection();
        let line = doc.line_at(caret.line).to_owned();
        let read_only = ed.read_only;
        let services = ed.services();
        Self {
            tab,
            path,
            version,
            caret,
            selecting,
            read_only,
            lines: u32::try_from(doc.line_count()).unwrap_or(u32::MAX),
            line,
            list_open: !services.completions().is_empty(),
            put_away,
            hover_open: services.hover().is_some(),
            signature_open: services.signature_help().is_some(),
            narrowing: ed.completions_narrowing(),
        }
    }
}

impl super::HexApp {
    // -- the frame ----------------------------------------------------------------------------

    /// Once a frame, after `tools_poll`: shows what the servers answered, drops what the text moved
    /// away from, asks for what the typing and the caret call for, and keeps the overlays in place.
    pub(super) fn intelligence_poll(&mut self) {
        self.intelligence_state.closed.clear();
        self.mount_primary_editor();
        let active = self.editor.active_tab().map(|t| {
            (
                t.id(),
                t.path().map(Path::to_path_buf),
                t.diff_kind().is_some(),
            )
        });
        let Some((tab, Some(path), false)) = active else {
            self.intelligence_reset();
            return;
        };
        let Some(snap) = self.with_mounted_editor({
            let path = path.clone();
            move |ed| Snap::of(ed, tab, path)
        }) else {
            return;
        };
        let now = self.now_ms();
        if self.intelligence_take_hover_fix() {
            return;
        }

        self.intelligence_follow_tab(&snap);
        self.intelligence_sync_completion(&snap);
        self.intelligence_follow_list(&snap, now);
        self.intelligence_sync_hover(&snap);
        self.intelligence_sync_signature(&snap);
        self.intelligence_sync_rename(&snap);
        self.intelligence_sync_actions(&snap);
        self.intelligence_place_prompt();

        if self.intelligence_state.prompt.is_none() {
            self.intelligence_watch_typing(&snap, now);
            self.intelligence_sync_bulb(&snap, now);
            if self.documents_input_is_taken()
                || self.shell_state.menus.is_open(&self.ui)
                || self.shell_tab_menu_open()
            {
                self.intelligence_end_dwell(now);
            } else {
                self.intelligence_sync_dwell(&snap, now);
            }
        }
        self.intelligence_sync_symbol(&snap, now);
        self.intelligence_sync_extras(&snap, now);
        self.intelligence_state.last = Some(Last {
            tab: snap.tab,
            version: snap.version,
            caret: snap.caret,
            lines: snap.lines,
        });
    }

    /// No document to work on: nothing stays on offer and no overlay stays open.
    fn intelligence_reset(&mut self) {
        self.tools_dismiss_intelligence();
        self.intelligence_close_prompt(false);
        let st = &mut self.intelligence_state;
        st.last = None;
        st.dwell = Dwell::default();
        st.completion_fed_at = None;
        st.completion_fed = false;
        st.completion_due = None;
        st.signature_due = None;
        st.hover_shown = None;
        st.signature_shown = None;
        st.bulb.key = None;
        st.bulb.shown = None;
    }

    /// Another document is in front: what was on offer for the last one is not for this one.
    fn intelligence_follow_tab(&mut self, snap: &Snap) {
        let moved = self
            .intelligence_state
            .last
            .is_some_and(|last| last.tab != snap.tab);
        if !moved {
            return;
        }
        self.tools_dismiss_intelligence();
        self.intelligence_close_prompt(false);
        let st = &mut self.intelligence_state;
        st.dwell = Dwell::default();
        st.completion_fed_at = None;
        st.completion_fed = false;
        st.completion_dismissed = None;
        st.completion_due = None;
        st.signature_due = None;
        st.hover_shown = None;
        st.signature_shown = None;
        st.bulb.key = None;
        st.bulb.shown = None;
        st.bulb.pending = None;
    }

    /// Runs `f` on the live editor of the active tab. Whoever looked at the tabs before has taken it out of the window, so it goes
    /// back there first. `None` when there is no such editor.
    pub(super) fn with_mounted_editor<R>(
        &mut self,
        f: impl FnOnce(&mut CodeEditor) -> R,
    ) -> Option<R> {
        let wanted = self.editor.active_tab().map(|t| t.id())?;
        if self.mounted_tab != Some(wanted) {
            self.mount_active_editor();
            if self.mounted_tab != Some(wanted) {
                return None;
            }
        }
        let (wb_id, slot_id) = (self.workbench_host?, self.editor_slot?);
        let wb = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(wb_id)?;
        let center_ui = wb.ensure_center_ui();
        let slot = center_ui.get_mut::<CodeEditor>(slot_id)?;
        Some(f(slot))
    }

    /// Whether a language server runs for `path` that this workspace trusts. Nothing is asked of a
    /// server on its own before that.
    pub(super) fn intelligence_server_ready(&mut self, path: &Path) -> bool {
        self.tools.lsp.document_server_key(path).is_some()
            && matches!(
                self.tools.select_server_for_document(path, None),
                ServerSelection::Selected {
                    trusted: true,
                    needs_satisfied: true,
                    ..
                }
            )
    }

    // -- completion --------------------------------------------------------------------------

    /// Puts the completion session into the editor's popup, and lets go of it when the popup closes
    /// or the text moved away from where it was asked.
    fn intelligence_sync_completion(&mut self, snap: &Snap) {
        if self.intelligence_state.completion_fed {
            let here = self
                .tools_state
                .intelligence
                .completion
                .as_ref()
                .is_some_and(|s| {
                    s.mark.path == snap.path
                        && s.mark.doc_version == snap.version
                        && s.mark.at == snap.caret
                });
            let fed_here =
                self.intelligence_state.completion_fed_at == Some((snap.version, snap.caret));
            if !snap.list_open {
                self.intelligence_state.completion_fed = false;
                self.intelligence_state.completion_fed_at = None;
                // Put away by hand, it stays away here. When it closed because something was typed or taken, the
                // answer for the new place is welcome, and can be here already.
                if snap.put_away {
                    self.intelligence_state.completion_dismissed =
                        Some((snap.tab, snap.version, snap.caret));
                } else if here && !fed_here && !snap.read_only {
                    self.intelligence_feed(snap);
                    return;
                }
                self.tools_state.intelligence.completion = None;
                return;
            }
            if here && !fed_here {
                // A newer answer for exactly this caret: replace the list in place
                self.intelligence_feed(snap);
            } else if !here && !snap.narrowing {
                // Typing or moving closes the list; make sure it is not left behind
                self.with_mounted_editor(|ed| ed.services_mut().close_completions());
                self.intelligence_state.completion_fed = false;
                self.intelligence_state.completion_fed_at = None;
                self.tools_state.intelligence.completion = None;
            }
            // else: the editor narrows the list as the word is typed, and the answer asked after
            // the typing rest replaces it when it comes
            return;
        }
        let Some(session) = self.tools_state.intelligence.completion.as_ref() else {
            return;
        };
        let here = session.mark.path == snap.path
            && session.mark.doc_version == snap.version
            && session.mark.at == snap.caret;
        let dismissed = self.intelligence_state.completion_dismissed
            == Some((snap.tab, snap.version, snap.caret));
        if !here || dismissed || snap.read_only {
            self.tools_state.intelligence.completion = None;
            return;
        }
        self.intelligence_feed(snap);
    }

    /// Asks what the chosen item of the list is, and learns from the one that was taken.
    fn intelligence_follow_list(&mut self, snap: &Snap, now: u64) {
        let Some((taken, chosen)) = self.with_mounted_editor(|ed| {
            let services = ed.services_mut();
            let taken = services.take_accepted();
            (taken, services.chosen_completion().map(|item| item.id))
        }) else {
            return;
        };
        if let Some(taken) = taken {
            let st = &mut self.intelligence_state;
            st.recent.retain(|label| *label != taken.label);
            st.recent.push_front(taken.label);
            st.recent.truncate(RECENT_COMPLETIONS);
            if let Some(asked) = st.resolving.take_if(|asked| asked.item == taken.id) {
                st.late_import = Some((asked.id, snap.tab, snap.version, snap.caret.line));
            }
            // Its brackets were written with it, or the character that took it.
            let before = snap.line[..snap.caret.column.min(snap.line.len())]
                .chars()
                .next_back();
            let due = before.map(|ch| Due {
                at: now,
                version: snap.version,
                ch,
            });
            match before {
                Some('(' | ',') => st.signature_due = due,
                Some(ch) if self.tools.lsp.triggers_completion(&snap.path, ch) => {
                    self.intelligence_state.completion_due = due;
                }
                _ => {}
            }
        }
        let Some(chosen) = chosen.filter(|_| self.intelligence_state.completion_fed) else {
            return;
        };
        self.intelligence_show_picture(snap, chosen);
        let st = &self.intelligence_state;
        if st.resolved.contains_key(&chosen)
            || st
                .resolving
                .as_ref()
                .is_some_and(|asked| asked.item == chosen)
        {
            return;
        }
        let session = self.tools_state.intelligence.completion.as_ref();
        let item = session.and_then(|session| session.items.get(chosen)?.resolve_item.clone());
        let asked = item.and_then(|item| self.tools.resolve_completion_item(&snap.path, item));
        match asked {
            Some(id) => self.intelligence_state.resolving = Some(Resolving { id, item: chosen }),
            None => _ = self.intelligence_state.resolved.insert(chosen, false),
        }
    }

    /// Puts the picture of a chosen file on its card, for one that has one.
    fn intelligence_show_picture(&mut self, snap: &Snap, chosen: usize) {
        let session = self.tools_state.intelligence.completion.as_ref();
        let item = session.and_then(|session| session.items.get(chosen));
        let Some(item) = item.filter(|item| item.kind == "file") else {
            return;
        };
        let st = &mut self.intelligence_state;
        let known = st.pictured.as_ref();
        if known.is_none_or(|(name, _)| *name != item.text) {
            let file = {
                let project = (snap.path.ancestors()).find(|dir| dir.join("project.hor").is_file());
                st.pictures.set_root(project);
                // A name says where its file is at the end of the row, a file is its own name.
                [&item.origin, &item.text]
                    .into_iter()
                    .map(|name| project.unwrap_or(&snap.path).join(name))
                    .find(|file| file.is_file())
            };
            st.pictured = Some((item.text.clone(), file));
        }
        let Some((_, Some(file))) = &st.pictured else {
            return;
        };
        st.pictures.poll();
        let picture = match st.pictures.of(file) {
            Thumb::Ready(shot) => Some(shot.small),
            _ => None,
        };
        let waits = st.pictures.pending();
        self.with_mounted_editor(|ed| ed.services_mut().set_completion_picture(picture));
        if waits {
            self.ui.request_redraw();
        }
    }

    fn intelligence_take_resolved(&mut self, done: &LspCompleted, item: usize) {
        let Answer::CompletionResolved(Some(said)) = &done.answer else {
            self.intelligence_state.resolved.insert(item, false);
            return;
        };
        self.intelligence_state.resolved.insert(item, true);
        let session = self.tools_state.intelligence.completion.as_ref();
        let language = session.map_or("", |session| language_of(&session.mark.path));
        let row = session.and_then(|session| session.items.get(item));
        let declaration = row.map_or(&*said.detail, |row| declaration_beyond(row, &said.detail));
        let text = completion_card(language, declaration, &said.documentation);
        let edits = said.additional_edits.clone();
        self.with_mounted_editor(|ed| ed.document_completion(item, &text, edits));
        self.mount_active_editor();
    }

    /// The import of an item that was taken before the server had found it. It goes in when it is above the line
    /// that was written, which nothing typed since has moved.
    fn intelligence_take_late_import(&mut self, done: &LspCompleted, tab: TabId, line: usize) {
        let Answer::CompletionResolved(Some(said)) = &done.answer else {
            return;
        };
        let above = said
            .additional_edits
            .iter()
            .all(|edit| (edit.range.end.line as usize) < line);
        if said.additional_edits.is_empty()
            || !above
            || self.editor.active_tab().map(|t| t.id()) != Some(tab)
        {
            return;
        }
        let path = self
            .editor
            .active_path()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let encoding = self.tools.lsp.position_encoding_of(&path);
        self.with_mounted_editor(|ed| ed.apply_import(&said.additional_edits, encoding));
        self.mount_active_editor();
    }

    /// Hands the completion session to the editor. Sets `completion_fed` when the list is up.
    fn intelligence_feed(&mut self, snap: &Snap) {
        let Some(session) = self.tools_state.intelligence.completion.as_ref() else {
            return;
        };
        self.intelligence_state.resolving = None;
        self.intelligence_state.resolved.clear();
        let items = session.items.clone();
        let caret = snap.caret;
        let encoding = self.tools.lsp.position_encoding_of(&snap.path);
        let recent: HashMap<String, i64> = (self.intelligence_state.recent.iter().enumerate())
            .map(|(age, label)| (label.clone(), (RECENT_COMPLETIONS - age) as i64))
            .collect();
        let language = language_of(&snap.path);
        let card_keys = shortcut_for_command_id("lsp.trigger_completion", &self.keybindings.borrow())
            .map(keys_shown)
            .unwrap_or_default();
        let fed = self
            .with_mounted_editor(|ed| {
                ed.services_mut().set_completion_card_keys(card_keys);
                feed_completions(ed, &items, encoding, caret, &recent, language)
            })
            .unwrap_or(false);
        if fed {
            self.intelligence_state.completion_fed = true;
            self.intelligence_state.completion_fed_at = Some((snap.version, snap.caret));
        } else {
            self.intelligence_state.completion_fed = false;
            self.intelligence_state.completion_fed_at = None;
            self.tools_state.intelligence.completion = None;
        }
    }

    // -- hover -------------------------------------------------------------------------------

    /// Asks for what is known about the word at the caret (`lsp.hover`). The answer is shown by
    /// `intelligence_poll` as the editor's hover popup.
    pub(super) fn intelligence_request_hover(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        self.mount_active_editor();
        let word = word_around(&mark.line_text, mark.at.column);
        if word.is_empty() {
            self.set_status(
                "Place the cursor on a symbol to use this command",
                false,
            );
            return;
        }
        let id = self
            .tools
            .request_hover(&mark.path, mark.lsp.line, mark.lsp.character);
        match id {
            Some(id) => {
                self.tools_keep_mark(Some(id), mark);
                let now = self.now_ms();
                self.intelligence_state.hover_pending = Some((id, word, now));
            }
            None if self.tools.debug.paused_value(&mark.path, &word).is_some() => {
                self.tools_state.intelligence.hover = Some(HoverSession {
                    mark,
                    text: String::new(),
                });
            }
            // The tools layer says why there is no server.
            None => self.tools_request_hover(),
        }
    }

    /// Shows the card of the problem in `line` as soon as the caret is there.
    pub(super) fn intelligence_show_problem(&mut self, path: PathBuf, line: usize) {
        self.intelligence_state.problem_card = Some((path, line, self.now_ms()));
    }

    fn intelligence_sync_problem(&mut self, snap: &Snap) {
        /// A file that takes longer to open shows no card, somebody may be somewhere else by then.
        const PATIENCE_MS: u64 = 3000;
        let Some((path, line, since)) = &self.intelligence_state.problem_card else {
            return;
        };
        let is_there = *path == snap.path && *line == snap.caret.line;
        if !is_there && self.now_ms().saturating_sub(*since) < PATIENCE_MS {
            return;
        }
        self.intelligence_state.problem_card = None;
        if is_there && let Some(mark) = self.tools_request_origin(None) {
            self.tools_state.intelligence.hover = Some(HoverSession { mark, text: String::new() });
        }
    }

    fn intelligence_sync_hover(&mut self, snap: &Snap) {
        self.intelligence_sync_problem(snap);
        if let Some((tab, version, caret)) = self.intelligence_state.hover_shown {
            let here = snap.tab == tab && snap.version == version && snap.caret == caret;
            if !here || !snap.hover_open {
                if !here && snap.hover_open {
                    self.with_mounted_editor(|ed| ed.services_mut().set_hover(None));
                }
                self.intelligence_state.hover_shown = None;
                self.tools_state.intelligence.hover = None;
                return;
            }
        }
        let Some(session) = self.tools_state.intelligence.hover.as_ref() else {
            return;
        };
        let here = session.mark.path == snap.path
            && session.mark.doc_version == snap.version
            && session.mark.at == snap.caret;
        if !here {
            self.tools_state.intelligence.hover = None;
            return;
        }
        let word = word_around(&session.mark.line_text, session.mark.at.column);
        let column = session.mark.at.column;
        let start = session.mark.line_text.get(..column).map_or(column, |head| {
            head.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
                .len()
        });
        let span = (session.mark.at.line, start, start + word.len());
        let declaration = printable(&session.text);
        let unusual = self.intelligence_unusual(span);
        let card = self.intelligence_hover_card(&snap.path, span, &unusual, &word, &declaration);
        if says_nothing(&card) {
            if self.intelligence_state.hover_shown.take().is_some() {
                self.with_mounted_editor(|ed| ed.clear_hover());
            }
            self.tools_state.intelligence.hover = None;
            return;
        }
        let shown = self.with_mounted_editor(|ed| {
            if ed.services().hover() != Some(&card) {
                ed.services_mut().set_hover(Some(card));
            }
        });
        if shown.is_some() {
            self.intelligence_state.hover_shown = Some((snap.tab, snap.version, snap.caret));
        }
    }

    /// The marked characters in the byte columns `start` to `end` of a line.
    fn intelligence_unusual(&mut self, (line, start, end): (usize, usize, usize)) -> Vec<UnusualCharacter> {
        let range = TextRange::new(TextPosition::new(line, start), TextPosition::new(line, end));
        self.with_mounted_editor(|ed| ed.unusual_in(range)).unwrap_or_default()
    }

    /// The label of the button for characters that aren't what they seem (empty for none), and remembers which it replaces.
    fn intelligence_replaces(&mut self, span: (usize, usize, usize), unusual: &[UnusualCharacter]) -> String {
        let (line, start, end) = span;
        self.intelligence_state.hover_unusual = None;
        let label = match unusual {
            [] => None,
            [one] => Some(match one.replacement() {
                Some(' ') => "Replace with Space".to_owned(),
                Some(like) => format!("Replace with {like}"),
                None => "Remove Character".to_owned(),
            }),
            several => Some(format!("Fix {} Characters", several.len())),
        };
        self.intelligence_state.hover_fix = None;
        if label.is_some() {
            let range = TextRange::new(TextPosition::new(line, start), TextPosition::new(line, end));
            self.intelligence_state.hover_unusual = Some(range);
        }
        label.unwrap_or_default()
    }

    /// Applies the fix when the hover's button was pressed.
    fn intelligence_take_hover_fix(&mut self) -> bool {
        let pressed = self
            .with_mounted_editor(|ed| ed.services_mut().take_hover_action())
            .unwrap_or(false);
        if pressed && let Some(range) = self.intelligence_state.hover_unusual.take() {
            self.with_mounted_editor(|ed| {
                ed.clear_hover();
                ed.replace_unusual(Some(range))
            });
            return true;
        }
        if !pressed {
            return false;
        }
        let Some(item) = self.intelligence_state.hover_fix.take() else {
            return self.card_run_fix();
        };
        self.guidance_fix(&item);
        true
    }

    /// The card over `word`, which covers the byte columns `start` to `end` of a line: which characters aren't what they seem, what is
    /// wrong there, then the value or declaration of the word.
    fn intelligence_hover_card(&mut self, path: &Path, span: (usize, usize, usize), unusual: &[UnusualCharacter], word: &str, declaration: &str) -> HoverInfo {
        let known = self.intelligence_word_contents(path, word, declaration);
        let is_name = !known.is_empty() && word.starts_with(|c: char| c.is_alphabetic() || c == '_');
        let mut parts = vec![about_unusual(unusual), known];
        parts.retain(|part| !part.is_empty());
        let action = self.intelligence_replaces(span, unusual);
        self.card_of(path, span, parts.join("\n\n"), action, is_name)
    }

    fn intelligence_word_contents(&self, path: &Path, word: &str, declaration: &str) -> String {
        if let Some(value) = self.tools.debug.paused_value(path, word) {
            let value_text = value.value.replace(['\r', '\n'], " ");
            if declaration.is_empty() {
                if let Some(ty) = value.type_name.as_deref() {
                    format!("```\n{word} = {value_text}\n{ty}\n```")
                } else {
                    format!("```\n{word} = {value_text}\n```")
                }
            } else {
                format!("```\n{word} = {value_text}\n```\n\n{declaration}")
            }
        } else {
            declaration.to_owned()
        }
    }

    // -- signature help ----------------------------------------------------------------------

    /// Asks what the call around the caret takes.
    fn intelligence_fire_signature(&mut self, snap: &Snap, now: u64) {
        if !self.intelligence_server_ready(&snap.path) {
            return;
        }
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        self.mount_active_editor();
        if let Some(id) =
            self.tools
                .request_signature_help(&mark.path, mark.lsp.line, mark.lsp.character)
        {
            self.intelligence_state.signature_pending = Some(SignatureRequest {
                id,
                tab: snap.tab,
                line: snap.caret.line,
                at: now,
            });
        }
    }

    fn intelligence_sync_signature(&mut self, snap: &Snap) {
        if let Some(shown) = self.intelligence_state.signature_shown {
            let before = &snap.line[..snap.caret.column.min(snap.line.len())];
            // The server is asked too, but its answer may take a while, and until then the help would be about a call
            // that is written already.
            let ended = shown.opened_here && open_brackets(before) == 0;
            if !snap.signature_open {
                self.intelligence_state.signature_shown = None;
            } else if snap.tab != shown.tab || snap.caret.line != shown.line || ended {
                self.with_mounted_editor(|ed| ed.services_mut().set_signature_help(None));
                self.intelligence_state.signature_shown = None;
            }
        }
    }

    // -- rename ------------------------------------------------------------------------------

    fn intelligence_sync_rename(&mut self, snap: &Snap) {
        let has_session = self.tools_state.intelligence.rename.is_some();
        let has_prompt = self.intelligence_state.prompt.is_some();
        match (has_session, has_prompt) {
            (true, false) => {
                let current = self
                    .tools_state
                    .intelligence
                    .rename
                    .as_ref()
                    .is_some_and(|s| {
                        s.mark.path == snap.path && s.mark.doc_version == snap.version
                    });
                if current {
                    self.intelligence_open_rename(snap);
                } else {
                    self.tools_state.intelligence.rename = None;
                }
            }
            (false, true) => {
                self.intelligence_close_prompt(true);
            }
            _ => {}
        }
    }

    /// Opens the rename prompt for the prepared rename: the current name in a text box, selected.
    fn intelligence_open_rename(&mut self, snap: &Snap) {
        let Some(session) = self.tools_state.intelligence.rename.clone() else {
            return;
        };
        let encoding = self.tools.lsp.position_encoding_of(&snap.path);
        // The server's placeholder, else the text of the range it prepared, else the word
        let mut original = session.placeholder.clone();
        if original.is_empty()
            && let Some(range) = session.range
        {
            original = self
                .with_mounted_editor(|ed| {
                    let doc = ed.document();
                    let range = lsp_range_to_text_range(doc, range, encoding);
                    (range.start.line == range.end.line)
                        .then(|| {
                            doc.line_at(range.start.line)
                                .get(range.start.column..range.end.column)
                                .map(str::to_owned)
                        })
                        .flatten()
                        .unwrap_or_default()
                })
                .unwrap_or_default();
        }
        if original.is_empty() {
            original = word_around(&snap.line, snap.caret.column);
        }
        if original.is_empty() {
            self.tools_state.intelligence.rename = None;
            self.set_status(
                "Place the cursor on a symbol to use this command",
                false,
            );
            return;
        }

        self.nav_close_picker();
        let name_at = self
            .with_mounted_editor(|code| {
                let caret = code.caret_position();
                let line = code.document().line_at(caret.line).to_owned();
                let of_name = |c: char| c.is_alphanumeric() || c == '_';
                let before = line.get(..caret.column).unwrap_or_default();
                let start = before.trim_end_matches(of_name).len();
                code.place_of(TextPosition::new(caret.line, start))
                    .or_else(|| code.place_of(caret))
            })
            .flatten()
            .unwrap_or_else(|| {
                // The name is not in view: in the upper part of the window.
                let window = self.ui.viewport();
                let left = window.x + window.width * 0.3;
                Rect::new(left, window.y + window.height * 0.2, 1.0, 1.0)
            });
        let prompt = self.rename_open(original, name_at);
        let mark = &session.mark;
        let (line, character) = (mark.lsp.line, mark.lsp.character);
        let asked = self
            .tools
            .request_references(&mark.path, line, character, true);
        if asked.is_none() {
            self.rename_take_places(&prompt, &[], encoding, &snap.path);
        }
        self.intelligence_state.rename_places = asked;
        self.intelligence_state.prompt = Some(prompt);
    }

    fn intelligence_take_places(&mut self, done: &LspCompleted) {
        let Some(prompt) = self.intelligence_state.prompt.take() else {
            return;
        };
        let places = match &done.answer {
            Answer::Places(places) => places.as_slice(),
            _ => &[],
        };
        if let Some(from) = self.editor.active_path().map(Path::to_path_buf) {
            let encoding = self.tools.lsp.position_encoding_of(&from);
            self.rename_take_places(&prompt, places, encoding, &from);
        }
        self.intelligence_state.prompt = Some(prompt);
    }

    /// Keeps the card at the name, with the keyboard.
    fn intelligence_place_prompt(&mut self) {
        let Some(prompt) = self.intelligence_state.prompt.take() else {
            return;
        };
        self.rename_place(&prompt);
        if self.ui.focused() != Some(prompt.card) {
            self.ui.set_keyboard_focus(Some(prompt.card));
        }
        self.intelligence_state.prompt = Some(prompt);
    }

    /// Takes the prompt off the screen. `restore_focus` gives the keyboard back to what had it.
    fn intelligence_close_prompt(&mut self, restore_focus: bool) -> Option<RenamePrompt> {
        let prompt = self.intelligence_state.prompt.take()?;
        self.intelligence_state.rename_places = None;
        self.ui.remove(prompt.card);
        self.intelligence_state.closed.push(prompt.card);
        if restore_focus {
            self.intelligence_restore_focus(prompt.previous_focus);
        }
        Some(prompt)
    }

    fn intelligence_restore_focus(&mut self, previous: Option<WidgetId>) {
        match previous {
            Some(id) => self.ui.set_keyboard_focus(Some(id)),
            None => self.focus_editor_slot(),
        }
    }

    /// The new name was given: sends the rename.
    fn intelligence_submit_rename(&mut self, typed: &str) {
        let Some(prompt) = self.intelligence_close_prompt(true) else {
            return;
        };
        let name = typed.trim();
        if name.is_empty() || name == prompt.original {
            self.tools_state.intelligence.rename = None;
            self.set_status(
                "Enter a name that differs from the current one",
                true,
            );
            return;
        }
        match self.tools_confirm_rename(name) {
            Ok(_) => self.set_status(format!("Renaming {} to {name}...", prompt.original), false),
            Err(refusal) => {
                self.tools_state.intelligence.rename = None;
                self.set_status(format!("Can't rename: {refusal}"), true);
            }
        }
    }

    fn intelligence_cancel_rename(&mut self) {
        self.intelligence_close_prompt(true);
        self.tools_state.intelligence.rename = None;
    }

    /// Whether a new name is being typed.
    pub(super) fn intelligence_prompt_open(&self) -> bool {
        self.intelligence_state.prompt.is_some()
    }

    #[cfg(test)]
    pub(super) fn intelligence_take_prompt(&mut self) -> Option<RenamePrompt> {
        self.intelligence_state.prompt.take()
    }

    #[cfg(test)]
    pub(super) fn intelligence_put_prompt(&mut self, prompt: RenamePrompt) {
        self.intelligence_state.prompt = Some(prompt);
    }

    /// The lines beneath the new name.
    #[cfg(test)]
    pub(super) fn intelligence_prompt_list(&self) -> String {
        let prompt = self.intelligence_state.prompt.as_ref();
        self.rename_list_text(prompt.expect("the prompt"))
    }

    // -- code actions ------------------------------------------------------------------------

    /// Asks for the fixes and refactorings of what is selected, or else of the caret (`lsp.code_actions`, a press
    /// on the lightbulb). The answer opens the menu.
    pub(super) fn intelligence_request_code_actions(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let encoding = self.tools.lsp.position_encoding_of(&mark.path);
        let selected = self.with_editor(|ed| {
            let document = ed.active_tab()?.document();
            let selection = Some(document.selection()).filter(|_| document.has_selection())?;
            let place = |at: TextPosition| character_of(document.line_at(at.line), at, encoding);
            Some(LspRange::new(place(selection.start()), place(selection.end())))
        });
        self.mount_active_editor();
        let range = selected.unwrap_or_else(|| {
            let problems = self.editor.active_tab().map_or(&[][..], |tab| tab.diagnostics());
            place_of_a_fix(problems, mark.lsp, lsp_len(&mark.line_text, encoding))
        });
        match self.tools.request_code_actions(&mark.path, range, None) {
            Some(id) => {
                self.tools_keep_mark(Some(id), mark);
                let now = self.now_ms();
                self.intelligence_state.actions_pending = Some((id, now));
            }
            // The tools layer says why there is no server
            None => self.tools_request_code_actions(),
        }
    }

    /// Shows what a server offered, when the text is still what it was asked about.
    fn intelligence_sync_actions(&mut self, snap: &Snap) {
        if self.intelligence_state.prompt.is_some() {
            return;
        }
        let Some(session) = self.tools_state.intelligence.code_actions.take() else {
            return;
        };
        if session.mark.path == snap.path && session.mark.doc_version == snap.version {
            self.intelligence_open_actions(session);
        }
    }

    /// The menu of fixes at the caret: what mends something first, then what reshapes the code,
    /// then what concerns the whole file, each in the order of the server.
    fn intelligence_open_actions(&mut self, session: CodeActionsSession) {
        let group = |action: &LspCodeAction| match action.kind.as_str() {
            _ if action.preferred || action.fixes() => 0,
            kind if kind.starts_with("refactor") => 1,
            kind if kind.starts_with("source") => 2,
            _ => 3,
        };
        let mut order: Vec<usize> = (0..session.actions.len()).collect();
        order.sort_by_key(|&index| {
            let action = &session.actions[index];
            (group(action), !action.preferred)
        });
        let mut menu = MenuEntries::new();
        let mut before = None;
        for index in order {
            let action = &session.actions[index];
            let group = group(action);
            if before.replace(group).is_some_and(|last| last != group) {
                menu.add_separator();
            }
            let row = menu.add(action_title(&action.title), AppAction::RunCommand(format!("{RUN_ACTION}{index}")));
            let files = action.edit.edits.len();
            if files > 1 {
                row.end = format!("{files} files");
            }
        }
        self.intelligence_state.offered = Some(session);
        self.nav_close_picker();
        self.shell_open_menu_at_caret(menu);
    }

    /// Carries out the action `index` of those offered last.
    pub(super) fn intelligence_run_action(&mut self, index: usize) {
        if let Some(session) = self.tools_state.intelligence.code_actions.take() {
            if self.whole_file_prepare(&session, index) {
                return;
            }
            self.tools_state.intelligence.code_actions = Some(session);
        }
        let Some(action) = self
            .tools_state
            .intelligence
            .code_actions
            .as_ref()
            .and_then(|s| s.actions.get(index))
            .cloned()
        else {
            return;
        };
        let encoding = self.tools_state.intelligence.code_actions.as_ref().map(|session| self.tools.lsp.position_encoding_of(&session.mark.path));
        if self.convert_all_takes(&action, encoding.unwrap_or(PositionEncodingKind::Utf16)) {
            self.tools_state.intelligence.code_actions = None;
            return;
        }
        let title = action.title.replace('`', "");
        // The server only named it and can't say more.
        let empty = action.edit.edits.is_empty()
            && action.edit.operations.is_empty()
            && action.command.is_none();
        if empty {
            self.tools_state.intelligence.code_actions = None;
            self.set_status(
                "The language server couldn't prepare this fix. Request quick fixes again.",
                true,
            );
            return;
        }
        match self.tools_accept_code_action(index) {
            Ok(edited) if edited.files() > 1 => {
                self.tools_say_edited(format!("{title}: {}", edited.extent()), edited);
            }
            Ok(edited) => self.tools_say_edited(title, edited),
            Err(refusal) => {
                self.tools_state.intelligence.code_actions = None;
                self.set_status(format!("Code action: {refusal}"), true);
            }
        }
    }

    // -- the lightbulb -----------------------------------------------------------------------

    fn intelligence_sync_bulb(&mut self, snap: &Snap, now: u64) {
        let key: BulbKey = (snap.tab, snap.version, snap.caret.line);
        if self.intelligence_state.bulb.key != Some(key) {
            self.intelligence_state.bulb.key = Some(key);
            self.intelligence_state.bulb.rest_since = now;
            self.intelligence_hide_bulb();
        }
        if self
            .intelligence_state
            .bulb
            .pending
            .as_ref()
            .is_some_and(|p| now.saturating_sub(p.at) > REQUEST_PATIENCE_MS)
        {
            self.intelligence_state.bulb.pending = None;
        }
        // Only a line with a problem on it is worth asking about
        let line = snap.caret.line;
        let has_problem = self
            .editor
            .active_tab()
            .is_some_and(|t| t.diagnostics().iter().any(|d| d.line == line));
        if !has_problem {
            return;
        }
        let known = self
            .intelligence_state
            .bulb
            .answers
            .iter()
            .find(|(k, _, _)| *k == key)
            .map(|&(_, any, preferred)| (any, preferred));
        if let Some((any, preferred)) = known {
            if any {
                self.intelligence_show_bulb(line, preferred);
            }
            return;
        }
        let rested =
            now.saturating_sub(self.intelligence_state.bulb.rest_since) >= LIGHTBULB_REST_MS;
        if !rested
            || self.intelligence_state.bulb.pending.is_some()
            || snap.selecting
            || self.tools.lsp.change_pending(&snap.path)
            || !self.intelligence_server_ready(&snap.path)
        {
            return;
        }
        let encoding = self.tools.lsp.position_encoding_of(&snap.path);
        let problems = self.editor.active_tab().map_or(&[][..], |tab| tab.diagnostics());
        let caret = character_of(&snap.line, snap.caret, encoding);
        let range = place_of_a_fix(problems, caret, lsp_len(&snap.line, encoding));
        if let Some(id) = self.tools.request_code_actions(&snap.path, range, None) {
            self.intelligence_state.bulb.pending = Some(BulbRequest { id, key, at: now });
        }
    }

    fn intelligence_show_bulb(&mut self, line: usize, preferred: bool) {
        if self.intelligence_state.bulb.shown == Some((line, preferred)) {
            return;
        }
        if self
            .with_mounted_editor(|ed| ed.set_action_line(Some(line), preferred))
            .is_some()
        {
            self.intelligence_state.bulb.shown = Some((line, preferred));
            self.tools_state.action_line = Some(line);
        }
    }

    fn intelligence_hide_bulb(&mut self) {
        if self.intelligence_state.bulb.shown.take().is_some() {
            self.with_mounted_editor(|ed| ed.set_action_line(None, false));
        }
        self.tools_state.action_line = None;
    }

    // -- typing ------------------------------------------------------------------------------

    /// Notices what was typed since the last frame and asks for completion or signature help once
    /// typing rests.
    fn intelligence_watch_typing(&mut self, snap: &Snap, now: u64) {
        let last = self.intelligence_state.last;
        if let Some(last) = last
            && last.tab == snap.tab
            && last.version != snap.version
        {
            let typed = if snap.selecting || snap.read_only {
                None
            } else {
                typed_char(&snap.line, last.caret, snap.caret)
            };
            let entered = !snap.selecting
                && !snap.read_only
                && snap.lines == last.lines + 1
                && snap.caret.line == last.caret.line + 1
                && snap.line.get(..snap.caret.column).is_some_and(|before| before.trim().is_empty());
            if let Some(ch) = typed.or(entered.then_some('\n')) {
                self.format_as_typed(&snap.path, ch);
            }
            match typed {
                Some(ch) => {
                    if matches!(ch, '(' | ',' | ')') {
                        self.intelligence_state.signature_due = Some(Due {
                            at: now,
                            version: snap.version,
                            ch,
                        });
                    }
                    // The columns of a table come behind the point after its name.
                    let triggers = self.tools.lsp.triggers_completion(&snap.path, ch) || ch == '.' && self.queries_fields().is_some();
                    let session = self.tools_state.intelligence.completion.as_ref();
                    let whole = session.is_some_and(|session| !session.incomplete);
                    // The editor narrows a list that is whole. One that is on its way is narrowed when it comes.
                    let narrows = snap.list_open && whole
                        || self.intelligence_state.auto_completion.is_some();
                    if triggers || is_identifier(ch) && !narrows {
                        let rest = if triggers || !snap.list_open {
                            0
                        } else {
                            COMPLETION_REST_MS
                        };
                        self.intelligence_state.completion_due = Some(Due {
                            at: now + rest,
                            version: snap.version,
                            ch,
                        });
                    } else {
                        self.intelligence_state.completion_due = None;
                    }
                }
                // Deleted, pasted, undone: nothing to follow up
                None => {
                    // What was taken from the list has asked for its own just now.
                    let st = &mut self.intelligence_state;
                    st.completion_due.take_if(|due| due.version != snap.version);
                }
            }
        }
        // The parameters follow the caret from one to the next, and go when it leaves the call, also
        // over a bracket that was there already.
        if let Some(last) = last
            && (self.intelligence_state.signature_shown.is_some()
                || self.intelligence_state.signature_pending.is_some())
            && self.intelligence_state.signature_due.is_none()
            && last.tab == snap.tab
            && last.caret != snap.caret
            && (last.version == snap.version
                || typed_char(&snap.line, last.caret, snap.caret).is_none())
        {
            self.intelligence_state.signature_due = Some(Due {
                at: now,
                version: snap.version,
                ch: ',',
            });
        }

        // Also when more was typed since: it is about the call the caret is in now.
        let due = &mut self.intelligence_state.signature_due;
        if due.take_if(|due| now >= due.at).is_some() {
            self.intelligence_fire_signature(snap, now);
        }
        if let Some(due) = self.intelligence_state.completion_due
            && due.version == snap.version
            && now >= due.at
        {
            self.intelligence_state.completion_due = None;
            self.intelligence_fire_completion(snap, due.ch);
        }
        if self
            .intelligence_state
            .signature_pending
            .as_ref()
            .is_some_and(|p| now.saturating_sub(p.at) > REQUEST_PATIENCE_MS)
        {
            self.intelligence_state.signature_pending = None;
        }
    }

    fn intelligence_fire_completion(&mut self, snap: &Snap, ch: char) {
        if snap.selecting || snap.read_only {
            return;
        }
        let served = self.intelligence_server_ready(&snap.path);
        let has_names = !served && self.queries_fields().is_some();
        if !served && !has_names && !(is_identifier(ch) && self.settings.borrow().word_suggestions) {
            return;
        }
        let Some(mark) = self.tools_request_origin(Some(word_start_of)) else {
            return;
        };
        self.mount_active_editor();
        if has_names && (self.intelligence_offer_columns(&mark) || ch == '.') {
            return;
        }
        if !served {
            // In a text for people a list that comes up by itself is in the way of Enter.
            let prose = self.editor.active_tab().is_none_or(|tab| {
                matches!(tab.language_id().as_str(), "markdown" | "plaintext" | "plain text" | "text" | "log")
            });
            if !prose {
                self.intelligence_offer_words(mark);
            }
            return;
        }
        let trigger = if self.tools.lsp.triggers_completion(&mark.path, ch) {
            CompletionTrigger::Character(ch)
        } else {
            CompletionTrigger::Invoked
        };
        let id = self.tools.request_completion(
            &mark.path,
            mark.lsp.line,
            mark.lsp.character,
            mark.word_start_lsp,
            trigger,
        );
        if let Some(id) = id {
            self.tools_keep_mark(Some(id), mark);
            self.intelligence_state.auto_completion = Some(id);
        }
    }

    /// Offers the tables and columns of the database that a `.sql` file runs in. `false` when it has none that fit.
    pub(super) fn intelligence_offer_columns(&mut self, mark: &RequestMark) -> bool {
        let Some((fields, dialect)) = self.queries_fields() else { return false };
        let read = self.with_editor(|editor| {
            let document = editor.active_tab()?.document();
            Some((document.text(), document.offset_of(TextPosition { line: mark.at.line, column: mark.word_start })))
        });
        self.mount_active_editor();
        let Some((text, at)) = read else { return false };
        let typed = mark.line_text.get(mark.word_start..mark.at.column).unwrap_or_default().to_lowercase();
        let all = statements::split(&text, dialect);
        let (one, at) = statements::at(&all, at).filter(|one| one.at.contains(&at) || one.at.end == at).map_or((text.as_str(), at), |one| (&text[one.at.clone()], at - one.at.start));
        let offers = names::offers(one, at, &fields, dialect);
        if !offers.iter().any(|offer| offer.name.to_lowercase().contains(&typed)) {
            return false;
        }
        let items: Vec<Completion> = offers
            .into_iter()
            .map(|offer| Completion {
                text: offer.name,
                detail: offer.about,
                insert_text: offer.written,
                parameters: String::new(),
                origin: String::new(),
                filter: None,
                snippet: None,
                commit: String::new(),
                preselect: false,
                documentation: String::new(),
                kind: if offer.is_table { "class" } else { "property" },
                additional_edits: Vec::new(),
                replacement_start: None,
                replacement_end: None,
                resolve_item: None,
            })
            .collect();
        self.intelligence_show_offers(mark.clone(), items);
        true
    }

    /// Offers the words of the open files in the same language for the one at the caret. `false` when none goes with it.
    pub(super) fn intelligence_offer_words(&mut self, mark: RequestMark) -> bool {
        let typed = mark.line_text.get(mark.word_start..mark.at.column).unwrap_or_default();
        if typed.starts_with(char::is_numeric) {
            return false;
        }
        let at = (mark.at.line, mark.at.column);
        let words = self.with_editor(|ed| {
            let (id, language) = ed.active_tab().map(|tab| (tab.id(), tab.language_id()))?;
            let here = ed.active_tab()?.document().lines();
            let others = (ed.tabs().iter())
                .filter(|tab| tab.id() != id && tab.diff_kind().is_none() && tab.language_id() == language)
                .map(|tab| tab.document().lines());
            Some(super::words::words_like(here, at, others, typed))
        });
        self.mount_active_editor();
        let mut items: Vec<Completion> = (words.unwrap_or_default().into_iter())
            .map(|text| Completion {
                text,
                detail: String::new(),
                insert_text: None,
                parameters: String::new(),
                origin: String::new(),
                filter: None,
                snippet: None,
                commit: String::new(),
                preselect: false,
                documentation: String::new(),
                kind: "text",
                additional_edits: Vec::new(),
                replacement_start: None,
                replacement_end: None,
                resolve_item: None,
            })
            .collect();
        self.snippets_offer(&mark, &mut items);
        if items.is_empty() {
            return false;
        }
        self.intelligence_show_offers(mark, items);
        true
    }

    /// Opens the list with what Hex offers without a language server.
    fn intelligence_show_offers(&mut self, mark: RequestMark, items: Vec<Completion>) {
        self.snippets_prepare(&items);
        self.tools_state.intelligence.completion = Some(CompletionSession { mark, items, incomplete: false });
        self.ui.request_redraw();
    }

    // -- what the servers answered --------------------------------------------------------------

    /// First look at every answer of a language server. Returns `true` for the answers to the
    /// requests this module made itself (completion and signature help after typing, the hover and
    /// the code actions of the commands, the lightbulb), which then need nothing more; `false` for
    /// all others.
    pub(super) fn intelligence_handle_response(&mut self, done: &LspCompleted) -> bool {
        let id = done.id;
        let st = &self.intelligence_state;
        if st.auto_completion == Some(id) {
            self.intelligence_state.auto_completion = None;
            self.intelligence_take_completion(done);
        } else if let Some(asked) = self
            .intelligence_state
            .resolving
            .take_if(|asked| asked.id == id)
        {
            self.intelligence_take_resolved(done, asked.item);
        } else if let Some((_, tab, _, line)) = self
            .intelligence_state
            .late_import
            .take_if(|late| late.0 == id)
        {
            self.intelligence_take_late_import(done, tab, line);
        } else {
            return self.intelligence_handle_other_response(done);
        }
        true
    }

    fn intelligence_handle_other_response(&mut self, done: &LspCompleted) -> bool {
        let id = done.id;
        let st = &self.intelligence_state;
        if st.signature_pending.as_ref().is_some_and(|p| p.id == id) {
            if let Some(request) = self.intelligence_state.signature_pending.take() {
                self.intelligence_take_signature(done, &request);
            }
        } else if st.hover_pending.as_ref().is_some_and(|p| p.0 == id) {
            if let Some((_, word, _)) = self.intelligence_state.hover_pending.take() {
                self.intelligence_take_hover(done, &word);
            }
        } else if st.rename_places == Some(id) {
            self.intelligence_state.rename_places = None;
            self.intelligence_take_places(done);
        } else if st.actions_pending.is_some_and(|p| p.0 == id) {
            self.intelligence_state.actions_pending = None;
            self.intelligence_take_actions(done);
        } else if st.bulb.pending.as_ref().is_some_and(|p| p.id == id) {
            if let Some(request) = self.intelligence_state.bulb.pending.take() {
                self.intelligence_take_bulb(done, request.key);
            }
        } else if let Some((_, tab, version)) = st.symbol.pending.filter(|pending| pending.0 == id) {
            self.intelligence_state.symbol.pending = None;
            self.intelligence_take_symbol(done, tab, version);
        } else if st.card_fix.waits_for(id) {
            self.card_take_fixes(done);
        } else if st.card_places.waits_for(id) {
            self.card_take_places(done);
        } else if st.dwell.pending == Some(id) {
            self.intelligence_state.dwell.pending = None;
            if let Answer::Hover(Some(text)) = &done.answer
                && let Some(target) = self.intelligence_state.dwell.target.as_mut()
            {
                target.declaration = printable(text);
            }
        } else if st.extras.inlay_pending.is_some_and(|p| p.0 == id) {
            if let Some((_, tab, version)) = self.intelligence_state.extras.inlay_pending.take() {
                self.intelligence_take_inlays(done, tab, version);
            }
        } else if st.extras.lens_pending.is_some_and(|p| p.0 == id) {
            if let Some((_, tab, version)) = self.intelligence_state.extras.lens_pending.take() {
                self.intelligence_take_lenses(done, tab, version);
            }
        } else {
            return false;
        }
        true
    }

    fn intelligence_take_completion(&mut self, done: &LspCompleted) {
        let mark = self.tools_state.intelligence.marks.remove(&done.id);
        if let (Answer::Completions(list), Some(mark)) = (&done.answer, mark)
            && let Some(mark) = self.intelligence_mark_now(mark)
        {
            let mut list = list.clone().unwrap_or_default();
            self.snippets_offer(&mark, &mut list.items);
            if list.items.is_empty() {
                self.mount_active_editor();
                return;
            }
            self.snippets_prepare(&list.items);
            self.tools_state.last_completions = list.items.iter().map(|i| i.text.clone()).collect();
            self.tools_state.intelligence.completion = Some(CompletionSession {
                mark,
                items: list.items,
                incomplete: list.incomplete,
            });
        }
        self.mount_active_editor();
    }

    /// The mark as it is now when nothing but more letters of the same word were typed since, for the list to be
    /// narrowed by them. `None` when the text or the caret went elsewhere.
    fn intelligence_mark_now(&mut self, mut mark: RequestMark) -> Option<RequestMark> {
        if self.tools_mark_is_current(&mark) {
            return Some(mark);
        }
        let now = self
            .tools_request_origin(None)
            .filter(|now| now.path == mark.path)?;
        let (asked, at) = (mark.at.column, now.at.column);
        let grown = now.at.line == mark.at.line
            && now.line_count == mark.line_count
            && now.line_text.get(..asked) == mark.line_text.get(..asked)
            && now.line_text.get(asked..at)?.chars().all(is_identifier)
            && now.line_text.get(at..) == mark.line_text.get(asked..);
        grown.then(|| {
            mark.doc_version = now.doc_version;
            mark.at = now.at;
            mark.line_text = now.line_text;
            mark
        })
    }

    fn intelligence_take_hover(&mut self, done: &LspCompleted, word: &str) {
        let Some(mark) = self.tools_state.intelligence.marks.remove(&done.id) else {
            return;
        };
        if !self.tools_mark_is_current(&mark) {
            return;
        }
        match &done.answer {
            Answer::Hover(Some(text)) => {
                self.tools_state.last_hover = Some(text.clone());
                self.tools_state.intelligence.hover = Some(HoverSession {
                    mark,
                    text: text.clone(),
                });
            }
            _ if self.tools.debug.paused_value(&mark.path, word).is_some() => {
                self.tools_state.intelligence.hover = Some(HoverSession {
                    mark,
                    text: String::new(),
                });
            }
            Answer::Hover(_) => {
                self.set_status(format!("No symbol information for {word}"), false)
            }
            Answer::Failed(err) => self.set_status(format!("Language server error: {err}"), true),
            _ => {}
        }
    }

    fn intelligence_take_actions(&mut self, done: &LspCompleted) {
        let mark = self.tools_state.intelligence.marks.remove(&done.id);
        match &done.answer {
            Answer::Actions(actions) if actions.is_empty() => {
                self.tools_state.intelligence.code_actions = None;
                self.set_status(
                    "No fixes, refactorings or agent actions for this line",
                    false,
                );
            }
            Answer::Actions(actions) => {
                if let Some(mark) = mark
                    && self.tools_mark_is_current(&mark)
                {
                    self.tools_state.intelligence.code_actions = Some(CodeActionsSession {
                        mark,
                        actions: actions.clone(),
                    });
                }
                self.mount_active_editor();
            }
            Answer::Failed(err) => self.set_status(format!("Language server error: {err}"), true),
            _ => {}
        }
    }

    fn intelligence_take_bulb(&mut self, done: &LspCompleted, key: BulbKey) {
        let (any, preferred) = match &done.answer {
            Answer::Actions(actions) => (
                actions.iter().any(|a| a.fixes() || a.preferred),
                actions.iter().any(|a| a.preferred),
            ),
            // A server that could not say has nothing to show; the line is not asked again as it is
            _ => (false, false),
        };
        let answers = &mut self.intelligence_state.bulb.answers;
        if answers.len() >= LIGHTBULB_ANSWERS {
            answers.pop_front();
        }
        answers.push_back((key, any, preferred));
    }

    fn intelligence_take_signature(&mut self, done: &LspCompleted, request: &SignatureRequest) {
        let Answer::Signature(help) = &done.answer else {
            return;
        };
        let current = self.editor.active_tab().map(|t| t.id()) == Some(request.tab);
        let language = self
            .editor
            .active_path()
            .map_or(String::new(), |path| language_of(path).to_owned());
        let shown = help.as_ref().and_then(|h| h.current()).map(|signature| {
            let active: String = signature
                .text
                .chars()
                .skip(signature.start)
                .take(signature.length)
                .collect();
            let has_active = signature.length > 0 && !active.is_empty();
            let mut docs = Vec::new();
            if !signature.documentation.is_empty() {
                docs.push(signature.documentation.clone());
            }
            if !signature.parameter_documentation.is_empty() {
                docs.push(signature.parameter_documentation.clone());
            }
            EditorSignature {
                label: signature.text.clone(),
                documentation: (!docs.is_empty()).then(|| docs.join("\n\n")),
                parameters: if has_active { vec![active] } else { Vec::new() },
                active_parameter: has_active.then_some(0),
                language: language.clone(),
            }
        });
        if !current {
            return;
        }
        let line = request.line;
        let opened_here = self
            .with_mounted_editor(|ed| {
                let caret = ed.caret_position();
                if caret.line != line {
                    return None;
                }
                // More was typed meanwhile, mostly in the same parameter. Where that isn't so the next
                // answer is on its way.
                let open = shown.is_some();
                ed.services_mut().set_signature_help(shown);
                let line = ed.document().line_at(caret.line);
                let before = &line[..caret.column.min(line.len())];
                open.then(|| open_brackets(before) > 0)
            })
            .flatten();
        self.intelligence_state.signature_shown =
            opened_here.map(|opened_here| ShownSignature { tab: request.tab, line, opened_here });
    }

    // -- overlay actions and commands --------------------------------------------------------

    /// Routes the actions of the rename prompt. Returns `true` when
    /// `widget` is one of them (or was, this frame), so nothing else handles it.
    pub(super) fn intelligence_handle_ui_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        if self.intelligence_state.closed.contains(&widget) {
            return true;
        }
        if self.intelligence_state.prompt.as_ref().is_none_or(|prompt| prompt.card != widget) {
            return false;
        }
        match action {
            Action::Submitted(text) => self.intelligence_submit_rename(text),
            Action::Custom(name) if name == DISMISS => self.intelligence_cancel_rename(),
            _ => {}
        }
        true
    }

    /// Peek Definition (`Alt+F12`) / Peek References (`Shift+F12`): requests the target
    /// locations from the active language server (and shows a DAP `DataTip` if stopped in the
    /// debugger when inspecting a symbol).
    fn intelligence_request_peek(&mut self, references: bool) {
        if references {
            if self.tools_find_references() {
                self.set_status("Searching for references...", false);
            }
        } else if self.tools_go_to_definition() {
            self.rooms_await_peek();
            self.set_status("Searching for the definition...", false);
        }
    }

    /// The commands this module answers for: `lsp.hover`, `lsp.code_actions`, `editor.peek_definition`,
    /// `editor.peek_references` and those of `whole_file`.
    pub(super) fn intelligence_handle_command(&mut self, cmd_id: &str) -> bool {
        if let Some(index) = cmd_id.strip_prefix(RUN_ACTION) {
            self.tools_state.intelligence.code_actions = self.intelligence_state.offered.take();
            self.intelligence_run_action(index.parse().unwrap_or(usize::MAX));
            self.mount_active_editor();
            return true;
        }
        let id = Tools::normalize_command_id(cmd_id);
        if self.whole_file_command(id) || self.convert_all_command(id) {
            return true;
        }
        let of_a_name = ["lsp.go_to_definition", "lsp.find_references", "lsp.rename", "lsp.code_actions"];
        if of_a_name.contains(&id) || id.contains("peek_") || id == "editor.definition_to_side" {
            self.card_place_caret();
        }
        match id {
            "lsp.hover" => {
                self.intelligence_request_hover();
                true
            }
            "lsp.code_actions" => {
                self.intelligence_request_code_actions();
                true
            }
            "lsp.semantic_tokens" => {
                self.intelligence_state.semantic_refresh = true;
                true
            }
            "editor.peek_definition" | "lsp.peek_definition" => {
                self.intelligence_request_peek(false);
                true
            }
            "editor.definition_to_side" => {
                if self.tools_go_to_definition() {
                    self.rooms_await_beside();
                }
                true
            }
            "editor.peek_references" | "lsp.peek_references" => {
                self.intelligence_request_peek(true);
                true
            }
            _ => false,
        }
    }
}

/// Whether `point` is on the card, on the word it is about, or between the two, each with
/// [`HOVER_REACH`] around it.
fn on_the_way(point: Vec2, word: Rect, card: Rect) -> bool {
    let (upper, lower) = if word.y <= card.y {
        (word, card)
    } else {
        (card, word)
    };
    if point.y < upper.y - HOVER_REACH || point.y > lower.bottom() + HOVER_REACH {
        return false;
    }
    // Between the two the sides run straight from the one to the other.
    let gap = lower.y - upper.bottom();
    let t = if gap > 0.0 {
        ((point.y - upper.bottom()) / gap).clamp(0.0, 1.0)
    } else if point.y < lower.y {
        0.0
    } else {
        1.0
    };
    let (mut left, mut right) = (
        upper.x + (lower.x - upper.x) * t,
        upper.right() + (lower.right() - upper.right()) * t,
    );
    // Where the two share a row, both are there.
    if gap <= 0.0 && point.y >= lower.y && point.y <= upper.bottom() {
        left = upper.x.min(lower.x);
        right = upper.right().max(lower.right());
    }
    point.x >= left - HOVER_REACH && point.x <= right + HOVER_REACH
}

/// The name of a file's language as Markdown says it before code.
fn language_of(path: &Path) -> &str {
    path.extension().and_then(|end| end.to_str()).unwrap_or("")
}

/// `detail` as far as it says more than the row of the item does already.
fn declaration_beyond<'a>(row: &Completion, detail: &'a str) -> &'a str {
    if [row.kind, &*row.text, &*row.origin].contains(&detail) {
        ""
    } else {
        detail
    }
}

/// The card of an item: its declaration in the colours of the code, and what is written about it.
fn completion_card(language: &str, declaration: &str, documentation: &str) -> String {
    let declaration = declaration.trim();
    // Some servers begin with the declaration themselves.
    if declaration.is_empty()
        || documentation.contains(declaration) && documentation.starts_with("```")
    {
        return documentation.to_owned();
    }
    format!("```{language}\n{declaration}\n```\n\n{documentation}")
}

/// Lists the server's items as the editor's list, with the ranges and the edits that come with them.
/// Done in one go so the list is the one for this document version and caret.
fn feed_completions(
    ed: &mut CodeEditor,
    items: &[Completion],
    encoding: PositionEncodingKind,
    caret: TextPosition,
    recent: &HashMap<String, i64>,
    language: &str,
) -> bool {
    let rows: Vec<EditorCompletion> = items
        .iter()
        .enumerate()
        .map(|(id, item)| EditorCompletion {
            label: item.text.clone(),
            detail: (!item.origin.is_empty()).then(|| item.origin.clone()),
            documentation: Some(completion_card(
                language,
                declaration_beyond(item, &item.detail),
                &item.documentation,
            ))
            .filter(|card| !card.is_empty())
            .filter(|_| item.resolve_item.is_none() || !item.documentation.is_empty()),
            insert_text: item.insert_text.clone(),
            kind: (!item.kind.is_empty()).then(|| item.kind.to_owned()),
            parameters: item.parameters.clone(),
            filter: item.filter.clone(),
            snippet: item.snippet.clone(),
            commit: item.commit.clone(),
            id,
            boost: recent.get(&item.text).copied().unwrap_or(0)
                + if item.preselect { 50 } else { 0 },
        })
        .collect();
    let (ranges, extras) = {
        let doc = ed.document();
        let ranges: Vec<Option<TextRange>> = items
            .iter()
            .map(|item| {
                let start = lsp_position_to_text_position(doc, item.replacement_start?, encoding);
                let end = item
                    .replacement_end
                    .map_or(caret, |p| lsp_position_to_text_position(doc, p, encoding));
                // A range the caret is not in is not what the user is completing
                let fits = start.line == caret.line
                    && end.line == caret.line
                    && start.column <= caret.column
                    && caret.column <= end.column;
                fits.then(|| TextRange::new(start, end))
            })
            .collect();
        let extras: Vec<Vec<horizon_tooling::TextEdit>> =
            items.iter().map(|i| i.additional_edits.clone()).collect();
        (ranges, extras)
    };
    // One range for every item (the usual answer) lets the editor keep the list up and narrow it
    // as the word is typed, without closing and opening it in between.
    let uniform = ranges
        .first()
        .copied()
        .filter(|first| ranges.iter().all(|r| *r == *first));
    if let Some(replace) = uniform {
        let any_extra = extras.iter().any(|e| !e.is_empty());
        ed.update_completions(rows, replace, if any_extra { extras } else { Vec::new() });
        return !ed.services().completions().is_empty();
    }
    let token = ed.begin_completion_request();
    if !ed.complete_request(token, rows) {
        return false;
    }
    let services = ed.services_mut();
    services.set_completion_replace_ranges(ranges);
    services.set_completion_additional_lsp_edits(extras);
    true
}

impl super::HexApp {
    // -- the pointer -------------------------------------------------------------------------

    /// Tells the module where the pointer is, in the coordinates the editor is hit-tested in. Called
    /// once a frame by `tools_poll`, before `intelligence_poll`.
    pub(super) fn intelligence_note_pointer(&mut self, mouse: Vec2) {
        self.intelligence_state.pointer = mouse;
    }

    /// Takes the card with a value away, on Escape. It doesn't come again before the pointer moved.
    pub(super) fn intelligence_dismiss_data_tip(&mut self) -> bool {
        let closed = self.data_tip_close();
        if closed {
            self.intelligence_state.dwell.target = None;
            self.intelligence_state.dwell.pending = None;
        }
        closed
    }

    /// Takes the hover away. The pointer has to rest again before the next one.
    fn intelligence_end_dwell(&mut self, now: u64) {
        if self.intelligence_state.dwell.target.is_some() {
            self.data_tip_close();
            self.with_mounted_editor(|ed| {
                if ed.hover_anchor().is_some() {
                    ed.clear_hover();
                }
            });
        }
        self.intelligence_state.dwell = Dwell {
            at: self.intelligence_state.pointer,
            since: now,
            ..Dwell::default()
        };
    }

    /// Follows the pointer's word and updates its hover when the debugger or LSP answers.
    fn intelligence_sync_dwell(&mut self, snap: &Snap, now: u64) {
        let mouse = self.intelligence_state.pointer;
        let moved = (mouse - self.intelligence_state.dwell.at).length() > DWELL_SLOP;
        let target = self.intelligence_state.dwell.target.as_ref();
        if let Some(target) = target {
            let range = target.range;
            let here = target.tab == snap.tab && target.version == snap.version;
            let tip = self.data_tip_card();
            let still_over = !moved
                || tip.is_some_and(|(_, editing)| editing)
                || self
                    .with_mounted_editor(|ed| {
                        // The pointer may also be on its way to the card's button, which can be
                        // far off when an open room holds the card away from the word.
                        let card = tip.map(|(card, _)| card).or(ed.services().hover_card());
                        let on_card = card.is_some_and(|card| {
                            ed.word_bounds(range)
                                .is_some_and(|word| on_the_way(mouse, word, card))
                        });
                        on_card
                            || ed
                                .text_position_over(mouse)
                                .and_then(|pos| hovered_range(ed, pos))
                                == Some(range)
                    })
                    .unwrap_or(false);
            if here && still_over {
                self.intelligence_render_dwell(snap);
                return;
            }
            self.intelligence_end_dwell(now);
            return;
        }

        let d = &mut self.intelligence_state.dwell;
        if moved || d.since == 0 {
            d.at = mouse;
            d.since = now;
            d.asked = false;
            return;
        }
        if d.asked
            || now.saturating_sub(d.since) < DWELL_MS
            || snap.list_open
            || snap.signature_open
            || snap.hover_open
        {
            return;
        }
        d.asked = true;
        let over = self
            .with_mounted_editor(|ed| {
                let pos = ed.text_position_over(mouse)?;
                let range = hovered_range(ed, pos)?;
                let line = ed.document().line_at(pos.line);
                let word = line.get(range.start.column..range.end.column)?;
                let is_name = !word.is_empty() && word.chars().all(is_identifier);
                let is_unusual = !ed.unusual_in(range).is_empty();
                let before = line.get(..pos.column)?;
                Some((pos, range, word.to_owned(), (is_name, is_unusual), before.to_owned(), line.to_owned()))
            })
            .flatten();
        let Some((pos, range, word, (is_name, is_unusual), prefix, line)) = over else {
            return;
        };
        let span = (range.start.line, range.start.column, range.end.column);
        if !is_name && !is_unusual && !self.card_is_wrong_at(&snap.path, span) {
            return;
        }
        self.intelligence_state.dwell.target = Some(DwellTarget {
            tab: snap.tab,
            version: snap.version,
            range,
            word,
            declaration: String::new(),
            shown: false,
            caret: None,
        });
        if !is_name {
            self.intelligence_render_dwell(snap);
            return;
        }
        if self.intelligence_server_ready(&snap.path) {
            let encoding = self.tools.lsp.position_encoding_of(&snap.path);
            self.intelligence_state.dwell.pending =
                self.tools
                    .request_hover(&snap.path, pos.line as u32, lsp_len(&prefix, encoding));
        }
        self.data_tip_ask(&snap.path, &line, range.start.column, range.end.column);
        self.intelligence_render_dwell(snap);
    }

    fn intelligence_render_dwell(&mut self, snap: &Snap) {
        let Some(range) = self.intelligence_state.dwell.target.as_ref().map(|target| target.range) else {
            return;
        };
        match self.data_tip_sync(range) {
            TipState::Nothing => {}
            TipState::Asked => return,
            TipState::Shown => {
                let shown = self.intelligence_state.dwell.target.as_mut().is_some_and(|t| std::mem::take(&mut t.shown));
                if shown {
                    self.with_mounted_editor(CodeEditor::clear_hover);
                }
                return;
            }
            TipState::Over => {
                self.intelligence_dismiss_data_tip();
                return;
            }
        }
        let Some(target) = self.intelligence_state.dwell.target.as_ref() else {
            return;
        };
        let span = (
            target.range.start.line,
            target.range.start.column,
            target.range.end.column,
        );
        let (word, declaration) = (target.word.clone(), target.declaration.clone());
        let (range, shown) = (target.range, target.shown);
        let unusual = self.intelligence_unusual(span);
        let mut card = self.intelligence_hover_card(&snap.path, span, &unusual, &word, &declaration);
        card.range = Some(range);
        let visible = self
            .with_mounted_editor(|ed| {
                if shown && ed.services().hover().is_none() {
                    return None; // The user dismissed the hover.
                }
                if says_nothing(&card) {
                    if shown && ed.hover_anchor().is_some() {
                        ed.clear_hover();
                    }
                    return Some(false);
                }
                if ed.services().hover().is_some() && (!shown || ed.hover_anchor().is_none()) {
                    return Some(false);
                }
                if ed.services().hover() != Some(&card) {
                    ed.set_hover_at(card, range.start);
                }
                Some(true)
            })
            .flatten();
        if let Some(visible) = visible {
            if let Some(target) = self.intelligence_state.dwell.target.as_mut() {
                target.shown = visible;
                target.caret = Some(target.caret.unwrap_or(snap.caret)).filter(|_| visible);
            }
        } else {
            self.intelligence_state.dwell.target = None;
            self.intelligence_state.dwell.pending = None;
        }
    }

    // -- the symbol at the caret -----------------------------------------------------------------

    /// Marks where else the symbol is used that the caret rests on.
    fn intelligence_sync_symbol(&mut self, snap: &Snap, now: u64) {
        let track = &mut self.intelligence_state.symbol;
        let at = Some((snap.tab, snap.version, snap.caret));
        if track.at != at {
            (track.at, track.since) = (at, now);
        }
        let rested = now.saturating_sub(track.since);
        track.pending.take_if(|_| rested > REQUEST_PATIENCE_MS);
        if snap.selecting || rested < SYMBOL_REST_MS || track.pending.is_some() || track.asked == at {
            return;
        }
        if !self.settings.borrow().mark_symbol {
            self.with_mounted_editor(CodeEditor::clear_symbol_marks);
            return;
        }
        self.intelligence_state.symbol.asked = at;
        let bare = |ed: &mut CodeEditor| ed.word_at_caret().is_some() && !ed.symbol_is_marked();
        if self.with_mounted_editor(bare) != Some(true) {
            return;
        }
        let asked = if self.intelligence_server_ready(&snap.path) {
            let encoding = self.tools.lsp.position_encoding_of(&snap.path);
            let at = self.with_mounted_editor(|ed| {
                horizon::ui::editor_services::text_position_to_lsp_position(ed.document(), snap.caret, encoding)
            });
            at.and_then(|at| self.tools.request_highlights(&snap.path, at.line, at.character))
        } else {
            None
        };
        match asked {
            Some(id) => self.intelligence_state.symbol.pending = Some((id, snap.tab, snap.version)),
            // Without a server every place the word is written at.
            None => _ = self.with_mounted_editor(|ed| ed.mark_symbol(None)),
        }
    }

    fn intelligence_take_symbol(&mut self, done: &LspCompleted, tab: TabId, version: u64) {
        if self.editor.active_tab().map(|t| t.id()) != Some(tab) {
            return;
        }
        let places: &[horizon_tooling::Highlight] = match &done.answer {
            Answer::Highlights(places) => places,
            _ => &[],
        };
        let path = done.path.clone().unwrap_or_default();
        let encoding = self.tools.lsp.position_encoding_of(&path);
        self.with_mounted_editor(|ed| {
            if ed.document().version() != version {
                return;
            }
            let marks: Vec<SymbolMark> = (places.iter())
                .map(|place| {
                    let range = lsp_range_to_text_range(ed.document(), place.range, encoding);
                    let writes = place.kind == horizon_tooling::HighlightKind::Write;
                    SymbolMark { start: range.start, end: range.end, writes }
                })
                .collect();
            // The caret can be on another symbol by now, and then the marks are not for this one.
            let caret = ed.document().caret();
            if marks.is_empty() || marks.iter().any(|mark| mark.start <= caret && caret <= mark.end) {
                ed.mark_symbol(Some(marks));
            }
        });
        self.mount_active_editor();
    }

    // -- the extended answers ------------------------------------------------------------------

    /// Keeps the editor's decorations (inline values, inlay hints, lenses, semantic highlighting) for
    /// the active tab, asks for them again when the text has rested, and applies what the answers of
    /// `ExtrasState` say once they are for the text that is there.
    fn intelligence_sync_extras(&mut self, snap: &Snap, now: u64) {
        if self.intelligence_state.extras.tab != Some(snap.tab) {
            self.intelligence_state.extras = ExtrasTrack {
                tab: Some(snap.tab),
                ..ExtrasTrack::default()
            };
            self.tools_state.extras.lenses = None;
            self.with_mounted_editor(|ed| {
                ed.services_mut().set_inlays(Vec::new());
                ed.services_mut().set_semantic_tokens(Vec::new());
                ed.set_lenses(Vec::new());
                ed.set_inline_hints(Vec::new());
            });
        }

        // asked again once the text rests
        match self.intelligence_state.extras.rest {
            Some((version, _)) if version == snap.version => {}
            _ => self.intelligence_state.extras.rest = Some((snap.version, now)),
        }
        let rested = self
            .intelligence_state
            .extras
            .rest
            .is_some_and(|(_, at)| now.saturating_sub(at) >= EXTRAS_REST_MS);
        if self.conflicts_sync(snap.tab, snap.version, rested) {
            self.intelligence_state.extras.lenses_dirty = true;
        }
        let wanted = Some((snap.tab, snap.version));
        if rested
            && self.intelligence_state.extras.asked != wanted
            && !snap.read_only
            && self.intelligence_server_ready(&snap.path)
        {
            self.intelligence_state.extras.asked = wanted;
            self.intelligence_ask_extras(snap);
        }

        self.intelligence_sync_semantic(snap, rested);
        if self.intelligence_state.extras.inlays_held.is_some()
            && !self.documents_text_stays()
            && let Some((done, tab, version)) = self.intelligence_state.extras.inlays_held.take()
        {
            self.intelligence_take_inlays(&done, tab, version);
        }
        self.intelligence_apply_lens_titles();
        self.intelligence_apply_lenses(snap);
        self.intelligence_apply_inline_values(snap);
        self.intelligence_take_lens_click(snap);
    }

    fn intelligence_ask_extras(&mut self, snap: &Snap) {
        let (inlays, lenses) = {
            let s = self.settings.borrow();
            (s.inlay_hints, s.code_lens_references)
        };
        let window = self
            .with_mounted_editor(|ed| {
                (
                    ed.first_visible_line(),
                    ed.visible_line_count(),
                    ed.document().line_count(),
                )
            })
            .unwrap_or((0, 0, 0));
        let (first, visible, lines) = window;
        if inlays && lines > 0 {
            let from = first.saturating_sub(100) as u32;
            let to = (first + visible + 100).min(lines) as u32;
            if let Some(id) = self.tools.request_inlay_hints(&snap.path, from, to) {
                self.intelligence_state.extras.inlay_pending = Some((id, snap.tab, snap.version));
            }
        }
        if lenses && let Some(id) = self.tools.request_code_lenses(&snap.path) {
            self.intelligence_state.extras.lens_pending = Some((id, snap.tab, snap.version));
        }
    }

    fn intelligence_take_inlays(&mut self, done: &LspCompleted, tab: TabId, version: u64) {
        let Answer::InlayHints(hints) = &done.answer else {
            return;
        };
        if self.editor.active_tab().map(|t| t.id()) != Some(tab) {
            return;
        }
        if self.documents_text_stays() {
            self.intelligence_state.extras.inlays_held = Some((done.clone(), tab, version));
            return;
        }
        let path = done.path.clone();
        let encoding = path.as_deref().map_or(PositionEncodingKind::Utf16, |p| {
            self.tools.lsp.position_encoding_of(p)
        });
        let hints = hints.clone();
        let applied = self.with_mounted_editor(|ed| {
            if ed.document().version() != version {
                return false;
            }
            let inlays: Vec<horizon::ui::editor_services::InlayHint> = {
                let doc = ed.document();
                hints
                    .iter()
                    .filter(|h| !h.text.is_empty())
                    .map(|h| horizon::ui::editor_services::InlayHint {
                        position: lsp_position_to_text_position(
                            doc,
                            LspPosition::new(h.line, h.character),
                            encoding,
                        ),
                        label: h.text.clone(),
                        padding_left: h.pad_left,
                        padding_right: h.pad_right,
                    })
                    .collect()
            };
            ed.services_mut().set_inlays(inlays);
            true
        });
        if applied == Some(true) {
            self.intelligence_state.extras.inlays_on = Some((tab, version));
        }
    }

    fn intelligence_take_lenses(&mut self, done: &LspCompleted, tab: TabId, version: u64) {
        let Answer::CodeLenses(lenses) = &done.answer else {
            return;
        };
        if self.editor.active_tab().map(|t| t.id()) != Some(tab) {
            return;
        }
        let current = self
            .with_mounted_editor(|ed| ed.document().version() == version)
            .unwrap_or(false);
        if !current {
            return;
        }
        let path = done.path.clone();
        // a lens that says nothing yet is asked for its title, a few at a time
        let mut resolving = Vec::new();
        if let Some(path) = path.as_deref() {
            for (index, lens) in lenses
                .iter()
                .enumerate()
                .filter(|(_, l)| l.title.is_empty())
                .take(24)
            {
                if let Some(id) = self.tools.resolve_code_lens_item(path, lens) {
                    resolving.push((id, index));
                }
            }
        }
        self.tools_state.extras.lenses = Some(super::tools::FileAnswer {
            path,
            stale: false,
            items: lenses.clone(),
        });
        let track = &mut self.intelligence_state.extras;
        track.lens_resolving = resolving;
        track.lenses_dirty = true;
        track.lenses_on = Some((tab, version));
    }

    /// Takes the titles `codeLens/resolve` answered into the kept lenses.
    fn intelligence_apply_lens_titles(&mut self) {
        if self.intelligence_state.extras.lens_resolving.is_empty() {
            return;
        }
        let resolving = std::mem::take(&mut self.intelligence_state.extras.lens_resolving);
        let mut waiting = Vec::new();
        let mut changed = false;
        for (id, index) in resolving {
            match self.tools_state.extras.take_lens_title(id) {
                Some(title) => {
                    if let (Some(title), Some(answer)) =
                        (title, self.tools_state.extras.lenses.as_mut())
                        && let Some(lens) = answer.items.get_mut(index)
                    {
                        lens.title = title;
                        changed = true;
                    }
                }
                None => waiting.push((id, index)),
            }
        }
        let track = &mut self.intelligence_state.extras;
        track.lens_resolving = waiting;
        track.lenses_dirty |= changed;
    }

    /// As when the server answers with lenses above some lines of the active file.
    #[cfg(test)]
    pub(super) fn intelligence_answer_lenses(&mut self, lines: &[u32]) {
        let lens = |line: &u32| horizon_tooling::CodeLens {
            line: *line,
            character: 0,
            title: "2 references".to_owned(),
            raw: serde_json::Value::Null,
        };
        self.tools_state.extras.lenses = Some(super::tools::FileAnswer {
            path: self.editor.active_path().map(Path::to_path_buf),
            stale: false,
            items: lines.iter().map(lens).collect(),
        });
        self.intelligence_state.extras.lenses_dirty = true;
    }

    /// As when the server answers with a hint in a line of the active file.
    #[cfg(test)]
    pub(super) fn intelligence_answer_hint(&mut self, line: u32, character: u32) {
        let hint = horizon_tooling::InlayHint {
            line,
            character,
            text: "name:".to_owned(),
            pad_left: false,
            pad_right: true,
            kind: None,
        };
        let version = self.with_mounted_editor(|code| code.document().version()).expect("code");
        let done = LspCompleted {
            id: RequestId::next(),
            server_key: String::new(),
            path: self.editor.active_path().map(Path::to_path_buf),
            kind: crate::tools::lsp::LspRequestKind::InlayHints,
            answer: Answer::InlayHints(vec![hint]),
        };
        let tab = self.editor.active_tab().expect("a tab").id();
        self.intelligence_take_inlays(&done, tab, version);
    }

    fn intelligence_apply_lenses(&mut self, snap: &Snap) {
        // A lens takes a row of its own above its line.
        if !self.intelligence_state.extras.lenses_dirty || self.documents_text_stays() {
            return;
        }
        self.intelligence_state.extras.lenses_dirty = false;
        for group in [0, 1] {
            self.outline_say_at_end(group);
        }
        let answer = self.tools_state.extras.lenses.as_ref();
        let answer = answer.filter(|answer| answer.path.as_deref() == Some(snap.path.as_path()));
        let encoding = self.tools.lsp.position_encoding_of(&snap.path);
        let conflicts: Vec<_> = self.conflicts.offers().collect();
        let items: Vec<(u32, u32, String)> = answer
            .into_iter()
            .flat_map(|answer| &answer.items)
            .filter(|l| !l.title.is_empty())
            .map(|l| (l.line, l.character, l.title.clone()))
            .collect();
        self.with_mounted_editor(|ed| {
            let lenses: Vec<horizon::ui::editor::CodeLensItem> = {
                let doc = ed.document();
                let of_server = items
                    .iter()
                    .map(|(line, character, title)| {
                        let at = lsp_position_to_text_position(
                            doc,
                            LspPosition::new(*line, *character),
                            encoding,
                        );
                        horizon::ui::editor::CodeLensItem {
                            line: at.line,
                            title: title.clone(),
                            above: true,
                            command: "lsp.find_references".to_owned(),
                        }
                    });
                conflicts.into_iter().chain(of_server).collect()
            };
            ed.set_lenses(lenses);
        });
    }

    /// A press on a lens runs its command at the lens's line (references of the declaration).
    fn intelligence_take_lens_click(&mut self, snap: &Snap) {
        let Some(lens) = self
            .with_mounted_editor(|ed| ed.take_clicked_lens())
            .flatten()
        else {
            return;
        };
        let (column, path) = {
            let line = self
                .with_mounted_editor(|ed| ed.document().line_at(lens.line).to_owned())
                .unwrap_or_default();
            (line.len() - line.trim_start().len(), snap.path.clone())
        };
        self.queue.push(crate::bridge::AppAction::OpenFileAt {
            path,
            line: lens.line,
            column,
        });
        if !lens.command.is_empty() {
            self.queue
                .push(crate::bridge::AppAction::RunCommand(lens.command));
        }
    }

    fn intelligence_sync_semantic(&mut self, snap: &Snap, rested: bool) {
        let enabled = self.settings.borrow().semantic_highlighting;
        let refresh = std::mem::take(&mut self.intelligence_state.semantic_refresh);
        let ready = enabled
            && self
                .tools
                .lsp
                .server_offers(&snap.path, "semanticTokensProvider");
        // Those of the text before stay with their words until there are new ones.
        if !ready && self.intelligence_state.extras.semantic_on.take().is_some() {
            self.with_mounted_editor(|ed| ed.services_mut().set_semantic_tokens(Vec::new()));
        }

        self.intelligence_take_standard_semantic(snap, ready);
        self.intelligence_take_hidl_semantic(snap, ready);
        if !ready {
            self.intelligence_state.extras.semantic_for = None;
            self.intelligence_state.extras.hidl_semantic_pending = None;
            return;
        }

        let first = self.intelligence_state.extras.semantic_for.is_none();
        if !refresh
            && (self.intelligence_state.extras.semantic_for == Some(snap.version)
                || (!first && !rested))
        {
            return;
        }

        if !self.intelligence_server_ready(&snap.path) {
            return;
        }
        if self
            .tools
            .lsp
            .server_name_of_document(&snap.path)
            .as_deref()
            == Some(crate::tools::HIDL_SERVER_NAME)
        {
            // The generic decoder filters out HIDL-specific token kinds and modifiers.
            // Use the existing raw request route to preserve the full response.
            let params = serde_json::json!({
                "textDocument": { "uri": horizon_tooling::file_uri(&snap.path.to_string_lossy()) },
                "includeLegend": true,
            });
            let id = self
                .tools
                .extension_request(
                    &ExtensionRoute::Document(snap.path.clone()),
                    "textDocument/semanticTokens/full",
                    params,
                )
                .into_iter()
                .find_map(Result::ok);
            if let Some(id) = id {
                self.intelligence_state.extras.hidl_semantic_pending = Some((id, snap.version));
                self.intelligence_state.extras.semantic_for = Some(snap.version);
            }
        } else if self.intelligence_state.standard_semantic_pending.is_none()
            && self
                .tools
                .request_semantic_tokens(&snap.path, snap.lines)
                .is_some()
        {
            self.tools_state.extras.semantic = None;
            self.tools_state.extras.semantic_wants_full = false;
            self.intelligence_state.standard_semantic_pending =
                Some((snap.path.clone(), snap.tab, snap.version));
            self.intelligence_state.extras.semantic_for = Some(snap.version);
        }
    }

    fn intelligence_take_standard_semantic(&mut self, snap: &Snap, ready: bool) {
        let Some((path, tab, version)) = self.intelligence_state.standard_semantic_pending.as_ref()
        else {
            return;
        };
        let current = ready && *tab == snap.tab && *version == snap.version && *path == snap.path;
        let answer = self.tools_state.extras.semantic.take();
        // A failed request completes the current attempt just like an empty answer.
        let failed = std::mem::take(&mut self.tools_state.extras.semantic_wants_full);
        if answer.is_none() && !failed && self.tools.lsp.document_server_key(path).is_some() {
            return;
        }
        self.intelligence_state.standard_semantic_pending = None;
        if !current {
            return;
        }
        if let Some((path, spans)) = answer
            && path == snap.path
        {
            self.intelligence_apply_semantic(
                snap,
                spans.into_iter().map(|span| {
                    (
                        span.line,
                        span.start,
                        span.length,
                        standard_semantic_kind(span.kind, span.modifiers),
                    )
                }),
            );
        }
    }

    fn intelligence_take_hidl_semantic(&mut self, snap: &Snap, ready: bool) {
        let events = &mut self.tools_state.intelligence.extension_events;
        let pending = self.intelligence_state.extras.hidl_semantic_pending;
        let mut answer = None;
        events.retain_mut(|event| {
            if let ExtensionEvent::Custom {
                id,
                method,
                path,
                stale,
                value,
                ..
            } = event
                && method == "textDocument/semanticTokens/full"
            {
                if let Some((request, version)) = pending
                    && *id == request
                    && path.as_ref() == Some(&snap.path)
                {
                    self.intelligence_state.extras.hidl_semantic_pending = None;
                    if ready && !*stale && version == snap.version {
                        answer = value.as_mut().ok().map(std::mem::take);
                    }
                }
                false
            } else {
                true
            }
        });
        if let Some(answer) = answer
            && let Some(spans) = hidl_semantic_spans(&answer)
        {
            self.intelligence_apply_semantic(snap, spans);
        }
    }

    fn intelligence_apply_semantic(
        &mut self,
        snap: &Snap,
        spans: impl IntoIterator<Item = (u32, u32, u32, SemanticTokenKind)>,
    ) {
        let encoding = self.tools.lsp.position_encoding_of(&snap.path);
        let applied = self.with_mounted_editor(|ed| {
            let doc = ed.document();
            if doc.version() != snap.version {
                return false;
            }
            let tokens = spans
                .into_iter()
                .filter_map(|(line, start, length, kind)| {
                    if line as usize >= doc.line_count() {
                        return None;
                    }
                    let end = start.checked_add(length)?;
                    let start =
                        lsp_position_to_text_position(doc, LspPosition::new(line, start), encoding);
                    let end =
                        lsp_position_to_text_position(doc, LspPosition::new(line, end), encoding);
                    (start != end).then_some(SemanticToken {
                        range: TextRange::new(start, end),
                        kind,
                    })
                })
                .collect();
            ed.services_mut()
                .set_semantic_tokens_for_version(snap.version, tokens)
        });
        if applied == Some(true) {
            self.intelligence_state.extras.semantic_on = Some(snap.version);
        }
    }

    /// The values a server wants at the end of lines while the debugger is stopped.
    fn intelligence_apply_inline_values(&mut self, snap: &Snap) {
        let stopped = matches!(
            self.tools.debug.state(),
            Some(crate::tools::debug::DapState::Stopped)
        );
        let mut hints: Vec<horizon::ui::editor::InlineHint> = Vec::new();
        if stopped
            && let Some(answer) = self.tools_state.extras.inline_values.as_ref()
            && !answer.stale
            && answer.path.as_deref() == Some(snap.path.as_path())
        {
            let variables: Vec<(String, String)> = self
                .tools
                .debug
                .scopes()
                .iter()
                .flat_map(|scope| self.tools.debug.cached_variables(scope.reference))
                .map(|v| (v.name.clone(), v.value.clone()))
                .collect();
            let encoding = self.tools.lsp.position_encoding_of(&snap.path);
            let items = answer.items.clone();
            hints = self
                .with_mounted_editor(|ed| inline_hints_of(ed, &items, &variables, encoding))
                .unwrap_or_default();
        }
        let same = self
            .with_mounted_editor(|ed| {
                let now = ed.inline_hints();
                now.len() == hints.len()
                    && now
                        .iter()
                        .zip(&hints)
                        .all(|(a, b)| a.line == b.line && a.text == b.text.replace('\n', " "))
            })
            .unwrap_or(true);
        if !same {
            self.with_mounted_editor(|ed| ed.set_inline_hints(hints));
        }
    }
}

/// `name = value` pills for the lines a server gave inline values for.
fn inline_hints_of(
    ed: &CodeEditor,
    items: &[horizon_tooling::InlineValue],
    variables: &[(String, String)],
    encoding: PositionEncodingKind,
) -> Vec<horizon::ui::editor::InlineHint> {
    use horizon_tooling::InlineValue;
    let doc = ed.document();
    let mut out: Vec<horizon::ui::editor::InlineHint> = Vec::new();
    for item in items.iter().take(64) {
        let range = item.range();
        let start = lsp_position_to_text_position(doc, range.start, encoding);
        if start.line >= doc.line_count() {
            continue;
        }
        let text = match item {
            InlineValue::Text(v) => v.text.clone(),
            other => {
                let name = other.expression().map(str::to_owned).unwrap_or_else(|| {
                    let end = lsp_position_to_text_position(doc, range.end, encoding);
                    doc.line_at(start.line)
                        .get(start.column..end.column.max(start.column))
                        .unwrap_or("")
                        .to_owned()
                });
                match variables.iter().find(|(n, _)| *n == name) {
                    Some((n, value)) => format!("{n} = {value}"),
                    None => continue,
                }
            }
        };
        if text.is_empty() || out.iter().any(|h| h.line == start.line && h.text == text) {
            continue;
        }
        out.push(horizon::ui::editor::InlineHint {
            line: start.line,
            text,
        });
    }
    out
}

fn standard_semantic_kind(kind: SemanticKind, modifiers: SemanticModifiers) -> SemanticTokenKind {
    use SemanticKind as S;
    use SemanticTokenKind as K;
    match kind {
        S::Namespace => K::Namespace,
        S::Class
        | S::Record
        | S::Struct
        | S::Interface
        | S::Enum
        | S::Delegate
        | S::TypeParameter => K::Type,
        S::Method | S::ExtensionMethod => K::Function,
        S::Property | S::Field | S::EnumMember | S::NamedConstant => K::Property,
        S::Event => K::Event,
        S::Local if modifiers.contains(SemanticModifiers::READONLY) => K::ReadonlyVariable,
        S::Local | S::Label => K::Variable,
        S::Parameter => K::Parameter,
    }
}

fn hidl_semantic_spans(
    answer: &serde_json::Value,
) -> Option<impl Iterator<Item = (u32, u32, u32, SemanticTokenKind)> + '_> {
    let legend = answer.get("legend")?;
    let types = legend.get("tokenTypes")?.as_array()?;
    let modifiers = legend.get("tokenModifiers")?.as_array()?;
    let tokens = horizon_tooling::lsp_semantic::parse_tokens(answer)?;
    let (mut line, mut start) = (0u32, 0u32);
    Some((0..tokens.data.len() / 5).filter_map(move |i| {
        let token = &tokens.data[i * 5..][..5];
        line = line.saturating_add(token[0]);
        start = if token[0] == 0 {
            start.saturating_add(token[1])
        } else {
            token[1]
        };
        let kind = types.get(token[3] as usize)?.as_str()?;
        let has = |name: &str| {
            modifiers
                .iter()
                .take(32)
                .enumerate()
                .any(|(bit, modifier)| {
                    modifier.as_str() == Some(name) && token[4] & (1 << bit) != 0
                })
        };
        let kind = hidl_semantic_kind(kind, has)?;
        Some((line, start, token[2], kind))
    }))
}

fn hidl_semantic_kind(kind: &str, has: impl Fn(&str) -> bool) -> Option<SemanticTokenKind> {
    use SemanticTokenKind as K;
    Some(match kind {
        _ if has("worldScope") => K::WorldScope,
        "entity" => K::Entity,
        "component" => K::Component,
        "prefab" => K::Prefab,
        "event" => K::Event,
        "asset" => K::Asset,
        "unit" => K::Unit,
        "function" | "method" if has("effect") => K::EffectCall,
        "function" | "method" => K::Function,
        "type" | "class" | "struct" | "enum" | "interface" | "typeParameter" => K::Type,
        "property" | "field" if has("exported") => K::ExportedProperty,
        "property" | "field" | "enumMember" => K::Property,
        "parameter" => K::Parameter,
        "variable" if has("readonly") => K::ReadonlyVariable,
        "variable" => K::Variable,
        "namespace" => K::Namespace,
        "keyword" => K::Keyword,
        "string" => K::String,
        "number" => K::Number,
        "operator" => K::Operator,
        "comment" => K::Comment,
        "decorator" | "macro" => K::Macro,
        _ => return None,
    })
}

fn is_identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn says_nothing(card: &HoverInfo) -> bool {
    card.contents.is_empty() && card.problem.is_none()
}

/// What the pointer is over: the word, a marked character that is in none, or else the one character there.
fn hovered_range(ed: &CodeEditor, pos: TextPosition) -> Option<TextRange> {
    let word = ed.word_range_at(pos);
    let marked = ed.unusual_at(pos).filter(|marked| word.is_none_or(|word| marked.start < word.start || marked.end > word.end));
    let one = || {
        let character = ed.document().line_at(pos.line).get(pos.column..)?.chars().next()?;
        Some(TextRange::new(pos, TextPosition::new(pos.line, pos.column + character.len_utf8())))
    };
    marked.or(word).or_else(one)
}

/// What the hover says about characters that aren't what they seem, each of them once.
fn about_unusual(found: &[UnusualCharacter]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for one in found {
        let code = format!("U+{:04X}", u32::from(one.character));
        let part = match one.unusual {
            Unusual::Invisible => match name_of(one.character) {
                Some(name) => format!("Invisible character {code} ({name})"),
                None => format!("Invisible character {code}"),
            },
            Unusual::Bidirectional => format!(
                "Bidirectional control character {code}. It changes the display order of the surrounding text, so the code may do something other than it appears to."
            ),
            Unusual::Ambiguous(' ') => format!("Ambiguous character {code}, looks like a space"),
            Unusual::Ambiguous(like) => {
                format!("The {} is the ambiguous character {code}, which looks like {like}", one.character)
            }
        };
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    parts.join("\n\n")
}

/// The names of the ones that come in with copied text.
fn name_of(invisible: char) -> Option<&'static str> {
    Some(match invisible {
        '\u{0}' => "null",
        '\u{8}' => "backspace",
        '\u{1b}' => "escape",
        '\u{7f}' => "delete",
        '\u{ad}' => "soft hyphen",
        '\u{200b}' => "zero-width space",
        '\u{200c}' => "zero-width non-joiner",
        '\u{200d}' => "zero-width joiner",
        '\u{200e}' => "left-to-right mark",
        '\u{200f}' => "right-to-left mark",
        '\u{2028}' => "line separator",
        '\u{2029}' => "paragraph separator",
        '\u{2060}' => "word joiner",
        '\u{feff}' => "byte order mark",
        _ => return None,
    })
}

/// The 0-based UTF-8 byte start of the identifier before `column`.
fn word_start_of(line: &str, column: usize) -> usize {
    let mut clamped = column.min(line.len());
    while clamped > 0 && !line.is_char_boundary(clamped) {
        clamped -= 1;
    }
    line[..clamped]
        .char_indices()
        .rev()
        .find(|(_, c)| !is_identifier(*c))
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0)
}

/// The identifier the column is in or at the end of, empty when there is none.
fn word_around(line: &str, column: usize) -> String {
    let mut column = column.min(line.len());
    while column > 0 && !line.is_char_boundary(column) {
        column -= 1;
    }
    let before: Vec<char> = line[..column]
        .chars()
        .rev()
        .take_while(|c| is_identifier(*c))
        .collect();
    let after = line[column..].chars().take_while(|c| is_identifier(*c));
    before.into_iter().rev().chain(after).collect()
}

/// The one character that was typed to take the caret from `before` to `now`, `None` when the
/// caret got there any other way (a paste, a completion, a deletion, a click).
fn typed_char(line: &str, before: TextPosition, now: TextPosition) -> Option<char> {
    if before.line != now.line || now.column <= before.column {
        return None;
    }
    let ch = line.get(..now.column)?.chars().next_back()?;
    (now.column - before.column == ch.len_utf8()).then_some(ch)
}

/// The length of a line in the units the server counts columns in.
pub(super) fn lsp_len(line: &str, encoding: PositionEncodingKind) -> u32 {
    match encoding {
        PositionEncodingKind::Utf8 => line.len() as u32,
        PositionEncodingKind::Utf16 => line.encode_utf16().count() as u32,
        PositionEncodingKind::Utf32 => line.chars().count() as u32,
    }
}

/// Where to ask for a fix: at the caret, or for what is wrong next to it when nothing is under it. `length` is that of the
/// caret's line.
fn place_of_a_fix(problems: &[DiagnosticItem], caret: LspPosition, length: u32) -> LspRange {
    let at = caret.character;
    let on_line = problems.iter().filter(|one| one.line == caret.line as usize);
    let ends = on_line.map(|one| [one.column, one.column + one.length].map(|end| (end as u32).min(length)));
    let nearest = ends.min_by_key(|[start, end]| start.saturating_sub(at).max(at.saturating_sub(*end)));
    let [start, end] = nearest.filter(|[start, end]| at < *start || at > *end).unwrap_or([at; 2]);
    LspRange::new(LspPosition::new(caret.line, start), LspPosition::new(caret.line, end))
}

/// What a hover says as the popup shows it: tabs as spaces, nothing a font cannot draw, the code
/// fences of the markdown gone, a run of blank lines one blank line (C# `Printable`).
fn printable(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut blank = true;
    for raw in text.lines() {
        let cleaned: String = raw
            .trim_end()
            .replace('\t', "    ")
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if cleaned.trim().is_empty() {
            if !blank {
                lines.push(String::new());
            }
            blank = true;
        } else {
            lines.push(cleaned);
            blank = false;
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod hover_walk_tests {
    use horizon::GameEngine;
    use horizon_core::{Rect, Vec2};
    use horizon_input::{InputEvent, MouseButton, Phase, Pointer};

    use crate::HexApp;
    use crate::app::args::LaunchOptions;

    struct Window(GameEngine);

    impl Window {
        fn app(&mut self) -> &mut HexApp {
            self.0.top_scene_mut::<HexApp>().expect("the app")
        }

        fn frame(&mut self) {
            self.0.tick(0.016);
        }

        fn move_to(&mut self, point: Vec2) {
            self.0.push_input(InputEvent::Pointer(Pointer::mouse(
                Phase::Move,
                point,
                MouseButton::Left,
            )));
            self.frame();
            self.frame();
        }

        /// Waits over a word until its card is there.
        fn rest_at(&mut self, word: Vec2) {
            self.move_to(word);
            std::thread::sleep(std::time::Duration::from_millis(600));
            self.frame();
            // There is no server here to say what the word is.
            self.app()
                .intelligence_state
                .dwell
                .target
                .as_mut()
                .expect("the dwell")
                .declaration = "fn value()".to_owned();
            for _ in 0..4 {
                self.move_to(word + Vec2::new(4.0, 0.0));
            }
        }

        fn card(&mut self) -> Option<Rect> {
            self.app()
                .with_mounted_editor(|ed| ed.services().hover_card())
                .flatten()
        }

        /// What can come between a card and the press on its button, for a test that fails.
        fn told(&mut self, step: &str, range: horizon::ui::editor_services::TextRange) -> String {
            let app = self.app();
            let (bar, looking) = (app.guidance_bar_height(), app.guidance_is_looking());
            let dwell = app.intelligence_state.dwell.target.as_ref().map(|target| (target.range, target.version, target.shown));
            let editor = app.with_mounted_editor(|ed| {
                let hover = ed.services().hover().map(|hover| (hover.contents.clone(), hover.action.clone()));
                let places = (ed.word_bounds(range), ed.services().hover_card(), ed.services().hover_button());
                let (version, text) = (ed.document().version(), ed.document().text());
                format!("word, card and button {places:?}, hover {hover:?}, version {version}, text {text:?}")
            });
            format!("{step}: line above the text {bar}, still looking {looking}, dwell {dwell:?}, {}", editor.unwrap_or_default())
        }
    }

    /// A name with a Cyrillic letter in it reads like the other one, and no server says why it doesn't know it.
    #[test]
    fn the_card_names_a_letter_that_looks_like_another_and_its_button_replaces_it() {
        let folder = std::env::temp_dir().join(format!("hex-hover-letter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let file = folder.join("front.rs");
        std::fs::write(&file, "// one\n".repeat(12) + "let wаrd = 1;\nlet b\u{200b} = 2;\n").expect("the file");
        let mut app = HexApp::new(LaunchOptions::default());
        app.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(app);
        window.frame();
        window.app().open_file_at(file.clone(), None, None);
        // What is missing for Rust is looked for beside all this. The line that says it moves the text down, and on a busy
        // computer it came between the card and the press on its button. So it is there from the start.
        window.app().guidance_found(&file, false);
        window.frame();
        window.frame();

        // The word with the letter, then the place of the character that has no width.
        for (line, columns, says, label, after) in [
            (12, (4, 9), "ambiguous character U+0430, which looks like a", "Replace with a", "let ward = 1;"),
            (13, (5, 8), "Invisible character U+200B (zero-width space)", "Remove Character", "let b = 2;"),
        ] {
            let at = |column| horizon_text::TextPosition::new(line, column);
            let range = horizon::ui::editor_services::TextRange::new(at(columns.0), at(columns.1));
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            // The row above the text comes a moment after the file, and the word goes down with the text. The pointer goes
            // along, or it would rest over the word that was above.
            let mut pointer = Vec2::ZERO;
            let hover = loop {
                let word = window.app().with_mounted_editor(|ed| ed.word_bounds(range)).flatten().expect("on screen").center();
                if word != pointer {
                    pointer = word;
                    window.move_to(word);
                }
                window.frame();
                let hover = window.app().with_mounted_editor(|ed| ed.services().hover().cloned()).flatten();
                if let Some(hover) = hover.filter(|_| window.card().is_some()) {
                    break hover;
                }
                assert!(std::time::Instant::now() < end, "no card in line {line}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            assert!(hover.contents.contains(says), "{}", hover.contents);
            assert_eq!(hover.action, label);

            // It is where it was painted last. The one before was in the line above.
            let mut before = None;
            let button = loop {
                window.frame();
                let now = window.app().with_mounted_editor(|ed| ed.services().hover_button()).flatten();
                if let Some(button) = now.filter(|_| now == before) {
                    break button.center();
                }
                before = now;
                assert!(std::time::Instant::now() < end, "no button in line {line}");
            };
            // Where the press misses the button, this says what moved it.
            let mut steps = vec![window.told("found", range)];
            window.move_to(button);
            steps.push(window.told("pointer there", range));
            for phase in [Phase::Down, Phase::Up] {
                window.0.push_input(InputEvent::Pointer(Pointer::mouse(phase, button, MouseButton::Left)));
                window.frame();
                steps.push(window.told(&format!("{phase:?}"), range));
            }
            window.frame();
            let text = window.app().with_mounted_editor(|ed| ed.document().line_at(line).to_owned());
            assert_eq!(text.as_deref(), Some(after), "pressed at {button:?}\n{}", steps.join("\n"));
            assert!(window.card().is_none());
        }
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The search for the tools of a language can end while somebody reads a card or is on the way to its button.
    #[test]
    fn the_line_above_the_text_comes_when_the_card_is_gone() {
        let folder = std::env::temp_dir().join(format!("hex-hover-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let file = folder.join("front.rs");
        std::fs::write(&file, "// one\n".repeat(12) + "let word = 1;\n").expect("the file");
        let mut app = HexApp::new(LaunchOptions::default());
        app.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(app);
        window.frame();
        window.app().open_file_at(file.clone(), None, None);
        window.app().guidance_found(&file, true);
        for _ in 0..4 {
            window.frame();
        }
        assert_eq!(window.app().guidance_bar_height(), 0.0);

        let at = |column| horizon_text::TextPosition::new(12, column);
        let range = horizon::ui::editor_services::TextRange::new(at(4), at(8));
        let word = |window: &mut Window| window.app().with_mounted_editor(|ed| ed.word_bounds(range)).flatten().expect("on screen");
        let before = word(&mut window);
        window.rest_at(before.center());
        let card = window.card().expect("the card");
        window.app().guidance_found(&file, false);
        for _ in 0..4 {
            window.frame();
        }
        assert_eq!((window.card(), word(&mut window)), (Some(card), before), "nothing moves below the pointer");
        assert_eq!(window.app().guidance_bar_height(), 0.0);

        // Far away from the word and its card.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while window.app().guidance_bar_height() == 0.0 {
            window.move_to(before.center() + Vec2::new(500.0, 250.0));
            window.frame();
            assert!(std::time::Instant::now() < end, "the line never comes, the card is at {:?}", window.card());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(window.card().is_none() && word(&mut window).y > before.y);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_card_stays_while_the_pointer_crosses_a_room_to_reach_it() {
        let folder = std::env::temp_dir().join(format!("hex-hover-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let front = folder.join("front.txt");
        let other = folder.join("other.txt");
        std::fs::write(&front, "a_rather_long_word here\n".repeat(30)).expect("front written");
        std::fs::write(&other, "alpha\nbeta\ngamma\ndelta\nepsilon\n").expect("other written");

        let mut app = HexApp::new(LaunchOptions::default());
        app.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(app);
        window.frame();
        window.app().open_file_at(front, None, None);
        window.frame();
        window.frame();
        let app = window.app();
        app.rooms_await_peek();
        let at = crate::app::rooms::Reference { path: other.clone(), line: 0, columns: 0..5 };
        assert!(app.rooms_take_definition(at, horizon_tooling::PositionEncodingKind::Utf8));
        window.frame();
        window.frame();

        // The word of the first line, which has no room for a card above it.
        let word = window
            .app()
            .with_mounted_editor(|ed| {
                let range = ed.word_range_at(horizon_text::TextPosition::new(0, 3))?;
                (0..2000)
                    .step_by(2)
                    .flat_map(|y| {
                        (0..1600)
                            .step_by(8)
                            .map(move |x| Vec2::new(x as f32, y as f32))
                    })
                    .find(|&point| {
                        ed.text_position_over(point)
                            .and_then(|pos| ed.word_range_at(pos))
                            == Some(range)
                    })
            })
            .flatten()
            .expect("the word on screen")
            + Vec2::new(16.0, 4.0);
        window.rest_at(word);
        let card = window.card().expect("the card");
        assert!(
            card.y > word.y + 40.0,
            "the room is between {word:?} and {card:?}"
        );

        // Straight to where its button is, at its foot.
        let goal = Vec2::new(card.x + 30.0, card.y + card.height - 18.0);
        for step in 1..=20 {
            let at = word.lerp(goal, step as f32 / 20.0);
            window.move_to(at);
            assert!(
                window.card().is_some(),
                "gone at {at:?}, on the way to {card:?}"
            );
        }

        // Away from both, it goes.
        window.move_to(Vec2::new(card.x + card.width + 200.0, word.y));
        assert!(window.card().is_none());

        // The palette covers the text, and the card would shine through beside it.
        window.rest_at(word);
        assert!(window.card().is_some());
        window
            .app()
            .dispatch(crate::bridge::AppAction::ToggleCommandPalette);
        window.frame();
        window.frame();
        assert!(window.card().is_none());
        let _ = std::fs::remove_dir_all(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::tools::lsp::LspRequestKind;

    /// Two projects have a server each, and both count their requests from one. What is asked in one project isn't answered by the
    /// server of the other.
    #[test]
    fn two_servers_may_answer_with_the_same_number() {
        let (mut window, folder) = with_a_file("two-projects");
        let files = ["first", "second"].map(|name| {
            let file = folder.join(name).join("a.txt");
            std::fs::create_dir_all(folder.join(name)).expect("a folder");
            std::fs::write(&file, "word\n").expect("a file");
            file
        });
        let hex = app(&mut window);
        let servers = files.each_ref().map(|file| {
            hex.open_file_at(file.clone(), None, None);
            hex.tools.lsp.open_over_pipes(file, vec!["word".to_owned(), String::new()])
        });
        assert_eq!(servers.each_ref().map(|server| server.text()), ["word\n", "word\n"]);
        // What a word is in the first project and the format of the second one are both asked for before either is answered.
        // The second one answers first, so its answer would be taken for the hover if only the number counted.
        let held = servers[0].hold_back();
        hex.open_file_at(files[0].clone(), Some(0), Some(1));
        hex.intelligence_request_hover();
        assert!(hex.intelligence_state.hover_pending.is_some(), "it is asked for");
        hex.open_file_at(files[1].clone(), Some(0), Some(1));
        hex.tools_format_active();
        hex.mount_active_editor();
        let text = |hex: &mut crate::HexApp| hex.with_mounted_editor(|code| code.document().text()).expect("the second file");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while text(app(&mut window)) == "word\n" {
            assert_eq!(app(&mut window).tools_state.last_hover, None, "the answer went to somebody else");
            assert!(std::time::Instant::now() < until, "the text is never formatted");
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(held);
        while app(&mut window).tools_state.last_hover.is_none() {
            assert!(std::time::Instant::now() < until, "the hover never comes");
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let hex = app(&mut window);
        let (hover, formatted) = (hex.tools_state.last_hover.clone().expect("the hover"), text(hex));
        let number = |of: &str| of.split(' ').next().expect("a number").to_owned();
        assert_eq!(number(&hover), number(&formatted), "the servers gave them different numbers, so this proves nothing");
        assert_eq!(hover, format!("{} first", number(&hover)));
        assert_eq!(formatted, format!("{} second word\n", number(&hover)));
        drop((window, servers));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_fix_is_asked_for_where_something_is_wrong() {
        let wrong = |line, column, length| DiagnosticItem {
            path: PathBuf::new(),
            line,
            column,
            length,
            message: String::new(),
            severity: crate::bridge::Severity::Error,
            source: String::new(),
        };
        let problems = [wrong(3, 2, 4), wrong(3, 10, 5), wrong(4, 0, 200)];
        let place = |line, character| {
            let range = place_of_a_fix(&problems, LspPosition::new(line, character), 30);
            assert_eq!([range.start.line, range.end.line], [line; 2]);
            (range.start.character, range.end.character)
        };
        // In it and at both of its ends it is the caret, which is what a server expects.
        assert_eq!([2, 4, 6, 10, 15].map(|at| place(3, at)), [(2, 2), (4, 4), (6, 6), (10, 10), (15, 15)]);
        // Beside it, it is the nearest.
        assert_eq!([0, 7, 9, 29].map(|at| place(3, at)), [(2, 6), (2, 6), (10, 15), (10, 15)]);
        // Nothing reaches beyond the end of the line, and where nothing is wrong it is the caret.
        assert_eq!([place(4, 30), place(5, 7)], [(30, 30), (7, 7)]);
    }

    /// Asked about a whole line, rust-analyzer says what could be done with all of it, and nothing of a missing import.
    #[test]
    fn a_fix_is_asked_for_at_the_caret_or_for_what_is_selected() {
        let (mut window, folder) = with_a_file("fix-place");
        let file = folder.join("project/main.rs");
        std::fs::write(&file, "one two three\nfour\n").expect("a file");
        let hex = app(&mut window);
        let _server = hex.tools.lsp.open_over_pipes(&file, vec!["one two three".into(), "four".into(), String::new()]);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        for (choice, place) in [([(0, 5), (0, 5)], "0:5-0:5"), ([(0, 4), (0, 7)], "0:4-0:7"), ([(1, 2), (0, 8)], "0:8-1:2")] {
            let hex = app(&mut window);
            hex.with_mounted_editor(|code| {
                code.document_mut().set_text("one two three\nfour\n".to_owned());
                let [anchor, caret] = choice.map(|(line, column)| TextPosition::new(line, column));
                code.document_mut().move_to(anchor, false);
                code.document_mut().move_to(caret, true);
            });
            hex.intelligence_request_code_actions();
            while app(&mut window).intelligence_state.offered.is_none() {
                assert!(std::time::Instant::now() < until, "nothing is offered for {place}");
                window.frame();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let offered = app(&mut window).intelligence_state.offered.take().expect("the fixes");
            assert_eq!(offered.actions[0].title, format!("Prepare {place}"));
        }
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Rename asks where the name stands, which is an answer with places.
    #[test]
    fn the_places_of_a_name_are_taken_from_the_server() {
        let (mut window, folder) = with_a_file("rename-places");
        let hex = app(&mut window);
        let id = RequestId::next();
        hex.intelligence_state.rename_places = Some(id);
        let done = LspCompleted {
            id,
            server_key: String::new(),
            path: hex.editor.active_path().map(Path::to_path_buf),
            kind: LspRequestKind::References,
            answer: Answer::Places(vec![]),
        };
        assert!(hex.intelligence_handle_other_response(&done));
        assert_eq!(hex.intelligence_state.rename_places, None);
        assert!(!hex.intelligence_handle_other_response(&done), "it was asked for once");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn signature_help_comes_right_after_another_answer() {
        let (mut window, folder) = with_a_file("signature-second");
        let hex = app(&mut window);
        let path = hex.editor.active_path().map(Path::to_path_buf);
        let done = |id, kind, answer| LspCompleted { id, server_key: String::new(), path: path.clone(), kind, answer };
        // The comma asks how to format the line too. Whether that answer still fits is read from the tabs.
        let mark = hex.tools_request_origin(None).expect("a caret");
        let format = RequestId::next();
        hex.tools_keep_mark(Some(format), mark);
        hex.mount_active_editor();
        let tab = hex.editor.active_tab().expect("a tab").id();
        let line = hex.with_mounted_editor(|code| code.caret_position().line).expect("the editor");
        let id = RequestId::next();
        hex.intelligence_state.signature_pending = Some(SignatureRequest { id, tab, line, at: 0 });
        let text = serde_json::json!({ "signatures": [{ "label": "two(a: int, b: int)", "parameters": [{ "label": "a: int" }, { "label": "b: int" }] }], "activeParameter": 1 });
        let help = horizon_tooling::lsp_features::parse_signature_help(&text, 0);
        hex.tools_handle_lsp_response(done(format, LspRequestKind::FormatOnType, Answer::Edits(Some(Vec::new()))));
        hex.tools_handle_lsp_response(done(id, LspRequestKind::SignatureHelp, Answer::Signature(help)));
        let shown = hex.with_mounted_editor(|code| code.services().signature_help().map(|help| help.parameters.clone()));
        assert_eq!(shown.flatten(), Some(vec!["b: int".to_owned()]));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Nobody answers in this test, as when the server has its hands full.
    #[test]
    fn signature_help_goes_with_the_end_of_the_call_without_the_server() {
        let (mut window, folder) = with_a_file("signature-end");
        let hex = app(&mut window);
        let tab = hex.editor.active_tab().expect("the tab").id();
        let line = hex
            .with_mounted_editor(|code| {
                let line = code.caret_position().line;
                code.document_mut().move_to(TextPosition::new(line, 0), false);
                code.insert_text("spawn(at(1), \"(\", 2");
                code.services_mut().set_signature_help(Some(EditorSignature {
                    label: "spawn(what, name, count)".to_owned(),
                    ..Default::default()
                }));
                line
            })
            .expect("the editor");
        let at = ShownSignature { tab, line, opened_here: true };
        hex.intelligence_state.signature_shown = Some(at);
        let shown = |window: &mut crate::app::typing_tests::Window| {
            let hex = app(window);
            hex.with_mounted_editor(|code| code.services().signature_help().is_some()).expect("the editor")
        };
        window.types("3");
        assert!(shown(&mut window), "the call goes on");
        window.types(");");
        assert!(!shown(&mut window), "the call is over");
        assert!(app(&mut window).intelligence_state.signature_shown.is_none());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn brackets_in_a_string_do_not_count() {
        assert_eq!(open_brackets("a(b(c), "), 1);
        assert_eq!(open_brackets("a(b(c))"), 0);
        assert_eq!(open_brackets(r#"say("(\"(", "#), 1);
        assert_eq!(open_brackets(") a("), 1);
    }
}
