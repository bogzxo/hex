//! The pictures that say where each layer of a ground lies, while somebody paints them. They belong to the document
//! that is open: a stroke is a step of undo, and saving the scene saves them. Their files are written on threads,
//! because a large one takes a tenth of a second.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use horizon::components3d::{AssetPath, GroundMasks3D, GroundPaint, PixelRect};
use horizon::scene::World;

/// Where the copies lie that a Hex after a crash takes up, in the project.
const COPIES: &str = ".hex/paint";
/// What stands in front of the names of a mask and of its copy, behind the text of a scene that is copied.
const NOTE: &str = "// painted and not saved: ";

/// How many changes a mask remembers for the view. Who has missed more gets all of it.
const CHANGES: usize = 64;
/// How long a copy may lie there that nobody came back for.
const FORGOTTEN: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// One picture as it is painted.
#[derive(Clone)]
pub(super) struct Mask {
    pub paint: Arc<GroundPaint>,
    /// Another number after each change.
    pub state: u64,
    /// The `state` its file has.
    saved: u64,
    file: PathBuf,
    /// When the file was written that has `saved`.
    written: Option<SystemTime>,
    /// What the last changes were, each with the `state` before it.
    changes: VecDeque<(u64, PixelRect)>,
}

impl Mask {
    pub fn is_saved(&self) -> bool {
        self.state == self.saved
    }

    /// Whether its file is another one than the one it was read from or saved to, and nothing here would be lost.
    pub fn is_outdated(&self) -> bool {
        self.is_saved() && modified(&self.file) != self.written
    }

    fn change(&mut self, state: u64, rect: Option<PixelRect>) {
        let before = std::mem::replace(&mut self.state, state);
        match rect {
            Some(rect) => {
                self.changes.truncate(CHANGES - 1);
                self.changes.push_front((before, rect));
            }
            None => self.changes.clear(),
        }
    }

    /// What is different since `state`, `None` if nobody knows.
    fn since(&self, state: u64) -> Option<PixelRect> {
        let end = self.changes.iter().position(|(before, _)| *before == state)?;
        self.changes.iter().take(end + 1).map(|(_, rect)| *rect).reduce(PixelRect::union)
    }
}

fn modified(file: &Path) -> Option<SystemTime> {
    fs::metadata(file).and_then(|about| about.modified()).ok()
}

/// The masks of a document that were painted since it was opened, by their path in the project.
#[derive(Clone, Default)]
pub(super) struct Masks(BTreeMap<String, Mask>);

/// What a stroke has changed, to go back and forward.
#[derive(Clone)]
pub(super) struct Painted {
    pub path: String,
    pub rect: PixelRect,
    pub before: Vec<[u8; 4]>,
    pub after: Vec<[u8; 4]>,
}

impl Painted {
    pub fn bytes(&self) -> usize {
        (self.before.len() + self.after.len()) * 4
    }
}

impl Masks {
    pub fn get(&self, path: &str) -> Option<&Mask> {
        self.0.get(path)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Mask)> {
        self.0.iter().map(|(path, mask)| (path.as_str(), mask))
    }

    /// Takes up what the file at `file` has, or with `is_new` something that no file has yet.
    pub fn open(&mut self, path: &str, file: PathBuf, paint: GroundPaint, state: u64, is_new: bool) {
        let (saved, written) = if is_new { (0, None) } else { (state, modified(&file)) };
        let mask = Mask { paint: Arc::new(paint), state, saved, file, written, changes: VecDeque::new() };
        self.0.insert(path.to_owned(), mask);
    }

    /// Paints in one, where `paint` says what it has changed. Whether anything was.
    pub fn change(&mut self, path: &str, state: u64, paint: impl FnOnce(&mut GroundPaint) -> Option<PixelRect>) -> Option<PixelRect> {
        let mask = self.0.get_mut(path)?;
        let rect = paint(Arc::make_mut(&mut mask.paint))?;
        mask.change(state, Some(rect));
        Some(rect)
    }

    /// The scale of its picture, which is none of its pixels.
    pub fn set_metres(&mut self, path: &str, metres: glam::Vec2) {
        if let Some(mask) = self.0.get_mut(path)
            && mask.paint.metres() != metres
        {
            Arc::make_mut(&mut mask.paint).set_metres(metres);
        }
    }

    /// Its file is called something else now.
    pub fn rename(&mut self, old: &str, new: &str, root: &Path) {
        if let Some(mut mask) = self.0.remove(old) {
            mask.file = root.join(new);
            self.0.insert(new.to_owned(), mask);
        }
    }

    /// Goes over a stroke again, or back over it.
    pub fn step(&mut self, painted: &Painted, back: bool, state: u64) {
        self.change(&painted.path, state, |paint| {
            paint.put(painted.rect, if back { &painted.before } else { &painted.after });
            Some(painted.rect)
        });
    }

    /// Those that `source` names and whose files don't have them. A new one whose first stroke was taken back is in no
    /// text any more.
    pub fn unsaved<'a>(&'a self, source: &'a str) -> impl Iterator<Item = (&'a str, &'a Mask)> {
        self.iter().filter(move |(path, mask)| !mask.is_saved() && source.contains(*path))
    }

    pub fn newest(&self) -> u64 {
        self.0.values().map(|mask| mask.state.max(mask.saved)).max().unwrap_or_default()
    }

    /// Its file has `paint` now, which had this `state` in the document that was saved.
    pub fn now_on_disk(&mut self, written: &Written) {
        for mask in self.0.values_mut().filter(|mask| mask.file == written.file) {
            // Another scene with the same picture, where nobody has painted since, goes along.
            if mask.is_saved() && mask.state != written.state {
                mask.paint = written.paint.clone();
                mask.change(written.state, None);
            }
            mask.saved = written.state;
            mask.written = modified(&mask.file);
        }
    }

    /// Lets `world` show what is painted, until its file has it.
    pub fn show(&self, world: &mut World) {
        let mut shown = std::mem::take(world.resources.get_or_default::<Shown>());
        if self.0.is_empty() && shown.0.is_empty() {
            return;
        }
        let masks = world.resources.get_or_default::<GroundMasks3D>();
        shown.0.retain(|path, _| {
            let stays = self.0.get(path).is_some_and(|mask| !mask.is_saved());
            if !stays {
                masks.let_go(&AssetPath::new(path));
            }
            stays
        });
        for (path, mask) in self.0.iter().filter(|(_, mask)| !mask.is_saved()) {
            let known = shown.0.insert(path.clone(), mask.state);
            if known != Some(mask.state) {
                masks.paint(&AssetPath::new(path), &mask.paint, known.and_then(|known| mask.since(known)));
            }
        }
        *world.resources.get_or_default::<Shown>() = shown;
    }
}

/// Which state of each mask a world shows in place of its file.
#[derive(Default)]
struct Shown(HashMap<String, u64>);

fn write(file: &Path, paint: &GroundPaint) -> io::Result<()> {
    fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
    // Who reads it meanwhile sees the old one whole.
    let new = file.with_extension("png.new");
    fs::write(&new, paint.png())?;
    fs::rename(&new, file).inspect_err(|_| _ = fs::remove_file(&new))
}

struct Writing {
    file: PathBuf,
    state: u64,
    paint: Arc<GroundPaint>,
    thread: JoinHandle<io::Result<()>>,
}

/// A mask that has got to its file, or why it hasn't.
pub(super) struct Written {
    pub file: PathBuf,
    pub state: u64,
    pub paint: Arc<GroundPaint>,
    pub result: Result<(), String>,
}

/// Masks on their way to the disk.
#[derive(Default)]
pub(super) struct MaskFiles {
    writing: Vec<Writing>,
    /// The copy of each unsaved mask, by its file, with the state it has.
    copies: BTreeMap<PathBuf, (u64, PathBuf)>,
    copying: Option<JoinHandle<()>>,
    /// The newest state that has a copy.
    pub copied: u64,
    tidied: bool,
}

impl MaskFiles {
    pub fn is_writing(&self) -> bool {
        !self.writing.is_empty()
    }

    pub fn save(&mut self, mask: &Mask) {
        let before = self.writing.iter().rposition(|other| other.file == mask.file);
        if before.is_some_and(|at| self.writing[at].state == mask.state) {
            return;
        }
        // Two threads must not write the same file. What the one before had to say is of no interest any more.
        let before = before.map(|at| self.writing.remove(at).thread);
        let (file, paint) = (mask.file.clone(), mask.paint.clone());
        let thread = std::thread::spawn(move || {
            if let Some(before) = before {
                _ = before.join();
            }
            write(&file, &paint)
        });
        self.writing.push(Writing { file: mask.file.clone(), state: mask.state, paint: mask.paint.clone(), thread });
    }

    /// What has ended, and with `wait` all of it.
    pub fn ended(&mut self, wait: bool) -> Vec<Written> {
        let ended = self.writing.extract_if(.., |writing| wait || writing.thread.is_finished());
        let ended = ended.map(|Writing { file, state, paint, thread }| {
            let result = match thread.join() {
                Ok(result) => result.map_err(|error| format!("{} was not saved: {error}", file.display())),
                Err(_) => Err(format!("{} was not saved", file.display())),
            };
            Written { file, state, paint, result }
        });
        ended.collect()
    }

    /// Keeps a copy of each of `unsaved` up to date in the project at `root`, one at a time, and takes the others away.
    /// Whether there is more to do.
    pub fn copy<'a>(&mut self, root: &Path, unsaved: impl Iterator<Item = (&'a str, &'a Mask)>) -> bool {
        if let Some(thread) = self.copying.take_if(|thread| thread.is_finished()) {
            _ = thread.join();
        }
        if self.copying.is_some() {
            return true;
        }
        if !std::mem::replace(&mut self.tidied, true) {
            tidy(&root.join(COPIES));
        }
        let mut old = std::mem::take(&mut self.copies);
        let mut due = None;
        for (_, mask) in unsaved {
            match old.remove(&mask.file) {
                Some(copy) if copy.0 == mask.state || due.is_some() => _ = self.copies.insert(mask.file.clone(), copy),
                before if due.is_none() => {
                    let name = mask.file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    // Another run may count to the same number.
                    let copy = root.join(COPIES).join(format!("{name}-{}-{}.png", std::process::id(), mask.state));
                    self.copies.insert(mask.file.clone(), (mask.state, copy.clone()));
                    self.copied = self.copied.max(mask.state);
                    due = Some((copy, mask.paint.clone(), before));
                }
                _ => {}
            }
        }
        for (_, copy) in old.into_values() {
            _ = fs::remove_file(copy);
        }
        let Some((copy, paint, before)) = due else { return false };
        self.copying = Some(std::thread::spawn(move || {
            // Without one the paint is lost in a crash, and the next stroke tries again.
            if write(&copy, &paint).is_ok()
                && let Some((_, before)) = before
            {
                _ = fs::remove_file(before);
            }
        }));
        true
    }

    /// Takes up the copy that a Hex before this one left. It goes once there is a new one or the mask is saved.
    pub fn take_up(&mut self, file: PathBuf, copy: PathBuf) {
        self.copies.insert(file, (0, copy));
    }

    /// The lines that name the copies, for the end of a scene's own copy.
    pub fn notes<'a>(&self, unsaved: impl Iterator<Item = (&'a str, &'a Mask)>) -> String {
        let copies = unsaved.filter_map(|(path, mask)| Some((path, &self.copies.get(&mask.file)?.1)));
        copies.map(|(path, copy)| format!("{NOTE}{path} | {}\n", copy.display())).collect()
    }
}

/// Copies that nobody came back for go in the end.
fn tidy(copies: &Path) {
    for entry in fs::read_dir(copies).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|about| about.modified()).map(|at| at.elapsed().unwrap_or_default());
        if age.is_ok_and(|age| age > FORGOTTEN) && entry.path().extension().is_some_and(|kind| kind == "png") {
            _ = fs::remove_file(entry.path());
        }
    }
}

/// The text of a scene without the lines about its masks, and each mask with its copy.
pub(super) fn without_notes(text: &str) -> (&str, Vec<(String, PathBuf)>) {
    let end = text.find(NOTE).unwrap_or(text.len());
    let notes = text[end..].lines().filter_map(|line| line.strip_prefix(NOTE)?.split_once(" | "));
    (&text[..end], notes.map(|(path, copy)| (path.to_owned(), copy.into())).collect())
}
