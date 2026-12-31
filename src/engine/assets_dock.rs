//! The dock below the viewport: the files of the project, its markers, the frames of a sprite sheet, what the game says, where its
//! time goes and the map of a large scene.
//!
//! Here is what the tabs know. How they are shown is in the files beside this one.

use std::cell::{Cell, Ref, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use horizon::assets3d::thumbnails::{ModelThumbnail, ModelThumbnails};
use horizon::bridge::Metrics;
use horizon::hidl::documents::PresetKind;
use horizon_input::Modifiers;
use horizon_ui::lists::CardLayout;
use horizon_ui::log_view::LogFeed;
use horizon_ui::region_map::Eye;
use horizon_ui::look::files::{self, Kind};
use horizon_ui::view::Asks;

use self::cards::{About, Seen};
use self::clip_files::{ClipFiles, Clips};
use self::profiler::FrameTimes;
pub(super) use self::view::{CARDS, Pick};
use super::anim_editor::AnimEditor;
use super::cells::parts::{CellMap, PartWish};
use super::listing::{Scan, stamp};
use super::marker_list::Press;
use super::marker_list::panel::MarkerPanel;
use super::runtime::WorkerTaskSpan;
use super::thumbs::{self, Performer, ThumbCache};
use crate::workspace::paths::read_dir;

mod cards;
mod clip_files;
mod console;
mod map;
mod profiler;
mod view;

/// The most lines of the console, of which the oldest go first.
const MOST_LINES: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Assets,
    /// See [`MarkerPanel`].
    Markers,
    Animation,
    Console,
    Profiler,
    /// See [`CellMap`].
    Map,
}

/// What the workspace does for the dock.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Wish {
    /// Opens a file as what it is: a scene, a script, the rig of a model.
    Open(PathBuf),
    /// Opens a file in the text editor, perhaps at a line and a column.
    OpenAt(PathBuf, Option<(usize, usize)>),
    /// A file was let go outside of the dock.
    Drop { file: usize, at: Vec2, keys: Modifiers },
    /// Writes the sprite sheet of the clip beside its image.
    SaveClip,
    /// The same, and gives it to the entity that is chosen.
    ApplyClip,
    /// Something in the tab Markers.
    Mark(Press),
    /// Another part of a large scene.
    Load(PartWish),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Category {
    #[default]
    All,
    Scenes,
    Prefabs,
    Scripts,
    /// Presets of the environment.
    Environments,
    /// Material files.
    Materials,
    /// Clothes.
    Garments,
    Outfits,
    Sprites,
    Audio,
    Tilemaps,
    Models,
    /// Files like those of models that hold nothing but animations. Only the list knows them, see [`ClipFiles`].
    Animations,
    /// Pictures that belong to models. Only the list knows them, see [`rows`].
    Textures,
}

impl Category {
    const ALL: [(Self, &str); 14] = [
        (Self::All, "All types"),
        (Self::Scenes, "Scenes"),
        (Self::Prefabs, "Prefabs"),
        (Self::Scripts, "Scripts"),
        (Self::Environments, "Environments"),
        (Self::Materials, "Materials"),
        (Self::Garments, "Garments"),
        (Self::Outfits, "Outfits"),
        (Self::Sprites, "Sprites"),
        (Self::Audio, "Audio"),
        (Self::Tilemaps, "Tilemaps"),
        (Self::Models, "Models"),
        (Self::Animations, "Animations"),
        (Self::Textures, "Textures"),
    ];

    pub fn title(self) -> &'static str {
        Self::ALL.iter().find(|(item, _)| *item == self).map_or("", |(_, name)| *name)
    }

    pub fn path(path: &Path) -> Option<Self> {
        let file = path.file_name()?.to_str()?.to_ascii_lowercase();
        if file.ends_with(".scene.hor") {
            return Some(Self::Scenes);
        }
        if file.ends_with(".prefab.hor") {
            return Some(Self::Prefabs);
        }
        if file.ends_with(super::presets3d::ENDING) {
            return Some(Self::Environments);
        }
        if file.ends_with(PresetKind::Material.ending()) {
            return Some(Self::Materials);
        }
        if file.ends_with(".garment.hor") {
            return Some(Self::Garments);
        }
        if file.ends_with(horizon::components3d::OutfitFile::ENDING) {
            return Some(Self::Outfits);
        }
        match file.rsplit_once('.')?.1 {
            "hor" => Some(Self::Scripts),
            "png" | "jpg" | "jpeg" | "ase" | "aseprite" => Some(Self::Sprites),
            "ogg" | "wav" => Some(Self::Audio),
            "glb" | "gltf" | "obj" => Some(Self::Models),
            "tmx" | "tsx" | "ldtk" => Some(Self::Tilemaps),
            _ => None,
        }
    }
}

/// The texture maps of a sprite, by the ending of their file name, and their badge.
const MAP_ENDINGS: [(&str, &str); 3] = [("_n", "N"), ("_orm", "ORM"), ("_e", "E")];

/// What a card or row shows of a file, made once when the file list changes.
#[derive(Clone)]
struct Row {
    /// What the file is by its ending, and its name without that.
    kind: Kind,
    short: Rc<str>,
    /// The path inside the workspace, with `/`.
    relative: Rc<str>,
    lower: String,
    category: Option<Category>,
    /// The maps folded into this sprite, a bit for each of [`MAP_ENDINGS`].
    maps: u8,
    /// The sprite this file is a map of.
    base: Option<usize>,
    /// The textures of this model, which are folded below its card.
    textures: Vec<usize>,
    /// What a file with nothing but animations says of itself.
    clips: Option<Rc<str>>,
}

/// The name of the surface if the name of a picture says what a surface takes from it, as the exporters of models write
/// it.
fn surface_of(path: &Path) -> Option<String> {
    const ENDINGS: [&str; 17] = [
        "basecolor", "base_color", "albedo", "diffuse", "normal", "roughness", "metallic", "metalness",
        "occlusion", "emissive", "displacement", "specular", "_ao", "_nor_gl", "_nor_dx", "normalgl", "normaldx",
    ];
    let stem = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let surface = ENDINGS.iter().find_map(|ending| stem.strip_suffix(ending))?;
    Some(surface.trim_end_matches('_').to_owned())
}

fn rows(root: Option<&Path>, files: &[PathBuf]) -> Vec<Row> {
    // A folder with models, whose pictures are theirs, also those in the folders below it. The folder of
    // the project itself says nothing.
    let of_models: HashSet<&Path> = files
        .iter()
        .filter(|path| Category::path(path) == Some(Category::Models))
        .filter_map(|path| path.parent())
        .filter(|folder| root != Some(folder))
        .collect();
    // The arm of a knight is a sprite, and `mud_arm` is none beside a `mud_diffuse`.
    let surfaces: HashSet<_> = files.iter().filter_map(|path| Some((path.parent()?, surface_of(path)?))).collect();
    let is_for_a_surface = |path: &Path| {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let beside = stem.rsplit_once('_').zip(path.parent()).map(|((surface, _), folder)| (folder, surface.to_owned()));
        surface_of(path).is_some() || beside.is_some_and(|beside| surfaces.contains(&beside))
    };
    let category = |path: &Path| {
        let category = Category::path(path);
        let folders = path.ancestors().skip(1).take_while(|folder| Some(*folder) != root);
        let texture = category == Some(Category::Sprites)
            && (is_for_a_surface(path)
                || folders.into_iter().any(|folder| {
                    let name = folder.file_name().unwrap_or_default();
                    of_models.contains(folder) || name.eq_ignore_ascii_case("textures")
                }));
        if texture { Some(Category::Textures) } else { category }
    };
    // The brush of a terrain and that of the plants keep there what somebody painted.
    let is_painted = |path: &Path| {
        let folder = path.parent().filter(|folder| folder.parent() == root);
        folder.and_then(Path::file_name).is_some_and(|name| name.eq_ignore_ascii_case("paint"))
    };
    let mut rows: Vec<Row> = files
        .iter()
        .map(|path| {
            let relative = root
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let (mut kind, short) = cards::named(path);
            let mut category = category(path);
            if category == Some(Category::Sprites) && is_painted(path) {
                (kind, category) = (files::PAINT_MAP, Some(Category::Textures));
            } else if category == Some(Category::Textures) {
                kind = files::TEXTURE;
            }
            Row {
                kind,
                short,
                lower: relative.to_ascii_lowercase(),
                relative: relative.into(),
                category,
                maps: 0,
                base: None,
                textures: Vec::new(),
                clips: None,
            }
        })
        .collect();
    let places: HashMap<&Path, usize> = files
        .iter()
        .enumerate()
        .map(|(index, path)| (path.as_path(), index))
        .collect();
    for (index, path) in files.iter().enumerate() {
        if !matches!(rows[index].category, Some(Category::Sprites | Category::Textures)) {
            continue;
        }
        let (Some(stem), Some(ext)) = (
            path.file_stem().and_then(|stem| stem.to_str()),
            path.extension().and_then(|ext| ext.to_str()),
        ) else {
            continue;
        };
        for (bit, (ending, _)) in MAP_ENDINGS.iter().enumerate() {
            if let Some(stem) = stem.strip_suffix(ending)
                && let Some(&base) =
                    places.get(path.with_file_name(format!("{stem}.{ext}")).as_path())
            {
                rows[index].base = Some(base);
                rows[base].maps |= 1 << bit;
                break;
            }
        }
    }
    rows
}

/// What is left of the way to a file below a folder. `None` for one that isn't in it.
fn below<'a>(file: &'a str, folder: &str) -> Option<&'a str> {
    if folder.is_empty() { Some(file) } else { file.strip_prefix(folder)?.strip_prefix('/') }
}

/// The files that the folder, the kind and the search leave, and what they were picked for.
struct Shown {
    category: Category,
    search: String,
    folder: String,
    is_deep: bool,
    entries: Rc<[Entry]>,
}

/// What a card is about.
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    /// A folder by its way from the project on, and how many files are in it and below it.
    Folder { path: Rc<str>, count: usize },
    File {
        file: usize,
        /// Whether it is one of the textures below a model that was unfolded.
        is_below: bool,
    },
}

pub(super) struct AssetsDock {
    pub tab: Tab,
    pub category: Category,
    pub search: String,
    /// The folder that is shown, by its way from that of the project on, and what that one is called.
    folder: String,
    project: String,
    root: Option<PathBuf>,
    /// Whether the files of the folders below it stand there as well.
    pub is_deep: bool,
    pub chosen_folder: Option<Rc<str>>,
    /// How large the cards are, from 0 to 1.
    size: f32,
    pub files: Rc<[PathBuf]>,
    rows: Rc<Vec<Row>>,
    shown: RefCell<Option<Shown>>,
    /// The models whose textures are unfolded.
    unfolded: HashSet<PathBuf>,
    pub selected: Option<usize>,
    log: RefCell<LogFeed>,
    times: RefCell<FrameTimes>,
    /// The cells of the open scene, if it is a large one, and where the camera is.
    cells: RefCell<Option<CellMap>>,
    eye: Cell<Eye>,
    /// The game said something, or there are other times. Only the tab that shows them is drawn again for that.
    is_told: Cell<bool>,
    pub anim: AnimEditor,
    pub marks: MarkerPanel,
    /// The card under the pointer, and its frames if it has any to act out.
    hovered_card: Option<PathBuf>,
    performer: Rc<RefCell<Option<Performer>>>,
    /// Which of these frames is on show.
    frame: Option<usize>,
    /// The file that somebody drags.
    lifted: Option<usize>,
    about: Rc<RefCell<About>>,
    clips: ClipFiles,
    thumbs: Rc<ThumbCache>,
    /// Which thumbnails the cards were drawn with.
    turn: u64,
    /// How long ago somebody looked whether they were written, in seconds.
    since: f32,
    /// The thumbnails of the models of the project, from its folder on.
    models: Option<(PathBuf, ModelThumbnails)>,
    /// The cards that were drawn last.
    seen: Rc<RefCell<Seen>>,
    /// The models without a thumbnail that are on show, or if all of those have one, the next ones of the folder.
    bare: Vec<PathBuf>,
    /// Every model that is shown has its thumbnail.
    is_full: bool,
    /// There is no room for the slider.
    is_narrow: bool,
    wishes: Vec<Wish>,
    asks: Asks,
}

impl Default for AssetsDock {
    fn default() -> Self {
        Self::new(Rc::default())
    }
}

impl AssetsDock {
    pub fn new(thumbs: Rc<ThumbCache>) -> Self {
        Self {
            tab: Tab::default(),
            category: Category::default(),
            search: String::new(),
            folder: String::new(),
            project: String::new(),
            root: None,
            is_deep: false,
            chosen_folder: None,
            size: CardLayout::USUAL,
            files: Rc::default(),
            rows: Rc::default(),
            shown: RefCell::default(),
            unfolded: HashSet::new(),
            selected: None,
            log: RefCell::new(LogFeed::new(MOST_LINES)),
            times: RefCell::default(),
            cells: RefCell::default(),
            eye: Cell::default(),
            is_told: Cell::default(),
            anim: AnimEditor::default(),
            marks: MarkerPanel::default(),
            hovered_card: None,
            performer: Rc::default(),
            frame: None,
            lifted: None,
            about: Rc::default(),
            clips: ClipFiles::default(),
            turn: thumbs.turn(),
            thumbs,
            since: 0.0,
            models: None,
            seen: Rc::default(),
            bare: Vec::new(),
            is_full: false,
            is_narrow: false,
            wishes: Vec::new(),
            asks: Asks::default(),
        }
    }

    fn wish(&mut self, wish: Wish) {
        // A press on another line says that it is chosen, and then that it was taken.
        if self.wishes.last() != Some(&wish) {
            self.wishes.push(wish);
        }
    }

    pub fn has_wishes(&self) -> bool {
        !self.wishes.is_empty()
    }

    pub fn take_wishes(&mut self) -> Vec<Wish> {
        std::mem::take(&mut self.wishes)
    }

    /// The file whose card somebody drags.
    pub fn lifted(&self) -> Option<usize> {
        self.lifted
    }

    pub fn log(&self) -> Ref<'_, LogFeed> {
        self.log.borrow()
    }

    /// Puts a line on the card of a file, in place of its kind.
    pub fn say(&mut self, file: PathBuf, text: &str) {
        let mut about = self.about.borrow_mut();
        about.reasons.remove(&file);
        about.notes.insert(file, text.into());
    }

    /// Says on the card of a file that it can't be shown, and why to whoever rests the pointer on it.
    pub fn cannot_show(&mut self, file: PathBuf, why: &str) {
        self.say(file.clone(), "No preview available");
        self.about.borrow_mut().reasons.insert(file, format!("No preview available: {why}").into());
    }

    /// Whether a file holds nothing but animations, which are for a character and not for a scene.
    pub fn is_animation(&self, file: &Path) -> bool {
        self.clips.of(file).is_some()
    }

    /// Files were written, and a model can hold only animations now, or the other way round.
    pub fn look_for_clips(&mut self) {
        self.clips.look(&self.files);
    }

    /// Takes what was read about animations. Whether the cards are others now, and whether more is to come.
    pub fn poll_clips(&mut self) -> (bool, bool) {
        let is_new = self.clips.poll(&self.files);
        if is_new {
            self.sort_clips();
        }
        (is_new, self.clips.is_looking())
    }

    /// Takes the thumbnails of models that are new, and writes on the cards what there is to say about them. Whether anything is new,
    /// and whether more is on its way.
    fn poll_models(&mut self) -> (bool, bool) {
        self.look_ahead();
        let Some((_, models)) = &mut self.models else { return (false, false) };
        let mut news = Vec::new();
        let more = models.show(&self.bare, &mut news);
        let is_new = !news.is_empty();
        for (file, about) in news {
            match about {
                ModelThumbnail::Drawn(image, says) => {
                    self.say(file.clone(), &says);
                    self.thumbs.give(file, image);
                }
                ModelThumbnail::Says(says) => self.say(file, &says),
                ModelThumbnail::Broken(why) => self.cannot_show(file, &why),
            }
        }
        if is_new {
            self.bare.clear();
        }
        (is_new, more)
    }

    /// These files of the project are others now, or any of them if there are none.
    pub fn models_changed(&mut self, files: &[PathBuf]) {
        if let Some((_, models)) = &mut self.models {
            models.look_again(files);
        }
        self.is_full = false;
    }

    fn sort_clips(&mut self) {
        for (row, file) in Rc::make_mut(&mut self.rows).iter_mut().zip(&*self.files) {
            let clips = self.clips.of(file);
            match (row.category, clips) {
                (Some(Category::Models), Some(_)) => row.category = Some(Category::Animations),
                (Some(Category::Animations), None) => row.category = Some(Category::Models),
                _ => {}
            }
            row.clips = clips.map(|clips| Clips::says(clips).into());
        }
        self.sort_textures();
        *self.shown.get_mut() = None;
    }

    /// Puts every texture below the models that name it.
    fn sort_textures(&mut self) {
        let is_texture = |row: &Row| row.category == Some(Category::Textures) && row.base.is_none();
        let files = self.files.iter().map(PathBuf::as_path).zip(&*self.rows).enumerate();
        let places: HashMap<&Path, usize> =
            files.filter(|(_, (_, row))| is_texture(row)).map(|(index, (file, _))| (file, index)).collect();
        for (row, file) in Rc::make_mut(&mut self.rows).iter_mut().zip(&*self.files) {
            row.textures.clear();
            if row.category == Some(Category::Models) {
                let named = self.clips.textures(file).iter();
                row.textures.extend(named.filter_map(|texture| places.get(texture.as_path())));
                row.textures.sort_unstable();
                row.textures.dedup();
            }
        }
    }

    /// Shows the textures of a model behind its card, or puts them away again.
    pub fn fold(&mut self, model: usize) {
        let Some(file) = self.files.get(model) else { return };
        if !self.unfolded.remove(file) {
            self.unfolded.insert(file.clone());
        }
        *self.shown.get_mut() = None;
    }

    pub fn scan(root: &Path) -> Scan {
        fn visit(root: &Path, scan: &mut Scan, visited: &mut usize, depth: usize) {
            if depth > 24 || *visited >= 32_000 {
                return;
            }
            let mut entries = match read_dir(root).and_then(Iterator::collect::<io::Result<Vec<_>>>) {
                Ok(entries) => entries,
                Err(why) => return scan.missed(root.to_path_buf(), why),
            };
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                *visited += 1;
                if *visited > 32_000 || scan.files.len() >= 8000 {
                    break;
                }
                let kind = match entry.file_type() {
                    Ok(kind) => kind,
                    Err(why) => {
                        scan.missed(entry.path(), why);
                        continue;
                    }
                };
                if kind.is_symlink() {
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.')
                    || matches!(
                        name.as_ref(),
                        "target"
                            | "bin"
                            | "obj"
                            | "node_modules"
                            | "vendor"
                            | "dist"
                            | "publish"
                            | "build"
                            | "out"
                    )
                {
                    continue;
                }
                let path = entry.path();
                if kind.is_dir() {
                    visit(&path, scan, visited, depth + 1);
                } else if Category::path(&path).is_some()
                    || super::growth_paint::is_growth_file(&path)
                    || super::block_mesh::is_block_file(&path)
                {
                    let stamp = entry.metadata().map(|file| stamp(&file)).unwrap_or_else(|why| {
                        scan.missed(path.clone(), why);
                        (None, 0)
                    });
                    scan.files.push((path, stamp));
                }
            }
        }
        let mut scan = Scan::default();
        visit(root, &mut scan, &mut 0, 0);
        scan.files.sort();
        scan
    }

    /// The card of a file is under the pointer, or none is. It acts out its frames.
    fn hover_card(&mut self, file: Option<usize>) {
        let path = file.and_then(|file| self.files.get(file));
        if self.hovered_card.as_ref() != path {
            self.hovered_card = path.cloned();
            let acts = self.hovered_card.as_deref().and_then(|path| Performer::new(path, self.root.as_deref()));
            *self.performer.borrow_mut() = acts;
        }
    }

    pub fn set_files(&mut self, root: Option<&Path>, files: Vec<PathBuf>) {
        self.hovered_card = None;
        self.performer.borrow_mut().take();
        self.root = root.map(Path::to_owned);
        self.rows = Rc::new(rows(root, &files));
        self.project = root.and_then(Path::file_name).map_or_else(|| "project".into(), |name| name.to_string_lossy().into_owned());
        // A folder without a file in it is gone, or it is that of another project.
        while !self.folder.is_empty()
            && !self.rows.iter().any(|row| row.category.is_some() && below(&row.relative, &self.folder).is_some())
        {
            self.folder.truncate(self.folder.rfind('/').unwrap_or(0));
            self.asks.top(CARDS);
        }
        self.chosen_folder = None;
        self.files = files.into();
        self.is_full = false;
        if self.models.as_ref().map(|(of, _)| of.as_path()) != root {
            self.models = root.map(|root| (root.to_owned(), ModelThumbnails::new(root, thumbs::LARGE, thumbs::kept())));
            *self.about.borrow_mut() = About::default();
        }
        self.clips.look(&self.files);
        self.sort_clips();
    }

    /// Shows the files of a folder, by its way from that of the project on.
    pub fn go_to(&mut self, folder: &str) {
        folder.clone_into(&mut self.folder);
        self.chosen_folder = None;
        self.asks.top(CARDS);
    }

    /// Whether files of several folders stand together. Who looks for a name or a kind doesn't know the folder.
    fn is_flat(&self) -> bool {
        self.is_deep || self.category != Category::All || !self.search.is_empty()
    }

    /// What the folder, the kind and the search leave. A texture map stays folded into its sprite unless the search names the
    /// map and not the sprite, and a texture below its model in the same way, except where only textures are on show.
    fn shown(&self) -> Rc<[Entry]> {
        let mut shown = self.shown.borrow_mut();
        if let Some(shown) = shown.as_ref()
            && shown.category == self.category
            && shown.search == self.search
            && shown.folder == self.folder
            && shown.is_deep == self.is_deep
        {
            return Rc::clone(&shown.entries);
        }
        let needle = self.search.to_ascii_lowercase().replace('\\', "/");
        let is_flat = self.is_flat();
        // The names of the folders above are no reason to be found.
        let is_found = |row: &Row| {
            let inside = below(&row.relative, &self.folder).filter(|rest| is_flat || !rest.contains('/'));
            inside.is_some_and(|rest| row.lower[row.lower.len() - rest.len()..].contains(&needle))
        };
        let folded: HashSet<usize> = match self.category {
            Category::Textures => HashSet::new(),
            _ => self.rows.iter().filter(|row| is_found(row)).flat_map(|row| row.textures.iter().copied()).collect(),
        };
        let mut entries = if is_flat { Vec::new() } else { self.folders() };
        for (file, row) in self.rows.iter().enumerate() {
            let is_shown = row.category.is_some_and(|kind| self.category == Category::All || kind == self.category)
                && is_found(row)
                && row.base.is_none_or(|base| !is_found(&self.rows[base]))
                && !folded.contains(&file);
            if !is_shown {
                continue;
            }
            entries.push(Entry::File { file, is_below: false });
            if self.unfolded.contains(&self.files[file]) {
                entries.extend(row.textures.iter().map(|&file| Entry::File { file, is_below: true }));
            }
        }
        let entries: Rc<[Entry]> = entries.into();
        *shown = Some(Shown {
            category: self.category,
            search: self.search.clone(),
            folder: self.folder.clone(),
            is_deep: self.is_deep,
            entries: Rc::clone(&entries),
        });
        entries
    }

    /// The folders in the one that is shown, by their names.
    fn folders(&self) -> Vec<Entry> {
        let mut counts: BTreeMap<String, (&str, usize)> = BTreeMap::new();
        for row in self.rows.iter().filter(|row| row.category.is_some()) {
            if let Some((name, _)) = below(&row.relative, &self.folder).and_then(|rest| rest.split_once('/')) {
                counts.entry(name.to_lowercase()).or_insert((name, 0)).1 += 1;
            }
        }
        let way = |name: &str| if self.folder.is_empty() { name.into() } else { format!("{}/{name}", self.folder).into() };
        counts.into_values().map(|(name, count)| Entry::Folder { path: way(name), count }).collect()
    }

    /// How many files there are of a type, or of all.
    pub fn count_of(&self, category: Category) -> usize {
        let counts = |row: &&Row| row.category.is_some_and(|own| category == Category::All || own == category);
        self.rows.iter().filter(counts).count()
    }

    /// The game runs no longer.
    pub fn forget_times(&self) {
        self.times.take();
        self.is_told.set(true);
    }

    pub fn tell_metrics(&self, metrics: Metrics) {
        self.times.borrow_mut().metrics = Some(metrics);
        self.is_told.set(true);
    }

    pub fn tell_workers(&self, count: Option<usize>, tasks: Option<Vec<WorkerTaskSpan>>) {
        let mut times = self.times.borrow_mut();
        times.workers = count.unwrap_or(times.workers);
        if let Some(tasks) = tasks {
            times.tasks = tasks;
        }
        self.is_told.set(true);
    }
}

#[cfg(test)]
mod tests {
    use horizon_ui::view::ViewModel;

    use super::*;

    /// The names of what is on show, a folder with how many files it has.
    fn names(dock: &AssetsDock) -> Vec<String> {
        let name = |entry: &Entry| match entry {
            Entry::Folder { path, count } => format!("{path}/ {count}"),
            Entry::File { file, .. } => dock.rows[*file].relative.to_string(),
        };
        dock.shown().iter().map(name).collect()
    }

    #[test]
    fn only_what_horizon_plays_is_audio() {
        let kinds = ["shot.ogg", "Rain.WAV", "theme.mp3", "theme.flac"].map(|name| Category::path(Path::new(name)));
        assert_eq!(kinds, [Some(Category::Audio), Some(Category::Audio), None, None]);
    }

    #[test]
    fn a_folder_shows_what_is_in_it_and_a_search_all_below_it() {
        let root = Path::new("game");
        let files = |names: &[&str]| names.iter().map(|name| root.join(name)).collect::<Vec<_>>();
        let mut dock = AssetsDock::default();
        let all = ["models/Fern/leaf.hor", "models/Fern/stem.hor", "models/rock.hor", "project.hor", "Scripts/Gate.hor", "Scripts/Rock.hor"];
        dock.set_files(Some(root), files(&all));
        assert_eq!(names(&dock), ["models/ 3", "Scripts/ 2", "project.hor"]);
        dock.go_to("models");
        assert_eq!(names(&dock), ["models/Fern/ 2", "models/rock.hor"]);
        dock.search = "fern".into();
        assert_eq!(names(&dock), all[..2], "the name of a folder counts");
        dock.search = "model".into();
        assert!(names(&dock).is_empty(), "but not that of the one that is shown");
        dock.search = "leaf".into();
        assert_eq!(names(&dock), all[..1]);
        dock.search.clear();
        dock.go_to("");
        dock.category = Category::Scripts;
        assert_eq!(names(&dock), all, "of a kind there are all of them");
        dock.category = Category::All;
        dock.is_deep = true;
        assert_eq!(names(&dock), all);

        // Without its last file a folder is gone, and the one above it is shown.
        dock.is_deep = false;
        dock.go_to("models/Fern");
        dock.set_files(Some(root), files(&all[2..]));
        assert_eq!(names(&dock), ["models/rock.hor"]);
        dock.set_files(Some(Path::new("other")), vec![Path::new("other").join("A.hor")]);
        assert_eq!(names(&dock), ["A.hor"]);
    }

    #[test]
    fn growth_sidecars_stay_in_the_file_list_without_appearing_in_assets() {
        let root = Path::new("game");
        let all = ["paint/ivy.growth", "walls/Brick.glb", "walls/Brick.growth", "Wall.scene.hor"];
        let mut dock = AssetsDock::default();
        dock.set_files(Some(root), all.map(|name| root.join(name)).to_vec());
        assert_eq!(dock.files.len(), all.len());
        assert_eq!(names(&dock), ["walls/ 1", "Wall.scene.hor"]);
        dock.go_to("walls");
        assert_eq!(names(&dock), ["walls/Brick.glb"]);
        dock.go_to("");
        dock.is_deep = true;
        let names = names(&dock);
        assert_eq!(names, ["walls/Brick.glb", "Wall.scene.hor"]);
        assert_eq!(names.len(), dock.count_of(Category::All));
    }

    #[test]
    fn names_have_any_letters() {
        let root = Path::new("größe");
        let all = ["Café.hor", "Straße/日本語.scene.hor", "Straße/é.png", "日本語.hor"];
        let mut dock = AssetsDock::default();
        dock.set_files(Some(root), all.map(|name| root.join(name)).to_vec());
        assert_eq!(names(&dock), ["Straße/ 2", "Café.hor", "日本語.hor"]);
        dock.go_to("Straße");
        assert_eq!(names(&dock), all[1..3]);
        dock.go_to("");
        dock.search = "日本".into();
        assert_eq!(names(&dock), [all[1], all[3]]);
    }

    #[test]
    fn only_kinds_that_the_project_has_are_offered() {
        let mut dock = AssetsDock::default();
        dock.set_files(Some(Path::new("game")), ["game/a.wav", "game/b.wav", "game/C.hor"].map(PathBuf::from).to_vec());
        assert_eq!(dock.menu(view::KIND, Some(0)).labels(), ["All types", "Scripts", "Audio", "Include Subfolders"]);
        assert_eq!([Category::All, Category::Scripts, Category::Audio].map(|kind| dock.count_of(kind)), [3, 1, 2]);
    }

    #[test]
    fn pictures_of_models_are_textures() {
        let files = [
            "cat.png", "cat_n.png", "hall.glb", "models/chair.glb", "models/maps/Seat.png",
            "sprites/tree.png", "surfaces/Wood_BaseColor.png", "textures/moss.jpg",
        ];
        let kinds: Vec<_> = rows(Some(Path::new("game")), &files.map(|file| Path::new("game").join(file)))
            .into_iter()
            .map(|row| row.category.unwrap().title())
            .collect();
        // A model beside the project file doesn't turn every sprite of the game into a texture.
        let expected =
            ["Sprites", "Sprites", "Models", "Models", "Textures", "Sprites", "Textures", "Textures"];
        assert_eq!(kinds, expected);
    }

    #[test]
    fn a_painted_map_of_a_terrain_is_no_sprite() {
        let files = ["paint/hills.png", "textures/moss.jpg", "sprites/tree.png", "sprites/paint/coat.png"];
        let rows = rows(Some(Path::new("game")), &files.map(|file| Path::new("game").join(file)));
        let words: Vec<_> = rows.iter().map(|row| row.kind.word).collect();
        assert_eq!(words, ["paint map", "texture", "image", "image"]);
    }

    #[test]
    fn a_file_with_only_animations_is_no_model() {
        let root = std::env::temp_dir().join(format!("hex-animations-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let glb = |json: &str| {
            let length = |bytes: usize| (bytes as u32).to_le_bytes();
            [&b"glTF\x02\0\0\0"[..], &length(20 + json.len()), &length(json.len()), b"JSON", json.as_bytes()].concat()
        };
        let walk = r#"{"animations":[{"samplers":[{"input":0}]}],"accessors":[{"max":[3.3]}]}"#;
        let model = r#"{"animations":[{"samplers":[]}],"meshes":[{"primitives":[]}]}"#;
        let files = ["chair.obj", "robot.glb", "walk.glb"].map(|name| root.join(name));
        for (file, content) in files.iter().zip([vec![], glb(model), glb(walk)]) {
            std::fs::write(file, content).unwrap();
        }
        let mut dock = AssetsDock::default();
        dock.set_files(Some(&root), files.to_vec());
        let read = |dock: &mut AssetsDock| {
            let started = std::time::Instant::now();
            while dock.poll_clips().1 {
                assert!(started.elapsed().as_secs() < 20, "the files are never read");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            dock.rows.iter().map(|row| row.category.unwrap().title()).collect::<Vec<_>>()
        };
        assert_eq!(read(&mut dock), ["Models", "Models", "Animations"]);
        assert_eq!(dock.clips.of(&files[2]).map(Clips::says).as_deref(), Some("animation, 3.3 s"));
        dock.category = Category::Animations;
        assert_eq!(names(&dock), ["walk.glb"]);
        dock.category = Category::Models;
        assert_eq!(names(&dock), ["chair.obj", "robot.glb"]);

        // Another program writes a mesh into it, and takes that of the other one away. Both are longer now, as the time
        // of a file is no finer than some disks keep it.
        std::fs::write(&files[1], glb(&format!("{walk}  "))).unwrap();
        std::fs::write(&files[2], glb(&format!("{model}        "))).unwrap();
        dock.look_for_clips();
        assert_eq!(read(&mut dock), ["Models", "Animations", "Models"]);

        // What a card can't show says why, until there is something else to say.
        dock.cannot_show(files[0].clone(), "it is empty");
        let about = Rc::clone(&dock.about);
        let says = |of: &HashMap<PathBuf, Rc<str>>| of.get(&files[0]).map(ToString::to_string).unwrap_or_default();
        assert_eq!((says(&about.borrow().notes), says(&about.borrow().reasons)), ("No preview available".to_owned(), "No preview available: it is empty".to_owned()));
        dock.say(files[0].clone(), "12 triangles");
        assert!(about.borrow().reasons.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_lies_beside_the_picture_of_a_surface_belongs_to_it() {
        let files = ["mud_diffuse.jpg", "mud_arm.jpg", "mud_nor_gl.jpg", "knight.png", "knight_arm.png", "other/mud_arm.png"];
        let rows = rows(Some(Path::new("game")), &files.map(|file| Path::new("game").join(file)));
        let kinds: Vec<_> = rows.iter().map(|row| row.category.unwrap().title()).collect();
        assert_eq!(kinds, ["Textures", "Textures", "Textures", "Sprites", "Sprites", "Sprites"]);
    }

    #[test]
    fn scan_includes_block_mesh_files_in_shapes_folders() {
        let folder = tempfile::tempdir().unwrap();
        let shapes = folder.path().join("scenes/Yard.scene.hor.shapes");
        std::fs::create_dir_all(&shapes).unwrap();
        let block = shapes.join("piece.block.json");
        std::fs::write(&block, "{}").unwrap();
        let found = AssetsDock::scan(folder.path()).whole().unwrap();
        assert!(found.contains(&block), "expected {block:?} in {found:?}");
    }
}
