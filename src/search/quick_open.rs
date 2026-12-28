//! QuickOpen go-to-file (`Ctrl+P`), `:line[:col]`, `@symbol`, and `#workspace_symbol` filtering.
//!
//! Pure data/scoring helpers (no command palette duplication) feeding real workspace files and
//! declarations back to `app.rs` through `bridge::AppAction`. Mirrors C# `DawnScene.GoToAll.cs`.

use crate::bridge::AppAction;
use crate::search::engine::{LeftOut, MAX_READ_BYTES_LARGE, background_workers, normalize_path_key, relative_to};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Default cap for QuickOpen / Go to All result lists (`DawnScene.GO_TO_ALL_MOST`).
pub const GO_TO_ALL_MOST: usize = 200;

/// Kind of declaration surfaced by `@` (document) and `#` (workspace) symbol search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Class,
    Interface,
    Struct,
    Enum,
    Trait,
    Function,
    Method,
    Property,
    Field,
    Constant,
    Variable,
    Module,
    /// An entity of a scene or a prefab.
    Entity,
    /// What a script does when something happens, `on ready`.
    Event,
    /// `impl` of a type that is declared elsewhere.
    Implementation,
    Other,
}

impl SymbolKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Trait => "trait",
            Self::Function => "function",
            Self::Method => "method",
            Self::Property => "property",
            Self::Field => "field",
            Self::Constant => "constant",
            Self::Variable => "variable",
            Self::Module => "module",
            Self::Entity => "entity",
            Self::Event => "event",
            Self::Implementation => "impl",
            Self::Other => "symbol",
        }
    }

    /// The kind as C#'s index says it (`HexSymbol.Kind`), what Go to All's lists and scores go by.
    pub const fn index_kind(self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Interface | Self::Trait => "interface",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Function | Self::Method => "method",
            Self::Property => "property",
            Self::Field | Self::Constant => "field",
            Self::Variable => "variable",
            Self::Module => "namespace",
            Self::Entity => "entity",
            Self::Event => "event",
            Self::Implementation => "impl",
            Self::Other => "other",
        }
    }

    /// Whether Go to All lists this kind (`HexCodeIndex.GoesToAll`), the types and members of code.
    pub const fn goes_to_all(self) -> bool {
        !matches!(self, Self::Module | Self::Event | Self::Implementation | Self::Other)
    }

    /// Whether a name comes from there, what Go to Definition goes to.
    pub const fn is_declaration(self) -> bool {
        !matches!(self, Self::Event | Self::Implementation | Self::Other)
    }

    /// What a kind adds to a name's score, types before members before values (`HexCodeIndex.KindScore`).
    pub const fn kind_score(self) -> i32 {
        match self {
            Self::Class | Self::Interface | Self::Trait | Self::Struct | Self::Enum => 6,
            Self::Function | Self::Method | Self::Entity => 4,
            Self::Property => 3,
            Self::Module => 2,
            _ => 0,
        }
    }
}

/// One symbol declaration inside a file (0-based `line` and UTF-8 byte `column`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolEntry {
    pub name: String,
    pub container: String,
    pub kind: SymbolKind,
    pub path: PathBuf,
    pub relative: String,
    pub line: usize,
    pub column: usize,
}

impl SymbolEntry {
    /// The line under a declaration, `go_to_all.detail` / `go_to_all.detail_top` of the C# strings.
    pub fn detail(&self) -> String {
        if self.container.is_empty() {
            format!(
                "{}   {}:{}",
                self.kind.label(),
                self.relative,
                self.line + 1
            )
        } else {
            format!(
                "{} in {}   {}:{}",
                self.kind.label(),
                self.container,
                self.relative,
                self.line + 1
            )
        }
    }

    pub fn to_action(&self) -> AppAction {
        AppAction::OpenFileAt {
            path: self.path.clone(),
            line: self.line,
            column: self.column,
        }
    }
}

/// Parsed QuickOpen query mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickOpenMode {
    /// `:line[:col]` jump inside the active document (0-based line and column).
    GoToLine { line: usize, column: Option<usize> },
    /// `@query` filter over symbols in the active document.
    DocumentSymbols { query: String },
    /// `#query` filter over symbols across the workspace.
    WorkspaceSymbols { query: String },
    /// File name / path fuzzy search with optional `:line[:col]` suffix.
    Files {
        query: String,
        line: Option<usize>,
        column: Option<usize>,
    },
}

/// Parses a QuickOpen input string into its mode and 0-based `:line[:col]` suffix if present.
pub fn parse_quick_open_query(raw: &str) -> QuickOpenMode {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('@') {
        return QuickOpenMode::DocumentSymbols {
            query: rest.trim().to_owned(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix('#') {
        return QuickOpenMode::WorkspaceSymbols {
            query: rest.trim().to_owned(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix(':') {
        let (line, column) = parse_line_col(rest);
        return QuickOpenMode::GoToLine {
            line: line.unwrap_or(0),
            column,
        };
    }
    if let Some(colon) = trimmed.rfind(':') {
        let suffix = &trimmed[colon + 1..];
        let (line, col) = parse_line_col(suffix);
        if line.is_some() {
            // Handle `file:line:col` where `rfind(':')` landed on `:col`.
            let before = &trimmed[..colon];
            if let Some(prev_colon) = before.rfind(':') {
                let maybe_line = &before[prev_colon + 1..];
                if let Ok(l1) = maybe_line.parse::<usize>()
                    && let Ok(c1) = suffix.parse::<usize>()
                    && !before[..prev_colon].is_empty()
                {
                    return QuickOpenMode::Files {
                        query: before[..prev_colon].trim().to_owned(),
                        line: Some(l1.saturating_sub(1)),
                        column: Some(c1.saturating_sub(1)),
                    };
                }
            }
            return QuickOpenMode::Files {
                query: before.trim().to_owned(),
                line,
                column: col,
            };
        }
    }
    QuickOpenMode::Files {
        query: trimmed.to_owned(),
        line: None,
        column: None,
    }
}

/// Ranked QuickOpen file match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickOpenFile {
    pub path: PathBuf,
    pub relative: String,
    pub file_name: String,
    pub score: i32,
    pub match_indices: Vec<usize>,
}

impl QuickOpenFile {
    pub fn to_action(&self, line: Option<usize>, column: Option<usize>) -> AppAction {
        match line {
            Some(l) => AppAction::OpenFileAt {
                path: self.path.clone(),
                line: l,
                column: column.unwrap_or(0),
            },
            None => AppAction::OpenFile(self.path.clone()),
        }
    }
}

/// Ranked QuickOpen symbol match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickOpenSymbol {
    pub entry: SymbolEntry,
    pub score: i32,
    pub match_indices: Vec<usize>,
}

impl QuickOpenSymbol {
    pub fn to_action(&self) -> AppAction {
        self.entry.to_action()
    }
}

/// Compact ASCII character-presence bitmask for O(1) fuzzy subsequence pre-filtering.
///
/// Maps `a..=z` / `A..=Z` to bits `0..26`, `0..=9` to bits `26..36`, common path/symbol
/// punctuation to bits `36..46`, and remaining ASCII bytes to bit `46`.
#[inline]
pub(crate) fn ascii_char_mask(bytes: &[u8]) -> u64 {
    let mut mask = 0u64;
    for &b in bytes {
        let bit = match b.to_ascii_lowercase() {
            b'a'..=b'z' => (b.to_ascii_lowercase() - b'a') as u32,
            b'0'..=b'9' => 26 + (b - b'0') as u32,
            b'/' => 36,
            b'\\' => 37,
            b'_' => 38,
            b'-' => 39,
            b'.' => 40,
            b':' => 41,
            b' ' => 42,
            b'+' => 43,
            b'#' => 44,
            b'@' => 45,
            b if b < 0x80 => 46,
            _ => continue,
        };
        mask |= 1u64 << bit;
    }
    mask
}

/// Zero-allocation ASCII case-insensitive subsequence scorer.
/// Returns `Some(score)` if every byte in `q_lo` (already ASCII-lowercased with whitespace stripped)
/// appears in `cand` in order.
#[inline]
fn fuzzy_score_ascii_bytes(cand: &[u8], q_lo: &[u8]) -> Option<i32> {
    if q_lo.is_empty() {
        return Some(0);
    }
    let mut score = 0i32;
    let mut ci = 0usize;
    let mut last_match: Option<usize> = None;

    for &qc in q_lo {
        let mut found = None;
        let mut idx = ci;
        while idx < cand.len() {
            if cand[idx].to_ascii_lowercase() == qc {
                found = Some(idx);
                break;
            }
            idx += 1;
        }
        let idx = found?;

        let mut bonus = 10i32;
        if idx == 0 {
            bonus += 24;
        } else {
            let prev = cand[idx - 1];
            if matches!(prev, b'/' | b'\\' | b'_' | b'-' | b'.' | b':' | b' ') {
                bonus += 18;
            } else if prev.is_ascii_lowercase() && cand[idx].is_ascii_uppercase() {
                bonus += 14;
            }
        }
        if let Some(prev_idx) = last_match {
            if idx == prev_idx + 1 {
                bonus += 16;
            } else {
                bonus -= ((idx - prev_idx - 1) as i32).min(12);
            }
        }
        score += bonus;
        last_match = Some(idx);
        ci = idx + 1;
    }

    score -= (cand.len() as i32 / 8).min(20);
    Some(score)
}

/// Zero-allocation ASCII fuzzy score + index computation for winning candidates.
fn fuzzy_score_ascii_with_indices(cand: &[u8], query: &str) -> Option<(i32, Vec<usize>)> {
    let mut indices = Vec::with_capacity(query.len());
    let mut score = 0i32;
    let mut ci = 0usize;
    let mut last_match: Option<usize> = None;
    let mut any_query_byte = false;

    for &raw_q in query.as_bytes() {
        if raw_q.is_ascii_whitespace() {
            continue;
        }
        any_query_byte = true;
        let qc = raw_q.to_ascii_lowercase();
        let mut found = None;
        let mut idx = ci;
        while idx < cand.len() {
            if cand[idx].to_ascii_lowercase() == qc {
                found = Some(idx);
                break;
            }
            idx += 1;
        }
        let idx = found?;
        indices.push(idx);

        let mut bonus = 10i32;
        if idx == 0 {
            bonus += 24;
        } else {
            let prev = cand[idx - 1];
            if matches!(prev, b'/' | b'\\' | b'_' | b'-' | b'.' | b':' | b' ') {
                bonus += 18;
            } else if prev.is_ascii_lowercase() && cand[idx].is_ascii_uppercase() {
                bonus += 14;
            }
        }
        if let Some(prev_idx) = last_match {
            if idx == prev_idx + 1 {
                bonus += 16;
            } else {
                bonus -= ((idx - prev_idx - 1) as i32).min(12);
            }
        }
        score += bonus;
        last_match = Some(idx);
        ci = idx + 1;
    }

    if !any_query_byte {
        return Some((0, Vec::new()));
    }
    score -= (cand.len() as i32 / 8).min(20);
    Some((score, indices))
}

/// Allocation-free ASCII case-insensitive ordering comparator.
#[inline]
fn cmp_ascii_icase(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    let min_len = a.len().min(b.len());
    for i in 0..min_len {
        let ord = a[i].to_ascii_lowercase().cmp(&b[i].to_ascii_lowercase());
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Computes a fuzzy subsequence score and matched character indices for `query` in `candidate`.
/// Returns `None` if not all query characters appear in order (case-insensitive).
pub fn fuzzy_score(candidate: &str, query: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    if candidate.is_ascii() && query.is_ascii() {
        return fuzzy_score_ascii_with_indices(candidate.as_bytes(), query);
    }
    let cand: Vec<char> = candidate.chars().collect();
    let cand_lo: Vec<char> = cand
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let q_lo: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    if q_lo.is_empty() {
        return Some((0, Vec::new()));
    }

    let mut indices = Vec::with_capacity(q_lo.len());
    let mut score = 0i32;
    let mut ci = 0usize;
    let mut last_match: Option<usize> = None;

    for qc in q_lo {
        let mut found = None;
        for idx in ci..cand_lo.len() {
            if cand_lo[idx] == qc {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        indices.push(idx);

        // Favor exact prefix, word/path boundaries, camelCase humps, and consecutive runs.
        let mut bonus = 10i32;
        if idx == 0 {
            bonus += 24;
        } else {
            let prev = cand[idx - 1];
            if matches!(prev, '/' | '\\' | '_' | '-' | '.' | ':' | ' ') {
                bonus += 18;
            } else if prev.is_lowercase() && cand[idx].is_uppercase() {
                bonus += 14;
            }
        }
        if let Some(prev_idx) = last_match {
            if idx == prev_idx + 1 {
                bonus += 16;
            } else {
                bonus -= ((idx - prev_idx - 1) as i32).min(12);
            }
        }
        score += bonus;
        last_match = Some(idx);
        ci = idx + 1;
    }

    // Prefer shorter, tighter matches.
    score -= (cand.len() as i32 / 8).min(20);
    Some((score, indices))
}

/// The workspace files with their display strings computed once, so QuickOpen can re-rank a large
/// index on every key without recomputing roots-relative paths.
///
/// All text is in one string and a file is a few offsets into it. A file costs its relative path
/// and one fixed-size entry, with no allocation of its own: the absolute path is put together again
/// from the root when it is asked for, and the key for the recent files is kept as a hash.
#[derive(Clone, Debug, Default)]
pub struct FileArena {
    roots: Vec<PathBuf>,
    text: String,
    entries: Vec<FileEntry>,
    /// The paths that a root and a relative path do not give back exactly.
    odd_paths: Vec<PathBuf>,
}

/// Where the strings of one file are in [`FileArena::text`].
#[derive(Clone, Copy, Debug)]
struct FileEntry {
    relative: u32,
    relative_len: u32,
    name: u32,
    name_len: u32,
    /// The root the file is under, or [`ODD_PATH`].
    root: u32,
    /// Where the part of the relative path below the root starts, or for an [`ODD_PATH`] the
    /// place in [`FileArena::odd_paths`].
    inside: u32,
    /// Hash of `normalize_path_key(path)`, for recency lookups.
    key: u64,
    /// Precomputed ASCII character bitmask for the file name (O(1) rejection before scoring).
    name_mask: u64,
    /// Precomputed ASCII character bitmask for the relative path (O(1) rejection before scoring).
    relative_mask: u64,
}

/// The [`FileEntry::root`] of a file whose path is kept whole.
const ODD_PATH: u32 = u32::MAX;

/// One file of a [`FileArena`].
#[derive(Clone, Copy, Debug)]
pub struct IndexedFile<'a> {
    arena: &'a FileArena,
    entry: &'a FileEntry,
}

impl FileArena {
    /// The number of files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<IndexedFile<'_>> {
        self.entries
            .get(index)
            .map(|entry| IndexedFile { arena: self, entry })
    }

    /// The files in the order they were given.
    pub fn iter(&self) -> impl Iterator<Item = IndexedFile<'_>> {
        self.entries
            .iter()
            .map(move |entry| IndexedFile { arena: self, entry })
    }

    /// The heap bytes the index holds.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let whole = |paths: &Vec<PathBuf>| {
            paths.capacity() * size_of::<PathBuf>()
                + paths.iter().map(|p| p.capacity()).sum::<usize>()
        };
        self.text.capacity()
            + self.entries.capacity() * size_of::<FileEntry>()
            + whole(&self.roots)
            + whole(&self.odd_paths)
    }

    /// Adds `path`. `false` when the text no longer fits offsets of 32 bits (4 GB of names).
    fn push(&mut self, path: PathBuf) -> bool {
        let relative = relative_to(&self.roots, &path);
        let name = path
            .file_name()
            .map_or_else(|| relative.clone(), |n| n.to_string_lossy().into_owned());
        let added = relative.len() + name.len();
        let Ok(start) = u32::try_from(self.text.len()) else {
            return false;
        };
        if u32::try_from(self.text.len() + added).is_err() {
            return false;
        }
        // Every offset below is within the text just checked, so none of these can cut a value.
        let at = |offset: usize| start + offset as u32;
        self.text.push_str(&relative);
        // The name is the end of the relative path, but for a name with a separator in it.
        let name_at = if relative.ends_with(name.as_str()) {
            at(relative.len() - name.len())
        } else {
            self.text.push_str(&name);
            at(relative.len())
        };
        let mut entry = FileEntry {
            relative: start,
            relative_len: relative.len() as u32,
            name: name_at,
            name_len: name.len() as u32,
            root: ODD_PATH,
            inside: self.odd_paths.len() as u32,
            key: key_hash(&normalize_path_key(&path)),
            name_mask: ascii_char_mask(name.as_bytes()),
            relative_mask: ascii_char_mask(relative.as_bytes()),
        };
        match self.root_of(&relative, &path) {
            Some((root, inside)) => {
                entry.root = root;
                entry.inside = at(inside);
            }
            None => self.odd_paths.push(path),
        }
        self.entries.push(entry);
        true
    }

    /// The root which, with the end of `relative` from the offset given back, makes exactly `path`.
    fn root_of(&self, relative: &str, path: &Path) -> Option<(u32, usize)> {
        self.roots.iter().enumerate().find_map(|(index, root)| {
            let rest = path.strip_prefix(root).ok()?.to_str()?;
            let inside = relative.len().checked_sub(rest.len())?;
            let below = relative.get(inside..)?;
            let same = joined(root, below).as_os_str() == path.as_os_str();
            same.then_some((u32::try_from(index).ok()?, inside))
        })
    }

    fn slice(&self, start: u32, len: u32) -> &str {
        let start = start as usize;
        &self.text[start..start + len as usize]
    }
}

/// `root` and a relative path with `/` between its folders, as the system writes it.
fn joined(root: &Path, relative: &str) -> PathBuf {
    if cfg!(windows) {
        root.join(relative.replace('/', "\\"))
    } else {
        root.join(relative)
    }
}

fn key_hash(key: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

impl<'a> IndexedFile<'a> {
    /// The path below its root, with `/` between the folders (and the root's name in front when
    /// there are several roots).
    #[must_use]
    pub fn relative(&self) -> &'a str {
        self.arena
            .slice(self.entry.relative, self.entry.relative_len)
    }

    #[must_use]
    pub fn file_name(&self) -> &'a str {
        self.arena.slice(self.entry.name, self.entry.name_len)
    }

    /// The path the file was indexed with.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        let inside = self.entry.inside;
        if self.entry.root == ODD_PATH {
            return self.arena.odd_paths[inside as usize].clone();
        }
        let end = self.entry.relative + self.entry.relative_len;
        let below = self.arena.slice(inside, end - inside);
        joined(&self.arena.roots[self.entry.root as usize], below)
    }

    /// The folder part of [`Self::relative`] (`""` for a file directly in a root).
    #[must_use]
    pub fn folder(&self) -> &'a str {
        self.relative()
            .rsplit_once('/')
            .map(|(folder, _)| folder)
            .unwrap_or("")
    }

    fn found(&self, score: i32, match_indices: Vec<usize>) -> QuickOpenFile {
        QuickOpenFile {
            path: self.path(),
            relative: self.relative().to_owned(),
            file_name: self.file_name().to_owned(),
            score,
            match_indices,
        }
    }
}

/// Builds the QuickOpen index for `paths` (kept in the order given).
pub fn index_files(roots: &[PathBuf], paths: impl IntoIterator<Item = PathBuf>) -> FileArena {
    let mut arena = FileArena {
        roots: roots.to_vec(),
        ..FileArena::default()
    };
    for path in paths {
        if !arena.push(path) {
            break;
        }
    }
    arena.text.shrink_to_fit();
    arena.entries.shrink_to_fit();
    arena.odd_paths.shrink_to_fit();
    arena
}

/// The weights of [`recency_weights`] by the hash an indexed file keeps.
struct Recency<'a> {
    by_hash: HashMap<u64, (&'a str, i32)>,
}

impl<'a> Recency<'a> {
    fn new(weights: &'a HashMap<String, i32>) -> Self {
        Self {
            by_hash: weights
                .iter()
                .map(|(key, weight)| (key_hash(key), (key.as_str(), *weight)))
                .collect(),
        }
    }

    fn of(&self, file: IndexedFile<'_>) -> i32 {
        if self.by_hash.is_empty() {
            return 0;
        }
        self.by_hash
            .get(&file.entry.key)
            // Few files are recent, so the path is only made for the ones that look it.
            .filter(|(key, _)| normalize_path_key(&file.path()) == *key)
            .map_or(0, |(_, weight)| *weight)
    }
}

/// Recency weight table for [`filter_indexed_files`], most recent path first.
pub fn recency_weights(recent: &[PathBuf]) -> HashMap<String, i32> {
    let mut weights = HashMap::with_capacity(recent.len());
    for (idx, path) in recent.iter().enumerate() {
        weights
            .entry(normalize_path_key(path))
            .or_insert((60 - idx as i32 * 3).max(5));
    }
    weights
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Filters and ranks workspace file paths for QuickOpen, boosting exact basename matches and
/// recently opened files.
pub fn filter_files(
    files: &[PathBuf],
    roots: &[PathBuf],
    query: &str,
    recent: &[PathBuf],
    limit: usize,
) -> Vec<QuickOpenFile> {
    let index = index_files(roots, files.iter().cloned());
    filter_indexed_files(&index, query, &recency_weights(recent), limit, None)
}

/// Ranks a [`FileArena`] for `query`. An empty query lists the recent files first and
/// then the shortest names. Returns what is ranked so far when `cancel` is set.
pub fn filter_indexed_files(
    files: &FileArena,
    query: &str,
    recency: &HashMap<String, i32>,
    limit: usize,
    cancel: Option<&AtomicBool>,
) -> Vec<QuickOpenFile> {
    let query = query.trim();
    let keep = limit.max(1);
    let recency = Recency::new(recency);

    // Only asked for places the loops below found.
    let file_at = |index: usize| IndexedFile {
        arena: files,
        entry: &files.entries[index],
    };

    if query.is_empty() {
        let mut hits: Vec<(i32, usize)> = Vec::with_capacity(files.len());
        for (n, file) in files.iter().enumerate() {
            if n % 2048 == 0 && is_cancelled(cancel) {
                break;
            }
            let recent_bonus = recency.of(file);
            hits.push((recent_bonus, n));
        }
        let cmp = |a: &(i32, usize), b: &(i32, usize)| {
            b.0.cmp(&a.0).then_with(|| {
                let (fa, fb) = (file_at(a.1), file_at(b.1));
                fa.file_name()
                    .len()
                    .cmp(&fb.file_name().len())
                    .then_with(|| {
                        cmp_ascii_icase(fa.relative().as_bytes(), fb.relative().as_bytes())
                    })
            })
        };
        if hits.len() > keep {
            hits.select_nth_unstable_by(keep - 1, cmp);
            hits.truncate(keep);
        }
        hits.sort_unstable_by(cmp);
        return hits
            .into_iter()
            .map(|(score, idx)| file_at(idx).found(score, Vec::new()))
            .collect();
    }

    if query.is_ascii() {
        let q_lo: Vec<u8> = query
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .map(|b| b.to_ascii_lowercase())
            .collect();
        let q_mask = ascii_char_mask(&q_lo);

        // Score-only pass: zero heap allocations per candidate, bitmask rejects non-matches in O(1).
        let mut hits: Vec<(i32, usize, bool)> = Vec::new();
        for (n, file) in files.iter().enumerate() {
            if n % 2048 == 0 && is_cancelled(cancel) {
                break;
            }
            let (file_name, relative) = (file.file_name(), file.relative());
            let name_hit = if (file.entry.name_mask & q_mask) == q_mask && file_name.is_ascii() {
                fuzzy_score_ascii_bytes(file_name.as_bytes(), &q_lo)
            } else {
                None
            };
            let (base_score, matched_name) = if let Some(s) = name_hit {
                (s + 40, true)
            } else if (file.entry.relative_mask & q_mask) == q_mask && relative.is_ascii() {
                let Some(s) = fuzzy_score_ascii_bytes(relative.as_bytes(), &q_lo) else {
                    continue;
                };
                (s, false)
            } else if !file_name.is_ascii() || !relative.is_ascii() {
                if let Some((s, _)) = fuzzy_score(file_name, query) {
                    (s + 40, true)
                } else if let Some((s, _)) = fuzzy_score(relative, query) {
                    (s, false)
                } else {
                    continue;
                }
            } else {
                continue;
            };

            let recent_bonus = recency.of(file);
            hits.push((base_score + recent_bonus, n, matched_name));
        }

        let cmp = |a: &(i32, usize, bool), b: &(i32, usize, bool)| {
            b.0.cmp(&a.0).then_with(|| {
                let (fa, fb) = (file_at(a.1), file_at(b.1));
                fa.file_name()
                    .len()
                    .cmp(&fb.file_name().len())
                    .then_with(|| {
                        cmp_ascii_icase(fa.relative().as_bytes(), fb.relative().as_bytes())
                    })
            })
        };
        if hits.len() > keep {
            hits.select_nth_unstable_by(keep - 1, cmp);
            hits.truncate(keep);
        }
        hits.sort_unstable_by(cmp);

        return hits
            .into_iter()
            .map(|(score, idx, matched_name)| {
                let file = file_at(idx);
                let target = if matched_name {
                    file.file_name()
                } else {
                    file.relative()
                };
                let match_indices = fuzzy_score(target, query)
                    .map(|(_, idxs)| idxs)
                    .unwrap_or_default();
                file.found(score, match_indices)
            })
            .collect();
    }

    let mut ranked = Vec::new();
    for (n, file) in files.iter().enumerate() {
        if n % 512 == 0 && is_cancelled(cancel) {
            break;
        }
        let (base_score, match_indices) =
            if let Some((s, idxs)) = fuzzy_score(file.file_name(), query) {
                (s + 40, idxs)
            } else if let Some((s, idxs)) = fuzzy_score(file.relative(), query) {
                (s, idxs)
            } else {
                continue;
            };

        let recent_bonus = recency.of(file);
        ranked.push(file.found(base_score + recent_bonus, match_indices));
    }

    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.file_name.len().cmp(&b.file_name.len()))
            .then_with(|| cmp_ascii_icase(a.relative.as_bytes(), b.relative.as_bytes()))
    });
    ranked.truncate(keep);
    ranked
}

/// Filters and ranks document or workspace symbols for `@` and `#` modes (`GoToAll`).
pub fn filter_symbols(symbols: &[SymbolEntry], query: &str, limit: usize) -> Vec<QuickOpenSymbol> {
    filter_symbols_cancellable(symbols, query, limit, None)
}

/// [`filter_symbols`] that stops early when `cancel` is set (used off the UI thread).
pub fn filter_symbols_cancellable(
    symbols: &[SymbolEntry],
    query: &str,
    limit: usize,
    cancel: Option<&AtomicBool>,
) -> Vec<QuickOpenSymbol> {
    let trimmed = query.trim();
    let mut ranked = Vec::new();
    for (n, entry) in symbols.iter().enumerate() {
        if n % 512 == 0 && is_cancelled(cancel) {
            break;
        }
        let Some((score, match_indices)) = fuzzy_score(&entry.name, trimmed) else {
            continue;
        };
        let exact_bonus = if !trimmed.is_empty() && entry.name.eq_ignore_ascii_case(trimmed) {
            50
        } else {
            0
        };
        ranked.push(QuickOpenSymbol {
            entry: entry.clone(),
            score: score + exact_bonus,
            match_indices,
        });
    }
    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.entry.name.len().cmp(&b.entry.name.len()))
            .then_with(|| cmp_ascii_icase(a.entry.name.as_bytes(), b.entry.name.as_bytes()))
            .then_with(|| a.entry.line.cmp(&b.entry.line))
    });
    ranked.truncate(limit.max(1));
    ranked
}

// ---------------------------------------------------------------------------------------------
// Go to All (`HexCodeIndex.GoToAll`, `HexCodeIndex.NameScore`)
// ---------------------------------------------------------------------------------------------

/// What a name that only has the letters starting its words scores, and one that has them in a few pieces.
const INITIALS_SCORE: i32 = 30;
const PIECES_SCORE: i32 = 20;

/// How many pieces the letters can be in, past that it's letters scattered about.
const MOST_PIECES: u32 = 3;

/// The longest name the pieces are looked for in, a longer one is somebody's generated nonsense.
const LONGEST_NAME: usize = 128;

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_uppercase().eq(b.to_uppercase())
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.to_lowercase() == b.to_lowercase()
}

fn starts_with_ignore_case(name: &str, asked: &str) -> bool {
    if name.is_ascii() && asked.is_ascii() {
        return name.len() >= asked.len()
            && name.as_bytes()[..asked.len()].eq_ignore_ascii_case(asked.as_bytes());
    }
    name.to_lowercase().starts_with(&asked.to_lowercase())
}

fn ends_with_ignore_case(name: &str, asked: &str) -> bool {
    if name.is_ascii() && asked.is_ascii() {
        return name.len() >= asked.len()
            && name.as_bytes()[name.len() - asked.len()..].eq_ignore_ascii_case(asked.as_bytes());
    }
    name.to_lowercase().ends_with(&asked.to_lowercase())
}

fn contains_ignore_case(name: &str, asked: &str) -> bool {
    if name.is_ascii() && asked.is_ascii() {
        let (hay, needle) = (name.as_bytes(), asked.as_bytes());
        return needle.is_empty()
            || hay
                .windows(needle.len())
                .any(|window| window.eq_ignore_ascii_case(needle));
    }
    name.to_lowercase().contains(&asked.to_lowercase())
}

/// Whether the capitals of a name (and the letter after each underscore, `QueueMcp` is QM, `run_task`
/// is RT) start with what's asked.
fn capitals_start_with(name: &str, asked: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let asked: Vec<char> = asked.chars().collect();
    let mut matched = 0usize;
    for (i, &letter) in name.iter().enumerate() {
        if matched >= asked.len() {
            break;
        }
        if i == 0 || letter.is_uppercase() || (name[i - 1] == '_' && letter != '_') {
            if !same_letter(letter, asked[matched]) {
                return false;
            }
            matched += 1;
        }
    }
    matched == asked.len()
}

/// How well a name fits what was asked, 0 for not at all. The exact name first, then the name in another
/// case, then names it starts, then the capitals of a name, then names it's anywhere in.
pub fn name_score(name: &str, asked: &str) -> i32 {
    if name == asked {
        100
    } else if eq_ignore_case(name, asked) {
        90
    } else if starts_with_ignore_case(name, asked) {
        70
    } else if asked.chars().count() > 1 && capitals_start_with(name, asked) {
        55
    } else if contains_ignore_case(name, asked) {
        40
    } else {
        0
    }
}

/// Whether a word of a name starts at that letter: the first, one after an underscore, a dash or a dot,
/// one where digits turn to letters or back, a capital after a small letter, or the last capital of a
/// run before a small letter (the H of `XMLHttp`).
fn starts_word(name: &[char], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let (before, here) = (name[at - 1], name[at]);
    if matches!(before, '_' | '-' | '.') || before.is_ascii_digit() != here.is_ascii_digit() {
        return true;
    }
    if here.is_uppercase() && before.is_lowercase() {
        return true;
    }
    here.is_uppercase()
        && name.get(at + 1).is_some_and(|next| next.is_lowercase())
        && before.is_uppercase()
}

/// Whether every letter typed lands on the start of a word of the name, in order (`gtd` for `GoToDefinition`).
fn initials(name: &[char], asked: &[char]) -> bool {
    let mut at = 0usize;
    for &letter in asked {
        while at < name.len() && !(same_letter(name[at], letter) && starts_word(name, at)) {
            at += 1;
        }
        if at == name.len() {
            return false;
        }
        at += 1;
    }
    true
}

/// Whether the letters typed are in the name in order in no more than [`MOST_PIECES`] pieces, the first
/// starting a word and every one after it too (`simloop` in `SimulationLoop` is Sim and Loop).
fn pieces(name: &[char], asked: &[char]) -> bool {
    if asked.is_empty() || asked.len() > name.len() || name.len() > LONGEST_NAME {
        return false;
    }
    const NONE: u32 = u32::MAX / 2;
    // pieces[t]: the fewest pieces it takes with the letter so far landing at t.
    let mut pieces: Vec<u32> = (0..name.len())
        .map(|t| {
            if same_letter(name[t], asked[0]) && starts_word(name, t) {
                1
            } else {
                NONE
            }
        })
        .collect();
    let mut next = vec![NONE; name.len()];
    for &letter in &asked[1..] {
        // The fewest pieces for the last letter anywhere before t, for a new piece starting at t.
        let mut fewest = NONE;
        for t in 0..name.len() {
            let mut best = NONE;
            if same_letter(name[t], letter) {
                if t > 0 {
                    best = pieces[t - 1];
                }
                if starts_word(name, t) {
                    best = best.min(fewest.saturating_add(1));
                }
            }
            next[t] = best;
            fewest = fewest.min(pieces[t]);
        }
        std::mem::swap(&mut pieces, &mut next);
    }
    pieces.iter().copied().min().unwrap_or(NONE) <= MOST_PIECES
}

/// How well a name fits what was typed for Go to All, 0 for not at all: [`name_score`]'s ways first, then
/// Visual Studio's looser ones (`HexCodeIndex.LooseScore`).
pub fn loose_score(name: &str, asked: &str) -> i32 {
    let score = name_score(name, asked);
    if score > 0 || asked.chars().count() < 2 {
        return score;
    }
    let (name, asked): (Vec<char>, Vec<char>) = (name.chars().collect(), asked.chars().collect());
    if initials(&name, &asked) {
        INITIALS_SCORE
    } else if pieces(&name, &asked) {
        PIECES_SCORE
    } else {
        0
    }
}

/// A query's `Container.Name` split, the container `None` when the dot isn't inside it
/// (`HexCodeIndex.SplitContainer`).
pub fn split_container(asked: &str) -> (Option<&str>, &str) {
    match asked.rfind('.') {
        Some(dot) if dot > 0 && dot < asked.len() - 1 => (Some(&asked[..dot]), &asked[dot + 1..]),
        _ => (None, asked),
    }
}

/// The declarations Go to All lists for what was typed, best first, at most `most` of them
/// (`HexCodeIndex.GoToAll`). `Container.Name` narrows to what's inside something whose name ends that
/// way. Returns nothing once `cancel` is set.
pub fn go_to_all(
    symbols: &[SymbolEntry],
    query: &str,
    most: usize,
    cancel: Option<&AtomicBool>,
) -> Vec<QuickOpenSymbol> {
    let (container, asked) = split_container(query.trim());
    if asked.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(i32, &SymbolEntry)> = Vec::new();
    for (n, entry) in symbols.iter().enumerate() {
        if n % 512 == 0 && is_cancelled(cancel) {
            return Vec::new();
        }
        if !entry.kind.goes_to_all() {
            continue;
        }
        if container.is_some_and(|c| !ends_with_ignore_case(&entry.container, c)) {
            continue;
        }
        let score = loose_score(&entry.name, asked);
        if score > 0 {
            found.push((score + entry.kind.kind_score(), entry));
        }
    }
    // One letter finds nearly all there is. Only what is listed is put in order and copied.
    let most = most.max(1);
    if found.len() > most {
        found.select_nth_unstable_by(most, |a, b| go_to_all_order(*a, *b));
        found.truncate(most);
    }
    found.sort_by(|a, b| go_to_all_order(*a, *b));
    found
        .into_iter()
        .map(|(score, entry)| QuickOpenSymbol {
            entry: entry.clone(),
            score,
            match_indices: Vec::new(),
        })
        .collect()
}

/// Go to All's order: score, then the shorter name, then the path, then the line.
pub fn compare_go_to_all(a: &QuickOpenSymbol, b: &QuickOpenSymbol) -> std::cmp::Ordering {
    go_to_all_order((a.score, &a.entry), (b.score, &b.entry))
}

fn go_to_all_order(a: (i32, &SymbolEntry), b: (i32, &SymbolEntry)) -> std::cmp::Ordering {
    let ((a_score, a), (b_score, b)) = (a, b);
    fn lower(text: &str) -> impl Iterator<Item = u8> + '_ {
        text.bytes().map(|byte| byte.to_ascii_lowercase())
    }
    b_score
        .cmp(&a_score)
        .then_with(|| a.name.chars().count().cmp(&b.name.chars().count()))
        .then_with(|| lower(&a.relative).cmp(lower(&b.relative)))
        .then_with(|| a.line.cmp(&b.line))
}

/// Extracts real top-level and member declarations from source lines for `@`/`#` QuickOpen modes
/// when no external language server index is attached.
pub fn extract_document_symbols<S: AsRef<str>>(
    path: &Path,
    relative: &str,
    lines: &[S],
) -> Vec<SymbolEntry> {
    first_document_symbols(path, relative, lines, usize::MAX)
}

/// [`extract_document_symbols`] that stops after the first `most`.
pub fn first_document_symbols<S: AsRef<str>>(
    path: &Path,
    relative: &str,
    lines: &[S],
    most: usize,
) -> Vec<SymbolEntry> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "hor" | "hidl" | "jab") {
        let mut all = super::script_symbols::script_symbols(path, relative, lines);
        all.truncate(most);
        return all;
    }

    let mut out = Vec::new();
    let mut container = String::new();
    let mut brace_depth = 0usize;
    let mut container_depth: Option<usize> = None;

    for (line_idx, raw) in lines.iter().enumerate() {
        if out.len() >= most {
            break;
        }
        let raw = raw.as_ref();
        let trimmed = raw.trim_start();
        let lead = raw.len() - trimmed.len();
        let parsed = match ext.as_str() {
            "rs" => parse_rust_symbol(trimmed),
            "py" | "pyi" => parse_python_symbol(trimmed),
            "lua" => parse_lua_symbol(trimmed),
            "ps1" | "psm1" | "psd1" => parse_powershell_symbol(trimmed),
            _ => parse_c_family_symbol(trimmed),
        };
        if let Some((kind, name, col_off, opens_container)) = parsed {
            out.push(SymbolEntry {
                name: name.to_owned(),
                container: if opens_container {
                    String::new()
                } else {
                    container.clone()
                },
                kind,
                path: path.to_path_buf(),
                relative: relative.to_owned(),
                line: line_idx,
                column: lead + col_off,
            });
            if opens_container {
                container = name.to_owned();
                container_depth = Some(brace_depth);
            }
        }
        for ch in trimmed.chars() {
            match ch {
                '{' => brace_depth += 1,
                '}' => {
                    brace_depth = brace_depth.saturating_sub(1);
                    if container_depth.is_some_and(|d| brace_depth <= d) {
                        container.clear();
                        container_depth = None;
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Largest source file read when indexing declarations of the workspace.
pub const SYMBOL_INDEX_MAX_BYTES: u64 = 1024 * 1024;

/// Most declarations kept by [`index_workspace_symbols`].
pub const SYMBOL_INDEX_MAX_SYMBOLS: usize = 250_000;

/// Whether [`extract_document_symbols`] knows how to read declarations of this file.
pub fn has_symbol_outline(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| {
            matches!(
                ext.as_str(),
                "rs" | "py"
                    | "pyi"
                    | "hor"
                    | "hidl"
                    | "jab"
                    | "lua"
                    | "ps1"
                    | "psm1"
                    | "psd1"
                    | "c"
                    | "h"
                    | "cpp"
                    | "cc"
                    | "cxx"
                    | "hpp"
                    | "hxx"
                    | "cs"
                    | "js"
                    | "jsx"
                    | "mjs"
                    | "cjs"
                    | "ts"
                    | "tsx"
                    | "java"
            )
        })
}

/// What an index of the declarations hasn't got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SymbolsLeftOut {
    pub files: LeftOut,
    /// It ended at [`SYMBOL_INDEX_MAX_SYMBOLS`], so files behind that place weren't read.
    pub is_full: bool,
}

impl SymbolsLeftOut {
    /// What is said of it, `""` when every declaration is there. `reads_large` is what the index was made with.
    #[must_use]
    pub fn says(&self, reads_large: bool) -> String {
        let files = self.files.says(most_read(reads_large), "not searched for symbols");
        let full = if self.is_full { "Only the first 250,000 symbols are listed" } else { "" };
        [full, &files].into_iter().filter(|said| !said.is_empty()).collect::<Vec<_>>().join(", ")
    }

    /// Whether reading the large files as well would bring more.
    #[must_use]
    pub const fn has_large(&self, reads_large: bool) -> bool {
        self.files.large > 0 && !reads_large
    }
}

const fn most_read(reads_large: bool) -> u64 {
    if reads_large { MAX_READ_BYTES_LARGE } else { SYMBOL_INDEX_MAX_BYTES }
}

/// Reads the declarations of every outline-capable file of `files` for `#` / Go to All. Files above
/// [`SYMBOL_INDEX_MAX_BYTES`], unreadable or non-UTF-8 files are skipped, and the index stops at
/// [`SYMBOL_INDEX_MAX_SYMBOLS`] or when `cancel` is set. Pure `std` reads, nothing is written.
pub fn index_workspace_symbols(files: &FileArena, cancel: Option<&AtomicBool>) -> Vec<SymbolEntry> {
    let mut all = Vec::new();
    index_symbols_in_parts(files, false, cancel, |mut part| all.append(&mut part));
    all
}

/// [`index_workspace_symbols`] that gives what it has in parts, the first after a few files, each
/// later one of more. Put together they are in the order of the files. With `reads_large` files up to
/// [`MAX_READ_BYTES_LARGE`] are read too. Returns what it left out.
pub fn index_symbols_in_parts(
    files: &FileArena,
    reads_large: bool,
    cancel: Option<&AtomicBool>,
    mut give: impl FnMut(Vec<SymbolEntry>),
) -> SymbolsLeftOut {
    // The name alone says what language a file is in; the path is only made for one that counts.
    let wanted: Vec<IndexedFile<'_>> = files
        .iter()
        .filter(|file| has_symbol_outline(Path::new(file.file_name())))
        .collect();
    let (mut from, mut files_a_part, mut left) = (0, FIRST_PART_FILES, SYMBOL_INDEX_MAX_SYMBOLS);
    let mut left_out = SymbolsLeftOut::default();
    while from < wanted.len() && left > 0 && !is_cancelled(cancel) {
        let until = wanted.len().min(from + files_a_part);
        let part = read_symbols_of(&wanted[from..until], left, reads_large, cancel);
        left -= part.symbols.len();
        left_out.files += part.left_out;
        left_out.is_full |= part.is_cut;
        give(part.symbols);
        (from, files_a_part) = (until, files_a_part * 4);
    }
    left_out.is_full |= left == 0 && from < wanted.len();
    left_out
}

/// How many files the first part of [`index_symbols_in_parts`] has.
const FIRST_PART_FILES: usize = 2_000;

struct ReadSymbols {
    symbols: Vec<SymbolEntry>,
    left_out: LeftOut,
    /// There were more of them, or files that weren't looked at any more.
    is_cut: bool,
}

fn read_symbols_of(
    wanted: &[IndexedFile<'_>],
    most: usize,
    reads_large: bool,
    cancel: Option<&AtomicBool>,
) -> ReadSymbols {
    let next = AtomicUsize::new(0);
    let found = AtomicUsize::new(0);
    // Twelve of the largest files at once would need gigabytes.
    let large = Mutex::new(());
    // Files are taken in their order, so once enough is found every earlier file is read as well.
    let read = || {
        let mut out: Vec<(usize, Vec<SymbolEntry>)> = Vec::new();
        let mut left_out = LeftOut::default();
        while !is_cancelled(cancel) && found.load(Ordering::Relaxed) < most {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(file) = wanted.get(at) else {
                break;
            };
            let symbols = match read_symbols(file, SYMBOL_INDEX_MAX_BYTES) {
                Err(why) if why.large > 0 && reads_large => {
                    let _one_at_a_time = large.lock().unwrap_or_else(PoisonError::into_inner);
                    read_symbols(file, MAX_READ_BYTES_LARGE)
                }
                read => read,
            };
            let symbols = symbols.unwrap_or_else(|why| {
                left_out += why;
                Vec::new()
            });
            if !symbols.is_empty() {
                found.fetch_add(symbols.len(), Ordering::Relaxed);
                out.push((at, symbols));
            }
        }
        (out, left_out)
    };
    let workers = background_workers().min(wanted.len());
    let (mut per_file, mut left_out) = (Vec::new(), LeftOut::default());
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers).map(|_| scope.spawn(read)).collect();
        for (files, missing) in handles.into_iter().filter_map(|h| h.join().ok()) {
            per_file.extend(files);
            left_out += missing;
        }
    });
    per_file.sort_unstable_by_key(|(at, _)| *at);
    let mut symbols: Vec<_> = per_file.into_iter().flat_map(|(_, s)| s).collect();
    let is_cut = symbols.len() > most || next.load(Ordering::Relaxed) < wanted.len();
    symbols.truncate(most);
    ReadSymbols { symbols, left_out, is_cut: is_cut && !is_cancelled(cancel) }
}

/// The declarations of a file, or why it wasn't read.
fn read_symbols(file: &IndexedFile<'_>, most_read: u64) -> Result<Vec<SymbolEntry>, LeftOut> {
    let path = file.path();
    let mut bytes = Vec::new();
    // One byte over the limit is enough to tell that a file is too long, without asking first.
    let read = std::fs::File::open(&path).and_then(|f| f.take(most_read + 1).read_to_end(&mut bytes));
    if read.is_err() {
        return Err(LeftOut { unreadable: 1, ..LeftOut::default() });
    }
    if bytes.len() as u64 > most_read {
        return Err(LeftOut { large: 1, ..LeftOut::default() });
    }
    let text = String::from_utf8(bytes).map_err(|_| LeftOut { binary: 1, ..LeftOut::default() })?;
    let lines: Vec<&str> = text.lines().collect();
    Ok(extract_document_symbols(&path, file.relative(), &lines))
}

fn parse_line_col(text: &str) -> (Option<usize>, Option<usize>) {
    let mut parts = text.split(':');
    let line = parts
        .next()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.saturating_sub(1));
    let col = parts
        .next()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.saturating_sub(1));
    (line, col)
}

fn ident_prefix(s: &str) -> Option<&str> {
    let end = s
        .char_indices()
        .take_while(|(i, c)| {
            if *i == 0 {
                c.is_alphabetic() || *c == '_'
            } else {
                c.is_alphanumeric() || *c == '_' || *c == '-'
            }
        })
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    (end > 0).then_some(&s[..end])
}

fn strip_leading_kw<'a>(line: &'a str, keywords: &[&str]) -> &'a str {
    let mut s = line;
    loop {
        let mut matched = false;
        for kw in keywords {
            if let Some(rest) = s.strip_prefix(kw)
                && rest.starts_with(char::is_whitespace)
            {
                s = rest.trim_start();
                matched = true;
                break;
            }
        }
        if !matched {
            return s;
        }
    }
}

fn parse_rust_symbol(trimmed: &str) -> Option<(SymbolKind, &str, usize, bool)> {
    let s = strip_leading_kw(
        trimmed,
        &[
            "pub(crate)",
            "pub(super)",
            "pub",
            "async",
            "unsafe",
            "const",
            "extern",
        ],
    );
    let (kind, rest, opens) = if let Some(r) = s.strip_prefix("fn ") {
        (SymbolKind::Function, r, false)
    } else if let Some(r) = s.strip_prefix("struct ") {
        (SymbolKind::Struct, r, true)
    } else if let Some(r) = s.strip_prefix("enum ") {
        (SymbolKind::Enum, r, true)
    } else if let Some(r) = s.strip_prefix("trait ") {
        (SymbolKind::Trait, r, true)
    } else if let Some(r) = s.strip_prefix("mod ") {
        (SymbolKind::Module, r, true)
    } else if let Some(r) = s.strip_prefix("const ") {
        (SymbolKind::Constant, r, false)
    } else if let Some(r) = s.strip_prefix("impl ") {
        let target = r.split_whitespace().find(|t| !t.starts_with('<'))?;
        let name = ident_prefix(target)?;
        let off = trimmed.len() - r.len();
        return Some((SymbolKind::Implementation, name, off, true));
    } else {
        return None;
    };
    let rest = rest.trim_start();
    let name = ident_prefix(rest)?;
    let off = trimmed.len() - rest.len();
    Some((kind, name, off, opens))
}

fn parse_python_symbol(trimmed: &str) -> Option<(SymbolKind, &str, usize, bool)> {
    let s = strip_leading_kw(trimmed, &["async"]);
    let (kind, rest, opens) = if let Some(r) = s.strip_prefix("def ") {
        (SymbolKind::Function, r, false)
    } else if let Some(r) = s.strip_prefix("class ") {
        (SymbolKind::Class, r, true)
    } else {
        return None;
    };
    let rest = rest.trim_start();
    let name = ident_prefix(rest)?;
    let off = trimmed.len() - rest.len();
    Some((kind, name, off, opens))
}

fn parse_lua_symbol(trimmed: &str) -> Option<(SymbolKind, &str, usize, bool)> {
    let s = strip_leading_kw(trimmed, &["local"]);
    let rest = s.strip_prefix("function ")?.trim_start();
    let name = ident_prefix(rest)?;
    let off = trimmed.len() - rest.len();
    Some((SymbolKind::Function, name, off, false))
}

fn parse_powershell_symbol(trimmed: &str) -> Option<(SymbolKind, &str, usize, bool)> {
    let lower = trimmed.to_ascii_lowercase();
    let (kind, after) = if lower.starts_with("function ") {
        (SymbolKind::Function, &trimmed["function ".len()..])
    } else if lower.starts_with("class ") {
        (SymbolKind::Class, &trimmed["class ".len()..])
    } else {
        return None;
    };
    let rest = after.trim_start();
    let name = ident_prefix(rest)?;
    let off = trimmed.len() - rest.len();
    Some((kind, name, off, kind == SymbolKind::Class))
}

fn parse_c_family_symbol(trimmed: &str) -> Option<(SymbolKind, &str, usize, bool)> {
    let s = strip_leading_kw(
        trimmed,
        &[
            "export",
            "default",
            "public",
            "private",
            "protected",
            "internal",
            "static",
            "sealed",
            "abstract",
            "async",
            "override",
            "virtual",
            "readonly",
            "partial",
        ],
    );
    let (kind, rest, opens) = if let Some(r) = s.strip_prefix("class ") {
        (SymbolKind::Class, r, true)
    } else if let Some(r) = s.strip_prefix("interface ") {
        (SymbolKind::Interface, r, true)
    } else if let Some(r) = s.strip_prefix("struct ") {
        (SymbolKind::Struct, r, true)
    } else if let Some(r) = s.strip_prefix("enum ") {
        (SymbolKind::Enum, r, true)
    } else if let Some(r) = s.strip_prefix("function ") {
        (SymbolKind::Function, r, false)
    } else if let Some(r) = s.strip_prefix("func ") {
        (SymbolKind::Function, r, false)
    } else if let Some(r) = s.strip_prefix("const ") {
        (SymbolKind::Constant, r, false)
    } else {
        return None;
    };
    let rest = rest.trim_start();
    let name = ident_prefix(rest)?;
    let off = trimmed.len() - rest.len();
    Some((kind, name, off, opens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declarations_of_many_files_come_in_the_order_of_the_files() {
        let root = std::env::temp_dir().join(format!("hex_symbols_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut paths = Vec::new();
        for n in 0..300 {
            let path = root.join(format!("f{n:03}.rs"));
            std::fs::write(&path, format!("struct S{n};\nfn f{n}() {{}}\n")).unwrap();
            paths.push(path);
        }
        let mut long = "// long\n".repeat(SYMBOL_INDEX_MAX_BYTES as usize / 8);
        std::fs::write(&paths[7], &long).unwrap();
        long.push_str("fn too_long() {}\n");
        std::fs::write(&paths[8], &long).unwrap();
        std::fs::write(&paths[9], b"fn not_text() {}\n\xff\xfe").unwrap();

        let files = index_files(std::slice::from_ref(&root), paths);
        let found = index_workspace_symbols(&files, None);
        // What isn't there is said with the reason, and the large file is read when that is asked for.
        let (mut all, mut last) = (0, String::new());
        let left_out = index_symbols_in_parts(&files, false, None, |part| all += part.len());
        assert_eq!((all, left_out.files), (found.len(), LeftOut { large: 1, binary: 1, unreadable: 0 }));
        assert_eq!(left_out.says(false), "1 file over 1 MB not searched for symbols, 1 file without text not searched for symbols");
        assert!(left_out.has_large(false));
        let left_out = index_symbols_in_parts(&files, true, None, |part| {
            last = part.iter().map(|symbol| symbol.name.as_str()).find(|name| name.starts_with("too")).unwrap_or_default().to_owned();
        });
        assert_eq!((last.as_str(), left_out.files.large, left_out.has_large(true)), ("too_long", 0, false));
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        let wanted: Vec<String> = (0..300)
            .filter(|n| !(7..10).contains(n))
            .flat_map(|n| [format!("S{n}"), format!("f{n}")])
            .collect();
        assert_eq!(names, wanted);
        assert!(index_workspace_symbols(&files, Some(&AtomicBool::new(true))).is_empty());

        // The best of many are the ones that putting all in order gives.
        let everything = go_to_all(&found, "s", usize::MAX, None);
        assert!(everything.len() > 200);
        assert_eq!(go_to_all(&found, "s", 20, None), everything[..20]);
    }

    #[test]
    fn ascii_fast_score_matches_fuzzy_score_and_bitmask_rejects_missing_chars() {
        let cases = [
            ("src/engine/rad_car_controller.rs", "radcar"),
            ("src/hidl_project/model/samples.rs", "modsam"),
            ("ViewportWidget.rs", "vw"),
            ("plain_file.txt", "xyz"),
            ("src/App.rs", "app"),
        ];
        for (cand, query) in cases {
            let q_lo: Vec<u8> = query
                .bytes()
                .filter(|b| !b.is_ascii_whitespace())
                .map(|b| b.to_ascii_lowercase())
                .collect();
            let c_mask = ascii_char_mask(cand.as_bytes());
            let q_mask = ascii_char_mask(&q_lo);
            let fast = if (c_mask & q_mask) == q_mask {
                fuzzy_score_ascii_bytes(cand.as_bytes(), &q_lo)
            } else {
                None
            };
            let full = fuzzy_score(cand, query).map(|(s, _)| s);
            assert_eq!(fast, full, "mismatch for ({cand:?}, {query:?})");
        }
    }

    #[test]
    fn filter_indexed_files_ranks_basename_and_handles_empty_query() {
        let root = PathBuf::from(if cfg!(windows) { r"C:\repo" } else { "/repo" });
        let index = index_files(
            std::slice::from_ref(&root),
            [
                root.join("src/a_very_long_directory/rad_car_note.rs"),
                root.join("src/rad_car.rs"),
                root.join("src/other.rs"),
            ],
        );
        let recency = HashMap::new();
        let hits = filter_indexed_files(&index, "radcar", &recency, 10, None);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].file_name, "rad_car.rs");
        assert!(!hits[0].match_indices.is_empty());

        let all = filter_indexed_files(&index, "", &recency, 2, None);
        assert_eq!(all.len(), 2);
    }

    /// Every string of a file comes out of the arena as it was worked out from the path itself.
    #[test]
    fn the_arena_gives_back_what_went_in() {
        let (one, two, elsewhere) = if cfg!(windows) {
            (r"C:\repo", r"D:\other\site", r"E:\notes\todo.md")
        } else {
            ("/repo", "/other/site", "/notes/todo.md")
        };
        let (one, two) = (PathBuf::from(one), PathBuf::from(two));
        let paths = vec![
            one.join("src").join("main.rs"),
            one.join("README"),
            one.join("ünïcode").join("Größe.rs"),
            two.join("pages").join("index.html"),
            PathBuf::from(elsewhere),
            one.clone(),
        ];
        for roots in [
            vec![one.clone()],
            vec![one.clone(), two.clone()],
            Vec::new(),
        ] {
            let index = index_files(&roots, paths.iter().cloned());
            assert_eq!(index.len(), paths.len());
            for (file, path) in index.iter().zip(&paths) {
                let relative = relative_to(&roots, path);
                assert_eq!(file.path(), *path);
                assert_eq!(file.relative(), relative);
                assert_eq!(
                    file.file_name(),
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&relative)
                );
                let folder = relative.rsplit_once('/').map_or("", |(folder, _)| folder);
                assert_eq!(file.folder(), folder);
            }
            assert!(index.get(paths.len()).is_none());
        }
    }

    #[test]
    fn a_recent_file_comes_first_whatever_case_its_path_has() {
        let root = PathBuf::from(if cfg!(windows) { r"C:\repo" } else { "/repo" });
        let index = index_files(
            std::slice::from_ref(&root),
            ["a.rs", "b.rs", "c.rs"].map(|name| root.join(name)),
        );
        let recent = if cfg!(windows) {
            PathBuf::from(r"c:\REPO\C.rs")
        } else {
            root.join("c.rs")
        };
        let recency = recency_weights(&[recent]);
        let all = filter_indexed_files(&index, "", &recency, 10, None);
        assert_eq!(all[0].file_name, "c.rs");
        assert_eq!(all[0].score, 60);
        let hits = filter_indexed_files(&index, "rs", &recency, 10, None);
        assert_eq!(hits[0].file_name, "c.rs");
    }

    #[test]
    fn the_first_declarations_are_those_of_all() {
        let lines: Vec<String> = (0..50).map(|n| format!("fn f{n}() {{}}")).collect();
        for name in ["a.rs", "a.hor"] {
            let path = Path::new(name);
            let all = extract_document_symbols(path, name, &lines);
            assert!(all.len() == 50 || name == "a.hor", "{name}: {}", all.len());
            assert_eq!(
                first_document_symbols(path, name, &lines, 7),
                all[..all.len().min(7)]
            );
        }
    }
}
