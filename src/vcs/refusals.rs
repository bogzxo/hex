//! What git refuses, in the words of Hex. Git's own text stays behind "Show details".

use std::path::PathBuf;

use super::repository::IN_THE_STASH;

/// Why something didn't happen, and which files it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub title: String,
    pub text: String,
    /// The files that are in the way, as git names them, from the root of the repository.
    pub files: Vec<PathBuf>,
}

/// The names that belong to what was refused, where git doesn't say them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Names<'a> {
    /// The branch or tag that was to be switched to.
    pub switch: Option<&'a str>,
    /// The branch that was to be deleted.
    pub delete: Option<&'a str>,
}

/// Which files git lists as being in the way.
#[derive(Default)]
struct InTheWay {
    changed: Vec<PathBuf>,
    untracked: Vec<PathBuf>,
}

impl InTheWay {
    /// Git writes a line about a list that ends in a colon, and each file in a line that starts with a tab.
    fn read(said: &str) -> Self {
        let mut found = Self::default();
        let mut is_untracked = None;
        for line in said.lines() {
            if let Some(file) = line.strip_prefix('\t') {
                match is_untracked {
                    Some(true) => found.untracked.push(file.trim_end().into()),
                    Some(false) => found.changed.push(file.trim_end().into()),
                    None => {}
                }
            } else if line.contains("untracked working tree files would be") {
                is_untracked = Some(true);
            } else if line.contains("changes to the following files would be overwritten") {
                is_untracked = Some(false);
            } else {
                is_untracked = None;
            }
        }
        found
    }
}

/// What was refused, as "Can't …" and as the start of a sentence.
fn done(doing: &str, names: Names) -> Option<(String, &'static str)> {
    let (what, it) = match doing {
        "git switch" | "git stash, git switch" => match names.switch {
            Some(name) => return Some((format!("Can't switch to {name}"), "Switching")),
            None => ("switch", "Switching"),
        },
        "git merge" => ("merge", "Merging"),
        "git rebase" => ("rebase", "Rebasing"),
        "git cherry-pick" => ("cherry-pick this commit", "Cherry-picking it"),
        "git revert" => ("revert this commit", "Reverting it"),
        "git stash apply" | "git stash pop" => ("bring the stash back", "Bringing it back"),
        _ if doing.contains("git pull") => ("pull", "Pulling"),
        _ => return None,
    };
    Some((format!("Can't {what}"), it))
}

/// Whether git refused because changes in the working tree would be written over or are in the way.
pub fn local_changes_in_the_way(said: &str) -> bool {
    said.contains("would be overwritten")
        || said.contains("You have unstaged changes")
        || said.contains("Your index contains uncommitted changes")
        || said.contains("cannot pull with rebase")
}

/// Whether the remote turned a push away for having commits the branch has not.
pub fn push_rejected(said: &str) -> bool {
    said.contains("[rejected]") || said.contains("non-fast-forward") || said.contains("fetch first")
}

/// `None` for what Hex has no words of its own for.
pub fn in_words(doing: &str, said: &str, names: Names) -> Option<Refusal> {
    if said.starts_with(IN_THE_STASH) {
        let text = said.split("\n\n").next().unwrap_or(said).to_owned();
        return Some(Refusal { title: "Your changes are in a stash".to_owned(), text, files: Vec::new() });
    }
    if doing.contains("git push") && push_rejected(said) {
        let text = "The remote has commits that aren't here yet. Pull them, then push again.".to_owned();
        return Some(Refusal { title: "Can't push".to_owned(), text, files: Vec::new() });
    }
    if doing == "git branch -d" && said.contains("not fully merged") {
        let title = names.delete.map_or("The branch isn't merged".to_owned(), |name| format!("{name} isn't merged"));
        let text = "Some of its commits aren't merged. If they are in no other branch or tag, deleting it loses them.";
        return Some(Refusal { title, text: text.to_owned(), files: Vec::new() });
    }
    if !local_changes_in_the_way(said) {
        return None;
    }
    let (title, it) = done(doing, names)?;
    let InTheWay { changed, untracked } = InTheWay::read(said);
    let text = match (changed.len(), untracked.len()) {
        (0, 0) => "Some files have changes that aren't committed. Commit or stash them first.".to_owned(),
        (1, 0) => format!("This file has changes that aren't committed. {it} would overwrite them."),
        (_, 0) => format!("These files have changes that aren't committed. {it} would overwrite them."),
        (0, 1) => format!("This file isn't tracked by Git. {it} would overwrite it."),
        (0, _) => format!("These files aren't tracked by Git. {it} would overwrite them."),
        _ => format!("These files are changed or aren't tracked by Git. {it} would overwrite them."),
    };
    Some(Refusal { title, text, files: changed.into_iter().chain(untracked).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: Names = Names { switch: Some("other"), delete: Some("old") };

    #[test]
    fn the_files_in_the_way_are_named_and_gits_words_are_not_repeated() {
        let said = "error: Your local changes to the following files would be overwritten by checkout:\n\tsrc/main.rs\n\ta name.txt\n\
            Please commit your changes or stash them before you switch branches.\n\
            error: The following untracked working tree files would be overwritten by checkout:\n\tnew.rs\n\
            Please move or remove them before you switch branches.\nAborting";
        let told = in_words("git switch", said, NAMES).unwrap();
        assert_eq!(told.title, "Can't switch to other");
        assert_eq!(told.text, "These files are changed or aren't tracked by Git. Switching would overwrite them.");
        assert_eq!(told.files, ["src/main.rs", "a name.txt", "new.rs"].map(PathBuf::from));

        let one = "error: Your local changes to the following files would be overwritten by merge:\n\tmain.rs\nAborting";
        let told = in_words("git pull, git push", one, NAMES).unwrap();
        assert_eq!(told.title, "Can't pull");
        assert_eq!(told.text, "This file has changes that aren't committed. Pulling would overwrite them.");
        assert_eq!(told.files, [PathBuf::from("main.rs")]);
        let new = "error: The following untracked working tree files would be overwritten by merge:\n\tnew.rs\nAborting";
        let told = in_words("git merge", new, NAMES).unwrap();
        assert_eq!(told.text, "This file isn't tracked by Git. Merging would overwrite it.");
    }

    #[test]
    fn what_git_says_without_files_has_words_too() {
        let rebase = "error: cannot rebase: You have unstaged changes.\nerror: Please commit or stash them.";
        let told = in_words("git rebase", rebase, NAMES).unwrap();
        assert_eq!((told.title.as_str(), told.files.len()), ("Can't rebase", 0));
        assert_eq!(told.text, "Some files have changes that aren't committed. Commit or stash them first.");
        let push = " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs";
        assert_eq!(in_words("git push", push, NAMES).unwrap().title, "Can't push");
        let delete = "error: the branch 'old' is not fully merged";
        assert_eq!(in_words("git branch -d", delete, NAMES).unwrap().title, "old isn't merged");
        let stash = format!("{IN_THE_STASH}stash@{{0}} \"mine\", since they did not come back cleanly.\n\nCONFLICT (content)");
        let told = in_words("git stash, git switch", &stash, NAMES).unwrap();
        assert_eq!(told.text, "Your changes are in stash@{0} \"mine\", since they did not come back cleanly.");
        assert_eq!(in_words("git switch", "fatal: invalid reference: nowhere", NAMES), None);
    }
}
