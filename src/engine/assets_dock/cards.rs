//! The cards of the tab Assets, one for each folder and file. The thumbnail is the largest part of a card, the name stands below it
//! without the ending that says what it is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_ui::lists::{Card, CardSource};
use horizon_ui::look::Icon;
use horizon_ui::look::files::Kind;
use horizon_ui::theme::Tone;

use super::super::thumbs::{Performer, Shot, Thumb, ThumbCache, kind_of};
use super::{AssetsDock, Category, Entry, MAP_ENDINGS, Row, Tab};
use crate::words::counted;

/// How many models that aren't on show get their thumbnails at a time.
const AHEAD: usize = 8;

/// What there is to say about files beside their kind.
#[derive(Default)]
pub(super) struct About {
    pub notes: HashMap<PathBuf, Rc<str>>,
    /// Why one can't be shown.
    pub reasons: HashMap<PathBuf, Rc<str>>,
}

/// The files whose cards were drawn last.
#[derive(Default)]
pub(super) struct Seen {
    pub files: Vec<usize>,
    /// They were drawn since somebody last looked here.
    is_new: bool,
}

impl Seen {
    fn add(&mut self, file: usize) {
        if !self.is_new {
            self.files.clear();
            self.is_new = true;
        }
        self.files.push(file);
    }
}

/// What a file is and how a card names it.
pub(super) fn named(path: &Path) -> (Kind, Rc<str>) {
    let (kind, short) = kind_of(path);
    (kind, short.into())
}

/// The cards on show, each made when it comes into sight.
struct Shelf {
    entries: Rc<[Entry]>,
    files: Rc<[PathBuf]>,
    rows: Rc<Vec<Row>>,
    about: Rc<RefCell<About>>,
    performer: Rc<RefCell<Option<Performer>>>,
    seen: Rc<RefCell<Seen>>,
    thumbs: Rc<ThumbCache>,
    /// Files of several folders stand together, so each says where it is.
    is_flat: bool,
    /// Textures are all that is on show, and none is folded below its model.
    of_textures: bool,
}

impl Shelf {
    /// What a file says of itself below its name.
    fn says(&self, file: usize, about: &About, thumb: &Thumb) -> String {
        let row = &self.rows[file];
        if let Some(says) = row.clips.as_ref().or_else(|| about.notes.get(&self.files[file])) {
            return says.to_string();
        }
        let word = row.kind.word;
        match thumb {
            Thumb::Ready(Shot { of: Some([wide, high]), .. }) => format!("{word}, {wide} \u{d7} {high}"),
            _ => word.to_owned(),
        }
    }

    /// What stands on the thumbnail: how many textures a model has, which a press shows or hides, or the maps of a sprite.
    fn badge(&self, at: usize, file: usize) -> Option<(String, String)> {
        let row = &self.rows[file];
        let count = row.textures.len();
        if count > 0 && !self.of_textures {
            let is_open = matches!(self.entries.get(at + 1), Some(Entry::File { is_below: true, .. }));
            let does = if is_open { "Hide" } else { "Show" };
            return Some((counted(count, "map"), format!("{does} {}", counted(count, "texture"))));
        }
        let maps = MAP_ENDINGS.iter().enumerate().filter(|(bit, _)| row.maps & (1 << bit) != 0);
        let maps = maps.map(|(_, (_, badge))| *badge).collect::<Vec<_>>().join("  ");
        (!maps.is_empty()).then(|| (maps, String::new()))
    }

    fn file(&self, at: usize, file: usize, is_part: bool, pixels: f32) -> Card {
        let (row, path) = (&self.rows[file], &self.files[file]);
        self.seen.borrow_mut().add(file);
        let (thumb, about) = (self.thumbs.of(path), self.about.borrow());
        let mut card = Card::new(&*row.short).that_says(self.says(file, &about, &thumb)).with_kind(row.kind);
        if let Some((folder, _)) = row.relative.rsplit_once('/').filter(|_| self.is_flat) {
            folder.clone_into(&mut card.place);
        }
        if let Some((says, tip)) = self.badge(at, file) {
            card = card.with_badge(says, tip);
        }
        card.is_part = is_part;
        card.is_wrong = about.reasons.contains_key(path) || matches!(thumb, Thumb::Missing(_));
        card.is_faint = matches!(thumb, Thumb::Loading);
        if let Some(acting) = self.performer.borrow().as_ref().filter(|acting| acting.path == *path) {
            let (image, source) = acting.now();
            return card.with_image(image.clone()).with_source(*source);
        }
        match thumb {
            // A surface fills its card, as it fills whatever has it.
            Thumb::Ready(shot) if row.category == Some(Category::Textures) => card.with_cover(shot.over(pixels).clone()),
            Thumb::Ready(shot) => card.with_image(shot.over(pixels).clone()),
            _ => card,
        }
    }
}

impl CardSource for Shelf {
    fn count(&self) -> usize {
        self.entries.len()
    }

    fn card(&self, at: usize, pixels: f32) -> Card {
        match &self.entries[at] {
            Entry::Folder { path, count } => {
                let name = path.rsplit('/').next().unwrap_or_default();
                Card::new(name).that_says(counted(*count, "file")).with_sign(Icon::GROUP, Tone::Neutral)
            }
            Entry::File { file, is_below } => self.file(at, *file, *is_below, pixels),
        }
    }

    fn tip(&self, at: usize) -> Option<String> {
        Some(match &self.entries[at] {
            Entry::Folder { path, count } => format!("{path}, {}", counted(*count, "file")),
            Entry::File { file, .. } => match self.thumbs.of(&self.files[*file]) {
                Thumb::Missing(reason) => reason.to_string(),
                _ => {
                    let about = self.about.borrow();
                    about.reasons.get(&self.files[*file]).unwrap_or(&self.rows[*file].relative).to_string()
                }
            },
        })
    }
}

impl AssetsDock {
    pub(super) fn shelf(&self) -> Rc<dyn CardSource> {
        Rc::new(Shelf {
            entries: self.shown(),
            files: Rc::clone(&self.files),
            rows: Rc::clone(&self.rows),
            about: Rc::clone(&self.about),
            performer: Rc::clone(&self.performer),
            seen: Rc::clone(&self.seen),
            thumbs: Rc::clone(&self.thumbs),
            is_flat: self.is_flat(),
            of_textures: self.category == Category::Textures,
        })
    }

    /// The number of the card that is chosen.
    pub(super) fn chosen(&self) -> Option<usize> {
        if self.selected.is_none() && self.chosen_folder.is_none() {
            return None;
        }
        self.shown().iter().position(|entry| match entry {
            Entry::Folder { path, .. } => self.chosen_folder.as_ref() == Some(path),
            Entry::File { file, .. } => self.selected == Some(*file),
        })
    }

    /// Finds the models that need a thumbnail: those on show, and when all of these have one the next ones of the folder.
    pub(super) fn look_ahead(&mut self) {
        // A file of animations has no thumbnail, and would be read for nothing.
        if self.tab != Tab::Assets || self.clips.is_looking() {
            return;
        }
        let is_new = std::mem::take(&mut self.seen.borrow_mut().is_new);
        if !is_new && (self.is_full || !self.bare.is_empty()) {
            return;
        }
        let about = self.about.borrow();
        let is_bare = |file: &usize| {
            let path = &self.files[*file];
            self.rows[*file].category == Some(Category::Models)
                && !about.notes.contains_key(path)
                && matches!(self.thumbs.of(path), Thumb::Icon)
        };
        let paths = |file: usize| self.files[file].clone();
        // The list can have become another one since the cards were drawn.
        let seen = self.seen.borrow();
        let mut bare: Vec<_> = seen.files.iter().copied().filter(|file| *file < self.files.len()).filter(is_bare).map(paths).collect();
        if bare.is_empty() {
            let shown = self.shown();
            let files = shown.iter().filter_map(|entry| match entry {
                Entry::File { file, .. } => Some(*file),
                Entry::Folder { .. } => None,
            });
            bare = files.filter(is_bare).take(AHEAD).map(paths).collect();
        }
        drop((about, seen));
        self.is_full = bare.is_empty();
        self.bare = bare;
    }

    /// Asks whether the files with images on show were written since.
    pub(super) fn look_again(&self) {
        for path in self.seen.borrow().files.iter().filter_map(|file| self.files.get(*file)) {
            self.thumbs.of(path);
        }
    }
}
