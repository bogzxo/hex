//! Host integration for Hex's navigation pickers (`Ctrl+P` Go to File, `Ctrl+G` Go to Line,
//! `Ctrl+Shift+O` Go to Symbol, `Ctrl+T` Go to All) and for the workspace Find / Replace in Files
//! flow, translated from C# `DawnScene.Find.cs`, `DawnScene.GoToAll.cs`, `DawnScene.SearchView.cs`
//! and `DawnScene.SearchReplace.cs`.
//!
//! Solely owns `src/app/navigation.rs`. Uses the private `HexApp` fields that exist today and the
//! typed `crate::search` / `crate::editor` APIs. The mounted editor stays authoritative: every read
//! or write of a document goes through `HexApp::with_editor` (which unmounts the live widget first)
//! and is followed by `mount_active_editor`.
//!
//! # What this module does
//! * One picker overlay (the Spotlight card, a hosted [`CommandPaletteView`], so it looks and
//!   keys like the command palette) whose rows are decided by the typed text, VS Code's way:
//!   `text` files, `file:line[:col]` files, `:line[:col]` lines of the active document,
//!   `@text` declarations of the active document, `#text` declarations of the workspace and of
//!   every open (even unsaved) document, `>` hands over to the command palette.
//! * File and declaration indexes built on background threads (`std::thread`, inline on `wasm32`),
//!   re-ranked off the UI thread for every key and cancelled when the next key arrives. Nothing is
//!   capped for healthy workspaces except the 200 rows shown (`GO_TO_ALL_MOST`) and a
//!   100 000 file / 250 000 declaration safety limit on the indexes.
//! * Recency ranking from the files visited this session (most recent first) followed by
//!   `HexApp::recent_files`.
//! * Find in Files: ticking the `SearchPanel` with the open buffers (only re-read when their
//!   document version changes), opening results (selecting the match once the file is on screen),
//!   focusing the panel from `Ctrl+Shift+F` / `Ctrl+Shift+H` seeded from the editor selection.
//! * Replace in Files, only on the user's explicit confirmation click: a file open in Hex is changed
//!   through its document (one undo step, not saved, its line endings kept), every other file is
//!   written by `crate::search::replace_in_file`. A file that was edited in Hex, closed, saved or
//!   changed on disk after the search, or has a pending external change, is left alone and said so.
//!
//! # Wiring in `app.rs` (the lead registers these)
//! ```ignore
//! mod navigation;                                   // next to `pub mod panels;`
//! navigation_state: navigation::NavigationState,    // field, `Default::default()` in `new`
//!
//! // AppAction::OpenQuickOpen | GoToAll | OpenGoToSymbol | OpenGoToLine
//! //   | OpenFindInFiles | ReplaceInFiles  -> replace the old arms with:
//! _ if self.nav_dispatch(&action) => {}
//!
//! // drain_ui_actions, per (widget, action), before the old palette block:
//! if self.nav_handle_ui_action(widget, &action) { continue; }
//!
//! // poll_background_modules, replace block "2. SearchPanel ...":
//! self.nav_poll_search(dt);
//!
//! // update(), after the queue is drained and dispatched:
//! self.nav_tick(dt);
//!
//! // command/focus guards: `self.nav_picker_open()` counts as an open palette.
//! // File system changes / RefreshWorkspace: `self.nav_invalidate_index()`.
//! ```

mod by_name;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::SystemTime;

use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::commands::Choice;
use horizon::ui::{Action, WidgetId};
use horizon_input::{InputEvent, InputState, Key, Modifiers};
use horizon_text::TextPosition;
use unicode_segmentation::UnicodeSegmentation;
use web_time::Instant;

use crate::app::engine_mode::window::picker_ui;
use crate::bridge::{AppAction, SidebarView};
use crate::dock::SIDEBAR_ID;
use crate::editor::{Editor, TabId};
use crate::palette::CommandPaletteView;
use crate::search::{
    Excludes, FileArena, GO_TO_ALL_MOST, OpenText, QuickOpenFile, QuickOpenMode, QuickOpenSymbol, SearchPanel, SymbolEntry,
    SymbolKind, compare_go_to_all, extract_document_symbols, filter_indexed_files,
    filter_symbols_cancellable, fuzzy_score, go_to_all, index_files, index_symbols_in_parts,
    normalize_path_key, parse_quick_open_query, recency_weights, relative_to,
    walk_quick_open_files,
};
use crate::words::counted;

/// Where pickers and the command palette sit: in front of every window and bar.
pub(super) const PICKER_Z: i32 = 50_000;

/// Most files kept in the Go to File index (`HexSearch.OpenableFilesUnder` has no limit; this only
/// protects memory on a drive-sized workspace).
const MAX_INDEXED_FILES: usize = 100_000;

/// The file index is looked at again when the picker opens after this long.
const INDEX_MAX_AGE_SECS: u64 = 30;

/// Rows of a document's outline listed when nothing is typed after `@`.
const OUTLINE_ROWS_MOST: usize = 3000;

/// Files of the seed list shown while the index is still being built (`SeedQuickOpenChoices`).
const SEED_RECENT_MOST: usize = 15;

/// Files remembered for recency ranking.
const MRU_MOST: usize = 32;

/// Ticks a "select the match" request waits for its file to become the active one.
const PENDING_SELECT_TICKS: u32 = 300;

/// How long the repository of a file without a workspace is taken as found, in seconds.
const REPOSITORY_RECHECK_SECS: u64 = 2;

/// The pickers `nav_open_picker` can open. All of them are the same overlay, they only differ in
/// the title and the text it starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NavPicker {
    /// `Ctrl+P`, files of the workspace.
    Files,
    /// `Ctrl+G`, `:` typed first.
    GoToLine,
    /// `Ctrl+Shift+.`, `@` typed first.
    DocumentSymbols,
    /// `Ctrl+T`, `#` typed first.
    GoToAll,
    /// `Ctrl+Tab`, the open tabs in the order they were used.
    OpenTabs,
}

/// The commands that go through the open tabs in the order of use.
pub(super) const RECENT_TAB: &str = "go.recent_tab";
pub(super) const RECENT_TAB_BACK: &str = "go.recent_tab_back";

impl NavPicker {
    /// Shown while the card's query is empty.
    const fn placeholder(self) -> &'static str {
        match self {
            Self::Files => "Search files by name (> commands, @ symbols, : line, # workspace)",
            Self::GoToLine => "Line number, or text to find in this file",
            Self::DocumentSymbols => "Symbol in this file",
            Self::GoToAll => "Type or member in the workspace",
            Self::OpenTabs => "Open tab",
        }
    }

    const fn starts_with(self) -> &'static str {
        match self {
            Self::Files | Self::OpenTabs => "",
            Self::GoToLine => ":",
            Self::DocumentSymbols => "@",
            Self::GoToAll => "#",
        }
    }
}

/// What a picker row does when chosen.
#[derive(Debug, Clone)]
enum NavTarget {
    /// Open a file (0-based position when given).
    File {
        path: PathBuf,
        line: Option<usize>,
        column: Option<usize>,
    },
    /// Move the caret of the active document (0-based).
    Line { line: usize, column: usize },
    /// Bring an open tab to the front.
    Tab(TabId),
}

/// One row before it is turned into a `Choice`.
#[derive(Debug, Clone)]
pub(super) struct NavRow {
    pub(super) text: String,
    pub(super) detail: String,
    icon: &'static str,
    target: NavTarget,
}

/// Rows delivered by a background job, tagged with the key press they answer.
struct PickerBatch {
    generation: u64,
    rows: Vec<NavRow>,
    hint: String,
}

struct PickerState {
    widget: WidgetId,
    previous_focus: Option<WidgetId>,
    generation: u64,
    cancel: Arc<AtomicBool>,
    tx: Sender<PickerBatch>,
    rx: Receiver<PickerBatch>,
    targets: Vec<NavTarget>,
    /// Where the caret of the active document was when the picker opened, put back when it is
    /// dismissed after rows were previewed.
    origin: Option<TextPosition>,
    /// How far the text was scrolled then.
    origin_scroll: Vec2,
    /// Whether the caret was moved to a row that was only arrowed to.
    previewed: bool,
    /// The row id that was previewed last, for the rows now listed.
    last_selected: Option<String>,
    /// Lists the open tabs in the order of use instead of what the query's first sign asks for.
    tabs: bool,
}

/// Going through the open tabs in the order of use while the keys of the shortcut are held.
struct TabWalk {
    key: Key,
    order: Vec<TabId>,
    at: usize,
    since: Instant,
    /// The list is on screen, and what is lit there counts.
    listed: bool,
}

const STILL_SEARCHING: &str = "Still searching, opens as soon as it is found. Escape cancels";

/// How long the keys are held before the list comes. A short press goes back and forth between two
/// files, and a card flashing up each time would only be in the way.
const TAB_LIST_AFTER: std::time::Duration = std::time::Duration::from_millis(140);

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

/// Has only ever parts of the same folders. A build that is given up takes its receiver with it.
#[derive(Default)]
struct SymbolIndex {
    /// All of them, in the parts they came in. Empty until they were read once.
    symbols: Vec<Arc<Vec<SymbolEntry>>>,
    /// Those that were read so far, while more come.
    coming: Vec<Arc<Vec<SymbolEntry>>>,
    /// Gives the parts, and `None` at the end.
    building: Option<Receiver<Option<Vec<SymbolEntry>>>>,
    cancel: Option<Arc<AtomicBool>>,
    /// The `FileIndex::epoch` the symbols were read from.
    files_epoch: Option<u64>,
    wanted: bool,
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

    /// Takes what has been read since. Returns whether there is anything new to search.
    fn poll(&mut self) -> bool {
        let Some(rx) = self.building.take() else {
            return false;
        };
        let mut new = false;
        loop {
            match rx.try_recv() {
                Ok(Some(part)) => {
                    self.coming.push(Arc::new(part));
                    new |= self.symbols.is_empty();
                }
                Ok(None) => {
                    self.symbols = std::mem::take(&mut self.coming);
                    return true;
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
    /// Path key -> file and its text, the `open_buffers` argument of `SearchPanel::tick`.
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

/// Per-instance navigation state of `HexApp`. `Default` allocates nothing and starts nothing.
/// Add `navigation_state: navigation::NavigationState` to `HexApp` and initialise it with
/// `NavigationState::default()`.
#[derive(Default)]
pub(super) struct NavigationState {
    picker: Option<PickerState>,
    walk: Option<TabWalk>,
    /// The key a walk through the tabs was asked for with, while its modifiers are down.
    walk_key: Option<Key>,
    /// The key press whose rows are listed.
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
    pending_select: Option<PendingSelect>,
    /// The repository a file without a workspace is in, and when that was found out.
    repository_of: RefCell<Option<(PathBuf, Instant, Option<PathBuf>)>>,
    /// A closed Spotlight card that is still fading out.
    leaving: Option<WidgetId>,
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
/// The Spotlight card's width, and its distance under the title bar (the command palette's).
const SPOTLIGHT_WIDTH: f32 = 640.0;
const SPOTLIGHT_GAP: f32 = 56.0;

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

/// Text shortened to `most` characters with an ellipsis (`HexEvaluation.Shorten`).
fn shorten(text: &str, most: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(most.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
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

fn symbol_detail(entry: &SymbolEntry, with_file: bool) -> String {
    if with_file {
        return entry.detail();
    }
    if entry.container.is_empty() {
        format!("{}  :{}", entry.kind.label(), entry.line + 1)
    } else {
        format!(
            "{} in {}  :{}",
            entry.kind.label(),
            entry.container,
            entry.line + 1
        )
    }
}

/// The icon a declaration has in every list of them.
pub(in crate::app) const fn symbol_icon(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Class => "symbol-class",
        SymbolKind::Interface | SymbolKind::Trait => "symbol-interface",
        SymbolKind::Struct => "symbol-struct",
        SymbolKind::Enum => "symbol-enum",
        SymbolKind::Function | SymbolKind::Method => "symbol-method",
        SymbolKind::Property => "symbol-property",
        SymbolKind::Field => "symbol-field",
        SymbolKind::Constant => "symbol-constant",
        SymbolKind::Variable => "symbol-variable",
        SymbolKind::Module => "symbol-namespace",
        SymbolKind::Entity => "symbol-object",
        SymbolKind::Event => "symbol-event",
        SymbolKind::Implementation => "symbol-structure",
        SymbolKind::Other => "symbol-misc",
    }
}

fn symbol_row(found: &QuickOpenSymbol, workspace: bool) -> NavRow {
    let entry = &found.entry;
    NavRow {
        text: entry.name.clone(),
        detail: symbol_detail(entry, workspace),
        icon: symbol_icon(entry.kind),
        target: if workspace {
            NavTarget::File {
                path: entry.path.clone(),
                line: Some(entry.line),
                column: Some(entry.column),
            }
        } else {
            NavTarget::Line {
                line: entry.line,
                column: entry.column,
            }
        },
    }
}

/// What the row `id` of the picker does.
fn target_of<'a>(picker: &'a PickerState, id: &str) -> Option<&'a NavTarget> {
    let index = id.strip_prefix("nav:")?.parse::<usize>().ok()?;
    picker.targets.get(index)
}

/// Whether a key is down that a shortcut is held with. Shift only says the direction.
const fn holds(modifiers: Modifiers) -> bool {
    modifiers.control || modifiers.alt || modifiers.super_key
}

fn row_choice(index: usize, row: &NavRow) -> Choice {
    let mut choice = Choice::new(format!("nav:{index}"), row.text.clone());
    choice.detail = row.detail.clone();
    choice.icon = row.icon.to_owned();
    // The rows are already chosen and ranked here; pinned rows are not filtered a second time by
    // the palette's own matcher.
    choice.pinned = true;
    choice
}

/// Splits `Container.Name`, VS Code's and Visual Studio's way of narrowing a declaration search.
fn split_container_query(query: &str) -> Option<(&str, &str)> {
    let (container, name) = query.rsplit_once('.')?;
    let (container, name) = (container.trim(), name.trim());
    (!container.is_empty()).then_some((container, name))
}

/// Ranks declarations for `query`, honouring `Container.Name`.
fn rank_symbols(
    entries: &[SymbolEntry],
    query: &str,
    limit: usize,
    cancel: Option<&AtomicBool>,
) -> Vec<QuickOpenSymbol> {
    let query = query.trim();
    if let Some((container, name)) = split_container_query(query) {
        let narrowed: Vec<SymbolEntry> = entries
            .iter()
            .filter(|entry| {
                !entry.container.is_empty() && fuzzy_score(&entry.container, container).is_some()
            })
            .cloned()
            .collect();
        return filter_symbols_cancellable(&narrowed, name, limit, cancel);
    }
    filter_symbols_cancellable(entries, query, limit, cancel)
}

/// Rows of `:` mode: the line typed first, then the lines whose numbers start with it; letters
/// look in the text of the lines (`LineSearch`).
fn line_rows(lines: &[String], rest: &str) -> Vec<NavRow> {
    let count = lines.len();
    let row_for = |line: usize, text: String| NavRow {
        text,
        detail: shorten(lines.get(line).map(String::as_str).unwrap_or(""), 90),
        icon: "line",
        target: NavTarget::Line { line, column: 0 },
    };
    let asked = rest.trim();
    if asked.is_empty() {
        // Nothing typed yet: no list of every line.
        return Vec::new();
    }

    let mut parts = asked.splitn(2, ':');
    let first = parts.next().unwrap_or("").trim();
    let column = parts.next().and_then(|c| c.trim().parse::<usize>().ok());
    if let Ok(number) = first.parse::<usize>() {
        let mut rows = Vec::new();
        if count == 0 {
            return rows;
        }
        let line = number.clamp(1, count) - 1;
        let said = match (column, number > count) {
            (_, true) => format!(
                "Go to line {} (the last, {number} is past the end)",
                line + 1
            ),
            (Some(column), false) => format!("Go to line {}, column {column}", line + 1),
            (None, false) => format!("Go to line {}", line + 1),
        };
        let mut row = row_for(line, said);
        if let Some(column) = column {
            // The same count as in the status bar.
            let mut letters = lines[line].grapheme_indices(true);
            let column = letters.nth(column.saturating_sub(1)).map_or(lines[line].len(), |(at, _)| at);
            row.target = NavTarget::Line { line, column };
        }
        rows.push(row);
        if column.is_none() && number >= 1 {
            // Numbers that start with what was typed, shortest first: 13 -> 13, 130..139, 1300..
            let mut width = 1usize;
            let mut low = number;
            while low <= count && rows.len() < GO_TO_ALL_MOST {
                let high = low.saturating_add(width - 1);
                let from = if width == 1 { low + 1 } else { low };
                for candidate in from..=high.min(count) {
                    if rows.len() >= GO_TO_ALL_MOST {
                        break;
                    }
                    rows.push(row_for(candidate - 1, candidate.to_string()));
                }
                let Some(next) = low.checked_mul(10) else {
                    break;
                };
                low = next;
                width = width.saturating_mul(10);
            }
        }
        return rows;
    }

    let is_ascii = asked.is_ascii();
    let needle = if is_ascii {
        asked.to_ascii_lowercase()
    } else {
        asked.to_lowercase()
    };
    let needle_bytes = needle.as_bytes();
    lines
        .iter()
        .enumerate()
        .filter(|(_, text)| {
            if is_ascii && text.is_ascii() {
                let hay = text.as_bytes();
                let nlen = needle_bytes.len();
                nlen == 0
                    || (nlen <= hay.len()
                        && hay
                            .windows(nlen)
                            .any(|w| w.eq_ignore_ascii_case(needle_bytes)))
            } else {
                text.to_lowercase().contains(&needle)
            }
        })
        .take(GO_TO_ALL_MOST)
        .map(|(line, _)| row_for(line, (line + 1).to_string()))
        .collect()
}

/// Zero-allocation ASCII subsequence check used when seeding QuickOpen rows.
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
        // Ends a palette preview before the command that follows it runs.
        self.preferences_preview_pump();
        if self.dawn_observe_action(action) {
            return true;
        }
        self.nav_arm_landing(action);
        match action {
            AppAction::RunCommand(command) if command.starts_with("spotlight.open:") => {
                let query = &command["spotlight.open:".len()..];
                let picker = match query.chars().next() {
                    Some(':') => NavPicker::GoToLine,
                    Some('@') => NavPicker::DocumentSymbols,
                    Some('#') => NavPicker::GoToAll,
                    _ => NavPicker::Files,
                };
                self.nav_open_spotlight(picker, query);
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

    /// Whether the picker overlay is on screen (it is modal, so shortcuts must leave it alone).
    pub(super) fn nav_picker_open(&self) -> bool {
        self.navigation_state.picker.is_some() && self.list_is_here()
    }

    /// The window that has the picker is gone, and the picker with it.
    pub(super) fn nav_forget_picker(&mut self) {
        if let Some(picker) = self.navigation_state.picker.take() {
            picker.cancel.store(true, Ordering::Relaxed);
        }
        (self.navigation_state.leaving, self.navigation_state.walk) = (None, None);
    }

    /// Where the card of the picker is.
    #[cfg(test)]
    pub(super) fn nav_picker_bounds(&self) -> Option<horizon_core::Rect> {
        picker_ui!(ref self)
            .bounds(self.navigation_state.picker.as_ref()?.widget)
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

    /// Opens the picker overlay with the text `picker` starts with.
    pub(super) fn nav_open_picker(&mut self, picker: NavPicker) {
        self.nav_open_spotlight(picker, picker.starts_with());
    }

    // ----- the open tabs in the order of use ----------------------------------------------------

    /// The next tab in the order of use, or with `forward` off the one used longest ago. While the
    /// keys of the shortcut are held the walk goes on and nothing is opened. Without held keys, as
    /// from the palette, the list opens and waits for a choice.
    fn nav_walk_tabs(&mut self, forward: bool) {
        let key = self.navigation_state.walk_key.take();
        let order = self.with_editor(|ed| ed.tabs_by_use());
        self.mount_active_editor();
        if order.len() < 2 {
            self.set_status("No other file is open.", false);
            return;
        }
        let at = if forward { 1 } else { order.len() - 1 };
        if let Some(key) = key {
            self.navigation_state.walk = Some(TabWalk {
                key,
                order,
                at,
                since: Instant::now(),
                listed: false,
            });
            self.ui.request_redraw();
        } else {
            self.nav_list_tabs(at);
        }
    }

    /// Opens the list of the open tabs with the row `at` lit.
    fn nav_list_tabs(&mut self, at: usize) {
        self.nav_open_spotlight(NavPicker::OpenTabs, "");
        let Some(widget) = self.navigation_state.picker.as_ref().map(|p| p.widget) else {
            return;
        };
        if let Some(card) = picker_ui!(self).get_mut::<CommandPaletteView>(widget) {
            card.move_selection(at as isize);
        }
    }

    /// A shortcut started `action` with `key`: a walk through the tabs goes on while the other keys
    /// of the shortcut are down.
    pub(super) fn nav_walk_tabs_began(&mut self, action: &AppAction, key: Key, held: Modifiers) {
        let walks = matches!(action, AppAction::RunCommand(id) if id == RECENT_TAB || id == RECENT_TAB_BACK);
        self.navigation_state.walk_key = (walks && holds(held)).then_some(key);
    }

    /// The keys of a walk through the tabs, read before anything else gets them. `true` while there is
    /// one, so that nothing else answers them.
    pub(super) fn nav_walk_tabs_keys(&mut self, input: &InputState) -> bool {
        let Some(key) = self.navigation_state.walk.as_ref().map(|walk| walk.key) else {
            return false;
        };
        for event in input.events() {
            match &event.event {
                InputEvent::Key {
                    key: pressed,
                    down: true,
                    ..
                } if *pressed == key => {
                    self.ui.take_key(key);
                    if holds(event.modifiers) {
                        self.nav_walk_step(!event.modifiers.shift);
                    }
                }
                InputEvent::Key {
                    key: Key::Escape,
                    down: true,
                    ..
                } => {
                    self.ui.take_key(Key::Escape);
                    if self.navigation_state.walk.take().is_some_and(|w| w.listed) {
                        self.nav_close_picker();
                    }
                    return true;
                }
                _ => {}
            }
        }
        if !holds(input.modifiers) {
            self.nav_walk_ends();
        }
        true
    }

    fn nav_walk_step(&mut self, forward: bool) {
        let Some(walk) = self.navigation_state.walk.as_mut() else {
            return;
        };
        let many = walk.order.len();
        walk.at = (walk.at + if forward { 1 } else { many - 1 }) % many;
        if !walk.listed {
            return;
        }
        let Some(widget) = self.navigation_state.picker.as_ref().map(|p| p.widget) else {
            return;
        };
        if let Some(card) = picker_ui!(self).get_mut::<CommandPaletteView>(widget) {
            let last = card.filtered_count().saturating_sub(1);
            match card.selected_index() {
                Some(row) if forward && row >= last => card.select_edge(false),
                Some(0) if !forward => card.select_edge(true),
                _ => card.move_selection(if forward { 1 } else { -1 }),
            }
        }
    }

    /// The keys were let go: the tab that is lit comes to the front.
    fn nav_walk_ends(&mut self) {
        let Some(walk) = self.navigation_state.walk.take() else {
            return;
        };
        let mut chosen = walk.order.get(walk.at).copied();
        if walk.listed {
            // The arrow keys and the mouse move the light as well.
            chosen = self.navigation_state.picker.as_ref().and_then(|picker| {
                let card = picker_ui!(ref self).get::<CommandPaletteView>(picker.widget)?;
                match target_of(picker, card.selected_id()?)? {
                    NavTarget::Tab(id) => Some(*id),
                    _ => None,
                }
            });
            self.nav_close_picker();
        }
        if let Some(id) = chosen {
            self.nav_go(NavTarget::Tab(id));
        }
    }

    /// Shows the list once the keys are held long enough.
    fn nav_walk_tick(&mut self) {
        let Some(walk) = self.navigation_state.walk.as_mut().filter(|w| !w.listed) else {
            return;
        };
        if walk.since.elapsed() < TAB_LIST_AFTER {
            self.ui.request_redraw();
            return;
        }
        walk.listed = true;
        let at = walk.at;
        self.nav_list_tabs(at);
    }

    /// The open tabs whose name or folder has the letters of `query`, in the order of use.
    pub(super) fn nav_tab_rows(&mut self, query: &str, roots: &[PathBuf]) -> Vec<NavRow> {
        // The file in front has its text on screen, and without it would count as changed.
        self.unmount_active_editor();
        let ed = &self.editor;
        let order = ed.tabs_by_use();
        let tabs = order.iter().filter_map(|id| ed.tab_by_id(*id));
        tabs.filter_map(|(_, tab)| {
            let name = tab.name();
            let relative = tab.path().map(|path| relative_to(roots, path));
            let folder = relative.as_deref().map(folder_of).unwrap_or_default();
            let fits = query.is_empty()
                || is_ascii_fuzzy_match(&name, query)
                || is_ascii_fuzzy_match(folder, query);
            let mut detail = folder.to_owned();
            if tab.is_dirty() {
                detail.push_str(if detail.is_empty() {
                    "not saved"
                } else {
                    ", not saved"
                });
            }
            fits.then(|| NavRow {
                text: name.to_string(),
                detail,
                icon: "file",
                target: NavTarget::Tab(tab.id()),
            })
        })
        .collect()
    }

    /// The next list opens in the window at work. One that still fades in the other window is gone at once, since its number
    /// means something else here.
    pub(super) fn list_opens_here(&mut self) {
        if self.list_is_here() {
            return;
        }
        if let Some(old) = self.navigation_state.leaving.take() {
            picker_ui!(self).remove(old);
        }
        self.shell_palette_is_gone();
        self.engine_list_is_here();
    }

    /// The one Spotlight card of files, lines and symbols, with `query` already typed.
    fn nav_open_spotlight(&mut self, picker: NavPicker, query: &str) {
        self.nav_close_picker_inner(false);
        self.shell_close_command_palette();
        self.list_opens_here();
        if let Some(old) = self.navigation_state.leaving.take() {
            picker_ui!(self).remove(old);
        }

        if picker != NavPicker::OpenTabs {
            let roots = self.nav_roots();
            self.nav_ensure_file_index(&roots);
        }

        let previous_focus = picker_ui!(self).focused();
        let (origin, origin_scroll) = self.with_editor(|ed| {
            let origin = ed
                .active_tab()
                .filter(|tab| !tab.is_diff())
                .map(|tab| tab.caret());
            let scroll = ed.active_widget_mut().map(|code| code.scroll_offset());
            (origin, scroll.unwrap_or_default())
        });
        self.mount_active_editor();
        let mut card = CommandPaletteView::new_hosted(picker.placeholder());
        card.set_max_visible(12);
        let widget = picker_ui!(self).add(card);
        picker_ui!(self).set_z(widget, PICKER_Z);
        self.nav_fit_picker(widget);
        picker_ui!(self).set_modal(widget, true);
        picker_ui!(self).set_keyboard_focus(Some(widget));

        let (tx, rx) = mpsc::channel();
        self.navigation_state.picker = Some(PickerState {
            widget,
            previous_focus,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
            targets: Vec::new(),
            origin,
            origin_scroll,
            previewed: false,
            last_selected: None,
            tabs: picker == NavPicker::OpenTabs,
        });
        if let Some(card) = picker_ui!(self).get_mut::<CommandPaletteView>(widget) {
            card.set_query(query);
        }
        self.nav_refresh_picker();
    }

    /// The card is as tall as what it lists.
    fn nav_fit_picker(&mut self, widget: WidgetId) {
        let top = self.shell_frame_insets().top + SPOTLIGHT_GAP;
        let viewport = picker_ui!(self).viewport();
        let Some(card) = picker_ui!(self).get::<CommandPaletteView>(widget) else {
            return;
        };
        let width = SPOTLIGHT_WIDTH.min((viewport.width - 24.0).max(320.0));
        let height = card
            .desired_height()
            .min((viewport.height - top - 16.0).max(160.0));
        picker_ui!(self).set_style(
            widget,
            Style {
                anchor: Origin::Top,
                pivot: Some(Origin::Top),
                position: vec2(0.0, top),
                size: vec2(width, height),
                ..Default::default()
            },
        );
    }

    /// Closes the picker overlay and gives the focus back to what had it.
    pub(super) fn nav_close_picker(&mut self) {
        self.nav_close_picker_inner(true);
    }

    fn nav_close_picker_inner(&mut self, restore_focus: bool) {
        let Some(picker) = self.navigation_state.picker.take() else {
            return;
        };
        if picker.tabs {
            self.navigation_state.walk = None;
        }
        picker.cancel.store(true, Ordering::Relaxed);
        // The keyboard and the pointer are free at once; the card fades and says when it is gone.
        picker_ui!(self).set_modal(picker.widget, false);
        match picker_ui!(self).get_mut::<CommandPaletteView>(picker.widget) {
            Some(card) => {
                card.close();
                if let Some(old) = self.navigation_state.leaving.replace(picker.widget) {
                    picker_ui!(self).remove(old);
                }
            }
            None => {
                picker_ui!(self).remove(picker.widget);
            }
        }
        if picker.previewed {
            if let Some(origin) = picker.origin {
                self.nav_put_back(origin, picker.origin_scroll);
            }
        }
        if restore_focus {
            picker_ui!(self).set_keyboard_focus(picker.previous_focus);
        }
    }

    /// Routes the actions of the picker overlay. Returns `true` when `widget` is the picker.
    pub(super) fn nav_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if !self.list_is_here() {
            return false;
        }
        if self.navigation_state.leaving == Some(widget) {
            if matches!(action, Action::Custom(name) if name == "faded") {
                picker_ui!(self).remove(widget);
                self.navigation_state.leaving = None;
            }
            return true;
        }
        let is_picker = self
            .navigation_state
            .picker
            .as_ref()
            .is_some_and(|picker| picker.widget == widget);
        if !is_picker {
            return false;
        }
        match action {
            Action::Changed => self.nav_refresh_picker(),
            Action::Submitted(id) => {
                let picker = self.navigation_state.picker.as_ref();
                let target = picker.and_then(|picker| target_of(picker, id)).cloned();
                let beside = picker_ui!(self).get::<CommandPaletteView>(widget).is_some_and(CommandPaletteView::goes_beside);
                // The caret goes back to where it was first, so the place left is the one
                // remembered for going back, not the row that was arrowed over.
                self.nav_close_picker();
                if let Some(target) = target
                    && !(beside && self.nav_go_beside(&target))
                {
                    self.nav_go(target);
                }
            }
            Action::Custom(name) if name == "close" || name == "dismiss" => {
                self.nav_close_picker();
            }
            _ => {}
        }
        true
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

    /// Opens what was chosen beside the file in use. `false` when that can't be, as for a text without a file.
    fn nav_go_beside(&mut self, target: &NavTarget) -> bool {
        let (path, at) = match target {
            NavTarget::File { path, line, column } => (Some(path.clone()), line.map(|line| (line, column.unwrap_or(0)))),
            NavTarget::Tab(id) => (self.editor.tab_by_id(*id).and_then(|(_, tab)| Some(tab.path()?.to_owned())), None),
            NavTarget::Line { line, column } => (self.editor.active_path().map(Path::to_owned), Some((*line, *column))),
        };
        let Some(path) = path.filter(|_| !self.mode_covers_workbench()) else { return false };
        self.queue.push(AppAction::OpenBeside { path, at });
        true
    }

    /// Carries out the row that was chosen.
    fn nav_go(&mut self, target: NavTarget) {
        match target {
            NavTarget::File { path, line, column } => {
                self.nav_choose_file(path, line.map(|line| (line, column.unwrap_or(0))));
            }
            NavTarget::Tab(id) => {
                let Some((index, tab)) = self.editor.tab_by_id(id) else {
                    return;
                };
                let path = tab.path().map(Path::to_path_buf);
                if path.is_some_and(|path| self.engine_show_chosen(&path, None)) {
                    return;
                }
                self.select_tab(index);
                self.engine_code_to_front();
            }
            NavTarget::Line { line, column } => {
                self.navigation_state.landing = Some(PendingLanding {
                    landing: Landing::Now,
                    ticks: 0,
                });
                self.with_editor(|ed| ed.go_to_position(line, column));
                self.mount_active_editor();
                self.focus_editor_slot();
                self.engine_code_to_front();
            }
        }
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
        self.nav_poll_picker();
        self.nav_preview_selection();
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

    /// While arrowing through the lines (`:`) or the declarations of the document (`@`) the caret
    /// follows the row that is lit, VS Code's preview. Dismissing the picker puts it back.
    fn nav_preview_selection(&mut self) {
        let Some(picker) = self.navigation_state.picker.as_ref() else {
            return;
        };
        let lit = picker_ui!(ref self)
            .get::<CommandPaletteView>(picker.widget)
            .and_then(CommandPaletteView::selected_id);
        if lit == picker.last_selected.as_deref() {
            return;
        }
        let selected = lit.map(str::to_owned);
        let Some(picker) = self.navigation_state.picker.as_mut() else {
            return;
        };
        picker.last_selected = selected.clone();
        let target = selected.as_deref().and_then(|id| target_of(picker, id));
        let Some(&NavTarget::Line { line, column }) = target else {
            return;
        };
        picker.previewed = true;
        self.nav_move_caret(line, column);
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

    /// The files in the index and the rows of the open picker, for `measure.rs`.
    pub(super) fn nav_measure(&self) -> (Option<usize>, Option<usize>) {
        let state = &self.navigation_state;
        (
            state.files.files.as_ref().map(|files| files.iter().count()),
            state.picker.as_ref().map(|picker| picker.targets.len()),
        )
    }

    /// Whether the rows for the last key press are still being looked for, for `measure.rs`.
    pub(super) fn nav_measure_waits(&self) -> bool {
        let state = &self.navigation_state;
        state
            .picker
            .as_ref()
            .is_some_and(|picker| picker.generation != state.answered)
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

    /// Starts reading the declarations of the indexed files when they are wanted and out of date.
    fn nav_ensure_symbol_index(&mut self) {
        self.navigation_state.symbols.wanted = true;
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
        let cancel = Arc::new(AtomicBool::new(false));
        index.cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        index.building = Some(rx);
        let wake = self.tools.debug.waker();
        run_in_background(move || {
            index_symbols_in_parts(&files, Some(&*cancel), |part| {
                let _ = tx.send(Some(part));
            });
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(None);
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
        self.nav_ensure_symbol_index();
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
            self.nav_ensure_symbol_index();
        }

        let symbols = &mut self.navigation_state.symbols;
        changed |= symbols.poll();

        if changed && self.nav_lists_an_index() {
            self.nav_refresh_picker();
        }
    }

    /// Whether the rows of the picker come from an index. The open tabs, the lines (`:`) and the
    /// declarations of the document (`@`) do not, and the row chosen among them must stay chosen
    /// when an index is ready.
    fn nav_lists_an_index(&self) -> bool {
        let picker = self.navigation_state.picker.as_ref();
        picker.is_some_and(|picker| {
            let card = picker_ui!(ref self).get::<CommandPaletteView>(picker.widget);
            let of_the_document =
                |card: &CommandPaletteView| card.query().trim_start().starts_with([':', '@']);
            !picker.tabs && !card.is_some_and(of_the_document)
        })
    }

    fn nav_poll_picker(&mut self) {
        let Some(picker) = self.navigation_state.picker.as_mut() else {
            return;
        };
        let mut latest = None;
        while let Ok(batch) = picker.rx.try_recv() {
            if batch.generation == picker.generation {
                latest = Some(batch);
            }
        }
        if let Some(batch) = latest {
            let generation = batch.generation;
            self.nav_apply_rows(generation, batch.rows, batch.hint);
        }
    }

    // ----- picker rows -----------------------------------------------------------------------

    /// Decides the rows from the text typed so far.
    fn nav_refresh_picker(&mut self) {
        let Some(picker) = self.navigation_state.picker.as_mut() else {
            return;
        };
        let (widget, tabs) = (picker.widget, picker.tabs);
        picker.cancel.store(true, Ordering::Relaxed);
        picker.cancel = Arc::new(AtomicBool::new(false));
        picker.generation += 1;
        let generation = picker.generation;
        let cancel = picker.cancel.clone();
        let tx = picker.tx.clone();

        let Some(typed) = picker_ui!(ref self)
            .get::<CommandPaletteView>(widget)
            .map(|card| card.query().to_owned())
        else {
            self.nav_close_picker();
            return;
        };

        if tabs {
            let rows = self.nav_tab_rows(typed.trim(), &self.nav_roots());
            self.mount_active_editor();
            let hint = counted(rows.len(), "open tab");
            self.nav_apply_rows(generation, rows, hint);
            return;
        }

        // `>` is the command palette's, handed over the way quick open does.
        if typed.trim_start().starts_with('>') {
            self.nav_close_picker();
            let wanted = typed
                .trim_start()
                .trim_start_matches('>')
                .trim_start()
                .to_owned();
            self.shell_open_command_palette(&wanted);
            return;
        }

        let roots = self.nav_roots();
        self.nav_ensure_file_index(&roots);
        let place = where_label(&roots);

        let trimmed = typed.trim_start();
        if let Some(rest) = trimmed.strip_prefix(':') {
            let (rows, hint) = self.nav_line_rows(rest);
            self.nav_apply_rows(generation, rows, hint);
        } else if let Some(rest) = trimmed.strip_prefix('@') {
            let (rows, hint) = self.nav_outline_rows(rest, &roots);
            let around = rest.trim().is_empty().then(|| self.nav_row_around(&rows));
            self.nav_apply_rows(generation, rows, hint);
            if let Some(row) = around {
                self.nav_light_quietly(row);
            }
        } else if let Some(rest) = trimmed.strip_prefix('#') {
            self.nav_symbol_job(rest.to_owned(), &roots, place, generation, cancel, tx);
        } else {
            let QuickOpenMode::Files {
                query,
                line,
                column,
            } = parse_quick_open_query(&typed)
            else {
                return;
            };
            self.nav_file_job(query, line, column, place, generation, cancel, tx);
        }
    }

    /// Whether the picker does not list yet what was typed: its job runs, or it found nothing in an
    /// index that is still being read.
    pub(super) fn nav_list_due(&self) -> bool {
        let state = &self.navigation_state;
        state.picker.as_ref().is_some_and(|picker| {
            let card = picker_ui!(ref self).get::<CommandPaletteView>(picker.widget);
            let symbols = card.is_some_and(|card| card.query().trim_start().starts_with('#'));
            let none_yet =
                || state.files.building.is_some() || symbols && state.symbols.building.is_some();
            picker.generation != state.answered
                || picker.targets.is_empty() && none_yet()
                // The one that is meant may be among those that still come.
                || symbols && state.symbols.first_ones_come()
        })
    }

    #[cfg(test)]
    pub(super) fn nav_picker_hint(&self) -> Option<String> {
        let picker = self.navigation_state.picker.as_ref()?;
        let card = picker_ui!(ref self).get::<CommandPaletteView>(picker.widget)?;
        Some(card.hint().to_owned())
    }

    #[cfg(test)]
    pub(super) fn nav_picker_query(&self) -> Option<String> {
        let picker = self.navigation_state.picker.as_ref()?;
        let card = picker_ui!(ref self).get::<CommandPaletteView>(picker.widget)?;
        Some(card.query().to_owned())
    }

    #[cfg(test)]
    pub(super) fn nav_picker_type(&mut self, query: &str) {
        let picker = self.navigation_state.picker.as_ref().expect("a picker");
        let card = picker_ui!(self).get_mut::<CommandPaletteView>(picker.widget);
        card.expect("its card").set_query(query);
    }

    /// Lets the answers of the picker's jobs come from nowhere, like a disk that does not answer.
    #[cfg(test)]
    pub(super) fn nav_hold_the_list_back(&mut self, hold: bool) {
        let state = &mut self.navigation_state;
        let Some(picker) = state.picker.as_mut() else {
            return;
        };
        if hold {
            picker.generation += 1;
            picker.cancel.store(true, Ordering::Relaxed);
            // An index that is read to its end meanwhile would look for the rows again.
            state.files.building = None;
            state.symbols.building = None;
        } else {
            self.nav_refresh_picker();
        }
    }

    /// Lets the index of the files stay unread for as long as what this gives is kept.
    #[cfg(test)]
    pub(super) fn nav_read_files_slowly(&mut self) -> impl Sized + use<> {
        let (kept, rx) = mpsc::channel();
        let (roots, rules) = (self.nav_roots(), self.nav_exclude_rules());
        let index = &mut self.navigation_state.files;
        (index.roots, index.rules, index.dirty) = (roots, rules, false);
        index.files = None;
        index.building = Some(rx);
        kept
    }

    /// Lets the index of the files be ready in the next frame, with no file in it.
    #[cfg(test)]
    pub(super) fn nav_files_are_ready(&mut self) {
        let index = &mut self.navigation_state.files;
        let (tx, rx) = mpsc::channel();
        tx.send((index.generation, FileArena::default()))
            .expect("an index that waits");
        index.building = Some(rx);
    }

    /// Whether the files are read, and with them what the declarations are read from.
    #[cfg(test)]
    pub(super) fn nav_files_read(&self) -> bool {
        self.navigation_state.files.files.is_some()
    }

    /// The files the listed rows lead to.
    #[cfg(test)]
    pub(super) fn nav_listed(&self) -> Vec<&std::path::Path> {
        let picker = self.navigation_state.picker.as_ref();
        let targets = picker.into_iter().flat_map(|picker| &picker.targets);
        let path = |target| match target {
            &NavTarget::File { ref path, .. } => Some(path.as_path()),
            _ => None,
        };
        targets.filter_map(path).collect()
    }

    /// Lets the declarations come as this is given them, for the first time.
    #[cfg(test)]
    pub(super) fn nav_give_symbols(&mut self) -> mpsc::Sender<Option<Vec<SymbolEntry>>> {
        let (tx, rx) = mpsc::channel();
        self.navigation_state.symbols = SymbolIndex {
            building: Some(rx),
            files_epoch: Some(self.navigation_state.files.epoch),
            wanted: true,
            ..SymbolIndex::default()
        };
        tx
    }

    /// Says beneath the list that the choice is known and what it is chosen from is not.
    pub(super) fn nav_say_it_searches(&mut self) {
        let Some(picker) = self.navigation_state.picker.as_ref() else {
            return;
        };
        let widget = picker.widget;
        let said = |card: &CommandPaletteView| card.hint() == STILL_SEARCHING;
        if picker_ui!(self).get(widget).is_some_and(said) {
            return;
        }
        if let Some(card) = picker_ui!(self).get_mut::<CommandPaletteView>(widget) {
            card.set_hint(STILL_SEARCHING);
        }
    }

    fn nav_apply_rows(&mut self, generation: u64, rows: Vec<NavRow>, hint: String) {
        let Some(picker) = self.navigation_state.picker.as_mut() else {
            return;
        };
        if picker.generation != generation {
            return;
        }
        let widget = picker.widget;
        let choices: Vec<Choice> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| row_choice(index, row))
            .collect();
        picker.targets = rows.into_iter().map(|row| row.target).collect();
        picker.last_selected = None;
        if let Some(card) = picker_ui!(self).get_mut::<CommandPaletteView>(widget) {
            card.set_rows(choices, hint);
        }
        self.nav_fit_picker(widget);
        self.navigation_state.answered = generation;
    }

    /// The declaration the caret was in when the picker opened.
    fn nav_row_around(&self, rows: &[NavRow]) -> usize {
        let origin = self.navigation_state.picker.as_ref().and_then(|p| p.origin);
        let caret = origin.map_or(0, |at| at.line);
        rows.iter()
            .rposition(|row| matches!(row.target, NavTarget::Line { line, .. } if line <= caret))
            .unwrap_or(0)
    }

    /// Lights a row without going there: nobody has chosen anything yet, and the text stays where
    /// it was read.
    fn nav_light_quietly(&mut self, row: usize) {
        let Some(picker) = self.navigation_state.picker.as_mut() else {
            return;
        };
        if let Some(card) = picker_ui!(self).get_mut::<CommandPaletteView>(picker.widget) {
            card.move_selection(row as isize);
            picker.last_selected = card.selected_id().map(str::to_owned);
        }
        // The rows looked at before the text was taken out again are left as well.
        if picker.previewed
            && let Some(origin) = picker.origin
        {
            picker.previewed = false;
            let scroll = picker.origin_scroll;
            self.nav_put_back(origin, scroll);
        }
    }

    /// `:` rows, from the active document.
    fn nav_line_rows(&mut self, rest: &str) -> (Vec<NavRow>, String) {
        let found = self.with_editor(|ed| {
            let tab = ed.active_tab()?;
            let name = tab
                .path()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| tab.name().to_owned());
            let caret = tab.caret();
            let lines = tab.document().lines();
            let mut rows = line_rows(lines, rest);
            if rest.trim().is_empty() {
                // One row, where the caret is, until a number or some text is typed.
                if let Some(text) = lines.get(caret.line) {
                    rows.push(NavRow {
                        text: format!("Line {} of {}", caret.line + 1, lines.len()),
                        detail: shorten(text, 90),
                        icon: "line",
                        target: NavTarget::Line {
                            line: caret.line,
                            column: caret.column,
                        },
                    });
                }
            }
            Some((name, lines.len(), rows))
        });
        self.mount_active_editor();
        match found {
            Some((name, count, rows)) => (
                rows,
                format!("{name} has {}. Enter a line number.", counted(count, "line")),
            ),
            None => (Vec::new(), "Open a file to go to a line in it.".to_owned()),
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

    /// `@` rows, from the active document.
    pub(super) fn nav_outline_rows(
        &mut self,
        rest: &str,
        roots: &[PathBuf],
    ) -> (Vec<NavRow>, String) {
        let outline = self
            .nav_outlines(roots)
            .into_iter()
            .find(|outline| outline.active)
            .map(|outline| outline.symbols);
        let Some(symbols) = outline else {
            return (
                Vec::new(),
                "Open a file to go to a symbol in it.".to_owned(),
            );
        };
        let query = rest.trim();
        let rows = if query.is_empty() {
            symbols
                .iter()
                .take(OUTLINE_ROWS_MOST)
                .map(|entry| {
                    let mut row = symbol_row(
                        &QuickOpenSymbol {
                            entry: entry.clone(),
                            score: 0,
                            match_indices: Vec::new(),
                        },
                        false,
                    );
                    // What is declared inside something is indented under it, the outline's depth.
                    if !entry.container.is_empty() {
                        row.text.insert_str(0, "  ");
                    }
                    row
                })
                .collect()
        } else {
            rank_symbols(&symbols, query, GO_TO_ALL_MOST, None)
                .iter()
                .map(|found| symbol_row(found, false))
                .collect()
        };
        (
            rows,
            format!("{} in this file", counted(symbols.len(), "symbol")),
        )
    }

    /// Files of the workspace for what is typed (`file:line:col` goes to that place).
    #[allow(clippy::too_many_arguments)]
    fn nav_file_job(
        &mut self,
        query: String,
        line: Option<usize>,
        column: Option<usize>,
        place: String,
        generation: u64,
        cancel: Arc<AtomicBool>,
        tx: Sender<PickerBatch>,
    ) {
        let recent = self.nav_recent_paths();
        let roots = self.navigation_state.files.roots.clone();
        if query.is_empty() && line.is_none() {
            let rows = self.nav_recent_rows(&roots, &recent);
            if !rows.is_empty() {
                self.nav_apply_rows(
                    generation,
                    rows,
                    "Recent files   \u{b7}   > commands   @ symbols   : line   # workspace"
                        .to_owned(),
                );
                return;
            }
        }
        let files = self
            .navigation_state
            .files
            .files
            .clone()
            .filter(|files| !files.is_empty());
        let Some(files) = files else {
            // Still being read, or nothing to read: what is open and visited recently, the way
            // quick open's cold start is (`SeedQuickOpenChoices`).
            let reading = self.navigation_state.files.building.is_some();
            let rows = self.nav_seed_rows(&roots, &recent, &query, line, column);
            let hint = if reading {
                format!("Indexing files in {place}...")
            } else {
                "Open a folder to go to its files".to_owned()
            };
            self.nav_apply_rows(generation, rows, hint);
            return;
        };
        let hint = format!(
            "{} in {place}   \u{b7}   > commands   @ symbols   : line   # workspace",
            counted(files.len(), "file")
        );
        let recency = recency_weights(&recent);
        run_in_background(move || {
            let found =
                filter_indexed_files(&files, &query, &recency, GO_TO_ALL_MOST, Some(&*cancel));
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let rows = found
                .into_iter()
                .map(|file| NavRow {
                    detail: folder_of(&file.relative).to_owned(),
                    text: file.file_name,
                    icon: "file",
                    target: NavTarget::File {
                        path: file.path,
                        line,
                        column: line.and(column),
                    },
                })
                .collect();
            let _ = tx.send(PickerBatch {
                generation,
                rows,
                hint,
            });
        });
    }

    /// What Spotlight shows before anything is typed: the files used last, without the one
    /// already on screen.
    fn nav_recent_rows(&self, roots: &[PathBuf], recent: &[PathBuf]) -> Vec<NavRow> {
        let active = self.editor.active_path().map(normalize_path_key);
        recent
            .iter()
            .filter(|path| Some(normalize_path_key(path)) != active && path.is_file())
            .take(SEED_RECENT_MOST)
            .map(|path| {
                let relative = relative_to(roots, path);
                NavRow {
                    detail: folder_of(&relative).to_owned(),
                    text: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| relative.clone()),
                    icon: "file",
                    target: NavTarget::File {
                        path: path.clone(),
                        line: None,
                        column: None,
                    },
                }
            })
            .collect()
    }

    /// The open and recently visited files of `roots` that match `query`.
    fn nav_seed_rows(
        &self,
        roots: &[PathBuf],
        recent: &[PathBuf],
        query: &str,
        line: Option<usize>,
        column: Option<usize>,
    ) -> Vec<NavRow> {
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        let open = self.editor.open_paths();
        let mut from_recent = 0usize;
        for (is_recent, path) in open
            .iter()
            .map(|p| (false, p))
            .chain(recent.iter().map(|p| (true, p)))
        {
            if is_recent && (from_recent >= SEED_RECENT_MOST || !is_under(path, roots)) {
                continue;
            }
            if !seen.insert(normalize_path_key(path)) {
                continue;
            }
            let relative = relative_to(roots, path);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| relative.clone());
            if !query.is_empty()
                && !is_ascii_fuzzy_match(&name, query)
                && !is_ascii_fuzzy_match(&relative, query)
            {
                continue;
            }
            if is_recent {
                from_recent += 1;
            }
            rows.push(NavRow {
                detail: folder_of(&relative).to_owned(),
                text: name,
                icon: "file",
                target: NavTarget::File {
                    path: path.clone(),
                    line,
                    column: line.and(column),
                },
            });
        }
        rows
    }

    /// `#` rows: the declarations of the workspace, with the open documents read as they are now.
    fn nav_symbol_job(
        &mut self,
        query: String,
        roots: &[PathBuf],
        place: String,
        generation: u64,
        cancel: Arc<AtomicBool>,
        tx: Sender<PickerBatch>,
    ) {
        self.nav_ensure_symbol_index();
        let live: Vec<Arc<Vec<SymbolEntry>>> = self
            .nav_outlines(roots)
            .into_iter()
            .filter(|outline| outline.on_disk)
            .map(|outline| outline.symbols)
            .collect();
        let open_keys: HashSet<String> = self
            .editor
            .open_paths()
            .iter()
            .map(|path| normalize_path_key(path))
            .collect();
        let symbols = self.navigation_state.symbols.known().to_vec();
        let building = self.navigation_state.files.files.is_none()
            || self.navigation_state.symbols.building.is_some()
            || self.navigation_state.symbols.files_epoch != Some(self.navigation_state.files.epoch);
        let hint = if roots.is_empty() {
            "Open a folder to search its declarations".to_owned()
        } else if building {
            format!("Indexing declarations in {place}...")
        } else {
            format!("Search declarations in {place} by name, initials or Container.Name")
        };

        run_in_background(move || {
            let limit = GO_TO_ALL_MOST;
            let mut found: Vec<QuickOpenSymbol> = Vec::new();
            for outline in &live {
                found.extend(go_to_all(outline, &query, limit, Some(&*cancel)));
            }
            for index in &symbols {
                // Declarations of files that are open are taken from the open document, which may
                // have been edited since they were read.
                let wanted = limit + open_keys.len().min(64);
                for hit in go_to_all(index, &query, wanted, Some(&*cancel)) {
                    if !open_keys.contains(&normalize_path_key(&hit.entry.path)) {
                        found.push(hit);
                    }
                }
            }
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            found.sort_by(compare_go_to_all);
            found.truncate(limit);
            let rows = found.iter().map(|hit| symbol_row(hit, true)).collect();
            let _ = tx.send(PickerBatch {
                generation,
                rows,
                hint,
            });
        });
    }

    // ----- Find / Replace in Files -----------------------------------------------------------

    /// Shows the search view and puts the text cursor in its query (`Ctrl+Shift+F`) or replace
    /// (`Ctrl+Shift+H`) box, the query seeded from a one-line selection in the editor.
    pub(super) fn nav_show_search(&mut self, replace: bool) {
        let selection = self.with_editor(|ed| {
            if !ed.has_selection() {
                return None;
            }
            let text = ed.selected_text();
            (!text.is_empty() && !text.contains('\n') && !text.contains('\r')).then_some(text)
        });
        self.mount_active_editor();

        self.sidebar_view = SidebarView::Search;
        self.sidebar_visible = true;
        self.dock.set_tool_panel_visible(SIDEBAR_ID, true);
        self.sync_sidebar_visibility();

        let panel_id = self.search_panel;
        self.with_sidebar_ui(|ui| {
            if let Some(panel) = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id)) {
                if let Some(text) = &selection {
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
            let bounds = ui.bounds(panel?).unwrap_or(Rect::ZERO);
            Some(ui.get_mut::<SearchPanel>(panel?)?.step(forward, bounds))
        });
        if goes.flatten() != Some(true) {
            self.set_status("There are no search results to go through.", false);
        }
    }

    /// Per-frame search view upkeep: ticks the panel with the open buffers, queues the actions it
    /// emits (opening results) and runs a confirmed Replace All.
    pub(super) fn nav_poll_search(&mut self, dt: f32) {
        let panel_id = self.search_panel;
        // Nearly every frame: no search is asked for, running or shown for the first time.
        let stamp = self.navigation_state.scan_stamp;
        let idle = self
            .with_sidebar_ui(|ui| {
                panel_id
                    .and_then(|id| ui.get::<SearchPanel>(id))
                    .map_or(stamp.is_none(), |panel| {
                        !panel.wants_tick() && panel.state().scan_started_at() == stamp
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
            panel.tick(dt, &roots, &buffers);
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
            self.nav_replace_all_confirmed(&roots);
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
    fn nav_replace_all_confirmed(&mut self, roots: &[PathBuf]) {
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

        let mut actions = Vec::new();
        self.with_sidebar_ui(|ui| {
            let panel = panel_id.and_then(|id| ui.get_mut::<SearchPanel>(id))?;
            panel.state_mut().confirm_replace_all_checked(
                stale,
                |path| {
                    open.get(&normalize_path_key(path))
                        .map(|tab| tab.text.clone())
                },
                |path, text| rewrites.push((path.to_path_buf(), text)),
            );
            actions = panel.drain_actions();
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
        let roots = roots.to_vec();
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
                let query = app
                    .ui
                    .get::<CommandPaletteView>(widget)
                    .expect("picker")
                    .query();
                assert_eq!(query, format!(":{typed}"), "round {round}");
                app.nav_close_picker();
                // Every other time the focus is taken away in between, as a click elsewhere does.
                if round % 2 == 1 {
                    app.ui.set_keyboard_focus(None);
                }
            }
        }
    }
}
