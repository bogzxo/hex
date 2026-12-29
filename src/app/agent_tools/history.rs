//! `history`: what Git knows about the project. Only reads.

use std::path::{Path, PathBuf};

use horizon_agent::answer::{Lines, short};
use horizon_agent::{Project as _, code};
use serde::Deserialize;
use serde_json::Value;

use super::desk::Desk;
use crate::vcs::status::GitChange;
use crate::vcs::{DEFAULT_TIMEOUT, GitRepository, format_relative_time, now_unix_secs, process, validate_ref};

/// How many letters of changes one answer has.
const MOST_DIFF: usize = 18_000;
const MOST_COMMITS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Changes,
    Commits,
    Line,
    Commit,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    what: What,
    path: Option<String>,
    line: Option<usize>,
    commit: Option<String>,
    limit: Option<usize>,
}

/// What git writes, or why it doesn't.
fn git(repository: &GitRepository, arguments: &[&str]) -> Result<String, String> {
    let said = process::run(repository.root(), arguments, None, DEFAULT_TIMEOUT);
    if said.ok() { Ok(said.output) } else { Err(said.said()) }
}

/// A file as the last commit has it.
pub(super) fn committed(path: &Path) -> Result<String, String> {
    let repository = GitRepository::find(path).ok_or("This isn't in a Git repository.")?;
    let folder = path.parent().unwrap_or(path);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let said = process::run(folder, &["show", &format!("HEAD:./{name}")], None, DEFAULT_TIMEOUT);
    if said.ok() { Ok(said.output) } else { Err(format!("{name} isn't in the last commit of {}.", repository.root().display())) }
}

/// The beginning of changes that are too long, up to a whole file or line, and which files are left out.
fn shortened(diff: &str) -> String {
    if diff.len() <= MOST_DIFF {
        return diff.trim_end().to_owned();
    }
    let mut end = MOST_DIFF;
    while !diff.is_char_boundary(end) {
        end -= 1;
    }
    let end = diff[..end].rfind("\ndiff --git ").or_else(|| diff[..end].rfind('\n')).unwrap_or(end);
    let left: Vec<&str> = diff[end..].lines().filter_map(|line| Some(line.strip_prefix("diff --git ")?.split_once(" b/")?.1)).collect();
    let rest = if left.is_empty() { "the rest of this file".to_owned() } else { short(&left.join(", "), 1_500) };
    format!("{}\n... not shown: {rest}. Ask with path.", diff[..end].trim_end())
}

/// Who wrote it, when and why. Without the address of the person, which nobody needs for this.
fn commit(repository: &GitRepository, hash: &str, path: Option<&Path>) -> Result<String, String> {
    validate_ref(hash)?;
    let relative = path.map(|path| repository.relative(path));
    let mut arguments = vec!["show", "--stat", "--patch", "--no-color", "--no-ext-diff", "--no-textconv", "--format=%h %an, %ad%n%n%B", "--date=short", hash, "--"];
    arguments.extend(relative.as_deref());
    git(repository, &arguments).map(|text| shortened(&text))
}

fn changes(repository: &GitRepository, path: Option<&Path>) -> Result<String, String> {
    let status = repository.status()?;
    let mut lines = Lines::new(80);
    let branch = status.branch.as_deref().unwrap_or("no branch");
    let far = match (status.ahead, status.behind) {
        (0, 0) => String::new(),
        (ahead, behind) => format!(", {ahead} commits ahead and {behind} behind"),
    };
    lines.note(&format!("On {branch}{far}."));
    let mut files: Vec<_> = status.files.values().filter(|(file, state)| state.change != GitChange::Ignored && path.is_none_or(|path| file.starts_with(path))).collect();
    files.sort_by(|one, other| one.0.cmp(&other.0));
    if files.is_empty() {
        lines.note("Nothing is changed since the last commit.");
        return Ok(lines.finish(""));
    }
    for (file, state) in &files {
        let counted = state.lines.map(|[came, went]| format!(" +{came} -{went}")).unwrap_or_default();
        let staged = if state.staged && !state.unstaged { ", staged" } else { "" };
        lines.push(&format!("{} {}{counted}{staged}", state.change.label().to_lowercase(), repository.relative(file)));
    }
    let relative = path.map_or_else(|| ".".to_owned(), |path| repository.relative(path));
    let since = if repository.has_commit() { "HEAD" } else { "--cached" };
    let diff = git(repository, &["diff", "--no-color", "--no-ext-diff", "--no-textconv", since, "--", &relative])?;
    let mut out = lines.finish("Ask with path.");
    if !diff.trim().is_empty() {
        out.push_str(&format!("\n\n{}", shortened(&diff)));
    }
    Ok(out)
}

fn commits(repository: &GitRepository, path: Option<&Path>, limit: usize) -> Result<String, String> {
    let now = now_unix_secs();
    let line = |hash: &str, at: i64, author: &str, subject: &str| format!("{hash} {}, {author}: {subject}", format_relative_time(at, now));
    let mut lines = Lines::new(limit);
    // One more than asked for tells whether there are more.
    match path {
        Some(path) => {
            for it in repository.file_log(path, limit + 1)? {
                lines.push(&line(it.short_hash(), it.timestamp_secs, &it.author, &it.subject));
            }
        }
        None => {
            for it in repository.log("HEAD", limit + 1)? {
                lines.push(&line(it.short_hash(), it.timestamp_secs, &it.author, &it.subject));
            }
        }
    }
    Ok(lines.finish("Ask with a larger limit."))
}

/// Who changed a line last and what they said about it.
fn line(repository: &GitRepository, path: &Path, text: &str, line: usize) -> Result<String, String> {
    let all = repository.blame(path, text)?;
    let Some(known) = line.checked_sub(1).and_then(|at| all.get(at)) else {
        return Err(format!("The file has {} lines.", all.len()));
    };
    let shown = text.lines().nth(line - 1).unwrap_or_default().trim();
    let Some(hash) = known.commit.as_deref() else {
        return Ok(format!("{shown}\nThis line isn't committed yet."));
    };
    let ago = format_relative_time(known.timestamp_secs, now_unix_secs());
    let message = git(repository, &["show", "--no-patch", "--format=%B", hash, "--"])?;
    // What it was before says more than the line alone.
    let relative = repository.relative(path);
    let change = git(repository, &["show", "--no-color", "--no-ext-diff", "--no-textconv", "--unified=2", "--format=", hash, "--", &relative]).unwrap_or_default();
    Ok(format!("{shown}\nLast changed in {}, {ago}, by {}:\n{}\n\n{}", known.short_hash(), known.author, message.trim(), shortened(&hunk_with(&change, shown))))
}

/// The one part of a file's changes that has a line in it, or all of them.
fn hunk_with(diff: &str, line: &str) -> String {
    let Some(first) = diff.find("\n@@ ") else { return diff.to_owned() };
    let hunks: Vec<&str> = diff[first + 1..].split("\n@@ ").collect();
    let has_it = |hunk: &&&str| hunk.lines().any(|it| it.strip_prefix('+').is_some_and(|it| it.trim() == line));
    match hunks.iter().find(has_it) {
        Some(hunk) => format!("@@ {}", hunk.trim_start_matches("@@ ")),
        None => diff.to_owned(),
    }
}

impl Desk {
    pub(super) fn history(&self, asked: Value) -> Result<String, String> {
        let asked: Asked = code::arguments(asked)?;
        let folders = self.folders();
        let path: Option<PathBuf> = asked.path.as_deref().map(|path| folders.resolve(path)).transpose()?;
        let place = path.as_deref().unwrap_or_else(|| folders.main());
        let repository = GitRepository::find(place).ok_or("This isn't in a Git repository.")?;
        let limit = asked.limit.unwrap_or(15).clamp(1, MOST_COMMITS);
        match asked.what {
            What::Changes => changes(&repository, path.as_deref()),
            What::Commits => commits(&repository, path.as_deref(), limit),
            What::Commit => commit(&repository, asked.commit.as_deref().unwrap_or("HEAD"), path.as_deref()),
            What::Line => {
                let (Some(path), Some(at)) = (path, asked.line) else {
                    return Err("Which line? Give path and line.".to_owned());
                };
                line(&repository, &path, &self.text(&path)?, at)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::test_repository;

    #[test]
    fn a_line_leads_to_the_commit_that_says_why() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = horizon_agent::place::real(folder.path()).expect("it is there");
        let steps: [test_repository::Step; 2] = [
            ("main", "The shop opens", &[("shop.txt", "apples 3\npears 4\n")]),
            ("main", "Pears cost more\n\nThe harvest was bad.", &[("shop.txt", "apples 3\npears 5\n")]),
        ];
        test_repository::make(&root, &steps);
        let repository = GitRepository::find(&root).expect("a repository");
        let file = root.join("shop.txt");
        let text = "apples 3\npears 5\nplums 6\n";
        let said = line(&repository, &file, text, 2).expect("it is known");
        assert!(said.contains("The harvest was bad.") && said.contains("-pears 4\n+pears 5"), "{said}");
        assert!(line(&repository, &file, text, 3).expect("a new line").contains("isn't committed yet"));
        assert!(line(&repository, &file, text, 9).is_err());

        std::fs::write(&file, text).expect("written");
        std::fs::write(root.join("new.txt"), "").expect("written");
        let now = changes(&repository, None).expect("changes");
        assert!(now.contains("modified shop.txt +1 -0") && now.contains("untracked new.txt") && now.contains("+plums 6"), "{now}");
        let all = commits(&repository, Some(&file), 1).expect("commits");
        assert!(all.contains("Pears cost more") && all.contains("1 more."), "{all}");
        let last = commit(&repository, "HEAD", None).expect("a commit");
        assert!(last.contains("The harvest was bad.") && !last.contains("test@example.com"), "{last}");
        assert!(commit(&repository, "--output=x", None).is_err());
    }

    #[test]
    fn long_changes_end_at_a_file() {
        let one = |name: &str| format!("diff --git a/{name} b/{name}\n{}", "+a line of text\n".repeat(700));
        let said = shortened(&[one("a.rs"), one("b.rs"), one("c.rs")].concat());
        assert!(said.ends_with("... not shown: b.rs, c.rs. Ask with path."), "{}", &said[said.len() - 80..]);
        assert_eq!(shortened("short\n"), "short");
    }
}
