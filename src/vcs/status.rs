//! Git status, branches, tags, history models, parsers, and workspace repository discovery.
//!
//! Direct Rust port of C# `Hex.Core.Git.{GitStatus, GitBranch, GitTag, GitLogCommit, GitCommitOfFile}`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// What Git thinks of a file, ordered weakest to strongest so folders inherit the strongest change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GitChange {
    #[default]
    None,
    Ignored,
    Untracked,
    Added,
    Renamed,
    Modified,
    Deleted,
    Conflicted,
}

impl GitChange {
    /// VS Code-style single-letter badge (`M`, `A`, `D`, `R`, `U`, `C`, `I`).
    #[must_use]
    pub const fn letter(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Conflicted => "C",
            Self::Ignored => "I",
            Self::None => "",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Modified => "Modified",
            Self::Added => "Added",
            Self::Deleted => "Deleted",
            Self::Renamed => "Renamed",
            Self::Untracked => "Untracked",
            Self::Conflicted => "Conflict",
            Self::Ignored => "Ignored",
            Self::None => "",
        }
    }
}

/// Flags describing a submodule or a nested standalone repository.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GitSubmodule(u8);

impl GitSubmodule {
    pub const NONE: Self = Self(0);
    pub const MODULE: Self = Self(1);
    pub const COMMITS: Self = Self(2);
    pub const MODIFIED: Self = Self(4);
    pub const UNTRACKED: Self = Self(8);
    pub const NESTED: Self = Self(16);

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// State of a single file (or submodule/nested repo) inside a [`GitStatus`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitFileState {
    pub change: GitChange,
    pub staged: bool,
    pub unstaged: bool,
    /// Original full path when renamed or copied.
    pub from: Option<PathBuf>,
    pub submodule: GitSubmodule,
    /// How many lines came and went since the last commit. `None` for a new file and for one that isn't text.
    pub lines: Option<[usize; 2]>,
    /// The same for a file with staged and other changes, once for what is staged and once for the rest.
    pub sides: Option<[[usize; 2]; 2]>,
}

/// Which two versions of the files `git diff --numstat` has compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Compared {
    CommitAndFiles,
    CommitAndStaged,
    StagedAndFiles,
}

impl GitFileState {
    #[must_use]
    pub const fn is_repository(&self) -> bool {
        !self.submodule.is_empty()
    }

    #[must_use]
    pub const fn letter(&self) -> &'static str {
        self.change.letter()
    }

    /// Whether git has something that the file can go back to. It has nothing for one that is only there.
    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.change != GitChange::Untracked
    }

    /// How many lines came and went in what is staged, or in the rest.
    #[must_use]
    pub fn lines_of(&self, staged: bool) -> Option<[usize; 2]> {
        self.sides.map_or(self.lines, |sides| Some(sides[usize::from(!staged)]))
    }
}

/// Snapshot of a repository from `git status --porcelain=v2 -z --branch`.
#[derive(Clone, Debug)]
pub struct GitStatus {
    pub root: PathBuf,
    /// Active branch name, or `None` when HEAD is detached.
    pub branch: Option<String>,
    /// Full HEAD commit hash, or `None` in an unborn repository.
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Changed entries keyed by normalized path key (lowercase on Windows).
    pub files: HashMap<String, (PathBuf, GitFileState)>,
    ignored_folders: Vec<String>,
    folder_changes: HashMap<String, GitChange>,
    /// How many of the files are changed. The status bar asks for it at every step of the caret.
    changed: usize,
}

impl GitStatus {
    /// Creates an empty status snapshot for `root`.
    #[must_use]
    pub fn empty(root: impl Into<PathBuf>) -> Self {
        Self {
            root: trim_trailing_sep(normalize_abs(root.into())),
            branch: None,
            commit: None,
            upstream: None,
            ahead: 0,
            behind: 0,
            files: HashMap::new(),
            ignored_folders: Vec::new(),
            folder_changes: HashMap::new(),
            changed: 0,
        }
    }

    /// Parses `git status --porcelain=v2 -z --branch` (or porcelain v1 fallback).
    #[must_use]
    pub fn parse(root: &Path, porcelain: &str) -> Self {
        let root = trim_trailing_sep(normalize_abs(root.to_path_buf()));
        let mut branch = None;
        let mut commit = None;
        let mut upstream = None;
        let mut ahead = 0u32;
        let mut behind = 0u32;
        let mut files: HashMap<String, (PathBuf, GitFileState)> =
            HashMap::with_capacity((porcelain.len() / 64).min(4096));
        let mut ignored_folders = Vec::new();

        let nul_delimited = porcelain.contains('\0');
        let mut pos = 0usize;
        let bytes = porcelain.as_bytes();
        while pos < bytes.len() {
            let record = if nul_delimited {
                next_record(porcelain, &mut pos, '\0')
            } else {
                next_record(porcelain, &mut pos, '\n').trim_end_matches('\r')
            };
            if record.len() < 2 {
                continue;
            }
            let rbytes = record.as_bytes();

            // Porcelain v2 always has a space at byte index 1.
            if rbytes[1] == b' ' {
                match rbytes[0] {
                    b'#' => {
                        read_v2_header(
                            record,
                            &mut branch,
                            &mut commit,
                            &mut upstream,
                            &mut ahead,
                            &mut behind,
                        );
                        continue;
                    }
                    // 1 XY sub mH mI mW hH hI path
                    b'1' => {
                        if let Some(rel) = field_after(record, 8) {
                            let path = resolve_entry_path(&root, rel, nul_delimited);
                            let mut state = tracked_state(
                                rbytes.get(2).copied().unwrap_or(b'.') as char,
                                rbytes.get(3).copied().unwrap_or(b'.') as char,
                                None,
                            );
                            state.submodule = parse_submodule(rbytes);
                            files.insert(path_key(&path), (path, state));
                        }
                        continue;
                    }
                    // 2 XY sub mH mI mW hH hI Xscore path\0from
                    b'2' => {
                        if let Some(mut rel) = field_after(record, 9) {
                            let from = if nul_delimited {
                                if pos < bytes.len() {
                                    let old_raw = next_record(porcelain, &mut pos, '\0');
                                    Some(resolve_entry_path(&root, old_raw, true))
                                } else {
                                    None
                                }
                            } else if let Some(tab) = rel.find('\t') {
                                let old_raw = &rel[tab + 1..];
                                rel = &rel[..tab];
                                Some(resolve_entry_path(&root, old_raw, false))
                            } else {
                                None
                            };
                            let path = resolve_entry_path(&root, rel, nul_delimited);
                            let mut state = tracked_state(
                                rbytes.get(2).copied().unwrap_or(b'.') as char,
                                rbytes.get(3).copied().unwrap_or(b'.') as char,
                                from,
                            );
                            state.submodule = parse_submodule(rbytes);
                            files.insert(path_key(&path), (path, state));
                        }
                        continue;
                    }
                    // u XY sub m1 m2 m3 mW h1 h2 h3 path
                    b'u' => {
                        if let Some(rel) = field_after(record, 10) {
                            let path = resolve_entry_path(&root, rel, nul_delimited);
                            let state = GitFileState {
                                change: GitChange::Conflicted,
                                staged: false,
                                unstaged: true,
                                from: None,
                                submodule: parse_submodule(rbytes),
                                lines: None,
                                sides: None,
                            };
                            files.insert(path_key(&path), (path, state));
                        }
                        continue;
                    }
                    b'?' => {
                        add_untracked(&root, &record[2..], nul_delimited, &mut files);
                        continue;
                    }
                    b'!' => {
                        add_ignored(
                            &root,
                            &record[2..],
                            nul_delimited,
                            &mut files,
                            &mut ignored_folders,
                        );
                        continue;
                    }
                    _ => {}
                }
            }

            // Porcelain v1 fallback: "XY path" or "## branch...upstream [ahead N, behind M]"
            if rbytes.len() >= 4 && rbytes[2] == b' ' {
                let x = rbytes[0] as char;
                let y = rbytes[1] as char;
                let payload = &record[3..];
                if x == '#' && y == '#' {
                    read_v1_branch_header(
                        payload,
                        &mut branch,
                        &mut upstream,
                        &mut ahead,
                        &mut behind,
                    );
                } else if x == '?' && y == '?' {
                    add_untracked(&root, payload, nul_delimited, &mut files);
                } else if x == '!' && y == '!' {
                    add_ignored(
                        &root,
                        payload,
                        nul_delimited,
                        &mut files,
                        &mut ignored_folders,
                    );
                } else if is_v1_conflict(x, y) {
                    let path = resolve_entry_path(&root, payload, nul_delimited);
                    let state = GitFileState {
                        change: GitChange::Conflicted,
                        staged: false,
                        unstaged: true,
                        from: None,
                        submodule: GitSubmodule::NONE,
                        lines: None,
                        sides: None,
                    };
                    files.insert(path_key(&path), (path, state));
                } else {
                    let mut target = payload;
                    let mut from = None;
                    if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
                        if nul_delimited {
                            if pos < bytes.len() {
                                let old_raw = next_record(porcelain, &mut pos, '\0');
                                from = Some(resolve_entry_path(&root, old_raw, true));
                            }
                        } else if let Some((old_raw, new_raw)) = split_v1_rename(payload) {
                            from = Some(resolve_entry_path(&root, old_raw, false));
                            target = new_raw;
                        }
                    }
                    let path = resolve_entry_path(&root, target, nul_delimited);
                    let state = tracked_state(
                        if x == ' ' { '.' } else { x },
                        if y == ' ' { '.' } else { y },
                        from,
                    );
                    files.insert(path_key(&path), (path, state));
                }
            }
        }

        let mut status = Self {
            root,
            branch,
            commit,
            upstream,
            ahead,
            behind,
            files,
            ignored_folders,
            folder_changes: HashMap::new(),
            changed: 0,
        };
        status.compute_folder_changes();
        status
    }

    /// Applies coalesced file-status deltas from a background VCS worker without re-parsing the
    /// entire repository porcelain output. Passing `GitChange::None` removes the entry.
    pub fn apply_file_deltas(&mut self, deltas: impl IntoIterator<Item = (PathBuf, GitFileState)>) {
        let mut changed = false;
        for (raw_path, state) in deltas {
            let path = normalize_abs(raw_path);
            let key = path_key(&path);
            if state.change == GitChange::None {
                changed |= self.files.remove(&key).is_some();
            } else {
                self.files.insert(key, (path, state));
                changed = true;
            }
        }
        if changed {
            self.folder_changes.clear();
            self.compute_folder_changes();
        }
    }

    /// Returns the state of `path` (`GitChange::None` when clean).
    #[must_use]
    pub fn state_of(&self, path: &Path) -> GitFileState {
        let full = normalize_abs(path.to_path_buf());
        let key = path_key(&full);
        if let Some((_, state)) = self.files.get(&key) {
            return state.clone();
        }
        if self.is_under_ignored_folder(&key) {
            return GitFileState {
                change: GitChange::Ignored,
                staged: false,
                unstaged: false,
                from: None,
                submodule: GitSubmodule::NONE,
                lines: None,
                sides: None,
            };
        }
        GitFileState::default()
    }

    /// Strongest change of any file inside `folder` (or `Ignored` for an ignored folder).
    #[must_use]
    pub fn folder_change(&self, folder: &Path) -> GitChange {
        let full = trim_trailing_sep(normalize_abs(folder.to_path_buf()));
        let key = path_key(&full);
        if let Some(&change) = self.folder_changes.get(&key) {
            return change;
        }
        if self.is_under_ignored_folder(&key)
            || self
                .ignored_folders
                .iter()
                .any(|ignored| ignored.len() == key.len() + 1 && ignored.starts_with(key.as_str()))
        {
            return GitChange::Ignored;
        }
        GitChange::None
    }

    /// Whether lines that came or went can be counted: a file that the last commit has is another one now.
    pub(super) fn has_changed_lines(&self) -> bool {
        let is_known = |state: &GitFileState| !matches!(state.change, GitChange::Untracked | GitChange::Ignored | GitChange::None);
        self.commit.is_some() && self.files.values().any(|(_, state)| is_known(state))
    }

    /// Whether a file has staged changes and others too, so that what is counted since the commit is the sum of both.
    pub(super) fn has_two_sides(&self) -> bool {
        self.files.values().any(|(_, state)| state.staged && state.unstaged)
    }

    /// Takes the lines from `git diff --numstat -z`.
    pub(super) fn count_lines(&mut self, numstat: &str, compared: Compared) {
        let mut records = numstat.split('\0');
        while let Some(record) = records.next() {
            let mut parts = record.splitn(3, '\t');
            let (Some(came), Some(went), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
            // One that was renamed has its two names behind it, the old one first.
            let path = if path.is_empty() { records.nth(1) } else { Some(path) };
            let (Some(path), Ok(came), Ok(went)) = (path, came.parse(), went.parse()) else { continue };
            let path = resolve_entry_path(&self.root, path, true);
            if let Some((_, state)) = self.files.get_mut(&path_key(&path)).filter(|(_, state)| !state.is_repository()) {
                let lines = [came, went];
                match compared {
                    Compared::CommitAndFiles => state.lines = Some(lines),
                    Compared::CommitAndStaged if state.unstaged => state.sides.get_or_insert_default()[0] = lines,
                    Compared::StagedAndFiles if state.staged => state.sides.get_or_insert_default()[1] = lines,
                    Compared::CommitAndStaged | Compared::StagedAndFiles => {}
                }
            }
        }
    }

    /// Display branch label matching C# `HexGit.BranchName`.
    #[must_use]
    pub fn branch_display(&self) -> String {
        if let Some(branch) = &self.branch {
            return branch.clone();
        }
        if let Some(commit) = &self.commit {
            let short_len = commit.len().min(8);
            return format!("HEAD ({})", &commit[..short_len]);
        }
        "HEAD".to_owned()
    }

    fn is_under_ignored_folder(&self, key: &str) -> bool {
        self.ignored_folders
            .iter()
            .any(|folder| key.starts_with(folder.as_str()))
    }

    /// How many files are changed, staged or not.
    #[must_use]
    pub fn changed_files(&self) -> usize {
        self.changed
    }

    fn compute_folder_changes(&mut self) {
        let root_len = path_key(&self.root).len();
        self.changed = 0;
        for (path, state) in self.files.values() {
            if matches!(state.change, GitChange::Ignored | GitChange::None) {
                continue;
            }
            self.changed += 1;
            let mut folder = if state.is_repository() {
                Some(path.as_path())
            } else {
                path.parent()
            };
            while let Some(dir) = folder {
                let key = path_key(dir);
                if key.len() < root_len {
                    break;
                }
                let entry = self.folder_changes.entry(key).or_insert(GitChange::None);
                if *entry >= state.change {
                    break;
                }
                *entry = state.change;
                folder = dir.parent();
            }
        }
    }
}

/// Branch metadata parsed from `git for-each-ref`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitBranch {
    pub name: String,
    /// The name for a command that takes any commit. Of a branch and a tag with the same name git would take the tag.
    pub as_commit: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    pub when: String,
    pub subject: String,
}

impl GitBranch {
    /// Parses NUL-separated `for-each-ref` lines, ordering current branch first, then local, then remote. A list can have
    /// tags between them.
    #[must_use]
    pub fn parse_list(output: &str) -> Vec<Self> {
        let mut current = Vec::new();
        let mut local = Vec::new();
        let mut remote = Vec::new();
        for raw_line in output.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\0');
            let (Some(head), Some(refname), Some(short), Some(upstream), Some(when), Some(subject)) = (
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
            ) else {
                continue;
            };
            if refname.ends_with("/HEAD") || refname.starts_with(TAGS) {
                continue;
            }
            let is_remote = refname.starts_with("refs/remotes/");
            let is_current = head == "*";
            let name = ["refs/heads/", "refs/remotes/"].iter().find_map(|before| refname.strip_prefix(before));
            let branch = Self {
                name: name.unwrap_or(short).to_owned(),
                as_commit: short.to_owned(),
                remote: is_remote,
                current: is_current,
                upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
                when: when.to_owned(),
                subject: subject.to_owned(),
            };
            if is_current {
                current.push(branch);
            } else if is_remote {
                remote.push(branch);
            } else {
                local.push(branch);
            }
        }
        current.extend(local);
        current.extend(remote);
        current
    }
}

const TAGS: &str = "refs/tags/";

/// Tag metadata parsed from `git for-each-ref refs/tags`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitTag {
    pub name: String,
    pub when: String,
    pub subject: String,
}

impl GitTag {
    /// The tags in a list that can have branches between them.
    #[must_use]
    pub fn parse_list(output: &str) -> Vec<Self> {
        let mut tags = Vec::new();
        for raw_line in output.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\0').collect();
            let [_, refname, _, _, when, subject] = parts[..] else { continue };
            let Some(name) = refname.strip_prefix(TAGS) else { continue };
            tags.push(Self {
                name: name.to_owned(),
                when: when.to_owned(),
                subject: subject.to_owned(),
            });
        }
        tags
    }
}

/// Commit entry from `git log --format=%H%x00%an%x00%at%x00%s`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLogCommit {
    pub hash: String,
    pub author: String,
    pub timestamp_secs: i64,
    pub subject: String,
}

impl GitLogCommit {
    #[must_use]
    pub fn short_hash(&self) -> &str {
        let end = self.hash.len().min(8);
        &self.hash[..end]
    }

    #[must_use]
    pub fn parse_list(output: &str) -> Vec<Self> {
        let mut commits = Vec::new();
        for raw_line in output.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\0');
            let (Some(hash), Some(author), Some(time), Some(subject)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let timestamp_secs = time.parse::<i64>().unwrap_or(0);
            commits.push(Self {
                hash: hash.to_owned(),
                author: author.to_owned(),
                timestamp_secs,
                subject: subject.to_owned(),
            });
        }
        commits
    }
}

/// Commit entry touching a specific file (followed across renames).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommitOfFile {
    pub hash: String,
    pub author: String,
    pub timestamp_secs: i64,
    pub subject: String,
    /// Repository-relative path the file had in that commit.
    pub path: String,
}

impl GitCommitOfFile {
    #[must_use]
    pub fn short_hash(&self) -> &str {
        let end = self.hash.len().min(8);
        &self.hash[..end]
    }

    #[must_use]
    pub fn parse_list(output: &str) -> Vec<Self> {
        let mut commits = Vec::new();
        for record in output.split('\u{0001}') {
            let mut lines = record.lines().filter(|line| !line.trim().is_empty());
            let (Some(header), Some(file_line)) = (lines.next(), lines.next()) else {
                continue;
            };
            let mut parts = header.split('\0');
            let (Some(hash), Some(author), Some(time), Some(subject)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            commits.push(Self {
                hash: hash.to_owned(),
                author: author.to_owned(),
                timestamp_secs: time.parse::<i64>().unwrap_or(0),
                subject: subject.to_owned(),
                path: file_line.trim().to_owned(),
            });
        }
        commits
    }
}

/// Walks upward from `path` looking for a `.git` directory or file (worktree/submodule).
/// Pure filesystem metadata check — never invokes `git`.
#[must_use]
pub fn find_repository_root(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() {
        normalize_abs(path.to_path_buf())
    } else {
        normalize_abs(path.parent()?.to_path_buf())
    };
    let mut current = Some(start.as_path());
    while let Some(dir) = current {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() || dot_git.is_file() {
            return Some(trim_trailing_sep(dir.to_path_buf()));
        }
        current = dir.parent();
    }
    None
}

/// Discovers unique repository roots from a list of workspace folders or open file paths.
///
/// Walks upward from each path (handling subdirectories, git worktrees, and submodules whose
/// `.git` is a file). When a workspace folder itself is not inside a repository (for example a
/// multi-repo container folder), inspects its direct child directories one level deep.
#[must_use]
pub fn discover_repositories(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut roots = Vec::new();
    for path in paths {
        if let Some(root) = find_repository_root(path) {
            if seen.insert(path_key(&root)) {
                roots.push(root);
            }
        } else if path.is_dir()
            && let Ok(entries) = std::fs::read_dir(path)
        {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() || ft.is_symlink() {
                    continue;
                }
                let name = entry.file_name();
                let name_s = name.to_string_lossy();
                if name_s.starts_with('.')
                    || name_s.eq_ignore_ascii_case("target")
                    || name_s.eq_ignore_ascii_case("node_modules")
                    || name_s.eq_ignore_ascii_case("bin")
                    || name_s.eq_ignore_ascii_case("obj")
                {
                    continue;
                }
                let child = entry.path();
                let dot_git = child.join(".git");
                if dot_git.is_dir() || dot_git.is_file() {
                    let root = trim_trailing_sep(normalize_abs(child));
                    if seen.insert(path_key(&root)) {
                        roots.push(root);
                    }
                }
            }
        }
    }
    roots
}

/// Returns the index of the nearest containing repository root in `roots`, if any.
#[must_use]
pub fn inside_of(repo: &Path, roots: &[PathBuf]) -> Option<usize> {
    let target = path_key(&trim_trailing_sep(normalize_abs(repo.to_path_buf())));
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let mut best: Option<(usize, usize)> = None;
    for (idx, candidate) in roots.iter().enumerate() {
        let cand_key = path_key(&trim_trailing_sep(normalize_abs(candidate.clone())));
        if cand_key == target {
            continue;
        }
        let is_under = target.starts_with(cand_key.as_str())
            && target
                .as_bytes()
                .get(cand_key.len())
                .is_some_and(|&b| b == sep as u8 || b == b'/');
        if is_under && best.is_none_or(|(_, best_len)| cand_key.len() > best_len) {
            best = Some((idx, cand_key.len()));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Normalizes a path to an absolute lexical form with host separators.
#[must_use]
pub fn normalize_abs(path: PathBuf) -> PathBuf {
    let joined = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Returns a stable comparison key for paths (case-insensitive with `/` normalization on Windows).
#[must_use]
pub fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    let trimmed = s.trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        trimmed.replace('/', "\\").to_ascii_lowercase()
    } else {
        trimmed.to_owned()
    }
}

/// Computes a repository-relative forward-slash path for `git` CLI arguments.
#[must_use]
pub fn repo_relative(root: &Path, path: &Path) -> String {
    let root_norm = trim_trailing_sep(normalize_abs(root.to_path_buf()));
    let path_norm = normalize_abs(path.to_path_buf());
    path_norm
        .strip_prefix(&root_norm)
        .unwrap_or(&path_norm)
        .to_string_lossy()
        .replace('\\', "/")
}

fn trim_trailing_sep(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    let trimmed = s.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || (cfg!(windows) && trimmed.ends_with(':')) {
        path
    } else {
        PathBuf::from(trimmed)
    }
}

fn next_record<'a>(input: &'a str, pos: &mut usize, delimiter: char) -> &'a str {
    let rest = &input[*pos..];
    match rest.find(delimiter) {
        Some(idx) => {
            *pos += idx + delimiter.len_utf8();
            &rest[..idx]
        }
        None => {
            *pos = input.len();
            rest
        }
    }
}

fn field_after(record: &str, skip_spaces: usize) -> Option<&str> {
    let mut at = 0usize;
    for _ in 0..skip_spaces {
        let next = record[at..].find(' ')?;
        at += next + 1;
    }
    Some(&record[at..])
}

fn read_v2_header(
    record: &str,
    branch: &mut Option<String>,
    commit: &mut Option<String>,
    upstream: &mut Option<String>,
    ahead: &mut u32,
    behind: &mut u32,
) {
    let body = match record.get(2..) {
        Some(b) if !b.is_empty() => b,
        _ => return,
    };
    let Some(space) = body.find(' ') else {
        return;
    };
    let key = &body[..space];
    let rest = &body[space + 1..];
    let mut tokens = rest.split_ascii_whitespace();
    let Some(first) = tokens.next() else {
        return;
    };
    match key {
        "branch.oid" => {
            *commit = (first != "(initial)").then(|| first.to_owned());
        }
        "branch.head" => {
            *branch = (first != "(detached)").then(|| first.to_owned());
        }
        "branch.upstream" => {
            *upstream = Some(first.to_owned());
        }
        "branch.ab" => {
            if let Some(second) = tokens.next() {
                *ahead = first.trim_start_matches('+').parse::<u32>().unwrap_or(0);
                *behind = second.trim_start_matches('-').parse::<u32>().unwrap_or(0);
            }
        }
        _ => {}
    }
}

fn read_v1_branch_header(
    header: &str,
    branch: &mut Option<String>,
    upstream: &mut Option<String>,
    ahead: &mut u32,
    behind: &mut u32,
) {
    if header.starts_with("HEAD (no branch)") {
        return;
    }
    if let Some(b) = header
        .strip_prefix("No commits yet on ")
        .or_else(|| header.strip_prefix("Initial commit on "))
    {
        *branch = Some(b.to_owned());
        return;
    }
    let Some(dots) = header.find("...") else {
        *branch = Some(header.to_owned());
        return;
    };
    *branch = Some(header[..dots].to_owned());
    let rest = &header[dots + 3..];
    let Some(bracket) = rest.find(" [") else {
        *upstream = Some(rest.to_owned());
        return;
    };
    *upstream = Some(rest[..bracket].to_owned());
    let info = rest[bracket + 2..].split(']').next().unwrap_or("");
    for part in info.split(',').map(str::trim) {
        if let Some(n) = part.strip_prefix("ahead ") {
            *ahead = n.parse::<u32>().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            *behind = n.parse::<u32>().unwrap_or(0);
        }
    }
}

fn add_untracked(
    root: &Path,
    raw: &str,
    nul_delimited: bool,
    files: &mut HashMap<String, (PathBuf, GitFileState)>,
) {
    if raw.is_empty() {
        return;
    }
    let owned = if !nul_delimited && raw.starts_with('"') {
        std::borrow::Cow::Owned(unescape_quoted_path(raw))
    } else {
        std::borrow::Cow::Borrowed(raw)
    };
    let (clean, is_dir) = match owned.strip_suffix('/') {
        Some(dir) => (dir, true),
        None => (owned.as_ref(), false),
    };
    let path = join_repo_path(root, clean);
    let state = GitFileState {
        change: GitChange::Untracked,
        staged: false,
        unstaged: true,
        from: None,
        submodule: if is_dir {
            GitSubmodule::NESTED
        } else {
            GitSubmodule::NONE
        },
        lines: None,
        sides: None,
    };
    files.insert(path_key(&path), (path, state));
}

fn add_ignored(
    root: &Path,
    raw: &str,
    nul_delimited: bool,
    files: &mut HashMap<String, (PathBuf, GitFileState)>,
    ignored_folders: &mut Vec<String>,
) {
    if raw.is_empty() {
        return;
    }
    let owned = if !nul_delimited && raw.starts_with('"') {
        std::borrow::Cow::Owned(unescape_quoted_path(raw))
    } else {
        std::borrow::Cow::Borrowed(raw)
    };
    if let Some(dir) = owned.strip_suffix('/') {
        let mut key = path_key(&join_repo_path(root, dir));
        key.push(if cfg!(windows) { '\\' } else { '/' });
        ignored_folders.push(key);
    } else {
        let path = join_repo_path(root, owned.as_ref());
        files.insert(
            path_key(&path),
            (
                path,
                GitFileState {
                    change: GitChange::Ignored,
                    staged: false,
                    unstaged: false,
                    from: None,
                    submodule: GitSubmodule::NONE,
                    lines: None,
                    sides: None,
                },
            ),
        );
    }
}

fn resolve_entry_path(root: &Path, raw: &str, nul_delimited: bool) -> PathBuf {
    if !nul_delimited && raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        join_repo_path(root, &unescape_quoted_path(raw))
    } else {
        join_repo_path(root, raw)
    }
}

fn join_repo_path(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for segment in rel.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    path
}

fn tracked_state(index: char, tree: char, from: Option<PathBuf>) -> GitFileState {
    let which = if tree != '.' { tree } else { index };
    let mut change = match which {
        'A' => GitChange::Added,
        'D' => GitChange::Deleted,
        'R' | 'C' => GitChange::Renamed,
        _ => GitChange::Modified,
    };
    // Added in index and edited in worktree remains Added to users.
    if index == 'A' && tree == 'M' {
        change = GitChange::Added;
    }
    GitFileState {
        change,
        staged: index != '.',
        unstaged: tree != '.',
        from,
        submodule: GitSubmodule::NONE,
        lines: None,
        sides: None,
    }
}

fn parse_submodule(record: &[u8]) -> GitSubmodule {
    if record.len() < 9 || record[5] != b'S' {
        return GitSubmodule::NONE;
    }
    let mut sub = GitSubmodule::MODULE;
    if record[6] == b'C' {
        sub = sub.with(GitSubmodule::COMMITS);
    }
    if record[7] == b'M' {
        sub = sub.with(GitSubmodule::MODIFIED);
    }
    if record[8] == b'U' {
        sub = sub.with(GitSubmodule::UNTRACKED);
    }
    sub
}

fn is_v1_conflict(x: char, y: char) -> bool {
    x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D')
}

fn split_v1_rename(payload: &str) -> Option<(&str, &str)> {
    let bytes = payload.as_bytes();
    let mut in_quotes = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && in_quotes && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == b'"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes && bytes[i..].starts_with(b" -> ") {
            return Some((&payload[..i], &payload[i + 4..]));
        }
        i += 1;
    }
    None
}

/// Decodes a Git C-quoted path including UTF-8 octal byte escapes (e.g. `\303\251`).
#[must_use]
pub fn unescape_quoted_path(quoted: &str) -> String {
    let Some(inner) = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return quoted.to_owned();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            if (b'0'..=b'7').contains(&bytes[i])
                && i + 2 < bytes.len()
                && (b'0'..=b'7').contains(&bytes[i + 1])
                && (b'0'..=b'7').contains(&bytes[i + 2])
            {
                let value =
                    ((bytes[i] - b'0') << 6) | ((bytes[i + 1] - b'0') << 3) | (bytes[i + 2] - b'0');
                out.push(value);
                i += 3;
                continue;
            }
            let escaped = match bytes[i] {
                b'a' => 0x07,
                b'b' => 0x08,
                b'f' => 0x0C,
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'v' => 0x0B,
                b'\\' => b'\\',
                b'"' => b'"',
                other => other,
            };
            out.push(escaped);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_file_deltas_updates_and_clears_folder_changes() {
        let root = PathBuf::from(if cfg!(windows) { r"C:\repo" } else { "/repo" });
        let mut status = GitStatus::empty(&root);
        let file = root.join("src").join("main.rs");
        status.apply_file_deltas([(
            file.clone(),
            GitFileState {
                change: GitChange::Modified,
                staged: false,
                unstaged: true,
                from: None,
                submodule: GitSubmodule::NONE,
                lines: None,
                sides: None,
            },
        )]);
        assert_eq!(status.state_of(&file).change, GitChange::Modified);
        assert_eq!(status.folder_change(&root.join("src")), GitChange::Modified);

        status.apply_file_deltas([(file.clone(), GitFileState::default())]);
        assert_eq!(status.state_of(&file).change, GitChange::None);
        assert_eq!(status.folder_change(&root.join("src")), GitChange::None);
    }

    #[test]
    fn each_changed_file_says_how_many_lines_came_and_went() {
        let root = PathBuf::from(if cfg!(windows) { r"C:\repo" } else { "/repo" });
        let entry = |letters: &str, rest: &str| format!("1 {letters} N... 100644 100644 100644 aaaa bbbb {rest}\0");
        let said = [
            "# branch.oid 0123456789abcdef\0".to_owned(),
            entry(".M", "src/main.rs"),
            entry(".M", "sun.png"),
            "2 R. N... 100644 100644 100644 aaaa bbbb R90 src/new.rs\0src/old.rs\0".to_owned(),
            "? notes.txt\0".to_owned(),
        ];
        let mut status = GitStatus::parse(&root, &said.concat());
        assert!(status.has_changed_lines());
        status.count_lines("4\t1\tsrc/main.rs\0-\t-\tsun.png\06\t2\t\0src/old.rs\0src/new.rs\0", Compared::CommitAndFiles);
        let lines = |name: &str| status.state_of(&root.join(name)).lines;
        assert_eq!(lines("src/main.rs"), Some([4, 1]));
        assert_eq!(lines("src/new.rs"), Some([6, 2]));
        assert_eq!((lines("sun.png"), lines("notes.txt")), (None, None));
        // One that was staged and changed again has a count for each half, the others keep the one.
        let both = GitStatus::parse(&root, &[said[0].clone(), entry("MM", "src/main.rs"), entry("M.", "b.rs")].concat());
        let mut status = both;
        assert!(status.has_two_sides());
        status.count_lines("5\t1\tsrc/main.rs\02\t0\tb.rs\0", Compared::CommitAndFiles);
        status.count_lines("4\t1\tsrc/main.rs\02\t0\tb.rs\0", Compared::CommitAndStaged);
        status.count_lines("1\t0\tsrc/main.rs\0", Compared::StagedAndFiles);
        let halves = |name: &str| [true, false].map(|staged| status.state_of(&root.join(name)).lines_of(staged));
        assert_eq!(halves("src/main.rs"), [Some([4, 1]), Some([1, 0])]);
        assert_eq!(halves("b.rs"), [Some([2, 0]), Some([2, 0])]);
        // Nothing to count where there are only new files.
        let new = GitStatus::parse(&root, "# branch.oid 0123456789abcdef\0? notes.txt\0");
        assert!(!new.has_changed_lines());
    }
}
