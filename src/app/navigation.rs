//! Going somewhere: the list for everything (`list`), the files and names of the project that it and others look through, and the search
//! and Replace in all files.
//!
//! * The files and the names are read on threads of their own and thrown away as soon as something else is wanted. There are limits for
//!   a folder as large as a drive, else all of them are read.
//! * The files of this session come before others that fit as well, the last ones first, then those of the sessions before.
//! * The search in all files sees the open documents as they are, saved or not.
//! * Replace in Files runs only after somebody has pressed its button for that. A file that is open is changed in its document, in one
//!   step that can be undone, not saved and with its line endings. Every other one is written by `crate::search::replace_in_file`, on a
//!   thread of its own and only after the Time Machine has kept what was in it. A file that was edited, closed, saved or changed on the
//!   disk since the search is left alone, and so is one that no version could be kept of. The result says so.

mod by_name;
mod list;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::SystemTime;

use horizon::prelude::*;
use horizon_text::TextPosition;
use web_time::Instant;

pub(super) use self::list::{NavPicker, PICKER_Z, RECENT_TAB, RECENT_TAB_BACK, list_place};
use super::dawn_extras::keep_version;
use crate::bridge::{AppAction, SidebarView};
use crate::dock::SIDEBAR_ID;
use crate::editor::{Editor, TabId};
use crate::search::{
    Excludes, FileArena, OpenText, QuickOpenFile, QuickOpenSymbol, ReplacingAll, SearchPanel, SymbolEntry, SymbolsLeftOut, compare_go_to_all,
    extract_document_symbols, filter_indexed_files, fuzzy_score, go_to_all, index_files, index_symbols_in_parts, normalize_path_key,
    recency_weights, relative_to, walk_quick_open_files,
};
use crate::words::counted;

/// Most files kept in the Go to File index (`HexSearch.OpenableFilesUnder` has no limit; this only
/// protects memory on a drive-sized workspace).
const MAX_INDEXED_FILES: usize = 100_000;

/// The file index is looked at again when the picker opens after this long.
const INDEX_MAX_AGE_SECS: u64 = 30;

/// The names in the files are read again for the list of everything after this long.
const NAMES_MAX_AGE_SECS: u64 = 120;

/// Files remembered for recency ranking.
const MRU_MOST: usize = 32;

/// Ticks a "select the match" request waits for its file to become the active one.
const PENDING_SELECT_TICKS: u32 = 300;

/// How long the repository of a file without a workspace is taken as found, in seconds.
const REPOSITORY_RECHECK_SECS: u64 = 2;

#[derive(Default)]
struct FileIndex {
    roots: Vec<PathBuf>,
    files: Option<Arc<FileArena>>,
    building: Option<Receiver<(u64, FileArena)>>,
    cancel: Option<Arc<AtomicBool>>,
    generation: u64,
    /// Changes whenever `files` is replaced.
    epoch: u64,
    dirty: bool,
    built_at: Option<Instant>,
    /// `(files.exclude, search.exclude, search.use_ignore_files)` the index was walked with.
    rules: ExcludeRules,
}

type ExcludeRules = (Vec<String>, Vec<String>, bool);

/// What comes from the thread that reads the declarations.
enum NamesRead {
    Part(Vec<SymbolEntry>),
    /// There are no more, and this isn't among them.
    All(SymbolsLeftOut),
}

/// Has only ever parts of the same folders. A build that is given up takes its receiver with it.
#[derive(Default)]
struct SymbolIndex {
    /// All of them, in the parts they came in. Empty until they were read once.
    symbols: Vec<Arc<Vec<SymbolEntry>>>,
    /// Those that were read so far, while more come.
    coming: Vec<Arc<Vec<SymbolEntry>>>,
    building: Option<Receiver<NamesRead>>,
    cancel: Option<Arc<AtomicBool>>,
    /// The `FileIndex::epoch` the symbols were read from.
    files_epoch: Option<u64>,
    /// When all of them were read the last time.
    read_at: Option<Instant>,
    /// What wasn't read that time.
    left_out: SymbolsLeftOut,
    /// Somebody wants those of the large files too.
    reads_large: bool,
    /// Somebody asked for them, and wants them as new as the files are.
    wanted: bool,
}

/// What came of the names since the last look.
#[derive(Clone, Copy, PartialEq, Eq)]
enum News {
    Nothing,
    Part,
    All,
}

impl SymbolIndex {
    /// What can be searched now: the last complete ones, before that those that came so far.
    fn known(&self) -> &[Arc<Vec<SymbolEntry>>] {
        if self.symbols.is_empty() {
            &self.coming
        } else {
            &self.symbols
        }
    }

    /// Whether they are being read for the first time, so that better ones than the known may come.
    fn first_ones_come(&self) -> bool {
        self.symbols.is_empty() && self.building.is_some()
    }

    /// Takes what has been read since.
    fn poll(&mut self) -> News {
        let Some(rx) = self.building.take() else {
            return News::Nothing;
        };
        let mut new = News::Nothing;
        loop {
            match rx.try_recv() {
                Ok(NamesRead::Part(part)) => {
                    self.coming.push(Arc::new(part));
                    if self.symbols.is_empty() {
                        new = News::Part;
                    }
                }
                Ok(NamesRead::All(left_out)) => {
                    self.left_out = left_out;
                    self.symbols = std::mem::take(&mut self.coming);
                    self.read_at = Some(Instant::now());
                    return News::All;
                }
                Err(TryRecvError::Empty) => {
                    self.building = Some(rx);
                    return new;
                }
                Err(TryRecvError::Disconnected) => return new,
            }
        }
    }
}

/// What the open documents said the last time the search ran, so a replacement can tell that the
/// match positions it holds are out of date.
#[derive(Default)]
struct OpenBuffers {
    /// Path key -> file and its text, the `open_buffers` argument of `Search::advance`.
    texts: HashMap<String, OpenText>,
    /// Path key -> document version of `texts`.
    versions: HashMap<String, u64>,
}

impl OpenBuffers {
    fn refresh(&mut self, ed: &Editor) {
        let mut seen: HashSet<String> = HashSet::new();
        for tab in ed.tabs() {
            if tab.is_diff() {
                continue;
            }
            let Some(path) = tab.path() else {
                continue;
            };
            let key = normalize_path_key(path);
            let version = tab.document().version();
            if self.versions.get(&key) != Some(&version) {
                let text = OpenText { path: path.to_path_buf(), text: tab.document().text() };
                self.texts.insert(key.clone(), text);
                self.versions.insert(key.clone(), version);
            }
            seen.insert(key);
        }
        self.texts.retain(|key, _| seen.contains(key));
        self.versions.retain(|key, _| seen.contains(key));
    }
}

/// The declarations of one open document.
struct Outline {
    active: bool,
    /// Whether the document is a file (an untitled one cannot be opened by a path).
    on_disk: bool,
    symbols: Arc<Vec<SymbolEntry>>,
}

/// A search result to select once its file is the active document.
struct PendingSelect {
    path: PathBuf,
    start: TextPosition,
    end: TextPosition,
    armed: bool,
    ticks: u32,
}

/// What an open document looks like at the moment Replace in Files is confirmed.
struct OpenTabInfo {
    text: String,
    version: u64,
    dirty: bool,
    /// Why this document must not be changed whatever the search said.
    blocked: Option<String>,
}

/// A Replace All whose closed files are being written.
struct ReplaceRun {
    comes: Receiver<ReplacingAll>,
    /// How many open documents it has changed.
    changed_open: usize,
}

/// Per-instance navigation state of `HexApp`. `Default` allocates nothing and starts nothing.
/// Add `navigation_state: navigation::NavigationState` to `HexApp` and initialise it with
/// `NavigationState::default()`.
#[derive(Default)]
pub(super) struct NavigationState {
    picker: Option<list::PickerState>,
    walk: Option<list::TabWalk>,
    /// The key a walk through the tabs was asked for with, while its modifiers are down.
    walk_key: Option<horizon_input::Key>,
    /// The letter whose rows are listed.
    answered: u64,
    files: FileIndex,
    symbols: SymbolIndex,
    /// The definition that is looked for without a language server.
    by_name: Option<by_name::Wanted>,
    /// Outline of every open document, read again only when its version changes.
    outlines: HashMap<TabId, (u64, Arc<Vec<SymbolEntry>>)>,
    /// Files visited this session, most recent first.
    mru: Vec<PathBuf>,
    last_active: Option<PathBuf>,
    buffers: OpenBuffers,
    /// The scan the listed results belong to, and the document versions it saw.
    scan_stamp: Option<SystemTime>,
    scan_versions: HashMap<String, u64>,
    replacing: Option<ReplaceRun>,
    pending_select: Option<PendingSelect>,
    /// The repository a file without a workspace is in, and when that was found out.
    repository_of: RefCell<Option<(PathBuf, Instant, Option<PathBuf>)>>,
    /// A jump whose landing spot has not been lit yet.
    landing: Option<PendingLanding>,
    /// A keyboard shortcut worth telling, and the frames left before it is told.
    tip: Option<(u8, String)>,
}

/// The active document and where its caret is.
type Place = (TabId, u64, TextPosition);

/// What has to have happened before a jump has landed.
enum Landing {
    /// This file is on screen.
    File(PathBuf),
    /// The caret was moved at once.
    Now,
    /// The file or the caret is not where it was.
    Moved(Option<Place>),
    /// The text is not what it was (undo, redo).
    Edited(Option<Place>),
}

struct PendingLanding {
    landing: Landing,
    ticks: u8,
}

/// Frames a jump may take to arrive before the glow is given up.
const LANDING_TICKS: u8 = 90;
/// The bytes of the word at `column` of `line`; the line's text when there is no word there.
fn word_around(line: &str, column: usize) -> (usize, usize) {
    let mut at = column.min(line.len());
    while at > 0 && !line.is_char_boundary(at) {
        at -= 1;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = line[..at]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_word(c))
        .last()
        .map_or(at, |(index, _)| index);
    let end = line[at..]
        .char_indices()
        .find(|&(_, c)| !is_word(c))
        .map_or(line.len(), |(index, _)| at + index);
    if start < end {
        (start, end)
    } else {
        let indent = line.len() - line.trim_start().len();
        (indent, line.trim_end().len().max(indent))
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers that do not need `HexApp`
// ---------------------------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
fn run_in_background(job: impl FnOnce() + Send + 'static) {
    // A thread that cannot be started leaves the list as it was, the next key asks again.
    let _ = std::thread::Builder::new()
        .name("hex-navigation".to_owned())
        .spawn(job);
}

#[cfg(target_arch = "wasm32")]
fn run_in_background(job: impl FnOnce() + Send + 'static) {
    job();
}

/// Takes the finished result of a background build out of `slot`; a build that is still running
/// stays in it, one that ended without a result (its thread could not start) is forgotten.
fn poll_build<T>(slot: &mut Option<Receiver<(u64, T)>>, generation: u64) -> Option<T> {
    let rx = slot.take()?;
    loop {
        match rx.try_recv() {
            Ok((made, built)) if made == generation => return Some(built),
            Ok(_) => {}
            Err(TryRecvError::Empty) => {
                *slot = Some(rx);
                return None;
            }
            Err(TryRecvError::Disconnected) => return None,
        }
    }
}

/// A place said the way a person would, a folder by its name (`WhereLabel`).
fn where_label(roots: &[PathBuf]) -> String {
    match roots {
        [] => "the workspace".to_owned(),
        [one] => one
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| one.display().to_string()),
        many => format!("the workspace ({})", counted(many.len(), "folder")),
    }
}

fn folder_of(relative: &str) -> &str {
    relative.rsplit_once('/').map(|(f, _)| f).unwrap_or("")
}

pub(super) fn is_under(path: &Path, roots: &[PathBuf]) -> bool {
    let key = normalize_path_key(path);
    roots.iter().any(|root| {
        let mut base = normalize_path_key(root);
        if !base.ends_with('/') {
            base.push('/');
        }
        key.starts_with(&base)
    })
}

/// Whether the letters of `query` are in `candidate` in their order.
#[inline]
fn is_ascii_fuzzy_match(candidate: &str, query: &str) -> bool {
    if !candidate.is_ascii() || !query.is_ascii() {
        return fuzzy_score(candidate, query).is_some();
    }
    let cand = candidate.as_bytes();
    let mut ci = 0usize;
    for &raw_q in query.as_bytes() {
        if raw_q.is_ascii_whitespace() {
            continue;
        }
        let qc = raw_q.to_ascii_lowercase();
        let mut found = false;
        while ci < cand.len() {
            let b = cand[ci].to_ascii_lowercase();
            ci += 1;
            if b == qc {
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
    }
    true
}

/// Walks up from the active file for a repository (`RepositoryRoot`), failing that its folder.
fn repository_root_of(file: &Path) -> Option<PathBuf> {
    let from = file.parent()?;
    let mut at = Some(from);
    while let Some(dir) = at {
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        at = dir.parent();
    }
    Some(from.to_path_buf())
}

// ---------------------------------------------------------------------------------------------
// HexApp integration
// ---------------------------------------------------------------------------------------------

impl super::HexApp {
    // ----- entry points ----------------------------------------------------------------------

    /// Handles the navigation `AppAction`s. Returns `true` when `action` was one of them.
    pub(super) fn nav_dispatch(&mut self, action: &AppAction) -> bool {
        if self.dawn_observe_action(action) {
            return true;
        }
        self.nav_arm_landing(action);
        match action {
            AppAction::RunCommand(command) if command.starts_with("spotlight.open:") => {
                let query = &command["spotlight.open:".len()..];
                let picker = match query.chars().next() {
                    Some('>') => NavPicker::Commands,
                    Some(':') => NavPicker::GoToLine,
                    Some('@') => NavPicker::DocumentSymbols,
                    Some('#') => NavPicker::GoToAll,
                    _ => NavPicker::Files,
                };
                self.nav_open_with(picker, query);
            }
            AppAction::RunCommand(command) if command.starts_with("editor.text_size:") => {
                return self.preferences_run_text_size(command);
            }
            AppAction::RunCommand(command) if command == RECENT_TAB => self.nav_walk_tabs(true),
            AppAction::RunCommand(command) if command == RECENT_TAB_BACK => {
                self.nav_walk_tabs(false);
            }
            AppAction::RunCommand(command) if command == "search.next_result" => self.nav_step_result(true),
            AppAction::RunCommand(command) if command == "search.previous_result" => self.nav_step_result(false),
            AppAction::ToggleCommandPalette => self.nav_toggle_commands(),
            AppAction::OpenQuickOpen => self.nav_open_picker(NavPicker::Files),
            AppAction::GoToAll => self.nav_open_picker(NavPicker::GoToAll),
            AppAction::OpenGoToLine => self.nav_open_picker(NavPicker::GoToLine),
            AppAction::OpenGoToSymbol => self.nav_open_picker(NavPicker::DocumentSymbols),
            AppAction::OpenFindInFiles => self.nav_show_search(false),
            AppAction::ReplaceInFiles => self.nav_show_search(true),
            _ => return false,
        }
        true
    }

    /// The workspace folders every search looks through, or the repository of the open file when
    /// there is no workspace (`WorkspaceRoots`).
    pub(super) fn nav_roots(&self) -> Vec<PathBuf> {
        let folders = self.workspace_folders();
        if !folders.is_empty() {
            // The same folder opened twice would list every file twice.
            let mut seen = HashSet::new();
            return folders
                .into_iter()
                .filter(|folder| seen.insert(normalize_path_key(folder)))
                .collect();
        }
        let Some(file) = self.editor.active_path() else {
            return Vec::new();
        };
        // Asked for every frame: the folders above the file are only looked at now and then.
        let mut known = self.navigation_state.repository_of.borrow_mut();
        if let Some((of, at, root)) = known.as_ref()
            && of == file
            && at.elapsed().as_secs() < REPOSITORY_RECHECK_SECS
        {
            return root.iter().cloned().collect();
        }
        let root = repository_root_of(file);
        *known = Some((file.to_path_buf(), Instant::now(), root.clone()));
        root.into_iter().collect()
    }

    /// Marks the file and declaration indexes stale after files were created, deleted or renamed.
    /// They are read again in the background the next time they are needed.
    pub(super) fn nav_invalidate_index(&mut self) {
        self.navigation_state.files.dirty = true;
    }

    /// Opens a file in the workspace that is in front, at a line and column counted from 0.
    pub(super) fn nav_choose_file(&mut self, path: PathBuf, at: Option<(usize, usize)>) {
        if self.engine_show_chosen(&path, at.map(|(line, _)| line)) {
            return;
        }
        self.queue.push(match at {
            Some((line, column)) => AppAction::OpenFileAt { path, line, column },
            None => AppAction::OpenFile(path),
        });
    }

    // ----- per frame -------------------------------------------------------------------------

    /// Per-frame housekeeping: the files visited, finished index builds and picker jobs, and
    /// selecting the match of a search result that was just opened. Cheap when nothing happens.
    pub(super) fn nav_tick(&mut self, _dt: f32) {
        self.nav_track_active_file();
        self.workspace_tree_follows();
        self.nav_walk_tick();
        self.nav_poll_indexes();
        self.by_name_tick();
        self.nav_tick_list();
        self.nav_apply_pending_select();
        self.nav_land();
        self.nav_tell_tip();
    }

    // ----- landing light ---------------------------------------------------------------------

    fn nav_place(&mut self) -> Option<Place> {
        self.read_active_editor(|tab, code| {
            let document = code.document();
            (tab.id(), document.version(), document.caret())
        })
    }

    /// Remembers that `action` is a jump, so that the spot it lands on glows once.
    pub(super) fn nav_arm_landing(&mut self, action: &AppAction) {
        let landing = match action {
            AppAction::OpenFileAt { path, .. }
            | AppAction::OpenBeside { path, at: Some(_) }
            | AppAction::PreviewFile { path, at: Some(_) } => Landing::File(path.clone()),
            AppAction::GoToLine(..) => Landing::Now,
            AppAction::Undo | AppAction::Redo => Landing::Edited(self.nav_place()),
            AppAction::RunCommand(command)
                if matches!(command.as_str(), "places.back" | "places.forward" | "places.last_edit") =>
            {
                Landing::Moved(self.nav_place())
            }
            _ => return,
        };
        self.navigation_state.landing = Some(PendingLanding { landing, ticks: 0 });
    }

    /// Lights the landing spot once the jump has arrived. Nothing to do on almost every frame.
    fn nav_land(&mut self) {
        let Some(mut pending) = self.navigation_state.landing.take() else {
            return;
        };
        pending.ticks = pending.ticks.saturating_add(1);
        // The action is carried out after the frame that armed this.
        let arrived = pending.ticks >= 2
            && match &pending.landing {
                Landing::Now => true,
                Landing::File(path) => self
                    .editor
                    .active_path()
                    .is_some_and(|active| normalize_path_key(active) == normalize_path_key(path)),
                Landing::Moved(before) => {
                    let now = self.nav_place();
                    now.map(|(tab, _, caret)| (tab, caret))
                        != before.map(|(tab, _, caret)| (tab, caret))
                }
                Landing::Edited(before) => {
                    let now = self.nav_place();
                    now.map(|(tab, version, _)| (tab, version))
                        != before.map(|(tab, version, _)| (tab, version))
                }
            };
        if !arrived {
            if pending.ticks < LANDING_TICKS {
                self.navigation_state.landing = Some(pending);
                self.ui.request_redraw();
            }
            return;
        }
        let Some((id, _, caret)) = self.nav_place() else {
            return;
        };
        self.dawn_with_code_mut(id, |code| {
            let document = code.document();
            if caret.line >= document.line_count() {
                return;
            }
            let (start, end) = word_around(document.line_at(caret.line), caret.column);
            code.trigger_match_pulse(caret.line, start, end);
        });
        self.ui.request_redraw();
    }

    // ----- shortcut tips ---------------------------------------------------------------------

    /// A command was clicked for the third time: say its keys, once ever.
    pub(super) fn nav_shortcut_tip(&mut self, id: String, label: &str, keys: &str) {
        let Some(folder) = super::session::rust_hex_data_dir() else {
            return;
        };
        let file = folder.join("shortcut_tips.txt");
        let mut told = fs::read_to_string(&file).unwrap_or_default();
        if told.lines().any(|line| line == id) {
            return;
        }
        told.push_str(&id);
        told.push('\n');
        // Not being able to remember it only means it may be told once more.
        let _ = fs::create_dir_all(&folder).and_then(|()| fs::write(&file, told));
        // After the command's own message has been seen.
        self.navigation_state.tip = Some((90, format!("Tip: {label} is {keys}")));
    }

    fn nav_tell_tip(&mut self) {
        let Some((frames, _)) = self.navigation_state.tip.as_mut() else {
            return;
        };
        if *frames > 0 {
            *frames -= 1;
            self.ui.request_redraw();
            return;
        }
        if let Some((_, text)) = self.navigation_state.tip.take() {
            self.set_status(text, false);
        }
    }

    /// Moves the caret of the active document without making a history point of it.
    /// Puts the caret on a place that is only looked at, and shows it beneath the picker's card.
    fn nav_move_caret(&mut self, line: usize, column: usize) {
        let card = self.navigation_state.picker.as_ref().map(|p| p.widget);
        // In the window of the Engine it covers nothing of the code.
        let card = card.filter(|_| self.engine_state.out.as_ref().is_none_or(|out| !out.has_picker));
        let card = card.and_then(|card| self.ui.bounds(card));
        let slot = self.editor_slot;
        let slot = slot.and_then(|slot| self.read_center_ui(|ui| ui.bounds(slot)).flatten());
        let covered = match (card, slot) {
            (Some(card), Some(slot)) => (card.bottom() - slot.y).max(0.0),
            _ => 0.0,
        };
        self.with_editor(|ed| {
            if let Some(widget) = ed.active_widget_mut() {
                let doc = widget.document_mut();
                let at = doc.clamp(TextPosition::new(line, column));
                doc.move_to(at, false);
                widget.reveal_caret_below(covered);
            }
        });
        self.mount_active_editor();
    }

    /// The caret and the text back where they were before anything was looked at.
    fn nav_put_back(&mut self, caret: TextPosition, scroll: Vec2) {
        self.with_editor(|ed| {
            if let Some(widget) = ed.active_widget_mut() {
                let doc = widget.document_mut();
                let at = doc.clamp(caret);
                doc.move_to(at, false);
                widget.set_scroll_offset(scroll);
            }
        });
        self.mount_active_editor();
    }

    fn nav_track_active_file(&mut self) {
        self.editor.note_used();
        if self.editor.active_path() == self.navigation_state.last_active.as_deref() {
            return;
        }
        let active = self.editor.active_path().map(Path::to_path_buf);
        if let Some(path) = &active {
            let key = normalize_path_key(path);
            let mru = &mut self.navigation_state.mru;
            mru.retain(|seen| normalize_path_key(seen) != key);
            mru.insert(0, path.clone());
            mru.truncate(MRU_MOST);
        }
        self.navigation_state.last_active = active;
        self.workspace_state.tree_behind = true;
    }

    /// Files visited this session (most recent first), then the recent files list.
    fn nav_recent_paths(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let recent = self.session_state.controller.recent_files().entries().iter().take(MRU_MOST);
        // Files open in an editor are boosted too, after the ones visited this session.
        let open = self.editor.open_paths();
        for path in self
            .navigation_state
            .mru
            .iter()
            .chain(open.iter())
            .chain(recent)
        {
            if seen.insert(normalize_path_key(path)) {
                out.push(path.clone());
            }
        }
        out
    }

    fn nav_apply_pending_select(&mut self) {
        let Some(mut pending) = self.navigation_state.pending_select.take() else {
            return;
        };
        if !pending.armed {
            // The open that this result asked for is dispatched after the frame that asked.
            pending.armed = true;
            self.navigation_state.pending_select = Some(pending);
            return;
        }
        let key = normalize_path_key(&pending.path);
        let is_active = self
            .editor
            .active_path()
            .is_some_and(|path| normalize_path_key(path) == key);
        if !is_active {
            pending.ticks += 1;
            if pending.ticks < PENDING_SELECT_TICKS {
                self.navigation_state.pending_select = Some(pending);
            }
            return;
        }
        self.with_editor(|ed| {
            if let Some(widget) = ed.active_widget_mut() {
                let doc = widget.document_mut();
                let (from, to) = (doc.clamp(pending.start), doc.clamp(pending.end));
                doc.select(from, to);
            }
        });
        self.mount_active_editor();
    }

    // ----- indexes ---------------------------------------------------------------------------

    /// The user's `files_exclude` / `search_exclude` globs and `.gitignore` switch. Folder-specific
    /// rules (`.gitignore` files, nested repositories) are applied by the walk itself.
    fn nav_exclude_rules(&self) -> ExcludeRules {
        let settings = self.settings.borrow();
        (
            settings.files_exclude.clone(),
            settings.search_exclude.clone(),
            settings.search_use_ignore_files,
        )
    }

    /// Starts reading the files of `roots` in the background when the index is missing, stale or
    /// for other folders.
    pub(super) fn nav_ensure_file_index(&mut self, roots: &[PathBuf]) {
        let rules = self.nav_exclude_rules();
        let index = &mut self.navigation_state.files;
        let roots_changed = index.roots != roots;
        if index.rules != rules {
            index.dirty = true;
        }
        let aged = index
            .built_at
            .is_none_or(|at| at.elapsed().as_secs() >= INDEX_MAX_AGE_SECS);
        if index.building.is_some() && !roots_changed && !index.dirty {
            return;
        }
        if index.files.is_some() && !roots_changed && !index.dirty && !aged {
            return;
        }

        if let Some(cancel) = index.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if roots_changed {
            index.files = None;
            index.built_at = None;
            // Nor are the declarations those of this folder.
            let symbols = &mut self.navigation_state.symbols;
            if let Some(cancel) = symbols.cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            *symbols = SymbolIndex {
                wanted: symbols.wanted,
                ..SymbolIndex::default()
            };
        }
        index.generation += 1;
        index.dirty = false;
        index.roots = roots.to_vec();
        index.rules = rules.clone();

        let generation = index.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        index.cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        index.building = Some(rx);
        let roots = roots.to_vec();
        let wake = self.tools.debug.waker();
        run_in_background(move || {
            let (hidden, skipped, use_ignore_files) = &rules;
            let excludes = Excludes::new(hidden, skipped, *use_ignore_files);
            let walked = walk_quick_open_files(&roots, &excludes, Some(&*cancel));
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let paths = walked
                .into_iter()
                .take(MAX_INDEXED_FILES)
                .map(|file| file.path);
            let _ = tx.send((generation, index_files(&roots, paths)));
            if let Some(wake) = wake {
                wake();
            }
        });
    }

    /// Starts reading the declarations of the indexed files when they are out of date. Somebody who only might want them
    /// (`is_patient`) takes those of a while ago, so that not every look at the list reads the whole project.
    fn nav_ensure_symbol_index(&mut self, is_patient: bool) {
        let index = &mut self.navigation_state.symbols;
        index.wanted |= !is_patient;
        let is_new = |at: Instant| at.elapsed().as_secs() < NAMES_MAX_AGE_SECS;
        if is_patient && (index.building.is_some() || index.read_at.is_some_and(is_new)) {
            return;
        }
        let Some(files) = self.navigation_state.files.files.clone() else {
            return;
        };
        let files_epoch = self.navigation_state.files.epoch;
        let index = &mut self.navigation_state.symbols;
        if index.files_epoch == Some(files_epoch) {
            return;
        }
        if let Some(cancel) = index.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        index.files_epoch = Some(files_epoch);
        index.coming.clear();
        index.left_out = SymbolsLeftOut::default();
        let reads_large = index.reads_large;
        let cancel = Arc::new(AtomicBool::new(false));
        index.cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        index.building = Some(rx);
        let wake = self.tools.debug.waker();
        run_in_background(move || {
            let left_out = index_symbols_in_parts(&files, reads_large, Some(&*cancel), |part| {
                let _ = tx.send(NamesRead::Part(part));
            });
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(NamesRead::All(left_out));
                // Go to Definition may wait for it in a window that stands still.
                if let Some(wake) = wake {
                    wake();
                }
            }
        });
    }

    /// Looks for files and declarations beside the window's thread, at most `most` of each and the best first. Without a name
    /// the files are those that were open last.
    pub(super) fn nav_find_names(&mut self, name: String, most: usize, cancel: Arc<AtomicBool>) -> Receiver<(Vec<QuickOpenFile>, Vec<QuickOpenSymbol>)> {
        let roots = self.nav_roots();
        self.nav_ensure_file_index(&roots);
        self.nav_ensure_symbol_index(true);
        let files = self.navigation_state.files.files.clone();
        let symbols = self.navigation_state.symbols.known().to_vec();
        let recent = recency_weights(&self.nav_recent_paths());
        let wake = self.tools.debug.waker();
        let (send, comes) = mpsc::channel();
        run_in_background(move || {
            let files = files.map(|files| filter_indexed_files(&files, &name, &recent, most, Some(&*cancel))).unwrap_or_default();
            let mut found: Vec<QuickOpenSymbol> = symbols.iter().flat_map(|part| go_to_all(part, &name, most, Some(&*cancel))).collect();
            found.sort_by(compare_go_to_all);
            found.truncate(most);
            if !cancel.load(Ordering::Relaxed)
                && send.send((files, found)).is_ok()
                && let Some(wake) = wake
            {
                wake();
            }
        });
        comes
    }

    /// Something that changes whenever more files or declarations are known.
    pub(super) fn nav_names_known(&self) -> (u64, usize) {
        (self.navigation_state.files.epoch, self.navigation_state.symbols.known().len())
    }

    fn nav_poll_indexes(&mut self) {
        let mut changed = false;

        let files = &mut self.navigation_state.files;
        if let Some(built) = poll_build(&mut files.building, files.generation) {
            files.files = Some(Arc::new(built));
            files.built_at = Some(Instant::now());
            files.epoch += 1;
            changed = true;
        }
        if changed && self.navigation_state.symbols.wanted {
            self.nav_ensure_symbol_index(false);
        }

        let news = self.navigation_state.symbols.poll();
        if changed || news != News::Nothing {
            self.nav_index_changed(changed || news == News::All);
        }
    }

    /// The declarations of one document, read again only when its version changed.
    fn nav_outlines(&mut self, roots: &[PathBuf]) -> Vec<Outline> {
        let mut cache = std::mem::take(&mut self.navigation_state.outlines);
        let roots = roots.to_vec();
        let out = self.with_editor(|ed| {
            let active = ed.active_tab().map(|tab| tab.id());
            let mut out = Vec::new();
            let mut alive = HashSet::new();
            for tab in ed.tabs() {
                if tab.is_diff() {
                    continue;
                }
                let id = tab.id();
                alive.insert(id);
                let version = tab.document().version();
                let fresh = cache
                    .get(&id)
                    .filter(|(seen, _)| *seen == version)
                    .map(|(_, symbols)| symbols.clone());
                let symbols = fresh.unwrap_or_else(|| {
                    let (path, relative) = match tab.path() {
                        Some(path) => (path.to_path_buf(), relative_to(&roots, path)),
                        None => (PathBuf::from(tab.name()), tab.name().to_owned()),
                    };
                    let symbols = Arc::new(extract_document_symbols(
                        &path,
                        &relative,
                        tab.document().lines(),
                    ));
                    cache.insert(id, (version, symbols.clone()));
                    symbols
                });
                out.push(Outline {
                    active: Some(id) == active,
                    on_disk: tab.path().is_some(),
                    symbols,
                });
            }
            cache.retain(|id, _| alive.contains(id));
            out
        });
        self.mount_active_editor();
        self.navigation_state.outlines = cache;
        out
    }

    // ----- Find / Replace in Files -----------------------------------------------------------

    /// Shows the search view and puts the text cursor in its query (`Ctrl+Shift+F`) or replace
    /// (`Ctrl+Shift+H`) box, the query seeded from a one-line selection in the editor.
    pub(super) fn nav_show_search(&mut self, replace: bool) {
        self.nav_look_in_files(replace, None);
    }

    /// Looks for `text` in all files.
    fn nav_search_for(&mut self, text: String) {
        self.nav_look_in_files(false, Some(text));
    }

    fn nav_look_in_files(&mut self, replace: bool, text: Option<String>) {
        let selection = self.with_editor(|ed| {
            if !ed.has_selection() {
                return None;
            }
            let text = ed.selected_text();
            (!text.is_empty() && !text.contains('\n') && !text.contains('\r')).then_some(text)
        });
        self.mount_active_editor();
        let text = text.or(selection);

        self.sidebar_view = SidebarView::Search;
        self.sidebar_visible = true;
        self.dock.set_tool_panel_visible(SIDEBAR_ID, true);
        self.sync_sidebar_visibility();

        let panel_id = self.search_panel;
        self.with_sidebar_ui(|ui| {
            if let Some(panel) = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id)) {
                if let Some(text) = &text {
                    panel.state_mut().seed_from_selection(text);
                }
                if replace {
                    panel.focus_replace();
                } else {
                    panel.focus_query();
                }
            }
        });
        self.sidebar_take_keyboard(panel_id);
        self.layout_dirty = true;
    }

    /// Whether the search in all files has something to go through. A comparison in front has its own use for the keys.
    pub(super) fn nav_has_results(&mut self) -> bool {
        let panel = self.search_panel;
        !self.editor.active_tab().is_some_and(crate::editor::EditorTab::is_diff)
            && self.with_sidebar_ui(|ui| Some(!ui.get::<SearchPanel>(panel?)?.state().results().is_empty())).flatten()
                == Some(true)
    }

    fn nav_step_result(&mut self, forward: bool) {
        let panel = self.search_panel;
        let goes = self.with_sidebar_ui(|ui| {
            Some(ui.get_mut::<SearchPanel>(panel?)?.step(forward))
        });
        if goes.flatten() != Some(true) {
            self.set_status("There are no search results to go through.", false);
        }
    }

    /// Per-frame search view upkeep: ticks the panel with the open buffers, queues the actions it
    /// emits (opening results) and runs a confirmed Replace All.
    pub(super) fn nav_poll_search(&mut self, dt: f32) {
        self.nav_poll_replace_all();
        let panel_id = self.search_panel;
        // Nearly every frame: no search is asked for, running or shown for the first time.
        let stamp = self.navigation_state.scan_stamp;
        let idle = self
            .with_sidebar_ui(|ui| {
                panel_id
                    .and_then(|id| ui.get::<SearchPanel>(id))
                    .map_or(stamp.is_none(), |panel| {
                        !panel.is_at_work() && panel.state().scan_started_at() == stamp
                    })
            })
            .unwrap_or(true);
        if idle {
            return;
        }
        let roots = self.nav_roots();

        let has_query = self
            .with_sidebar_ui(|ui| {
                panel_id
                    .and_then(|id| ui.get::<SearchPanel>(id))
                    .is_some_and(|panel| !panel.state().query().is_empty())
            })
            .unwrap_or(false);
        if has_query {
            self.nav_refresh_buffers();
        }

        let buffers = std::mem::take(&mut self.navigation_state.buffers.texts);
        let mut started = None;
        let mut confirmed = false;
        let mut emitted: Vec<(AppAction, Option<PendingSelect>)> = Vec::new();
        self.with_sidebar_ui(|ui| {
            let Some(panel) = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id)) else {
                return;
            };
            panel.advance(dt, &roots, &buffers);
            started = panel.state().scan_started_at();
            confirmed = panel.take_confirmed_replace_all();
            for action in panel.drain_actions() {
                let place = match &action {
                    AppAction::OpenFileAt { path, line, column }
                    | AppAction::OpenBeside { path, at: Some((line, column)) }
                    | AppAction::PreviewFile { path, at: Some((line, column)) } => Some((path, *line, *column)),
                    _ => None,
                };
                let found = place.and_then(|(path, line, column)| {
                    let mut results = panel.state().results().iter();
                    let result = results.find(|r| r.path == *path && r.line == line && r.column == column)?;
                    let (start, end) = (TextPosition::new(line, column), result.end());
                    let end = TextPosition::new(end.0, end.1);
                    (end > start).then(|| PendingSelect {
                        path: path.clone(),
                        start,
                        end,
                        armed: false,
                        ticks: 0,
                    })
                });
                emitted.push((action, found));
            }
        });
        self.navigation_state.buffers.texts = buffers;

        if started != self.navigation_state.scan_stamp {
            // A new scan began with exactly the buffers that were handed over.
            self.navigation_state.scan_stamp = started;
            self.navigation_state.scan_versions = self.navigation_state.buffers.versions.clone();
        }

        for (action, found) in emitted {
            if found.is_some() {
                self.navigation_state.pending_select = found;
            }
            self.queue.push(action);
        }

        if confirmed {
            self.nav_replace_all_confirmed();
        }
    }

    /// Brings the open buffers the search sees up to date (text is only copied when a document's
    /// version changed).
    fn nav_refresh_buffers(&mut self) {
        if self.nav_buffers_current() {
            return;
        }
        let mut buffers = std::mem::take(&mut self.navigation_state.buffers);
        self.with_editor(|ed| buffers.refresh(ed));
        self.navigation_state.buffers = buffers;
        self.mount_active_editor();
    }

    /// Whether the open buffers are known to be up to date, found out without moving the editor.
    fn nav_buffers_current(&self) -> bool {
        // With a second pane or a diff on screen some other tab's text is out of its tab as well.
        if self.mounted_tab.is_none() || self.documents_state.mounted_beside() {
            return false;
        }
        let live = self
            .editor_slot
            .and_then(|id| {
                self.read_center_ui(|ui| {
                    ui.get::<horizon::ui::editor::CodeEditor>(id)
                        .map(|widget| widget.document().version())
                })
            })
            .flatten();
        let versions = &self.navigation_state.buffers.versions;
        let mut known = 0;
        for tab in self.editor.tabs().iter().filter(|tab| !tab.is_diff()) {
            let Some(path) = tab.path() else {
                continue;
            };
            let version = if self.mounted_tab == Some(tab.id()) {
                live
            } else {
                Some(tab.document().version())
            };
            if version.is_none() || versions.get(&normalize_path_key(path)).copied() != version {
                return false;
            }
            known += 1;
        }
        known == versions.len()
    }

    /// What every open document looks like now, and which of them must not be touched.
    fn nav_open_tabs(&mut self) -> HashMap<String, OpenTabInfo> {
        let out = self.with_editor(|ed| {
            let mut out = HashMap::new();
            for index in 0..ed.tab_count() {
                // A fresh look at the disk, so a change since the last poll is known.
                ed.check_tab_external_change(index);
                let Some(tab) = ed.tab(index) else {
                    continue;
                };
                if tab.is_diff() {
                    continue;
                }
                let Some(path) = tab.path() else {
                    continue;
                };
                let blocked = if tab.is_read_only() {
                    Some("read-only".to_owned())
                } else if tab.external_change().is_pending() {
                    Some("changed on disk, resolve that in its tab first".to_owned())
                } else {
                    None
                };
                out.insert(
                    normalize_path_key(path),
                    OpenTabInfo {
                        text: tab.document().text(),
                        version: tab.document().version(),
                        dirty: tab.is_dirty(),
                        blocked,
                    },
                );
            }
            out
        });
        self.mount_active_editor();
        out
    }

    /// Replace All, run after the user clicked the confirmation's Replace button. See the module
    /// docs for what is and is not touched.
    fn nav_replace_all_confirmed(&mut self) {
        if self.navigation_state.replacing.is_some() {
            self.set_status("Replace All is still running", true);
            return;
        }
        let panel_id = self.search_panel;
        let open = self.nav_open_tabs();
        let scan_versions = self.navigation_state.scan_versions.clone();
        let scan_started = self.navigation_state.scan_stamp;
        let mut rewrites: Vec<(PathBuf, String)> = Vec::new();

        let stale = |path: &Path| -> Option<String> {
            let key = normalize_path_key(path);
            if let Some(tab) = open.get(&key) {
                if let Some(reason) = &tab.blocked {
                    return Some(reason.clone());
                }
                return match scan_versions.get(&key) {
                    Some(version) if *version == tab.version => None,
                    Some(_) => Some("edited since the search".to_owned()),
                    None if tab.dirty => Some("edited since the search".to_owned()),
                    None => disk_changed_since(path, scan_started),
                };
            }
            if scan_versions.contains_key(&key) {
                return Some("closed since the search".to_owned());
            }
            disk_changed_since(path, scan_started)
        };

        let mut begun = None;
        self.with_sidebar_ui(|ui| {
            let panel = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id))?;
            begun = panel.state_mut().begin_replace_all(
                stale,
                |path| {
                    open.get(&normalize_path_key(path))
                        .map(|tab| tab.text.clone())
                },
                |path, text| rewrites.push((path.to_path_buf(), text)),
            );
            Some(())
        });

        // The open documents are changed through the editor: one undo step each, left unsaved,
        // with the line endings they had.
        let now_ms = self.now_ms();
        let mut changed_open = 0usize;
        for (path, text) in rewrites {
            let lines = self.with_editor(|ed| {
                let index = ed.index_of_path(&path)?;
                let doc = ed.tab_mut(index)?.document_mut();
                let ending = doc.line_ending();
                doc.replace(&text);
                doc.set_line_ending(ending);
                Some(doc.lines().to_vec())
            });
            if let Some(lines) = lines {
                changed_open += 1;
                self.tools.on_document_edited(&path, lines, now_ms);
            }
        }
        self.mount_active_editor();
        if changed_open > 0 {
            self.tabs_dirty = true;
        }

        let Some(mut all) = begun else {
            return;
        };
        let left = all.files_left();
        if left == 0 {
            self.nav_replace_all_done(Some(all), changed_open);
            return;
        }
        // Hundreds of files take seconds on a slow disk, and the window goes on meanwhile.
        self.set_status(format!("Replacing in {}...", counted(left, "file")), false);
        let (tx, comes) = mpsc::channel();
        self.navigation_state.replacing = Some(ReplaceRun { comes, changed_open });
        let wake = self.tools.debug.waker();
        run_in_background(move || {
            all.write(|path, text| {
                // Somebody can have saved it while the files before it were written.
                if let Some(reason) = disk_changed_since(path, scan_started) {
                    return Err(reason);
                }
                keep_version(path, text).map_err(|why| format!("Time Machine can't keep its previous version: {why}"))
            });
            let _ = tx.send(all);
            if let Some(wake) = wake {
                wake();
            }
        });
    }

    /// Takes what came of a Replace All once its files are written.
    fn nav_poll_replace_all(&mut self) {
        let Some(run) = &self.navigation_state.replacing else {
            return;
        };
        let all = match run.comes.try_recv() {
            Ok(all) => Some(all),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let changed_open = run.changed_open;
        self.navigation_state.replacing = None;
        self.nav_replace_all_done(all, changed_open);
    }

    /// Whether the files of a Replace All are still being written.
    pub(super) fn nav_is_replacing(&self) -> bool {
        self.navigation_state.replacing.is_some()
    }

    /// Hex closes: every file that Replace All was confirmed for is still written.
    pub(super) fn nav_shutdown(&mut self) {
        if let Some(run) = self.navigation_state.replacing.take() {
            self.farewell.run("hex-replace-all", move || drop(run.comes.recv()));
        }
    }

    /// Says what Replace All did, `None` if its thread ended early, and looks for what is left.
    fn nav_replace_all_done(&mut self, all: Option<ReplacingAll>, changed_open: usize) {
        let panel_id = self.search_panel;
        let (mut actions, mut written) = (Vec::new(), Vec::new());
        match all {
            Some(all) => {
                self.with_sidebar_ui(|ui| {
                    let panel = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id))?;
                    for file in panel.state_mut().finish_replace_all(all) {
                        written.push(file.path);
                    }
                    actions = panel.drain_actions();
                    Some(())
                });
            }
            None => self.set_status("Replace All ended early. Search again for what is left.", true),
        }
        for path in written {
            self.sections_saved(&path);
        }

        for action in actions {
            match action {
                AppAction::StatusMessage { text, is_error }
                    if changed_open > 0 && text.starts_with("Replaced ") =>
                {
                    self.queue.push(AppAction::StatusMessage {
                        text: format!("{text}; open files with unsaved changes: {changed_open}"),
                        is_error,
                    });
                }
                other => self.queue.push(other),
            }
        }

        // What is left of it, looked for again with the documents as they are now.
        self.nav_refresh_buffers();
        let buffers = std::mem::take(&mut self.navigation_state.buffers.texts);
        let roots = self.nav_roots();
        let mut started = None;
        self.with_sidebar_ui(|ui| {
            if let Some(panel) = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id)) {
                panel.search_now(&roots, &buffers);
                started = panel.state().scan_started_at();
            }
        });
        self.navigation_state.buffers.texts = buffers;
        self.navigation_state.scan_stamp = started;
        self.navigation_state.scan_versions = self.navigation_state.buffers.versions.clone();
    }
}

/// `Some(reason)` when the file on disk changed after the scan that listed its matches began.
fn disk_changed_since(path: &Path, scan_started: Option<SystemTime>) -> Option<String> {
    let started = scan_started?;
    match fs::metadata(path).and_then(|meta| meta.modified()) {
        Ok(modified) if modified > started => Some("changed on disk since the search".to_owned()),
        Ok(_) => None,
        Err(err) => Some(format!("cannot be read: {err}")),
    }
}

#[cfg(test)]
mod go_to_line_tests {
    use super::*;
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use horizon_input::{InputEvent, InputState};

    /// `Ctrl+G` must take what is typed every time, not only the first.
    #[test]
    fn go_to_line_takes_what_is_typed_every_time_it_opens() {
        let mut app = HexApp::new(LaunchOptions::default());
        let screen = horizon_core::Rect::new(0.0, 0.0, 1440.0, 900.0);
        for round in 0..5 {
            for typed in ["12", "34"] {
                app.nav_open_picker(NavPicker::GoToLine);
                let widget = app.navigation_state.picker.as_ref().expect("open").widget;
                let mut input = InputState::default();
                input.push(InputEvent::Text(typed.to_owned()));
                app.ui.update(&input, screen, 0.016);
                let card = app.ui.get::<horizon::ui::palette::CommandPalette>(widget);
                assert_eq!(card.expect("the list").query(), format!(":{typed}"), "round {round}");
                app.nav_close_picker();
                // Every other time the focus is taken away in between, as a click elsewhere does.
                if round % 2 == 1 {
                    app.ui.set_keyboard_focus(None);
                }
            }
        }
    }
}
