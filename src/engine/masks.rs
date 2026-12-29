//! The pictures that say where each layer of a ground lies, while somebody paints them. They belong to the document
//! that is open: a stroke is a step of undo, and saving the scene saves them.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use horizon::components3d::{AssetPath, GroundMasks3D, GroundPaint, PixelRect};
use horizon::scene::World;

use super::beside::{Beside, Written, write_whole};

/// How many changes a mask remembers for the view. Who has missed more gets all of it.
const CHANGES: usize = 64;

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

impl Beside for Mask {
    type What = Arc<GroundPaint>;
    const COPIES: &str = ".hex/paint";
    const NOTE: &str = "// painted and not saved: ";
    const ENDING: &str = ".png";

    fn file(&self) -> &Path {
        &self.file
    }

    fn state(&self) -> u64 {
        self.state
    }

    fn what(&self) -> Self::What {
        self.paint.clone()
    }

    fn write(file: &Path, paint: &Self::What) -> io::Result<()> {
        write_whole(file, &paint.png())
    }

    fn write_copy(copy: &Path, paint: &Self::What) -> io::Result<()> {
        Self::write(copy, paint)
    }

    fn remove_copy(copy: &Path) -> io::Result<()> {
        fs::remove_file(copy)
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

    /// When the last of the files that `source` names was written.
    pub fn written(&self, source: &str) -> Option<SystemTime> {
        self.iter().filter(|(path, _)| source.contains(*path)).filter_map(|(_, mask)| mask.written).max()
    }

    pub fn newest(&self) -> u64 {
        self.0.values().map(|mask| mask.state.max(mask.saved)).max().unwrap_or_default()
    }

    /// Its file has `paint` now, which had this `state` in the document that was saved.
    pub fn now_on_disk(&mut self, written: &Written<Mask>) {
        for mask in self.0.values_mut().filter(|mask| mask.file == written.file) {
            // Another scene with the same picture, where nobody has painted since, goes along.
            if mask.is_saved() && mask.state != written.state {
                mask.paint = written.what.clone();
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
