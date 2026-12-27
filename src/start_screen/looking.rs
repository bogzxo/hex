//! Looks on the disk for what the start screen shows of a project or a file. Each has a thread of its own, since a share that
//! doesn't answer must hold up neither the window nor the others.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::UNIX_EPOCH;

use horizon_graphics::Image;
use horizon_syntax::{Highlighter, Language, SyntaxSpan};

use super::notes::{Notes, ProjectNote};

/// A longer file isn't read for its card.
const LARGEST: u64 = 400 << 10;
/// How many lines stand above the one that somebody was at, and how many there are in all.
const ABOVE: usize = 6;
const LINES: usize = 60;

/// Some lines of a file with what they are in the syntax.
#[derive(Debug, Clone, PartialEq)]
pub struct Excerpt {
    /// The number of the first one, counted from 0.
    pub first: usize,
    pub lines: Vec<(String, Vec<SyntaxSpan>)>,
    /// The line somebody was at, counted from 0.
    pub line: Option<usize>,
}

impl Excerpt {
    /// The lines around `line`, counted from 0, or the first ones.
    #[must_use]
    pub fn of(path: &Path, text: &str, line: Option<usize>) -> Self {
        let first = line.unwrap_or(0).saturating_sub(ABOVE);
        // What a line is depends on those above it, not on those below.
        let shown: Vec<&str> = text.lines().take(first + LINES).collect();
        let found = Language::from_path(&path.to_string_lossy()).map(|language| Highlighter::new(language).highlight(&shown.join("\n")));
        let spans = |at: usize| found.as_ref().and_then(|found| found.line(at)).map(<[_]>::to_vec).unwrap_or_default();
        let lines = shown.iter().enumerate().skip(first).map(|(at, line)| (line.replace('\t', "    "), at)).map(|(line, at)| (line, spans(at)));
        Self { first, lines: lines.collect(), line: line.filter(|line| *line < shown.len()) }
    }

    fn read(path: &Path, line: Option<usize>) -> Option<Self> {
        if std::fs::metadata(path).ok()?.len() > LARGEST {
            return None;
        }
        let text = std::fs::read(path).ok()?;
        let text = String::from_utf8(text).ok().filter(|text| !text.contains('\0') && !text.trim().is_empty())?;
        Some(Self::of(path, &text, line))
    }
}

/// What was found of one of them.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// Nothing is there any more.
    pub is_gone: bool,
    pub is_folder: bool,
    /// When a file was changed last, in seconds since 1970.
    pub changed: i64,
    pub note: Option<ProjectNote>,
    pub image: Option<Image>,
    pub excerpt: Option<Arc<Excerpt>>,
}

fn look(notes: &Notes, path: &Path) -> Seen {
    let Ok(about) = std::fs::metadata(path) else {
        // Whether it is gone can't always be told, as with a stick that isn't plugged in.
        return Seen { is_gone: path.try_exists().is_ok_and(|there| !there), ..Seen::default() };
    };
    let changed = about.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |since| since.as_secs() as i64);
    if !about.is_dir() {
        let excerpt = Excerpt::read(path, None).map(Arc::new);
        return Seen { changed, excerpt, ..Seen::default() };
    }
    let mut note = notes.read(path);
    if let Some(note) = &mut note
        && note.front.as_ref().is_some_and(|front| !path.join(front).exists())
    {
        note.front = None;
    }
    let image = notes.read_image(path);
    let front = note.as_ref().filter(|_| image.is_none()).and_then(|note| Some((path.join(note.front.as_ref()?), note.line)));
    let excerpt = front.and_then(|(front, line)| Excerpt::read(&front, line.checked_sub(1))).map(Arc::new);
    Seen { is_folder: true, changed, note, image, excerpt, ..Seen::default() }
}

/// Asks for them and hands out what was found.
pub struct Looking {
    answers: (Sender<(PathBuf, Seen)>, Receiver<(PathBuf, Seen)>),
}

impl Default for Looking {
    fn default() -> Self {
        Self { answers: channel() }
    }
}

impl Looking {
    /// Looks at `path` beside everything else, and calls `wake` when there is something to [`take`](Self::take).
    pub fn ask(&self, notes: &Notes, path: PathBuf, wake: Option<Arc<dyn Fn() + Send + Sync>>) {
        let (answers, notes) = (self.answers.0.clone(), notes.clone());
        let work = move || {
            let seen = look(&notes, &path);
            let _ = answers.send((path, seen));
            if let Some(wake) = wake {
                wake();
            }
        };
        // Without a thread a card stays as it is, with the name and the folder.
        let _ = std::thread::Builder::new().name("hex-start-screen".to_owned()).spawn(work);
    }

    pub fn take(&self) -> impl Iterator<Item = (PathBuf, Seen)> {
        self.answers.1.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_project_shows_the_lines_that_somebody_was_at() {
        let folder = std::env::temp_dir().join(format!("hex-looking-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let project = folder.join("pick");
        std::fs::create_dir_all(&project).unwrap();
        let text: String = (1..=200).map(|line| format!("let line_{line} = {line};\n")).collect();
        std::fs::write(project.join("ground.rs"), text).unwrap();
        let notes = Notes::new(folder.join("notes"));
        let note = ProjectNote { folder: project.clone(), front: Some("ground.rs".into()), line: 90, ..Default::default() };
        notes.keep(&note).unwrap();

        let looking = Looking::default();
        let mut seen = |path: &Path| {
            looking.ask(&notes, path.to_path_buf(), None);
            let (of, seen) = looking.answers.1.recv_timeout(Duration::from_secs(20)).expect("an answer");
            assert_eq!(of, path);
            seen
        };
        let found = seen(&project);
        assert!(found.is_folder && !found.is_gone && found.image.is_none());
        assert_eq!(found.note.as_ref(), Some(&note));
        let excerpt = found.excerpt.expect("some lines");
        assert_eq!((excerpt.first, excerpt.line, excerpt.lines.len()), (83, Some(89), LINES));
        assert_eq!(excerpt.lines[6].0, "let line_90 = 90;");
        assert!(!excerpt.lines[6].1.is_empty());

        // Without the file only the project is left.
        std::fs::rename(project.join("ground.rs"), project.join("floor.rs")).unwrap();
        let found = seen(&project);
        assert_eq!(found.note.map(|note| (note.front, note.line)), Some((None, 90)));
        assert!(found.excerpt.is_none());
        std::fs::rename(project.join("floor.rs"), project.join("ground.rs")).unwrap();

        // A single file shows how it begins.
        let file = seen(&project.join("ground.rs"));
        assert!(!file.is_folder && file.changed > 0);
        assert_eq!(file.excerpt.map(|excerpt| (excerpt.first, excerpt.line)), Some((0, None)));
        assert!(seen(&project.join("nothing.rs")).is_gone);
        // What isn't text shows nothing of itself.
        std::fs::write(project.join("sound.bin"), [0, 1, 2, 0]).unwrap();
        assert!(seen(&project.join("sound.bin")).excerpt.is_none());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
