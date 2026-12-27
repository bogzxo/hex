//! Local Git repository operations (port of C# `Hex.Core.Git.{GitRepository, GitCommits}`).
//!
//! All calls execute `git` synchronously through [`super::process`], which disables credential
//! prompts, editors, and optional index locks. Designed exclusively for background threads.
//! Fetch, pull and push run through the same prompt-free runner, so a remote that needs a
//! password fails with git's own words (plus a hint) instead of hanging on a prompt nobody sees.

use std::path::{Path, PathBuf};

use super::blame::{GitBlameLine, parse_blame_porcelain};
use super::diff::{DiffText, UnifiedDiff, parse_hunk_header};
use super::graph::{GIT_GRAPH_LOG_FORMAT, GitGraphRow, build_graph_layout, parse_graph_log};
use super::guard;
use super::line_staging::build_patch_for_line_range;
use super::merge::{
    DiskKind, DiskStamp, GitOperation, GitUnmergedFile, MergeModel, MergeRefusal,
    MergeRefusalKind, MergeSessionData, parse_unmerged_stages,
};
use super::process::{self, DEFAULT_TIMEOUT, NETWORK_TIMEOUT};
use super::stash::{GitStashEntry, STASH_LIST_FORMAT};
use super::trust::{self, AtHand};
use super::view::RefKind;
use super::status::{
    Compared, GitBranch, GitCommitOfFile, GitLogCommit, GitStatus, GitTag, find_repository_root,
    repo_relative,
};
use crate::editor::{TextEncoding, decode_bytes, detect_encoding, encode_text, legacy};
use crate::preview::is_picture_path;

/// What the two versions in a comparison hold when they aren't texts, `None` for one that the file isn't in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryVersions {
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

const MAX_PATHS_PER_CALL: usize = 200;
/// What [`GitBranch::parse_list`] and [`GitTag::parse_list`] read.
const REF_FORMAT: &str =
    "--format=%(HEAD)%00%(refname)%00%(refname:short)%00%(upstream:short)%00%(creatordate:relative)%00%(subject)";

/// How an error starts when changes were put into a stash and are still there. The stash's name follows.
pub const IN_THE_STASH: &str = "Your changes are in ";

/// `GIT_EDITOR` outranks `-c core.editor`, so work that would open an editor for a message git
/// already has (continue, rebase, cherry-pick, revert) says `true` there.
const EDITOR_ACCEPTS: [(&str, &str); 2] = [("GIT_EDITOR", "true"), ("GIT_SEQUENCE_EDITOR", "true")];

/// Which names of commits a list is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refs {
    Branches,
    Tags,
    All,
}

/// What a repository is in the middle of, and whether it has a remote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    pub operation: GitOperation,
    /// What git suggests for the commit that ends a merge, without its comments.
    pub merge_message: Option<String>,
    pub has_remote: bool,
}

/// Handle to a local Git repository root.
#[derive(Clone, Debug)]
pub struct GitRepository {
    root: PathBuf,
}

impl GitRepository {
    /// Wraps a known repository root without running `git`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Discovers the nearest containing repository root from `path` (`.git` dir or file).
    /// Performs filesystem metadata checks only; does not execute `git`.
    #[must_use]
    pub fn find(path: &Path) -> Option<Self> {
        if !process::is_enabled() {
            return None;
        }
        find_repository_root(path).map(Self::new)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.root.to_string_lossy().into_owned())
    }

    #[must_use]
    pub fn relative(&self, path: &Path) -> String {
        repo_relative(&self.root, path)
    }

    /// Reads repository status via `git status --porcelain=v2 -z --branch`, and how many lines came and went in each file.
    pub fn status(&self) -> Result<GitStatus, String> {
        let res = process::run(
            &self.root,
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--untracked-files=all",
                "--ignored=matching",
            ],
            None,
            DEFAULT_TIMEOUT,
        );
        if !res.ok() {
            return Err(res.said());
        }
        let mut status = GitStatus::parse(&self.root, &res.output);
        let has_two_sides = status.has_two_sides();
        if status.has_changed_lines() {
            // Without it the files are there all the same, only not how much is new in them.
            let mut count = |between: &[&str], compared| {
                let arguments = [&["diff", "--numstat", "-z", "-M", "--no-ext-diff", "--no-textconv"][..], between, &["--"]].concat();
                let counted = process::run(&self.root, &arguments, None, DEFAULT_TIMEOUT);
                if counted.ok() {
                    status.count_lines(&counted.output, compared);
                }
            };
            count(&["HEAD"], Compared::CommitAndFiles);
            if has_two_sides {
                count(&["--cached"], Compared::CommitAndStaged);
                count(&[], Compared::StagedAndFiles);
            }
        }
        Ok(status)
    }

    /// Reads the branches, the current one first, then local, then remote, and the tags, all with the newest first.
    /// What isn't asked for stays empty.
    pub fn refs(&self, which: Refs) -> Result<(Vec<GitBranch>, Vec<GitTag>), String> {
        // For a branch this date is the one of its commit.
        let mut arguments = vec!["for-each-ref", "--sort=-creatordate", REF_FORMAT];
        if which != Refs::Tags {
            arguments.extend(["refs/heads", "refs/remotes"]);
        }
        if which != Refs::Branches {
            arguments.push("refs/tags");
        }
        let res = process::run(&self.root, &arguments, None, DEFAULT_TIMEOUT);
        if res.ok() {
            Ok((GitBranch::parse_list(&res.output), GitTag::parse_list(&res.output)))
        } else {
            Err(res.said())
        }
    }

    /// Reads commit history for `revision` (defaults to `"HEAD"` when empty), up to `max_count`.
    pub fn log(&self, revision: &str, max_count: usize) -> Result<Vec<GitLogCommit>, String> {
        let rev = if revision.trim().is_empty() {
            "HEAD"
        } else {
            revision
        };
        process::validate_ref(rev)?;
        let limit = format!("--max-count={}", max_count.max(1));
        let res = process::run(
            &self.root,
            &["log", &limit, "--format=%H%x00%an%x00%at%x00%s", rev, "--"],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() {
            Ok(GitLogCommit::parse_list(&res.output))
        } else {
            Err(res.said())
        }
    }

    /// Reads commits that touched `path`, following renames.
    pub fn file_log(&self, path: &Path, max_count: usize) -> Result<Vec<GitCommitOfFile>, String> {
        let limit = format!("--max-count={}", max_count.max(1));
        let rel = self.relative(path);
        let res = process::run(
            &self.root,
            &[
                "log",
                "--follow",
                &limit,
                "--format=%x01%H%x00%an%x00%at%x00%s",
                "--name-only",
                "--",
                &rel,
            ],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() {
            Ok(GitCommitOfFile::parse_list(&res.output))
        } else {
            Err(res.said())
        }
    }

    /// Returns whether HEAD resolves to a commit (`false` in an unborn repository).
    #[must_use]
    pub fn has_commit(&self) -> bool {
        process::run(
            &self.root,
            &["rev-parse", "--verify", "--quiet", "HEAD"],
            None,
            DEFAULT_TIMEOUT,
        )
        .ok()
    }

    /// Counts files currently in unmerged conflict state.
    #[must_use]
    pub fn conflict_count(&self) -> usize {
        let res = process::run(
            &self.root,
            &["diff", "--name-only", "--diff-filter=U"],
            None,
            DEFAULT_TIMEOUT,
        );
        if !res.ok() {
            return 0;
        }
        res.output.lines().filter(|l| !l.trim().is_empty()).count()
    }

    /// Reads the staged index contents of `path`, or `None` if absent from the index.
    #[must_use]
    pub fn staged_content(&self, path: &Path) -> Option<String> {
        self.staged(path).map(|(text, _)| text)
    }

    fn staged(&self, path: &Path) -> Option<(String, TextEncoding)> {
        Some(self.text_of(&self.bytes_of(&format!(":{}", self.relative(path)))?, path))
    }

    /// What a version of a file holds, `None` when the file isn't in it.
    fn bytes_of(&self, spec: &str) -> Option<Vec<u8>> {
        process::run_bytes(&self.root, &["show", spec], DEFAULT_TIMEOUT).ok()
    }

    /// The text of a version of `path` and its encoding. One from before Unicode is the one the file in the folder has.
    fn text_of(&self, bytes: &[u8], path: &Path) -> (String, TextEncoding) {
        if (bytes.is_ascii() || (detect_encoding(bytes) == TextEncoding::Utf8 && std::str::from_utf8(bytes).is_err()))
            && let encoding @ TextEncoding::Legacy(old) = self.encoding_on_disk(path)
            && let Some(text) = legacy::decode(bytes, old)
        {
            return (text, encoding);
        }
        decode_or_guess(bytes, path)
    }

    fn on_disk(&self, path: &Path) -> Option<(String, TextEncoding)> {
        decode_bytes(&std::fs::read(path).ok()?, path).ok()
    }

    fn encoding_on_disk(&self, path: &Path) -> TextEncoding {
        self.on_disk(path).map_or(TextEncoding::Utf8, |(_, encoding)| encoding)
    }

    /// The encoding that lines need to get into the index, or into the file in the folder, and whether they end with
    /// `\r\n` there.
    fn form_to_write(&self, path: &Path, index: bool) -> (TextEncoding, bool) {
        let staged = if index { self.staged(path) } else { None };
        let there = staged.or_else(|| self.on_disk(path));
        there.map_or((TextEncoding::Utf8, false), |(text, encoding)| (encoding, text.contains("\r\n")))
    }

    /// Reads a unified diff for `path` (staged index vs HEAD when `staged`, else worktree vs index).
    pub fn diff_file(&self, path: &Path, staged: bool) -> Result<UnifiedDiff, String> {
        self.diff_raw(Some(path), staged, 3)
            .map(|raw| UnifiedDiff::parse(&raw))
    }

    /// Reads raw unified diff text for `path` (or the whole repo when `None`).
    pub fn diff_raw(
        &self,
        path: Option<&Path>,
        staged: bool,
        context: u32,
    ) -> Result<String, String> {
        let unified_arg = format!("--unified={}", context.min(20));
        let target = path.map(|p| self.relative(p));
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", &unified_arg];
        if staged {
            args.push("--cached");
        }
        args.push("--");
        args.push(target.as_deref().unwrap_or("."));
        let res = process::run(&self.root, &args, None, DEFAULT_TIMEOUT);
        if res.ok() {
            Ok(res.output)
        } else {
            Err(res.said())
        }
    }

    /// Runs `git blame --porcelain --contents - -- <path>` against the supplied buffer text.
    pub fn blame(&self, path: &Path, text: &str) -> Result<Vec<GitBlameLine>, String> {
        let rel = self.relative(path);
        // As the file has it, or every line with an umlaut or another line end would count as one that was just written.
        let (encoding, ends_with_return) = self.form_to_write(path, false);
        let text = if ends_with_return { &text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text };
        let bytes = encode_text(text, encoding).unwrap_or_else(|_| text.as_bytes().to_vec());
        let arguments = ["blame", "--porcelain", "--contents", "-", "--", &rel];
        let res = process::run_on(&self.root, &arguments, &bytes, DEFAULT_TIMEOUT);
        if res.ok() {
            Ok(parse_blame_porcelain(&res.output))
        } else {
            Err(res.said())
        }
    }

    /// Loads commit DAG graph rows across all branches (or `revision` when provided).
    pub fn graph(
        &self,
        max_count: usize,
        revision: Option<&str>,
    ) -> Result<Vec<GitGraphRow>, String> {
        if max_count == 0 {
            return Ok(Vec::new());
        }
        let rev = revision.map(str::trim).filter(|s| !s.is_empty());
        if let Some(r) = rev {
            process::validate_ref(r)?;
        }
        let limit = format!("--max-count={max_count}");
        let fmt = format!("--format={GIT_GRAPH_LOG_FORMAT}");
        let mut args = vec!["log", &limit, "--topo-order", "--decorate=short", &fmt];
        match rev {
            Some(rev) => args.push(rev),
            // A stash and the notes of commits are commits as well, but nobody made them as a part of the history.
            None => args.extend(["--exclude=refs/stash", "--exclude=refs/notes/*", "--all"]),
        }
        let res = process::run(&self.root, &args, None, DEFAULT_TIMEOUT);
        if res.ok() {
            Ok(build_graph_layout(parse_graph_log(&res.output)))
        } else {
            Err(res.said())
        }
    }

    /// Reads full commit details and patch for `hash`.
    pub fn show_commit(&self, hash: &str) -> Result<String, String> {
        process::validate_ref(hash)?;
        let res = process::run(
            &self.root,
            &[
                "show",
                "--stat",
                "--patch",
                "--no-color",
                "--format=%H%n%an <%ae>%n%ad%n%n%B",
                hash,
            ],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() {
            Ok(res.output)
        } else {
            Err(res.said())
        }
    }

    /// Lists stash entries newest first.
    pub fn stash_list(&self) -> Result<Vec<GitStashEntry>, String> {
        let fmt = format!("--format={STASH_LIST_FORMAT}");
        let res = process::run(&self.root, &["stash", "list", &fmt], None, DEFAULT_TIMEOUT);
        if res.ok() {
            Ok(GitStashEntry::parse_list(&res.output))
        } else {
            Err(res.said())
        }
    }

    /// Creates a stash. Returns `Ok(Some(msg))` when Git reports nothing to save, `Ok(None)` when created.
    pub fn stash_push(
        &self,
        message: Option<&str>,
        include_untracked: bool,
    ) -> Result<Option<String>, String> {
        let before = self.stash_list()?.len();
        let mut args = vec!["stash", "push"];
        if include_untracked {
            args.push("--include-untracked");
        }
        let trimmed = message.map(str::trim).filter(|s| !s.is_empty());
        if let Some(msg) = trimmed {
            args.push("-m");
            args.push(msg);
        }
        let res = process::run(&self.root, &args, None, DEFAULT_TIMEOUT);
        if !res.ok() {
            // A file that another program holds stops git after the stash is made, with a part of the files gone.
            if self.stash_list().is_ok_and(|now| now.len() > before) {
                return Err(format!("{IN_THE_STASH}stash@{{0}}, but git could not finish.\n\n{}", res.said()));
            }
            return Err(res.said());
        }
        if res.output.contains("No local changes to save") {
            Ok(Some(res.output.trim().to_owned()))
        } else {
            Ok(None)
        }
    }

    /// Applies `stash@{index}` while keeping it in the stash list.
    pub fn stash_apply(&self, index: usize) -> Result<(), String> {
        self.run_stash_verb("apply", index)
    }

    /// Pops `stash@{index}` (Git keeps it if conflicts prevent a clean apply).
    pub fn stash_pop(&self, index: usize) -> Result<(), String> {
        self.run_stash_verb("pop", index)
    }

    /// Brings the newest stash with this message back and drops it. If anything of it doesn't fit any more, all of it
    /// stays in the stash and the error names it.
    pub fn stash_bring_back(&self, message: &str) -> Result<(), String> {
        let entries = self.stash_list().map_err(|error| {
            format!("{IN_THE_STASH}stash@{{0}} \"{message}\", since git could not list the stashes.\n\n{error}")
        })?;
        let Some(entry) = entries.iter().find(|entry| entry.short_message() == message.trim()) else {
            return Err(format!("The stash \"{message}\" is not in the list any more, something else has taken it."));
        };
        let name = format!("stash@{{{}}}", entry.index);
        let mut res = process::run(&self.root, &["stash", "pop", "--index", "--quiet", &name], None, DEFAULT_TIMEOUT);
        // What was staged fits less often than the files. A pop without it is fine, unless a staged version is only there.
        if !res.ok() && res.said().contains("onflicts in index") && !self.stash_has_more_staged(&name) {
            res = process::run(&self.root, &["stash", "pop", "--quiet", &name], None, DEFAULT_TIMEOUT);
        }
        if res.ok() {
            return Ok(());
        }
        Err(format!("{IN_THE_STASH}{name} \"{message}\", since they did not come back cleanly.\n\n{}", res.said()))
    }

    /// Whether a file in this stash was staged in a version that is neither the committed one nor the one on disk.
    /// Also yes if git doesn't say.
    fn stash_has_more_staged(&self, name: &str) -> bool {
        let changed = |from: &str, to: &str| {
            let res = process::run(&self.root, &["diff", "--name-only", "-z", from, to, "--"], None, DEFAULT_TIMEOUT);
            res.ok().then_some(res.output)
        };
        let index = format!("{name}^2");
        let (Some(staged), Some(on_disk)) = (changed(&format!("{name}^1"), &index), changed(&index, name)) else {
            return true;
        };
        staged.split('\0').any(|path| !path.is_empty() && on_disk.split('\0').any(|other| other == path))
    }

    /// Drops `stash@{index}`.
    pub fn stash_drop(&self, index: usize) -> Result<(), String> {
        self.run_stash_verb("drop", index)
    }

    /// Returns the unified patch for `stash@{index}` (including untracked files).
    pub fn stash_show(&self, index: usize) -> Result<String, String> {
        let spec = format!("stash@{{{index}}}");
        let res = process::run(
            &self.root,
            &["stash", "show", "-p", "--no-color", "--include-untracked", &spec],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() {
            Ok(res.output)
        } else {
            Err(res.said())
        }
    }

    /// Applies a unified diff patch directly to the index (`git apply --cached --unidiff-zero -`).
    pub fn stage_patch(&self, patch: &str) -> Result<(), String> {
        self.apply_patch(patch, &["apply", "--cached", "--unidiff-zero", "-"])
    }

    /// Unstages a unified diff patch from the index (`git apply --cached -R --unidiff-zero -`).
    pub fn unstage_patch(&self, patch: &str) -> Result<(), String> {
        self.apply_patch(patch, &["apply", "--cached", "-R", "--unidiff-zero", "-"])
    }

    /// Reverts a unified diff patch in the working tree (`git apply -R --unidiff-zero -`).
    pub fn revert_patch(&self, patch: &str) -> Result<(), String> {
        self.apply_patch(patch, &["apply", "-R", "--unidiff-zero", "-"])
    }

    /// Stages only lines intersecting `[start_line..=end_line]` (0-based in `after`).
    pub fn stage_line_range(
        &self,
        path: &Path,
        before: &str,
        after: &str,
        start_line: usize,
        end_line: usize,
    ) -> Result<(), String> {
        let rel = self.relative(path);
        let patch = build_patch_for_line_range(&rel, before, after, start_line, end_line, false)
            .ok_or_else(|| "No changed lines in selection.".to_owned())?;
        self.stage_patch(&patch)
    }

    /// Unstages only lines intersecting `[start_line..=end_line]` (0-based in `after`).
    pub fn unstage_line_range(
        &self,
        path: &Path,
        before: &str,
        after: &str,
        start_line: usize,
        end_line: usize,
    ) -> Result<(), String> {
        let rel = self.relative(path);
        let patch = build_patch_for_line_range(&rel, before, after, start_line, end_line, true)
            .ok_or_else(|| "No changed lines in selection.".to_owned())?;
        self.unstage_patch(&patch)
    }

    /// Reverts only lines intersecting `[start_line..=end_line]` (0-based in `after`).
    pub fn revert_line_range(
        &self,
        path: &Path,
        before: &str,
        after: &str,
        start_line: usize,
        end_line: usize,
    ) -> Result<(), String> {
        let rel = self.relative(path);
        let patch = build_patch_for_line_range(&rel, before, after, start_line, end_line, true)
            .ok_or_else(|| "No changed lines in selection.".to_owned())?;
        self.revert_patch(&patch)
    }

    /// Computes an inline [`DiffText`] between the index/HEAD version and current working-tree file.
    pub fn inline_diff_file(&self, path: &Path, staged: bool) -> Result<DiffText, String> {
        let (before, after) = self.diff_texts(path, staged).unwrap_or_default();
        Ok(DiffText::of(&before, &after))
    }

    /// Reads the raw `(before, after)` text pair for a file diff (`staged`: HEAD vs index; else index vs worktree).
    /// `Err` with what the versions hold when they are no texts.
    pub fn diff_texts(&self, path: &Path, staged: bool) -> Result<(String, String), BinaryVersions> {
        let index = || self.bytes_of(&format!(":{}", self.relative(path)));
        let (before, after) = if staged {
            (self.has_commit().then(|| self.bytes_of(&format!("HEAD:{}", self.relative(path)))).flatten(), index())
        } else {
            (index(), std::fs::read(path).ok())
        };
        if is_picture_path(path) {
            return Err(BinaryVersions { before, after });
        }
        let old = before.as_deref().map(|bytes| self.text_of(bytes, path).0).unwrap_or_default();
        // Only to look at. Who saves the right side reads the file itself.
        let read = |bytes| if staged { self.text_of(bytes, path) } else { decode_or_guess(bytes, path) };
        let new = after.as_deref().map(|bytes| read(bytes).0).unwrap_or_default();
        if old.contains('\0') || new.contains('\0') {
            return Err(BinaryVersions { before, after });
        }
        Ok((old, new))
    }

    /// Reads the commit message of HEAD, or `None` if no commits exist yet.
    #[must_use]
    pub fn last_message(&self) -> Option<String> {
        let res = process::run(
            &self.root,
            &["log", "-1", "--format=%B"],
            None,
            DEFAULT_TIMEOUT,
        );
        res.ok().then(|| res.output.trim_end().to_owned())
    }

    /// What Hex shows beside every status. It stands in files whose place is known by then, so no git is started for it.
    #[must_use]
    pub fn standing(&self) -> Standing {
        const MARKERS: [(&str, GitOperation); 5] = [
            ("rebase-merge", GitOperation::Rebasing),
            ("rebase-apply", GitOperation::Rebasing),
            ("MERGE_HEAD", GitOperation::Merging),
            ("CHERRY_PICK_HEAD", GitOperation::CherryPicking),
            ("REVERT_HEAD", GitOperation::Reverting),
        ];
        let Some(AtHand { own, has_remote }) = trust::at_hand(&self.root) else { return Standing::default() };
        let operation = MARKERS.iter().find(|(name, _)| own.join(name).exists()).map(|(_, operation)| *operation);
        let message = std::fs::read_to_string(own.join("MERGE_MSG")).unwrap_or_default();
        let lines: Vec<&str> = message.lines().filter(|line| !line.starts_with('#')).collect();
        let message = lines.join("\n").trim().to_owned();
        Standing {
            operation: operation.unwrap_or_default(),
            merge_message: (!message.is_empty()).then_some(message),
            has_remote,
        }
    }

    /// Stages the given paths (`git add --all -- ...`), batched at 200 paths per call.
    pub fn stage(&self, paths: &[PathBuf]) -> Result<(), String> {
        self.run_batched(paths, &["add", "--all", "--"])
    }

    /// Unstages the given paths without modifying working-tree contents.
    pub fn unstage(&self, paths: &[PathBuf]) -> Result<(), String> {
        if self.has_commit() {
            self.run_batched(paths, &["restore", "--staged", "--"])
        } else {
            self.run_batched(paths, &["rm", "--cached", "-r", "-q", "--"])
        }
    }

    /// Discards unstaged changes in tracked files (`git restore --worktree -- ...`).
    pub fn discard(&self, paths: &[PathBuf]) -> Result<(), String> {
        self.run_batched(paths, &["restore", "--worktree", "--"])
    }

    /// Commits staged changes with `message` using `--cleanup=whitespace` (preserves `#` headings).
    pub fn commit(&self, message: &str, no_verify: bool, sign_off: bool) -> Result<(), String> {
        if message.trim().is_empty() {
            return Err("Commit message cannot be empty.".to_owned());
        }
        let mut args = vec!["commit", "--file=-", "--cleanup=whitespace"];
        if no_verify {
            args.push("--no-verify");
        }
        if sign_off {
            args.push("--signoff");
        }
        let res = process::run(&self.root, &args, Some(message), DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(self.why_no_commit(&res)) }
    }

    /// Git answers a commit with nothing staged with its whole status, which doesn't start with the reason.
    fn why_no_commit(&self, res: &process::GitResult) -> String {
        let told = res.error.lines().any(|line| !line.trim().is_empty() && !line.starts_with("warning:"));
        let run = |arguments: &[&str]| process::run(&self.root, arguments, None, DEFAULT_TIMEOUT);
        if told || !run(&["diff", "--cached", "--quiet"]).ok() {
            return res.said();
        }
        let status = run(&["status", "--porcelain"]);
        let clean = status.ok() && status.output.trim().is_empty();
        if clean { "There are no changes to commit." } else { "Nothing is staged. Stage the changes to commit first." }
            .to_owned()
    }

    /// Amends HEAD with `message` and any currently staged changes.
    pub fn amend(&self, message: &str) -> Result<(), String> {
        if message.trim().is_empty() {
            return Err("Commit message cannot be empty.".to_owned());
        }
        let res = process::run(
            &self.root,
            &["commit", "--amend", "--file=-", "--cleanup=whitespace"],
            Some(message),
            DEFAULT_TIMEOUT,
        );
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Undoes HEAD via `git reset --soft HEAD~1`, refusing unborn or initial commits.
    pub fn undo_last_commit(&self) -> Result<(), String> {
        if !self.has_commit() {
            return Err("There's no commit to undo yet.".to_owned());
        }
        let has_parent = process::run(
            &self.root,
            &["rev-parse", "--verify", "--quiet", "HEAD~1"],
            None,
            DEFAULT_TIMEOUT,
        )
        .ok();
        if !has_parent {
            return Err("That's the first commit; there's nothing before it to go back to.".to_owned());
        }
        let res = process::run(
            &self.root,
            &["reset", "--soft", "HEAD~1"],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Switches to `branch`, creating a tracking local branch when `remote` is true.
    pub fn switch_branch(&self, branch: &str, kind: RefKind) -> Result<(), String> {
        process::validate_ref(branch)?;
        // A branch may have the same name as the tag.
        let tag = format!("refs/tags/{branch}");
        let args: &[&str] = match kind {
            RefKind::Branch => &["switch", "--", branch],
            RefKind::Remote => &["switch", "--track", "--", branch],
            RefKind::Tag => &["switch", "--detach", &tag],
        };
        let res = process::run(&self.root, args, None, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Creates a new branch at a commit, HEAD without one, and switches to it.
    pub fn create_branch(&self, name: &str, at: Option<&str>) -> Result<(), String> {
        process::validate_ref(name)?;
        at.map_or(Ok(()), process::validate_ref)?;
        let mut args = vec!["switch", "-c", name];
        args.extend(at);
        let res = process::run(&self.root, &args, None, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Deletes a local branch (`-D` when `force`, else `-d`).
    pub fn delete_branch(&self, name: &str, force: bool) -> Result<(), String> {
        process::validate_ref(name)?;
        let flag = if force { "-D" } else { "-d" };
        let res = process::run(&self.root, &["branch", flag, "--", name], None, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Renames a local branch from `from` to `to`.
    pub fn rename_branch(&self, from: &str, to: &str) -> Result<(), String> {
        process::validate_ref(from)?;
        process::validate_ref(to)?;
        let res = process::run(&self.root, &["branch", "-m", "--", from, to], None, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Aborts a paused merge, rebase, cherry-pick, or revert operation.
    pub fn abort_operation(&self, op: GitOperation) -> Result<(), String> {
        let Some(verb) = op.verb() else {
            return Ok(());
        };
        let res = process::run(&self.root, &[verb, "--abort"], None, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Continues a paused operation using the existing message without opening an editor.
    pub fn continue_operation(&self, op: GitOperation) -> Result<(), String> {
        let Some(verb) = op.verb() else {
            return Ok(());
        };
        let res = process::run_env(
            &self.root,
            &["-c", "core.editor=true", verb, "--continue"],
            None,
            DEFAULT_TIMEOUT,
            &EDITOR_ACCEPTS,
        );
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Lists all unmerged index stage entries via `git ls-files -u -z`.
    pub fn unmerged_files(&self) -> Result<Vec<GitUnmergedFile>, String> {
        let res = process::run(&self.root, &["ls-files", "-u", "-z"], None, DEFAULT_TIMEOUT);
        if res.ok() {
            Ok(parse_unmerged_stages(&res.output, None))
        } else {
            Err(res.said())
        }
    }

    /// Reads the unmerged index stages for a single path inside this repository.
    pub fn read_unmerged_stages(&self, path: &Path) -> Result<Option<GitUnmergedFile>, String> {
        let rel = self.relative(path);
        let res = process::run(
            &self.root,
            &["--literal-pathspecs", "ls-files", "-u", "-z", "--", &rel],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() {
            Ok(parse_unmerged_stages(&res.output, Some(&rel))
                .into_iter()
                .next())
        } else {
            Err(res.said())
        }
    }

    /// Reads raw bytes for a Git object id (used by 3-way merge without touching the working tree).
    pub fn read_blob(&self, object_id: &str) -> Result<Vec<u8>, String> {
        process::validate_ref(object_id)?;
        process::run_bytes(&self.root, &["show", object_id], DEFAULT_TIMEOUT)
    }

    /// Builds a read-only [`MergeSessionData`] from index stages (or working-tree conflict markers).
    pub fn open_merge_session(&self, path: &Path) -> Result<MergeSessionData, String> {
        let Some(rel) = self.file_relative(path) else {
            return Err("The file is outside the repository.".to_owned());
        };
        let disk = DiskStamp::capture(path)?;
        let stages = self.read_unmerged_stages(path)?;
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| rel.clone());
        if let Some(st) = &stages {
            if st.base.as_ref().is_some_and(|s| s.is_unsupported_mode())
                || st.mine.as_ref().is_some_and(|s| s.is_unsupported_mode())
                || st.theirs.as_ref().is_some_and(|s| s.is_unsupported_mode())
            {
                return Err("Resolve this symbolic link, folder, or submodule with Git.".to_owned());
            }
            let base = match &st.base {
                Some(b) => self.read_blob(&b.object_id)?,
                None => Vec::new(),
            };
            let mine = match &st.mine {
                Some(m) => self.read_blob(&m.object_id)?,
                None => Vec::new(),
            };
            let theirs = match &st.theirs {
                Some(t) => self.read_blob(&t.object_id)?,
                None => Vec::new(),
            };
            let mine_deleted = st.mine.is_none();
            let theirs_deleted = st.theirs.is_none();
            let model = if mine_deleted || theirs_deleted {
                MergeModel::binary(base, mine, theirs)
            } else {
                MergeModel::from_three_bytes(&base, &mine, &theirs, "Current", "Base", "Incoming")
            };
            return Ok(MergeSessionData {
                repo: Some(self.root.clone()),
                path: path.to_path_buf(),
                title,
                sides: self.sides_of(&rel),
                model,
                stages,
                mine_deleted,
                theirs_deleted,
                disk,
            });
        }

        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        // Fingerprint the exact bytes the markers were parsed from, not a second read.
        let disk = DiskStamp {
            hash: Some(DiskStamp::content_hash(&raw)),
            len: raw.len() as u64,
            ..disk
        };
        let (text, enc) = super::merge::text_of(&raw, None).ok_or_else(|| "It isn't a text file.".to_owned())?;
        let model = MergeModel::from_markers(&text, enc);
        if model.conflict_count() == 0 {
            return Err("No merge conflict markers found in file.".to_owned());
        }
        Ok(MergeSessionData {
            repo: Some(self.root.clone()),
            path: path.to_path_buf(),
            title,
            sides: self.sides_of(&rel),
            model,
            stages: None,
            mine_deleted: false,
            theirs_deleted: false,
            disk,
        })
    }

    /// Repository-relative forward-slash path of a file inside this repository, or `None` when
    /// `path` is the root itself, lies outside it, or contains `.`/`..` components.
    fn file_relative(&self, path: &Path) -> Option<String> {
        let rel = self.relative(path);
        if rel.is_empty() {
            return None;
        }
        Path::new(&rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
            .then_some(rel)
    }

    /// Verifies, without changing anything, that saving a merge result for `path` is still safe:
    /// the path belongs to this repository and to the session, the unmerged index stages are
    /// exactly `expected_stages`, and the working-tree file still matches `expected_disk`.
    ///
    /// Returns the current disk fingerprint on success.
    pub fn verify_merge_state(
        &self,
        path: &Path,
        expected_stages: Option<&GitUnmergedFile>,
        expected_disk: &DiskStamp,
    ) -> Result<DiskStamp, MergeRefusal> {
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let Some(rel) = self.file_relative(path) else {
            return Err(MergeRefusal::new(
                MergeRefusalKind::WrongPath,
                format!(
                    "{} is not a file inside repository {}; nothing was changed.",
                    path.display(),
                    self.root.display()
                ),
            ));
        };
        if let Some(expected) = expected_stages {
            if expected.path != rel {
                return Err(MergeRefusal::new(
                    MergeRefusalKind::WrongPath,
                    format!(
                        "This merge session is for {} but the save targets {rel}; nothing was changed.",
                        expected.path
                    ),
                ));
            }
        }
        let current = self.read_unmerged_stages(path).map_err(|error| {
            MergeRefusal::new(
                MergeRefusalKind::Git,
                format!("Could not read the Git index for {name}: {error}"),
            )
        })?;
        match (expected_stages, current.as_ref()) {
            (Some(_), None) => {
                return Err(MergeRefusal::new(
                    MergeRefusalKind::IndexResolved,
                    format!(
                        "{name} is no longer conflicted in the Git index (it was resolved, or the \
                         merge/rebase ended, outside this editor). Nothing was saved. Your choices \
                         stay in this editor; copy what you need, then refresh Source Control."
                    ),
                ));
            }
            (Some(expected), Some(now)) if expected != now => {
                return Err(MergeRefusal::new(
                    MergeRefusalKind::IndexChanged,
                    format!(
                        "The Git conflict stages for {name} changed since the merge editor opened \
                         (another merge, rebase step, or checkout). Nothing was saved. Reopen the \
                         merge editor from Source Control; your merge result stays here until you close it."
                    ),
                ));
            }
            (None, Some(_)) => {
                return Err(MergeRefusal::new(
                    MergeRefusalKind::IndexChanged,
                    format!(
                        "Git now reports {name} as unmerged, but this session was opened from \
                         conflict markers. Nothing was saved. Reopen the merge editor from Source Control."
                    ),
                ));
            }
            _ => {}
        }
        let now = DiskStamp::capture(path).map_err(|error| {
            MergeRefusal::new(
                MergeRefusalKind::DiskUnreadable,
                format!("Could not read {name} to check it before saving: {error}"),
            )
        })?;
        if !matches!(now.kind, DiskKind::File | DiskKind::Missing) {
            return Err(MergeRefusal::new(
                MergeRefusalKind::DiskChanged,
                format!(
                    "{name} is now {} on disk; refusing to write through it. Nothing was saved.",
                    now.kind.label()
                ),
            ));
        }
        if !now.matches(expected_disk) {
            return Err(MergeRefusal::new(
                MergeRefusalKind::DiskChanged,
                format!(
                    "{name} was changed outside the merge editor ({}). Nothing was saved. Close this \
                     editor and reopen the conflict to merge against the current file; your choices \
                     stay here until you close it.",
                    now.difference_from(expected_disk)
                ),
            ));
        }
        Ok(now)
    }

    /// Stages exactly the resolution the host just wrote (`git add --all -- <file>`), after
    /// re-verifying that the index stages and the file on disk are still the ones that were saved.
    pub fn stage_merge_resolution(
        &self,
        path: &Path,
        expected_stages: Option<&GitUnmergedFile>,
        written: &DiskStamp,
    ) -> Result<(), MergeRefusal> {
        self.verify_merge_state(path, expected_stages, written)?;
        let rel = self.file_relative(path).ok_or_else(|| {
            MergeRefusal::new(MergeRefusalKind::WrongPath, "The file is outside the repository.")
        })?;
        let res = process::run(
            &self.root,
            &["--literal-pathspecs", "add", "--all", "--", &rel],
            None,
            DEFAULT_TIMEOUT,
        );
        if !res.ok() {
            return Err(MergeRefusal::new(
                MergeRefusalKind::Git,
                format!("git add failed for {rel}: {}", res.said()),
            ));
        }
        match self.read_unmerged_stages(path) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(MergeRefusal::new(
                MergeRefusalKind::Git,
                format!("Git still reports {rel} as unmerged after staging."),
            )),
            Err(error) => Err(MergeRefusal::new(
                MergeRefusalKind::Git,
                format!("Staged {rel} but could not confirm the index: {error}"),
            )),
        }
    }

    /// Initializes a new repository in `folder` (`git init`).
    pub fn init(folder: &Path) -> Result<(), String> {
        let res = process::run(folder, &["init"], None, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    fn run_stash_verb(&self, verb: &str, index: usize) -> Result<(), String> {
        let spec = format!("stash@{{{index}}}");
        let res = process::run(
            &self.root,
            &["stash", verb, "--quiet", &spec],
            None,
            DEFAULT_TIMEOUT,
        );
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    fn apply_patch(&self, patch: &str, args: &[&str]) -> Result<(), String> {
        if patch.is_empty() {
            return Err("Empty patch.".to_owned());
        }
        let index = args.contains(&"--cached");
        let bytes = bytes_of_patch(patch, |name| self.form_to_write(&self.root.join(name), index))?;
        let res = process::run_on(&self.root, args, &bytes, DEFAULT_TIMEOUT);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    fn run_batched(&self, paths: &[PathBuf], prefix: &[&str]) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        for chunk in paths.chunks(MAX_PATHS_PER_CALL) {
            let mut args: Vec<String> = prefix.iter().map(|s| (*s).to_owned()).collect();
            for path in chunk {
                args.push(self.relative(path));
            }
            let res = process::run_owned(&self.root, &args, None, DEFAULT_TIMEOUT);
            if !res.ok() {
                return Err(res.said());
            }
        }
        Ok(())
    }
}

/// Remotes, branch work, tags, picked and reverted commits, and single-change staging
/// (ports of C# `GitRepository` remote section, `GitRepository.Branches` and `StageText`).
impl GitRepository {
    /// What the remotes have that this has not, fetched without touching a branch.
    pub fn fetch(&self) -> Result<(), String> {
        self.network(&["fetch", "--all", "--prune", "--quiet"])
    }

    /// A fetch that nobody asked for. It leaves a repository alone whose own config names a program for the network.
    pub fn fetch_unasked(&self) -> Result<(), String> {
        self.network(&guard::fetch_unasked(&self.root)?)
    }

    /// What `git pull` is told for a mode: `--no-rebase`, `--rebase`, `--ff-only`, or `None` to
    /// leave it to git config.
    #[must_use]
    pub fn pull_flag(mode: &str) -> Option<&'static str> {
        match mode {
            "merge" => Some("--no-rebase"),
            "rebase" => Some("--rebase"),
            "ff_only" => Some("--ff-only"),
            _ => None,
        }
    }

    /// The branch brought up to date with what it follows (`mode`: merge, rebase, ff_only, or
    /// anything else for the way git pull is set up to).
    pub fn pull(&self, mode: &str) -> Result<(), String> {
        match Self::pull_flag(mode) {
            Some(flag) => self.network(&["pull", "--quiet", flag]),
            None => self.network(&["pull", "--quiet"]),
        }
    }

    /// The branch's commits sent to what it follows, or a branch that follows nothing yet
    /// published to the first remote and set to follow it there.
    pub fn push(&self, branch: &str, has_upstream: bool) -> Result<(), String> {
        if has_upstream {
            return self.network(&["push", "--quiet"]);
        }
        process::validate_ref(branch)?;
        let remotes = process::run(&self.root, &["remote"], None, DEFAULT_TIMEOUT);
        let remote = remotes
            .output
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("origin")
            .to_owned();
        process::validate_ref(&remote)?;
        self.network(&["push", "--quiet", "--set-upstream", "--", &remote, branch])
    }

    fn network(&self, args: &[&str]) -> Result<(), String> {
        let res = process::run(&self.root, args, None, NETWORK_TIMEOUT);
        if res.ok() {
            Ok(())
        } else {
            Err(explain_network(res.said()))
        }
    }

    /// Runs a branch-level command with no editor to stop in; what git said when it went wrong.
    fn did(&self, args: &[&str]) -> Result<(), String> {
        let res = process::run_env(&self.root, args, None, DEFAULT_TIMEOUT, &EDITOR_ACCEPTS);
        if res.ok() { Ok(()) } else { Err(res.said()) }
    }

    /// Merges a branch into the one checked out, git's own message for it.
    pub fn merge_branch(&self, name: &str) -> Result<(), String> {
        process::validate_ref(name)?;
        self.did(&["merge", "--no-edit", "--", name])
    }

    /// The branch checked out rebased onto another. Never interactive.
    pub fn rebase_onto(&self, name: &str) -> Result<(), String> {
        process::validate_ref(name)?;
        self.did(&["-c", "core.editor=true", "rebase", "--", name])
    }

    /// Tags a commit, HEAD without one: a lightweight tag, or an annotated one when `message` says something.
    pub fn create_tag(&self, name: &str, message: Option<&str>, at: Option<&str>) -> Result<(), String> {
        process::validate_ref(name)?;
        at.map_or(Ok(()), process::validate_ref)?;
        let mut args = vec!["tag"];
        if let Some(text) = message.map(str::trim).filter(|m| !m.is_empty()) {
            args.extend(["-a", "-m", text]);
        }
        args.extend(["--", name]);
        args.extend(at);
        self.did(&args)
    }

    /// Deletes a tag here (the remotes keep theirs).
    pub fn delete_tag(&self, name: &str) -> Result<(), String> {
        process::validate_ref(name)?;
        self.did(&["tag", "-d", "--", name])
    }

    /// A commit from somewhere else made again on the branch checked out.
    pub fn cherry_pick(&self, commit: &str) -> Result<(), String> {
        process::validate_ref(commit)?;
        self.did(&["-c", "core.editor=true", "cherry-pick", commit])
    }

    /// A new commit that takes back what another one did.
    pub fn revert_commit(&self, commit: &str) -> Result<(), String> {
        process::validate_ref(commit)?;
        self.did(&["-c", "core.editor=true", "revert", "--no-edit", commit])
    }

    /// Puts `text` into the index as the staged version of `path` without touching the file on
    /// disk (how a single change is staged: the index's text with just that change made to it).
    /// Git's own filters (line endings) run on it on the way in, the same as for `git add`.
    pub fn stage_text(&self, path: &Path, text: &str) -> Result<(), String> {
        let rel = self.relative(path);
        let path_arg = format!("--path={rel}");
        let bytes = encode_text(text, self.form_to_write(path, true).0).map_err(|error| error.to_string())?;
        let arguments = ["hash-object", "-w", "--stdin", &path_arg];
        let hashed = process::run_on(&self.root, &arguments, &bytes, DEFAULT_TIMEOUT);
        if !hashed.ok() {
            return Err(hashed.said());
        }
        let id = hashed.output.trim().to_owned();

        // The file's mode as the index has it (an executable script stays one), a plain file's
        // for one the index has not got.
        let listed = process::run(
            &self.root,
            &["--literal-pathspecs", "ls-files", "-s", "--", &rel],
            None,
            DEFAULT_TIMEOUT,
        );
        let mode = if listed.ok() {
            listed
                .output
                .split(' ')
                .next()
                .filter(|mode| mode.len() == 6)
                .unwrap_or("100644")
                .to_owned()
        } else {
            "100644".to_owned()
        };

        let info = format!("{mode} {id}\t{rel}\0");
        let updated = process::run(
            &self.root,
            &["update-index", "-z", "--index-info"],
            Some(&info),
            DEFAULT_TIMEOUT,
        );
        if updated.ok() { Ok(()) } else { Err(updated.said()) }
    }

    /// The messages of the last `max` commits, the newest first, each once (for the commit box's
    /// message history).
    #[must_use]
    pub fn recent_messages(&self, max: usize) -> Vec<String> {
        let count = format!("--max-count={}", max.max(1));
        let res = process::run(
            &self.root,
            &["log", &count, "--format=%B%x00"],
            None,
            DEFAULT_TIMEOUT,
        );
        if !res.ok() {
            return Vec::new();
        }
        let mut seen: Vec<String> = Vec::new();
        for raw in res.output.split('\0') {
            let message = raw.trim().to_owned();
            if !message.is_empty() && !seen.contains(&message) {
                seen.push(message);
            }
        }
        seen
    }
}

/// Adds a hint to a network failure that is really "git cannot ask for a password here".
pub(super) fn explain_network(said: String) -> String {
    let lower = said.to_lowercase();
    let signs_in = [
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "permission denied (publickey",
        "invalid credentials",
        "http basic: access denied",
    ];
    if signs_in.iter().any(|sign| lower.contains(sign)) {
        format!(
            "{said}\n\nHex runs git without a terminal, so it cannot ask for a password here. Sign in once from a terminal with Git Credential Manager (or use an SSH key), then try again."
        )
    } else {
        said
    }
}

fn decode_or_guess(bytes: &[u8], path: &Path) -> (String, TextEncoding) {
    let guessed = |_| (String::from_utf8_lossy(bytes).into_owned(), TextEncoding::Utf8);
    decode_bytes(bytes, path).unwrap_or_else(guessed)
}

/// The lines of a patch in the encoding and with the line ends of the file they go into, or git would write UTF-8 into it or
/// not find them there. The names of the files stay as they are.
fn bytes_of_patch(patch: &str, form_of: impl Fn(&str) -> (TextEncoding, bool)) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(patch.len());
    let mut form = None;
    // How many lines of the old and of the new text are still to come in this hunk, and which ones are next.
    let (mut old, mut new) = (0, 0);
    let (mut old_at, mut new_at) = (0, 0);
    let mut lines = patch.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if (old, new) == (0, 0) {
            if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
                (old, new) = (old_count, new_count);
                (old_at, new_at) = (old_start, new_start);
            } else if line.starts_with("diff ") || line.starts_with("--- ") {
                form = None;
            }
            let name = line.strip_prefix("--- a/").or_else(|| line.strip_prefix("+++ b/"));
            if let Some(name) = name {
                form = form.or_else(|| Some(form_of(name.trim_end())));
            }
            out.extend_from_slice(line.as_bytes());
            continue;
        }
        let (encoding, windows_ends) = form.unwrap_or((TextEncoding::Utf8, false));
        let sign = line.chars().next().filter(|sign| matches!(sign, '-' | '+' | '\\'));
        // The first line of a file has the mark for its encoding in front, which no text in Hex shows.
        let marked = encoding == TextEncoding::Utf8Bom;
        let (first_of_old, first_of_new) = (marked && old_at == 1, marked && new_at == 1);
        let rest = line.strip_prefix(['-', '+', ' ']).unwrap_or(line);
        // A last line without a newline has the one of the patch, and the next line says so.
        let has_end = windows_ends && lines.peek().is_none_or(|next| !next.starts_with('\\'));
        let with_end = rest.strip_suffix('\n').filter(|rest| has_end && !rest.ends_with('\r')).map(|rest| format!("{rest}\r\n"));
        let rest = with_end.as_deref().unwrap_or(rest);
        let mut write = |sign: char, first: bool| {
            out.push(sign as u8);
            if first {
                out.extend_from_slice(encoding.bom_bytes());
            }
            match encoding.legacy() {
                Some(old) => out.extend(legacy::encode(rest, old).map_err(|ch| format!("{} has no {ch}.", encoding.label()))?),
                None => out.extend_from_slice(rest.as_bytes()),
            }
            Ok::<(), String>(())
        };
        match sign {
            Some('-') => write('-', first_of_old)?,
            Some('+') => write('+', first_of_new)?,
            Some(_) => out.extend_from_slice(line.as_bytes()),
            // A line that stays, but is the first one only before or after the change.
            None if first_of_old != first_of_new => {
                write('-', first_of_old)?;
                write('+', first_of_new)?;
            }
            None => write(' ', first_of_old)?,
        }
        if matches!(sign, None | Some('-')) {
            old = old.saturating_sub(1);
            old_at += 1;
        }
        if matches!(sign, None | Some('+')) {
            new = new.saturating_sub(1);
            new_at += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use horizon_tooling::process::hidden;

    use super::*;
    use crate::vcs::test_repository::{make, staged};

    fn git(folder: &Path, arguments: &[&str]) {
        let settings = ["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"];
        let done = hidden("git").args(settings).args(arguments).current_dir(folder).output().expect("git runs");
        assert!(done.status.success(), "git {arguments:?}: {done:?}");
    }

    #[test]
    fn the_history_has_no_stash_in_it() {
        let root = std::env::temp_dir().join(format!("hex-no-stash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        make(&root, &[("main", "one", &[("a.txt", "one\n")]), ("other", "theirs", &[("b.txt", "theirs\n")])]);
        fs::write(root.join("a.txt"), "two\n").expect("a change");
        git(&root, &["stash", "push", "-q", "-m", "later"]);
        git(&root, &["notes", "add", "-m", "a note", "main"]);
        let hex = GitRepository::new(&root);
        let subjects = |revision| {
            let rows = hex.graph(10, revision).expect("the history");
            rows.into_iter().map(|row| row.commit.subject).collect::<Vec<_>>()
        };
        assert_eq!(subjects(None), ["theirs", "one"]);
        assert_eq!(subjects(Some("main")), ["one"]);
        assert_eq!(hex.stash_list().map(|stashes| stashes.len()), Ok(1), "the stash is still there");
        let _ = fs::remove_dir_all(&root);
    }

    /// After every action Hex asks for the state. On Windows each program costs a tenth of a second there.
    #[test]
    fn what_a_repository_is_in_the_middle_of_is_known_without_git() {
        let folder = std::env::temp_dir().join(format!("hex-standing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let root = folder.join("main");
        fs::create_dir_all(&root).expect("a folder");
        make(&root, &[
            ("main", "one", &[("a.txt", "one\n")]),
            ("other", "theirs", &[("a.txt", "theirs\n")]),
            ("main", "ours", &[("a.txt", "ours\n")]),
            ("main", "last", &[("a.txt", "last\n")]),
        ]);
        let hex = GitRepository::new(&root);
        assert!(hex.status().is_ok());
        let started = || process::STARTED.get();
        let knows = |hex: &GitRepository, operation, message: Option<&str>| {
            let before = started();
            let standing = hex.standing();
            assert_eq!((standing.operation, standing.merge_message.as_deref()), (operation, message));
            assert_eq!(started(), before, "{operation:?} is known without a git");
        };
        // Each of them stops at the same line.
        let stops = |folder: &Path, arguments: &[&str]| {
            let done = hidden("git").args(arguments).current_dir(folder).output().expect("git runs");
            assert!(!done.status.success(), "git {arguments:?}: {done:?}");
        };
        knows(&hex, GitOperation::None, None);
        stops(&root, &["merge", "-q", "other"]);
        knows(&hex, GitOperation::Merging, Some("Merge branch 'other'"));

        // A linked work tree has its own.
        let tree = folder.join("tree");
        git(&root, &["worktree", "add", "-q", "-b", "third", tree.to_str().expect("a name"), "main"]);
        let linked = GitRepository::new(&tree);
        assert!(linked.status().is_ok());
        knows(&linked, GitOperation::None, None);
        stops(&tree, &["cherry-pick", "other"]);
        knows(&linked, GitOperation::CherryPicking, Some("theirs"));
        knows(&hex, GitOperation::Merging, Some("Merge branch 'other'"));

        git(&root, &["merge", "--abort"]);
        knows(&hex, GitOperation::None, None);
        stops(&root, &["rebase", "-q", "other"]);
        assert_eq!(hex.standing().operation, GitOperation::Rebasing);
        git(&root, &["rebase", "--abort"]);
        stops(&root, &["revert", "--no-edit", "HEAD~1"]);
        assert_eq!(hex.standing().operation, GitOperation::Reverting);

        // A setting for a remote that nobody has added is none.
        git(&root, &["config", "remote.origin.prune", "true"]);
        assert!(!hex.standing().has_remote);
        // `remote add` takes the section for a remote that is there already.
        git(&root, &["config", "remote.origin.url", "https://example.com/a.git"]);
        assert!(hex.standing().has_remote);
        fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn one_git_gives_the_branches_and_the_tags() {
        let root = std::env::temp_dir().join(format!("hex-refs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        make(&root, &[("main", "first", &[]), ("main", "second", &[]), ("new", "third", &[])]);
        git(&root, &["branch", "old", "main~1"]);
        git(&root, &["tag", "light", "old"]);
        git(&root, &["tag", "-a", "-m", "The words of the tag", "heavy", "main"]);
        // A tag and a branch may have the same name.
        git(&root, &["tag", "new", "old"]);
        git(&root, &["update-ref", "refs/remotes/origin/main", "main"]);
        git(&root, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        let hex = GitRepository::new(&root);
        assert!(hex.status().is_ok());

        let before = process::STARTED.get();
        let (branches, tags) = hex.refs(Refs::All).expect("the refs");
        assert_eq!(process::STARTED.get(), before + 1);
        let shown: Vec<(&str, bool, bool, &str)> = branches.iter().map(|b| (&*b.name, b.current, b.remote, &*b.subject)).collect();
        let main = "origin/main";
        assert_eq!(shown, [("main", true, false, "second"), ("new", false, false, "third"), ("old", false, false, "first"), (main, false, true, "second")]);
        let shown: Vec<(&str, &str)> = tags.iter().map(|tag| (&*tag.name, &*tag.subject)).collect();
        assert_eq!(shown, [("heavy", "The words of the tag"), ("light", "first"), ("new", "first")]);
        // Each kind by itself is the same. How long ago it was isn't compared, a second can end between two questions.
        let ageless = |(mut branches, mut tags): (Vec<GitBranch>, Vec<GitTag>)| {
            branches.iter_mut().for_each(|branch| branch.when.clear());
            tags.iter_mut().for_each(|tag| tag.when.clear());
            (branches, tags)
        };
        let (known, known_tags) = ageless((branches.clone(), tags));
        assert_eq!(hex.refs(Refs::Branches).map(ageless), Ok((known, Vec::new())));
        assert_eq!(hex.refs(Refs::Tags).map(ageless), Ok((Vec::new(), known_tags)));

        // Where a tag has the name of a branch, each command still gets the one that was picked.
        let new = &branches[1];
        hex.merge_branch(&new.as_commit).expect("the branch is merged");
        assert_eq!(hex.last_message().as_deref(), Some("third"), "the tag is on a commit that is there already");
        hex.switch_branch(&new.name, RefKind::Branch).expect("the branch is checked out");
        hex.switch_branch("new", RefKind::Tag).expect("the tag is checked out");
        assert_eq!(hex.last_message().as_deref(), Some("first"));
        hex.delete_branch(&new.name, true).expect("the branch is deleted");
        hex.delete_tag("new").expect("the tag is deleted");
        fs::remove_dir_all(root).expect("removed");
    }

    /// What a comparison shows, and the lines that are staged, thrown away or explained, are in the encoding of the file and
    /// end like its others.
    #[test]
    fn lines_go_to_git_as_the_file_has_them() {
        let bom = "\u{feff}".as_bytes();
        let western = |text: &str| legacy::encode(text, encoding_rs::WINDOWS_1252).expect("it has all of them");
        let marked = |text: &str| [bom, text.as_bytes()].concat();
        let windows = |text: &str| western(&text.replace('\n', "\r\n"));
        let to_bytes: [&dyn Fn(&str) -> Vec<u8>; 4] = [&western, &marked, &|text| text.as_bytes().to_vec(), &windows];
        let root = std::env::temp_dir().join(format!("hex-lines-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        let root = dunce::canonicalize(root).expect("a folder");
        let names = [0, 1, 2, 3].map(|at| format!("gr\u{f6}\u{df}e-{at}.c"));
        let files = names.each_ref().map(|name| root.join(name));
        let write = |text: &str| {
            for (file, bytes) in files.iter().zip(to_bytes) {
                fs::write(file, bytes(text)).expect("written");
            }
        };
        let before = "Gr\u{f6}\u{df}e\nT\u{fc}r\nx\n";
        write(before);
        make(&root, &[("main", "one", &[])]);
        // A line on top, so that another one is the first, and one that changes.
        let after = "\u{c4}nderung\nGr\u{f6}\u{df}e\nT\u{fc}ren\nx\n";
        write(after);

        let hex = GitRepository::new(&root);
        // It is about the lines and not about what git may start, which would ask it before each of these steps.
        trust::switch_off(true);
        let in_all = |what: &str, step: &dyn Fn(usize, &PathBuf) -> Result<(), String>| {
            for (at, file) in files.iter().enumerate() {
                step(at, file).unwrap_or_else(|error| panic!("{what} in {}: {error}", names[at]));
            }
        };
        let are_staged = |text: &str| assert_eq!(staged(&root, &names), to_bytes.map(|bytes| bytes(text)), "{text:?}");
        for file in &files {
            let (was, is) = hex.diff_texts(file, false).expect("two texts");
            assert_eq!([was, is].map(|text| text.replace("\r\n", "\n")), [before, after]);
        }
        in_all("the first line is staged", &|_, file| hex.stage_line_range(file, before, after, 0, 0));
        let first = "\u{c4}nderung\nGr\u{f6}\u{df}e\nT\u{fc}r\nx\n";
        are_staged(first);
        in_all("it is taken back", &|_, file| hex.unstage_line_range(file, before, first, 0, 0));
        are_staged(before);
        in_all("it is staged as a whole", &|at, file| {
            let ends = if at == 3 { "\r\n" } else { "\n" };
            hex.stage_text(file, &first.replace('\n', ends))
        });
        are_staged(first);
        in_all("a line is thrown away", &|_, file| hex.revert_line_range(file, first, after, 2, 2));
        for (file, bytes) in files.iter().zip(to_bytes) {
            assert_eq!(fs::read(file).expect("the file"), bytes(first));
        }

        git(&root, &["commit", "-qm", "two"]);
        for file in &files {
            let lines = hex.blame(file, first).expect("blame");
            assert_eq!(lines.len(), 4);
            assert!(lines.iter().all(GitBlameLine::committed), "{lines:?}");
        }
        trust::switch_off(false);
        fs::remove_dir_all(root).expect("removed");
    }

    /// Git refuses a patch whose surroundings aren't those of the file. Other changes nearby and the end of the file are where
    /// they are easily wrong.
    #[test]
    fn lines_are_staged_beside_other_changes_and_at_the_end_of_the_file() {
        let root = std::env::temp_dir().join(format!("hex-near-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        let root = dunce::canonicalize(root).expect("a folder");
        // What was, what is, the lines that are picked, and what is staged then. Each has a file of its own.
        let cases = [
            ("a\nb\nc\nd\n", "A\nb\nC\nd\n", (2, 2), "a\nb\nC\nd\n"),
            ("a\nb\nc\nd\n", "A\nb\nC\nd\n", (0, 3), "A\nb\nC\nd\n"),
            // One of two changed lines stays in its place.
            ("a\nb\n", "A\nB\n", (0, 0), "A\nb\n"),
            ("a\nb\n", "A\nB\n", (1, 1), "a\nB\n"),
            ("a\nb\n", "a\nb\nc\n", (2, 2), "a\nb\nc\n"),
            ("a\nb\n", "a\n", (1, 1), "a\n"),
            ("a\nb", "a\nb\nc", (2, 2), "a\nb\nc"),
            ("a\nb\n", "A\nb", (0, 0), "A\nb\n"),
            // Two deletions with a line between them.
            ("a\nb\nc\nd\ne\n", "a\nc\ne\n", (1, 1), "a\nc\nd\ne\n"),
        ];
        let names: Vec<String> = (0..cases.len()).map(|at| format!("{at}.txt")).collect();
        let files: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
        let befores: Vec<(&str, &str)> = names.iter().map(String::as_str).zip(cases.map(|case| case.0)).collect();
        make(&root, &[("main", "one", &befores)]);
        for (file, case) in files.iter().zip(&cases) {
            fs::write(file, case.1).expect("written");
        }
        let hex = GitRepository::new(&root);
        // It is about the lines and not about what git may start, which would ask it before each of these steps.
        trust::switch_off(true);
        let staged = || staged(&root, &names).into_iter().map(|bytes| String::from_utf8(bytes).expect("text")).collect::<Vec<_>>();
        for (file, case @ (before, after, (from, to), _)) in files.iter().zip(&cases) {
            hex.stage_line_range(file, before, after, *from, *to).unwrap_or_else(|error| panic!("{case:?}: {error}"));
        }
        assert_eq!(staged(), cases.map(|case| case.3));
        // Thrown away in the file, the same lines are as they were and the others stay.
        for (file, case @ (before, after, (from, to), _)) in files.iter().zip(&cases) {
            hex.revert_line_range(file, before, after, *from, *to).unwrap_or_else(|error| panic!("{case:?}: {error}"));
        }
        git(&root, &["add", "."]);
        for ((file, case), left) in files.iter().zip(&cases).zip(staged()) {
            hex.stage_line_range(file, &left, case.1, 0, 9).unwrap_or_else(|error| panic!("{case:?}, {left:?}: {error}"));
        }
        assert_eq!(staged(), cases.map(|case| case.1));
        trust::switch_off(false);
        fs::remove_dir_all(root).expect("removed");
    }
}
