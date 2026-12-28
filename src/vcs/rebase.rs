//! Checkpoints of the working tree (`refs/hex/checkpoints/*`), and rebasing commits after a plan that somebody made.
//!
//! A checkpoint is made with `git stash create` and `git update-ref`, which leaves the files and the index alone. For a rebase git
//! gets the plan as its list of what to do, and no editor opens.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use super::guard;
use super::process::{self, DEFAULT_TIMEOUT};

const CHECKPOINT_REF_PREFIX: &str = "refs/hex/checkpoints/";
/// How many commits a plan has for a branch that follows none.
pub const PLANNED_COMMITS: usize = 12;

/// One saved workspace checkpoint snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCheckpoint {
    pub ref_name: String,
    pub oid: String,
    pub label: String,
    pub created_unix: u64,
}

/// Interactive rebase action for one commit in `git-rebase-todo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RebaseAction {
    #[default]
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
}

impl RebaseAction {
    pub const ALL: [Self; 5] = [Self::Pick, Self::Reword, Self::Squash, Self::Fixup, Self::Drop];

    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Reword => "reword",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Drop => "drop",
        }
    }
}

/// A commit and what becomes of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebaseCommit {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
    pub action: RebaseAction,
    /// The first line of its message from now on, for one that gets another.
    pub message: Option<String>,
}

impl RebaseCommit {
    #[must_use]
    pub fn new(oid: &str, short_oid: &str, subject: &str) -> Self {
        let [oid, short_oid, subject] = [oid, short_oid, subject].map(str::to_owned);
        Self { oid, short_oid, subject, action: RebaseAction::Pick, message: None }
    }
}

/// What becomes of the commits after `base`, the oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RebasePlan {
    pub repo: PathBuf,
    /// The commit that they come after, or nothing when the first commit of all is among them.
    pub base: Option<String>,
    pub commits: Vec<RebaseCommit>,
}

impl RebasePlan {
    /// Why git can't do that.
    #[must_use]
    pub fn why_not(&self) -> Option<&'static str> {
        let mut kept = self.commits.iter().filter(|commit| commit.action != RebaseAction::Drop);
        let Some(first) = kept.next() else { return Some("At least one commit must remain.") };
        if matches!(first.action, RebaseAction::Squash | RebaseAction::Fixup) {
            return Some("The first commit can't be combined with a previous one.");
        }
        let is_empty = |commit: &RebaseCommit| commit.message.as_ref().is_some_and(|message| message.trim().is_empty());
        self.commits.iter().any(is_empty).then_some("The commit message is empty.")
    }
}

fn git_cmd(repo: &Path, arguments: &[&str]) -> std::io::Result<Command> {
    let mut cmd = horizon_tooling::process::hidden("git");
    cmd.current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .arg("-c")
        .arg("credential.interactive=false")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    guard::give(&mut cmd, repo, arguments).map_err(std::io::Error::other)?;
    Ok(cmd)
}

fn git_out(repo: &Path, arguments: &[&str]) -> std::io::Result<std::process::Output> {
    git_cmd(repo, arguments)?.output()
}

/// Creates a lightweight Git checkpoint without disturbing the working tree.
pub fn create_checkpoint(repo: &Path, note: Option<&str>) -> Result<GitCheckpoint, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let label = note
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("checkpoint-{now}"));
    let out = git_out(repo, &["stash", "create", &label])
        .map_err(|e| format!("Can't create the stash (git stash create): {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let mut oid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if oid.is_empty() {
        // Working tree is clean: snapshot HEAD so the user still gets a named checkpoint.
        let head = git_out(repo, &["rev-parse", "HEAD"])
            .map_err(|e| format!("Can't read HEAD (git rev-parse HEAD): {e}"))?;
        oid = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    }
    if oid.is_empty() {
        return Err("The repository has no commits yet.".to_owned());
    }
    let short = &oid[..oid.len().min(7)];
    let ref_name = format!("{CHECKPOINT_REF_PREFIX}{now}-{short}");
    let upd = git_out(repo, &["update-ref", "-m", &label, &ref_name, &oid])
        .map_err(|e| format!("Can't update the ref (git update-ref): {e}"))?;
    if !upd.status.success() {
        return Err(String::from_utf8_lossy(&upd.stderr).trim().to_owned());
    }
    Ok(GitCheckpoint {
        ref_name,
        oid,
        label,
        created_unix: now,
    })
}

/// Lists saved workspace checkpoints newest first.
#[must_use]
pub fn list_checkpoints(repo: &Path) -> Vec<GitCheckpoint> {
    let format = "--format=%(refname)\t%(objectname)\t%(committerdate:unix)\t%(subject)";
    let Ok(out) = git_out(repo, &["for-each-ref", "--sort=-committerdate", format, CHECKPOINT_REF_PREFIX])
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let ref_name = parts.next()?.to_owned();
            let oid = parts.next()?.to_owned();
            let created_unix = parts.next()?.parse().unwrap_or(0);
            let label = parts.next().unwrap_or("checkpoint").to_owned();
            Some(GitCheckpoint {
                ref_name,
                oid,
                label,
                created_unix,
            })
        })
        .collect()
}

/// Applies the latest (or specified) checkpoint ref onto the working tree without deleting it.
pub fn restore_checkpoint(repo: &Path, ref_name: Option<&str>) -> Result<GitCheckpoint, String> {
    let checkpoints = list_checkpoints(repo);
    let chosen = match ref_name {
        Some(target) => checkpoints
            .into_iter()
            .find(|c| c.ref_name == target || c.oid.starts_with(target))
            .ok_or_else(|| format!("Checkpoint not found: {target}"))?,
        None => checkpoints
            .into_iter()
            .next()
            .ok_or_else(|| "No checkpoints saved for this repository.".to_owned())?,
    };
    let out = git_out(repo, &["stash", "apply", &chosen.oid])
        .map_err(|e| format!("Can't apply the stash (git stash apply): {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        if !stderr.is_empty() {
            return Err(stderr);
        }
    }
    Ok(chosen)
}

/// The commits that the branch it follows doesn't have, or the newest `limit` where it follows none.
pub fn load_rebase_plan(repo: &Path, limit: usize) -> Result<RebasePlan, String> {
    let has = |revision: &str| git_out(repo, &["rev-parse", "--verify", "--quiet", revision]).is_ok_and(|said| said.status.success());
    let before = format!("HEAD~{limit}");
    let base = if has("@{upstream}") {
        Some("@{upstream}".to_owned())
    } else {
        has(&before).then_some(before)
    };
    let range = base.as_ref().map_or_else(|| "HEAD".to_owned(), |base| format!("{base}..HEAD"));
    // Git leaves merges out of a rebase, so they aren't in the plan either.
    let said = git_out(repo, &["log", "--reverse", "--no-merges", "--format=%H%x00%h%x00%s", &range]);
    let said = said.map_err(|error| format!("Can't read the history (git log): {error}"))?;
    let read = |line: &str| {
        let mut parts = line.splitn(3, '\0');
        Some(RebaseCommit::new(parts.next()?, parts.next()?, parts.next()?))
    };
    let commits: Vec<RebaseCommit> = String::from_utf8_lossy(&said.stdout).lines().filter_map(read).collect();
    if commits.is_empty() {
        return Err("All commits of this branch are pushed, so there is nothing to rebase.".to_owned());
    }
    // It is shown under its name.
    let base = base.map(|base| match git_out(repo, &["rev-parse", "--abbrev-ref", &base]) {
        Ok(said) if said.status.success() => Some(String::from_utf8_lossy(&said.stdout).trim().to_owned()).filter(|name| !name.is_empty()).unwrap_or(base),
        _ => base,
    });
    Ok(RebasePlan { repo: repo.to_path_buf(), base, commits })
}

/// A text as a shell takes it for one word.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The plan as git reads it.
#[must_use]
pub fn format_rebase_todo(plan: &RebasePlan) -> String {
    let mut out = String::new();
    for commit in &plan.commits {
        let (keyword, message) = match (commit.action, &commit.message) {
            (RebaseAction::Reword, Some(message)) if message.trim() != commit.subject => ("pick", Some(message.trim())),
            (RebaseAction::Reword, _) => ("pick", None),
            (action, _) => (action.keyword(), None),
        };
        out.push_str(&format!("{keyword} {} {}\n", commit.oid, commit.subject));
        if let Some(message) = message {
            // Git would open an editor for it. The rest of the message stays.
            out.push_str(&format!(
                "exec {{ printf '%s\\n\\n' {}; git log -1 --format=%b; }} | git commit --quiet --amend --allow-empty --no-verify -F -\n",
                quoted(message)
            ));
        }
    }
    out
}

/// Rebases after the plan. It can stop at a conflict, as any rebase does.
pub fn execute_rebase(plan: &RebasePlan) -> Result<(), String> {
    if let Some(why) = plan.why_not() {
        return Err(why.to_owned());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos());
    let file = std::env::temp_dir().join(format!("hex-rebase-{}-{stamp}", std::process::id()));
    std::fs::write(&file, format_rebase_todo(plan)).map_err(|error| format!("Can't write the rebase plan: {error}"))?;
    // Git starts its editor with a shell, on Windows too, and with the name of its list, which this one replaces.
    let editor = format!("cp {}", quoted(&file.to_string_lossy().replace('\\', "/")));
    let base = plan.base.as_deref().unwrap_or("--root");
    let arguments = ["-c", "core.editor=true", "rebase", "--interactive", base];
    let said = process::run_env(&plan.repo, &arguments, None, DEFAULT_TIMEOUT, &[("GIT_EDITOR", "true"), ("GIT_SEQUENCE_EDITOR", &editor)]);
    let _ = std::fs::remove_file(&file);
    if said.ok() { Ok(()) } else { Err(said.said()) }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::test_repository::{make, run};
    use super::*;

    fn said(root: &Path, arguments: &[&str]) -> String {
        String::from_utf8(run(root, arguments, b"")).expect("words")
    }

    #[test]
    fn commits_are_joined_dropped_and_get_another_message() {
        let root = std::env::temp_dir().join(format!("hex-rebase-plan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        make(
            &root,
            &[
                ("main", "Create", &[("a", "1\n")]),
                ("main", "Secnd\n\nWhy it is so.", &[("b", "1\n")]),
                ("main", "Oops", &[("b", "2\n")]),
                ("main", "Never", &[("c", "1\n")]),
            ],
        );
        // It has fewer commits than a plan can have.
        let mut plan = load_rebase_plan(&root, PLANNED_COMMITS).expect("a plan");
        assert_eq!(plan.commits.iter().map(|commit| commit.subject.as_str()).collect::<Vec<_>>(), ["Create", "Secnd", "Oops", "Never"]);
        assert_eq!(plan.base, None);
        plan.commits[1].action = RebaseAction::Reword;
        plan.commits[1].message = Some("It's the \"second\" $one".to_owned());
        plan.commits[2].action = RebaseAction::Fixup;
        plan.commits[3].action = RebaseAction::Drop;
        execute_rebase(&plan).expect("git rebases");
        assert_eq!(said(&root, &["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["It's the \"second\" $one", "Create"]);
        assert_eq!(said(&root, &["log", "-1", "--format=%b"]).trim(), "Why it is so.");
        assert_eq!(said(&root, &["show", "HEAD:b"]), "2\n");
        assert!(!root.join("c").exists());

        // Only what comes after the one that it is told.
        let after = load_rebase_plan(&root, 1).expect("a plan");
        assert_eq!((after.base.as_deref(), after.commits.len()), (Some("HEAD~1"), 1));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn what_git_would_refuse_is_known_before() {
        let commit = |action| RebaseCommit { action, ..RebaseCommit::new("a", "a", "one") };
        let plan = |actions: &[RebaseAction]| RebasePlan { commits: actions.iter().copied().map(commit).collect(), ..RebasePlan::default() };
        use RebaseAction::{Drop, Fixup, Pick, Squash};
        assert_eq!(plan(&[Pick, Squash, Drop]).why_not(), None);
        for refused in [&[Drop, Drop][..], &[Squash, Pick], &[Drop, Fixup, Pick]] {
            assert!(plan(refused).why_not().is_some(), "{refused:?}");
        }
        let mut without_words = plan(&[Pick]);
        without_words.commits[0].message = Some("  ".to_owned());
        assert!(without_words.why_not().is_some());
    }
}
