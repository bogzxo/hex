//! The files that a chat has changed, each once with all its changes, line by line and in the colors of its language.

use std::path::Path;

use horizon_syntax::{Highlighter, SyntaxSpan};

use super::model::FileChange;
use crate::vcs::diff::{diff_lines, split_diff_lines};

/// A line that was put in or taken out.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangedLine {
    pub is_new: bool,
    /// Which line of the file it is, counted from 1, where that is known.
    pub number: Option<usize>,
    pub text: String,
    pub spans: Vec<SyntaxSpan>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    /// As the agent wrote it, which is how a change is accepted or taken back.
    pub path: String,
    pub name: String,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<ChangedLine>,
}

/// The lines of a text without the empty one behind its last end of line.
fn lines_of(text: &str) -> Vec<&str> {
    let mut lines = split_diff_lines(text);
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}

/// The changed files in the order in which they were changed first.
#[must_use]
pub fn of(changes: &[FileChange]) -> Vec<Changed> {
    let mut files = Vec::new();
    add(&mut files, changes);
    files
}

/// Puts more changes to those that are there. A long turn has hundreds, and each one only has to be compared once.
pub fn add(files: &mut Vec<Changed>, changes: &[FileChange]) {
    for change in changes {
        let at = files.iter().position(|file| file.path == change.path).unwrap_or_else(|| {
            let name = Path::new(&change.path).file_name().map_or_else(|| change.path.clone(), |name| name.to_string_lossy().into_owned());
            files.push(Changed { path: change.path.clone(), name, added: 0, removed: 0, lines: Vec::new() });
            files.len() - 1
        });
        let file = &mut files[at];
        let reader = Path::new(&change.path).extension().and_then(|kind| Highlighter::for_extension(&kind.to_string_lossy()));
        let (before, after) = (lines_of(&change.old), lines_of(&change.new));
        let colors = |lines: &[&str]| reader.as_ref().map(|reader| reader.highlight_lines(lines));
        let looks = [colors(&before), colors(&after)];
        for hunk in diff_lines(&before, &after) {
            for (is_new, lines, start, count) in [(false, &before, hunk.old_start, hunk.old_count), (true, &after, hunk.new_start, hunk.new_count)] {
                for line in start..start + count {
                    let spans = looks[usize::from(is_new)].as_ref().and_then(|look| look.line(line)).map(<[SyntaxSpan]>::to_vec).unwrap_or_default();
                    // Both begin at the same line of the file.
                    let number = change.line.map(|first| first as usize + line);
                    file.lines.push(ChangedLine { is_new, number, text: lines[line].replace('\t', "    "), spans });
                }
            }
            file.added += hunk.new_count;
            file.removed += hunk.old_count;
        }
    }
}

/// How many files, and how many lines were put in and taken out.
#[must_use]
pub fn count<'a>(changes: impl IntoIterator<Item = &'a FileChange>) -> [usize; 3] {
    let mut paths: Vec<&str> = Vec::new();
    let mut lines = [0, 0];
    for change in changes {
        paths.push(&change.path);
        for hunk in diff_lines(&lines_of(&change.old), &lines_of(&change.new)) {
            lines[0] += hunk.new_count;
            lines[1] += hunk.old_count;
        }
    }
    paths.sort_unstable();
    paths.dedup();
    [paths.len(), lines[0], lines[1]]
}

/// The line of `text` at which `part` begins, counted from 1, if it is there once.
#[must_use]
pub fn line_in(text: &str, part: &str) -> Option<u32> {
    let part = part.trim_end_matches(['\r', '\n']);
    let at = text.find(part).filter(|_| !part.is_empty())?;
    let is_only_one = text[at..].match_indices(part).nth(1).is_none();
    is_only_one.then(|| text[..at].matches('\n').count() as u32 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, old: &str, new: &str, line: Option<u32>) -> FileChange {
        FileChange { path: path.into(), tool: "Edit".into(), old: old.into(), new: new.into(), line, ..FileChange::default() }
    }

    #[test]
    fn only_the_lines_that_differ_are_changes() {
        let changes = [change("scripts/Gate.hor", "let a = 1;\nlet b = 2;\nlet c = 3;\n", "let a = 1;\nlet b = 20;\nlet c = 3;\nlet d = 4;\n", Some(7))];
        let files = of(&changes);
        assert_eq!((files[0].name.as_str(), files[0].added, files[0].removed), ("Gate.hor", 2, 1));
        let lines: Vec<_> = files[0].lines.iter().map(|line| (line.is_new, line.number, line.text.as_str())).collect();
        assert_eq!(lines, [(false, Some(8), "let b = 2;"), (true, Some(8), "let b = 20;"), (true, Some(10), "let d = 4;")]);
        assert_eq!(count(&changes), [1, 2, 1]);
    }

    #[test]
    fn a_file_that_was_changed_twice_is_there_once() {
        let changes = [change("a.rs", "x", "y", None), change("b.rs", "", "new\n", None), change("a.rs", "p", "q", None)];
        let files = of(&changes);
        assert_eq!(files.iter().map(|file| (file.path.as_str(), file.added, file.removed)).collect::<Vec<_>>(), [("a.rs", 2, 2), ("b.rs", 1, 0)]);
        assert_eq!(count(&changes), [2, 3, 2]);
        // One after the other gives the same as all at once.
        let mut one_by_one = Vec::new();
        changes.iter().for_each(|change| add(&mut one_by_one, std::slice::from_ref(change)));
        let shown = |files: &[Changed]| files.iter().map(|file| (file.path.clone(), file.added, file.lines.iter().map(|line| line.text.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(shown(&one_by_one), shown(&files));
    }

    #[test]
    fn a_line_is_known_only_where_the_text_is_there_once() {
        let text = "one\r\ntwo\r\nthree\r\ntwo\r\n";
        assert_eq!([line_in(text, "three\r\n"), line_in(text, "two"), line_in(text, "four"), line_in(text, "")], [Some(3), None, None, None]);
    }
}
