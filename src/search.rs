//! Hex Find & Replace across the active editor and workspace files.
//!
//! Direct Rust port of C# `Hex.Core/Search/*` and `Hex.Dawn/Code/DawnScene.Search*.cs`.
//! Exposes pure headless models ([`SearchState`], [`EditorFindState`]), cancellable workspace
//! scanning ([`SearchRunner`], [`search_workspace`]), targeted BOM/encoding-preserving replacement
//! ([`replace_in`]), and a self-contained [`SearchPanel`] widget implementing `horizon_ui::Widget`.
//!
//! Actual editor buffer ownership stays with the editor owner: open-buffer searches read snapshots
//! passed in, and replacements delegate open files to caller callbacks or return explicit
//! [`EditorEdit`] operations.

mod engine;
mod find_bar;
mod glob;
mod quick_open;
mod script_symbols;

pub use engine::{
    FileGroup, MAX_READ_BYTES, MOST_FOUND, OpenText, ReplacedFile, SearchOutcome, SearchResult, SearchRunner, SearchSaid,
    WalkedFile, all_matches, all_matches_into, build_regex, describe_options, first_match,
    group_results, in_text_or_comment, is_text_file, is_whole_word, is_word_char,
    normalize_path_key, relative_to, replace_in, replace_in_file, replace_in_text,
    replacement_text, search_workspace, walk_quick_open_files, walk_text_files,
};
pub use find_bar::{FindBar, FindBarField};
pub use glob::{Excludes, Glob, IgnoreFile, Scope, USUAL_FILES_EXCLUDE, USUAL_SEARCH_EXCLUDE};
pub use horizon_text::{FindOptions, TextMatch};
pub use quick_open::{
    FileArena, GO_TO_ALL_MOST, IndexedFile, QuickOpenFile, QuickOpenMode, QuickOpenSymbol,
    SYMBOL_INDEX_MAX_BYTES, SYMBOL_INDEX_MAX_SYMBOLS, SymbolEntry, SymbolKind, compare_go_to_all,
    extract_document_symbols, filter_files, filter_indexed_files, filter_symbols,
    filter_symbols_cancellable, first_document_symbols, fuzzy_score, go_to_all, has_symbol_outline,
    index_files, index_symbols_in_parts, index_workspace_symbols, loose_score, name_score,
    parse_quick_open_query, recency_weights, split_container,
};

use crate::bridge::{ActionQueue, AppAction, DocumentLocation};
use glam::Vec2;
use horizon::ui::controls::ListRow;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font, TextOptions};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::commands::CaretReach;
use horizon_ui::recalled::{self, Recall, Recalled};
use horizon_ui::{Action, Cursor, EventCtx, Paint, SidebarHeader, Widget};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The command the "Open in Multibuffer" button asks the host for (C# `OpenSearchMultibuffer`).
pub const OPEN_MULTIBUFFER_COMMAND: &str = "search.open_multibuffer";

/// Debounce wait before triggering Find in Files while typing (`DawnScene.SEARCH_WAIT`).
pub const SEARCH_DEBOUNCE_SECS: f32 = 0.25;

/// Single explicit replacement edit instruction returned by [`EditorFindState`] so the editor
/// owner keeps full ownership of its document buffer and undo stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorEdit {
    /// 0-based line index.
    pub line: usize,
    /// 0-based UTF-8 byte column.
    pub column: usize,
    /// Length in UTF-8 bytes of the matched slice to replace.
    pub length: usize,
    /// Replacement text (with regex groups already expanded when `options.regex` is enabled).
    pub replacement: String,
}

/// Headless single-file Find/Replace model (`Ctrl+F` / `Ctrl+H`) keeping buffer ownership with
/// the editor owner.
#[derive(Clone, Debug, Default)]
pub struct EditorFindState {
    pub open: bool,
    pub replace_open: bool,
    pub query: String,
    pub replace_text: String,
    pub options: FindOptions,
    pub matches: Vec<TextMatch>,
    pub current: Option<usize>,
    pub error: Option<String>,
}

impl EditorFindState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_find(&mut self, replace: bool, seed: Option<&str>) {
        self.open = true;
        if replace {
            self.replace_open = true;
        }
        if let Some(text) = seed
            && !text.is_empty()
            && !text.contains('\n')
        {
            self.query = if self.options.regex {
                regex::escape(text)
            } else {
                text.to_owned()
            };
        }
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Recomputes all matches in `lines` without mutating the editor buffer.
    pub fn refresh(&mut self, lines: &[String]) {
        self.matches.clear();
        self.error = None;
        if self.query.is_empty() {
            self.current = None;
            return;
        }
        let compiled = if self.options.regex {
            match build_regex(&self.query, self.options) {
                Ok(re) => Some(re),
                Err(err) => {
                    self.error = Some(err);
                    self.current = None;
                    return;
                }
            }
        } else {
            None
        };

        let mut line_hits = Vec::new();
        for (line_idx, text) in lines.iter().enumerate() {
            all_matches_into(
                text,
                &self.query,
                self.options,
                compiled.as_ref(),
                &mut line_hits,
            );
            for &(col, len) in &line_hits {
                self.matches.push(TextMatch {
                    line: line_idx,
                    column: col,
                    length: len,
                });
            }
        }
        self.current = if self.matches.is_empty() {
            None
        } else {
            Some(self.current.unwrap_or(0).min(self.matches.len() - 1))
        };
    }

    /// Advances to the next match (wrapping around) and returns it.
    pub fn find_next(&mut self) -> Option<TextMatch> {
        if self.matches.is_empty() {
            self.current = None;
            return None;
        }
        let next = match self.current {
            Some(idx) => (idx + 1) % self.matches.len(),
            None => 0,
        };
        self.current = Some(next);
        Some(self.matches[next])
    }

    /// Moves to the previous match (wrapping around) and returns it.
    pub fn find_prev(&mut self) -> Option<TextMatch> {
        if self.matches.is_empty() {
            self.current = None;
            return None;
        }
        let prev = match self.current {
            Some(0) | None => self.matches.len() - 1,
            Some(idx) => idx - 1,
        };
        self.current = Some(prev);
        Some(self.matches[prev])
    }

    /// Returns the explicit edit for the active match, or `None` if no valid match is selected.
    pub fn compute_replace_current(&self, lines: &[String]) -> Option<EditorEdit> {
        let idx = self.current?;
        let m = *self.matches.get(idx)?;
        let line = lines.get(m.line)?;
        let compiled = if self.options.regex {
            build_regex(&self.query, self.options).ok()
        } else {
            None
        };
        let replacement = replacement_text(
            line,
            m.column,
            m.length,
            &self.replace_text,
            compiled.as_ref(),
            self.options,
        );
        Some(EditorEdit {
            line: m.line,
            column: m.column,
            length: m.length,
            replacement,
        })
    }

    /// Returns explicit edits for all matches in reverse document order so sequential application
    /// preserves earlier offsets.
    pub fn compute_replace_all(&self, lines: &[String]) -> Vec<EditorEdit> {
        if self.query.is_empty() || self.matches.is_empty() {
            return Vec::new();
        }
        let compiled = if self.options.regex {
            match build_regex(&self.query, self.options) {
                Ok(re) => Some(re),
                Err(_) => return Vec::new(),
            }
        } else {
            None
        };
        let mut edits = Vec::with_capacity(self.matches.len());
        for m in self.matches.iter().rev() {
            if let Some(line) = lines.get(m.line) {
                let replacement = replacement_text(
                    line,
                    m.column,
                    m.length,
                    &self.replace_text,
                    compiled.as_ref(),
                    self.options,
                );
                edits.push(EditorEdit {
                    line: m.line,
                    column: m.column,
                    length: m.length,
                    replacement,
                });
            }
        }
        edits
    }

    /// Concise status string (`"1 of 5"`, `"No results"`, or regex error).
    pub fn status_label(&self) -> String {
        if let Some(err) = &self.error {
            return format!("Invalid regex: {err}");
        }
        if self.query.is_empty() {
            return String::new();
        }
        match (self.current, self.matches.len()) {
            (_, 0) => "No results".to_owned(),
            (Some(idx), total) => format!("{} of {total}", idx + 1),
            (None, total) => format!("{total} results"),
        }
    }
}

/// Summary of an explicit confirmation prompt before Replace All writes edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceConfirmation {
    pub match_count: usize,
    pub file_count: usize,
    pub replacement: String,
}

/// `1 match` / `N matches` (`search.match_one`, `search.match_many`).
fn matches_said(count: usize) -> String {
    if count == 1 {
        "1 match".to_owned()
    } else {
        format!("{count} matches")
    }
}

/// `1 file` / `N files`.
fn files_said(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}

/// A place said the way a person would, a folder by its name (`DawnScene.WhereLabel`).
fn where_label(roots: &[PathBuf]) -> String {
    match roots {
        [] => "the workspace".to_owned(),
        [one] => one
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| one.display().to_string()),
        many => format!("the workspace ({})", folders_said(many.len())),
    }
}

fn folders_said(count: usize) -> String {
    if count == 1 {
        "1 folder".to_owned()
    } else {
        format!("{count} folders")
    }
}

impl ReplaceConfirmation {
    /// The question Replace All asks (`search.replace_ask`).
    pub fn question(&self) -> String {
        format!(
            "Replace {} in {} with '{}'? Open files will remain unsaved; closed files will be saved immediately.",
            matches_said(self.match_count),
            files_said(self.file_count),
            self.replacement
        )
    }
}

/// What the line under the boxes says before anything was looked for (`search.hint`).
pub const SEARCH_HINT: &str =
    "Search workspace files. Find All References (Shift+F12) also displays results here.";

/// How many matches are listed while a search still goes on. Each frame that brings some lists them all anew.
const MOST_ARRIVING: usize = 2_000;

/// Headless workspace Find & Replace controller matching C# `DawnScene.SearchView` and
/// `DawnScene.SearchReplace`.
///
/// Cheap and side-effect-free on construction (`Default` allocates no background threads or I/O).
#[derive(Debug)]
pub struct SearchState {
    query: String,
    replace_text: String,
    include_glob: String,
    exclude_glob: String,
    /// Whether only the files that are open in tabs are searched.
    only_open: bool,
    options: FindOptions,
    replace_expanded: bool,
    scope_expanded: bool,
    excludes: Excludes,
    debounce_remaining: Option<f32>,
    runner: SearchRunner,
    results: Vec<SearchResult>,
    /// What the running search has found by the place of its file. Empty before it found anything, while the results
    /// of the last one are still listed.
    arriving: BTreeMap<usize, Vec<SearchResult>>,
    /// The matches and files somebody took out since the search began. It still tells of them.
    dismissed: HashSet<(String, Option<(usize, usize)>)>,
    groups: Vec<FileGroup>,
    collapsed_keys: HashSet<String>,
    selected_index: Option<usize>,
    error: Option<String>,
    truncated: bool,
    files_scanned: usize,
    last_search: Option<(String, FindOptions)>,
    /// The regex `last_search` was made with, kept so the rows' replace preview builds none per frame.
    last_regex: Option<regex::Regex>,
    /// Where the running or last search looked, said for the message under the boxes.
    where_label: String,
    /// When the scan behind the listed results began; files changed on disk after this are stale.
    scan_started_at: Option<SystemTime>,
    pending_confirm: Option<ReplaceConfirmation>,
    actions: ActionQueue,
}

impl Default for SearchState {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            replace_text: String::new(),
            include_glob: String::new(),
            exclude_glob: String::new(),
            only_open: false,
            options: FindOptions::default(),
            replace_expanded: false,
            scope_expanded: false,
            excludes: Excludes::usual(),
            debounce_remaining: None,
            runner: SearchRunner::new(),
            results: Vec::new(),
            arriving: BTreeMap::new(),
            dismissed: HashSet::new(),
            groups: Vec::new(),
            collapsed_keys: HashSet::new(),
            selected_index: None,
            error: None,
            truncated: false,
            files_scanned: 0,
            last_search: None,
            last_regex: None,
            where_label: String::new(),
            scan_started_at: None,
            pending_confirm: None,
            actions: ActionQueue::new(),
        }
    }

    // --- Accessors ---

    /// When the scan whose results are listed (or still running) began. `None` before the first
    /// search and after a search with an empty query.
    pub fn scan_started_at(&self) -> Option<SystemTime> {
        self.scan_started_at
    }

    /// Whether the listed results come from a finished scan that can still be replaced.
    pub fn can_replace(&self) -> bool {
        self.last_search.is_some() && !self.results.is_empty() && !self.is_scanning()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn replace_text(&self) -> &str {
        &self.replace_text
    }

    pub fn include_glob(&self) -> &str {
        &self.include_glob
    }

    pub fn exclude_glob(&self) -> &str {
        &self.exclude_glob
    }

    /// Whether only the files that are open in tabs are searched.
    pub fn only_open(&self) -> bool {
        self.only_open
    }

    pub fn options(&self) -> FindOptions {
        self.options
    }

    pub fn replace_expanded(&self) -> bool {
        self.replace_expanded
    }

    pub fn scope_expanded(&self) -> bool {
        self.scope_expanded
    }

    pub fn is_scanning(&self) -> bool {
        self.runner.is_running()
    }

    pub fn results(&self) -> &[SearchResult] {
        &self.results
    }

    pub fn groups(&self) -> &[FileGroup] {
        &self.groups
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected_index
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn files_scanned(&self) -> usize {
        self.files_scanned
    }

    pub fn pending_confirmation(&self) -> Option<&ReplaceConfirmation> {
        self.pending_confirm.as_ref()
    }

    pub fn file_count(&self) -> usize {
        self.groups.len()
    }

    pub fn drain_actions(&mut self) -> Vec<AppAction> {
        self.actions.drain().collect()
    }

    /// Whether [`Self::drain_actions`] has anything to give.
    #[must_use]
    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    // --- Configuration & toggles ---

    /// Replaces the `files.exclude` / `search.exclude` / ignore-file rules the walks use.
    ///
    /// Equal rules change nothing (running scans and listed results stay). Different rules cancel
    /// the running scan and drop the listed rows, which were found under the old rules; when a
    /// search had been run (or was running) it is started again after the usual debounce.
    pub fn set_excludes(&mut self, excludes: Excludes) {
        if self.excludes == excludes {
            return;
        }
        self.excludes = excludes;
        let searched = self.last_search.is_some() || self.runner.is_running();
        self.runner.cancel();
        self.pending_confirm = None;
        self.results.clear();
        self.groups.clear();
        self.selected_index = None;
        self.error = None;
        self.truncated = false;
        self.files_scanned = 0;
        self.last_search = None;
        self.last_regex = None;
        self.scan_started_at = None;
        self.debounce_remaining = if searched && !self.query.is_empty() {
            Some(SEARCH_DEBOUNCE_SECS)
        } else {
            self.debounce_remaining
        };
    }

    /// The rules the next search walk uses.
    pub fn excludes(&self) -> &Excludes {
        &self.excludes
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        let next = query.into();
        if self.query != next {
            self.query = next;
            self.pending_confirm = None;
            self.debounce_remaining = Some(SEARCH_DEBOUNCE_SECS);
        }
    }

    pub fn set_replace_text(&mut self, text: impl Into<String>) {
        self.replace_text = text.into();
        self.pending_confirm = None;
    }

    pub fn set_include_glob(&mut self, glob: impl Into<String>) {
        let next = glob.into();
        if self.include_glob != next {
            self.include_glob = next;
            self.debounce_remaining = Some(SEARCH_DEBOUNCE_SECS);
        }
    }

    pub fn set_exclude_glob(&mut self, glob: impl Into<String>) {
        let next = glob.into();
        if self.exclude_glob != next {
            self.exclude_glob = next;
            self.debounce_remaining = Some(SEARCH_DEBOUNCE_SECS);
        }
    }

    /// Seeds the query from a single-line editor selection, escaping regex metacharacters when
    /// regex mode is active (`DawnScene.SearchView.cs:148`). Returns `true` if the query changed.
    pub fn seed_from_selection(&mut self, selection: &str) -> bool {
        if selection.is_empty() || selection.contains('\n') {
            return false;
        }
        let seed = if self.options.regex {
            regex::escape(selection)
        } else {
            selection.to_owned()
        };
        if seed == self.query {
            return false;
        }
        self.query = seed;
        self.pending_confirm = None;
        self.debounce_remaining = Some(0.0);
        true
    }

    pub fn set_options(&mut self, options: FindOptions) {
        if self.options != options {
            self.options = options;
            self.pending_confirm = None;
            if !self.query.is_empty() {
                self.debounce_remaining = Some(0.0);
            }
        }
    }

    pub fn toggle_match_case(&mut self) {
        self.options.match_case = !self.options.match_case;
        self.pending_confirm = None;
        if !self.query.is_empty() {
            self.debounce_remaining = Some(0.0);
        }
    }

    pub fn toggle_whole_word(&mut self) {
        self.options.whole_word = !self.options.whole_word;
        self.pending_confirm = None;
        if !self.query.is_empty() {
            self.debounce_remaining = Some(0.0);
        }
    }

    /// What is found stays the same, only what it becomes changes.
    pub fn toggle_keep_case(&mut self) {
        self.options.keep_case = !self.options.keep_case;
        self.pending_confirm = None;
    }

    pub fn toggle_regex(&mut self) {
        self.options.regex = !self.options.regex;
        self.pending_confirm = None;
        if !self.query.is_empty() {
            self.debounce_remaining = Some(0.0);
        }
    }

    /// Searches the open files alone, or all of them again. The boxes that say where to look are shown with it, so that
    /// the switch is seen that leaves files out.
    pub fn toggle_only_open(&mut self) {
        self.only_open = !self.only_open;
        self.scope_expanded = true;
        self.pending_confirm = None;
        if !self.query.is_empty() {
            self.debounce_remaining = Some(0.0);
        }
    }

    pub fn set_replace_expanded(&mut self, expanded: bool) {
        self.replace_expanded = expanded;
        if !expanded {
            self.pending_confirm = None;
        }
    }

    pub fn toggle_replace_expanded(&mut self) {
        self.set_replace_expanded(!self.replace_expanded);
    }

    pub fn set_scope_expanded(&mut self, expanded: bool) {
        self.scope_expanded = expanded;
    }

    pub fn toggle_scope_expanded(&mut self) {
        self.scope_expanded = !self.scope_expanded;
    }

    /// Whether there is a finished list of results to open in a multibuffer.
    pub fn can_open_multibuffer(&self) -> bool {
        !self.results.is_empty()
    }

    /// What the listed results are for the multibuffer (C# `OpenSearchMultibuffer`): the title
    /// (the query, else `Search Results`) and every match as a file and a 0-based line, in the
    /// order the results are listed. `None` with no results.
    pub fn multibuffer_request(&self) -> Option<(String, Vec<(PathBuf, usize)>)> {
        if self.results.is_empty() {
            return None;
        }
        let title = if self.query.trim().is_empty() {
            "Search Results".to_owned()
        } else {
            self.query.clone()
        };
        let matches = self
            .results
            .iter()
            .map(|result| (result.path.clone(), result.line))
            .collect();
        Some((title, matches))
    }

    /// The "Open in Multibuffer" button: queues the command the host answers with
    /// [`Self::multibuffer_request`]. Does nothing without results.
    pub fn request_multibuffer(&mut self) {
        if self.can_open_multibuffer() {
            self.actions
                .push(AppAction::RunCommand(OPEN_MULTIBUFFER_COMMAND.to_owned()));
        } else {
            self.actions.push(AppAction::StatusMessage {
                text: "No search results to open in Multibuffer.".to_owned(),
                is_error: true,
            });
        }
    }

    // --- Scanning lifecycle ---

    /// Cancels any active scan and clears pending debounce.
    pub fn cancel(&mut self) {
        self.runner.cancel();
        self.debounce_remaining = None;
    }

    /// Notes what a search starts with: its query and toggles, the regex they make, where it looks
    /// and when it began.
    fn remember_search(&mut self, roots: &[PathBuf]) {
        self.last_search = Some((self.query.clone(), self.options));
        self.last_regex = if self.options.regex {
            build_regex(&self.query, self.options).ok()
        } else {
            None
        };
        self.arriving.clear();
        self.dismissed.clear();
        self.where_label = if self.only_open { "the open files".to_owned() } else { where_label(roots) };
        self.scan_started_at = Some(SystemTime::now());
    }

    /// Starts a cancellable workspace search immediately. Empty queries clear results.
    pub fn search_now(&mut self, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) {
        self.debounce_remaining = None;
        self.pending_confirm = None;
        if self.query.is_empty() {
            self.runner.cancel();
            self.results.clear();
            self.groups.clear();
            self.selected_index = None;
            self.error = None;
            self.truncated = false;
            self.files_scanned = 0;
            self.last_search = None;
            self.last_regex = None;
            self.scan_started_at = None;
            return;
        }
        self.remember_search(roots);
        self.runner.start(
            roots.to_vec(),
            self.query.clone(),
            self.options,
            self.include_glob.clone(),
            self.exclude_glob.clone(),
            self.only_open,
            self.excludes.clone(),
            open_buffers.clone(),
        );
    }

    /// Runs a synchronous search (useful for deterministic headless callers).
    pub fn search_sync(&mut self, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) {
        self.debounce_remaining = None;
        self.pending_confirm = None;
        self.runner.cancel();
        if self.query.is_empty() {
            self.results.clear();
            self.groups.clear();
            self.selected_index = None;
            self.error = None;
            self.truncated = false;
            self.files_scanned = 0;
            self.last_search = None;
            self.last_regex = None;
            self.scan_started_at = None;
            return;
        }
        self.remember_search(roots);
        let outcome = search_workspace(
            roots,
            &self.query,
            self.options,
            &self.include_glob,
            &self.exclude_glob,
            self.only_open,
            &self.excludes,
            open_buffers,
            None,
        );
        self.apply_outcome(outcome);
    }

    /// Advances debounce timer and polls the background runner. Returns `true` if visible state
    /// changed and the UI should redraw.
    pub fn tick(
        &mut self,
        dt: f32,
        roots: &[PathBuf],
        open_buffers: &HashMap<String, OpenText>,
    ) -> bool {
        let mut changed = self.poll_results();
        if let Some(left) = self.debounce_remaining {
            let next = left - dt.max(0.0);
            if next <= 0.0 {
                self.search_now(roots, open_buffers);
                changed = true;
            } else {
                self.debounce_remaining = Some(next);
            }
        }
        changed
    }

    /// Takes what the background search has found since the last look, without waiting for it.
    pub fn poll_results(&mut self) -> bool {
        match self.runner.poll() {
            Some(SearchSaid::Done(outcome)) => self.apply_outcome(outcome),
            Some(SearchSaid::Found(found)) => {
                self.arriving.extend(found);
                self.error = None;
                self.show(self.arriving.values().flatten().take(MOST_ARRIVING).cloned().collect());
            }
            None => return false,
        }
        true
    }

    /// Lists other results. What is selected stays selected when it is still among them.
    fn show(&mut self, mut results: Vec<SearchResult>) {
        if !self.dismissed.is_empty() {
            results.retain(|result| {
                let file = normalize_path_key(&result.path);
                let place = (file.clone(), Some((result.line, result.column)));
                !self.dismissed.contains(&place) && !self.dismissed.contains(&(file, None))
            });
        }
        let place = |result: &SearchResult| (result.path.clone(), result.line, result.column);
        let selected = self.selected_index.and_then(|at| self.results.get(at)).map(place);
        self.results = results;
        self.rebuild_groups();
        let kept = selected.and_then(|selected| self.results.iter().position(|result| place(result) == selected));
        self.selected_index = kept.or((!self.results.is_empty()).then_some(0));
    }

    fn apply_outcome(&mut self, outcome: SearchOutcome) {
        self.arriving.clear();
        self.error = outcome.error;
        self.truncated = outcome.truncated;
        self.files_scanned = outcome.files_scanned;
        self.show(outcome.results);
    }

    fn rebuild_groups(&mut self) {
        let mut groups = group_results(&self.results);
        for g in &mut groups {
            g.collapsed = self.collapsed_keys.contains(&normalize_path_key(&g.path));
        }
        self.groups = groups;
    }

    // --- Result management & navigation ---

    pub fn toggle_group_collapsed(&mut self, path: &Path) {
        let key = normalize_path_key(path);
        if !self.collapsed_keys.remove(&key) {
            self.collapsed_keys.insert(key.clone());
        }
        for g in &mut self.groups {
            if normalize_path_key(&g.path) == key {
                g.collapsed = !g.collapsed;
            }
        }
    }

    /// Dismisses a single match row so Replace All will leave it untouched.
    pub fn dismiss_result(&mut self, path: &Path, line: usize, column: usize) -> bool {
        let key = normalize_path_key(path);
        let before = self.results.len();
        self.results.retain(|r| {
            !(normalize_path_key(&r.path) == key && r.line == line && r.column == column)
        });
        if self.results.len() == before {
            return false;
        }
        self.dismissed.insert((key, Some((line, column))));
        self.pending_confirm = None;
        self.rebuild_groups();
        self.clamp_selection();
        true
    }

    /// Dismisses an entire file group so Replace All will skip it.
    pub fn dismiss_file(&mut self, path: &Path) -> bool {
        let key = normalize_path_key(path);
        let before = self.results.len();
        self.results.retain(|r| normalize_path_key(&r.path) != key);
        if self.results.len() == before {
            return false;
        }
        self.dismissed.insert((key, None));
        self.pending_confirm = None;
        self.rebuild_groups();
        self.clamp_selection();
        true
    }

    pub fn select_index(&mut self, index: usize) -> Option<DocumentLocation> {
        if index >= self.results.len() {
            return None;
        }
        self.selected_index = Some(index);
        Some(self.results[index].location())
    }

    /// Whether the match is on a row of the tree, not inside a file whose matches are folded away.
    fn is_listed(&self, index: usize) -> bool {
        self.results.get(index).is_some_and(|item| {
            !self
                .collapsed_keys
                .contains(&normalize_path_key(&item.path))
        })
    }

    pub fn select_next(&mut self) -> Option<DocumentLocation> {
        if self.results.is_empty() {
            self.selected_index = None;
            return None;
        }
        let count = self.results.len();
        let mut next = match self.selected_index {
            Some(i) => (i + 1) % count,
            None => 0,
        };
        // The rows of a folded file aren't there to arrow onto.
        for _ in 0..count {
            if self.is_listed(next) {
                break;
            }
            next = (next + 1) % count;
        }
        self.selected_index = Some(next);
        Some(self.results[next].location())
    }

    pub fn select_prev(&mut self) -> Option<DocumentLocation> {
        if self.results.is_empty() {
            self.selected_index = None;
            return None;
        }
        let count = self.results.len();
        let mut prev = match self.selected_index {
            Some(0) | None => count - 1,
            Some(i) => i - 1,
        };
        for _ in 0..count {
            if self.is_listed(prev) {
                break;
            }
            prev = if prev == 0 { count - 1 } else { prev - 1 };
        }
        self.selected_index = Some(prev);
        Some(self.results[prev].location())
    }

    /// Queues the opening of the selected result, in a tab that stays or in the one for looking at files, and returns it.
    pub fn activate_selected(&mut self, stays: bool) -> Option<AppAction> {
        let idx = self.selected_index?;
        let item = self.results.get(idx)?;
        let (path, line, column) = (item.path.clone(), item.line, item.column);
        let action = if stays {
            AppAction::OpenFileAt { path, line, column }
        } else {
            AppAction::PreviewFile { path, at: Some((line, column)) }
        };
        self.actions.push(action.clone());
        Some(action)
    }

    fn clamp_selection(&mut self) {
        self.selected_index = if self.results.is_empty() {
            None
        } else {
            Some(self.selected_index.unwrap_or(0).min(self.results.len() - 1))
        };
    }

    // --- Replacement preview & explicit user-triggered edits ---

    /// Computes what a match will become under the current `replace_text` when replacing.
    pub fn replace_preview(&self, result: &SearchResult) -> Option<String> {
        self.preview_for(&result.line_text, result.match_start, result.length)
    }

    /// What the match at `start` (a byte of `line_text`, the line as the row shows it) will become
    /// under the replace box, `None` while the replace row is closed or nothing was searched.
    pub fn preview_for(&self, line_text: &str, start: usize, length: usize) -> Option<String> {
        if !self.replace_expanded {
            return None;
        }
        self.last_search.as_ref()?;
        Some(replacement_text(
            line_text,
            start,
            length,
            &self.replace_text,
            self.last_regex.as_ref(),
            self.options,
        ))
    }

    /// Explicitly replaces one listed match (leaving open buffers owned by the editor via
    /// `open_text` / `rewrite_open`).
    pub fn replace_single<FOpen, FRewrite>(
        &mut self,
        index: usize,
        open_text: FOpen,
        rewrite_open: FRewrite,
    ) -> Option<ReplacedFile>
    where
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
    {
        self.replace_single_checked(index, |_| None, open_text, rewrite_open)
    }

    /// [`Self::replace_single`] that first asks `stale` about the match's file: a returned reason
    /// leaves the file untouched and is reported in the status line (the host passes what it knows
    /// of unsaved edits and files changed on disk since the scan).
    pub fn replace_single_checked<FStale, FOpen, FRewrite>(
        &mut self,
        index: usize,
        mut stale: FStale,
        open_text: FOpen,
        rewrite_open: FRewrite,
    ) -> Option<ReplacedFile>
    where
        FStale: FnMut(&Path) -> Option<String>,
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
    {
        let (query, options) = self.last_search.clone()?;
        let item = self.results.get(index)?.clone();
        if let Some(reason) = stale(&item.path) {
            self.actions.push(AppAction::StatusMessage {
                text: format!("Not replaced in {}: {reason}", item.relative),
                is_error: true,
            });
            return None;
        }
        let outcomes = replace_in(
            std::slice::from_ref(&item),
            &query,
            &self.replace_text,
            options,
            open_text,
            rewrite_open,
        );
        let outcome = outcomes.into_iter().next()?;
        if let Some(err) = &outcome.error {
            self.actions.push(AppAction::StatusMessage {
                text: format!("Could not write {}: {err}", item.relative),
                is_error: true,
            });
        } else if outcome.count > 0 {
            self.dismiss_result(&item.path, item.line, item.column);
            self.actions.push(AppAction::StatusMessage {
                text: format!("Replaced 1 match in {}", item.relative),
                is_error: false,
            });
        }
        Some(outcome)
    }

    /// Prepares the explicit Replace All confirmation step without touching any files or buffers.
    pub fn request_replace_all(&mut self) -> Option<&ReplaceConfirmation> {
        if self.last_search.is_none() || self.results.is_empty() {
            self.pending_confirm = None;
            self.actions.push(AppAction::StatusMessage {
                text: "No matches to replace. Run a search first.".to_owned(),
                is_error: true,
            });
            return None;
        }
        self.pending_confirm = Some(ReplaceConfirmation {
            match_count: self.results.len(),
            file_count: self.groups.len(),
            replacement: self.replace_text.clone(),
        });
        self.pending_confirm.as_ref()
    }

    /// Dismisses a pending Replace All confirmation prompt without modifying any file.
    pub fn cancel_replace_all(&mut self) {
        self.pending_confirm = None;
    }

    /// Executes Replace All after explicit user confirmation (`DawnScene.ReplaceListed`).
    /// Open buffers are updated via `rewrite_open` so the editor keeps undo/dirty ownership.
    pub fn confirm_replace_all<FOpen, FRewrite>(
        &mut self,
        open_text: FOpen,
        rewrite_open: FRewrite,
    ) -> Vec<ReplacedFile>
    where
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
    {
        self.confirm_replace_all_checked(|_| None, open_text, rewrite_open)
    }

    /// [`Self::confirm_replace_all`] that first asks `stale` about every listed file. A returned
    /// reason leaves that file entirely untouched (no write to disk, no change to a buffer) and is
    /// reported in one status line, so a file edited or changed on disk after the scan is never
    /// overwritten from out-of-date match positions. The host should search again afterwards.
    pub fn confirm_replace_all_checked<FStale, FOpen, FRewrite>(
        &mut self,
        mut stale: FStale,
        open_text: FOpen,
        rewrite_open: FRewrite,
    ) -> Vec<ReplacedFile>
    where
        FStale: FnMut(&Path) -> Option<String>,
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
    {
        let Some((query, options)) = self.last_search.clone() else {
            self.pending_confirm = None;
            return Vec::new();
        };
        if self.results.is_empty() {
            self.pending_confirm = None;
            return Vec::new();
        }
        let with = self.replace_text.clone();
        self.pending_confirm = None;

        let mut skipped: Vec<(String, String)> = Vec::new();
        let mut skipped_keys: HashSet<String> = HashSet::new();
        let mut taken: Vec<SearchResult> = Vec::with_capacity(self.results.len());
        for item in &self.results {
            let key = normalize_path_key(&item.path);
            if skipped_keys.contains(&key) {
                continue;
            }
            match stale(&item.path) {
                Some(reason) => {
                    skipped_keys.insert(key);
                    skipped.push((item.relative.clone(), reason));
                }
                None => taken.push(item.clone()),
            }
        }
        if !skipped.is_empty() {
            let shown: Vec<String> = skipped
                .iter()
                .take(3)
                .map(|(file, reason)| format!("{file} ({reason})"))
                .collect();
            let more = skipped.len().saturating_sub(shown.len());
            self.actions.push(AppAction::StatusMessage {
                text: format!(
                    "Left {} file(s) alone: {}{}",
                    skipped.len(),
                    shown.join(", "),
                    if more > 0 {
                        format!(" and {more} more")
                    } else {
                        String::new()
                    }
                ),
                is_error: true,
            });
        }

        let relative_of: HashMap<String, &str> = taken
            .iter()
            .map(|item| (normalize_path_key(&item.path), item.relative.as_str()))
            .collect();
        let done = replace_in(&taken, &query, &with, options, open_text, rewrite_open);
        let mut total_replaced = 0usize;
        let mut files_changed = 0usize;
        for file in &done {
            if let Some(err) = &file.error {
                let shown = relative_of
                    .get(&normalize_path_key(&file.path))
                    .map_or_else(
                        || file.path.display().to_string(),
                        |name| (*name).to_owned(),
                    );
                self.actions.push(AppAction::StatusMessage {
                    text: format!("Could not write {shown}: {err}"),
                    is_error: true,
                });
            } else if file.count > 0 {
                total_replaced += file.count;
                files_changed += 1;
            }
        }
        let label = matches_said(total_replaced);
        let files_label = files_said(files_changed);
        self.actions.push(AppAction::StatusMessage {
            text: format!("Replaced {label} in {files_label}"),
            is_error: total_replaced == 0,
        });
        // Clear replaced entries; caller should trigger `search_now` with fresh open buffers.
        self.results.clear();
        self.groups.clear();
        self.selected_index = None;
        done
    }

    /// Formats the status message shown under the Search input boxes (`DawnScene.ShowSearchMessage`):
    /// a regex's error, that it is looking, how many results in how many files or that there are
    /// none, and the hint before anything was looked for.
    pub fn summary_text(&self) -> String {
        if let Some(err) = &self.error {
            return format!("Invalid regular expression: {err}");
        }
        if self.is_scanning() {
            if self.results.len() >= MOST_ARRIVING {
                let matches = self.arriving.values().map(Vec::len).sum();
                return format!("{} in {} so far...", matches_said(matches), files_said(self.arriving.len()));
            }
            if !self.arriving.is_empty() {
                return format!("{} in {} so far...", matches_said(self.results.len()), files_said(self.groups.len()));
            }
            return format!("Searching for '{}' in {}...", self.query, self.where_label);
        }
        if self.query.is_empty() || self.last_search.is_none() {
            return SEARCH_HINT.to_owned();
        }
        if self.results.is_empty() && self.only_open {
            return "No results found in the open files.".to_owned();
        }
        if self.results.is_empty() {
            return "No results found. Check the search options, file filters and search_exclude setting."
                .to_owned();
        }
        let r_word = if self.results.len() == 1 {
            "result"
        } else {
            "results"
        };
        let f_word = match (self.groups.len() == 1, self.only_open) {
            (true, false) => "file",
            (false, false) => "files",
            (true, true) => "open file",
            (false, true) => "open files",
        };
        let suffix = if self.truncated { " (capped)" } else { "" };
        format!(
            "{} {r_word} in {} {f_word}{suffix}",
            self.results.len(),
            self.groups.len()
        )
    }
}

/* ------------------------------------------------------------------ SearchPanel widget */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchField {
    Query,
    Replace,
    Include,
    Exclude,
}

impl SearchField {
    const fn slot(self) -> usize {
        match self {
            Self::Query => 0,
            Self::Replace => 1,
            Self::Include => 2,
            Self::Exclude => 3,
        }
    }
}

/// How the text cursor of a box moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaretMove {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

/// The name of a file and the folder it is in, `""` for one in the project's own folder.
fn name_and_folder(relative: &str) -> (&str, &str) {
    relative.rsplit_once(['/', '\\']).map_or((relative, ""), |(folder, name)| (name, folder))
}

/// What a row of the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TreeRow {
    /// The file with this place among the files.
    File(usize),
    /// A match: its file, its place in it, and its place among all matches.
    Match { group: usize, item: usize, flat: usize },
}

/// The box a field is typed into.
fn field_buf(state: &mut SearchState, field: SearchField) -> &mut String {
    match field {
        SearchField::Query => &mut state.query,
        SearchField::Replace => &mut state.replace_text,
        SearchField::Include => &mut state.include_glob,
        SearchField::Exclude => &mut state.exclude_glob,
    }
}

/// `at` moved back to the start of the character it is in, and kept inside `text`.
fn clamp_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn prev_boundary(text: &str, at: usize) -> usize {
    text[..at]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_boundary(text: &str, at: usize) -> usize {
    text[at..]
        .chars()
        .next()
        .map_or(text.len(), |ch| at + ch.len_utf8())
}

fn word_left(text: &str, at: usize) -> usize {
    let head = &text[..at];
    let trimmed = head.trim_end_matches(|c: char| !is_word_char(c));
    trimmed.trim_end_matches(is_word_char).len()
}

fn word_right(text: &str, at: usize) -> usize {
    let tail = &text[at..];
    let past_word = tail.trim_start_matches(is_word_char);
    let past_gap = past_word.trim_start_matches(|c: char| !is_word_char(c));
    text.len() - past_gap.len()
}

/// `text` cut into lines of at most `most` characters at its spaces, a word longer than that is cut.
fn wrap_chars(text: &str, most: usize) -> Vec<String> {
    let most = most.max(8);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let mut word = word;
        loop {
            let used = current.chars().count();
            let need = word.chars().count() + usize::from(used > 0);
            if used + need <= most {
                if used > 0 {
                    current.push(' ');
                }
                current.push_str(word);
                break;
            }
            if used > 0 {
                lines.push(std::mem::take(&mut current));
                continue;
            }
            // A word wider than a line on its own.
            let cut = word
                .char_indices()
                .nth(most)
                .map_or(word.len(), |(index, _)| index);
            lines.push(word[..cut].to_owned());
            word = &word[cut..];
            if word.is_empty() {
                break;
            }
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// Where a click at `x` puts the text cursor of a box showing `text` scrolled the way painting does.
fn caret_at_click(
    font: &Font,
    text: &str,
    current: usize,
    rect: Rect,
    right_pad: f32,
    x: f32,
) -> usize {
    let avail = (rect.width - 12.0 - right_pad).max(8.0);
    let current = clamp_boundary(text, current);
    let shift = (font.measure(&text[..current], SearchPanel::FONT_PX).x - (avail - 4.0)).max(0.0);
    let rel = x - (rect.x + 6.0) + shift;
    let mut last = 0.0f32;
    for (index, ch) in text.char_indices() {
        let end = index + ch.len_utf8();
        let width = font.measure(&text[..end], SearchPanel::FONT_PX).x;
        if rel < (last + width) * 0.5 {
            return index;
        }
        last = width;
    }
    text.len()
}

/// How soon a second click on a result has to follow the first, in seconds.
const DOUBLE_CLICK_SECS: f64 = 0.5;

/// Self-contained sidebar Search panel widget (`horizon_ui::Widget`) implementing Hex's
/// `search_view.hor` + grouped results tree.
///
/// Hosts pass workspace roots and unsaved buffer snapshots when calling [`Self::tick`] or
/// [`Self::search_now`], and drain emitted [`AppAction`]s via [`Self::drain_actions`].
pub struct SearchPanel {
    state: SearchState,
    /// The box the text cursor is in, `None` when the results have the keys (a result was clicked).
    focused_field: Option<SearchField>,
    /// Where the text cursor is in each box (a byte of its text).
    carets: [usize; 4],
    /// The focused box is all selected, so what is typed replaces it (`FocusSearchBox`'s `SelectAll`).
    select_all: bool,
    /// Where the query box and the replace box are in what they had before.
    recall: [Recall; 2],
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    hover_row: Option<usize>,
    /// The result that was clicked last, and when, for a double click.
    last_click: Option<(usize, f64)>,
    /// Set by Enter/click/toggle inside `Widget::event` so the host knows to start a search or
    /// execute an explicit confirmed Replace All.
    pending_search: bool,
    pending_confirm_exec: bool,
    /// The codicon face the fold chevrons are drawn with.
    icon_font: Font,
}

impl Default for SearchPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchPanel {
    fn max_scroll(&self, view_height: f32) -> f32 {
        (self.row_count() as f32 * Self::ROW_H - view_height).max(0.0)
    }

    const PAD: f32 = 8.0;
    const ROW_H: f32 = ListRow::HEIGHT;
    const INPUT_H: f32 = 26.0;
    const GAP: f32 = 4.0;
    const FONT_PX: f32 = 13.0;
    const SMALL_PX: f32 = 11.5;
    const LINE_H: f32 = 14.0;
    /// The width the toggles take at the end of the query box.
    const QUERY_PAD: f32 = 78.0;
    /// The room in the box of files to include that its switch takes.
    const INCLUDE_PAD: f32 = 28.0;
    /// The width of the "Open in Multibuffer" button.
    const MULTIBUFFER_W: f32 = 148.0;
    /// The size a fold chevron is drawn at.
    const CHEVRON_PX: f32 = 13.0;

    pub fn new() -> Self {
        Self {
            state: SearchState::new(),
            focused_field: None,
            carets: [0; 4],
            select_all: false,
            recall: Default::default(),
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            hover_row: None,
            last_click: None,
            pending_search: false,
            pending_confirm_exec: false,
            icon_font: crate::theme::Theme::default().icon_font(),
        }
    }

    pub fn state(&self) -> &SearchState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut SearchState {
        &mut self.state
    }

    /// Applies new `files.exclude` / `search.exclude` / ignore-file rules (see
    /// [`SearchState::set_excludes`]). Unchanged rules keep the listed results.
    pub fn set_excludes(&mut self, excludes: Excludes) {
        if self.state.excludes() == &excludes {
            return;
        }
        self.state.set_excludes(excludes);
        self.scroll_y = 0.0;
        self.hover_row = None;
    }

    pub fn drain_actions(&mut self) -> Vec<AppAction> {
        self.state.drain_actions()
    }

    /// Returns `true` once if the user explicitly clicked the confirmed "Replace" button in the
    /// confirmation banner. The host should call `state_mut().confirm_replace_all(...)` with its
    /// open-buffer callbacks.
    pub fn take_confirmed_replace_all(&mut self) -> bool {
        std::mem::take(&mut self.pending_confirm_exec)
    }

    /// Whether [`Self::tick`] or one of the calls that take what the user asked for has anything to
    /// do: a search waiting to start or running, a confirmed Replace All, or actions for the host.
    #[must_use]
    pub fn wants_tick(&self) -> bool {
        self.pending_search
            || self.pending_confirm_exec
            || self.state.debounce_remaining.is_some()
            || self.state.runner.is_running()
            || self.state.has_actions()
    }

    /// Advances debounce, handles Enter-triggered searches, and polls background results.
    pub fn tick(
        &mut self,
        dt: f32,
        roots: &[PathBuf],
        open_buffers: &HashMap<String, OpenText>,
    ) -> bool {
        let mut changed = false;
        if std::mem::take(&mut self.pending_search) {
            self.state.search_now(roots, open_buffers);
            self.scroll_y = 0.0;
            changed = true;
        }
        changed |= self.state.tick(dt, roots, open_buffers);
        changed
    }

    /// Puts the text cursor in the query box with what is in it selected (Find in Files,
    /// `Ctrl+Shift+F`). The host still has to give the panel keyboard focus.
    pub fn focus_query(&mut self) {
        self.focus_field(SearchField::Query, true);
    }

    /// Shows the replace row and puts the text cursor in it (Replace in Files, `Ctrl+Shift+H`).
    pub fn focus_replace(&mut self) {
        self.state.set_replace_expanded(true);
        self.focus_field(SearchField::Replace, true);
    }

    pub fn search_now(&mut self, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) {
        self.pending_search = false;
        self.scroll_y = 0.0;
        self.state.search_now(roots, open_buffers);
    }

    fn focus_field(&mut self, field: SearchField, select_all: bool) {
        self.focused_field = Some(field);
        self.carets[field.slot()] = field_buf(&mut self.state, field).len();
        self.select_all = select_all;
    }

    /// Shows what the box with the text cursor had before, or after that. `false` when there is nothing else.
    fn step_back(&mut self, older: bool) -> bool {
        let (field, texts) = match self.focused_field {
            Some(field @ SearchField::Query) => (field, Recalled::Searches),
            Some(field @ SearchField::Replace) => (field, Recalled::Replacements),
            _ => return false,
        };
        let now = field_buf(&mut self.state, field).clone();
        let Some(text) = self.recall[field.slot()].step(texts, &now, older) else {
            return false;
        };
        *field_buf(&mut self.state, field) = text;
        self.focus_field(field, false);
        self.mark_active_field_edited();
        true
    }

    /// Notes what is in the boxes, so that it can be searched for once more, here or in the find box of a file.
    fn note(&mut self, replaced: bool) {
        recalled::searched(self.state.query(), self.state.options());
        if replaced {
            Recalled::Replacements.note(self.state.replace_text());
        }
        self.recall = Default::default();
    }

    /// Whether no other match is listed above the selected one.
    fn is_at_first(&self) -> bool {
        let first = (0..self.state.results.len()).find(|index| self.state.is_listed(*index));
        self.state.selected_index.is_none() || self.state.selected_index == first
    }

    // --- Typing into the boxes ---

    /// Types `text` at the text cursor of the focused box, over what is selected.
    fn insert_text(&mut self, text: &str) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let slot = field.slot();
        let select_all = std::mem::take(&mut self.select_all);
        let buf = field_buf(&mut self.state, field);
        if select_all {
            buf.clear();
            self.carets[slot] = 0;
        }
        let at = clamp_boundary(buf, self.carets[slot]);
        buf.insert_str(at, text);
        self.carets[slot] = at + text.len();
        true
    }

    /// Backspace, as far as the keys held with it say.
    fn backspace(&mut self, reach: CaretReach) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let slot = field.slot();
        let select_all = std::mem::take(&mut self.select_all);
        let buf = field_buf(&mut self.state, field);
        if select_all {
            self.carets[slot] = 0;
            let had = !buf.is_empty();
            buf.clear();
            return had;
        }
        let at = clamp_boundary(buf, self.carets[slot]);
        if at == 0 {
            return false;
        }
        let from = match reach {
            CaretReach::One => prev_boundary(buf, at),
            CaretReach::Word => word_left(buf, at),
            _ => 0,
        };
        buf.replace_range(from..at, "");
        self.carets[slot] = from;
        true
    }

    /// Delete, as far as the keys held with it say.
    fn delete_forward(&mut self, reach: CaretReach) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let slot = field.slot();
        let select_all = std::mem::take(&mut self.select_all);
        let buf = field_buf(&mut self.state, field);
        if select_all {
            self.carets[slot] = 0;
            let had = !buf.is_empty();
            buf.clear();
            return had;
        }
        let at = clamp_boundary(buf, self.carets[slot]);
        if at >= buf.len() {
            return false;
        }
        let to = match reach {
            CaretReach::One => next_boundary(buf, at),
            CaretReach::Word => word_right(buf, at),
            _ => buf.len(),
        };
        buf.replace_range(at..to, "");
        self.carets[slot] = at;
        true
    }

    fn move_caret(&mut self, how: CaretMove) {
        let Some(field) = self.focused_field else {
            return;
        };
        let slot = field.slot();
        let was_all = std::mem::take(&mut self.select_all);
        let buf = field_buf(&mut self.state, field);
        let at = clamp_boundary(buf, self.carets[slot]);
        self.carets[slot] = match how {
            CaretMove::Left if was_all => 0,
            CaretMove::Right if was_all => buf.len(),
            CaretMove::Left => prev_boundary(buf, at),
            CaretMove::Right => next_boundary(buf, at),
            CaretMove::WordLeft => word_left(buf, at),
            CaretMove::WordRight => word_right(buf, at),
            CaretMove::Home => 0,
            CaretMove::End => buf.len(),
        };
    }

    // --- The results' keys ---

    /// Dismisses the selected match (Delete with the results focused), the next one is selected then.
    fn dismiss_selected(&mut self) -> bool {
        let Some(item) = self
            .state
            .selected_index
            .and_then(|index| self.state.results.get(index))
            .map(|item| (item.path.clone(), item.line, item.column))
        else {
            return false;
        };
        self.state.dismiss_result(&item.0, item.1, item.2)
    }

    /// Scrolls the tree so the selected match is on screen.
    fn reveal_selected(&mut self, tree: Rect) {
        let Some(selected) = self.state.selected_index else {
            return;
        };
        let Some(row) = self.row_of(selected) else {
            return;
        };
        let top = row as f32 * Self::ROW_H;
        let bottom = top + Self::ROW_H;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + tree.height {
            self.scroll_y = bottom - tree.height;
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll(tree.height));
    }

    /// The number of rows: the files, and the matches of those that are open.
    fn row_count(&self) -> usize {
        self.state.groups.iter().map(|group| 1 + group.shown()).sum()
    }

    /// The row of the match with this place among all matches. `None` where its file is folded up.
    fn row_of(&self, flat: usize) -> Option<usize> {
        let (mut row, mut left) = (0, flat);
        for group in &self.state.groups {
            row += 1;
            if left < group.matches.len() {
                return (!group.collapsed).then_some(row + left);
            }
            left -= group.matches.len();
            row += group.shown();
        }
        None
    }

    /// What the row with this place in the list shows.
    fn row_at(&self, row: usize) -> Option<TreeRow> {
        let (mut left, mut flat) = (row, 0);
        for (at, group) in self.state.groups.iter().enumerate() {
            if left == 0 {
                return Some(TreeRow::File(at));
            }
            left -= 1;
            if left < group.shown() {
                return Some(TreeRow::Match { group: at, item: left, flat: flat + left });
            }
            left -= group.shown();
            flat += group.matches.len();
        }
        None
    }

    /// How many characters of the small text fit a line of the width.
    fn chars_per_line(width: f32) -> usize {
        ((width - 12.0) / (Self::SMALL_PX * 0.54)).max(8.0) as usize
    }

    /// The message under the boxes cut into the lines it takes.
    fn message_lines(&self, width: f32) -> Vec<String> {
        wrap_chars(&self.state.summary_text(), Self::chars_per_line(width))
    }

    fn layout_rects(&self, bounds: Rect) -> PanelLayout {
        let header_h = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
        let inner_x = bounds.x + Self::PAD;
        let inner_w = (bounds.width - Self::PAD * 2.0).max(80.0);
        let mut y = bounds.y + header_h + Self::PAD;

        let chevron = Rect::new(inner_x, y, 22.0, Self::INPUT_H);
        let query = Rect::new(inner_x + 24.0, y, (inner_w - 24.0).max(40.0), Self::INPUT_H);
        let btn_w = 24.0;
        let btn_regex = Rect::new(
            query.right() - btn_w - 2.0,
            y + 1.0,
            btn_w,
            Self::INPUT_H - 2.0,
        );
        let btn_word = Rect::new(
            btn_regex.x - btn_w - 1.0,
            y + 1.0,
            btn_w,
            Self::INPUT_H - 2.0,
        );
        let btn_case = Rect::new(
            btn_word.x - btn_w - 1.0,
            y + 1.0,
            btn_w,
            Self::INPUT_H - 2.0,
        );
        y += Self::INPUT_H + Self::GAP;

        let (replace_input, btn_keep, btn_replace_all) = if self.state.replace_expanded {
            let input = Rect::new(
                inner_x + 24.0,
                y,
                (inner_w - 24.0 - 56.0).max(32.0),
                Self::INPUT_H,
            );
            let keep = Rect::new(input.right() + 2.0, y, 26.0, Self::INPUT_H);
            let all = Rect::new(keep.right() + 2.0, y, 26.0, Self::INPUT_H);
            y += Self::INPUT_H + Self::GAP;
            (Some(input), Some(keep), Some(all))
        } else {
            (None, None, None)
        };

        let btn_more = Rect::new(inner_x + inner_w - 26.0, y, 26.0, 20.0);
        // C#'s "Open in Multibuffer", on the row of the scope toggle, once there is a list.
        let btn_multibuffer = (self.state.can_open_multibuffer() && inner_w >= 190.0).then(|| {
            Rect::new(
                btn_more.x - 4.0 - Self::MULTIBUFFER_W,
                y,
                Self::MULTIBUFFER_W,
                20.0,
            )
        });
        y += 20.0 + Self::GAP;

        let (include_input, btn_open, exclude_input) = if self.state.scope_expanded {
            y += 14.0; // label height
            let inc = Rect::new(inner_x, y, inner_w, Self::INPUT_H);
            let open = Rect::new(inc.right() - btn_w - 2.0, y + 1.0, btn_w, Self::INPUT_H - 2.0);
            y += Self::INPUT_H + 18.0; // gap + label
            let exc = Rect::new(inner_x, y, inner_w, Self::INPUT_H);
            y += Self::INPUT_H + Self::GAP;
            (Some(inc), Some(open), Some(exc))
        } else {
            (None, None, None)
        };

        let message_h = self.message_lines(inner_w).len() as f32 * Self::LINE_H + 6.0;
        let message_rect = Rect::new(inner_x, y, inner_w, message_h);
        y += message_h + Self::GAP;

        let (confirm_rect, confirm_go, confirm_cancel) =
            if let Some(confirm) = &self.state.pending_confirm {
                let lines = wrap_chars(&confirm.question(), Self::chars_per_line(inner_w - 12.0));
                let box_h = lines.len() as f32 * Self::LINE_H + 8.0 + 26.0;
                let box_r = Rect::new(inner_x, y, inner_w, box_h);
                let buttons_y = y + box_h - 24.0;
                let go = Rect::new(inner_x + 6.0, buttons_y, 68.0, 20.0);
                let cancel = Rect::new(go.right() + 6.0, buttons_y, 68.0, 20.0);
                y += box_h + Self::GAP;
                (Some(box_r), Some(go), Some(cancel))
            } else {
                (None, None, None)
            };

        let tree_h = (bounds.bottom() - y - Self::PAD).max(0.0);
        let tree_rect = Rect::new(bounds.x, y, bounds.width, tree_h);

        PanelLayout {
            chevron,
            query,
            btn_case,
            btn_word,
            btn_regex,
            btn_keep,
            replace_input,
            btn_replace_all,
            btn_more,
            btn_multibuffer,
            include_input,
            btn_open,
            exclude_input,
            message_rect,
            confirm_rect,
            confirm_go,
            confirm_cancel,
            tree_rect,
        }
    }

    /// The switches beside the fields, by the letter that Alt turns them with. The find bar has the same ones.
    fn switch(&mut self, key: Key) -> bool {
        match key {
            Key::C => self.state.toggle_match_case(),
            Key::W => self.state.toggle_whole_word(),
            Key::R => self.state.toggle_regex(),
            Key::O => self.state.toggle_only_open(),
            Key::P => {
                self.state.toggle_keep_case();
                return true;
            }
            _ => return false,
        }
        self.pending_search = true;
        true
    }

    fn mark_active_field_edited(&mut self) {
        if matches!(
            self.focused_field,
            Some(SearchField::Query | SearchField::Include | SearchField::Exclude)
        ) {
            self.state.pending_confirm = None;
            self.state.debounce_remaining = Some(SEARCH_DEBOUNCE_SECS);
        } else {
            self.state.pending_confirm = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_input(
        ctx: &mut Paint<'_>,
        rect: Rect,
        text: &str,
        placeholder: &str,
        focused: bool,
        right_pad: f32,
        caret: usize,
        select_all: bool,
    ) {
        let bg = ctx.theme.surface;
        let border = if focused {
            ctx.theme.accent
        } else {
            ctx.theme.border
        };
        ctx.canvas.rounded_rect(rect, 3.0, bg);
        ctx.canvas.stroke_rect(rect, 3.0, 1.0, border);
        let text_rect = Rect::new(
            rect.x + 6.0,
            rect.y + 4.0,
            (rect.width - 12.0 - right_pad).max(8.0),
            rect.height - 8.0,
        );
        if text.is_empty() {
            ctx.canvas.clipped(text_rect, |c| {
                c.text(
                    ctx.font,
                    placeholder,
                    Vec2::new(text_rect.x, text_rect.y + 2.0),
                    Self::FONT_PX,
                    ctx.theme.muted,
                );
            });
        } else {
            // The box scrolls along so the text cursor stays in it.
            let caret = clamp_boundary(text, caret);
            let caret_px = ctx.font.measure(&text[..caret], Self::FONT_PX).x;
            let shift = (caret_px - (text_rect.width - 4.0)).max(0.0);
            let origin = text_rect.x - shift;
            if focused && select_all {
                let width = ctx.font.measure(text, Self::FONT_PX).x;
                ctx.canvas.fill_rect(
                    Rect::new(origin, text_rect.y, width.max(2.0), text_rect.height),
                    ctx.theme.accent.with_alpha(0.35),
                );
            }
            ctx.canvas.clipped(text_rect, |c| {
                c.text(
                    ctx.font,
                    text,
                    Vec2::new(origin, text_rect.y + 2.0),
                    Self::FONT_PX,
                    ctx.theme.text,
                );
            });
        }
        if focused && !select_all {
            let text_before = if text.is_empty() {
                0.0
            } else {
                let caret = clamp_boundary(text, caret);
                let px = ctx.font.measure(&text[..caret], Self::FONT_PX).x;
                px - (px - (text_rect.width - 4.0)).max(0.0)
            };
            let x = text_rect.x + text_before;
            ctx.canvas.line(
                Vec2::new(x, text_rect.y),
                Vec2::new(x, text_rect.bottom()),
                1.0,
                ctx.theme.text,
            );
        }
    }

    fn paint_toggle(ctx: &mut Paint<'_>, rect: Rect, label: &str, active: bool) {
        let bg = if active {
            ctx.theme.accent.with_alpha(0.28)
        } else {
            Color::rgba(0.0, 0.0, 0.0, 0.0)
        };
        if active {
            ctx.canvas.rounded_rect(rect, 3.0, bg);
            ctx.canvas
                .stroke_rect(rect, 3.0, 1.0, ctx.theme.accent.with_alpha(0.75));
        }
        let color = if active {
            ctx.theme.accent
        } else {
            ctx.theme.muted
        };
        let sz = ctx.font.measure(label, Self::SMALL_PX);
        let at = Vec2::new(
            rect.x + (rect.width - sz.x) * 0.5,
            rect.y + (rect.height - sz.y) * 0.5,
        );
        ctx.canvas.text(ctx.font, label, at, Self::SMALL_PX, color);
    }

    /// The switch that searches only the open files.
    fn paint_open_toggle(&self, ctx: &mut Paint<'_>, rect: Rect) {
        Self::paint_toggle(ctx, rect, "", self.state.only_open);
        let Some(glyph) = crate::theme::Theme::codicon("book") else {
            return;
        };
        let ink = if self.state.only_open { ctx.theme.accent } else { ctx.theme.muted };
        let corner = Vec2::new(rect.x + (rect.width - Self::CHEVRON_PX) * 0.5, rect.y + (rect.height - Self::CHEVRON_PX) * 0.5);
        ctx.canvas.text(&self.icon_font, glyph.encode_utf8(&mut [0; 4]), corner, Self::CHEVRON_PX, ink);
    }

    /// A file as the Explorer shows it, its folder behind its name.
    fn paint_file(&self, canvas: &mut Canvas, font: &Font, theme: &horizon_ui::Theme, scale: f32, relative: &str, place: Rect) {
        let (name, folder) = name_and_folder(relative);
        let path = Path::new(name);
        let side = Self::CHEVRON_PX;
        let icon = Rect::new(place.x, (place.y + (place.height - side) * 0.5).round(), side, side);
        let (logo, tint) = crate::workspace::file_look(path);
        let ink = tint.unwrap_or(theme.muted);
        if let Some(logo) = logo {
            crate::workspace::ExplorerPanel::draw_devicon_glyph(canvas, logo, icon, ink, scale);
        } else if let Some(glyph) = crate::theme::Theme::codicon(crate::workspace::file_icon_name(path)) {
            canvas.text(&self.icon_font, glyph.encode_utf8(&mut [0; 4]), icon.min(), side, ink);
        }
        let mut x = place.x + side + 5.0;
        for (text, ink) in [(name, theme.text), (folder, theme.muted)] {
            let text = crate::vcs::widget::fit_text(font, text, Self::SMALL_PX, place.right() - x);
            canvas.text(font, &text, Vec2::new(x, place.y + 4.0), Self::SMALL_PX, ink);
            x += font.measure(&text, Self::SMALL_PX).x + 7.0;
        }
    }

    /// A fold chevron with its top left corner at `at`: down when `open`, right when folded.
    fn paint_chevron(&self, canvas: &mut Canvas, at: Vec2, open: bool, ink: Color) {
        let name = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        if let Some(glyph) = crate::theme::Theme::codicon(name) {
            let mut bytes = [0; 4];
            canvas.text(
                &self.icon_font,
                glyph.encode_utf8(&mut bytes),
                at,
                Self::CHEVRON_PX,
                ink,
            );
        }
    }

    /// The text of a box.
    fn field_text(&self, field: SearchField) -> &str {
        match field {
            SearchField::Query => &self.state.query,
            SearchField::Replace => &self.state.replace_text,
            SearchField::Include => &self.state.include_glob,
            SearchField::Exclude => &self.state.exclude_glob,
        }
    }

    /// Whether the text cursor is in this box, and where.
    fn caret_of(&self, ctx_focused: bool, field: SearchField) -> (bool, usize, bool) {
        let here = ctx_focused && self.focused_field == Some(field);
        (here, self.carets[field.slot()], here && self.select_all)
    }
}

struct PanelLayout {
    chevron: Rect,
    query: Rect,
    btn_case: Rect,
    btn_word: Rect,
    btn_regex: Rect,
    btn_keep: Option<Rect>,
    replace_input: Option<Rect>,
    btn_replace_all: Option<Rect>,
    btn_more: Rect,
    btn_multibuffer: Option<Rect>,
    include_input: Option<Rect>,
    btn_open: Option<Rect>,
    exclude_input: Option<Rect>,
    message_rect: Rect,
    confirm_rect: Option<Rect>,
    confirm_go: Option<Rect>,
    confirm_cancel: Option<Rect>,
    tree_rect: Rect,
}

impl Widget for SearchPanel {
    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let viewport = self.layout_rects(bounds).tree_rect;
        (
            false,
            viewport.contains(point) && self.max_scroll(viewport.height) > 0.0,
        )
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let viewport = self.layout_rects(bounds).tree_rect;
        if !viewport.contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let previous = self.scroll_y;
        self.scroll_y = (previous + delta_px.y).clamp(0.0, self.max_scroll(viewport.height));
        self.scroll_y != previous
    }

    fn focusable(&self) -> bool {
        true
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let layout = self.layout_rects(bounds);
        let of = [
            (Some(layout.btn_case), "Match Case (Alt+C)"),
            (Some(layout.btn_word), "Match Whole Word (Alt+W)"),
            (Some(layout.btn_regex), "Use Regular Expression (Alt+R)"),
            (layout.btn_keep, "Preserve Case (Alt+P)"),
            (layout.btn_replace_all, "Replace All"),
            (Some(layout.btn_more), "Files to Include and Exclude"),
            (layout.btn_open, "Search Only in Open Files (Alt+O)"),
            (Some(layout.chevron), "Toggle Replace"),
        ];
        let of = of.into_iter().find(|(rect, _)| rect.is_some_and(|rect| rect.contains(point)));
        of.map(|(_, text)| text.to_owned())
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(160.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);
        // Unified 36 px PaneHeader: 15 px semibold title + 1 px hairline divider.
        let header_h = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
        let header = Rect::new(bounds.x, bounds.y, bounds.width, header_h);
        SidebarHeader::paint_bar(ctx, header, "Search", header.right() - 12.0);
        let layout = self.layout_rects(bounds);

        // Expand/collapse replace chevron
        self.paint_chevron(
            ctx.canvas,
            Vec2::new(
                layout.chevron.x + (layout.chevron.width - Self::CHEVRON_PX) * 0.5,
                layout.chevron.y + (layout.chevron.height - Self::CHEVRON_PX) * 0.5,
            ),
            self.state.replace_expanded,
            ctx.theme.muted,
        );

        // Query input + toggles
        let (here, caret, all) = self.caret_of(ctx.focused, SearchField::Query);
        Self::paint_input(
            ctx,
            layout.query,
            &self.state.query,
            "Search",
            here,
            Self::QUERY_PAD,
            caret,
            all,
        );
        Self::paint_toggle(ctx, layout.btn_case, "Aa", self.state.options.match_case);
        Self::paint_toggle(ctx, layout.btn_word, "ab", self.state.options.whole_word);
        Self::paint_toggle(ctx, layout.btn_regex, ".*", self.state.options.regex);

        // Collapsible replace row
        if let (Some(rep), Some(all_btn)) = (layout.replace_input, layout.btn_replace_all) {
            let (here, caret, all) = self.caret_of(ctx.focused, SearchField::Replace);
            Self::paint_input(
                ctx,
                rep,
                &self.state.replace_text,
                "Replace",
                here,
                0.0,
                caret,
                all,
            );
            if let Some(keep) = layout.btn_keep {
                Self::paint_toggle(ctx, keep, "AB", self.state.options.keep_case);
            }
            Self::paint_toggle(ctx, all_btn, "All", self.state.pending_confirm.is_some());
        }

        // Scope toggle (...)
        Self::paint_toggle(ctx, layout.btn_more, "...", self.state.scope_expanded);
        if let Some(rect) = layout.btn_multibuffer {
            Self::paint_toggle(ctx, rect, "Open in Multibuffer", false);
        }

        // Collapsible include/exclude globs
        if let (Some(inc), Some(exc)) = (layout.include_input, layout.exclude_input) {
            ctx.canvas.text(
                ctx.font,
                "Files to include",
                Vec2::new(inc.x, inc.y - 14.0),
                Self::SMALL_PX,
                ctx.theme.muted,
            );
            let (here, caret, all) = self.caret_of(ctx.focused, SearchField::Include);
            Self::paint_input(
                ctx,
                inc,
                &self.state.include_glob,
                "e.g. src/**, *.cs",
                here,
                Self::INCLUDE_PAD,
                caret,
                all,
            );
            if let Some(open) = layout.btn_open {
                self.paint_open_toggle(ctx, open);
            }
            ctx.canvas.text(
                ctx.font,
                "Files to exclude",
                Vec2::new(exc.x, exc.y - 14.0),
                Self::SMALL_PX,
                ctx.theme.muted,
            );
            let (here, caret, all) = self.caret_of(ctx.focused, SearchField::Exclude);
            Self::paint_input(
                ctx,
                exc,
                &self.state.exclude_glob,
                "e.g. *.md, test/**",
                here,
                0.0,
                caret,
                all,
            );
        }

        // Status / error message, in as many lines as it takes
        let msg_color = if self.state.error.is_some() {
            ctx.theme.danger
        } else {
            ctx.theme.muted
        };
        let message = self.message_lines(layout.message_rect.width);
        ctx.canvas.clipped(layout.message_rect, |c| {
            for (n, text) in message.iter().enumerate() {
                c.text(
                    ctx.font,
                    text,
                    Vec2::new(
                        layout.message_rect.x,
                        layout.message_rect.y + 3.0 + n as f32 * Self::LINE_H,
                    ),
                    Self::SMALL_PX,
                    msg_color,
                );
            }
        });

        // Explicit Replace All confirmation banner
        if let (Some(box_r), Some(go), Some(cancel), Some(confirm)) = (
            layout.confirm_rect,
            layout.confirm_go,
            layout.confirm_cancel,
            &self.state.pending_confirm,
        ) {
            ctx.canvas.rounded_rect(box_r, 4.0, ctx.theme.elevated);
            ctx.canvas
                .stroke_rect(box_r, 4.0, 1.0, ctx.theme.accent.with_alpha(0.65));
            let lines = wrap_chars(
                &confirm.question(),
                Self::chars_per_line(layout.message_rect.width - 12.0),
            );
            for (n, text) in lines.iter().enumerate() {
                ctx.canvas.text(
                    ctx.font,
                    text,
                    Vec2::new(box_r.x + 6.0, box_r.y + 4.0 + n as f32 * Self::LINE_H),
                    Self::SMALL_PX,
                    ctx.theme.text,
                );
            }
            ctx.canvas.rounded_rect(go, 3.0, ctx.theme.accent);
            let go_sz = ctx.font.measure("Replace", Self::SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                "Replace",
                Vec2::new(go.x + (go.width - go_sz.x) * 0.5, go.y + 3.0),
                Self::SMALL_PX,
                ctx.theme.on_accent,
            );
            ctx.canvas.rounded_rect(cancel, 3.0, ctx.theme.surface);
            ctx.canvas.stroke_rect(cancel, 3.0, 1.0, ctx.theme.border);
            let c_sz = ctx.font.measure("Cancel", Self::SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                "Cancel",
                Vec2::new(cancel.x + (cancel.width - c_sz.x) * 0.5, cancel.y + 3.0),
                Self::SMALL_PX,
                ctx.theme.text,
            );
        }

        // Scrollable grouped results tree (iterates groups directly with O(1) group skipping and
        // zero per-frame String/PathBuf allocations).
        fn fmt_uint<'a>(mut n: usize, suffix: &str, buf: &'a mut [u8; 32]) -> &'a str {
            let mut tmp = [0u8; 20];
            let mut k = 0usize;
            if n == 0 {
                tmp[0] = b'0';
                k = 1;
            } else {
                while n > 0 {
                    tmp[k] = b'0' + (n % 10) as u8;
                    n /= 10;
                    k += 1;
                }
            }
            let mut pos = 0usize;
            for i in (0..k).rev() {
                buf[pos] = tmp[i];
                pos += 1;
            }
            for &b in suffix.as_bytes() {
                if pos < buf.len() {
                    buf[pos] = b;
                    pos += 1;
                }
            }
            std::str::from_utf8(&buf[..pos]).unwrap_or("")
        }

        let tree = layout.tree_rect;
        if self.state.groups.is_empty() && self.state.error.is_none() && !self.state.is_scanning() {
            let cx = tree.x + tree.width * 0.5;
            let cy = tree.y
                + (tree.height * 0.42)
                    .max(56.0)
                    .min((tree.height - 32.0).max(56.0));
            if let Some(ch) = horizon_ui::display::codicon_char("search") {
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                let icons = Font::icons();
                let gw = icons.measure(s, 32.0).x;
                ctx.canvas.text(
                    &icons,
                    s,
                    Vec2::new((cx - gw * 0.5).round(), (cy - 44.0).round()),
                    32.0,
                    ctx.theme.text_dim().with_alpha(0.65),
                );
            }
            let title_font = ctx.font.semibold();
            let (title, hint) = if self.state.query.is_empty() {
                ("Search workspace", "Type a query above to search files.")
            } else {
                (
                    "No search results",
                    "Try a different query or adjust filters.",
                )
            };
            let tw = title_font.measure(title, 15.0).x;
            ctx.canvas.text(
                &title_font,
                title,
                Vec2::new((cx - tw * 0.5).round(), (cy - 4.0).round()),
                15.0,
                ctx.theme.text,
            );
            let room = (tree.width - 36.0).max(40.0);
            let mut hy = cy + 20.0;
            for range in ctx.font.wrap(hint, 12.5, room) {
                let line = &hint[range];
                let lw = ctx.font.measure(line, 12.5).x;
                ctx.canvas.text(
                    ctx.font,
                    line,
                    Vec2::new((cx - lw * 0.5).round(), hy.round()),
                    12.5,
                    ctx.theme.text_dim(),
                );
                hy += ctx.font.line_height(12.5) + 2.0;
            }
            return;
        }
        let first_visible = (self.scroll_y / Self::ROW_H).floor().max(0.0) as usize;
        let arrow_w = Self::CHEVRON_PX + 4.0;
        let mut num_buf = [0u8; 32];
        ctx.canvas.clipped(tree, |c| {
            let mut idx = 0usize;
            let mut flat_idx = 0usize;
            'groups: for group in &self.state.groups {
                let group_rows = 1 + group.shown();
                if idx + group_rows <= first_visible {
                    idx += group_rows;
                    flat_idx += group.matches.len();
                    continue;
                }

                // File header row
                let header_y = tree.y + idx as f32 * Self::ROW_H - self.scroll_y;
                if header_y > tree.bottom() {
                    break;
                }
                if header_y + Self::ROW_H >= tree.y {
                    let row_rect = Rect::new(tree.x, header_y, tree.width, Self::ROW_H);
                    let is_hover = self.hover_row == Some(idx);
                    ListRow::paint_state(c, ctx.theme, row_rect, false, is_hover);
                    self.paint_chevron(
                        c,
                        Vec2::new(tree.x + Self::PAD, header_y + 4.0),
                        !group.collapsed,
                        ctx.theme.text,
                    );
                    let badge = fmt_uint(group.matches.len(), "", &mut num_buf);
                    let b_sz = ctx.font.measure(badge, Self::SMALL_PX);
                    let badge_r = Rect::new(
                        tree.right() - Self::PAD - b_sz.x - 28.0,
                        header_y + 3.0,
                        b_sz.x + 8.0,
                        Self::ROW_H - 6.0,
                    );
                    let place = Rect::new(tree.x + Self::PAD + arrow_w, header_y, badge_r.x - 6.0 - tree.x - Self::PAD - arrow_w, Self::ROW_H);
                    self.paint_file(c, ctx.font, ctx.theme, ctx.scale, &group.relative, place);
                    c.rounded_rect(badge_r, 8.0, ctx.theme.elevated);
                    c.text(
                        ctx.font,
                        badge,
                        Vec2::new(badge_r.x + 4.0, badge_r.y + 1.0),
                        Self::SMALL_PX,
                        ctx.theme.muted,
                    );
                    if is_hover {
                        c.text(
                            ctx.font,
                            "x",
                            Vec2::new(tree.right() - 17.0, header_y + 4.0),
                            Self::SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                }
                idx += 1;

                if group.collapsed {
                    flat_idx += group.matches.len();
                    continue;
                }

                // Match rows inside this group
                // One column for all numbers of a file, as wide as its last and largest.
                let largest = group.matches.last().map_or(1, |last| last.line + 1);
                let digits = largest.checked_ilog10().unwrap_or(0) + 1;
                let ln_w = ctx.font.measure("0", Self::SMALL_PX).x * digits as f32;
                let skip = first_visible.saturating_sub(idx).min(group.matches.len());
                idx += skip;
                flat_idx += skip;
                for item in &group.matches[skip..] {
                    let row_y = tree.y + idx as f32 * Self::ROW_H - self.scroll_y;
                    if row_y > tree.bottom() {
                        break 'groups;
                    }
                    let row_rect = Rect::new(tree.x, row_y, tree.width, Self::ROW_H);
                    let is_hover = self.hover_row == Some(idx);
                    let selected = self.state.selected_index == Some(flat_idx);
                    ListRow::paint_state(c, ctx.theme, row_rect, selected, is_hover);
                    let line_num = fmt_uint(item.line + 1, "", &mut num_buf);
                    let x0 = tree.x + Self::PAD + 14.0;
                    let own_w = ctx.font.measure(line_num, Self::SMALL_PX).x;
                    c.text(
                        ctx.font,
                        line_num,
                        Vec2::new(x0 + ln_w - own_w, row_y + 4.0),
                        Self::SMALL_PX,
                        ctx.theme.muted,
                    );
                    let text_x = x0 + ln_w + NUMBER_GAP;
                    let line_text = item.line_text.as_str();
                    let layout =
                        ctx.font
                            .layout_shared(line_text, Self::SMALL_PX, &TextOptions::default());
                    let start = item.match_start;
                    let end = (start + item.length).min(line_text.len());
                    let on_boundaries = start <= end
                        && line_text.is_char_boundary(start)
                        && line_text.is_char_boundary(end);
                    let (start, end) = if on_boundaries { (start, end) } else { (0, 0) };
                    // The places come from the whole line: a part measured alone loses the space at
                    // its end.
                    let at = |byte: usize| layout.caret(byte).position.x;
                    let from = first_shown(line_text, start, end, tree.right() - text_x, at);
                    let mut left = text_x - at(from);
                    if from > 0 {
                        c.text(
                            ctx.font,
                            "\u{2026}",
                            Vec2::new(text_x, row_y + 4.0),
                            Self::SMALL_PX,
                            ctx.theme.muted,
                        );
                        left += ctx.font.measure("\u{2026}", Self::SMALL_PX).x;
                    }
                    let (hit_x, px_hit) = (left + at(start), (at(end) - at(start)).max(2.0));
                    let preview = (end > start)
                        .then(|| self.state.preview_for(line_text, start, item.length))
                        .flatten();
                    if end > start {
                        let tint = if preview.is_some() {
                            ctx.theme.danger.with_alpha(0.28)
                        } else {
                            ctx.theme.accent.with_alpha(0.3)
                        };
                        c.fill_rect(
                            Rect::new(hit_x, row_y + 3.0, px_hit, Self::ROW_H - 6.0),
                            tint,
                        );
                    }
                    let px_with = preview
                        .as_ref()
                        .map_or(0.0, |with| ctx.font.measure(with, Self::SMALL_PX).x);
                    for (part, x) in [
                        (from..start, left + at(from)),
                        (start..end, hit_x),
                        (end..line_text.len(), left + at(end) + px_with),
                    ] {
                        c.text(
                            ctx.font,
                            &line_text[part],
                            Vec2::new(x, row_y + 4.0),
                            Self::SMALL_PX,
                            ctx.theme.text,
                        );
                    }
                    if let Some(with) = &preview {
                        // What Replace would put there: the match struck through, the new text after it.
                        c.line(
                            Vec2::new(hit_x, row_y + Self::ROW_H * 0.5),
                            Vec2::new(hit_x + px_hit, row_y + Self::ROW_H * 0.5),
                            1.0,
                            ctx.theme.danger,
                        );
                        if px_with > 0.0 {
                            let after_x = hit_x + px_hit;
                            c.fill_rect(
                                Rect::new(after_x, row_y + 3.0, px_with, Self::ROW_H - 6.0),
                                ctx.theme.success.with_alpha(0.28),
                            );
                            c.text(
                                ctx.font,
                                with,
                                Vec2::new(after_x, row_y + 4.0),
                                Self::SMALL_PX,
                                ctx.theme.text,
                            );
                        }
                    }
                    if is_hover {
                        let x_btn = Rect::new(tree.right() - 22.0, row_y + 2.0, 18.0, 20.0);
                        c.fill_rect(
                            Rect::new(
                                x_btn.x - 2.0,
                                row_rect.y,
                                x_btn.width + 6.0,
                                row_rect.height,
                            ),
                            if selected {
                                ctx.theme.selection
                            } else {
                                ctx.theme.hover
                            },
                        );
                        c.text(
                            ctx.font,
                            "x",
                            Vec2::new(x_btn.x + 5.0, x_btn.y + 2.0),
                            Self::SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    idx += 1;
                    flat_idx += 1;
                }
            }
        });
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let max_scroll = self.max_scroll(self.layout_rects(ctx.bounds).tree_rect.height);
            self.scroll_ease.clamp(max_scroll);
            self.scroll_ease.take_needs_frame();
            let next = self
                .scroll_ease
                .step(self.scroll_y, dt, 1.0)
                .clamp(0.0, max_scroll);
            if next != self.scroll_y {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let layout = self.layout_rects(ctx.bounds);

        match &event.event {
            InputEvent::MouseMotion(pos) => {
                if layout.tree_rect.contains(*pos) {
                    let rel_y = pos.y - layout.tree_rect.y + self.scroll_y;
                    let idx = (rel_y / Self::ROW_H).floor() as isize;
                    self.hover_row = usize::try_from(idx).ok().filter(|idx| *idx < self.row_count());
                } else {
                    self.hover_row = None;
                }
            }
            InputEvent::Scroll(scroll) if layout.tree_rect.contains(event.mouse) => {
                let max_scroll = self.max_scroll(layout.tree_rect.height);
                if scroll.unit == ScrollUnit::Lines {
                    let delta = scroll.delta.y * 3.0 * Self::ROW_H;
                    self.scroll_ease.wheel(self.scroll_y, -delta, max_scroll);
                    ctx.request_smooth();
                } else {
                    let delta = scroll.pixels(layout.tree_rect.size()).y;
                    self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                    self.scroll_ease.stop();
                    ctx.redraw();
                }
                ctx.consume();
            }
            InputEvent::Pointer(pointer)
                if pointer.phase == Phase::Down && pointer.button == MouseButton::Left =>
            {
                let pos = pointer.position;
                if !ctx.bounds.contains(pos) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                ctx.redraw();

                if layout.chevron.contains(pos) {
                    self.state.toggle_replace_expanded();
                    return;
                }
                let switches = [
                    (Some(layout.btn_case), Key::C),
                    (Some(layout.btn_word), Key::W),
                    (Some(layout.btn_regex), Key::R),
                    (layout.btn_keep, Key::P),
                    (layout.btn_open, Key::O),
                ];
                for (rect, key) in switches {
                    if rect.is_some_and(|rect| rect.contains(pos)) {
                        self.switch(key);
                        return;
                    }
                }
                if let Some(rect) = layout.btn_multibuffer
                    && rect.contains(pos)
                {
                    self.state.request_multibuffer();
                    ctx.emit(Action::Pressed);
                    return;
                }
                if layout.btn_more.contains(pos) {
                    self.state.toggle_scope_expanded();
                    return;
                }
                if let Some(all) = layout.btn_replace_all
                    && all.contains(pos)
                {
                    self.state.request_replace_all();
                    ctx.emit(Action::Pressed);
                    return;
                }
                if let Some(go) = layout.confirm_go
                    && go.contains(pos)
                {
                    self.pending_confirm_exec = true;
                    self.note(true);
                    ctx.emit(Action::Pressed);
                    return;
                }
                if let Some(cancel) = layout.confirm_cancel
                    && cancel.contains(pos)
                {
                    self.state.cancel_replace_all();
                    return;
                }
                let boxes = [
                    (Some(layout.query), SearchField::Query, Self::QUERY_PAD),
                    (layout.replace_input, SearchField::Replace, 0.0),
                    (layout.include_input, SearchField::Include, Self::INCLUDE_PAD),
                    (layout.exclude_input, SearchField::Exclude, 0.0),
                ];
                for (rect, field, right_pad) in boxes {
                    let Some(rect) = rect else {
                        continue;
                    };
                    if rect.contains(pos) {
                        let at = caret_at_click(
                            &ctx.font,
                            self.field_text(field),
                            self.carets[field.slot()],
                            rect,
                            right_pad,
                            pos.x,
                        );
                        self.focused_field = Some(field);
                        self.carets[field.slot()] = at;
                        self.select_all = false;
                        return;
                    }
                }
                if layout.tree_rect.contains(pos) {
                    // The keys are the results' now: arrows move, Enter opens, Delete dismisses.
                    self.focused_field = None;
                    self.select_all = false;
                    let rel_y = pos.y - layout.tree_rect.y + self.scroll_y;
                    let idx = (rel_y / Self::ROW_H).floor() as isize;
                    if idx < 0 {
                        return;
                    }
                    let Some(row) = self.row_at(idx as usize) else {
                        return;
                    };
                    let dismiss_hit = pos.x >= layout.tree_rect.right() - 24.0;
                    match row {
                        TreeRow::File(at) => {
                            let path = self.state.groups[at].path.clone();
                            if dismiss_hit {
                                self.state.dismiss_file(&path);
                            } else {
                                self.state.toggle_group_collapsed(&path);
                            }
                        }
                        TreeRow::Match { group, item, .. } if dismiss_hit => {
                            let item = &self.state.groups[group].matches[item];
                            let (path, line, column) = (item.path.clone(), item.line, item.column);
                            self.state.dismiss_result(&path, line, column);
                        }
                        TreeRow::Match { flat, .. } => {
                            self.state.select_index(flat);
                            let double = self
                                .last_click
                                .replace((flat, event.time))
                                .is_some_and(|(row, at)| row == flat && event.time - at < DOUBLE_CLICK_SECS);
                            if self.state.activate_selected(double).is_some() {
                                self.note(false);
                                ctx.emit(Action::Selected(flat));
                            }
                        }
                    }
                }
            }
            InputEvent::Text(text) if ctx.focused && !event.modifiers.primary() => {
                let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                if !filtered.is_empty() && self.insert_text(&filtered) {
                    self.mark_active_field_edited();
                    ctx.consume();
                    ctx.emit(Action::Changed);
                    ctx.redraw();
                }
            }
            InputEvent::Paste(text) if ctx.focused => {
                let single_line: String =
                    text.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
                if !single_line.is_empty() && self.insert_text(&single_line) {
                    self.mark_active_field_edited();
                    ctx.consume();
                    ctx.emit(Action::Changed);
                    ctx.redraw();
                }
            }
            InputEvent::Key {
                key, down: true, ..
            } if ctx.focused => {
                let mods = event.modifiers;
                let primary = mods.primary();
                if mods.alt && !primary && !mods.shift && self.switch(*key) {
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                let reach = CaretReach::of(*key, mods);
                match key {
                    Key::A if primary && self.focused_field.is_some() => {
                        self.select_all = true;
                        ctx.consume();
                        ctx.redraw();
                    }
                    Key::Backspace => {
                        if self.focused_field.is_some() {
                            if self.backspace(reach) {
                                self.mark_active_field_edited();
                                ctx.emit(Action::Changed);
                            }
                            ctx.consume();
                            ctx.redraw();
                        }
                    }
                    Key::Delete => {
                        if self.focused_field.is_some() {
                            if self.delete_forward(reach) {
                                self.mark_active_field_edited();
                                ctx.emit(Action::Changed);
                            }
                            ctx.consume();
                            ctx.redraw();
                        } else if self.dismiss_selected() {
                            // With the results focused, Delete takes the match out of what Replace All does.
                            self.reveal_selected(layout.tree_rect);
                            ctx.consume();
                            ctx.redraw();
                        }
                    }
                    Key::Left | Key::Right | Key::Home | Key::End
                        if self.focused_field.is_some() =>
                    {
                        self.move_caret(match (key, reach) {
                            (Key::Left, CaretReach::One) => CaretMove::Left,
                            (Key::Left, CaretReach::Word) => CaretMove::WordLeft,
                            (Key::Right, CaretReach::One) => CaretMove::Right,
                            (Key::Right, CaretReach::Word) => CaretMove::WordRight,
                            (Key::Left | Key::Home, _) => CaretMove::Home,
                            _ => CaretMove::End,
                        });
                        ctx.consume();
                        ctx.redraw();
                    }
                    Key::Enter | Key::KeypadEnter => {
                        if self.focused_field.is_none() {
                            // The results have the keys: Enter opens the selected match.
                            if self.state.activate_selected(true).is_some()
                                && let Some(index) = self.state.selected_index
                            {
                                self.note(false);
                                ctx.emit(Action::Selected(index));
                            }
                        } else {
                            self.pending_search = true;
                            self.note(false);
                            ctx.emit(Action::Submitted(self.state.query.clone()));
                        }
                        ctx.consume();
                        ctx.redraw();
                    }
                    Key::Escape => {
                        if self.state.pending_confirm.is_some() {
                            self.state.cancel_replace_all();
                        } else if self.state.is_scanning() {
                            self.state.cancel();
                        } else {
                            return;
                        }
                        ctx.consume();
                        ctx.redraw();
                    }
                    // In a box they go through what was in it before, and Down leads on to the results.
                    Key::Up | Key::Down if self.step_back(*key == Key::Up) => {
                        ctx.emit(Action::Changed);
                        ctx.consume();
                        ctx.redraw();
                    }
                    Key::Down => {
                        if self.state.select_next().is_some() {
                            self.focused_field = None;
                            self.reveal_selected(layout.tree_rect);
                            ctx.consume();
                            ctx.redraw();
                        }
                    }
                    Key::Up if self.focused_field.is_none() => {
                        if self.is_at_first() {
                            self.focus_query();
                        } else if self.state.select_prev().is_some() {
                            self.reveal_selected(layout.tree_rect);
                        }
                        ctx.consume();
                        ctx.redraw();
                    }
                    Key::Tab => {
                        let next = match self.focused_field {
                            Some(SearchField::Query) if self.state.replace_expanded => {
                                SearchField::Replace
                            }
                            Some(SearchField::Query) if self.state.scope_expanded => {
                                SearchField::Include
                            }
                            Some(SearchField::Replace) if self.state.scope_expanded => {
                                SearchField::Include
                            }
                            Some(SearchField::Include) => SearchField::Exclude,
                            _ => SearchField::Query,
                        };
                        self.focus_field(next, true);
                        ctx.consume();
                        ctx.redraw();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let layout = self.layout_rects(bounds);
        if layout.query.contains(point)
            || layout.replace_input.is_some_and(|r| r.contains(point))
            || layout.include_input.is_some_and(|r| r.contains(point))
            || layout.exclude_input.is_some_and(|r| r.contains(point))
        {
            Some(Cursor::Text)
        } else if bounds.contains(point) {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }
}

/// Between the number of a line and its text.
const NUMBER_GAP: f32 = 10.0;

/// The byte a line is shown from so that the hit `start..end` is in a row `room` wide, `at` the
/// place of a byte: the beginning when it fits, else a word a little before the hit.
fn first_shown(
    text: &str,
    start: usize,
    end: usize,
    room: f32,
    at: impl Fn(usize) -> f32,
) -> usize {
    if at(end) <= room {
        return 0;
    }
    let before = at(start) - (room - (at(end) - at(start))).max(0.0) * 0.35;
    let in_view = |&byte: &usize| byte <= start && at(byte) >= before;
    let words = text.char_indices().filter(|(byte, c)| {
        let last = text[..*byte].chars().next_back();
        !c.is_whitespace() && last.is_some_and(|last| !last.is_alphanumeric())
    });
    words.map(|(byte, _)| byte).find(in_view).unwrap_or(start)
}

#[cfg(test)]
mod row_tests {
    use super::first_shown;

    #[test]
    fn a_hit_far_to_the_right_is_in_view() {
        // Ten units a letter.
        let at = |byte: usize| byte as f32 * 10.0;
        let line = "me.body.velocity = (me.body.velocity.x, this.jump);";
        let start = line.find("this").expect("the hit");
        let end = start + "this.jump".len();
        assert_eq!(first_shown(line, start, end, 1000.0, at), 0);
        let from = first_shown(line, start, end, 200.0, at);
        assert!(from > 0 && from <= start);
        assert!(at(end) - at(from) <= 200.0, "{}", &line[from..]);
        // A hit wider than the row begins at its edge.
        assert_eq!(first_shown(line, start, end, 30.0, at), start);
        // Letters of more than one byte are not cut.
        let line = "\u{e4}\u{e4}\u{e4} \u{e4}\u{e4} hit";
        let start = line.find("hit").expect("the hit");
        assert!(line.is_char_boundary(first_shown(line, start, start + 3, 60.0, at)));
    }
}

#[cfg(test)]
mod arriving_tests {
    use super::*;

    fn hit(file: &str, line: usize) -> SearchResult {
        SearchResult {
            path: PathBuf::from(file),
            relative: file.to_owned(),
            line,
            column: 0,
            length: 3,
            line_text: "hit".to_owned(),
            match_start: 0,
            display_text: String::new(),
        }
    }

    #[test]
    fn hits_are_listed_while_the_search_goes_on_and_the_selected_one_stays() {
        let (tell, runner) = SearchRunner::told();
        let mut state = SearchState { runner, ..SearchState::new() };
        state.show(vec![hit("old.rs", 1)]);
        assert!(!state.poll_results());
        assert_eq!(state.results().len(), 1, "the last results stay until there are others");

        tell.send(SearchSaid::Found(vec![(7, vec![hit("h.rs", 1), hit("h.rs", 4)])])).unwrap();
        assert!(state.poll_results());
        assert!(state.is_scanning() && !state.can_replace());
        assert_eq!(state.summary_text(), "2 matches in 1 file so far...");
        state.select_index(1);

        tell.send(SearchSaid::Found(vec![(2, vec![hit("c.rs", 9)])])).unwrap();
        assert!(state.poll_results());
        let files: Vec<&str> = state.groups().iter().map(|group| group.relative.as_str()).collect();
        assert_eq!(files, ["c.rs", "h.rs"], "in the order of the folder, whichever was read first");
        assert_eq!(state.selected_index(), Some(2));

        let results = vec![hit("a.rs", 1), hit("c.rs", 9), hit("h.rs", 1), hit("h.rs", 4)];
        tell.send(SearchSaid::Done(SearchOutcome { results, ..SearchOutcome::default() })).unwrap();
        assert!(state.poll_results());
        assert!(!state.is_scanning());
        assert_eq!((state.results().len(), state.selected_index()), (4, Some(3)));
    }

    #[test]
    fn what_was_dismissed_doesnt_come_back_while_the_search_goes_on() {
        let (tell, runner) = SearchRunner::told();
        let mut state = SearchState { runner, ..SearchState::new() };
        let places = |state: &SearchState| -> Vec<_> {
            state.results().iter().map(|hit| (hit.relative.clone(), hit.line)).collect()
        };
        tell.send(SearchSaid::Found(vec![(1, vec![hit("a.rs", 1), hit("a.rs", 2)]), (2, vec![hit("b.rs", 1)])])).unwrap();
        assert!(state.poll_results());
        assert!(state.dismiss_result(Path::new("a.rs"), 1, 0) && state.dismiss_file(Path::new("b.rs")));
        tell.send(SearchSaid::Found(vec![(3, vec![hit("c.rs", 5)])])).unwrap();
        assert!(state.poll_results());
        let left = [("a.rs".to_owned(), 2), ("c.rs".to_owned(), 5)];
        assert_eq!(places(&state), left);
        let results = vec![hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 1), hit("c.rs", 5)];
        tell.send(SearchSaid::Done(SearchOutcome { results, ..SearchOutcome::default() })).unwrap();
        assert!(state.poll_results());
        assert_eq!(places(&state), left);

        // The next search finds them again.
        state.remember_search(&[]);
        state.show(vec![hit("a.rs", 1)]);
        assert_eq!(state.results().len(), 1);
    }

    #[test]
    fn a_file_is_shown_by_its_name_with_its_folder_behind_it() {
        assert_eq!(name_and_folder("src/app/main.rs"), ("main.rs", "src/app"));
        assert_eq!(name_and_folder("src\\main.rs"), ("main.rs", "src"));
        assert_eq!(name_and_folder("Cargo.toml"), ("Cargo.toml", ""));
    }

    #[test]
    fn a_row_of_the_list_is_found_with_files_folded_up() {
        let mut panel = SearchPanel::new();
        panel.state.show(vec![hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 1), hit("b.rs", 4), hit("c.rs", 5)]);
        panel.state.toggle_group_collapsed(Path::new("b.rs"));
        let a = |item, flat| TreeRow::Match { group: 0, item, flat };
        let rows = [TreeRow::File(0), a(0, 0), a(1, 1), TreeRow::File(1), TreeRow::File(2), TreeRow::Match { group: 2, item: 0, flat: 4 }];
        assert_eq!(panel.row_count(), rows.len());
        assert_eq!((0..=rows.len()).map_while(|row| panel.row_at(row)).collect::<Vec<_>>(), rows);
        let places: Vec<_> = (0..6).map(|flat| panel.row_of(flat)).collect();
        assert_eq!(places, [Some(1), Some(2), None, None, Some(5), None]);
    }
}
