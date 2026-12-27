//! What Hex remembers of a project for the start screen: what was open in it when it was left, and how its scene looked. One
//! small file and one image for each project lie in Hex's own folder. The project itself has nothing of it.

use std::io;
use std::path::{Path, PathBuf};

use horizon::Capture;
use horizon::assets3d::thumbnails::shrink;
use horizon_graphics::{Filter, Image};
use horizon_ui::settings::{DiskStorage, SettingsStorage};
use serde::{Deserialize, Serialize};

/// How long the longer side of a kept image is at most, in pixels.
const LARGEST: u32 = 1_000;

/// How a project was when it was left.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectNote {
    pub folder: PathBuf,
    /// When that was, in seconds since 1970.
    pub left: i64,
    /// The file or the scene in front, as seen from the folder.
    pub front: Option<PathBuf>,
    /// The line of the caret in it, counted from 1. It means nothing for a scene in the Engine.
    pub line: usize,
    pub in_engine: bool,
    pub branch: String,
    pub changes: usize,
    pub errors: usize,
}

impl ProjectNote {
    /// Whether both say the same of a project, whenever that was.
    #[must_use]
    pub fn says_the_same(&self, other: &Self) -> bool {
        Self { left: 0, ..self.clone() } == Self { left: 0, ..other.clone() }
    }
}

/// The folder they are kept in.
#[derive(Debug, Clone)]
pub struct Notes {
    folder: PathBuf,
}

/// The name that the files of a project have, the same for every way to write its path that Windows takes for the same.
fn name_of(project: &Path) -> String {
    let path = project.components().collect::<PathBuf>().to_string_lossy().into_owned();
    let path = if cfg!(windows) { path.to_lowercase() } else { path };
    crate::app::key_of(&path)
}

impl Notes {
    #[must_use]
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    fn note(&self, project: &Path) -> PathBuf {
        self.folder.join(name_of(project)).with_extension("json")
    }

    fn image(&self, project: &Path) -> PathBuf {
        self.folder.join(name_of(project)).with_extension("png")
    }

    /// What is known of a project, nothing if it can't be read.
    #[must_use]
    pub fn read(&self, project: &Path) -> Option<ProjectNote> {
        let text = std::fs::read(self.note(project)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    pub fn keep(&self, note: &ProjectNote) -> io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let text = serde_json::to_string_pretty(note).map_err(io::Error::other)?;
        DiskStorage.write(&self.note(&note.folder), &text)
    }

    /// How its scene looked.
    #[must_use]
    pub fn read_image(&self, project: &Path) -> Option<Image> {
        let file = std::fs::read(self.image(project)).ok()?;
        Image::decode(&file, Filter::Linear).ok()
    }

    /// Keeps the part of a frame that shows the scene, `[x, y, width, height]` in pixels. It takes some hundredths of a second,
    /// so it isn't for the thread that draws.
    pub fn keep_image(&self, project: &Path, frame: &Capture, part: [u32; 4]) -> io::Result<()> {
        let image = cut(frame, part).ok_or_else(|| io::Error::other("the frame has no such part"))?;
        let image = shrink(&image, LARGEST);
        let small = Capture { width: image.width(), height: image.height(), rgba: image.rgba() };
        // Whoever looks at it meanwhile finds the one from before or the new one, and never half of it.
        let (file, half) = (self.image(project), self.image(project).with_extension("half.png"));
        small.save_png(&half).map_err(io::Error::other)?;
        std::fs::rename(half, file)
    }

    /// Takes everything away that isn't of one of `projects`.
    pub fn keep_only(&self, projects: &[PathBuf]) {
        let names: Vec<_> = projects.iter().map(|project| name_of(project)).collect();
        for entry in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let file = entry.path();
            let is_mine = file.extension().is_some_and(|end| end == "json" || end == "png");
            let name = entry.file_name().to_string_lossy().split('.').next().unwrap_or_default().to_owned();
            if is_mine && !names.contains(&name) {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

/// A part of a frame as an image of its own.
fn cut(frame: &Capture, [x, y, width, height]: [u32; 4]) -> Option<Image> {
    if width == 0 || height == 0 || x + width > frame.width || y + height > frame.height {
        return None;
    }
    let row = |line: u32| {
        let from = ((line * frame.width + x) * 4) as usize;
        frame.rgba.get(from..from + (width * 4) as usize)
    };
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for line in y..y + height {
        pixels.extend_from_slice(row(line)?);
    }
    Image::from_rgba(width, height, pixels, Filter::Linear).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(name: &str) -> Notes {
        let folder = std::env::temp_dir().join(format!("hex-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Notes::new(folder)
    }

    #[test]
    fn a_project_is_known_by_its_note_and_its_image_until_it_leaves_the_list() {
        let notes = notes("kept");
        let (yard, pick) = (PathBuf::from("D:/Games/yard"), PathBuf::from("D:/Work/pick"));
        let note = ProjectNote { folder: yard.clone(), left: 5, front: Some("scripts/Gate.hor".into()), line: 64, ..Default::default() };
        notes.keep(&note).unwrap();
        notes.keep(&ProjectNote { folder: pick.clone(), ..Default::default() }).unwrap();
        assert_eq!(notes.read(&yard), Some(note.clone()));
        assert!(note.says_the_same(&ProjectNote { left: 9, ..note.clone() }));
        assert!(!note.says_the_same(&ProjectNote { line: 65, ..note.clone() }));

        // The upper left quarter is red, and only that is kept.
        let red = |at: u32| at % 4 < 2 && at < 8;
        let rgba = (0..16).flat_map(|at| if red(at) { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        let frame = Capture { width: 4, height: 4, rgba };
        notes.keep_image(&yard, &frame, [0, 0, 2, 2]).unwrap();
        let image = notes.read_image(&yard).expect("an image");
        assert_eq!((image.width(), image.height()), (2, 2));
        assert!(image.rgba().chunks(4).all(|pixel| pixel == [255, 0, 0, 255]));
        assert!(notes.keep_image(&yard, &frame, [3, 0, 2, 2]).is_err());

        notes.keep_only(std::slice::from_ref(&pick));
        assert!(notes.read(&yard).is_none() && notes.read_image(&yard).is_none());
        assert!(notes.read(&pick).is_some());
        let _ = std::fs::remove_dir_all(&notes.folder);
    }

    #[test]
    fn a_note_that_is_damaged_is_as_good_as_none() {
        let notes = notes("damaged");
        let yard = Path::new("D:/Games/yard");
        std::fs::create_dir_all(&notes.folder).unwrap();
        std::fs::write(notes.note(yard), "{ \"line\": ").unwrap();
        assert!(notes.read(yard).is_none());
        // A later Hex may know more than this one.
        std::fs::write(notes.note(yard), "{ \"line\": 3, \"weather\": \"rain\" }").unwrap();
        assert_eq!(notes.read(yard).map(|note| note.line), Some(3));
        let _ = std::fs::remove_dir_all(&notes.folder);
    }
}
