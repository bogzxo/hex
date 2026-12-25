//! A cheap look at where a repository's refs are, to notice a commit, checkout, pull or stash that
//! something other than Hex made. It reads a few small files and never starts git.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::harmless::leads_elsewhere;
use super::layout::is_link_elsewhere;

/// What the files behind HEAD, the branch it is on, the packed refs and the stash looked like. Two
/// equal stamps mean that no commit, checkout, pull or stash happened in between.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RefsStamp {
    head: String,
    files: [Option<(SystemTime, u64)>; 7],
}

impl RefsStamp {
    /// Reads the stamp of the repository whose work tree is `root`. A folder that is not a
    /// repository gives the empty stamp.
    pub(super) fn read(root: &Path) -> Self {
        let Some((git, common)) = git_folders(root) else {
            return Self::default();
        };
        let head = fs::read_to_string(git.join("HEAD")).unwrap_or_default();
        let branch = head
            .strip_prefix("ref:")
            .map(|name| common.join(name.trim()));
        let mark = |path: &Path| {
            let meta = fs::metadata(path).ok()?;
            Some((meta.modified().ok()?, meta.len()))
        };
        Self {
            files: [
                mark(&git.join("logs/HEAD")),
                branch.as_deref().and_then(mark),
                mark(&common.join("packed-refs")),
                mark(&common.join("refs/stash")),
                mark(&common.join("logs/refs/stash")),
                mark(&git.join("FETCH_HEAD")),
                mark(&common.join("reftable/tables.list")),
            ],
            head,
        }
    }
}

/// What git takes off the end of a path in a file. A space belongs to the name.
pub(super) const LINE_ENDS: [char; 2] = ['\r', '\n'];

/// The git folder of a work tree and the one it shares. A linked work tree has its own HEAD, and shares the branches,
/// the stash and the config. `None` also if one of them is on another computer, which nobody should ask without need.
pub(super) fn git_folders(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let git = git_folder(root)?;
    if is_link_elsewhere(root, &git.join("commondir")) {
        return None;
    }
    let common = match fs::read(git.join("commondir")) {
        // `None` if it isn't text, since git reads it all the same and would then know a folder that Hex doesn't.
        Ok(shared) => git.join(String::from_utf8(shared).ok()?.trim_end_matches(LINE_ENDS)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => git.clone(),
        Err(_) => return None,
    };
    (!leads_elsewhere(root, &common)).then_some((git, common))
}

/// Whether git takes it for a repository and doesn't go on looking further up.
pub(super) fn is_whole(own: &Path, common: &Path) -> bool {
    let has_link = |folder: &Path, name: &str| is_link_elsewhere(folder, &folder.join(name));
    if has_link(own, "HEAD") || has_link(common, "objects") || has_link(common, "refs") {
        return false;
    }
    let head = fs::read_to_string(own.join("HEAD")).unwrap_or_default();
    let head = head.trim_end();
    // Git doesn't follow a link as HEAD to what stands in it, and takes a folder that it can't enter for none.
    let is_file = fs::symlink_metadata(own.join("HEAD")).is_ok_and(|head| head.is_file());
    let can_enter = |name: &str| common.join(name).join(".").is_dir();
    let names_a_commit = head.len() >= 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_file && (names_a_commit || head.starts_with("ref: refs/")) && can_enter("objects") && can_enter("refs")
}

/// The git folder of a work tree: `.git`, or the folder a `.git` file points to (a linked work tree
/// or a submodule).
fn git_folder(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    if is_link_elsewhere(root, &git) {
        return None;
    }
    if git.is_dir() {
        return Some(git);
    }
    let text = fs::read_to_string(&git).ok()?;
    let folder = root.join(text.strip_prefix("gitdir: ")?.trim_end_matches(LINE_ENDS));
    (!leads_elsewhere(root, &folder)).then_some(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stamp_changes_with_commits_checkouts_and_stashes_only() {
        let root = std::env::temp_dir().join(format!("hex-refs-stamp-{}", std::process::id()));
        let git = root.join(".git");
        fs::create_dir_all(git.join("refs/heads")).unwrap();
        fs::create_dir_all(git.join("logs")).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git.join("refs/heads/main"), "a").unwrap();
        let start = RefsStamp::read(&root);
        assert_ne!(start, RefsStamp::default());

        fs::write(git.join("index"), "staged").unwrap();
        assert_eq!(RefsStamp::read(&root), start, "staging moves no ref");

        fs::write(git.join("refs/heads/main"), "bb").unwrap();
        let committed = RefsStamp::read(&root);
        assert_ne!(committed, start);

        fs::write(git.join("refs/stash"), "s").unwrap();
        let stashed = RefsStamp::read(&root);
        assert_ne!(stashed, committed);

        fs::write(git.join("HEAD"), "ref: refs/heads/other\n").unwrap();
        assert_ne!(RefsStamp::read(&root), stashed);

        // A linked work tree: its `.git` is a file, and the branches are in the shared folder.
        let tree = root.join("tree");
        let own = git.join("worktrees/tree");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join(".git"), "gitdir: ../.git/worktrees/tree\n").unwrap();
        fs::write(own.join("commondir"), "../..\n").unwrap();
        fs::write(own.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let linked = RefsStamp::read(&tree);
        fs::write(git.join("refs/heads/main"), "ccc").unwrap();
        assert_ne!(RefsStamp::read(&tree), linked);

        assert_eq!(RefsStamp::read(&root.join("nothing")), RefsStamp::default());
        fs::remove_dir_all(&root).unwrap();
    }
}
