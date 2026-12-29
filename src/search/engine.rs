//! Workspace file walking, matching, cancellable search runner, and targeted replacement.
//!
//! Direct Rust port of C# `Hex.Core/Search/{HexSearch,HexSearch.Find,HexSearch.Replace}.cs`.

use crate::bridge::DocumentLocation;
use crate::editor::legacy;
use crate::search::glob::{Excludes, IgnoreFile, Scope};
use crate::words::counted;
use horizon_text::{FindOptions, pattern_over_lines};
use regex::{Regex, RegexBuilder};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

/// Maximum matches listed by a workspace search (`HexSearch.MOST_FOUND`).
pub const MOST_FOUND: usize = 20_000;

/// Larger files than this are left out of a search, until somebody wants them searched too.
pub const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

/// The same once they are wanted. One of them is read at a time.
pub const MAX_READ_BYTES_LARGE: u64 = 256 * 1024 * 1024;

/// Maximum compiled regex size to prevent unbounded memory use.
const MAX_REGEX_SIZE: usize = 4 * 1024 * 1024;

/// One match inside a file (0-based `line`, UTF-8 byte `column` and `length`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    pub path: PathBuf,
    pub relative: String,
    pub line: usize,
    pub column: usize,
    /// How far it goes in its first line.
    pub length: usize,
    /// The rest of a match that goes on in the next lines.
    pub over_lines: Option<OverLines>,
    /// Trimmed line text shown in the grouped results tree.
    pub line_text: String,
    /// Byte offset of the match within `line_text` (saturated to 0 if trimmed).
    pub match_start: usize,
    /// Formatted flat label (`"{relative}:{line + 1}  {line_text}"`).
    pub display_text: String,
}

/// A match that goes on in the next lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverLines {
    /// The line and the byte of it where the match ends.
    pub end: (usize, usize),
    /// All of it, with one character for the end of a line. Empty when it is a very long one.
    pub text: String,
}

impl SearchResult {
    /// The result for a match in the line `said`.
    fn new(path: &Path, relative: &str, said: &str, line: usize, (column, length): (usize, usize)) -> Self {
        let trimmed_start = said.trim_start();
        let lead = said.len() - trimmed_start.len();
        let trimmed = trimmed_start.trim_end();
        Self {
            path: path.to_path_buf(),
            relative: relative.to_owned(),
            line,
            column,
            length,
            over_lines: None,
            line_text: trimmed.to_owned(),
            match_start: column.saturating_sub(lead),
            display_text: format!("{relative}:{}  {trimmed}", line + 1),
        }
    }

    /// The line and the byte of it where the match ends.
    pub fn end(&self) -> (usize, usize) {
        self.over_lines.as_ref().map_or((self.line, self.column + self.length), |over| over.end)
    }

    /// Converts this result to the shared `bridge::DocumentLocation`.
    pub fn location(&self) -> DocumentLocation {
        DocumentLocation {
            path: self.path.clone(),
            line: self.line,
            column: self.column,
        }
    }

    /// Unique key identifying this exact occurrence inside its file.
    pub fn key(&self) -> (&Path, usize, usize) {
        (&self.path, self.line, self.column)
    }
}

/// Grouped matches for one file in the search results tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileGroup {
    pub path: PathBuf,
    pub relative: String,
    /// The places of its matches among all results. They stand one after the other there.
    pub matches: std::ops::Range<usize>,
    pub collapsed: bool,
}

impl FileGroup {
    /// The number of matches that the list shows under the file, none while it is folded up.
    #[must_use]
    pub fn shown(&self) -> usize {
        if self.collapsed { 0 } else { self.matches.len() }
    }
}

/// The files of the results, which come file by file.
pub fn group_results(results: &[SearchResult]) -> Vec<FileGroup> {
    let mut groups: Vec<FileGroup> = Vec::new();
    for (at, item) in results.iter().enumerate() {
        match groups.last_mut().filter(|group| group.path == item.path) {
            Some(group) => group.matches.end = at + 1,
            None => groups.push(FileGroup {
                path: item.path.clone(),
                relative: item.relative.clone(),
                matches: at..at + 1,
                collapsed: false,
            }),
        }
    }
    groups
}

/// Metadata captured during workspace file enumeration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkedFile {
    pub path: PathBuf,
    pub length: u64,
    pub modified: Option<SystemTime>,
}

/// A file in a tab, as its editor has it, saved or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenText {
    pub path: PathBuf,
    pub text: String,
}

/// What to look for, and where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchRequest {
    pub roots: Vec<PathBuf>,
    pub query: String,
    pub options: FindOptions,
    /// Only files that go with these patterns, all of them without one.
    pub include: String,
    pub exclude: String,
    /// Only the files that are open in tabs.
    pub only_open: bool,
    /// Also files over [`MAX_READ_BYTES`].
    pub reads_large: bool,
    pub excludes: Excludes,
}

impl SearchRequest {
    /// The size from which on a file is left out.
    pub const fn most_read(&self) -> u64 {
        if self.reads_large { MAX_READ_BYTES_LARGE } else { MAX_READ_BYTES }
    }
}

/// The files that were not looked into, by the reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Over the size that is read.
    pub large: usize,
    /// Not a text, whatever its name says.
    pub binary: usize,
    pub unreadable: usize,
}

impl std::ops::AddAssign for LeftOut {
    fn add_assign(&mut self, more: Self) {
        self.large += more.large;
        self.binary += more.binary;
        self.unreadable += more.unreadable;
    }
}

impl LeftOut {
    /// What is said of them, `""` when nothing was left out. `most_read` is the size that was the limit, and `not_done` what
    /// didn't happen to them, such as `not searched`.
    #[must_use]
    pub fn says(&self, most_read: u64, not_done: &str) -> String {
        let of = |many: usize, what: String| (many > 0).then(|| format!("{} {what}", counted(many, "file")));
        let all = [
            of(self.large, format!("over {} MB {not_done}", most_read >> 20)),
            of(self.binary, format!("with binary content {not_done}")),
            of(self.unreadable, "can't be read".to_owned()),
        ];
        all.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// Outcome of a workspace search pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOutcome {
    pub results: Vec<SearchResult>,
    pub error: Option<String>,
    pub truncated: bool,
    pub cancelled: bool,
    pub files_scanned: usize,
    pub files_matched: usize,
    pub left_out: LeftOut,
    pub took: Duration,
}

/// Outcome of Replace in Files for one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacedFile {
    pub path: PathBuf,
    pub count: usize,
    pub error: Option<String>,
}

/// Whether a search names the end of a line, so that it has to see all lines as one text ([`Lines`]).
fn goes_over_lines(query: &str, options: FindOptions) -> bool {
    options.regex && pattern_over_lines(query).is_some()
}

/// Compiles a search regex with bounded size and case-sensitivity options.
pub fn build_regex(query: &str, options: FindOptions) -> Result<Regex, String> {
    let over_lines = pattern_over_lines(query);
    RegexBuilder::new(over_lines.as_deref().unwrap_or(query))
        .multi_line(over_lines.is_some())
        .case_insensitive(!options.match_case)
        .size_limit(MAX_REGEX_SIZE)
        .build()
        .map_err(|err| err.to_string())
}

/// Returns whether a character counts as a word character for whole-word matching.
pub fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Checks whether the byte range `[at..position + len]` lies on word boundaries within `line`.
pub fn is_whole_word(line: &str, at: usize, len: usize) -> bool {
    let before_ok = line[..at]
        .chars()
        .next_back()
        .is_none_or(|c| !is_word_char(c));
    let after_ok = line
        .get(at + len..)
        .and_then(|s| s.chars().next())
        .is_none_or(|c| !is_word_char(c));
    before_ok && after_ok
}

/// Finds all non-overlapping `(byte_column, byte_length)` matches on one line. An empty match of a regular expression
/// counts as none.
pub fn all_matches_into(
    line: &str,
    query: &str,
    options: FindOptions,
    compiled: Option<&Regex>,
    into: &mut Vec<(usize, usize)>,
) {
    into.clear();
    if let Some(re) = compiled {
        for m in re.find_iter(line) {
            let len = m.end() - m.start();
            if len > 0 && (!options.whole_word || is_whole_word(line, m.start(), len)) {
                into.push((m.start(), len));
            }
        }
        return;
    }
    if query.is_empty() {
        return;
    }

    if options.match_case {
        let mut offset = 0usize;
        while offset + query.len() <= line.len() {
            let Some(rel) = line[offset..].find(query) else {
                break;
            };
            let at = offset + rel;
            if !options.whole_word || is_whole_word(line, at, query.len()) {
                into.push((at, query.len()));
            }
            offset = at + query.len();
        }
    } else {
        find_case_insensitive_literal(line, query, options.whole_word, into);
    }
}

/// A text with one character for the end of a line, whatever it had before.
struct Lines {
    text: String,
    /// Where each line begins, here and in the text as it was.
    starts: Vec<(usize, usize)>,
}

impl Lines {
    fn of(content: &str) -> Self {
        let (mut text, mut starts, mut was) = (String::with_capacity(content.len()), vec![(0, 0)], 0);
        for part in content.split_inclusive('\n') {
            was += part.len();
            let Some(line) = part.strip_suffix('\n') else {
                text.push_str(part);
                break;
            };
            text.push_str(line.strip_suffix('\r').unwrap_or(line));
            text.push('\n');
            starts.push((text.len(), was));
        }
        Self { text, starts }
    }

    /// The line and the byte of it at a place in the text.
    fn place(&self, at: usize) -> (usize, usize) {
        let line = self.starts.partition_point(|(start, _)| *start <= at) - 1;
        (line, at - self.starts[line].0)
    }

    /// The same place in the text as it was.
    fn before(&self, at: usize) -> usize {
        let (line, column) = self.place(at);
        self.starts[line].1 + column
    }

    fn line(&self, line: usize) -> &str {
        let end = self.starts.get(line + 1).map_or(self.text.len(), |(start, _)| start - 1);
        &self.text[self.starts[line].0..end]
    }

    /// The matches that count, which are never empty.
    fn matches<'a>(&'a self, regex: &'a Regex, options: FindOptions) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
        let all = regex.find_iter(&self.text).map(|found| found.range());
        all.filter(move |at| !at.is_empty() && (!options.whole_word || is_whole_word(&self.text, at.start, at.len())))
    }
}

/// Fast safe Boyer-Moore-Horspool byte searcher for raw ASCII literal scans.
///
/// Supports both case-sensitive and ASCII case-insensitive matching with zero heap allocations
/// during scanning.
struct ByteSearcher<'a> {
    needle: &'a [u8],
    lower_needle: Vec<u8>,
    skip: [usize; 256],
    case_sensitive: bool,
}

impl<'a> ByteSearcher<'a> {
    fn new(needle: &'a [u8], case_sensitive: bool) -> Self {
        let len = needle.len();
        let lower_needle: Vec<u8> = if case_sensitive {
            Vec::new()
        } else {
            needle.iter().map(u8::to_ascii_lowercase).collect()
        };
        let pat = if case_sensitive {
            needle
        } else {
            lower_needle.as_slice()
        };
        let mut skip = [len.max(1); 256];
        if len > 1 {
            for (i, &b) in pat[..len - 1].iter().enumerate() {
                let dist = len - 1 - i;
                skip[b as usize] = dist;
                if !case_sensitive {
                    skip[b.to_ascii_uppercase() as usize] = dist;
                    skip[b.to_ascii_lowercase() as usize] = dist;
                }
            }
        }
        Self {
            needle,
            lower_needle,
            skip,
            case_sensitive,
        }
    }

    #[inline]
    fn find_next(&self, hay: &[u8], from: usize) -> Option<usize> {
        let nlen = self.needle.len();
        if nlen == 0 || from + nlen > hay.len() {
            return None;
        }
        let end = hay.len() - nlen;
        if nlen == 1 {
            let b0 = if self.case_sensitive {
                self.needle[0]
            } else {
                self.lower_needle[0]
            };
            if self.case_sensitive {
                return hay[from..].iter().position(|&b| b == b0).map(|i| from + i);
            }
            return hay[from..]
                .iter()
                .position(|&b| b.to_ascii_lowercase() == b0)
                .map(|i| from + i);
        }

        let last = nlen - 1;
        let mut i = from;
        if self.case_sensitive {
            let last_byte = self.needle[last];
            while i <= end {
                let tail = hay[i + last];
                if tail == last_byte && hay[i..i + last] == self.needle[..last] {
                    return Some(i);
                }
                i += self.skip[tail as usize];
            }
        } else {
            let pat = self.lower_needle.as_slice();
            let last_byte = pat[last];
            while i <= end {
                let tail = hay[i + last];
                if tail.to_ascii_lowercase() == last_byte
                    && hay[i..i + last].eq_ignore_ascii_case(&pat[..last])
                {
                    return Some(i);
                }
                i += self.skip[tail as usize];
            }
        }
        None
    }
}

/// Checks whether a raw byte slice looks like a binary file by inspecting the first 512 bytes for
/// NUL (`0u8`), allowing UTF-16 BOM files to pass through to the UTF-16 decoder.
#[inline]
fn is_binary_prefix(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
    let probe = bytes.len().min(512);
    bytes[..probe].contains(&0)
}

#[inline]
fn is_ascii_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn is_whole_word_bytes(hay: &[u8], at: usize, len: usize) -> bool {
    let before_ok = if at == 0 {
        true
    } else {
        let prev = hay[at - 1];
        if prev.is_ascii() {
            !is_ascii_word_byte(prev)
        } else {
            std::str::from_utf8(&hay[..at])
                .ok()
                .and_then(|s| s.chars().next_back())
                .is_none_or(|c| !is_word_char(c))
        }
    };
    let after_ok = if at + len >= hay.len() {
        true
    } else {
        let next = hay[at + len];
        if next.is_ascii() {
            !is_ascii_word_byte(next)
        } else {
            std::str::from_utf8(&hay[at + len..])
                .ok()
                .and_then(|s| s.chars().next())
                .is_none_or(|c| !is_word_char(c))
        }
    };
    before_ok && after_ok
}

/// Case-insensitive Unicode literal search returning exact byte offsets in the original `line`.
fn find_case_insensitive_literal(
    line: &str,
    query: &str,
    whole_word: bool,
    into: &mut Vec<(usize, usize)>,
) {
    // Fast ASCII path avoids allocating lowered buffers for common source code lines.
    if line.is_ascii() && query.is_ascii() {
        let hay = line.as_bytes();
        let needle = query.as_bytes();
        let nlen = needle.len();
        if nlen >= 2 && hay.len() > 64 {
            let searcher = ByteSearcher::new(needle, false);
            let mut i = 0usize;
            while let Some(at) = searcher.find_next(hay, i) {
                if !whole_word || is_whole_word(line, at, nlen) {
                    into.push((at, nlen));
                }
                i = at + nlen;
            }
            return;
        }
        let mut i = 0usize;
        while i + nlen <= hay.len() {
            if hay[i..i + nlen].eq_ignore_ascii_case(needle) {
                if !whole_word || is_whole_word(line, i, nlen) {
                    into.push((i, nlen));
                }
                i += nlen;
            } else {
                i += 1;
            }
        }
        return;
    }

    let needle: String = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return;
    }
    let mut lowered = String::with_capacity(line.len());
    let mut map: Vec<(usize, usize)> = Vec::with_capacity(line.len() + 1);
    for (orig_idx, ch) in line.char_indices() {
        let orig_end = orig_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            let start = lowered.len();
            lowered.push(lc);
            for _ in start..lowered.len() {
                map.push((orig_idx, orig_end));
            }
        }
    }
    let mut offset = 0usize;
    while offset + needle.len() <= lowered.len() {
        let Some(rel) = lowered[offset..].find(&needle) else {
            break;
        };
        let l_start = offset + rel;
        let l_end = l_start + needle.len();
        let orig_start = map[l_start].0;
        let orig_end = map[l_end - 1].1;
        let orig_len = orig_end - orig_start;
        if !whole_word || is_whole_word(line, orig_start, orig_len) {
            into.push((orig_start, orig_len));
        }
        offset = l_end;
    }
}

/// What a match becomes: `with`, its groups filled in from `compiled`, in upper and lower case like the text it takes
/// the place of when the options say so.
pub fn replacement_text(
    line: &str,
    column: usize,
    length: usize,
    with: &str,
    compiled: Option<&Regex>,
    options: FindOptions,
) -> String {
    let at = column..(column + length).min(line.len());
    let Some(found) = line.get(at.clone()) else {
        return with.to_owned();
    };
    let text = compiled.and_then(|regex| {
        // The match alone is quick to look at. If what stands around it matters, it's only found again in the whole line.
        let alone = regex.captures(found).filter(|captures| captures.get_match().range() == (0..found.len()));
        let captures = alone.or_else(|| regex.captures_iter(line).find(|captures| captures.get_match().range() == at))?;
        Some(horizon_text::filled_in(with, regex, &captures, [&line[..at.start], &line[at.end..]]))
    });
    let text = text.unwrap_or_else(|| with.to_owned());
    if options.keep_case { horizon_text::keep_case(found, &text) } else { text }
}

/// Replaces only the matches at `(line, column)` listed in `wanted`, preserving exact line endings.
/// Returns `(updated_text, replaced_count)`.
pub fn replace_in_text(
    text: &str,
    wanted: &HashSet<(usize, usize)>,
    query: &str,
    with: &str,
    options: FindOptions,
    compiled: Option<&Regex>,
) -> (String, usize) {
    // A new line in what is put in is written like the first one of the file.
    let ending = if text.find('\n').is_some_and(|at| text[..at].ends_with('\r')) { "\r\n" } else { "\n" };
    if let Some(regex) = compiled.filter(|_| goes_over_lines(query, options)) {
        return replace_over_lines(text, wanted, with, options, regex, ending);
    }
    let lines_wanted: HashSet<usize> = wanted.iter().map(|&(l, _)| l).collect();
    let mut out = String::with_capacity(text.len());
    let mut matches = Vec::new();
    let mut count = 0usize;
    let mut line = 0usize;
    let mut start = 0usize;

    loop {
        let newline = text[start..].find('\n').map(|i| start + i);
        let end = newline.unwrap_or(text.len());
        let content_end = if newline.is_some() && end > start && text.as_bytes()[end - 1] == b'\r' {
            end - 1
        } else {
            end
        };

        if lines_wanted.contains(&line) {
            let said = &text[start..content_end];
            all_matches_into(said, query, options, compiled, &mut matches);
            let mut from = 0usize;
            for &(col, len) in &matches {
                if !wanted.contains(&(line, col)) {
                    continue;
                }
                out.push_str(&said[from..col]);
                out.push_str(&replacement_text(said, col, len, with, compiled, options).replace('\n', ending));
                from = col + len;
                count += 1;
            }
            out.push_str(&said[from..]);
        } else {
            out.push_str(&text[start..content_end]);
        }

        let Some(nl) = newline else {
            break;
        };
        out.push_str(&text[content_end..=nl]);
        start = nl + 1;
        line += 1;
    }

    (out, count)
}

/// [`replace_in_text`] for a search whose matches go over the ends of lines.
fn replace_over_lines(
    text: &str,
    wanted: &HashSet<(usize, usize)>,
    with: &str,
    options: FindOptions,
    regex: &Regex,
    ending: &str,
) -> (String, usize) {
    let lines = Lines::of(text);
    let (mut out, mut from, mut count) = (String::with_capacity(text.len()), 0, 0);
    for at in lines.matches(regex, options).filter(|at| wanted.contains(&lines.place(at.start))) {
        out.push_str(&text[from..lines.before(at.start)]);
        from = lines.before(at.end);
        out.push_str(&replacement_text(&lines.text, at.start, at.len(), with, Some(regex), options).replace('\n', ending));
        count += 1;
    }
    out.push_str(&text[from..]);
    (out, count)
}

/// Replaces specified occurrences on disk while preserving BOM and original encoding (UTF-8,
/// UTF-16LE/BE, or Latin-1 fallback). Does not write the file if `count == 0`.
///
/// `keep` gets the text from before and keeps it somewhere. The file is only written if it could.
pub fn replace_in_file(
    path: &Path,
    wanted: &HashSet<(usize, usize)>,
    query: &str,
    with: &str,
    options: FindOptions,
    compiled: Option<&Regex>,
    keep: &mut dyn FnMut(&Path, &str) -> Result<(), String>,
) -> io::Result<usize> {
    let bytes = fs::read(path)?;
    let (encoding, bom_len, text) = decode_text_bytes(&bytes, path);
    let (swapped, count) = replace_in_text(&text, wanted, query, with, options, compiled);
    if count == 0 {
        return Ok(0);
    }
    // Bytes that no text has were replaced when it was read, and would stay so in the file.
    let whole = encode_text_bytes(&bytes[..bom_len], encoding, &text).is_ok_and(|same| same == bytes);
    if !whole {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the file contains bytes that aren't valid text. Nothing was replaced"));
    }
    let encoded = encode_text_bytes(&bytes[..bom_len], encoding, &swapped)?;
    keep(path, &text).map_err(io::Error::other)?;
    // A full disk must not leave half of the file.
    crate::editor::write_atomic(path, &encoded).map_err(io::Error::other)?;
    Ok(count)
}

/// The files of a replacement that are open nowhere. Many of them take a while, so [`Self::write`] can run on another thread.
#[derive(Debug, Default)]
pub struct ClosedFiles {
    files: Vec<(PathBuf, HashSet<(usize, usize)>)>,
    query: String,
    with: String,
    options: FindOptions,
    compiled: Option<Regex>,
}

impl ClosedFiles {
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Rewrites the files on disk, each with its encoding and line endings, and only after `keep` has kept its text from before.
    pub fn write(self, mut keep: impl FnMut(&Path, &str) -> Result<(), String>) -> Vec<ReplacedFile> {
        let Self { files, query, with, options, compiled } = self;
        let mut done = Vec::with_capacity(files.len());
        for (path, wanted) in files {
            let replaced = replace_in_file(&path, &wanted, &query, &with, options, compiled.as_ref(), &mut keep);
            let (count, error) = match replaced {
                Ok(count) => (count, None),
                Err(err) => (0, Some(err.to_string())),
            };
            done.push(ReplacedFile { path, count, error });
        }
        done
    }
}

/// Applies explicit user-triggered replacement over `results`: first in the open files, then in the closed ones, see
/// [`replace_in_open`] and [`ClosedFiles::write`].
pub fn replace_in(
    results: &[SearchResult],
    query: &str,
    with: &str,
    options: FindOptions,
    open_text: impl FnMut(&Path) -> Option<String>,
    rewrite_open: impl FnMut(&Path, String),
    keep: impl FnMut(&Path, &str) -> Result<(), String>,
) -> Vec<ReplacedFile> {
    let (mut done, closed) = replace_in_open(results, query, with, options, open_text, rewrite_open);
    done.extend(closed.write(keep));
    done
}

/// Replaces `results` in the open files and returns the closed ones, which are still as they were.
/// Open editor buffers are delegated to `open_text` / `rewrite_open` so the editor keeps buffer
/// and undo ownership.
pub fn replace_in_open(
    results: &[SearchResult],
    query: &str,
    with: &str,
    options: FindOptions,
    mut open_text: impl FnMut(&Path) -> Option<String>,
    mut rewrite_open: impl FnMut(&Path, String),
) -> (Vec<ReplacedFile>, ClosedFiles) {
    let mut done = Vec::new();
    if query.is_empty() {
        return (done, ClosedFiles::default());
    }
    let compiled = if options.regex {
        match build_regex(query, options) {
            Ok(re) => Some(re),
            Err(_) => return (done, ClosedFiles::default()),
        }
    } else {
        None
    };

    // Preserve first-seen file order while grouping case-insensitively on Windows.
    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, (PathBuf, HashSet<(usize, usize)>)> = HashMap::new();
    for item in results {
        let key = normalize_path_key(&item.path);
        if let Some((_, wanted)) = grouped.get_mut(&key) {
            wanted.insert((item.line, item.column));
        } else {
            let mut wanted = HashSet::new();
            wanted.insert((item.line, item.column));
            order.push(key.clone());
            grouped.insert(key, (item.path.clone(), wanted));
        }
    }

    let mut files = Vec::new();
    for key in order {
        let Some((path, wanted)) = grouped.remove(&key) else {
            continue;
        };
        let Some(text) = open_text(&path) else {
            files.push((path, wanted));
            continue;
        };
        let (swapped, count) =
            replace_in_text(&text, &wanted, query, with, options, compiled.as_ref());
        if count > 0 {
            rewrite_open(&path, swapped);
        }
        done.push(ReplacedFile {
            path,
            count,
            error: None,
        });
    }
    (done, ClosedFiles { files, query: query.to_owned(), with: with.to_owned(), options, compiled })
}

/// Enumerates the files across `roots` that can have text in them, respecting excludes, `.gitignore` chains,
/// repository worktree copies, and cooperative cancellation.
pub fn walk_text_files(
    roots: &[PathBuf],
    excludes: &Excludes,
    cancel: Option<&AtomicBool>,
) -> Vec<WalkedFile> {
    walk_files(roots, excludes, cancel, false)
}

/// The same with images for Quick Open, which opens them in their viewer.
pub fn walk_quick_open_files(
    roots: &[PathBuf],
    excludes: &Excludes,
    cancel: Option<&AtomicBool>,
) -> Vec<WalkedFile> {
    walk_files(roots, excludes, cancel, true)
}

fn walk_files(
    roots: &[PathBuf],
    excludes: &Excludes,
    cancel: Option<&AtomicBool>,
    include_media: bool,
) -> Vec<WalkedFile> {
    let open_names: HashSet<String> = roots
        .iter()
        .filter_map(|r| {
            r.file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
        })
        .collect();
    let walk = Walk {
        excludes,
        open_names: &open_names,
        cancel,
        include_media,
    };
    let folders = Folders::new(roots.iter().rev().map(|root| Folder {
        path: root.clone(),
        relative: String::new(),
        ignores: Arc::default(),
        is_root: true,
    }));

    let workers = background_workers();
    let mut found: Vec<(String, WalkedFile)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut files = Vec::new();
                    while let Some(turn) = folders.next() {
                        let inner = walk.list(&turn.folder, &mut files);
                        folders.add(inner);
                    }
                    let mut files: Vec<_> = files
                        .into_iter()
                        .map(|f: WalkedFile| (f.path.to_string_lossy().to_ascii_lowercase(), f))
                        .collect();
                    files.sort_unstable_by(by_path);
                    files
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    });
    // What the workers sorted are runs to this sort, it only merges them.
    found.sort_by(by_path);
    if roots.len() > 1 {
        let mut seen: HashSet<String> = HashSet::new();
        found.retain(|(_, f)| seen.insert(normalize_path_key(&f.path)));
    }
    found.into_iter().map(|(_, f)| f).collect()
}

/// How many threads read a folder in the background. Half the cores are nearly as fast as all of
/// them, since the disk's directory is one for all, and leave the others to who is typing.
pub(crate) fn background_workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8))
}

fn by_path(a: &(String, WalkedFile), b: &(String, WalkedFile)) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then_with(|| a.1.path.cmp(&b.1.path))
}

/// A folder that is still to be listed.
struct Folder {
    path: PathBuf,
    /// Its place inside its root, with forward slashes, empty for the root.
    relative: String,
    /// The ignore files of the folders above it, up to its repository.
    ignores: Arc<Vec<IgnoreFile>>,
    is_root: bool,
}

/// The folders still to be listed, which the listing of others adds to.
struct Folders {
    /// With how many are being listed right now.
    open: Mutex<(Vec<Folder>, usize)>,
    changed: Condvar,
}

/// A folder being listed. The walk is over when none is and none is left.
struct Turn<'a> {
    folder: Folder,
    folders: &'a Folders,
}

impl Folders {
    fn new(roots: impl Iterator<Item = Folder>) -> Self {
        Self {
            open: Mutex::new((roots.collect(), 0)),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, (Vec<Folder>, usize)> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next folder, waiting for one while others are being listed.
    fn next(&self) -> Option<Turn<'_>> {
        let mut open = self.lock();
        loop {
            if let Some(folder) = open.0.pop() {
                open.1 += 1;
                return Some(Turn {
                    folder,
                    folders: self,
                });
            }
            if open.1 == 0 {
                return None;
            }
            open = self
                .changed
                .wait(open)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn add(&self, folders: Vec<Folder>) {
        if !folders.is_empty() {
            self.lock().0.extend(folders);
            self.changed.notify_all();
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut open = self.folders.lock();
        open.1 -= 1;
        if open.1 == 0 {
            self.folders.changed.notify_all();
        }
    }
}

fn is_heavy_ignored_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("target")
        || name.eq_ignore_ascii_case("node_modules")
        || name.eq_ignore_ascii_case(".git")
        || name.eq_ignore_ascii_case("bin")
        || name.eq_ignore_ascii_case("obj")
}

fn is_quick_open_media_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ico") || crate::preview::is_picture_path(path))
}

/// What every folder of a walk is listed by.
struct Walk<'a> {
    excludes: &'a Excludes,
    /// The names of the open folders. A linked worktree of the same name inside one is a copy.
    open_names: &'a HashSet<String>,
    cancel: Option<&'a AtomicBool>,
    include_media: bool,
}

impl Walk<'_> {
    /// Adds the files of `folder` to `out` and returns the folders in it to go on with.
    fn list(&self, folder: &Folder, out: &mut Vec<WalkedFile>) -> Vec<Folder> {
        let excludes = self.excludes;
        let relative = &folder.relative;
        if is_cancelled(self.cancel) {
            return Vec::new();
        }
        let Ok(read_dir) = fs::read_dir(&folder.path) else {
            return Vec::new();
        };

        let mut files: Vec<(fs::DirEntry, PathBuf, String)> = Vec::new();
        let mut dirs: Vec<(PathBuf, String)> = Vec::new();
        let mut has_gitignore = false;
        let mut git = None;

        for entry in read_dir.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case(".git") {
                git = if ft.is_symlink() {
                    fs::metadata(entry.path()).ok().map(|m| m.file_type())
                } else {
                    Some(ft)
                };
            }
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if is_heavy_ignored_dir(&name) && excludes.skipped(&name, true) {
                    continue;
                }
                dirs.push((entry.path(), name));
            } else if ft.is_file() {
                if name.eq_ignore_ascii_case(IgnoreFile::FILE) {
                    has_gitignore = true;
                }
                if name.starts_with("~syncthing~") {
                    continue;
                }
                let path = entry.path();
                if is_never_text(&path)
                    && !(self.include_media && is_quick_open_media_file(&path))
                {
                    continue;
                }
                files.push((entry, path, name));
            }
        }

        let is_repository = git.is_some_and(|t| t.is_dir());
        if !folder.is_root {
            let is_git_file = git.is_some_and(|t| t.is_file());
            let name = folder
                .path
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default();
            if is_repository_copy(&folder.path, &name, is_repository, is_git_file)
                || (is_git_file && self.open_names.contains(&name.to_ascii_lowercase()))
            {
                return Vec::new();
            }
        }

        let mut ignores = if is_repository && !folder.is_root {
            Arc::default()
        } else {
            Arc::clone(&folder.ignores)
        };
        if excludes.use_ignore_files()
            && has_gitignore
            && let Some(own) = IgnoreFile::load_in(&folder.path, relative)
        {
            Arc::make_mut(&mut ignores).push(own);
        }

        let inside = |name: &str| {
            if relative.is_empty() {
                name.to_owned()
            } else {
                format!("{relative}/{name}")
            }
        };
        for (entry, path, name) in files {
            let inside = inside(&name);
            if excludes.skipped(&inside, false)
                || (!ignores.is_empty() && IgnoreFile::ignored(&ignores, &inside, false))
            {
                continue;
            }
            let meta = entry.metadata().ok();
            out.push(WalkedFile {
                path,
                length: meta.as_ref().map_or(0, fs::Metadata::len),
                modified: meta.and_then(|m| m.modified().ok()),
            });
        }

        let mut inner = Vec::new();
        for (path, name) in dirs {
            let under = inside(&name);
            if excludes.skipped(&under, true) {
                continue;
            }
            // A repository of its own is listed though the one around it ignores it.
            if !ignores.is_empty()
                && IgnoreFile::ignored(&ignores, &under, true)
                && !path.join(".git").is_dir()
            {
                continue;
            }
            inner.push(Folder {
                path,
                relative: under,
                ignores: Arc::clone(&ignores),
                is_root: false,
            });
        }
        inner
    }
}

fn is_repository_copy(folder: &Path, name: &str, git_dir: bool, git_file: bool) -> bool {
    if name.starts_with('.') && (git_dir || git_file) {
        return true;
    }
    if !git_file {
        return false;
    }
    let Ok(file) = fs::File::open(folder.join(".git")) else {
        return false;
    };
    let mut reader = BufReader::new(file);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return false;
    }
    let lowered = first.replace('\\', "/").to_ascii_lowercase();
    lowered.starts_with("gitdir:") && lowered.contains("/worktrees/")
}

/// Counts newline bytes (`b'\n'`) in `bytes`.
#[inline]
fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

/// Scans a raw UTF-8/ASCII buffer with `ByteSearcher`, decoding lines ONLY around actual hits.
#[allow(clippy::too_many_arguments)]
fn scan_bytes_for_hits(
    bytes: &[u8],
    path: &Path,
    roots: &[PathBuf],
    searcher: &ByteSearcher<'_>,
    whole_word: bool,
    remaining_budget: usize,
    out: &mut Vec<SearchResult>,
) -> bool {
    let nlen = searcher.needle.len();
    let Some(first_hit) = searcher.find_next(bytes, 0) else {
        return false;
    };

    let mut pos = first_hit;
    let mut line_no = count_newlines(&bytes[..first_hit]);
    let mut line_counted_to = first_hit;
    let mut relative: Option<String> = None;
    let mut file_hit = false;

    loop {
        if out.len() >= remaining_budget {
            break;
        }
        // Check whole-word directly on raw bytes before extracting the line.
        if whole_word && !is_whole_word_bytes(bytes, pos, nlen) {
            let next_from = pos + 1;
            let Some(next_pos) = searcher.find_next(bytes, next_from) else {
                break;
            };
            line_no += count_newlines(&bytes[line_counted_to..next_pos]);
            line_counted_to = next_pos;
            pos = next_pos;
            continue;
        }

        // Expand around `pos` to enclosing line boundaries.
        let line_start = bytes[..pos]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let raw_line_end = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| pos + i);
        let line_end = if raw_line_end > line_start && bytes[raw_line_end - 1] == b'\r' {
            raw_line_end - 1
        } else {
            raw_line_end
        };

        let line_bytes = &bytes[line_start..line_end];
        let said = std::str::from_utf8(line_bytes)
            .map(std::borrow::Cow::Borrowed)
            .unwrap_or_else(|_| String::from_utf8_lossy(line_bytes));
        let relative = relative.get_or_insert_with(|| relative_to(roots, path));
        out.push(SearchResult::new(path, relative, &said, line_no, (pos - line_start, nlen)));
        file_hit = true;

        // Advance non-overlapping past this match.
        let next_from = pos + nlen;
        let Some(next_pos) = searcher.find_next(bytes, next_from) else {
            break;
        };
        line_no += count_newlines(&bytes[line_counted_to..next_pos]);
        line_counted_to = next_pos;
        pos = next_pos;
    }

    file_hit
}

/// Line-by-line scan for regex, Unicode non-ASCII, or UTF-16 decoded text.
#[allow(clippy::too_many_arguments)]
fn scan_text_lines_for_hits(
    content: &str,
    path: &Path,
    roots: &[PathBuf],
    query: &str,
    options: FindOptions,
    compiled: Option<&Regex>,
    matches: &mut Vec<(usize, usize)>,
    remaining_budget: usize,
    out: &mut Vec<SearchResult>,
) -> bool {
    if let Some(regex) = compiled.filter(|_| goes_over_lines(query, options)) {
        return scan_all_lines_for_hits(content, path, roots, options, regex, remaining_budget, out);
    }
    let mut file_hit = false;
    let mut relative: Option<String> = None;
    let mut line = 0usize;
    let mut start = 0usize;

    while out.len() < remaining_budget {
        let newline = content[start..].find('\n').map(|i| start + i);
        let end = newline.unwrap_or(content.len());
        let content_end =
            if newline.is_some() && end > start && content.as_bytes()[end - 1] == b'\r' {
                end - 1
            } else {
                end
            };
        let said = &content[start..content_end];

        all_matches_into(said, query, options, compiled, matches);
        if !matches.is_empty() {
            file_hit = true;
            let relative = relative.get_or_insert_with(|| relative_to(roots, path));
            let room = remaining_budget.saturating_sub(out.len());
            out.extend(matches.iter().take(room).map(|at| SearchResult::new(path, relative, said, line, *at)));
        }

        let Some(nl) = newline else {
            break;
        };
        start = nl + 1;
        line += 1;
    }

    file_hit
}

/// [`scan_text_lines_for_hits`] for a search whose matches go over the ends of lines.
fn scan_all_lines_for_hits(
    content: &str,
    path: &Path,
    roots: &[PathBuf],
    options: FindOptions,
    regex: &Regex,
    remaining_budget: usize,
    out: &mut Vec<SearchResult>,
) -> bool {
    /// The most of a match that is kept to show what it becomes.
    const KEPT: usize = 2000;
    let lines = Lines::of(content);
    let relative = relative_to(roots, path);
    let before = out.len();
    let room = remaining_budget.saturating_sub(before);
    out.extend(lines.matches(regex, options).take(room).map(|at| {
        let ((line, column), end) = (lines.place(at.start), lines.place(at.end));
        let said = lines.line(line);
        let length = if end.0 == line { end.1 - column } else { said.len() - column };
        let mut result = SearchResult::new(path, &relative, said, line, (column, length));
        result.over_lines = (end.0 > line).then(|| {
            let text = if at.len() <= KEPT { lines.text[at].to_owned() } else { String::new() };
            OverLines { end, text }
        });
        result
    }));
    out.len() > before
}

/// Runs a full cancellable workspace Find in Files pass across `roots`.
/// Unsaved editor contents in `open_buffers` (keyed by normalized path) override disk content. With `only_open`
/// nothing else is searched, and no folder is walked for it.
///
/// Uses a multi-threaded raw-byte Boyer-Moore-Horspool scanner with per-worker reused scratch
/// buffers for ASCII literal queries, checking only the first 512 bytes for NUL binary early-exit
/// and deferring UTF-8 decoding and line splitting until a real byte hit occurs.
pub fn search_workspace(
    request: &SearchRequest,
    open_buffers: &HashMap<String, OpenText>,
    cancel: Option<&AtomicBool>,
) -> SearchOutcome {
    search_and_tell(request, open_buffers, cancel, &|_, _| {})
}

/// [`search_workspace`] that tells what it found in a file as soon as it has read it, with the place the file has
/// among all of them. It is told from many threads and in no order.
fn search_and_tell(
    request: &SearchRequest,
    open_buffers: &HashMap<String, OpenText>,
    cancel: Option<&AtomicBool>,
    tell: &(dyn Fn(usize, &[SearchResult]) + Sync),
) -> SearchOutcome {
    let (roots, query, options) = (request.roots.as_slice(), request.query.as_str(), request.options);
    let most_read = request.most_read();
    let began = Instant::now();
    let mut outcome = SearchOutcome::default();
    if query.is_empty() {
        return outcome;
    }

    let compiled = if options.regex {
        match build_regex(query, options) {
            Ok(re) => Some(re),
            Err(err) => {
                outcome.error = Some(err);
                return outcome;
            }
        }
    } else {
        None
    };

    let scope = Scope::parse(&request.include, &request.exclude);
    let walked = if request.only_open {
        // Somebody who has a file open wants it searched, also where the settings leave its folder out.
        let mut open: Vec<_> = open_buffers.iter().collect();
        open.sort_unstable_by_key(|(key, _)| *key);
        let open = open.into_iter().map(|(_, file)| (file.path.clone(), file.text.len() as u64));
        open.map(|(path, length)| WalkedFile { path, length, modified: None }).collect()
    } else {
        walk_text_files(roots, &request.excludes, cancel)
    };
    if is_cancelled(cancel) {
        outcome.cancelled = true;
        return outcome;
    }

    let candidates: Vec<WalkedFile> = if let Some(sc) = &scope {
        walked
            .into_iter()
            .filter(|f| in_scope(sc, roots, &f.path))
            .collect()
    } else {
        walked
    };
    if candidates.is_empty() {
        return outcome;
    }

    let use_byte_search = !options.regex && query.is_ascii();
    let byte_searcher =
        use_byte_search.then(|| ByteSearcher::new(query.as_bytes(), options.match_case));

    let worker_count = if candidates.len() < 16 {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(2, 12)
            .min(candidates.len())
    };

    let next_idx = AtomicUsize::new(0);
    let total_hits = AtomicUsize::new(0);
    let truncated_flag = AtomicBool::new(false);
    let cancelled_flag = AtomicBool::new(false);
    // Twelve of the largest files at once would need gigabytes.
    let reads_large = Mutex::new(());

    let run_worker = || -> (usize, usize, LeftOut, Vec<(usize, Vec<SearchResult>)>) {
        let mut scratch: Vec<u8> = Vec::with_capacity(64 * 1024);
        let mut line_matches: Vec<(usize, usize)> = Vec::new();
        let mut local_scanned = 0usize;
        let mut local_matched = 0usize;
        let mut left_out = LeftOut::default();
        let mut local_hits: Vec<(usize, Vec<SearchResult>)> = Vec::new();

        loop {
            if scratch.capacity() as u64 > MAX_READ_BYTES * 2 {
                scratch = Vec::new();
            }
            if is_cancelled(cancel) {
                cancelled_flag.store(true, Ordering::Relaxed);
                break;
            }
            if total_hits.load(Ordering::Relaxed) >= MOST_FOUND {
                truncated_flag.store(true, Ordering::Relaxed);
                break;
            }
            let file_idx = next_idx.fetch_add(1, Ordering::Relaxed);
            let Some(file) = candidates.get(file_idx) else {
                break;
            };

            let mut file_results = Vec::new();
            let hit;

            let open_override = if open_buffers.is_empty() {
                None
            } else {
                let norm_key = normalize_path_key(&file.path);
                open_buffers.get(&norm_key).map(|file| file.text.as_str())
            };

            if let Some(open) = open_override {
                local_scanned += 1;
                if let Some(searcher) = &byte_searcher {
                    hit = scan_bytes_for_hits(
                        open.as_bytes(),
                        &file.path,
                        roots,
                        searcher,
                        options.whole_word,
                        MOST_FOUND,
                        &mut file_results,
                    );
                } else {
                    hit = scan_text_lines_for_hits(
                        open,
                        &file.path,
                        roots,
                        query,
                        options,
                        compiled.as_ref(),
                        &mut line_matches,
                        MOST_FOUND,
                        &mut file_results,
                    );
                }
            } else {
                // A file whose name says nothing is looked at first. Nobody is told that one full of data isn't searched.
                let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                let is_named_a_text = is_text_file(&file.path, &name);
                if !is_named_a_text && begins_with_data(&file.path) {
                    continue;
                }
                if file.length > most_read {
                    left_out.large += 1;
                    continue;
                }
                let is_large = file.length > MAX_READ_BYTES;
                let _one_at_a_time = is_large.then(|| reads_large.lock().unwrap_or_else(PoisonError::into_inner));
                let Some(len) = read_raw_into(&file.path, &mut scratch) else {
                    left_out.unreadable += 1;
                    continue;
                };
                if len as u64 > most_read {
                    left_out.large += 1;
                    continue;
                }
                if is_binary_prefix(&scratch) {
                    left_out.binary += 1;
                    continue;
                }
                let has_utf16_bom =
                    scratch.starts_with(&[0xFF, 0xFE]) || scratch.starts_with(&[0xFE, 0xFF]);
                local_scanned += 1;

                let is_utf8 = || std::str::from_utf8(&scratch).is_ok();
                let by_bytes = byte_searcher
                    .as_ref()
                    .filter(|_| !has_utf16_bom && (query.is_ascii() || is_utf8()))
                    .map(|searcher| {
                        scan_bytes_for_hits(
                            &scratch,
                            &file.path,
                            roots,
                            searcher,
                            options.whole_word,
                            MOST_FOUND,
                            &mut file_results,
                        )
                    });
                // In an encoding from before Unicode the bytes of a line don't say where something is in its text.
                if let Some(found) = by_bytes
                    && (!found || is_utf8())
                {
                    hit = found;
                } else {
                    file_results.clear();
                    let (_, _, text) = decode_text_bytes(&scratch, &file.path);
                    if text.contains('\0') {
                        local_scanned -= 1;
                        left_out.binary += usize::from(is_named_a_text);
                        continue;
                    }
                    hit = scan_text_lines_for_hits(
                        &text,
                        &file.path,
                        roots,
                        query,
                        options,
                        compiled.as_ref(),
                        &mut line_matches,
                        MOST_FOUND,
                        &mut file_results,
                    );
                }
            }

            if hit {
                local_matched += 1;
                let prev = total_hits.fetch_add(file_results.len(), Ordering::Relaxed);
                if prev + file_results.len() >= MOST_FOUND {
                    truncated_flag.store(true, Ordering::Relaxed);
                }
                tell(file_idx, &file_results);
                local_hits.push((file_idx, file_results));
            }
        }

        (local_scanned, local_matched, left_out, local_hits)
    };

    let mut per_file_hits: Vec<(usize, Vec<SearchResult>)> = Vec::new();
    if worker_count <= 1 {
        let (scanned, matched, left_out, hits) = run_worker();
        outcome.left_out = left_out;
        outcome.files_scanned = scanned;
        outcome.files_matched = matched;
        per_file_hits = hits;
    } else {
        let outputs: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..worker_count).map(|_| scope.spawn(run_worker)).collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (scanned, matched, left_out, hits) in outputs {
            outcome.left_out += left_out;
            outcome.files_scanned += scanned;
            outcome.files_matched += matched;
            per_file_hits.extend(hits);
        }
    }

    outcome.cancelled = cancelled_flag.load(Ordering::Relaxed);
    outcome.truncated = truncated_flag.load(Ordering::Relaxed);

    per_file_hits.sort_unstable_by_key(|(idx, _)| *idx);
    let mut matched_files = 0usize;
    for (_, results) in per_file_hits {
        if outcome.results.len() >= MOST_FOUND {
            outcome.truncated = true;
            break;
        }
        let room = MOST_FOUND - outcome.results.len();
        if !results.is_empty() {
            matched_files += 1;
        }
        if results.len() > room {
            outcome.results.extend(results.into_iter().take(room));
            outcome.truncated = true;
            break;
        }
        outcome.results.extend(results);
    }
    outcome.files_matched = matched_files;
    outcome.took = began.elapsed();
    outcome
}

/// Normalized path key used for deduplicating files and matching open buffers.
pub fn normalize_path_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

/// Relative display path across one or more workspace roots (prefixes root name when multi-root).
pub fn relative_to(roots: &[PathBuf], path: &Path) -> String {
    let mut best: Option<&Path> = None;
    let path_norm = normalize_path_key(path);
    for root in roots {
        let root_norm = normalize_path_key(root);
        let root_norm = root_norm.trim_end_matches('/');
        let inside_root = path_norm == root_norm
            || path_norm
                .strip_prefix(root_norm)
                .is_some_and(|rest| rest.starts_with('/'));
        if inside_root && best.is_none_or(|b| root.as_os_str().len() > b.as_os_str().len()) {
            best = Some(root.as_path());
        }
    }
    let Some(root) = best else {
        return path.to_string_lossy().replace('\\', "/");
    };
    let inside = Excludes::relative(root, path);
    if roots.len() > 1
        && let Some(name) = root.file_name()
    {
        format!("{}/{inside}", name.to_string_lossy())
    } else {
        inside
    }
}

/// What a running search has to say.
#[derive(Debug)]
pub enum SearchSaid {
    /// What is in some files so far, each with its place among all files.
    Found(Vec<(usize, Vec<SearchResult>)>),
    /// It is over, and this is everything in order.
    Done(SearchOutcome),
}

/// Searches the workspace behind the frames. Starting another search ends the one that runs.
#[derive(Debug, Default)]
pub struct SearchRunner {
    active_cancel: Option<Arc<AtomicBool>>,
    rx: Option<Receiver<SearchSaid>>,
}

impl SearchRunner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_running(&self) -> bool {
        self.rx.is_some()
    }

    /// A search that says what a test tells it to.
    #[cfg(test)]
    pub(super) fn told() -> (mpsc::Sender<SearchSaid>, Self) {
        let (tell, rx) = mpsc::channel();
        let mut runner = Self::default();
        runner.rx = Some(rx);
        (tell, runner)
    }

    pub fn cancel(&mut self) {
        if let Some(flag) = self.active_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.rx = None;
    }

    pub fn start(&mut self, request: SearchRequest, open_buffers: HashMap<String, OpenText>) {
        self.cancel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_cancel = Some(Arc::clone(&cancel));
        let (tx, rx) = crate::answers::channel();
        self.rx = Some(rx);

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = std::thread::Builder::new()
                .name("hex-search".to_owned())
                .spawn(move || {
                    let outcome = search_and_tell(&request, &open_buffers, Some(&cancel), &|at, found| {
                        let _ = tx.send(SearchSaid::Found(vec![(at, found.to_vec())]));
                    });
                    let _ = tx.send(SearchSaid::Done(outcome));
                });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let outcome = search_workspace(&request, &open_buffers, Some(&cancel));
            let _ = tx.send(SearchSaid::Done(outcome));
        }
    }

    /// What the search found since the last look, without waiting for it. A search that was cancelled has no
    /// receiver any more, so nothing of it comes out here.
    pub fn poll(&mut self) -> Option<SearchSaid> {
        let rx = self.rx.as_ref()?;
        let mut found = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(SearchSaid::Found(more)) => found.extend(more),
                Ok(SearchSaid::Done(outcome)) => {
                    self.rx = None;
                    self.active_cancel = None;
                    return (!outcome.cancelled).then_some(SearchSaid::Done(outcome));
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.active_cancel = None;
                    break;
                }
            }
        }
        (!found.is_empty()).then_some(SearchSaid::Found(found))
    }
}

impl Drop for SearchRunner {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn in_scope(scope: &Scope, roots: &[PathBuf], full: &Path) -> bool {
    let mut best: Option<&Path> = None;
    let full_norm = normalize_path_key(full);
    for root in roots {
        let root_norm = normalize_path_key(root);
        if full_norm.starts_with(&root_norm)
            && best.is_none_or(|b| root.as_os_str().len() > b.as_os_str().len())
        {
            best = Some(root.as_path());
        }
    }
    let Some(root) = best else {
        let name = full
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return scope.keeps(&name, None);
    };
    let inside = Excludes::relative(root, full);
    let named = if roots.len() > 1 {
        root.file_name()
            .map(|n| format!("{}/{inside}", n.to_string_lossy()))
    } else {
        None
    };
    scope.keeps(&inside, named.as_deref())
}

/// Reads raw file bytes into a reused caller buffer (`0` heap allocations once warmed).
fn read_raw_into(path: &Path, buf: &mut Vec<u8>) -> Option<usize> {
    buf.clear();
    let mut file = File::open(path).ok()?;
    file.read_to_end(buf).ok()
}

/// Whether the file is none with text, by its first bytes. One that can't be read isn't said to be.
fn begins_with_data(path: &Path) -> bool {
    let mut first = Vec::with_capacity(512);
    File::open(path).is_ok_and(|file| file.take(512).read_to_end(&mut first).is_ok() && is_binary_prefix(&first))
}

#[allow(dead_code)]
fn read_text_if_not_binary(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if is_binary_prefix(&bytes) {
        return None;
    }
    let has_utf16_bom = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !has_utf16_bom && bytes.contains(&0) {
        return None;
    }
    let (_, _, text) = decode_text_bytes(&bytes, path);
    (!text.contains('\0')).then_some(text)
}

#[derive(Clone, Copy)]
enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Legacy(&'static encoding_rs::Encoding),
    /// Bytes that are no text, one character for each.
    Latin1,
}

fn decode_text_bytes(bytes: &[u8], path: &Path) -> (TextEncoding, usize, String) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let text = String::from_utf8_lossy(&bytes[3..]).into_owned();
        return (TextEncoding::Utf8, 3, text);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && !bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        let body = &bytes[2..];
        let units: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return (TextEncoding::Utf16Le, 2, String::from_utf16_lossy(&units));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let body = &bytes[2..];
        let units: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return (TextEncoding::Utf16Be, 2, String::from_utf16_lossy(&units));
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (TextEncoding::Utf8, 0, s.to_owned()),
        Err(_) => match legacy::read(bytes, path) {
            Some((text, encoding)) => (TextEncoding::Legacy(encoding), 0, text),
            None => (TextEncoding::Latin1, 0, bytes.iter().map(|&b| b as char).collect()),
        },
    }
}

/// An error for a character that the encoding doesn't have.
fn encode_text_bytes(bom: &[u8], encoding: TextEncoding, text: &str) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(bom.len() + text.len());
    out.extend_from_slice(bom);
    match encoding {
        TextEncoding::Utf8 => out.extend_from_slice(text.as_bytes()),
        TextEncoding::Utf16Le => {
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
        TextEncoding::Utf16Be => {
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
        }
        TextEncoding::Legacy(encoding) => {
            let bytes = legacy::encode(text, encoding).map_err(|ch| {
                let name = legacy::label(encoding);
                io::Error::new(io::ErrorKind::InvalidData, format!("encoding {name} can't represent {ch}. Save as UTF-8 first"))
            })?;
            out.extend_from_slice(&bytes);
        }
        TextEncoding::Latin1 => {
            for ch in text.chars() {
                out.push(u8::try_from(ch).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?);
            }
        }
    }
    Ok(out)
}

/// Whether the ending is that of a format without text, so that nobody has to look into the file. Every other one can have some,
/// whatever its language is.
fn is_never_text(path: &Path) -> bool {
    const ENDINGS: &[&str] = &[
        // Programs and what compilers make.
        "exe", "dll", "pdb", "lib", "ilk", "exp", "o", "a", "so", "dylib", "class", "jar", "war", "pyc", "pyo", "pyd", "wasm", "node",
        "rlib", "rmeta", "snk", "suo",
        // Archives and installers.
        "zip", "7z", "rar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "tar", "cab", "iso", "dmg", "msi", "deb", "rpm", "apk", "aab", "ipa",
        "nupkg", "whl",
        // Images, sound and film.
        "png", "jpg", "jpeg", "gif", "bmp", "tga", "webp", "avif", "heic", "hdr", "exr", "pfm", "ico", "icns", "tif", "tiff", "psd",
        "xcf", "dds", "ktx", "ktx2", "wav", "mp3", "ogg", "opus", "flac", "m4a", "aac", "mp4", "mkv", "webm", "mov", "avi", "wmv",
        // Fonts, models and documents.
        "ttf", "otf", "ttc", "woff", "woff2", "eot", "glb", "groom", "fbx", "blend", "uasset", "umap", "hpak", "pdf", "doc", "docx", "xls",
        "xlsx", "ppt", "pptx", "odt", "ods", "db", "sqlite", "sqlite3", "mdb",
    ];
    path.extension().and_then(|ending| ending.to_str()).is_some_and(|ending| ENDINGS.iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

/// Whether the name says that a file is a text. What says nothing can be one all the same.
pub fn is_text_file(path: &Path, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "dockerfile"
            | "makefile"
            | "gnumakefile"
            | "cmakelists.txt"
            | "rakefile"
            | "gemfile"
            | "jenkinsfile"
            | "license"
            | "readme"
            | "authors"
            | "changelog"
            | "contributing"
            | ".gitignore"
            | ".gitattributes"
            | ".gitmodules"
            | ".editorconfig"
            | ".env"
    ) || lower.starts_with(".env.")
    {
        return true;
    }

    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "rs" | "toml"
            | "lock"
            | "cs"
            | "csproj"
            | "props"
            | "targets"
            | "sln"
            | "slnx"
            | "fs"
            | "fsx"
            | "vb"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hh"
            | "hpp"
            | "hxx"
            | "m"
            | "mm"
            | "d"
            | "di"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "js"
            | "mjs"
            | "cjs"
            | "jsx"
            | "ts"
            | "mts"
            | "cts"
            | "tsx"
            | "py"
            | "pyi"
            | "rb"
            | "php"
            | "lua"
            | "pl"
            | "pm"
            | "r"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "psm1"
            | "psd1"
            | "bat"
            | "cmd"
            | "sql"
            | "hor"
            | "hidl"
            | "jab"
            | "hex-workspace"
            | "slang"
            | "hlsl"
            | "glsl"
            | "wgsl"
            | "vert"
            | "frag"
            | "comp"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "xml"
            | "svg"
            | "json"
            | "jsonc"
            | "json5"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "md"
            | "markdown"
            | "txt"
            | "rst"
            | "adoc"
            | "tex"
            | "csv"
            | "tsv"
            | "log"
            | "diff"
            | "patch"
            | "gradle"
            | "cmake"
            | "meson"
            | "proto"
            | "graphql"
            | "tf"
            | "tfvars"
            | "hcl"
            | "vue"
            | "svelte"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn byte_searcher_case_sensitive_and_insensitive() {
        let hay = b"alpha Beta GAMMA beta delta Alpha";
        let cs = ByteSearcher::new(b"Beta", true);
        assert_eq!(cs.find_next(hay, 0), Some(6));
        assert_eq!(cs.find_next(hay, 10), None);

        let ci = ByteSearcher::new(b"beta", false);
        assert_eq!(ci.find_next(hay, 0), Some(6));
        assert_eq!(ci.find_next(hay, 10), Some(17));
        assert_eq!(ci.find_next(hay, 21), None);

        let single = ByteSearcher::new(b"g", false);
        assert_eq!(single.find_next(hay, 0), Some(11));
    }

    #[test]
    fn binary_prefix_rejects_early_nul_and_allows_utf16_bom() {
        let mut bin = vec![b'a'; 600];
        bin[128] = 0;
        assert!(is_binary_prefix(&bin));

        let mut utf16 = vec![0xFF, 0xFE, b'H', 0, b'i', 0];
        assert!(!is_binary_prefix(&utf16));
        utf16[0] = 0xFE;
        utf16[1] = 0xFF;
        assert!(!is_binary_prefix(&utf16));
    }

    /// Writes `files` below a folder of its own and lists it as Find in Files does.
    fn listed(name: &str, files: &[(&str, &str)], roots: &[&str]) -> Vec<String> {
        let top = std::env::temp_dir().join(format!("hex_walk_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        for (path, text) in files {
            let path = top.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let roots: Vec<PathBuf> = roots
            .iter()
            .map(|root| root.split('/').fold(top.clone(), |at, part| at.join(part)))
            .collect();
        let found = walk_text_files(&roots, &Excludes::usual(), None);
        let found = found
            .iter()
            .map(|f| Excludes::relative(&top, &f.path))
            .collect();
        fs::remove_dir_all(&top).unwrap();
        found
    }

    #[test]
    fn a_replacement_is_written_like_what_was_there_when_asked_to() {
        let text = "colour Colour\r\nCOLOUR";
        let wanted = HashSet::from([(0, 0), (0, 7), (1, 0)]);
        for (keep_case, said) in [(true, "tone Tone\r\nTONE"), (false, "tone tone\r\ntone")] {
            let options = FindOptions { keep_case, ..FindOptions::default() };
            let replaced = replace_in_text(text, &wanted, "colour", "tone", options, None);
            assert_eq!(replaced, (said.to_owned(), 3));
        }
    }

    #[test]
    fn a_replacement_that_the_file_cannot_hold_changes_nothing() {
        let folder = std::env::temp_dir().join(format!("hex-replace-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("file.txt");
        // The place of "dash", as a search finds it.
        let wanted = HashSet::from([(0, 5)]);
        // UTF-16 with half of a pair at the end, which is no character.
        let mut torn = vec![0xFF, 0xFE];
        torn.extend("Tuer dash\r\n".encode_utf16().flat_map(u16::to_le_bytes).chain([0x00, 0xD8]));
        for (bytes, with, replaced) in [
            // Windows 1252 has a dash, but no arrow.
            (b"T\xfcr dash\r\n".to_vec(), "\u{2014}", Some(b"T\xfcr \x97\r\n".to_vec())),
            (b"T\xfcr dash\r\n".to_vec(), "\u{2192}", None),
            (b"T\xfcr dash\r\n".to_vec(), "\u{e4}", Some(b"T\xfcr \xe4\r\n".to_vec())),
            (torn, "-", None),
            (b"Tuer dash\r\n".to_vec(), "\u{2014}", Some("Tuer \u{2014}\r\n".as_bytes().to_vec())),
        ] {
            fs::write(&file, &bytes).expect("written");
            let mut kept = Vec::new();
            let mut keep = |_: &Path, text: &str| {
                kept.push(text.to_owned());
                Ok(())
            };
            let done = replace_in_file(&file, &wanted, "dash", with, FindOptions::default(), None, &mut keep);
            // A version is only kept of a file that is written then.
            assert_eq!(kept.len(), usize::from(replaced.is_some()), "{bytes:?}");
            assert_eq!(done.ok(), replaced.as_ref().map(|_| 1), "{bytes:?}");
            assert_eq!(fs::read(&file).expect("the file"), replaced.unwrap_or(bytes));
        }
        fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn text_in_an_encoding_from_before_unicode_is_found_where_it_is() {
        let folder = std::env::temp_dir().join(format!("hex-search-old-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        fs::write(folder.join("old.txt"), b"// eine lange Zeile\n// die Gr\xf6\xdfe der T\xfcr\n").expect("written");
        for (query, column) in [("Gr\u{f6}\u{df}e", 7), ("der", 15), ("DER", 15)] {
            let options = FindOptions { match_case: query != "DER", ..FindOptions::default() };
            let request = SearchRequest { roots: vec![folder.clone()], query: query.to_owned(), options, ..SearchRequest::default() };
            let found = search_workspace(&request, &HashMap::new(), None);
            let places: Vec<_> = found.results.iter().map(|hit| (hit.line, hit.column, hit.length)).collect();
            assert_eq!(places, [(1, column, query.len())], "{query}");
            assert_eq!(found.results[0].line_text, "// die Gr\u{f6}\u{df}e der T\u{fc}r");
        }
        fs::remove_dir_all(folder).expect("removed");
    }

    /// A match over several lines is found and replaced whatever ends the lines of the file, which stay as they are.
    #[test]
    fn a_match_goes_over_the_ends_of_lines_and_keeps_them() {
        let folder = std::env::temp_dir().join(format!("hex-search-lines-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let options = FindOptions { regex: true, match_case: true, ..FindOptions::default() };
        let query = r"if (\w+) \{\n\s*return;\n\}";
        for ending in ["\n", "\r\n"] {
            let file = folder.join("a.rs");
            let text = "  if one {\n    return;\n}\nif two { return; }\nif three {\nreturn;\n}".replace('\n', ending);
            fs::write(&file, &text).expect("written");
            let search = |query: &str| {
                let request = SearchRequest { roots: vec![folder.clone()], query: query.to_owned(), options, ..SearchRequest::default() };
                search_workspace(&request, &HashMap::new(), None).results
            };
            let found = search(query);
            let places: Vec<_> = found.iter().map(|hit| (hit.line, hit.column, hit.length, hit.end())).collect();
            assert_eq!(places, [(0, 2, 8, (2, 1)), (4, 0, 10, (6, 1))], "{ending:?}");
            assert_eq!(found[0].line_text, "if one {");
            assert_eq!(found[0].over_lines.as_ref().map(|over| over.text.as_str()), Some("if one {\n    return;\n}"));

            // Only the one that was asked for, with a new line in what is put in.
            let done = replace_in(&found[..1], query, r"guard($1);\n// $1", options, |_| None, |_, _| {}, |_, _| Ok(()));
            assert_eq!((done[0].count, &done[0].error), (1, &None));
            let rest = "if two { return; }\nif three {\nreturn;\n}";
            let wanted = format!("  guard(one);\n// one\n{rest}").replace('\n', ending);
            assert_eq!(fs::read_to_string(&file).expect("the file"), wanted);

            // A line by itself can become two as well, and a group can go in with a large letter.
            let found = search(r"\{ (\w+)");
            assert_eq!(found[0].over_lines, None);
            replace_in(&found, r"\{ (\w+)", r"{\n\t\u$1", options, |_| None, |_, _| {}, |_, _| Ok(()));
            let wanted = wanted.replace("{ return", &format!("{{{ending}\tReturn"));
            assert_eq!(fs::read_to_string(&file).expect("the file"), wanted);
        }
        fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn only_the_open_files_are_searched_as_they_are_in_their_editors() {
        let folder = std::env::temp_dir().join(format!("hex-search-open-{}", std::process::id()));
        fs::create_dir_all(folder.join("src")).expect("a folder");
        for name in ["src/a.rs", "src/b.rs", "c.md"] {
            fs::write(folder.join(name), "needle\n").expect("written");
        }
        let elsewhere = folder.with_extension("elsewhere.rs");
        let open = |path: PathBuf, text: &str| {
            (normalize_path_key(&path), OpenText { path, text: text.to_owned() })
        };
        let open = HashMap::from([
            open(folder.join("src/b.rs"), "one\ntwo needle\n"),
            open(folder.join("c.md"), "needle\n"),
            open(elsewhere.clone(), "needle\n"),
        ]);
        let roots = [folder.clone()];
        let search = |include: &str, only_open: bool| -> Vec<(PathBuf, usize)> {
            let (roots, include) = (roots.to_vec(), include.to_owned());
            let request = SearchRequest { roots, query: "needle".to_owned(), include, only_open, ..SearchRequest::default() };
            let found = search_workspace(&request, &open, None);
            found.results.into_iter().map(|hit| (hit.path, hit.line)).collect()
        };
        // Told apart by what is in the editor and not by what is on the disk, and in the order of their paths.
        let of = |name: &str| folder.join(name);
        let mut wanted = vec![(of("c.md"), 0), (of("src/b.rs"), 1), (elsewhere, 0)];
        wanted.sort_by_key(|(path, _)| normalize_path_key(path));
        assert_eq!(search("", true), wanted);
        assert_eq!(search("src/**", true), [(of("src/b.rs"), 1)]);
        assert_eq!(search("", false).len(), 3, "all of the folder");
        fs::remove_dir_all(folder).expect("removed");
    }

    /// What isn't looked into is counted, and a large file is searched once somebody wants it.
    #[test]
    fn files_that_are_left_out_are_counted_by_the_reason() {
        let folder = std::env::temp_dir().join(format!("hex-search-large-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let large = "// nothing here\n".repeat(MAX_READ_BYTES as usize / 16 + 1) + "needle\n";
        fs::write(folder.join("large.rs"), large).expect("written");
        fs::write(folder.join("small.rs"), "needle\n").expect("written");
        fs::write(folder.join("binary.txt"), b"needle\0\x01\x02").expect("written");
        // Names that say nothing. Only what has text counts, and an image isn't looked into.
        for name in ["main.zig", "Justfile", ".prettierrc"] {
            fs::write(folder.join(name), "needle\n").expect("written");
        }
        fs::write(folder.join("level.dat"), b"needle\0\x01\x02").expect("written");
        fs::write(folder.join("large.dat"), vec![0; MAX_READ_BYTES as usize + 1]).expect("written");
        fs::write(folder.join("image.png"), "needle\n").expect("written");
        let search = |reads_large: bool| {
            let request = SearchRequest { roots: vec![folder.clone()], query: "needle".to_owned(), reads_large, ..SearchRequest::default() };
            let found = search_workspace(&request, &HashMap::new(), None);
            let files: Vec<String> = found.results.iter().map(|hit| hit.relative.clone()).collect();
            (files, found.left_out)
        };
        let (files, left_out) = search(false);
        assert_eq!(files, [".prettierrc", "Justfile", "main.zig", "small.rs"]);
        assert_eq!(left_out, LeftOut { large: 1, binary: 1, unreadable: 0 });
        assert_eq!(left_out.says(MAX_READ_BYTES, "not searched"), "1 file over 4 MB not searched, 1 file with binary content not searched");
        let (files, left_out) = search(true);
        assert_eq!(files, [".prettierrc", "Justfile", "large.rs", "main.zig", "small.rs"]);
        assert_eq!(left_out, LeftOut { binary: 1, ..LeftOut::default() });
        fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn a_walk_keeps_to_the_ignore_files_and_leaves_out_copies_of_a_repository() {
        let worktree = "gitdir: C:/somewhere/.git/worktrees/one\n";
        let files = [
            (".git/config", ""),
            (".gitignore", "/inner\n/lost\n*.log.txt\n"),
            ("a.rs", ""),
            ("b.log.txt", ""),
            // Ignored, but a repository of its own, which the rules around it do not reach into.
            ("inner/.git/config", ""),
            ("inner/kept.log.txt", ""),
            ("lost/gone.rs", ""),
            ("lost/deep/gone.rs", ""),
            // Linked worktrees and hidden repositories are copies, a submodule is not.
            ("copy/.git", worktree),
            ("copy/gone.rs", ""),
            (".hidden/.git/config", ""),
            (".hidden/gone.rs", ""),
            ("module/.git", "gitdir: ../.git/modules/module\n"),
            ("module/kept.rs", ""),
            // A rule of a folder below takes back one from above, there only.
            ("own/.gitignore", "!c.log.txt\n*.md\n"),
            ("own/c.log.txt", ""),
            ("own/d.md", ""),
            ("own/deep/d.md", ""),
            ("own/deep/e.rs", ""),
            ("node_modules/gone.rs", ""),
            ("z.md", ""),
        ];
        assert_eq!(
            listed("rules", &files, &[""]),
            [
                ".gitignore",
                "a.rs",
                "inner/kept.log.txt",
                "module/kept.rs",
                "own/.gitignore",
                "own/c.log.txt",
                "own/deep/e.rs",
                "z.md",
            ]
        );
    }

    #[test]
    fn a_walk_of_many_folders_finds_every_file_once_and_in_order() {
        let paths: Vec<String> = (0..600)
            .map(|n| format!("one/{:02}/{:02}/file_{n:03}.rs", n % 7, n % 31))
            .collect();
        let files: Vec<(&str, &str)> = paths.iter().map(|p| (p.as_str(), "")).collect();
        let mut wanted = paths.clone();
        wanted.sort();
        assert_eq!(listed("many", &files, &["one"]), wanted);
        // Folders open inside each other share their files.
        assert_eq!(listed("shared", &files, &["one", "one/03", "one"]), wanted);
    }

    #[test]
    fn parallel_search_matches_literal_and_whole_word_and_skips_binary() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("hex_search_bmh_test_{nanos}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        for i in 0..24 {
            let p = root.join(format!("file_{i:02}.rs"));
            let body = if i % 4 == 0 {
                format!("fn demo_{i}() {{\n    let needle = {i};\n    let needlework = 1;\n}}\n")
            } else {
                format!("fn other_{i}() {{\n    let value = {i};\n}}\n")
            };
            fs::write(p, body).unwrap();
        }
        fs::write(root.join("blob.txt"), b"header\0needle\0tail").unwrap();

        let excludes = Excludes::usual();
        let empty_bufs = HashMap::new();
        let request = SearchRequest {
            roots: vec![root.clone()],
            query: "NEEDLE".to_owned(),
            options: FindOptions { whole_word: true, ..FindOptions::default() },
            excludes,
            ..SearchRequest::default()
        };
        let out = search_workspace(&request, &empty_bufs, None);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(out.files_matched, 6);
        assert_eq!(out.results.len(), 6);
        assert!(out.results.iter().all(|r| r.line == 1 && r.column == 8));
        // Deterministic ascending file order.
        let names: Vec<String> = out.results.iter().map(|r| r.relative.clone()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }
}
