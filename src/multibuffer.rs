//! The editable search multibuffer (C# `DawnScene.Multibuffer.cs`, `UIMultibuffer`): the matches
//! of a search across many files as excerpts, each a few lines of context around the matched
//! lines, grouped under a header per file and shown as one document that is edited in place.
//!
//! This module is the model and has no widgets and no editor in it. The host shows
//! [`Multibuffer::render`] in an ordinary editor tab and hands every change of that tab's text to
//! [`Multibuffer::apply_edited_text`], which maps the lines of each excerpt back onto the file it
//! came from. [`Multibuffer::save_all`] then writes the files that changed, and writes none whose
//! contents on the disk are no longer what the excerpts were made from (somebody else changed
//! it): those are reported as [`SaveOutcome::ExternallyModified`] and left alone until the user
//! chooses [`Multibuffer::save_file`] with `overwrite` or [`Multibuffer::reload_file`].
//!
//! `src/app/multibuffer.rs` joins this to `HexApp`: open buffers are asked for their text first
//! (their edits are not on the disk), and a file open in the editor is saved by the editor.
//!
//! Nothing here reads the disk except [`Multibuffer::from_disk`], [`Multibuffer::save_all`],
//! [`Multibuffer::save_file`] and [`Multibuffer::reload_file`], and those go through the [`Files`]
//! trait so tests use memory.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use horizon_text::LineEnding;
use horizon_ui::editor::LineHead;

use crate::words::counted;

/// Lines of context before and after a matched line (C# `MULTIBUFFER_CONTEXT`).
pub const CONTEXT: usize = 3;
/// What every header line of the rendered document starts with. It is the one thing in the
/// rendered text that does not belong to a file, so the text is split on it again.
pub const HEADER_MARK: &str = "\u{258C} ";

/// How files are read and written, so the model is tested without a disk.
pub trait Files {
    /// The text of `path`, `None` when it cannot be read as text.
    fn read(&mut self, path: &Path) -> Option<String>;
    /// Writes `text` over `path`.
    ///
    /// # Errors
    /// The words of what went wrong.
    fn write(&mut self, path: &Path, text: &str) -> Result<(), String>;
}

/// The real disk.
#[derive(Debug, Default, Clone, Copy)]
pub struct Disk;

impl Files for Disk {
    fn read(&mut self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn write(&mut self, path: &Path, text: &str) -> Result<(), String> {
        crate::editor::write_atomic(path, text.as_bytes()).map_err(|error| error.to_string())
    }
}

/// One file with excerpts in the multibuffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub path: PathBuf,
    /// What the headers say (the path relative to the workspace).
    pub display: String,
    /// What the file was when the excerpts were made: the disk's own text, or the open buffer's
    /// when the file was open (`from_open_buffer`). Saving compares the disk with it.
    base_text: String,
    /// Whether `base_text` is the editor's buffer and not the disk's (the editor saves it).
    from_open_buffer: bool,
    ending: LineEnding,
    trailing_newline: bool,
    lines: Vec<String>,
    dirty: bool,
}

impl SourceFile {
    fn new(path: PathBuf, display: String, text: String, from_open_buffer: bool) -> Self {
        let ending = if text.contains("\r\n") { LineEnding::CrLf } else { LineEnding::Lf };
        let trailing_newline = text.ends_with('\n');
        let mut lines: Vec<String> = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
            .collect();
        if trailing_newline {
            lines.pop();
        }
        Self {
            path,
            display,
            base_text: text,
            from_open_buffer,
            ending,
            trailing_newline,
            lines,
            dirty: false,
        }
    }

    /// The text of the file with the excerpts' edits in it, in its own line endings, also where it has both kinds.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        if self.trailing_newline && !self.lines.is_empty() {
            text.push('\n');
        }
        crate::editor::with_line_endings(&text, Some(&self.base_text), self.ending, self.ending)
    }

    /// Whether an excerpt of it was edited and not saved.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Whether the text it was made from is an open buffer's (the editor owns saving it).
    #[must_use]
    pub const fn is_open_buffer(&self) -> bool {
        self.from_open_buffer
    }
}

/// A run of lines of one file: the matches and their context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// Index into [`Multibuffer::files`].
    pub file: usize,
    /// First line (0-based) of the excerpt in its file.
    pub start: usize,
    /// Last line (0-based, inclusive).
    pub end: usize,
    /// The matched lines, as offsets from `start`.
    matched: BTreeSet<usize>,
    /// The line over it in the document. It stays as it was written when lines before it come or go in the file.
    said: String,
}

impl Excerpt {
    /// The matched lines of the file (0-based).
    pub fn match_lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.matched.iter().map(|offset| self.start + offset)
    }

    /// How many lines the excerpt has.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end + 1 - self.start
    }

    /// An excerpt has at least one line.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        false
    }
}

/// Where a line of the rendered document comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub path: PathBuf,
    /// 0-based line in the file; for a header, the first line of its excerpt.
    pub line: usize,
    /// The line is the excerpt's header, not a line of the file.
    pub header: bool,
    /// The line is a matched one.
    pub matched: bool,
}

/// What [`Multibuffer::render`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    /// The document line (0-based) of each excerpt's header, by excerpt.
    pub headers: Vec<usize>,
}

/// Why an edited text could not be taken back into the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultibufferError {
    /// A header line was changed or deleted, or one was added: the excerpts can no longer be told apart.
    HeadersChanged,
    /// The text does not start with a header.
    TextBeforeFirstHeader,
}

impl fmt::Display for MultibufferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HeadersChanged => {
                write!(f, "A line with the name of a file was changed. Undo that, so that what you write gets to its file.")
            }
            Self::TextBeforeFirstHeader => {
                write!(f, "Something was written above the first file. It belongs to none of them.")
            }
        }
    }
}

impl std::error::Error for MultibufferError {}

/// What taking an edited text back did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ApplyReport {
    /// Files whose lines are different now.
    pub files_changed: usize,
    /// Excerpts whose lines are different now.
    pub excerpts_changed: usize,
}

/// What saving did to one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Written.
    Saved,
    /// Nothing changed in it.
    Unchanged,
    /// The editor has the file open: its buffer is where the change goes, not the disk.
    OpenInEditor,
    /// The disk has other contents than the excerpts were made from. Nothing was written.
    ExternallyModified,
    /// The write failed, with the words of why.
    Failed(String),
}

/// One file's [`SaveOutcome`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveReport {
    pub path: PathBuf,
    pub outcome: SaveOutcome,
}

/// The multibuffer: files and the excerpts of them, in the order the search listed them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Multibuffer {
    title: String,
    files: Vec<SourceFile>,
    excerpts: Vec<Excerpt>,
    matches: usize,
}

impl Multibuffer {
    /// Builds the excerpts for `matches` (file and 0-based line), grouped by file in the order the
    /// files first appear. `text_of` gives a file's text and whether it is an open buffer's;
    /// `display` names a file in its header. Files `text_of` has nothing for are left out.
    pub fn from_matches(
        title: impl Into<String>,
        matches: &[(PathBuf, usize)],
        mut display: impl FnMut(&Path) -> String,
        mut text_of: impl FnMut(&Path) -> Option<(String, bool)>,
    ) -> Self {
        let mut order: Vec<&Path> = Vec::new();
        let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
        for (path, line) in matches {
            let lines = by_file.entry(path.as_path()).or_default();
            if lines.is_empty() {
                order.push(path.as_path());
            }
            lines.push(*line);
        }

        let mut buffer = Self {
            title: title.into(),
            files: Vec::new(),
            excerpts: Vec::new(),
            matches: matches.len(),
        };
        for path in order {
            let Some((text, open)) = text_of(path) else {
                continue;
            };
            let file = SourceFile::new(path.to_path_buf(), display(path), text, open);
            if file.lines.is_empty() {
                continue;
            }
            let mut lines = by_file.remove(path).unwrap_or_default();
            lines.sort_unstable();
            lines.dedup();
            let index = buffer.files.len();
            buffer
                .excerpts
                .extend(clusters(index, &file.display, file.lines.len(), &lines));
            buffer.files.push(file);
        }
        buffer
    }

    /// [`Self::from_matches`] over the disk, for matches in files that are not open. `open` is
    /// asked first for the text of a buffer the editor has (its edits are not on the disk).
    pub fn from_disk(
        title: impl Into<String>,
        matches: &[(PathBuf, usize)],
        display: impl FnMut(&Path) -> String,
        mut open: impl FnMut(&Path) -> Option<String>,
    ) -> Self {
        Self::from_matches(title, matches, display, |path| {
            open(path)
                .map(|text| (text, true))
                .or_else(|| Disk.read(path).map(|text| (text, false)))
        })
    }

    /// What the line of status says when it opens: `4 hits in 2 files. Save writes what you change to all of them.`
    #[must_use]
    pub fn heading(&self) -> String {
        let hits = counted(self.matches, "hit");
        match self.files.len() {
            1 => format!("{hits} in 1 file. Save writes what you change to it."),
            files => format!("{hits} in {files} files. Save writes what you change to all of them."),
        }
    }

    /// What the editor shows in place of the header lines.
    #[must_use]
    pub fn heads(&self) -> Vec<LineHead> {
        let head = |excerpt: &Excerpt| {
            let display = &self.files[excerpt.file].display;
            let (folder, name) = display.rsplit_once('/').unwrap_or(("", display));
            let (from, to) = (excerpt.start + 1, excerpt.end + 1);
            LineHead {
                line: excerpt.said.clone(),
                name: name.to_owned(),
                folder: folder.to_owned(),
                note: if from == to { format!("line {from}") } else { format!("lines {from} to {to}") },
                first: u32::try_from(from).unwrap_or(u32::MAX),
            }
        };
        self.excerpts.iter().map(head).collect()
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    #[must_use]
    pub fn excerpts(&self) -> &[Excerpt] {
        &self.excerpts
    }

    /// Whether no readable file was found for the matches.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.excerpts.is_empty()
    }

    /// Files that were edited and not saved.
    pub fn dirty_files(&self) -> impl Iterator<Item = &SourceFile> {
        self.files.iter().filter(|file| file.dirty)
    }

    /// The document: for each excerpt a header line and its lines, and a blank line between two of them.
    #[must_use]
    pub fn render(&self) -> Rendered {
        let mut text = String::new();
        let mut headers = Vec::with_capacity(self.excerpts.len());
        let mut line = 0;
        for excerpt in &self.excerpts {
            if !text.is_empty() {
                text.push('\n');
                line += 1;
            }
            headers.push(line);
            for said in std::iter::once(&excerpt.said).chain(&self.files[excerpt.file].lines[excerpt.start..=excerpt.end]) {
                text.push_str(said);
                text.push('\n');
                line += 1;
            }
        }
        Rendered { text, headers }
    }

    /// Where a line of [`Self::render`]'s document comes from (to open the source at it).
    #[must_use]
    pub fn locate(&self, document_line: usize) -> Option<SourceLocation> {
        let mut line = 0;
        for excerpt in &self.excerpts {
            let file = &self.files[excerpt.file];
            let span = excerpt.len();
            if document_line < line {
                return None;
            }
            if document_line == line {
                return Some(SourceLocation {
                    path: file.path.clone(),
                    line: excerpt.start,
                    header: true,
                    matched: false,
                });
            }
            if document_line <= line + span {
                let offset = document_line - line - 1;
                return Some(SourceLocation {
                    path: file.path.clone(),
                    line: excerpt.start + offset,
                    header: false,
                    matched: excerpt.matched.contains(&offset),
                });
            }
            line += span + 2;
        }
        None
    }

    /// Takes the text of the document, as the user edited it, back into the files: each
    /// excerpt's lines replace its lines in its file, and later excerpts of the file move by what
    /// that added or removed. Files whose lines changed are marked as edited.
    ///
    /// # Errors
    /// [`MultibufferError`] when the headers are not the ones [`Self::render`] wrote. Nothing is
    /// changed then.
    pub fn apply_edited_text(&mut self, text: &str) -> Result<ApplyReport, MultibufferError> {
        let bodies = split_sections(text, self.excerpts.iter().map(|excerpt| excerpt.said.as_str()))?;

        let mut report = ApplyReport::default();
        let mut changed_files = BTreeSet::new();
        // Per file: the lines made so far and how many of the old ones were taken into them.
        let mut rebuilt: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let mut taken: BTreeMap<usize, usize> = BTreeMap::new();

        for (excerpt, mut body) in self.excerpts.iter_mut().zip(bodies) {
            // An excerpt with every line deleted keeps one empty line, so it can be typed in again.
            if body.is_empty() {
                body.push(String::new());
            }
            let file = &self.files[excerpt.file];
            let old = &file.lines[excerpt.start..=excerpt.end];
            if old != body.as_slice() {
                report.excerpts_changed += 1;
                changed_files.insert(excerpt.file);
            }

            let into = rebuilt.entry(excerpt.file).or_default();
            let done = taken.entry(excerpt.file).or_insert(0);
            into.extend(file.lines[*done..excerpt.start].iter().cloned());
            let new_start = into.len();
            into.extend(body.iter().cloned());
            *done = excerpt.end + 1;

            excerpt.start = new_start;
            excerpt.end = new_start + body.len() - 1;
            excerpt.matched.retain(|offset| *offset < body.len());
        }
        for (index, mut lines) in rebuilt {
            let done = taken.get(&index).copied().unwrap_or(0);
            lines.extend(self.files[index].lines[done..].iter().cloned());
            if changed_files.contains(&index) {
                self.files[index].dirty = true;
                report.files_changed += 1;
            }
            self.files[index].lines = lines;
        }
        Ok(report)
    }

    /// Writes every file that was edited, with the guards of [`Self::save_file`].
    pub fn save_all(&mut self, files: &mut impl Files) -> Vec<SaveReport> {
        let mut reports = Vec::new();
        for index in 0..self.files.len() {
            if self.files[index].dirty {
                reports.push(self.save_file(index, false, files));
            }
        }
        reports
    }

    /// Writes one file. A file the excerpts were made from the editor's buffer of is not written
    /// (`OpenInEditor`: the host puts the text in the buffer). A file whose disk text is not what
    /// the excerpts were made from is not written either (`ExternallyModified`), unless
    /// `overwrite` says the user chose to.
    pub fn save_file(
        &mut self,
        index: usize,
        overwrite: bool,
        files: &mut impl Files,
    ) -> SaveReport {
        let file = &mut self.files[index];
        let path = file.path.clone();
        let outcome = if !file.dirty {
            SaveOutcome::Unchanged
        } else if file.from_open_buffer {
            SaveOutcome::OpenInEditor
        } else {
            let on_disk = files.read(&path);
            let same = on_disk.as_deref() == Some(file.base_text.as_str());
            if !same && !overwrite {
                SaveOutcome::ExternallyModified
            } else {
                let text = file.text();
                match files.write(&path, &text) {
                    Ok(()) => {
                        file.base_text = text;
                        file.dirty = false;
                        SaveOutcome::Saved
                    }
                    Err(words) => SaveOutcome::Failed(words),
                }
            }
        };
        SaveReport { path, outcome }
    }

    /// Takes the disk's text of a file that was changed from outside (what an
    /// `ExternallyModified` is answered with when the user keeps theirs off): the excerpts of the
    /// file are made again from it around the lines they had, and its edits are gone. Returns
    /// whether the file could be read.
    pub fn reload_file(&mut self, index: usize, files: &mut impl Files) -> bool {
        let Some(text) = files.read(&self.files[index].path) else {
            return false;
        };
        let file = &mut self.files[index];
        let reloaded = SourceFile::new(file.path.clone(), file.display.clone(), text, false);
        *file = reloaded;
        let count = file.lines.len();
        for excerpt in self.excerpts.iter_mut().filter(|e| e.file == index) {
            excerpt.end = excerpt.end.min(count.saturating_sub(1));
            excerpt.start = excerpt.start.min(excerpt.end);
        }
        true
    }

    /// The text of file `index` with the edits in it, for the host to put into an open buffer.
    #[must_use]
    pub fn file_text(&self, index: usize) -> Option<String> {
        self.files.get(index).map(SourceFile::text)
    }

    /// The text that the excerpts of file `index` were made from.
    #[must_use]
    pub fn base_text(&self, index: usize) -> Option<&str> {
        self.files.get(index).map(|file| file.base_text.as_str())
    }

    /// Whether an excerpt was edited and not saved.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.files.iter().any(SourceFile::is_dirty)
    }

    /// Marks file `index` as taken over by the host (the editor has it in its buffer), and takes `text`
    /// as what the file is now.
    pub fn mark_saved_by_editor(&mut self, index: usize, text: String) {
        if let Some(file) = self.files.get_mut(index) {
            file.base_text = text;
            file.dirty = false;
        }
    }
}

/// Groups the sorted matched `lines` of a file of `line_count` lines into excerpts of
/// [`CONTEXT`] lines around each, merging those that touch. `display` is the name of the file.
fn clusters(file: usize, display: &str, line_count: usize, lines: &[usize]) -> Vec<Excerpt> {
    let last = line_count.saturating_sub(1);
    let mut excerpts: Vec<Excerpt> = Vec::new();
    for &line in lines {
        let line = line.min(last);
        let start = line.saturating_sub(CONTEXT);
        let end = (line + CONTEXT).min(last);
        match excerpts.last_mut() {
            Some(prev) if start <= prev.end + 1 => {
                prev.end = prev.end.max(end);
                prev.matched.insert(line - prev.start);
            }
            _ => excerpts.push(Excerpt {
                file,
                start,
                end,
                matched: BTreeSet::from([line - start]),
                said: String::new(),
            }),
        }
    }
    for excerpt in &mut excerpts {
        excerpt.said = format!("{HEADER_MARK}{display}  \u{00B7}  lines {}-{}", excerpt.start + 1, excerpt.end + 1);
    }
    excerpts
}

/// Splits a rendered document into the bodies of its sections, which are those with the given `headers`.
fn split_sections<'a>(text: &str, mut headers: impl Iterator<Item = &'a str>) -> Result<Vec<Vec<String>>, MultibufferError> {
    let mut sections: Vec<Vec<String>> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with(HEADER_MARK) {
            // With the end of a deleted line behind it, that one would be gone from its file without a word.
            if headers.next() != Some(line) {
                return Err(MultibufferError::HeadersChanged);
            }
            sections.push(Vec::new());
        } else if let Some(current) = sections.last_mut() {
            current.push(line.to_owned());
        } else if !line.trim().is_empty() {
            return Err(MultibufferError::TextBeforeFirstHeader);
        }
    }
    if headers.next().is_some() {
        return Err(MultibufferError::HeadersChanged);
    }
    // One blank line separates the sections, and the text ends with a line break: both are the
    // document's own and not the file's.
    for body in &mut sections {
        if body.last().is_some_and(String::is_empty) {
            body.pop();
        }
    }
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Memory {
        files: HashMap<PathBuf, String>,
        written: Vec<PathBuf>,
    }

    impl Files for Memory {
        fn read(&mut self, path: &Path) -> Option<String> {
            self.files.get(path).cloned()
        }

        fn write(&mut self, path: &Path, text: &str) -> Result<(), String> {
            self.files.insert(path.to_path_buf(), text.to_owned());
            self.written.push(path.to_path_buf());
            Ok(())
        }
    }

    fn numbered(count: usize) -> String {
        (0..count).map(|n| format!("line {n}\n")).collect()
    }

    fn make(memory: &mut Memory, matches: &[(&str, usize)]) -> Multibuffer {
        let matches: Vec<(PathBuf, usize)> = matches
            .iter()
            .map(|(p, l)| (PathBuf::from(p), *l))
            .collect();
        Multibuffer::from_matches(
            "needle",
            &matches,
            |path| path.display().to_string(),
            |path| memory.read(path).map(|text| (text, false)),
        )
    }

    fn memory() -> Memory {
        let mut memory = Memory::default();
        memory.files.insert("a.rs".into(), numbered(30));
        memory.files.insert("b.rs".into(), numbered(5));
        memory
    }

    #[test]
    fn nearby_matches_share_an_excerpt_and_far_ones_get_their_own() {
        let mut memory = memory();
        let buffer = make(
            &mut memory,
            &[("a.rs", 10), ("a.rs", 12), ("a.rs", 25), ("b.rs", 2)],
        );
        let spans: Vec<(usize, usize)> =
            buffer.excerpts().iter().map(|e| (e.start, e.end)).collect();
        assert_eq!(spans, [(7, 15), (22, 28), (0, 4)]);
        assert_eq!(
            buffer.excerpts()[0].match_lines().collect::<Vec<_>>(),
            [10, 12]
        );
        assert_eq!(
            buffer.heading(),
            "4 hits in 2 files. Save writes what you change to all of them."
        );
    }

    #[test]
    fn unreadable_files_are_left_out() {
        let mut memory = memory();
        let buffer = make(&mut memory, &[("gone.rs", 1), ("b.rs", 1)]);
        assert_eq!(buffer.files().len(), 1);
        assert!(!buffer.is_empty());
    }

    #[test]
    fn render_and_locate_agree() {
        let mut memory = memory();
        let buffer = make(&mut memory, &[("b.rs", 2), ("a.rs", 20)]);
        let rendered = buffer.render();
        assert!(rendered.text.starts_with(HEADER_MARK));
        assert_eq!(rendered.headers, [0, 7]);
        let header = buffer.locate(0).expect("header");
        assert!(header.header && header.line == 0 && header.path == Path::new("b.rs"));
        let hit = buffer.locate(3).expect("match");
        assert_eq!((hit.line, hit.matched), (2, true));
        let a = buffer.locate(8).expect("first line of a");
        assert_eq!((a.path.as_path(), a.line), (Path::new("a.rs"), 17));
        assert!(buffer.locate(1000).is_none());
    }

    #[test]
    fn an_unedited_document_changes_nothing() {
        let mut memory = memory();
        let mut buffer = make(&mut memory, &[("a.rs", 10), ("b.rs", 2)]);
        let text = buffer.render().text;
        let report = buffer.apply_edited_text(&text).expect("applies");
        assert_eq!(report, ApplyReport::default());
        assert_eq!(buffer.dirty_files().count(), 0);
    }

    #[test]
    fn edits_go_back_to_their_files_and_shift_later_excerpts() {
        let mut memory = memory();
        let mut buffer = make(&mut memory, &[("a.rs", 3), ("a.rs", 20)]);
        let text = buffer
            .render()
            .text
            .replace("line 3\n", "line 3 changed\nan added line\n");
        let report = buffer.apply_edited_text(&text).expect("applies");
        assert_eq!(
            report,
            ApplyReport {
                files_changed: 1,
                excerpts_changed: 1
            }
        );
        let second = &buffer.excerpts()[1];
        assert_eq!((second.start, second.end), (18, 24));
        let saved = buffer.file_text(0).expect("a");
        assert!(saved.contains("line 3 changed\nan added line\nline 4\n"));
        assert!(saved.contains("line 20\n"));
        assert_eq!(saved.lines().count(), 31);
        // The document renders to the same text again, so another round trip is a no-op.
        let again = buffer.render().text;
        assert_eq!(
            buffer.apply_edited_text(&again).expect("applies"),
            ApplyReport::default()
        );
    }

    /// The empty line at the end of the last file was taken for the end of the document, and saving deleted it.
    #[test]
    fn an_empty_line_at_the_end_of_an_excerpt_stays_in_its_file() {
        let mut memory = memory();
        memory.files.insert("c.rs".into(), "one\n\n".to_owned());
        let mut buffer = make(&mut memory, &[("c.rs", 0), ("b.rs", 1), ("c.rs", 0)]);
        for _ in 0..2 {
            let text = buffer.render().text;
            assert_eq!(buffer.apply_edited_text(&text), Ok(ApplyReport::default()));
            buffer = make(&mut memory, &[("b.rs", 1), ("c.rs", 0)]);
        }
    }

    #[test]
    fn the_head_of_an_excerpt_goes_along_with_its_file() {
        let mut memory = memory();
        memory.files.insert("src/deep/a.rs".into(), numbered(30));
        let mut buffer = make(&mut memory, &[("src/deep/a.rs", 3), ("src/deep/a.rs", 20), ("b.rs", 4)]);
        let said = |buffer: &Multibuffer| buffer.heads().into_iter().map(|head| (head.name, head.folder, head.note, head.first)).collect::<Vec<_>>();
        let head = |name: &str, folder: &str, note: &str, first| (name.to_owned(), folder.to_owned(), note.to_owned(), first);
        let heads = [
            head("a.rs", "src/deep", "lines 1 to 7", 1),
            head("a.rs", "src/deep", "lines 18 to 24", 18),
            head("b.rs", "", "lines 2 to 5", 2),
        ];
        assert_eq!(said(&buffer), heads);
        let text = buffer.render().text.replacen("line 3\n", "line 3\nan added line\n", 1);
        buffer.apply_edited_text(&text).expect("applies");
        assert_eq!(said(&buffer)[1], head("a.rs", "src/deep", "lines 19 to 25", 19));
        let lines: Vec<_> = buffer.heads().into_iter().map(|head| head.line).collect();
        assert!(lines.iter().all(|line| text.lines().any(|said| said == line)), "their lines in the document stay as they are");
    }

    /// The first line of an excerpt went up into the header, and saving deleted it from its file.
    #[test]
    fn a_line_joined_with_a_header_is_refused() {
        let mut memory = memory();
        let mut buffer = make(&mut memory, &[("a.rs", 0), ("b.rs", 1)]);
        let before = buffer.clone();
        let text = buffer.render().text.replacen("\nline 0", "line 0", 1);
        assert_eq!(buffer.apply_edited_text(&text), Err(MultibufferError::HeadersChanged));
        assert_eq!(buffer, before);
    }

    #[test]
    fn deleting_a_header_is_refused_and_changes_nothing() {
        let mut memory = memory();
        let mut buffer = make(&mut memory, &[("a.rs", 3), ("b.rs", 1)]);
        let before = buffer.clone();
        let text: String = buffer
            .render()
            .text
            .lines()
            .filter(|line| !line.contains("b.rs"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(
            buffer.apply_edited_text(&text),
            Err(MultibufferError::HeadersChanged)
        );
        assert_eq!(buffer, before);
        assert_eq!(
            buffer.apply_edited_text("typed\n"),
            Err(MultibufferError::TextBeforeFirstHeader)
        );
    }

    #[test]
    fn save_writes_only_edited_files_and_keeps_line_endings() {
        let mut memory = memory();
        memory
            .files
            .insert("crlf.txt".into(), "one\r\ntwo\r\nthree\r\n".to_owned());
        let mut buffer = make(&mut memory, &[("crlf.txt", 1), ("b.rs", 1)]);
        let text = buffer.render().text.replace("\ntwo\n", "\nTWO\n");
        buffer.apply_edited_text(&text).expect("applies");
        let reports = buffer.save_all(&mut memory);
        assert_eq!(
            reports,
            [SaveReport {
                path: "crlf.txt".into(),
                outcome: SaveOutcome::Saved
            }]
        );
        assert_eq!(
            memory.files[Path::new("crlf.txt")],
            "one\r\nTWO\r\nthree\r\n"
        );
        assert_eq!(memory.written.len(), 1);
        assert_eq!(buffer.dirty_files().count(), 0);
    }

    #[test]
    fn a_file_changed_on_the_disk_is_not_written_until_the_user_says_so() {
        let mut memory = memory();
        let mut buffer = make(&mut memory, &[("b.rs", 2)]);
        let text = buffer.render().text.replace("line 2\n", "mine\n");
        buffer.apply_edited_text(&text).expect("applies");
        memory
            .files
            .insert("b.rs".into(), "someone else was here\n".to_owned());
        let reports = buffer.save_all(&mut memory);
        assert_eq!(reports[0].outcome, SaveOutcome::ExternallyModified);
        assert!(memory.written.is_empty());
        assert!(buffer.files()[0].is_dirty());

        let overwrite = buffer.save_file(0, true, &mut memory);
        assert_eq!(overwrite.outcome, SaveOutcome::Saved);
        assert!(memory.files[Path::new("b.rs")].contains("mine"));
    }

    #[test]
    fn reloading_drops_the_edits_and_takes_the_disk() {
        let mut memory = memory();
        let mut buffer = make(&mut memory, &[("b.rs", 2)]);
        let text = buffer.render().text.replace("line 2\n", "mine\n");
        buffer.apply_edited_text(&text).expect("applies");
        memory
            .files
            .insert("b.rs".into(), "new\ncontents\n".to_owned());
        assert!(buffer.reload_file(0, &mut memory));
        assert!(!buffer.files()[0].is_dirty());
        assert_eq!(buffer.file_text(0).as_deref(), Some("new\ncontents\n"));
        assert_eq!(buffer.excerpts()[0].end, 1);
    }

    #[test]
    fn a_file_from_an_open_buffer_is_left_to_the_editor() {
        let mut memory = memory();
        let matches = vec![(PathBuf::from("b.rs"), 1)];
        let mut buffer = Multibuffer::from_matches(
            "x",
            &matches,
            |p| p.display().to_string(),
            |_| Some((numbered(5), true)),
        );
        let text = buffer.render().text.replace("line 1\n", "edited\n");
        buffer.apply_edited_text(&text).expect("applies");
        let reports = buffer.save_all(&mut memory);
        assert_eq!(reports[0].outcome, SaveOutcome::OpenInEditor);
        assert!(buffer.file_text(0).expect("text").contains("edited"));
        assert!(memory.written.is_empty());
    }
}
