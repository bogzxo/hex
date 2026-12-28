//! The dock below the viewport: the files of the project, what the game says and where its time goes. The tab with the markers and
//! the one with the animations of sprites are painted elsewhere.
//!
//! Here is what the tabs know. How they look is in the files beside this one.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use horizon::assets3d::thumbnails::{ModelThumbnail, ModelThumbnails};
use horizon_core::Rect;
use horizon_ui::Paint;

use self::clip_files::{ClipFiles, Clips};
use super::anim_editor::AnimEditor;
use super::listing::{Stamp, stamp};
use super::runtime::WorkerTaskSpan;
use super::thumbs::{self, Performer, ThumbCache};
use super::{Hit, Region};
use horizon_ui::lists::CardLayout;
use horizon_ui::look::files::{self, Kind};
use horizon_ui::look::parts;
use horizon_ui::look::{Density, Rows, State, height, space};

mod cards;
mod clip_files;
mod console;
mod profiler;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Assets,
    /// The view paints this one itself.
    Markers,
    Animation,
    Console,
    Profiler,
}

const TABS: [(Tab, &str); 5] = [
    (Tab::Assets, "Assets"),
    (Tab::Markers, "Markers"),
    (Tab::Animation, "Sprite & Anim"),
    (Tab::Console, "Console"),
    (Tab::Profiler, "Profiler"),
];

/// What the dock is painted with.
pub(super) struct Around<'a> {
    pub thumbs: &'a ThumbCache,
    pub frame_ms: f32,
    pub pointer: Option<Vec2>,
}

impl Around<'_> {
    fn is_over(&self, area: Rect) -> bool {
        self.pointer.is_some_and(|point| area.contains(point))
    }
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
    const ALL: [(Self, &str); 11] = [
        (Self::All, "All types"),
        (Self::Scenes, "Scenes"),
        (Self::Prefabs, "Prefabs"),
        (Self::Scripts, "Scripts"),
        (Self::Environments, "Environments"),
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
        match file.rsplit_once('.')?.1 {
            "hor" => Some(Self::Scripts),
            "png" | "jpg" | "jpeg" | "ase" | "aseprite" => Some(Self::Sprites),
            "ogg" | "wav" | "mp3" | "flac" => Some(Self::Audio),
            "glb" | "gltf" | "obj" => Some(Self::Models),
            "tmx" | "tsx" | "ldtk" => Some(Self::Tilemaps),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Severity {
    #[default]
    Info,
    Warn,
    Error,
}

pub(super) struct Line {
    pub text: String,
    pub severity: Severity,
}

fn severity(text: &str, stderr: bool) -> Severity {
    let lower = text.to_ascii_lowercase();
    if lower.contains("error") || lower.starts_with("panic") || stderr && lower.contains("failed") {
        Severity::Error
    } else if stderr || lower.contains("warn") {
        Severity::Warn
    } else {
        Severity::Info
    }
}

/// A line as the console shows it.
fn clean(line: &str) -> String {
    line.replace('\t', "    ").chars().filter(|letter| !letter.is_control()).collect()
}

pub(super) fn location(line: &str) -> Option<(PathBuf, usize, usize)> {
    for word in line.split_whitespace() {
        let word = word.trim_matches(['(', ')', ',', '"', '\'']);
        if let Some((path, coords)) = word.split_once(".hor:") {
            let mut parts = coords.trim_end_matches(':').split(':');
            if let (Some(row), Some(col)) = (parts.next(), parts.next())
                && let (Ok(row), Ok(col)) = (row.parse(), col.parse())
            {
                return Some((PathBuf::from(format!("{path}.hor")), row, col));
            }
        }
    }
    None
}

/// The texture maps of a sprite, by the ending of their file name, and their badge.
const MAP_ENDINGS: [(&str, &str); 3] = [("_n", "N"), ("_orm", "ORM"), ("_e", "E")];

/// What a card or row shows of a file, made once when the file list changes.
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
    cards: Rc<[Card]>,
    /// Whether every model among them has its thumbnail.
    is_full: Cell<bool>,
}

/// What is on show.
#[derive(Clone, Debug, PartialEq)]
enum Card {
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
    /// Whether the files of the folders below it stand there as well.
    pub is_deep: bool,
    pub chosen_folder: Option<Rc<str>>,
    /// How large the cards are, from 0 to 1.
    pub size: f32,
    /// How high rows were when they were painted.
    rows_now: Cell<Rows>,
    pub offset: f32,
    pub files: Vec<PathBuf>,
    rows: Vec<Row>,
    shown: RefCell<Option<Shown>>,
    /// The models whose textures are unfolded.
    unfolded: HashSet<PathBuf>,
    pub selected: Option<usize>,
    pub severity: Option<Severity>,
    pub console: VecDeque<Line>,
    /// How many lines have left the console at its beginning, and the numbers of the lines that go on, of stdout and stderr.
    gone: usize,
    unfinished: [Option<usize>; 2],
    pub metrics: Option<horizon::bridge::Metrics>,
    pub worker_count: usize,
    pub worker_tasks: Vec<WorkerTaskSpan>,
    pub anim: AnimEditor,
    /// The card under the pointer, and its frames if it has any to act out.
    hovered_card: Option<PathBuf>,
    performer: Option<Performer>,
    /// What there is to say about a file beside its kind.
    notes: HashMap<PathBuf, Rc<str>>,
    /// Why a file can't be shown.
    reasons: HashMap<PathBuf, Rc<str>>,
    clips: ClipFiles,
    /// The thumbnails of the models of the project, from its folder on.
    models: Option<(PathBuf, ModelThumbnails)>,
    /// The models without a thumbnail that are on show, or if all of those have one, the next ones of the folder.
    bare: RefCell<Vec<PathBuf>>,
    /// How far the list of markers can be scrolled.
    pub over: Cell<f32>,
}

impl Default for AssetsDock {
    fn default() -> Self {
        let row = Density::default().row();
        Self {
            tab: Tab::default(),
            category: Category::default(),
            search: String::new(),
            folder: String::new(),
            project: String::new(),
            is_deep: false,
            chosen_folder: None,
            size: CardLayout::USUAL,
            rows_now: Cell::new(Rows { line: row, field: row, list: row, part: row }),
            offset: 0.0,
            files: Vec::new(),
            rows: Vec::new(),
            shown: RefCell::default(),
            unfolded: HashSet::new(),
            selected: None,
            severity: None,
            console: VecDeque::new(),
            gone: 0,
            unfinished: [None; 2],
            metrics: None,
            worker_count: 0,
            worker_tasks: Vec::new(),
            anim: AnimEditor::default(),
            hovered_card: None,
            performer: None,
            notes: HashMap::new(),
            reasons: HashMap::new(),
            clips: ClipFiles::default(),
            models: None,
            bare: RefCell::default(),
            over: Cell::default(),
        }
    }
}

impl AssetsDock {
    /// Puts a line on the card of a file, in place of its kind.
    pub fn say(&mut self, file: PathBuf, text: &str) {
        self.reasons.remove(&file);
        self.notes.insert(file, text.into());
    }

    /// Says on the card of a file that it can't be shown, and why to whoever rests the pointer on it.
    pub fn cannot_show(&mut self, file: PathBuf, why: &str) {
        self.say(file.clone(), "Can't be shown");
        self.reasons.insert(file, format!("Can't be shown: {why}").into());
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

    /// Gives `thumbs` those of models that are new, and writes on the cards what there is to say about them. Whether anything is new, and
    /// whether more is on its way.
    pub fn poll_models(&mut self, thumbs: &mut ThumbCache) -> (bool, bool) {
        let Some((_, models)) = &mut self.models else { return (false, false) };
        let mut news = Vec::new();
        let more = models.show(self.bare.get_mut(), &mut news);
        let is_new = !news.is_empty();
        for (file, about) in news {
            match about {
                ModelThumbnail::Drawn(picture, says) => {
                    self.say(file.clone(), &says);
                    thumbs.give(file, picture);
                }
                ModelThumbnail::Says(says) => self.say(file, &says),
                ModelThumbnail::Broken(why) => self.cannot_show(file, &why),
            }
        }
        (is_new, more)
    }

    /// These files of the project are others now, or any of them if there are none.
    pub fn models_changed(&mut self, files: &[PathBuf]) {
        if let Some((_, models)) = &mut self.models {
            models.look_again(files);
        }
    }

    fn sort_clips(&mut self) {
        for (row, file) in self.rows.iter_mut().zip(&self.files) {
            match (row.category, self.clips.of(file)) {
                (Some(Category::Models), Some(_)) => row.category = Some(Category::Animations),
                (Some(Category::Animations), None) => row.category = Some(Category::Models),
                _ => {}
            }
        }
        self.sort_textures();
        *self.shown.get_mut() = None;
    }

    /// Puts every texture below the models that name it.
    fn sort_textures(&mut self) {
        let is_texture = |row: &Row| row.category == Some(Category::Textures) && row.base.is_none();
        let files = self.files.iter().map(PathBuf::as_path).zip(&self.rows).enumerate();
        let places: HashMap<&Path, usize> =
            files.filter(|(_, (_, row))| is_texture(row)).map(|(index, (file, _))| (file, index)).collect();
        for (row, file) in self.rows.iter_mut().zip(&self.files) {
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

    pub fn scan(root: &Path) -> Vec<(PathBuf, Stamp)> {
        fn visit(root: &Path, output: &mut Vec<(PathBuf, Stamp)>, visited: &mut usize, depth: usize) {
            if depth > 24 || *visited >= 32_000 {
                return;
            }
            let Ok(entries) = std::fs::read_dir(root) else {
                return;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                *visited += 1;
                if *visited > 32_000 || output.len() >= 8000 {
                    break;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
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
                    visit(&path, output, visited, depth + 1);
                } else if Category::path(&path).is_some() {
                    let stamp = entry.metadata().map_or((None, 0), |file| stamp(&file));
                    output.push((path, stamp));
                }
            }
        }
        let mut files = Vec::new();
        visit(root, &mut files, &mut 0, 0);
        files.sort();
        files
    }

    /// Follows the pointer over the cards, so that the one under it performs.
    pub fn hover_card(&mut self, card: Option<usize>, root: Option<&Path>) -> bool {
        let path = card
            .filter(|_| self.tab == Tab::Assets)
            .and_then(|card| self.files.get(card));
        if self.hovered_card.as_ref() == path {
            return false;
        }
        self.hovered_card = path.cloned();
        let was = self.performer.is_some();
        self.performer = self
            .hovered_card
            .as_deref()
            .and_then(|path| Performer::new(path, root));
        was || self.performer.is_some()
    }

    pub fn set_files(&mut self, root: Option<&Path>, files: Vec<PathBuf>) {
        self.hovered_card = None;
        self.performer = None;
        self.rows = rows(root, &files);
        self.project = root.and_then(Path::file_name).map_or_else(|| "project".into(), |name| name.to_string_lossy().into_owned());
        // A folder without a file in it is gone, or it is that of another project.
        while !self.folder.is_empty() && !self.rows.iter().any(|row| below(&row.relative, &self.folder).is_some()) {
            self.folder.truncate(self.folder.rfind('/').unwrap_or(0));
            self.offset = 0.0;
        }
        self.chosen_folder = None;
        self.files = files;
        if self.models.as_ref().map(|(of, _)| of.as_path()) != root {
            self.models = root.map(|root| (root.to_owned(), ModelThumbnails::new(root, thumbs::LARGE, thumbs::kept())));
            self.notes.clear();
            self.reasons.clear();
        }
        self.clips.look(&self.files);
        self.sort_clips();
    }

    /// Shows the files of a folder, by its way from that of the project on.
    pub fn go_to(&mut self, folder: &str) {
        folder.clone_into(&mut self.folder);
        (self.chosen_folder, self.offset) = (None, 0.0);
    }

    /// Whether files of several folders stand together. Who looks for a name or a kind doesn't know the folder.
    fn is_flat(&self) -> bool {
        self.is_deep || self.category != Category::All || !self.search.is_empty()
    }

    /// What the folder, the kind and the search leave. A texture map stays folded into its sprite unless the search names the
    /// map and not the sprite, and a texture below its model in the same way, except where only textures are on show.
    fn shown(&self) -> Rc<[Card]> {
        let mut shown = self.shown.borrow_mut();
        if let Some(shown) = shown.as_ref()
            && shown.category == self.category
            && shown.search == self.search
            && shown.folder == self.folder
            && shown.is_deep == self.is_deep
        {
            return Rc::clone(&shown.cards);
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
        let mut cards = if is_flat { Vec::new() } else { self.folders() };
        for (file, row) in self.rows.iter().enumerate() {
            let is_shown = (self.category == Category::All || row.category == Some(self.category))
                && is_found(row)
                && row.base.is_none_or(|base| !is_found(&self.rows[base]))
                && !folded.contains(&file);
            if !is_shown {
                continue;
            }
            cards.push(Card::File { file, is_below: false });
            if self.unfolded.contains(&self.files[file]) {
                cards.extend(row.textures.iter().map(|&file| Card::File { file, is_below: true }));
            }
        }
        let cards: Rc<[Card]> = cards.into();
        *shown = Some(Shown {
            category: self.category,
            search: self.search.clone(),
            folder: self.folder.clone(),
            is_deep: self.is_deep,
            cards: Rc::clone(&cards),
            is_full: Cell::default(),
        });
        cards
    }

    /// The folders in the one that is shown, by their names.
    fn folders(&self) -> Vec<Card> {
        let mut counts: BTreeMap<String, (&str, usize)> = BTreeMap::new();
        for row in &self.rows {
            if let Some((name, _)) = below(&row.relative, &self.folder).and_then(|rest| rest.split_once('/')) {
                counts.entry(name.to_lowercase()).or_insert((name, 0)).1 += 1;
            }
        }
        let way = |name: &str| if self.folder.is_empty() { name.into() } else { format!("{}/{name}", self.folder).into() };
        counts.into_values().map(|(name, count)| Card::Folder { path: way(name), count }).collect()
    }

    /// The kinds of files that the project has, each with how many, and whether the folders below count.
    pub fn kinds_menu(&self) -> Vec<(String, Hit)> {
        let offered = |category| category == Category::All || category == self.category || self.count_of(category) > 0;
        let kinds = Category::ALL.into_iter().filter(|(category, _)| offered(*category));
        let kinds = kinds.map(|(category, name)| (name.to_owned(), Hit::AssetCategory(category)));
        kinds.chain([("Files of All Folders Below".to_owned(), Hit::AssetDeep)]).collect()
    }

    /// How many files there are of a type, or of all.
    pub fn count_of(&self, category: Category) -> usize {
        let counts = |row: &&Row| row.category.is_some_and(|own| category == Category::All || own == category);
        self.rows.iter().filter(counts).count()
    }

    pub fn push(&mut self, text: String, stderr: bool) {
        let severity = severity(&text, stderr);
        for part in text.split(['\n', '\r']).filter(|part| !part.is_empty()) {
            self.push_line(clean(part), severity);
        }
    }

    fn push_line(&mut self, text: String, severity: Severity) {
        if self.console.len() >= 500 {
            self.console.pop_front();
            self.gone += 1;
        }
        self.console.push_back(Line { text, severity });
    }

    /// Adds to the line that the game writes just now, which begins with its first letter and ends with `ends`.
    pub fn grow(&mut self, text: &str, stderr: bool, ends: bool) {
        for (at, part) in text.split(['\n', '\r']).enumerate() {
            let unfinished = &mut self.unfinished[usize::from(stderr)];
            if at > 0 {
                *unfinished = None;
            }
            if part.is_empty() {
                continue;
            }
            let line = (*unfinished).and_then(|number| self.console.get_mut(number.checked_sub(self.gone)?));
            if let Some(line) = line {
                line.text.push_str(&clean(part));
                line.severity = severity(&line.text, stderr);
            } else {
                self.push_line(clean(part), severity(part, stderr));
                self.unfinished[usize::from(stderr)] = Some(self.gone + self.console.len() - 1);
            }
        }
        if ends {
            self.unfinished[usize::from(stderr)] = None;
        }
    }

    /// The part of the dock under its tabs.
    pub fn body(bounds: Rect) -> Rect {
        Rect::new(bounds.x, bounds.y + height::HEAD, bounds.width, (bounds.height - height::HEAD).max(0.0))
    }

    /// The part of it that things stand in.
    pub fn inside(bounds: Rect) -> Rect {
        let body = Self::body(bounds);
        Rect::new(body.x + space::EDGE, body.y + space::NEAR, (body.width - space::EDGE * 2.0).max(0.0), (body.height - space::NEAR).max(0.0))
    }

    pub fn max_scroll(&self, bounds: Rect) -> f32 {
        let (body, rows) = (Self::inside(bounds), self.rows_now.get());
        match self.tab {
            Tab::Markers => self.over.get(),
            Tab::Assets => {
                let count = self.shown().len();
                CardLayout::new(self.size, count, body.size(), rows.list).overflow(count, body.height)
            }
            Tab::Console => self.console_overflow(rows, body.height),
            Tab::Profiler => self.profiler_overflow(rows, body.height),
            Tab::Animation => 0.0,
        }
    }

    /// What the tabs leave of their line.
    pub fn tools(bounds: Rect) -> Rect {
        let tabs = TABS.iter().map(|(_, title)| parts::tab_width(title) + space::STEP).sum::<f32>();
        let x = bounds.x + space::EDGE + tabs;
        Rect::new(x, bounds.y, (bounds.right() - space::EDGE - x).max(0.0), height::HEAD)
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, bounds: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        self.rows_now.set(t.rows());
        ctx.canvas.fill_rect(bounds, t.panel());
        let mut x = bounds.x + space::EDGE;
        for (tab, title) in TABS {
            let place = Rect::new(x, bounds.y, parts::tab_width(title), height::HEAD);
            let press = Rect::new(place.x - space::INNER, place.y, place.width + space::INNER * 2.0, place.height);
            parts::tab(ctx.canvas, ctx.font, t, place, title, self.tab == tab, true, State::over(around.is_over(press)));
            hits.push(Region::new(press, Hit::DockTab(tab), title));
            x = place.right() + space::STEP;
        }
        let tools = Self::tools(bounds);
        let body = Self::inside(bounds);
        match self.tab {
            Tab::Markers => {}
            Tab::Assets => {
                self.paint_asset_tools(ctx, tools, around, hits);
                self.paint_assets(ctx, body, around, hits);
            }
            Tab::Console => {
                self.paint_console_tools(ctx, tools, around, hits);
                self.paint_console(ctx, body, around, hits);
            }
            Tab::Profiler => {
                self.paint_profiler_tools(ctx, tools, around);
                self.paint_profiler(ctx, body, hits);
            }
            Tab::Animation => {
                let selected = self.selected.and_then(|at| self.files.get(at));
                let sprite = selected.filter(|path| Category::path(path) == Some(Category::Sprites));
                self.anim.paint(ctx, (tools, body), sprite.map(PathBuf::as_path), around.pointer, hits);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_game_prints_without_an_end_grows_in_one_line() {
        let mut dock = AssetsDock::default();
        dock.grow("hp ", false, false);
        dock.grow("a warning", true, true);
        dock.grow("7", false, false);
        dock.push("Saved".into(), false);
        dock.grow("", false, true);
        dock.grow("next", false, true);
        let lines = |dock: &AssetsDock| dock.console.iter().map(|line| line.text.clone()).collect::<Vec<_>>();
        assert_eq!(lines(&dock), ["hp 7", "a warning", "Saved", "next"]);
        assert_eq!(dock.console[1].severity, Severity::Warn);

        // A line that has left the console begins again.
        dock.grow("old", false, false);
        for number in 0..500 {
            dock.push(number.to_string(), false);
        }
        dock.grow("er", false, true);
        assert_eq!((dock.console.len(), dock.console[499].text.as_str()), (500, "er"));
    }

    /// The names of what is on show, a folder with how many files it has.
    fn names(dock: &AssetsDock) -> Vec<String> {
        let name = |card: &Card| match card {
            Card::Folder { path, count } => format!("{path}/ {count}"),
            Card::File { file, .. } => dock.rows[*file].relative.to_string(),
        };
        dock.shown().iter().map(name).collect()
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
    fn names_have_any_letters() {
        let root = Path::new("größe");
        let all = ["Café.md", "Straße/日本語.scene.hor", "Straße/é.png", "日本語.md"];
        let mut dock = AssetsDock::default();
        dock.set_files(Some(root), all.map(|name| root.join(name)).to_vec());
        assert_eq!(names(&dock), ["Straße/ 2", "Café.md", "日本語.md"]);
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
        let menu: Vec<_> = dock.kinds_menu().into_iter().map(|(name, _)| name).collect();
        assert_eq!(menu, ["All types", "Scripts", "Audio", "Files of All Folders Below"]);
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
        assert_eq!((&*dock.notes[&files[0]], &*dock.reasons[&files[0]]), ("Can't be shown", "Can't be shown: it is empty"));
        dock.say(files[0].clone(), "12 triangles");
        assert!(dock.reasons.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_lies_beside_the_picture_of_a_surface_belongs_to_it() {
        let files = ["mud_diffuse.jpg", "mud_arm.jpg", "mud_nor_gl.jpg", "knight.png", "knight_arm.png", "other/mud_arm.png"];
        let rows = rows(Some(Path::new("game")), &files.map(|file| Path::new("game").join(file)));
        let kinds: Vec<_> = rows.iter().map(|row| row.category.unwrap().title()).collect();
        assert_eq!(kinds, ["Textures", "Textures", "Textures", "Sprites", "Sprites", "Sprites"]);
    }
}
