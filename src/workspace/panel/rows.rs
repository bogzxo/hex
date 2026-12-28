//! The rows of the tree as lines of a list, with what Git and the language servers say of the files.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use horizon_core::Color;
use horizon_ui::lists::{LineInk, LineSign, LineSource, ListLine};
use horizon_ui::look::files::kind_of;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;

use crate::vcs::{GitChange, GitStatus};
use crate::words::counted;
use crate::workspace::paths::paths_same;
use crate::workspace::tree::{NodeKind, TreeRow};

/// More answers than that aren't kept, a tree has only so many rows in sight.
const MOST_KNOWN: usize = 4096;

/// What git says about a file or a folder, and how many lines came and went in a file.
type Change = (GitChange, Option<[usize; 2]>);

/// What Git and the language servers say of the files. What was asked once is remembered, until they say something else.
#[derive(Default)]
pub(super) struct Facts {
    git: Option<GitStatus>,
    errors: Vec<(PathBuf, usize)>,
    changes: RefCell<HashMap<PathBuf, Change>>,
    counts: RefCell<HashMap<PathBuf, usize>>,
}

impl Facts {
    pub(super) fn with_git(&self, git: Option<GitStatus>) -> Self {
        Self { git, errors: self.errors.clone(), ..Self::default() }
    }

    pub(super) fn with_errors(&self, errors: Vec<(PathBuf, usize)>) -> Self {
        Self { git: self.git.clone(), errors, ..Self::default() }
    }

    pub(super) fn errors(&self) -> &Vec<(PathBuf, usize)> {
        &self.errors
    }

    /// How many errors are in a file, or in all files of a folder.
    fn errors_in(&self, path: &Path, is_folder: bool) -> usize {
        if self.errors.is_empty() {
            return 0;
        }
        let here = |file: &Path| if is_folder { file.ancestors().any(|above| paths_same(above, path)) } else { paths_same(file, path) };
        let count = || self.errors.iter().filter(|(file, _)| here(file)).map(|(_, count)| count).sum();
        known(&self.counts, path, count)
    }

    fn change_of(&self, path: &Path, is_folder: bool) -> Change {
        let Some(git) = &self.git else { return Change::default() };
        known(&self.changes, path, || {
            if is_folder {
                return (git.folder_change(path), None);
            }
            let state = git.state_of(path);
            (state.change, state.lines)
        })
    }
}

fn known<T: Copy>(all: &RefCell<HashMap<PathBuf, T>>, path: &Path, ask: impl FnOnce() -> T) -> T {
    let mut all = all.borrow_mut();
    if let Some(known) = all.get(path) {
        return *known;
    }
    if all.len() >= MOST_KNOWN {
        all.clear();
    }
    let said = ask();
    all.insert(path.to_path_buf(), said);
    said
}

/// A line that isn't a file yet, for the name of a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NewLine {
    pub(super) at: usize,
    pub(super) depth: usize,
    pub(super) is_folder: bool,
}

#[derive(Default)]
pub(super) struct Lines {
    rows: Arc<Vec<TreeRow>>,
    selected: Arc<BTreeSet<String>>,
    facts: Rc<Facts>,
    new: Option<NewLine>,
}

impl Lines {
    pub(super) fn new(rows: Arc<Vec<TreeRow>>, selected: Arc<BTreeSet<String>>, facts: Rc<Facts>, new: Option<NewLine>) -> Self {
        Self { rows, selected, facts, new }
    }

    /// Whether it still shows these.
    pub(super) fn is_of(&self, rows: &Arc<Vec<TreeRow>>, selected: &Arc<BTreeSet<String>>, facts: &Rc<Facts>, new: Option<&NewLine>) -> bool {
        Arc::ptr_eq(&self.rows, rows) && Arc::ptr_eq(&self.selected, selected) && Rc::ptr_eq(&self.facts, facts) && self.new.as_ref() == new
    }

    pub(super) fn is_empty(&self) -> bool {
        self.count() == 0
    }

    /// The line of a row, below the one for a new name.
    pub(super) fn line_of(&self, row: usize) -> usize {
        row + usize::from(self.new.as_ref().is_some_and(|new| row >= new.at))
    }

    /// The row of a line, `None` for the one of a new name.
    pub(super) fn row(&self, line: usize) -> Option<&TreeRow> {
        let row = match &self.new {
            Some(new) if line == new.at => return None,
            Some(new) if line > new.at => line - 1,
            _ => line,
        };
        self.rows.get(row)
    }

    fn depth(&self, line: usize) -> usize {
        match &self.new {
            Some(new) if line == new.at => new.depth,
            _ => self.row(line).map_or(0, |row| row.depth),
        }
    }

    /// What a row says at its right end.
    fn says(&self, row: &TreeRow, line: &mut ListLine) {
        let is_folder = row.kind.is_folder();
        let ((change, lines), errors) = match row.path.as_deref() {
            Some(path) => (self.facts.change_of(path, is_folder), self.facts.errors_in(path, is_folder)),
            None => Default::default(),
        };
        line.strength = match () {
            () if row.is_cut => LineInk::Off,
            () if row.is_leftover || change == GitChange::Ignored => LineInk::Faint,
            () => LineInk::Full,
        };
        line.says = row.detail.iter().map(|detail| (detail.clone(), Tone::Neutral)).collect();
        // An open folder shows it in the rows below. The name is worth more than how much is new, and an error more than the end
        // of the name.
        if errors > 0 && !row.is_expanded {
            line.says.push((counted(errors, "error"), Tone::Danger));
            line.tone = Some(Tone::Danger);
            line.says_first = true;
        } else if let Some([came, went]) = lines.filter(|lines| *lines != [0, 0] && !is_folder) {
            let counts = [(came, '+', Tone::Success), (went, '\u{2212}', Tone::Danger)];
            line.says.extend(counts.into_iter().filter(|(count, ..)| *count > 0).map(|(count, sign, tone)| (format!("{sign}{count}"), tone)));
        } else if let Some((says, tone)) = says_git(change).filter(|_| !is_folder) {
            line.says.push((says.to_owned(), tone));
        } else if is_folder && !row.is_expanded && !matches!(change, GitChange::None | GitChange::Ignored) {
            line.mark = Some((Tone::Warning, "contains changes"));
        }
    }
}

impl LineSource for Lines {
    fn count(&self) -> usize {
        self.rows.len() + usize::from(self.new.is_some())
    }

    fn line(&self, at: usize) -> ListLine {
        let Some(row) = self.row(at) else {
            let is_folder = self.new.as_ref().is_some_and(|new| new.is_folder);
            let sign = if is_folder { LineSign::Icon(Icon::GROUP, Ink::Tone(Tone::Neutral)) } else { LineSign::File(kind_of(Path::new("new")).0) };
            return ListLine { sign: Some(sign), keeps_room: true, depth: self.depth(at), ..ListLine::default() };
        };
        let sign = if row.kind.is_file() {
            LineSign::File(kind_of(row.path.as_deref().unwrap_or_else(|| Path::new(&row.label))).0)
        } else {
            LineSign::Icon(icon_of(row.kind), Ink::Tone(Tone::Neutral))
        };
        let color = |[r, g, b, a]: [f32; 4]| Color::rgba(r, g, b, a);
        let mut line = ListLine {
            sign: Some(sign),
            name: row.label.clone(),
            depth: row.depth,
            opens: row.has_children.then_some(row.is_expanded),
            keeps_room: true,
            is_bold: row.is_root,
            note: row.count.filter(|count| *count > 0).map(|count| count.to_string()).unwrap_or_default(),
            dots: row.tags.colors().into_iter().map(color).zip(row.tags.names()).collect(),
            is_selected: self.selected.contains(&row.key),
            ..ListLine::default()
        };
        self.says(row, &mut line);
        line
    }

    fn is_head(&self, _at: usize) -> bool {
        false
    }

    fn id(&self, at: usize) -> Option<u64> {
        let mut hasher = DefaultHasher::new();
        self.row(at).map(|row| &row.key).hash(&mut hasher);
        Some(hasher.finish())
    }

    fn parent(&self, at: usize) -> Option<usize> {
        let depth = self.depth(at);
        (0..at).rev().find(|&above| self.depth(above) < depth)
    }
}

/// The icon of a row that isn't a file.
const fn icon_of(kind: NodeKind) -> Icon {
    match kind {
        NodeKind::SolutionRoot => Icon::FILES,
        NodeKind::ProjectDependencies => Icon::LAYERS,
        NodeKind::ProjectReferencesGroup | NodeKind::ProjectReference => Icon::OPEN,
        NodeKind::SolutionProject | NodeKind::ProjectPackagesGroup | NodeKind::PackageReference => Icon::PACKAGE,
        _ => Icon::GROUP,
    }
}

/// What the row of a file says about git where no lines can be counted.
const fn says_git(change: GitChange) -> Option<(&'static str, Tone)> {
    match change {
        GitChange::Added | GitChange::Untracked => Some(("new", Tone::Success)),
        GitChange::Modified => Some(("changed", Tone::Warning)),
        GitChange::Renamed => Some(("renamed", Tone::Warning)),
        GitChange::Deleted => Some(("deleted", Tone::Danger)),
        GitChange::Conflicted => Some(("conflict", Tone::Danger)),
        GitChange::Ignored | GitChange::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::tags::FinderTags;

    fn row(key: &str, depth: usize, kind: NodeKind) -> TreeRow {
        TreeRow {
            key: key.to_owned(),
            path: Some(PathBuf::from(key)),
            label: key.to_owned(),
            depth,
            kind,
            is_expanded: false,
            is_root: false,
            is_cut: false,
            is_leftover: false,
            has_children: kind.is_folder(),
            tags: FinderTags::NONE,
            detail: None,
            count: None,
        }
    }

    #[test]
    fn the_line_for_a_new_name_moves_the_rows_below_it_and_has_no_row() {
        let rows = Arc::new(vec![row("src", 0, NodeKind::Directory), row("src/a.rs", 1, NodeKind::File), row("b.rs", 0, NodeKind::File)]);
        let new = NewLine { at: 1, depth: 1, is_folder: false };
        let lines = Lines::new(rows, Arc::default(), Rc::default(), Some(new));
        assert_eq!(lines.count(), 4);
        assert_eq!([0, 1, 2].map(|row| lines.line_of(row)), [0, 2, 3]);
        assert!(lines.row(1).is_none() && lines.line(1).name.is_empty());
        assert_eq!((lines.line(2).name.as_str(), lines.parent(2), lines.parent(1), lines.parent(3)), ("src/a.rs", Some(0), Some(0), None));
        assert_ne!(lines.id(1), lines.id(2));
    }

    #[test]
    fn a_folded_folder_says_the_errors_inside_and_an_open_one_leaves_them_to_its_rows() {
        let mut rows = vec![row("src", 0, NodeKind::Directory), row("src/a.rs", 1, NodeKind::File)];
        let facts = Rc::new(Facts::default().with_errors(vec![(PathBuf::from("src/a.rs"), 2)]));
        let says = |rows: &[TreeRow], at| {
            let lines = Lines::new(Arc::new(rows.to_vec()), Arc::default(), Rc::clone(&facts), None);
            let line = lines.line(at);
            (line.says.iter().map(|(says, _)| says.clone()).collect::<Vec<_>>().join(" "), line.tone)
        };
        assert_eq!(says(&rows, 0), ("2 errors".to_owned(), Some(Tone::Danger)));
        assert_eq!(says(&rows, 1), ("2 errors".to_owned(), Some(Tone::Danger)));
        rows[0].is_expanded = true;
        assert_eq!(says(&rows, 0), (String::new(), None));
    }
}
