//! What the two sides of a merge are called, and which commits each of them has.

use std::path::Path;

use super::graph::{GIT_GRAPH_LOG_FORMAT, GitGraphCommit, parse_graph_log};
use super::merge::{GitOperation, MergeSideName, find_conflicts};
use super::process::{self, DEFAULT_TIMEOUT};
use super::repository::GitRepository;
use super::trust;

/// How many commits of a side are asked for. Nobody reads more of them while merging.
pub const SIDE_COMMITS: usize = 50;

/// The commits that only one side has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeCommits {
    /// Which two commits these are between, so that they are only read again for others.
    pub of: [String; 2],
    pub mine: Vec<GitGraphCommit>,
    pub theirs: Vec<GitGraphCommit>,
}

/// The branch in a message such as `Merge branch 'gate' into main`.
#[must_use]
pub fn merged_name(message: &str) -> Option<&str> {
    let first = message.lines().next()?;
    first.split_once('\'')?.1.split_once('\'').map(|(name, _)| name)
}

/// The name of a branch without the folder git keeps it in.
fn branch(name: &str) -> &str {
    let name = name.trim();
    name.strip_prefix("refs/heads/").unwrap_or(name)
}

fn short(hash: &str) -> String {
    hash.trim().chars().take(7).collect()
}

impl GitRepository {
    /// A file of git's own folder of this work tree, such as `MERGE_HEAD`.
    fn own_file(&self, name: &str) -> Option<String> {
        let own = trust::at_hand(self.root())?.own;
        std::fs::read_to_string(own.join(name)).ok()
    }

    /// The branch that is checked out, or the beginning of the commit's hash.
    fn at(&self) -> String {
        let head = self.own_file("HEAD").unwrap_or_default();
        match head.strip_prefix("ref:") {
            Some(name) => branch(name).to_owned(),
            None => short(&head),
        }
    }

    /// The title of the newest commit in `commits` that changed `file`.
    fn title_of(&self, commits: &str, file: &str) -> Option<String> {
        let arguments = ["log", "-1", "--format=%s", "--end-of-options", commits, "--", file];
        let done = process::run(self.root(), &arguments, None, DEFAULT_TIMEOUT);
        Some(done.output.trim().to_owned()).filter(|title| done.ok() && !title.is_empty())
    }

    /// What the own side and the other one are called where a merge stopped at `file`, and what they had in common.
    pub(super) fn sides_of(&self, file: &str) -> [MergeSideName; 3] {
        let standing = self.standing();
        let with = |said: &str, title: Option<String>| match title {
            Some(title) => format!("{said} \u{b7} {title}"),
            None => said.to_owned(),
        };
        let here = self.at();
        let hash = |name: &str| self.own_file(name).map(|hash| hash.trim().to_owned()).filter(|hash| !hash.is_empty());
        let (mine, theirs) = match standing.operation {
            GitOperation::Merging => {
                let named = standing.merge_message.as_deref().and_then(merged_name).map(str::to_owned);
                let name = named.or_else(|| hash("MERGE_HEAD").map(|hash| short(&hash))).unwrap_or_else(|| "the other branch".to_owned());
                (
                    MergeSideName::new(here, with("yours", self.title_of("MERGE_HEAD..HEAD", file))),
                    MergeSideName::new(name, with("theirs", self.title_of("HEAD..MERGE_HEAD", file))),
                )
            }
            // Git goes to where the commits are put and takes over one after the other, so its sides are the other way round.
            GitOperation::Rebasing => {
                let onto = ["rebase-merge/onto_name", "rebase-merge/onto", "rebase-apply/onto"].into_iter().find_map(hash);
                let is_hash = |name: &str| name.len() >= 40 && name.bytes().all(|letter| letter.is_ascii_hexdigit());
                let onto = onto.map(|name| if is_hash(&name) { short(&name) } else { branch(&name).to_owned() });
                let topic = ["rebase-merge/head-name", "rebase-apply/head-name"].into_iter().find_map(hash);
                let topic = topic.map_or_else(|| "your branch".to_owned(), |name| branch(&name).to_owned());
                (
                    MergeSideName::new(onto.unwrap_or(here), with("where yours are put", self.title_of("HEAD", file))),
                    MergeSideName::new(topic, with("yours", self.title_of("REBASE_HEAD", file))),
                )
            }
            GitOperation::CherryPicking => {
                let name = hash("CHERRY_PICK_HEAD").map_or_else(|| "the commit".to_owned(), |hash| short(&hash));
                (
                    MergeSideName::new(here, with("yours", self.title_of("HEAD", file))),
                    MergeSideName::new(name, with("the commit", self.title_of("CHERRY_PICK_HEAD", file))),
                )
            }
            GitOperation::Reverting => {
                let title = self.title_of("REVERT_HEAD", file).unwrap_or_else(|| "the commit".to_owned());
                (
                    MergeSideName::new(here, with("yours", self.title_of("HEAD", file))),
                    MergeSideName::new("Before", format!("without \"{title}\"")),
                )
            }
            // A stash that was put back, for instance.
            GitOperation::None => (MergeSideName::new(here, "yours"), MergeSideName::new("Incoming", "what was put on top")),
        };
        [mine, theirs, MergeSideName::new("Before", "what both began with")]
    }

    /// The commits that each side of a merge has and the other one hasn't, for the commit `head` that is checked out. `None` while
    /// nothing is merged, and when they are those between `known`.
    pub(super) fn merge_commits(&self, head: &str, known: Option<&[String; 2]>) -> Option<MergeCommits> {
        let theirs = self.own_file("MERGE_HEAD")?.lines().next()?.trim().to_owned();
        let of = [head.to_owned(), theirs];
        if known == Some(&of) {
            return None;
        }
        let format = format!("--format={GIT_GRAPH_LOG_FORMAT}");
        let between = |from: &str, to: &str| {
            let (most, range) = (format!("--max-count={SIDE_COMMITS}"), format!("{from}..{to}"));
            let arguments = ["log", &most, "--decorate=short", &format, "--end-of-options", &range, "--"];
            let done = process::run(self.root(), &arguments, None, DEFAULT_TIMEOUT);
            if done.ok() { parse_graph_log(&done.output) } else { Vec::new() }
        };
        let (mine, theirs) = (between(&of[1], &of[0]), between(&of[0], &of[1]));
        Some(MergeCommits { of, mine, theirs })
    }

}

/// The largest file whose conflicts are counted for the panel. People write nothing longer.
const MOST_BYTES: u64 = 4 << 20;

/// How many conflicts a merge has left in a file. `None` where that isn't known from its text.
pub(super) fn conflicts_in(path: &Path) -> Option<usize> {
    let is_small = std::fs::metadata(path).ok()?.len() <= MOST_BYTES;
    let bytes = is_small.then(|| std::fs::read(path).ok()).flatten()?;
    let lines: Vec<String> = String::from_utf8_lossy(&bytes).lines().map(str::to_owned).collect();
    Some(find_conflicts(&lines).len()).filter(|count| *count > 0)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use horizon_tooling::process::hidden;

    use super::*;
    use crate::vcs::test_repository::make;

    #[test]
    fn both_sides_have_names_and_their_commits() {
        let folder = std::env::temp_dir().join(format!("hex-merge-sides-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        make(&folder, &[
            ("main", "one", &[("a.txt", "one\n"), ("b.txt", "one\n")]),
            ("other", "The gate sinks deeper", &[("a.txt", "theirs\n")]),
            ("other", "Something else", &[("b.txt", "two\n")]),
            ("main", "The gate takes longer", &[("a.txt", "ours\n")]),
        ]);
        let hex = GitRepository::new(&folder);
        let head = |hex: &GitRepository| hex.status().expect("a status").commit.expect("a commit");
        assert_eq!(hex.merge_commits(&head(&hex), None), None, "nothing is merged");
        let stops = |arguments: &[&str]| {
            let done = hidden("git").args(arguments).current_dir(&folder).output().expect("git runs");
            assert!(!done.status.success(), "git {arguments:?}: {done:?}");
        };
        let side = |name: &str, says: &str| MergeSideName::new(name, says);
        let both = |hex: &GitRepository| {
            let [mine, theirs, _] = hex.sides_of("a.txt");
            [mine, theirs]
        };

        stops(&["merge", "-q", "other"]);
        let wanted = [side("main", "yours \u{b7} The gate takes longer"), side("other", "theirs \u{b7} The gate sinks deeper")];
        assert_eq!(both(&hex), wanted);
        let commits = hex.merge_commits(&head(&hex), None).expect("a merge");
        let titles = |commits: &[GitGraphCommit]| commits.iter().map(|commit| commit.subject.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&commits.mine), ["The gate takes longer"]);
        assert_eq!(titles(&commits.theirs), ["Something else", "The gate sinks deeper"]);
        assert_eq!(hex.merge_commits(&head(&hex), Some(&commits.of)), None, "they are known");
        assert_eq!(conflicts_in(&folder.join("a.txt")), Some(1));
        assert_eq!((conflicts_in(&folder.join("b.txt")), conflicts_in(&folder.join("none"))), (None, None));

        let abort = |operation: GitOperation| hex.abort_operation(operation).expect("it goes back");
        abort(GitOperation::Merging);
        stops(&["cherry-pick", "other~1"]);
        let [mine, theirs] = both(&hex);
        assert_eq!((&*mine.name, &*theirs.says), ("main", "the commit \u{b7} The gate sinks deeper"));
        assert_eq!(theirs.name.len(), 7, "{theirs:?}");
        abort(GitOperation::CherryPicking);
        stops(&["rebase", "-q", "other"]);
        let [mine, theirs] = both(&hex);
        assert_eq!(theirs, side("main", "yours \u{b7} The gate takes longer"));
        assert_eq!(mine.says, "where yours are put \u{b7} The gate sinks deeper");
        abort(GitOperation::Rebasing);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_branch_is_read_out_of_the_message_of_git() {
        assert_eq!(merged_name("Merge branch 'slower-gate'\n\nConflicts:"), Some("slower-gate"));
        assert_eq!(merged_name("Merge remote-tracking branch 'origin/main' into topic"), Some("origin/main"));
        assert_eq!(merged_name("Bring the gate's sounds"), None);
        assert_eq!(merged_name(""), None);
    }
}
