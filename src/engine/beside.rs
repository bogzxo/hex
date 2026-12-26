//! The way to the disk for what a document has beside its text: the masks of its grounds and the heights of its terrains. Both
//! are written on threads, because a large one takes a tenth of a second, and both have a copy for a Hex after a crash.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long a copy may lie there that nobody came back for.
const FORGOTTEN: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Something that a document has beside its text.
pub(super) trait Beside {
    /// What is written. A copy of it costs next to nothing.
    type What: Clone + Send + 'static;
    /// Where the copies lie that a Hex after a crash takes up, in the project.
    const COPIES: &str;
    /// What stands in front of its name and of its copy, behind the text of a scene that is copied.
    const NOTE: &str;
    /// How the name of a copy ends.
    const ENDING: &str;

    /// Its file, or its folder.
    fn file(&self) -> &Path;
    /// Another number after each change.
    fn state(&self) -> u64;
    fn what(&self) -> Self::What;
    fn write(file: &Path, what: &Self::What) -> io::Result<()>;
    fn write_copy(copy: &Path, what: &Self::What) -> io::Result<()>;
    fn remove_copy(copy: &Path) -> io::Result<()>;
}

/// Writes a file so that who reads it meanwhile sees the old one whole.
pub(super) fn write_whole(file: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
    let mut new = file.as_os_str().to_owned();
    new.push(".new");
    fs::write(&new, bytes)?;
    fs::rename(&new, file).inspect_err(|_| _ = fs::remove_file(&new))
}

struct Writing<T: Beside> {
    file: PathBuf,
    state: u64,
    what: T::What,
    thread: JoinHandle<io::Result<()>>,
}

/// Something that has got to its file, or why it hasn't.
pub(super) struct Written<T: Beside> {
    pub file: PathBuf,
    pub state: u64,
    pub what: T::What,
    pub result: Result<(), String>,
}

/// All of one kind on their way to the disk.
pub(super) struct Files<T: Beside> {
    writing: Vec<Writing<T>>,
    /// The copy of each unsaved one, by its file, with the state it has.
    copies: BTreeMap<PathBuf, (u64, PathBuf)>,
    copying: Option<JoinHandle<()>>,
    /// The newest state that has a copy.
    pub copied: u64,
    tidied: bool,
}

impl<T: Beside> Default for Files<T> {
    fn default() -> Self {
        Self { writing: vec![], copies: BTreeMap::new(), copying: None, copied: 0, tidied: false }
    }
}

impl<T: Beside> Files<T> {
    pub fn is_writing(&self) -> bool {
        !self.writing.is_empty()
    }

    pub fn save(&mut self, one: &T) {
        let before = self.writing.iter().rposition(|other| other.file == one.file());
        if before.is_some_and(|at| self.writing[at].state == one.state()) {
            return;
        }
        // Two threads must not write the same file. What the one before had to say is of no interest any more.
        let before = before.map(|at| self.writing.remove(at).thread);
        let (file, what) = (one.file().to_owned(), one.what());
        let thread = std::thread::spawn(move || {
            if let Some(before) = before {
                _ = before.join();
            }
            T::write(&file, &what)
        });
        self.writing.push(Writing { file: one.file().to_owned(), state: one.state(), what: one.what(), thread });
    }

    /// What has ended, and with `wait` all of it.
    pub fn ended(&mut self, wait: bool) -> Vec<Written<T>> {
        let ended = self.writing.extract_if(.., |writing| wait || writing.thread.is_finished());
        let ended = ended.map(|Writing { file, state, what, thread }| {
            let result = match thread.join() {
                Ok(result) => result.map_err(|error| format!("{} was not saved: {error}", file.display())),
                Err(_) => Err(format!("{} was not saved", file.display())),
            };
            Written { file, state, what, result }
        });
        ended.collect()
    }

    /// Keeps a copy of each of `unsaved` up to date in the project at `root`, one at a time, and takes the others away.
    /// Whether there is more to do.
    pub fn copy<'a>(&mut self, root: &Path, unsaved: impl Iterator<Item = (&'a str, &'a T)>) -> bool
    where
        T: 'a,
    {
        if let Some(thread) = self.copying.take_if(|thread| thread.is_finished()) {
            _ = thread.join();
        }
        if self.copying.is_some() {
            return true;
        }
        if !std::mem::replace(&mut self.tidied, true) {
            tidy::<T>(&root.join(T::COPIES));
        }
        let mut old = std::mem::take(&mut self.copies);
        let mut due = None;
        for (_, one) in unsaved {
            let (file, state) = (one.file().to_owned(), one.state());
            match old.remove(&file) {
                Some(copy) if copy.0 == state || due.is_some() => _ = self.copies.insert(file, copy),
                before if due.is_none() => {
                    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    // Another run may count to the same number.
                    let name = format!("{name}-{}-{state}{}", std::process::id(), T::ENDING);
                    let copy = root.join(T::COPIES).join(name);
                    self.copies.insert(file, (state, copy.clone()));
                    self.copied = self.copied.max(state);
                    due = Some((copy, one.what(), before));
                }
                _ => {}
            }
        }
        for (_, copy) in old.into_values() {
            _ = T::remove_copy(&copy);
        }
        let Some((copy, what, before)) = due else { return false };
        self.copying = Some(std::thread::spawn(move || {
            // Without one the work is lost in a crash, and the next stroke tries again.
            if T::write_copy(&copy, &what).is_ok()
                && let Some((_, before)) = before
            {
                _ = T::remove_copy(&before);
            }
        }));
        true
    }

    /// Takes up the copy that a Hex before this one left. It goes once there is a new one or its owner is saved.
    pub fn take_up(&mut self, file: PathBuf, copy: PathBuf) {
        self.copies.insert(file, (0, copy));
    }

    /// The lines that name the copies, for the end of a scene's own copy.
    pub fn notes<'a>(&self, unsaved: impl Iterator<Item = (&'a str, &'a T)>) -> String
    where
        T: 'a,
    {
        let copies = unsaved.filter_map(|(path, one)| Some((path, &self.copies.get(one.file())?.1)));
        copies.map(|(path, copy)| format!("{}{path} | {}\n", T::NOTE, copy.display())).collect()
    }
}

/// Copies that nobody came back for go in the end.
fn tidy<T: Beside>(copies: &Path) {
    for entry in fs::read_dir(copies).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|about| about.modified()).map(|at| at.elapsed().unwrap_or_default());
        if age.is_ok_and(|age| age > FORGOTTEN) && entry.file_name().to_string_lossy().ends_with(T::ENDING) {
            _ = T::remove_copy(&entry.path());
        }
    }
}

/// What the lines of one kind at the end of a copied scene name, each with its copy.
pub(super) fn noted<T: Beside>(notes: &str) -> Vec<(String, PathBuf)> {
    let notes = notes.lines().filter_map(|line| line.strip_prefix(T::NOTE)?.split_once(" | "));
    notes.map(|(path, copy)| (path.to_owned(), copy.into())).collect()
}

/// The text of a scene and the lines behind it about what it has beside it, from the first of `NOTES` on.
pub(super) fn without_notes<'a>(text: &'a str, notes: &[&str]) -> (&'a str, &'a str) {
    text.split_at(notes.iter().filter_map(|note| text.find(note)).min().unwrap_or(text.len()))
}
