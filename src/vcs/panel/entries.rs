//! The lines of the panel: the repositories, the changed files in their parts, the commits it suggests, the stashes and the history.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chrono::NaiveDateTime;
use horizon_ui::lists::{Lead, LineGraph, LineSign, LineSource, LineTool, ListLine, lane_ink};
use horizon_ui::look::{Family, Icon, Ink, files};
use horizon_ui::merge::MergeSide;
use horizon_ui::theme::Tone;

use crate::vcs::graph::{GitGraphCommit, GitGraphRow, max_lanes};
use crate::vcs::merge::GitOperation;
use crate::vcs::merge_sides::{SIDE_COMMITS, merged_name};
use crate::vcs::status::{GitChange, GitFileState, inside_of, path_key, repo_relative};
use crate::vcs::stories::CommitStory;
use crate::vcs::view::{ContextMenuItem, commit_row_menu, count_changes};
use crate::vcs::{RepositoryState, SectionKind, SourceControl, SourceControlAction};
use crate::words::{counted, local_time, when};

/// The parts of the panel. Each has a head that says how much is in it and folds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Repositories,
    Files(SectionKind),
    /// The commits that a merge brings, and those that the branch has since they parted.
    Brings(MergeSide),
    Stories,
    Stashes,
    History,
}

/// What a line of the panel is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Head(Part),
    Repository(PathBuf),
    File(SectionKind, PathBuf),
    Story(usize),
    /// The stash with this number.
    Stash(usize),
    /// The commit with this hash, in the history.
    Commit(String),
    /// The same among the commits of one side of a merge.
    Brought(String),
    /// Loads the commits before those that are there.
    Older,
}

/// What an icon at the end of a line does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Open,
    Resolve,
    Discard,
    Stage,
    Unstage,
    Stash,
    Apply,
    Pop,
    Drop,
}

impl Tool {
    const fn icon(self) -> Icon {
        match self {
            Self::Open => Icon::OPEN,
            Self::Resolve => Icon::MERGE,
            Self::Discard => Icon::RESET,
            Self::Stage | Self::Stash => Icon::ADD,
            Self::Unstage => Icon::DASH,
            Self::Apply => Icon::CHECK,
            Self::Pop => Icon::ARROW_UP,
            Self::Drop => Icon::TRASH,
        }
    }

    /// What it says it does with one thing, or with all of a part.
    const fn tip(self, is_all: bool) -> &'static str {
        match (self, is_all) {
            (Self::Open, _) => "Open the File",
            (Self::Resolve, _) => "Resolve in the Merge Editor",
            (Self::Discard, false) => "Discard the Changes",
            (Self::Discard, true) => "Discard All Changes",
            (Self::Stage, false) => "Stage",
            (Self::Stage, true) => "Stage All",
            (Self::Unstage, false) => "Unstage",
            (Self::Unstage, true) => "Unstage All",
            (Self::Stash, _) => "Stash the Changes",
            (Self::Apply, _) => "Apply and Keep the Stash",
            (Self::Pop, _) => "Apply and Drop the Stash",
            (Self::Drop, _) => "Drop the Stash",
        }
    }
}

/// A line with what it is about and what its icons do.
#[derive(Clone, Debug)]
pub(super) struct Made {
    pub(super) entry: Entry,
    pub(super) line: ListLine,
    pub(super) tools: Vec<Tool>,
}

impl Made {
    fn new(entry: Entry, line: ListLine) -> Self {
        Self { entry, line, tools: Vec::new() }
    }

    fn with_tools(mut self, tools: &[Tool]) -> Self {
        let is_all = matches!(self.entry, Entry::Head(_));
        self.line.tools = tools.iter().map(|tool| LineTool::new(tool.icon(), tool.tip(is_all))).collect();
        self.tools = tools.to_vec();
        self
    }
}

/// All lines of the panel, from top to bottom.
#[derive(Default)]
pub(super) struct Lines(pub(super) Vec<Made>);

impl LineSource for Lines {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn line(&self, at: usize) -> ListLine {
        self.0.get(at).map(|made| made.line.clone()).unwrap_or_default()
    }

    fn is_head(&self, at: usize) -> bool {
        self.0.get(at).is_some_and(|made| made.line.is_head)
    }
}

/// What the lines are made from.
pub(super) struct Seen<'a> {
    pub(super) vcs: &'a SourceControl,
    pub(super) closed: &'a HashSet<Part>,
    pub(super) stories: &'a [CommitStory],
    pub(super) now: NaiveDateTime,
}

impl Seen<'_> {
    /// What is searched for, in small letters.
    fn wanted(&self) -> String {
        self.vcs.filter().trim().to_lowercase()
    }

    /// The head of a part, and whether what is in it is shown. A search looks into all of them.
    fn head(&self, part: Part, name: &str, says: Vec<(String, Tone)>, has_more: bool) -> (Made, bool) {
        let is_open = has_more && (!self.closed.contains(&part) || !self.wanted().is_empty());
        let line = ListLine {
            name: name.to_owned(),
            says,
            is_head: true,
            opens: has_more.then_some(is_open),
            keeps_room: true,
            ..ListLine::default()
        };
        (Made::new(Entry::Head(part), line), is_open)
    }
}

/// The active repository.
pub(super) fn active(vcs: &SourceControl) -> Option<&RepositoryState> {
    let root = path_key(vcs.active_repository()?);
    vcs.repositories().iter().find(|repository| path_key(&repository.root) == root)
}

/// All lines, as they stand below each other.
pub(super) fn lines(seen: &Seen) -> Vec<Made> {
    let mut out = Vec::new();
    repositories(seen, &mut out);
    let Some(repository) = active(seen.vcs) else { return out };
    if repository.asks.is_some() || repository.status.is_none() {
        return out;
    }
    for kind in [SectionKind::Conflicts, SectionKind::Staged, SectionKind::Changes] {
        changed(seen, repository, kind, &mut out);
        if kind == SectionKind::Staged {
            both_sides(seen, repository, &mut out);
        }
    }
    stories(seen, &mut out);
    stashes(seen, repository, &mut out);
    history(seen, repository, &mut out);
    out
}

fn quiet(said: impl Into<String>) -> Vec<(String, Tone)> {
    vec![(said.into(), Tone::Neutral)]
}

/// How many of a part there are, or are found.
fn many(found: usize, all: usize, is_searched: bool, what: &str) -> String {
    let all = if what.is_empty() { all.to_string() } else { counted(all, what) };
    if is_searched { format!("{found} of {all}") } else { all }
}

/// The repositories of the project, when there are several.
fn repositories(seen: &Seen, out: &mut Vec<Made>) {
    let all = seen.vcs.repositories();
    if all.len() < 2 {
        return;
    }
    let (head, is_open) = seen.head(Part::Repositories, "Repositories", quiet(all.len().to_string()), true);
    out.push(head);
    if !is_open {
        return;
    }
    let roots: Vec<PathBuf> = all.iter().map(|repository| repository.root.clone()).collect();
    let depth = |root: &Path| {
        let mut depth = 0;
        let mut at = root;
        while let Some(outer) = inside_of(at, &roots) {
            (at, depth) = (&roots[outer], depth + 1);
        }
        depth
    };
    let shown = active(seen.vcs).map(|repository| path_key(&repository.root));
    // One that lies in another stands below it.
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&at| path_key(&roots[at]));
    for repository in order.into_iter().map(|at| &all[at]) {
        let is_shown = shown.as_deref() == Some(path_key(&repository.root).as_str());
        let (note, says) = match (&repository.asks, &repository.status) {
            (Some(_), _) => (String::new(), vec![("not trusted yet".to_owned(), Tone::Warning)]),
            (None, None) => (String::new(), quiet("...")),
            (None, Some(status)) => {
                let changes = count_changes(status).1;
                (status.branch_display(), if changes == 0 { Vec::new() } else { quiet(counted(changes, "change")) })
            }
        };
        let line = ListLine {
            sign: Some(LineSign::Icon(Icon::REPOSITORY, Ink::Tone(if is_shown { Tone::Accent } else { Tone::Neutral }))),
            name: repository.name(),
            note,
            says,
            depth: depth(&repository.root),
            keeps_room: true,
            is_quiet: !is_shown,
            ..ListLine::default()
        };
        out.push(Made::new(Entry::Repository(repository.root.clone()), line));
    }
}

/// The files of a part, by their path.
fn files_of(repository: &RepositoryState, kind: SectionKind) -> Vec<(&Path, &GitFileState)> {
    let files = repository.status.iter().flat_map(|status| status.files.values());
    let mut files: Vec<_> = files.filter(|(_, state)| kind.holds(state)).map(|(path, state)| (path.as_path(), state)).collect();
    files.sort_by_cached_key(|(path, _)| path_key(path));
    files
}

fn changed(seen: &Seen, repository: &RepositoryState, kind: SectionKind, out: &mut Vec<Made>) {
    let files = files_of(repository, kind);
    let title = kind.title(repository.operation);
    if files.is_empty() {
        // A repository without a change says so in one place.
        let status = repository.status.as_ref();
        if kind == SectionKind::Changes && status.is_some_and(|status| count_changes(status).1 == 0) {
            out.push(seen.head(Part::Files(kind), title, quiet("none"), false).0);
        }
        return;
    }
    let wanted = seen.wanted();
    let is_wanted = |(path, state): &&(&Path, &GitFileState)| {
        wanted.is_empty()
            || repo_relative(&repository.root, path).to_lowercase().contains(&wanted)
            || state.letter().eq_ignore_ascii_case(&wanted)
    };
    let found: Vec<_> = files.iter().filter(is_wanted).collect();
    let is_staged = kind == SectionKind::Staged;
    let [came, went] = found.iter().filter_map(|(_, state)| state.lines_of(is_staged)).fold([0, 0], |[came, went], lines| {
        [came + lines[0], went + lines[1]]
    });
    let mut says = quiet(many(found.len(), files.len(), !wanted.is_empty(), "file"));
    if came + went > 0 && kind != SectionKind::Conflicts {
        says[0].0.push(',');
        says.extend(lines_said([came, went]));
    }
    let (head, is_open) = seen.head(Part::Files(kind), title, says, true);
    let can_discard = files.iter().any(|(_, state)| state.can_go_back());
    out.push(match kind {
        SectionKind::Conflicts => head,
        SectionKind::Staged => head.with_tools(&[Tool::Unstage]),
        SectionKind::Changes if can_discard => head.with_tools(&[Tool::Discard, Tool::Stage]),
        SectionKind::Changes => head.with_tools(&[Tool::Stage]),
    });
    if is_open {
        let left = if kind == SectionKind::Conflicts { seen.vcs.conflicts_left(repository) } else { Vec::new() };
        out.extend(found.into_iter().map(|&(path, state)| {
            let left = left.iter().find(|(of, _)| of == path).and_then(|(_, left)| *left);
            file(repository, kind, path, state, left)
        }));
    }
}

/// What each side of a merge has that the other one hasn't.
fn both_sides(seen: &Seen, repository: &RepositoryState, out: &mut Vec<Made>) {
    let Some(commits) = &repository.merge_commits else { return };
    let here = repository.status.as_ref().map(|status| status.branch_display()).unwrap_or_default();
    let there = repository.merge_message.as_deref().and_then(merged_name).unwrap_or("the merge");
    let sides = [
        (MergeSide::Theirs, format!("What {there} brings"), &commits.theirs),
        (MergeSide::Mine, format!("What {here} has since"), &commits.mine),
    ];
    let wanted = seen.wanted();
    for (side, title, commits) in sides {
        let found: Vec<_> = commits.iter().filter(|commit| wanted.is_empty() || is_found(commit, &wanted)).collect();
        if found.is_empty() {
            continue;
        }
        let mut said = many(found.len(), commits.len(), !wanted.is_empty(), "commit");
        if commits.len() == SIDE_COMMITS {
            said.insert_str(0, "the newest ");
        }
        let (head, is_open) = seen.head(Part::Brings(side), &title, quiet(said), true);
        out.push(head);
        if is_open {
            out.extend(found.into_iter().map(|commit| {
                let says = quiet(when_of(commit.timestamp_secs, seen.now));
                let line = ListLine { name: commit.subject.clone(), says, keeps_room: true, ..ListLine::default() };
                Made::new(Entry::Brought(commit.hash.clone()), line)
            }));
        }
    }
}

/// How far a file is, by how many conflicts are `left` in it of how many.
fn conflicts_said(left: Option<(usize, usize)>) -> (String, Tone) {
    match left {
        None => ("conflict".to_owned(), Tone::Warning),
        Some((0, _)) => ("decided, not saved".to_owned(), Tone::Success),
        Some((left, all)) if left == all => (counted(all, "conflict"), Tone::Warning),
        Some((left, all)) => (format!("{left} left of {all}"), Tone::Warning),
    }
}

/// How many lines came and went, those that there are.
fn lines_said([came, went]: [usize; 2]) -> Vec<(String, Tone)> {
    let came = (came > 0).then(|| (format!("+{came}"), Tone::Success));
    let went = (went > 0).then(|| (format!("\u{2212}{went}"), Tone::Danger));
    came.into_iter().chain(went).collect()
}

fn file(repository: &RepositoryState, kind: SectionKind, path: &Path, state: &GitFileState, left: Option<(usize, usize)>) -> Made {
    let relative = repo_relative(&repository.root, path);
    let name = path.file_name().map_or_else(|| relative.clone(), |name| name.to_string_lossy().into_owned());
    let folder = Path::new(&relative).parent().map(|folder| folder.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let from = state.from.as_ref().and_then(|from| from.file_name()).map(|from| format!("from {}", from.to_string_lossy()));
    let note: Vec<String> = from.into_iter().chain((!folder.is_empty()).then_some(folder)).collect();
    let lines = state.lines_of(kind == SectionKind::Staged).map(lines_said).unwrap_or_default();
    let word = |said: &str, tone| vec![(said.to_owned(), tone)];
    let is_merged = kind == SectionKind::Staged && repository.operation == GitOperation::Merging;
    let says = match state.change {
        _ if is_merged => word("merged", Tone::Success),
        GitChange::Conflicted => vec![conflicts_said(left)],
        GitChange::Added | GitChange::Untracked => word("new", Tone::Success),
        GitChange::Deleted => word("deleted", Tone::Danger),
        _ if !lines.is_empty() => lines,
        GitChange::Renamed => word("renamed", Tone::Neutral),
        _ => word("changed", Tone::Neutral),
    };
    let sign = if state.is_repository() {
        LineSign::Icon(Icon::REPOSITORY, Ink::default())
    } else {
        LineSign::File(files::kind_of(path).0)
    };
    let line = ListLine { sign: Some(sign), name, note: note.join("  "), says, keeps_room: true, ..ListLine::default() };
    let made = Made::new(Entry::File(kind, path.to_path_buf()), line);
    match kind {
        SectionKind::Conflicts => made.with_tools(&[Tool::Open, Tool::Resolve, Tool::Stage]),
        SectionKind::Staged => made.with_tools(&[Tool::Open, Tool::Unstage]),
        SectionKind::Changes if !state.can_go_back() => made.with_tools(&[Tool::Open, Tool::Stage]),
        SectionKind::Changes => made.with_tools(&[Tool::Open, Tool::Discard, Tool::Stage]),
    }
}

/// Files that belong together, which could be a commit of their own.
fn stories(seen: &Seen, out: &mut Vec<Made>) {
    let wanted = seen.wanted();
    let found: Vec<_> = seen.stories.iter().enumerate().filter(|(_, story)| story.title.to_lowercase().contains(&wanted)).collect();
    if found.is_empty() {
        return;
    }
    let says = quiet(many(found.len(), seen.stories.len(), !wanted.is_empty(), ""));
    let (head, is_open) = seen.head(Part::Stories, "Suggested commits", says, true);
    out.push(head);
    if is_open {
        out.extend(found.into_iter().map(|(at, story)| {
            let line = ListLine {
                sign: Some(LineSign::Icon(Icon::HINT, Ink::Kind(Family::Sound))),
                name: story.title.clone(),
                says: quiet(counted(story.paths.len(), "file")),
                keeps_room: true,
                ..ListLine::default()
            };
            Made::new(Entry::Story(at), line).with_tools(&[Tool::Stage])
        }));
    }
}

/// The longest message of a stash that its head says.
const STASH_SAID: usize = 24;

fn stashes(seen: &Seen, repository: &RepositoryState, out: &mut Vec<Made>) {
    let state = seen.vcs.stashes();
    let is_of_it = state.repo.as_deref().is_some_and(|of| path_key(of) == path_key(&repository.root));
    if !is_of_it || state.entries.is_empty() {
        return;
    }
    let wanted = seen.wanted();
    let found: Vec<_> = state.entries.iter().filter(|stash| stash.message.to_lowercase().contains(&wanted)).collect();
    if found.is_empty() {
        return;
    }
    let mut said = many(found.len(), state.entries.len(), !wanted.is_empty(), "");
    let is_shut = seen.closed.contains(&Part::Stashes) && wanted.is_empty();
    if is_shut && let Some(newest) = state.entries.first() {
        let message = newest.short_message();
        let cut: String = message.chars().take(STASH_SAID).collect();
        let more = if cut.len() < message.len() { "..." } else { "" };
        said.push_str(&format!(", \"{}{more}\"", cut.trim_end()));
    }
    let (head, is_open) = seen.head(Part::Stashes, "Stashes", quiet(said), true);
    out.push(head.with_tools(&[Tool::Stash]));
    if is_open {
        out.extend(found.into_iter().map(|stash| {
            let line = ListLine {
                sign: Some(LineSign::Icon(Icon::ARCHIVE, Ink::default())),
                name: stash.short_message().to_owned(),
                says: quiet(when_of(stash.timestamp_secs, seen.now)),
                keeps_room: true,
                ..ListLine::default()
            };
            Made::new(Entry::Stash(stash.index), line).with_tools(&[Tool::Apply, Tool::Pop, Tool::Drop])
        }));
    }
}

/// The ink of what is at a commit. A branch of this repository has the color of its line, one of `remote` another.
fn label(said: &str, color: usize, remote: &str) -> Option<(String, Ink)> {
    if let Some(tag) = said.strip_prefix("tag: ") {
        return Some((tag.to_owned(), Ink::Kind(Family::Script)));
    }
    let ink = match said {
        // It is at its remote, which has a label.
        _ if said.ends_with("/HEAD") => return None,
        "HEAD" => Ink::Tone(Tone::Accent),
        _ if said.split_once('/').is_some_and(|(first, _)| first == remote || first == "origin") => Ink::Tone(Tone::Success),
        _ => lane_ink(color),
    };
    Some((said.to_owned(), ink))
}

fn is_found(commit: &GitGraphCommit, wanted: &str) -> bool {
    let said = [&commit.subject, &commit.hash, &commit.author];
    said.into_iter().chain(&commit.refs).any(|said| said.to_lowercase().contains(wanted))
}

/// The part of the graph beside a commit: its point, what goes past it and what leads on to those it comes from.
fn graph_of(row: &GitGraphRow, lanes: usize) -> LineGraph {
    let past = row.pass_through_lanes.iter().map(|&(lane, color)| Lead { from: lane, to: lane, color });
    let on = row.outgoing_edges.iter().map(|edge| Lead { from: edge.from_lane, to: edge.to_lane, color: edge.color_index });
    LineGraph {
        lanes,
        lane: row.lane,
        color: row.color_index,
        is_large: row.commit.is_head,
        is_ring: row.commit.parents.len() > 1,
        leads: past.chain(on).collect(),
    }
}

fn history(seen: &Seen, repository: &RepositoryState, out: &mut Vec<Made>) {
    let has_commits = repository.status.as_ref().is_some_and(|status| status.commit.is_some());
    if !has_commits {
        return;
    }
    let graph = seen.vcs.graph();
    let is_of_it = graph.repo.as_deref().is_some_and(|of| path_key(of) == path_key(&repository.root));
    let (rows, has_older) = if is_of_it { (graph.rows.as_slice(), graph.has_older) } else { (&[][..], false) };
    let wanted = seen.wanted();
    let is_searched = !wanted.is_empty();
    let found: Vec<_> = rows.iter().filter(|row| !is_searched || is_found(&row.commit, &wanted)).collect();
    // One that is older than those is found by its hash.
    let by_hash = graph.by_hash.as_ref().filter(|(start, _)| is_searched && has_older && wanted.starts_with(start));
    let by_hash = by_hash.into_iter().flat_map(|(_, commits)| commits).filter(|commit| commit.hash.starts_with(&wanted));
    let by_hash: Vec<_> = by_hash.filter(|commit| found.iter().all(|row| row.commit.hash != commit.hash)).collect();
    let count = found.len() + by_hash.len();
    let newest = |said: &str| format!("{said} the newest {}", rows.len());
    let said = match (rows.len(), is_searched) {
        _ if !is_of_it || (rows.is_empty() && graph.loading) => "...".to_owned(),
        (_, true) if !by_hash.is_empty() => format!("{count} found"),
        (_, true) if has_older && count == 0 => newest("none in"),
        (_, true) if has_older => newest(&format!("{count} in")),
        (all, true) if count == 0 => format!("none of {}", counted(all, "commit")),
        _ if has_older => format!("the newest {}", counted(rows.len(), "commit")),
        (all, _) => many(count, all, is_searched, "commit"),
    };
    // It says where it looked when it found nothing, and offers to look further back.
    let (head, is_open) = seen.head(Part::History, "History", quiet(said), !is_searched || count > 0 || has_older);
    out.push(head);
    if !is_open {
        return;
    }
    let upstream = repository.status.as_ref().and_then(|status| status.upstream.as_deref());
    let remote = upstream.and_then(|upstream| upstream.split_once('/')).map_or("origin", |(remote, _)| remote);
    // Lines between commits that aren't below each other would lead nowhere.
    let lanes = wanted.is_empty().then(|| max_lanes(rows));
    out.extend(found.into_iter().map(|row| {
        let line = ListLine {
            labels: row.commit.refs.iter().filter_map(|said| label(said, row.color_index, remote)).collect(),
            name: row.commit.subject.clone(),
            says: quiet(when_of(row.commit.timestamp_secs, seen.now)),
            graph: lanes.map(|lanes| Rc::new(graph_of(row, lanes))),
            keeps_room: lanes.is_none(),
            ..ListLine::default()
        };
        Made::new(Entry::Commit(row.commit.hash.clone()), line)
    }));
    out.extend(by_hash.into_iter().map(|commit| {
        let line = ListLine {
            labels: commit.refs.iter().filter_map(|said| label(said, 0, remote)).collect(),
            name: commit.subject.clone(),
            says: quiet(when_of(commit.timestamp_secs, seen.now)),
            keeps_room: true,
            ..ListLine::default()
        };
        Made::new(Entry::Commit(commit.hash.clone()), line)
    }));
    if has_older {
        let line = ListLine {
            sign: Some(LineSign::Icon(Icon::ARROW_DOWN, Ink::default())),
            name: if is_searched { "Search Older Commits Too" } else { "Show Older Commits" }.to_owned(),
            says: if graph.loading { quiet("...") } else { Vec::new() },
            is_quiet: true,
            ..ListLine::default()
        };
        out.push(Made::new(Entry::Older, line));
    }
}

fn when_of(seconds: i64, now: NaiveDateTime) -> String {
    local_time(seconds).map(|at| when(at, now)).unwrap_or_default()
}

/// The day and the time, for a closer look.
pub(super) fn date(seconds: i64) -> String {
    local_time(seconds).map(|at| at.format("%-d %B %Y, %H:%M").to_string()).unwrap_or_default()
}

/// What a press on a line does. Heads fold, which is up to the panel.
pub(super) fn opened(vcs: &SourceControl, entry: &Entry) -> Option<SourceControlAction> {
    let repo = active(vcs)?.root.clone();
    Some(match entry {
        Entry::Head(_) | Entry::Story(_) | Entry::Older => return None,
        Entry::Repository(root) => SourceControlAction::SelectRepository { repo: root.clone() },
        Entry::File(SectionKind::Conflicts, path) => SourceControlAction::OpenMerge { repo, path: path.clone() },
        Entry::File(kind, path) => SourceControlAction::OpenDiff { repo, path: path.clone(), staged: *kind == SectionKind::Staged },
        Entry::Stash(index) => SourceControlAction::StashShow { repo, index: *index },
        Entry::Commit(hash) | Entry::Brought(hash) => SourceControlAction::ShowCommit { repo, hash: hash.clone() },
    })
}

/// What an icon of a line does. Staging a suggestion fills the message too, which is up to the panel.
pub(super) fn done(vcs: &SourceControl, stories: &[CommitStory], entry: &Entry, tool: Tool) -> Option<SourceControlAction> {
    let repository = active(vcs)?;
    let repo = repository.root.clone();
    let paths = || match entry {
        Entry::File(_, path) => vec![path.clone()],
        Entry::Head(Part::Files(kind)) => {
            let files = files_of(repository, *kind).into_iter();
            let taken = files.filter(|(_, state)| tool != Tool::Discard || state.can_go_back());
            taken.map(|(path, _)| path.to_path_buf()).collect()
        }
        Entry::Story(at) => stories.get(*at).map(|story| story.paths.clone()).unwrap_or_default(),
        _ => Vec::new(),
    };
    let stash = match entry {
        Entry::Stash(index) => Some(*index),
        _ => None,
    };
    Some(match tool {
        Tool::Open | Tool::Resolve => {
            let Entry::File(_, path) = entry else { return None };
            let path = path.clone();
            if tool == Tool::Open { SourceControlAction::OpenFile { path } } else { SourceControlAction::OpenMerge { repo, path } }
        }
        Tool::Discard => SourceControlAction::Discard { repo, paths: paths() },
        Tool::Stage => SourceControlAction::Stage { repo, paths: paths() },
        Tool::Unstage => SourceControlAction::Unstage { repo, paths: paths() },
        Tool::Stash => {
            let message = vcs.commit_draft_for(&repo).trim();
            let message = (!message.is_empty()).then(|| message.to_owned());
            SourceControlAction::StashPush { repo, message, include_untracked: false }
        }
        Tool::Apply => SourceControlAction::StashApply { repo, index: stash? },
        Tool::Pop => SourceControlAction::StashPop { repo, index: stash? },
        Tool::Drop => SourceControlAction::StashDrop { repo, index: stash? },
    })
}

/// What is known of a commit that the panel shows.
pub(super) fn commit<'a>(vcs: &'a SourceControl, hash: &str) -> Option<&'a GitGraphCommit> {
    let brought = active(vcs).and_then(|repository| repository.merge_commits.as_ref());
    let brought = brought.into_iter().flat_map(|commits| commits.mine.iter().chain(&commits.theirs));
    let by_hash = vcs.graph().by_hash.iter().flat_map(|(_, commits)| commits);
    vcs.graph().rows.iter().map(|row| &row.commit).chain(brought).chain(by_hash).find(|commit| commit.hash == hash)
}

/// What the right button offers for a line.
pub(super) fn menu(vcs: &SourceControl, stories: &[CommitStory], made: &Made) -> Vec<ContextMenuItem> {
    let Some(repository) = active(vcs) else { return Vec::new() };
    let repo = &repository.root;
    if let Entry::Commit(hash) | Entry::Brought(hash) = &made.entry {
        return commit(vcs, hash).map(|commit| commit_row_menu(repo, commit)).unwrap_or_default();
    }
    let item = |label: &str, icon: &'static str, action| ContextMenuItem {
        label: label.to_owned(),
        icon,
        destructive: matches!(action, SourceControlAction::Discard { .. } | SourceControlAction::StashDrop { .. }),
        checked: false,
        separator_before: false,
        action,
    };
    let mut items = Vec::new();
    match (&made.entry, opened(vcs, &made.entry)) {
        (Entry::Repository(root), Some(show)) => {
            items.push(item("Show This Repository", "repo", show));
            items.push(item("Refresh", "refresh", SourceControlAction::Refresh { repo: root.clone() }));
        }
        (Entry::File(SectionKind::Staged | SectionKind::Changes, _), Some(open)) => items.push(item("Open the Changes", "diff", open)),
        (Entry::Stash(_), Some(open)) => items.push(item("Show the Changes", "diff", open)),
        _ => {}
    }
    let is_all = matches!(made.entry, Entry::Head(_));
    for &tool in &made.tools {
        let Some(action) = done(vcs, stories, &made.entry, tool) else { continue };
        let icon = match tool {
            Tool::Open => "go-to-file",
            Tool::Resolve => "git-merge",
            Tool::Discard => "discard",
            Tool::Stage => "add",
            Tool::Unstage => "remove",
            Tool::Stash | Tool::Apply => "git-stash",
            Tool::Pop => "git-stash-pop",
            Tool::Drop => "trash",
        };
        let mut new = item(tool.tip(is_all), icon, action);
        new.separator_before = new.destructive && !items.is_empty();
        items.push(new);
    }
    items
}

#[cfg(test)]
mod tests {
    use horizon_ui::theme::contrast_ratio;

    use super::*;

    #[test]
    fn the_lines_of_the_history_are_seen_in_every_theme() {
        // What is drawn and not read needs this much by the rules.
        const SEEN: f32 = 3.0;
        for (key, _) in crate::theme::AVAILABLE_THEMES {
            let theme = crate::theme::Theme::by_name(key).expect("a shipped theme loads");
            let ui = theme.ui_theme();
            for index in 0..6 {
                let ratio = contrast_ratio(ui.ink_by(lane_ink(index)).with_alpha(1.0), ui.panel().with_alpha(1.0));
                assert!(ratio >= SEEN, "{key}, line {index}: {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn a_label_says_what_it_is_by_its_color() {
        let ink = |said: &str| label(said, 0, "mine");
        assert_eq!(ink("main"), Some(("main".to_owned(), lane_ink(0))));
        assert_eq!(ink("origin/main"), Some(("origin/main".to_owned(), Ink::Tone(Tone::Success))));
        assert_eq!(ink("mine/main"), Some(("mine/main".to_owned(), Ink::Tone(Tone::Success))));
        assert_eq!(ink("sounds/gate"), Some(("sounds/gate".to_owned(), lane_ink(0))), "a branch may have such a name too");
        assert_eq!(ink("tag: 0.1"), Some(("0.1".to_owned(), Ink::Kind(Family::Script))));
        assert_eq!(ink("HEAD"), Some(("HEAD".to_owned(), Ink::Tone(Tone::Accent))));
        assert_eq!(ink("origin/HEAD"), None);
    }
}
