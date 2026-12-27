//! The rows of the list of hits: each file, and below it what was found in it while it is open.

use super::{Becomes, FileGroup, SearchResult};
use crate::words::counted;
use horizon_syntax::{Highlighter, LineState, SyntaxSpan};
use horizon_ui::look::{Icon, files};
use horizon_ui::lists::{LineNumber, LineSign, LineSource, LineTool, ListLine};
use horizon_ui::theme::Tone;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// So many lines keep their colors, while the search goes on and lists them anew with each file.
const MOST_COLORED: usize = 512;

/// Lines with their colors, by the ending of their file and their text.
pub(super) type Colored = Rc<RefCell<HashMap<(String, String), Rc<[SyntaxSpan]>>>>;

/// What a row of the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    /// The file with this place among the files.
    File(usize),
    /// The hit with this place among all hits, in the file with that one.
    Hit { file: usize, hit: usize },
}

pub(super) struct Hits {
    results: Rc<Vec<SearchResult>>,
    files: Rc<Vec<FileGroup>>,
    becomes: Option<Becomes>,
    /// The row of each file, and at the end how many rows there are.
    tops: Vec<usize>,
    colored: Colored,
}

impl Hits {
    pub(super) fn new(results: &Rc<Vec<SearchResult>>, files: &Rc<Vec<FileGroup>>, becomes: Option<Becomes>, colored: &Colored) -> Self {
        let mut tops = Vec::with_capacity(files.len() + 1);
        let mut rows = 0;
        for file in files.iter() {
            tops.push(rows);
            rows += 1 + file.shown();
        }
        tops.push(rows);
        Self { results: Rc::clone(results), files: Rc::clone(files), becomes, tops, colored: Rc::clone(colored) }
    }

    /// Whether it shows just that.
    pub(super) fn is_of(&self, results: &Rc<Vec<SearchResult>>, files: &Rc<Vec<FileGroup>>, becomes: &Option<Becomes>) -> bool {
        Rc::ptr_eq(&self.results, results) && Rc::ptr_eq(&self.files, files) && self.becomes == *becomes
    }

    pub(super) fn row(&self, at: usize) -> Option<Row> {
        if at >= self.count() {
            return None;
        }
        let file = self.tops.partition_point(|&top| top <= at) - 1;
        let below = at - self.tops[file];
        Some(match below.checked_sub(1) {
            None => Row::File(file),
            Some(below) => Row::Hit { file, hit: self.files[file].matches.start + below },
        })
    }

    pub(super) fn file(&self, at: usize) -> Option<&FileGroup> {
        self.files.get(at)
    }

    /// The row of a file.
    pub(super) fn row_of_file(&self, path: &Path) -> Option<usize> {
        let file = self.files.iter().position(|file| file.path == path)?;
        Some(self.tops[file])
    }

    /// The row of a hit, the one of its file while that is folded up.
    pub(super) fn row_of_hit(&self, hit: usize) -> Option<usize> {
        let file = self.files.partition_point(|file| file.matches.end <= hit);
        let group = self.files.get(file)?;
        let below = if group.collapsed { 0 } else { 1 + hit - group.matches.start };
        Some(self.tops[file] + below)
    }

    /// The colors of a line, read as if it were the first of its file.
    fn colors_of(&self, hit: &SearchResult) -> Rc<[SyntaxSpan]> {
        let ending = hit.path.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
        let key = (ending.to_owned(), hit.line_text.clone());
        let mut colored = self.colored.borrow_mut();
        if let Some(spans) = colored.get(&key) {
            return Rc::clone(spans);
        }
        if colored.len() >= MOST_COLORED {
            colored.clear();
        }
        let reader = Highlighter::for_extension(ending);
        let spans: Rc<[SyntaxSpan]> = reader.map_or_else(Vec::new, |reader| reader.highlight_line(&key.1, &LineState::default()).spans).into();
        colored.insert(key, Rc::clone(&spans));
        spans
    }

    fn line_of_file(file: &FileGroup) -> ListLine {
        let (name, folder) = name_and_folder(&file.relative);
        ListLine {
            sign: Some(LineSign::File(files::kind_of(Path::new(name)).0)),
            name: name.to_owned(),
            is_bold: true,
            note: folder.to_owned(),
            says: vec![(file.matches.len().to_string(), Tone::Neutral)],
            opens: Some(!file.collapsed),
            is_head: true,
            tools: vec![LineTool::new(Icon::CLOSE, "Leave this file out of the list")],
            ..ListLine::default()
        }
    }

    fn line_of_hit(&self, file: &FileGroup, hit: &SearchResult) -> ListLine {
        let most = self.results.get(file.matches.end - 1).map_or(1, |last| last.line + 1);
        // A hit that ends with a line has nothing in the next one.
        let more = hit.over_lines.as_ref().map_or(0, |over| over.end.0 - hit.line - usize::from(over.end.1 == 0));
        ListLine {
            number: Some(LineNumber { now: hit.line + 1, most }),
            name: hit.line_text.clone(),
            is_code: true,
            spans: self.colors_of(hit).to_vec(),
            marked: hit.match_start..(hit.match_start + hit.length).min(hit.line_text.len()),
            becomes: self.becomes.as_ref().and_then(|becomes| becomes.of(hit)),
            note: if more > 0 { format!("+{}", counted(more, "line")) } else { String::new() },
            depth: 0,
            tools: vec![LineTool::new(Icon::CLOSE, "Leave this hit out of the list")],
            ..ListLine::default()
        }
    }
}

impl LineSource for Hits {
    fn count(&self) -> usize {
        self.tops.last().copied().unwrap_or_default()
    }

    fn line(&self, at: usize) -> ListLine {
        match self.row(at) {
            Some(Row::File(file)) => Self::line_of_file(&self.files[file]),
            Some(Row::Hit { file, hit }) => self.line_of_hit(&self.files[file], &self.results[hit]),
            None => ListLine::default(),
        }
    }

    fn parent(&self, at: usize) -> Option<usize> {
        match self.row(at)? {
            Row::File(_) => None,
            Row::Hit { file, .. } => Some(self.tops[file]),
        }
    }
}

/// The name of a file and the folder it is in, `""` for one in the project's own folder.
fn name_and_folder(relative: &str) -> (&str, &str) {
    relative.rsplit_once(['/', '\\']).map_or((relative, ""), |(folder, name)| (name, folder))
}

#[cfg(test)]
mod tests {
    use super::super::SearchState;
    use super::super::panel::tests::hit;
    use super::*;

    #[test]
    fn a_file_is_shown_by_its_name_with_its_folder_behind_it() {
        assert_eq!(name_and_folder("src/app/main.rs"), ("main.rs", "src/app"));
        assert_eq!(name_and_folder("src\\main.rs"), ("main.rs", "src"));
        assert_eq!(name_and_folder("Cargo.toml"), ("Cargo.toml", ""));
    }

    #[test]
    fn a_row_of_the_list_is_found_with_files_folded_up() {
        let mut state = SearchState::new();
        state.show(vec![hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 1), hit("b.rs", 4), hit("c.rs", 5)]);
        state.toggle_group_collapsed(Path::new("b.rs"));
        let hits = Hits::new(&state.results, &state.groups, None, &Colored::default());
        let of = |file, hit| Row::Hit { file, hit };
        let rows = [Row::File(0), of(0, 0), of(0, 1), Row::File(1), Row::File(2), of(2, 4)];
        assert_eq!(hits.count(), rows.len());
        assert_eq!((0..=rows.len()).map_while(|at| hits.row(at)).collect::<Vec<_>>(), rows);
        let places: Vec<_> = (0..6).map(|at| hits.row_of_hit(at)).collect();
        assert_eq!(places, [Some(1), Some(2), Some(3), Some(3), Some(5), None]);
        assert_eq!((hits.parent(2), hits.parent(5), hits.parent(3)), (Some(0), Some(4), None));
        assert_eq!(hits.row_of_file(Path::new("c.rs")), Some(4));
    }
}
