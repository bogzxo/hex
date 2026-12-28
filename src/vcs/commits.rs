//! Commits and stashes that somebody wants to see: as a text, with the files in them, and the two versions of one of those files.

use std::path::{Path, PathBuf};

use super::graph::{GIT_GRAPH_LOG_FORMAT, GitGraphCommit, parse_graph_log};
use super::process::{self, DEFAULT_TIMEOUT};
use super::repository::GitRepository;

/// A commit or a stash as a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownCommit {
    pub hash: String,
    /// What its tab is called.
    pub name: String,
    pub text: String,
    pub files: Vec<ChangedFile>,
}

/// A file that a commit changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// The line of the text that says so, counted from 0.
    pub line: usize,
    /// Its path in the repository before the commit and after it, nothing where it isn't there.
    pub before: Option<String>,
    pub after: Option<String>,
    pub is_text: bool,
}

/// A file as it was before a commit and after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitVersions {
    pub repo: PathBuf,
    pub commit: String,
    pub file: ChangedFile,
    /// Nothing when they are no texts.
    pub texts: Option<[String; 2]>,
}

impl ChangedFile {
    /// The path that it has now, or had when it was there.
    #[must_use]
    pub fn path(&self) -> &str {
        self.after.as_deref().or(self.before.as_deref()).unwrap_or_default()
    }

    /// Its name without the folders.
    #[must_use]
    pub fn name(&self) -> &str {
        self.path().rsplit('/').next().unwrap_or_default()
    }

    /// Reads the lines above the first change of a file, of which `first` starts with `diff`.
    fn of<'a>(line: usize, first: &str, rest: impl Iterator<Item = &'a str>) -> Self {
        let named = named_twice(first).or_else(|| first.strip_prefix("diff --cc ").map(unquoted));
        let mut file = Self { line, before: named.clone(), after: named, is_text: true };
        for said in rest.take_while(|said| !said.starts_with("@@") && !is_start(said)) {
            if let Some(path) = said.strip_prefix("rename from ").or_else(|| said.strip_prefix("copy from ")) {
                file.before = Some(unquoted(path));
            } else if let Some(path) = said.strip_prefix("rename to ").or_else(|| said.strip_prefix("copy to ")) {
                file.after = Some(unquoted(path));
            } else if let Some(path) = said.strip_prefix("--- ") {
                file.before = sided(path, "a/");
            } else if let Some(path) = said.strip_prefix("+++ ") {
                file.after = sided(path, "b/");
            } else if said.starts_with("new file mode ") {
                file.before = None;
            } else if said.starts_with("deleted file mode ") {
                file.after = None;
            } else if said.starts_with("Binary files ") || said.starts_with("GIT binary patch") {
                file.is_text = false;
            }
        }
        file
    }
}

fn is_start(line: &str) -> bool {
    line.starts_with("diff --git ") || line.starts_with("diff --cc ")
}

/// The path of `diff --git a/path b/path`. One of a file that was renamed is said in the lines below.
fn named_twice(line: &str) -> Option<String> {
    let both = line.strip_prefix("diff --git ")?;
    let (one, other) = (both.get(..both.len() / 2)?, both.get(both.len() / 2 + 1..)?);
    let (one, other) = (unquoted(one), unquoted(other));
    let path = one.strip_prefix("a/")?;
    (other.strip_prefix("b/")? == path).then(|| path.to_owned())
}

/// The path of one side, or nothing where there is no file. A tab ends one with spaces in it.
fn sided(said: &str, side: &str) -> Option<String> {
    let path = unquoted(said.strip_suffix('\t').unwrap_or(said));
    if path == "/dev/null" { None } else { Some(path.strip_prefix(side).unwrap_or(&path).to_owned()) }
}

/// A path as it is, without the quotes that git puts around one with an unusual character.
fn unquoted(said: &str) -> String {
    let Some(inner) = said.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) else { return said.to_owned() };
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.bytes().peekable();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b't') => out.push(b'\t'),
            Some(b'n') => out.push(b'\n'),
            Some(b'r') => out.push(b'\r'),
            Some(digit @ b'0'..=b'3') => {
                let mut code = digit - b'0';
                while let Some(next) = bytes.next_if(|next| (b'0'..=b'7').contains(next)) {
                    code = code.wrapping_mul(8).wrapping_add(next - b'0');
                }
                out.push(code);
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The files of a patch that begins with line `from` of `text`.
fn changed_files(text: &str, from: usize) -> Vec<ChangedFile> {
    let lines: Vec<&str> = text.lines().collect();
    let starts = (from..lines.len()).filter(|&line| is_start(lines[line]));
    starts.map(|line| ChangedFile::of(line, lines[line], lines[line + 1..].iter().copied())).collect()
}

/// Whether `text` can be the start of a commit's hash. Git takes no shorter one.
pub(super) fn is_hash(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl GitRepository {
    fn said(&self, arguments: &[&str]) -> Result<String, String> {
        let said = process::run(self.root(), arguments, None, DEFAULT_TIMEOUT);
        if said.ok() { Ok(said.output) } else { Err(said.said()) }
    }

    /// Who made a commit, when and why, and its patch.
    pub fn show_commit(&self, hash: &str) -> Result<ShownCommit, String> {
        process::validate_ref(hash)?;
        // The message can have a line that looks like the start of a patch.
        let format = "--format=%H%x00%h %s%x00%H%n%an <%ae>%n%ad%n%n%B%x00";
        let said = self.said(&["show", "--stat", "--patch", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", format, hash])?;
        let mut parts = said.splitn(4, '\0');
        let mut next = || parts.next().ok_or_else(|| format!("Git said nothing about {hash}."));
        let (hash, name, about, patch) = (next()?, next()?, next()?, next()?);
        let text = format!("{about}{patch}");
        let files = changed_files(&text, about.lines().count());
        Ok(ShownCommit { hash: hash.to_owned(), name: name.trim_end().to_owned(), text, files })
    }

    /// The same of a stash, which is a commit too.
    pub fn stash_show(&self, index: usize) -> Result<ShownCommit, String> {
        let spec = format!("stash@{{{index}}}");
        let about = self.said(&["log", "--max-count=1", "--format=%H%x00%s", &spec, "--"])?;
        let (hash, message) = about.trim_end().split_once('\0').ok_or_else(|| format!("There is no {spec}."))?;
        let patch =
            self.said(&["stash", "show", "-p", "--no-color", "--include-untracked", "--src-prefix=a/", "--dst-prefix=b/", &spec])?;
        let text = format!("{spec}\n{message}\n\n{patch}");
        let files = changed_files(&text, 3);
        Ok(ShownCommit { hash: hash.to_owned(), name: format!("Stash: {message}"), text, files })
    }

    /// All commits whose hash starts with `start`, whichever branch they are on, and also those on none any more.
    pub fn commits_by_hash(&self, start: &str) -> Result<Vec<GitGraphCommit>, String> {
        if !is_hash(start) {
            return Ok(Vec::new());
        }
        // There are files and folders among them, which the log passes over.
        let objects = self.said(&["rev-parse", &format!("--disambiguate={start}")])?;
        if objects.trim().is_empty() {
            return Ok(Vec::new());
        }
        let format = format!("--format={GIT_GRAPH_LOG_FORMAT}");
        let arguments = ["log", "--no-walk=unsorted", "--decorate=short", &format, "--stdin"];
        let said = process::run(self.root(), &arguments, Some(&objects), DEFAULT_TIMEOUT);
        if !said.ok() {
            return Err(said.said());
        }
        // A tag has a hash of its own, and leads to a commit with another one.
        let mut commits = parse_graph_log(&said.output);
        commits.retain(|commit| commit.hash.starts_with(start));
        Ok(commits)
    }

    /// The two texts of `file` in a commit. `None` when they are no texts.
    pub fn commit_versions(&self, commit: &str, file: &ChangedFile) -> Result<Option<[String; 2]>, String> {
        process::validate_ref(commit)?;
        let there = |revisions: &[&str], path: Option<&String>| {
            let Some(path) = path else { return Ok(Some(String::new())) };
            let bytes = revisions.iter().find_map(|revision| self.bytes_of(&format!("{revision}:{path}")));
            let bytes = bytes.ok_or_else(|| format!("Git doesn't have {path} of {commit} any more."))?;
            let text = self.text_of(&bytes, &self.root().join(Path::new(path))).0;
            Ok::<_, String>((!text.contains('\0')).then_some(text))
        };
        let (parent, new_files) = (format!("{commit}^1"), format!("{commit}^3"));
        let before = there(&[&parent], file.before.as_ref())?;
        // The new files of a stash are in a commit of their own.
        let after = there(&[commit, &new_files], file.after.as_ref())?;
        Ok(before.zip(after).map(|(before, after)| [before, after]))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::test_repository::{make, run};
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("hex-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        root
    }

    fn git(root: &Path, arguments: &[&str]) -> String {
        String::from_utf8(run(root, arguments, b"")).expect("words")
    }

    #[test]
    fn the_files_of_a_patch_are_found_with_their_names() {
        let patch = "a message\ndiff --git a/no b/no\n\
                     \ndiff --git a/src/a b.rs b/src/a b.rs\nindex 1..2 100644\n--- a/src/a b.rs\t\n+++ b/src/a b.rs\t\n@@ -1 +1 @@\n--- a/that\n+++ b/this\n\
                     diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n\
                     diff --git a/empty b/empty\nnew file mode 100644\nindex 0..0\n\
                     diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
                     diff --git a/one.png b/one.png\nindex 1..2 100644\nBinary files a/one.png and b/one.png differ\n\
                     diff --git \"a/a\\tb\\303\\274\" \"b/a\\tb\\303\\274\"\nold mode 100644\nnew mode 100755\n\
                     diff --cc both.rs\nindex 1,2..3\n--- a/both.rs\n+++ b/both.rs\n@@@ -1,1 -1,1 +1,1 @@@\n";
        let found = changed_files(patch, 2);
        let said: Vec<_> = found.iter().map(|file| (file.line, file.before.as_deref(), file.after.as_deref(), file.is_text)).collect();
        assert_eq!(
            said,
            [
                (3, Some("src/a b.rs"), Some("src/a b.rs"), true),
                (10, Some("old.rs"), Some("new.rs"), true),
                (14, None, Some("empty"), true),
                (17, Some("gone.txt"), None, true),
                (23, Some("one.png"), Some("one.png"), false),
                (26, Some("a\tb\u{fc}"), Some("a\tb\u{fc}"), true),
                (29, Some("both.rs"), Some("both.rs"), true),
            ]
        );
        assert_eq!((found[0].name(), found[3].name()), ("a b.rs", "gone.txt"));
    }

    #[test]
    fn a_commit_is_shown_under_its_title_and_its_files_have_two_versions() {
        let root = scratch("shown-commit");
        make(&root, &[("main", "First, diff --git a/x b/x", &[("a.rs", "one\ntwo\n")]), ("main", "Second one", &[("a.rs", "one\n2\n"), ("b.rs", "new\n")])]);
        let repository = GitRepository::new(&root);
        let head = git(&root, &["rev-parse", "HEAD"]);
        let shown = repository.show_commit("HEAD").expect("the commit");
        assert_eq!(shown.hash, head.trim());
        let (short, title) = shown.name.split_once(' ').expect("the hash and the title");
        assert!(head.starts_with(short) && short.len() >= 4, "{short}");
        assert_eq!(title, "Second one");
        assert!(!shown.text.contains('\0'));
        let lines: Vec<&str> = shown.text.lines().collect();
        for file in &shown.files {
            assert!(lines[file.line].contains(file.path()), "{}", lines[file.line]);
        }
        assert_eq!(shown.files.iter().map(ChangedFile::path).collect::<Vec<_>>(), ["a.rs", "b.rs"]);
        let texts = |at: usize| repository.commit_versions(&shown.hash, &shown.files[at]).expect("both are there");
        assert_eq!(texts(0), Some(["one\ntwo\n".to_owned(), "one\n2\n".to_owned()]));
        assert_eq!(texts(1), Some([String::new(), "new\n".to_owned()]));

        // The first commit has none before it.
        let first = repository.show_commit("HEAD~1").expect("the first commit");
        assert_eq!(first.files.len(), 1);
        let versions = repository.commit_versions(&first.hash, &first.files[0]);
        assert_eq!(versions, Ok(Some([String::new(), "one\ntwo\n".to_owned()])));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stash_is_shown_with_its_new_files() {
        let root = scratch("shown-stash");
        make(&root, &[("main", "first", &[("a.rs", "one\n")])]);
        fs::write(root.join("a.rs"), "two\n").expect("a change");
        fs::write(root.join("new.rs"), "new\n").expect("a new file");
        git(&root, &["stash", "push", "--include-untracked", "-m", "for later"]);
        let repository = GitRepository::new(&root);
        let shown = repository.stash_show(0).expect("the stash");
        assert_eq!(shown.name, "Stash: On main: for later");
        assert_eq!(shown.files.iter().map(ChangedFile::path).collect::<Vec<_>>(), ["a.rs", "new.rs"]);
        let texts = |at: usize| repository.commit_versions(&shown.hash, &shown.files[at]).expect("both are there");
        assert_eq!(texts(0), Some(["one\n".to_owned(), "two\n".to_owned()]));
        assert_eq!(texts(1), Some([String::new(), "new\n".to_owned()]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_commit_is_found_by_the_start_of_its_hash_wherever_it_is() {
        let root = scratch("by-hash");
        make(&root, &[("main", "first", &[("a.rs", "one\n")]), ("other", "aside", &[("b.rs", "b\n")]), ("main", "second", &[("a.rs", "two\n")])]);
        let repository = GitRepository::new(&root);
        for (name, subject) in [("main~1", "first"), ("other", "aside"), ("main", "second")] {
            let hash = git(&root, &["rev-parse", name]).trim().to_owned();
            for start in [&hash[..10], &hash] {
                let found = repository.commits_by_hash(start).expect("git looks");
                assert_eq!(found.iter().map(|commit| commit.subject.as_str()).collect::<Vec<_>>(), [subject], "{start}");
            }
        }
        // A file has a hash as well, and a branch can be called like one.
        let file = git(&root, &["rev-parse", "main:a.rs"]);
        assert_eq!(repository.commits_by_hash(file.trim()), Ok(Vec::new()));
        git(&root, &["branch", "decade"]);
        assert!(repository.commits_by_hash("decade").expect("git looks").iter().all(|commit| commit.hash.starts_with("decade")));
        assert_eq!(repository.commits_by_hash("no hash"), Ok(Vec::new()));
        let _ = fs::remove_dir_all(&root);
    }
}
