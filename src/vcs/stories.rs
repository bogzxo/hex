//! Suggested commits: the unstaged files sorted into groups that belong together, by facts read
//! from their changes. A name replaced in several files is one group, changed test files another,
//! changed values of `.hor` prefabs, scenes and layouts a third, and the rest the last.
//!
//! The work runs on its own thread once the changes have stopped moving. Only paths and titles are
//! kept; the text of the files is dropped as soon as its facts are read. Nothing is staged here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::hidl_structural::{is_meaning_path, semantic_changes};
use super::line_diff;

/// The most files looked at; a larger change set gets no suggestions.
const MOST_FILES: usize = 200;
/// The largest file whose text is read.
const MOST_FILE_BYTES: u64 = 128 * 1024;
/// The most renamed pairs remembered for one file.
const MOST_PAIRS: usize = 64;
/// How long the changes have to stand before they are read, in seconds.
const SETTLE_SECONDS: f32 = 1.5;
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// One group of files that could be committed together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitStory {
    /// What the group is, also offered as the commit message.
    pub title: String,
    /// The repository-relative files, one in a line, for a tooltip.
    pub detail: String,
    pub paths: Vec<PathBuf>,
}

/// An unstaged file to sort.
#[derive(Debug, Clone)]
pub struct StoryFile {
    pub path: PathBuf,
    /// Not in the index yet.
    pub untracked: bool,
}

/// What one file's change says about itself.
#[derive(Debug, Default)]
struct FileFacts {
    path: PathBuf,
    relative: String,
    renames: HashSet<(String, String)>,
    /// Lines changed beyond the renames.
    other_edits: bool,
    test: bool,
    added_only: bool,
    /// The entities of a `.hor` asset whose values changed.
    tuned: Vec<String>,
}

fn is_test_path(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    let mut parts = lower.rsplit('/');
    let name = parts.next().unwrap_or_default();
    parts.any(|folder| folder == "test" || folder == "tests")
        || name.starts_with("test_")
        || [".test.", "_test.", "_tests.", ".spec."]
            .iter()
            .any(|mark| name.contains(mark))
        || relative.ends_with("Tests.cs")
}

/// The identifiers of a line, and what is between them.
fn tokens(line: &str) -> impl Iterator<Item = &str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = line;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let end = rest.find(|c| word(c) != word(first)).unwrap_or(rest.len());
        let (token, after) = rest.split_at(end);
        rest = after;
        Some(token)
    })
}

/// The names replaced between two versions of a line, `None` when more than names differ.
fn renamed_in<'a>(before: &'a str, after: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let is_name = |token: &str| {
        token
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
    };
    let (mut old, mut new) = (tokens(before), tokens(after));
    let mut pairs = Vec::new();
    loop {
        match (old.next(), new.next()) {
            (None, None) => return Some(pairs),
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) if is_name(a) && is_name(b) => pairs.push((a, b)),
            _ => return None,
        }
    }
}

fn facts_of(path: PathBuf, relative: String, before: &str, after: &str) -> FileFacts {
    let mut facts = FileFacts {
        test: is_test_path(&relative),
        added_only: true,
        ..FileFacts::default()
    };
    if is_meaning_path(&path) && !before.is_empty() {
        for change in semantic_changes(before, after) {
            if !change.entity.is_empty() && !facts.tuned.contains(&change.entity) {
                facts.tuned.push(change.entity);
            }
        }
    }
    let old = line_diff::lines(before);
    let new = line_diff::lines(after);
    for hunk in line_diff::diff(&line_diff::as_strs(&old), &line_diff::as_strs(&new)) {
        if hunk.old_count > 0 && !before.is_empty() {
            facts.added_only = false;
        }
        if hunk.old_count != hunk.new_count {
            facts.other_edits = true;
            continue;
        }
        for offset in 0..hunk.old_count {
            let (Some(a), Some(b)) = (
                old.get(hunk.old_start + offset),
                new.get(hunk.new_start + offset),
            ) else {
                continue;
            };
            match renamed_in(a, b) {
                Some(pairs) => {
                    for (from, to) in pairs {
                        if facts.renames.len() < MOST_PAIRS {
                            facts.renames.insert((from.to_owned(), to.to_owned()));
                        }
                    }
                }
                None => facts.other_edits = true,
            }
        }
    }
    facts.path = path;
    facts.relative = relative;
    facts
}

fn story(title: String, files: &[FileFacts], note: &str) -> CommitStory {
    let mut detail = String::new();
    for file in files {
        detail.push_str(&file.relative);
        detail.push('\n');
    }
    detail.push_str(note);
    CommitStory {
        title,
        detail: detail.trim_end().to_owned(),
        paths: files.iter().map(|file| file.path.clone()).collect(),
    }
}

/// Sorts the files, each into one story. Nothing is suggested when all there is to say is "the
/// rest".
fn cluster(mut files: Vec<FileFacts>) -> Vec<CommitStory> {
    let mut stories = Vec::new();

    // Names replaced the same way in two files or more, the widest spread first
    let mut spread: HashMap<&(String, String), usize> = HashMap::new();
    for file in &files {
        for pair in &file.renames {
            *spread.entry(pair).or_default() += 1;
        }
    }
    let mut pairs: Vec<((String, String), usize)> = spread
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .map(|(pair, count)| (pair.clone(), count))
        .collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (pair, _) in pairs {
        let (with, without): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|f| f.renames.contains(&pair));
        files = without;
        if with.len() < 2 {
            files.extend(with);
            continue;
        }
        let mixed = with.iter().any(|f| f.other_edits);
        stories.push(story(
            format!("Rename {} to {}", pair.0, pair.1),
            &with,
            if mixed {
                "Some of these files also contain other changes."
            } else {
                ""
            },
        ));
    }

    let (tests, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.test);
    if !tests.is_empty() {
        let added = tests.iter().all(|f| f.added_only);
        let title = if added { "Add tests" } else { "Update tests" };
        stories.push(story(title.to_owned(), &tests, ""));
    }

    let (tuned, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| !f.tuned.is_empty());
    if !tuned.is_empty() {
        let mut entities: Vec<&str> = Vec::new();
        for name in tuned.iter().flat_map(|f| &f.tuned) {
            if !entities.contains(&name.as_str()) {
                entities.push(name);
            }
        }
        let title = match entities.as_slice() {
            [one] => format!("Tune {one}"),
            [one, two] => format!("Tune {one} and {two}"),
            [one, more @ ..] => format!("Tune {one} and {} others", more.len()),
            [] => "Tune values".to_owned(),
        };
        stories.push(story(title, &tuned, ""));
    }

    if stories.is_empty() {
        return stories;
    }
    if !rest.is_empty() {
        stories.push(story("Other changes".to_owned(), &rest, ""));
    }
    stories
}

/// Reads the files of `root` and sorts them. Runs git and the disk: not for the UI thread.
fn build(root: &Path, files: &[StoryFile]) -> Vec<CommitStory> {
    let mut facts = Vec::with_capacity(files.len());
    for file in files {
        if file.path.is_dir() {
            continue;
        }
        let relative = file
            .path
            .strip_prefix(root)
            .unwrap_or(&file.path)
            .to_string_lossy()
            .replace('\\', "/");
        let small = std::fs::metadata(&file.path).is_ok_and(|m| m.len() <= MOST_FILE_BYTES);
        let after = small
            .then(|| std::fs::read_to_string(&file.path).ok())
            .flatten();
        let before = if file.untracked {
            Some(String::new())
        } else {
            let shown =
                super::process::run(root, &["show", &format!(":{relative}")], None, GIT_TIMEOUT);
            (shown.ok() && shown.output.len() as u64 <= MOST_FILE_BYTES).then_some(shown.output)
        };
        let gone = !file.path.exists();
        facts.push(match (before, after) {
            (Some(before), Some(after)) => facts_of(file.path.clone(), relative, &before, &after),
            (Some(before), None) if gone => facts_of(file.path.clone(), relative, &before, ""),
            // Too large or not text: only its path says something
            _ => FileFacts {
                test: is_test_path(&relative),
                path: file.path.clone(),
                relative,
                other_edits: true,
                ..FileFacts::default()
            },
        });
    }
    cluster(facts)
}

/// Keeps the suggestions of one repository current. Call [`StoryBoard::tick`] while the Changes
/// tab is on screen.
#[derive(Default)]
pub struct StoryBoard {
    /// What the changes looked like at the last tick, and for how long.
    seen: Option<u64>,
    waited: f32,
    /// What the running or finished work was made for.
    built: Option<u64>,
    job: Option<Receiver<Vec<CommitStory>>>,
    stories: Vec<CommitStory>,
}

impl StoryBoard {
    #[must_use]
    pub fn stories(&self) -> &[CommitStory] {
        &self.stories
    }

    /// Whether another tick is needed before anything changes on screen.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.seen != self.built
    }

    /// `signature` changes whenever the unstaged files might have. `unstaged` is asked for the
    /// repository and its files once they have stood still. `true` when the stories changed.
    pub fn tick(
        &mut self,
        signature: Option<u64>,
        dt: f32,
        unstaged: impl FnOnce() -> Option<(PathBuf, Vec<StoryFile>)>,
    ) -> bool {
        let mut changed = false;
        if self.seen != signature {
            self.seen = signature;
            self.waited = 0.0;
            self.job = None;
            // Old suggestions would name files that may be staged or gone by now
            changed = !self.stories.is_empty();
            self.stories.clear();
        }
        if let Some(job) = &self.job
            && let Ok(stories) = job.try_recv()
        {
            self.job = None;
            changed |= self.stories != stories;
            self.stories = stories;
        }
        if self.seen == self.built && (self.job.is_some() || changed) {
            return changed;
        }
        if self.seen != self.built {
            self.waited += dt;
            if self.waited >= SETTLE_SECONDS {
                self.built = self.seen;
                if let Some((root, files)) = unstaged()
                    && (2..=MOST_FILES).contains(&files.len())
                {
                    let (send, receive) = crate::answers::channel();
                    self.job = Some(receive);
                    std::thread::spawn(move || {
                        // the view may be gone by now
                        let _ = send.send(build(&root, &files));
                    });
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, before: &str, after: &str) -> FileFacts {
        facts_of(PathBuf::from(path), path.to_owned(), before, after)
    }

    #[test]
    fn a_rename_across_files_is_one_story_and_the_rest_another() {
        let stories = cluster(vec![
            file("src/a.rs", "let hp = 1;\n", "let health = 1;\n"),
            file("src/b.rs", "hp -= 2;\n", "health -= 2;\n"),
            file("src/c.rs", "x\n", "x\ny\n"),
        ]);
        let titles: Vec<&str> = stories.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Rename hp to health", "Other changes"]);
        assert_eq!(stories[0].paths.len(), 2);
    }

    #[test]
    fn plain_edits_alone_suggest_nothing() {
        assert!(
            cluster(vec![
                file("a.rs", "x\n", "y = 1\n"),
                file("b.rs", "", "z\n")
            ])
            .is_empty()
        );
    }
}
