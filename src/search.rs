//! Hex Find & Replace across the active editor and workspace files.
//!
//! Direct Rust port of C# `Hex.Core/Search/*` and `Hex.Dawn/Code/DawnScene.Search*.cs`.
//! Exposes a pure headless model ([`SearchState`]), cancellable workspace
//! scanning ([`SearchRunner`], [`search_workspace`]), targeted BOM/encoding-preserving replacement
//! ([`replace_in`]), and the view Search ([`SearchPanel`]).
//!
//! Actual editor buffer ownership stays with the editor owner: open-buffer searches read snapshots
//! passed in, and replacements delegate open files to caller callbacks. The find box of a file is the code editor's own.

mod engine;
mod glob;
mod hits;
mod panel;
mod quick_open;
mod script_symbols;

pub use engine::{
    ClosedFiles, FileGroup, LeftOut, MAX_READ_BYTES, MAX_READ_BYTES_LARGE, MOST_FOUND, OpenText, ReplacedFile, SearchOutcome,
    SearchRequest, SearchResult, SearchRunner, SearchSaid,
    WalkedFile, all_matches_into, build_regex, group_results, is_text_file, is_whole_word, is_word_char,
    normalize_path_key, relative_to, replace_in, replace_in_file, replace_in_open, replace_in_text,
    replacement_text, search_workspace, walk_quick_open_files, walk_text_files,
};
pub use glob::{Excludes, Glob, IgnoreFile, Scope, USUAL_FILES_EXCLUDE, USUAL_SEARCH_EXCLUDE};
pub use horizon_text::FindOptions;
pub use panel::{Search, SearchPanel};
pub use quick_open::{
    FileArena, GO_TO_ALL_MOST, IndexedFile, QuickOpenFile, QuickOpenMode, QuickOpenSymbol,
    SYMBOL_INDEX_MAX_BYTES, SYMBOL_INDEX_MAX_SYMBOLS, SymbolEntry, SymbolKind, SymbolsLeftOut, compare_go_to_all,
    extract_document_symbols, filter_files, filter_indexed_files, filter_symbols,
    filter_symbols_cancellable, first_document_symbols, fuzzy_score, go_to_all, has_symbol_outline,
    index_files, index_symbols_in_parts, index_workspace_symbols, loose_score, name_score,
    parse_quick_open_query, recency_weights, split_container,
};

use crate::bridge::{ActionQueue, AppAction, DocumentLocation};
use crate::words::counted;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// The command the "Open in Multibuffer" button asks the host for (C# `OpenSearchMultibuffer`).
pub const OPEN_MULTIBUFFER_COMMAND: &str = "search.open_multibuffer";

/// Debounce wait before triggering Find in Files while typing (`DawnScene.SEARCH_WAIT`).
pub const SEARCH_DEBOUNCE_SECS: f32 = 0.25;

/// Summary of an explicit confirmation prompt before Replace All writes edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceConfirmation {
    pub match_count: usize,
    pub file_count: usize,
    pub replacement: String,
    /// The search ended at [`MOST_FOUND`], so there are more of them than are listed.
    pub is_part: bool,
}

/// A Replace All that has changed the open files and still has to write the closed ones.
#[derive(Debug)]
pub struct ReplacingAll {
    done: Vec<ReplacedFile>,
    closed: ClosedFiles,
    /// Path key -> the name a file is listed under.
    relative_of: HashMap<String, String>,
}

impl ReplacingAll {
    /// How many files are still to be written.
    #[must_use]
    pub fn files_left(&self) -> usize {
        self.closed.len()
    }

    /// Writes them, see [`ClosedFiles::write`]. Can run on any thread.
    pub fn write(&mut self, keep: impl FnMut(&Path, &str) -> Result<(), String>) {
        self.done.extend(std::mem::take(&mut self.closed).write(keep));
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
        many => format!("the workspace ({})", counted(many.len(), "folder")),
    }
}

fn hits_said(count: usize) -> String {
    counted(count, "hit")
}

fn files_said(count: usize) -> String {
    counted(count, "file")
}

impl ReplaceConfirmation {
    /// The question Replace All asks (`search.replace_ask`).
    pub fn question(&self) -> String {
        let mut asks = format!(
            "Replace {} in {} with '{}'? Open files can be undone and stay unsaved. All other files are saved immediately, Time Machine keeps their previous version.",
            hits_said(self.match_count),
            files_said(self.file_count),
            self.replacement
        );
        if self.is_part {
            asks += &format!(" There are more hits than the {MOST_FOUND} that a search lists, and those stay as they are.");
        }
        asks
    }
}

/// What the line under the fields says before anything was looked for.
pub const SEARCH_HINT: &str = "Looks through every file of the project. References to a name are listed here too.";

/// How many matches are listed while a search still goes on. Each frame that brings some lists them all anew.
const MOST_ARRIVING: usize = 2_000;

/// What the results become with the text that is there to replace them.
#[derive(Clone, Debug)]
pub struct Becomes {
    with: String,
    options: FindOptions,
    query: String,
    /// Made from the query, for one that is a regular expression.
    regex: Option<regex::Regex>,
}

impl PartialEq for Becomes {
    fn eq(&self, other: &Self) -> bool {
        (&self.with, self.options, &self.query) == (&other.with, other.options, &other.query)
    }
}

impl Becomes {
    /// What one becomes, as much of it as fits a row. `None` for one whose lines aren't known.
    pub fn of(&self, result: &SearchResult) -> Option<String> {
        let (text, start, length) = match &result.over_lines {
            Some(over) if over.text.is_empty() => return None,
            Some(over) => (over.text.as_str(), 0, over.text.len()),
            None => (result.line_text.as_str(), result.match_start, result.length),
        };
        let with = replacement_text(text, start, length, &self.with, self.regex.as_ref(), self.options);
        Some(match with.split_once('\n') {
            Some((first, _)) => format!("{first}\u{2026}"),
            None => with,
        })
    }
}

/// Where the file of a result comes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenResult {
    /// In the tab for looking at files.
    Preview,
    /// In a tab that stays.
    Tab,
    /// Beside the file in use.
    Beside,
}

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
    /// Whether files are searched too that are usually too large.
    reads_large: bool,
    options: FindOptions,
    /// The field for what comes in place of a hit has the keyboard, so the hits show what they become even without a text in it.
    is_replacing: bool,
    scope_expanded: bool,
    excludes: Excludes,
    debounce_remaining: Option<f32>,
    runner: SearchRunner,
    /// The list shows them as they are here, so another list of them is another one.
    results: Rc<Vec<SearchResult>>,
    /// What the running search has found by the place of its file. Empty before it found anything, while the results
    /// of the last one are still listed.
    arriving: BTreeMap<usize, Vec<SearchResult>>,
    /// The matches and files somebody took out since the search began. It still tells of them.
    dismissed: HashSet<(String, Option<(usize, usize)>)>,
    groups: Rc<Vec<FileGroup>>,
    collapsed_keys: HashSet<String>,
    selected_index: Option<usize>,
    /// Somebody went to the selected one, and it isn't only lit because it is the first.
    is_picked: bool,
    /// The selected one was opened.
    is_visited: bool,
    error: Option<String>,
    truncated: bool,
    files_scanned: usize,
    left_out: LeftOut,
    /// How long the last search took.
    took: Option<Duration>,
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
            reads_large: false,
            options: FindOptions::default(),
            is_replacing: false,
            scope_expanded: false,
            excludes: Excludes::usual(),
            debounce_remaining: None,
            runner: SearchRunner::new(),
            results: Rc::default(),
            arriving: BTreeMap::new(),
            dismissed: HashSet::new(),
            groups: Rc::default(),
            collapsed_keys: HashSet::new(),
            selected_index: None,
            is_picked: false,
            is_visited: false,
            error: None,
            truncated: false,
            files_scanned: 0,
            left_out: LeftOut::default(),
            took: None,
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

    /// The files that the last search didn't look into.
    pub fn left_out(&self) -> LeftOut {
        self.left_out
    }

    /// Whether files are searched too that are usually too large.
    pub fn reads_large(&self) -> bool {
        self.reads_large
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
        self.forget();
        self.debounce_remaining = if searched && !self.query.is_empty() {
            Some(SEARCH_DEBOUNCE_SECS)
        } else {
            self.debounce_remaining
        };
    }

    /// Lists nothing any more, as if nothing had been looked for.
    fn forget(&mut self) {
        self.results = Rc::default();
        self.groups = Rc::default();
        self.selected_index = None;
        self.error = None;
        self.truncated = false;
        self.files_scanned = 0;
        self.left_out = LeftOut::default();
        self.last_search = None;
        self.last_regex = None;
        self.scan_started_at = None;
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
            self.pending_confirm = None;
            self.debounce_remaining = Some(SEARCH_DEBOUNCE_SECS);
        }
    }

    pub fn set_exclude_glob(&mut self, glob: impl Into<String>) {
        let next = glob.into();
        if self.exclude_glob != next {
            self.exclude_glob = next;
            self.pending_confirm = None;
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

    /// Searches the files too that are usually too large, or leaves them out again.
    pub fn toggle_reads_large(&mut self) {
        self.reads_large = !self.reads_large;
        self.pending_confirm = None;
        if !self.query.is_empty() {
            self.debounce_remaining = Some(0.0);
        }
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
            self.forget();
            return;
        }
        self.remember_search(roots);
        self.runner.start(self.request(roots), open_buffers.clone());
    }

    fn request(&self, roots: &[PathBuf]) -> SearchRequest {
        SearchRequest {
            roots: roots.to_vec(),
            query: self.query.clone(),
            options: self.options,
            include: self.include_glob.clone(),
            exclude: self.exclude_glob.clone(),
            only_open: self.only_open,
            reads_large: self.reads_large,
            excludes: self.excludes.clone(),
        }
    }

    /// Runs a synchronous search (useful for deterministic headless callers).
    pub fn search_sync(&mut self, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) {
        self.debounce_remaining = None;
        self.pending_confirm = None;
        self.runner.cancel();
        if self.query.is_empty() {
            self.forget();
            return;
        }
        self.remember_search(roots);
        let outcome = search_workspace(&self.request(roots), open_buffers, None);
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

    /// Lists other results. What somebody went to stays selected when it is still among them, else the first one is, whichever
    /// file was read first.
    fn show(&mut self, mut results: Vec<SearchResult>) {
        if !self.dismissed.is_empty() {
            results.retain(|result| {
                let file = normalize_path_key(&result.path);
                let place = (file.clone(), Some((result.line, result.column)));
                !self.dismissed.contains(&place) && !self.dismissed.contains(&(file, None))
            });
        }
        let place = |result: &SearchResult| (result.path.clone(), result.line, result.column);
        let selected = self.selected_index.filter(|_| self.is_picked || self.is_visited);
        let selected = selected.and_then(|at| self.results.get(at)).map(place);
        self.results = Rc::new(results);
        self.rebuild_groups();
        let kept = selected.and_then(|selected| self.results.iter().position(|result| place(result) == selected));
        self.is_picked &= kept.is_some();
        self.is_visited &= kept.is_some();
        self.selected_index = kept.or((!self.results.is_empty()).then_some(0));
    }

    fn apply_outcome(&mut self, outcome: SearchOutcome) {
        self.arriving.clear();
        self.error = outcome.error;
        self.truncated = outcome.truncated;
        self.files_scanned = outcome.files_scanned;
        self.left_out = outcome.left_out;
        self.took = Some(outcome.took);
        self.show(outcome.results);
    }

    fn rebuild_groups(&mut self) {
        let mut groups = group_results(&self.results);
        if !self.collapsed_keys.is_empty() {
            for g in &mut groups {
                g.collapsed = self.collapsed_keys.contains(&normalize_path_key(&g.path));
            }
        }
        self.groups = Rc::new(groups);
    }

    // --- Result management & navigation ---

    pub fn toggle_group_collapsed(&mut self, path: &Path) {
        let key = normalize_path_key(path);
        if !self.collapsed_keys.remove(&key) {
            self.collapsed_keys.insert(key.clone());
        }
        for g in Rc::make_mut(&mut self.groups) {
            if normalize_path_key(&g.path) == key {
                g.collapsed = !g.collapsed;
            }
        }
    }

    /// Dismisses a single match row so Replace All will leave it untouched.
    pub fn dismiss_result(&mut self, path: &Path, line: usize, column: usize) -> bool {
        let key = normalize_path_key(path);
        let before = self.results.len();
        Rc::make_mut(&mut self.results).retain(|r| {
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
        Rc::make_mut(&mut self.results).retain(|r| normalize_path_key(&r.path) != key);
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
        self.is_picked = true;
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
        self.is_picked = true;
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
        self.is_picked = true;
        Some(self.results[prev].location())
    }

    /// Queues the opening of the selected result and returns it.
    pub fn activate_selected(&mut self, how: OpenResult) -> Option<AppAction> {
        let idx = self.selected_index?;
        let item = self.results.get(idx)?;
        let (path, line, column) = (item.path.clone(), item.line, item.column);
        let action = match how {
            OpenResult::Preview => AppAction::PreviewFile { path, at: Some((line, column)) },
            OpenResult::Tab => AppAction::OpenFileAt { path, line, column },
            OpenResult::Beside => AppAction::OpenBeside { path, at: Some((line, column)) },
        };
        self.actions.push(action.clone());
        self.is_visited = true;
        Some(action)
    }

    /// Opens the next match to look at it, or the one before. The first time it is the one that is lit already. `false`
    /// when there is none.
    fn step(&mut self, forward: bool) -> bool {
        if !forward {
            self.select_prev();
        } else if self.is_visited || self.selected_index.is_none() {
            self.select_next();
        }
        self.activate_selected(OpenResult::Preview).is_some()
    }

    fn clamp_selection(&mut self) {
        self.selected_index = if self.results.is_empty() {
            None
        } else {
            Some(self.selected_index.unwrap_or(0).min(self.results.len() - 1))
        };
    }

    // --- Replacement preview & explicit user-triggered edits ---

    /// What a match will become under the replace box, as much of it as fits a row. `None` while the replace row is
    /// closed or nothing was searched.
    pub fn replace_preview(&self, result: &SearchResult) -> Option<String> {
        self.becomes()?.of(result)
    }

    /// The same for all matches. `None` while the replace row is closed or nothing was searched.
    pub fn becomes(&self) -> Option<Becomes> {
        if self.replace_text.is_empty() && !self.is_replacing {
            return None;
        }
        let (query, _) = self.last_search.as_ref()?;
        Some(Becomes {
            with: self.replace_text.clone(),
            options: self.options,
            query: query.clone(),
            regex: self.last_regex.clone(),
        })
    }

    /// Explicitly replaces one listed match (leaving open buffers owned by the editor via
    /// `open_text` / `rewrite_open`). A closed file is only written after `keep` has kept its text.
    pub fn replace_single<FOpen, FRewrite, FKeep>(
        &mut self,
        index: usize,
        open_text: FOpen,
        rewrite_open: FRewrite,
        keep: FKeep,
    ) -> Option<ReplacedFile>
    where
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
        FKeep: FnMut(&Path, &str) -> Result<(), String>,
    {
        self.replace_single_checked(index, |_| None, open_text, rewrite_open, keep)
    }

    /// [`Self::replace_single`] that first asks `stale` about the match's file: a returned reason
    /// leaves the file untouched and is reported in the status line (the host passes what it knows
    /// of unsaved edits and files changed on disk since the scan).
    pub fn replace_single_checked<FStale, FOpen, FRewrite, FKeep>(
        &mut self,
        index: usize,
        mut stale: FStale,
        open_text: FOpen,
        rewrite_open: FRewrite,
        keep: FKeep,
    ) -> Option<ReplacedFile>
    where
        FStale: FnMut(&Path) -> Option<String>,
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
        FKeep: FnMut(&Path, &str) -> Result<(), String>,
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
            keep,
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
            is_part: self.truncated,
        });
        self.pending_confirm.as_ref()
    }

    /// Dismisses a pending Replace All confirmation prompt without modifying any file.
    pub fn cancel_replace_all(&mut self) {
        self.pending_confirm = None;
    }

    /// Begins Replace All after explicit user confirmation (`DawnScene.ReplaceListed`).
    /// Open buffers are updated via `rewrite_open` so the editor keeps undo/dirty ownership. The closed files are still to be
    /// written with [`ReplacingAll::write`], and [`Self::finish_replace_all`] says what came of it.
    ///
    /// First asks `stale` about every listed file. A returned
    /// reason leaves that file entirely untouched (no write to disk, no change to a buffer) and is
    /// reported in one status line, so a file edited or changed on disk after the scan is never
    /// overwritten from out-of-date match positions. The host should search again afterwards.
    pub fn begin_replace_all<FStale, FOpen, FRewrite>(
        &mut self,
        mut stale: FStale,
        open_text: FOpen,
        rewrite_open: FRewrite,
    ) -> Option<ReplacingAll>
    where
        FStale: FnMut(&Path) -> Option<String>,
        FOpen: FnMut(&Path) -> Option<String>,
        FRewrite: FnMut(&Path, String),
    {
        self.pending_confirm = None;
        let (query, options) = self.last_search.clone()?;
        if self.results.is_empty() {
            return None;
        }
        let with = self.replace_text.clone();

        let mut skipped: Vec<(String, String)> = Vec::new();
        let mut skipped_keys: HashSet<String> = HashSet::new();
        let mut taken: Vec<SearchResult> = Vec::with_capacity(self.results.len());
        for item in self.results.iter() {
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
                    "Left {} alone: {}{}",
                    crate::words::counted(skipped.len(), "file"),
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

        let relative_of = taken
            .iter()
            .map(|item| (normalize_path_key(&item.path), item.relative.clone()))
            .collect();
        let (done, closed) = replace_in_open(&taken, &query, &with, options, open_text, rewrite_open);
        Some(ReplacingAll { done, closed, relative_of })
    }

    /// Reports a Replace All whose files have been written, every one that wasn't by its name.
    pub fn finish_replace_all(&mut self, all: ReplacingAll) -> Vec<ReplacedFile> {
        let ReplacingAll { done, relative_of, .. } = all;
        let mut total_replaced = 0usize;
        let mut files_changed = 0usize;
        let mut files_failed = 0usize;
        for file in &done {
            if let Some(err) = &file.error {
                files_failed += 1;
                let shown = relative_of
                    .get(&normalize_path_key(&file.path))
                    .cloned()
                    .unwrap_or_else(|| file.path.display().to_string());
                self.actions.push(AppAction::StatusMessage {
                    text: format!("Could not write {shown}: {err}"),
                    is_error: true,
                });
            } else if file.count > 0 {
                total_replaced += file.count;
                files_changed += 1;
            }
        }
        let label = hits_said(total_replaced);
        let files_label = files_said(files_changed);
        // The status bar shows only this last one, the names are in Output.
        let failed = match files_failed {
            0 => String::new(),
            _ => format!("; {} not changed, see Output", files_said(files_failed)),
        };
        self.actions.push(AppAction::StatusMessage {
            text: format!("Replaced {label} in {files_label}{failed}"),
            is_error: total_replaced == 0 || files_failed > 0,
        });
        // Clear replaced entries; caller should trigger `search_now` with fresh open buffers.
        self.results = Rc::default();
        self.groups = Rc::default();
        self.selected_index = None;
        done
    }

    /// What wasn't searched and why, `""` when all of it was. Files without text are only of interest where nothing was found.
    pub fn left_out_text(&self) -> String {
        if self.is_scanning() || self.last_search.is_none() {
            return String::new();
        }
        let binary = if self.results.is_empty() { self.left_out.binary } else { 0 };
        let left_out = LeftOut { binary, ..self.left_out };
        let most_read = if self.reads_large { MAX_READ_BYTES_LARGE } else { MAX_READ_BYTES };
        left_out.says(most_read, "not searched")
    }

    /// What the line under the fields says: the mistake in a regular expression, that it is looking, how many hits there are in
    /// how many files or that there are none, and the hint before anything was looked for.
    pub fn summary_text(&self) -> String {
        if let Some(err) = &self.error {
            return format!("Invalid regular expression: {err}");
        }
        if self.is_scanning() {
            if self.results.len() >= MOST_ARRIVING {
                let matches = self.arriving.values().map(Vec::len).sum();
                return format!("{} in {} so far...", hits_said(matches), files_said(self.arriving.len()));
            }
            if !self.arriving.is_empty() {
                return format!("{} in {} so far...", hits_said(self.results.len()), files_said(self.groups.len()));
            }
            return format!("Searching for '{}' in {}...", self.query, self.where_label);
        }
        if self.query.is_empty() || self.last_search.is_none() {
            return SEARCH_HINT.to_owned();
        }
        if self.results.is_empty() && self.only_open {
            return "No hits in the files that are open.".to_owned();
        }
        if self.results.is_empty() {
            return "No hits. The fields for files and the setting search_exclude can leave some out.".to_owned();
        }
        let more = if self.truncated { ", and there are more" } else { "" };
        let files = counted(self.groups.len(), if self.only_open { "open file" } else { "file" });
        format!("{} in {files}{more}", hits_said(self.results.len()))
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
            over_lines: None,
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
        assert_eq!(state.summary_text(), "2 hits in 1 file so far...");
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
    fn the_first_hit_is_lit_whichever_file_was_read_first() {
        let (tell, runner) = SearchRunner::told();
        let mut state = SearchState { runner, ..SearchState::new() };
        tell.send(SearchSaid::Found(vec![(7, vec![hit("h.rs", 1)])])).unwrap();
        assert!(state.poll_results());
        assert_eq!(state.selected_index(), Some(0));
        let results = vec![hit("a.rs", 1), hit("h.rs", 1)];
        tell.send(SearchSaid::Done(SearchOutcome { results, ..SearchOutcome::default() })).unwrap();
        assert!(state.poll_results());
        assert_eq!(state.selected_index(), Some(0), "nobody went to the one of h.rs");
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
}
