use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_ui::Paint;
use horizon_ui::lists::middle_cut;

use self::clip_files::{ClipFiles, Clips};
use super::anim_editor::AnimEditor;
use super::listing::{Stamp, stamp};
use super::runtime::WorkerTaskSpan;
use super::thumbs::{self, Performer, Thumb, ThumbCache};
use super::{Hint, Hit, Region, label, pill};
use crate::words::counted;

mod clip_files;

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
        (Self::All, "All"),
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

    fn label(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(item, _)| *item == self)
            .map_or("Asset", |(_, name)| *name)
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
    name: Rc<str>,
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
    let mut rows: Vec<Row> = files
        .iter()
        .map(|path| {
            let relative = root
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            Row {
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                lower: relative.to_ascii_lowercase(),
                relative: relative.into(),
                category: category(path),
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

/// The columns of the asset list in a body `width` wide, the pitch of its rows and the height of
/// a card. Scrolling and painting both ask here.
fn cells(list: bool, width: f32) -> (usize, f32, f32) {
    if list {
        (1, 28.0, 26.0)
    } else {
        ((width / 189.0).floor().max(1.0) as usize, 60.0, 56.0)
    }
}

/// What of a text there is room for on a card. Its beginning and its ending stay, since the ending says what a file is. The
/// tooltip of the card has all of it.
fn on_card<'a>(font: &Font, text: &'a str, room: f32) -> Cow<'a, str> {
    middle_cut(font, text, 13.0, room.max(0.0))
}

/// The files the category and the search leave, and what they were picked for.
struct Shown {
    category: Category,
    search: String,
    cards: Rc<[Card]>,
}

/// A file that is on show.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Card {
    file: usize,
    /// Whether it is one of the textures below a model that was unfolded.
    is_below: bool,
}

#[derive(Default)]
pub(super) struct AssetsDock {
    pub tab: Tab,
    pub category: Category,
    pub search: String,
    pub list: bool,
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
    /// The models whose cards were on show without a picture.
    pub bare: RefCell<Vec<PathBuf>>,
    /// How far the list of markers can be scrolled.
    pub over: Cell<f32>,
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
        self.files = files;
        self.clips.look(&self.files);
        self.sort_clips();
    }

    /// What the category and the search leave. A texture map stays folded into its sprite unless the search names the map
    /// and not the sprite, and a texture below its model in the same way, except where only textures are on show.
    fn shown(&self) -> Rc<[Card]> {
        let mut shown = self.shown.borrow_mut();
        if let Some(shown) = shown.as_ref()
            && shown.category == self.category
            && shown.search == self.search
        {
            return Rc::clone(&shown.cards);
        }
        let needle = self.search.to_ascii_lowercase().replace('\\', "/");
        let is_found = |row: &Row| row.lower.contains(&needle);
        let folded: HashSet<usize> = match self.category {
            Category::Textures => HashSet::new(),
            _ => self.rows.iter().filter(|row| is_found(row)).flat_map(|row| row.textures.iter().copied()).collect(),
        };
        let mut cards = Vec::new();
        for (file, row) in self.rows.iter().enumerate() {
            let is_shown = (self.category == Category::All || row.category == Some(self.category))
                && is_found(row)
                && row.base.is_none_or(|base| !is_found(&self.rows[base]))
                && !folded.contains(&file);
            if !is_shown {
                continue;
            }
            cards.push(Card { file, is_below: false });
            if self.unfolded.contains(&self.files[file]) {
                cards.extend(row.textures.iter().map(|&file| Card { file, is_below: true }));
            }
        }
        let cards: Rc<[Card]> = cards.into();
        *shown = Some(Shown {
            category: self.category,
            search: self.search.clone(),
            cards: Rc::clone(&cards),
        });
        cards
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
        Rect::new(
            bounds.x,
            bounds.y + 35.0,
            bounds.width,
            (bounds.height - 35.0).max(0.0),
        )
    }

    pub fn max_scroll(&self, bounds: Rect) -> f32 {
        match self.tab {
            Tab::Markers => self.over.get(),
            Tab::Assets => {
                let count = self.shown().len();
                let (columns, pitch, _) = cells(self.list, bounds.width - 16.0);
                (count.div_ceil(columns) as f32 * pitch - (bounds.height - 69.0).max(0.0)).max(0.0)
            }
            Tab::Console => {
                let count = self
                    .console
                    .iter()
                    .filter(|line| self.severity.is_none_or(|s| s == line.severity))
                    .count();
                (count as f32 * 22.0 - (bounds.height - 64.0).max(0.0)).max(0.0)
            }
            Tab::Profiler => {
                let worker_lanes = self
                    .worker_count
                    .max(
                        self.worker_tasks
                            .iter()
                            .map(|task| task.worker + 1)
                            .max()
                            .unwrap_or(0),
                    )
                    .max(2);
                let content_h = 68.0 + worker_lanes as f32 * 22.0;
                (content_h - (bounds.height - 46.0).max(0.0)).max(0.0)
            }
            _ => 0.0,
        }
    }

    pub fn paint(
        &self,
        ctx: &mut Paint<'_>,
        bounds: Rect,
        thumbs: &ThumbCache,
        frame_ms: f32,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        let offset = self.offset.min(self.max_scroll(bounds));
        ctx.canvas.fill_rect(bounds, t.surface);
        let mut x = bounds.x + 8.0;
        for (tab, title) in [
            (Tab::Assets, "Assets"),
            (Tab::Markers, "Markers"),
            (Tab::Animation, "Sprite & Anim"),
            (Tab::Console, "Console"),
            (Tab::Profiler, "Profiler"),
        ] {
            let width = ctx.font.measure(title, 13.0).x + 22.0;
            let rect = Rect::new(x, bounds.y + 3.0, width, 25.0);
            pill(ctx, rect, title, self.tab == tab);
            hits.push(Region::new(rect, Hit::DockTab(tab), title));
            x += width + 3.0;
        }
        let mut body = Rect::new(
            bounds.x + 8.0,
            bounds.y + 35.0,
            bounds.width - 16.0,
            (bounds.height - 41.0).max(0.0),
        );
        match self.tab {
            Tab::Markers => {}
            Tab::Assets => {
                let mut x = body.x;
                for (category, title) in Category::ALL {
                    let width = ctx.font.measure(title, 13.0).x + 14.0;
                    let rect = Rect::new(x, body.y, width, 23.0);
                    pill(ctx, rect, title, self.category == category);
                    hits.push(Region::new(rect, Hit::AssetCategory(category), title));
                    x += width + 3.0;
                }
                let search = Rect::new(x + 6.0, body.y, (body.right() - x - 77.0).max(0.0), 23.0);
                if search.width >= 60.0 {
                    ctx.canvas.rounded_rect(search, 4.0, t.sunken());
                    ctx.canvas.clipped(search, |canvas| {
                        label(
                            canvas,
                            ctx.font,
                            if self.search.is_empty() {
                                "Search assets"
                            } else {
                                &self.search
                            },
                            search.x + 7.0,
                            search.y + 3.0,
                            t.readable_muted(),
                        )
                    });
                    hits.push(Region::new(
                        search,
                        Hit::AssetSearch,
                        "Search workspace assets",
                    ));
                }
                let toggle = Rect::new(body.right() - 63.0, body.y, 63.0, 23.0);
                pill(ctx, toggle, if self.list { "List" } else { "Grid" }, false);
                hits.push(Region::new(toggle, Hit::AssetList, "Toggle grid or list"));
                body.y += 28.0;
                body.height = (body.height - 28.0).max(0.0);
                let shown = self.shown();
                let (columns, pitch, height) = cells(self.list, body.width);
                let width = body.width / columns as f32;
                let mut again = false;
                ctx.canvas.clipped(body, |canvas| {
                    let first = (offset / pitch) as usize * columns;
                    for (n, &Card { file: index, is_below }) in shown.iter().enumerate().skip(first) {
                        let mut card = Rect::new(
                            body.x + (n % columns) as f32 * width,
                            body.y + (n / columns) as f32 * pitch - offset,
                            width - 5.0,
                            height,
                        );
                        if card.y > body.bottom() {
                            break;
                        }
                        if is_below && self.list {
                            (card.x, card.width) = (card.x + 20.0, (card.width - 20.0).max(0.0));
                        }
                        let Some(visible) = card.intersection(body) else {
                            continue;
                        };
                        let row = &self.rows[index];
                        let path = &self.files[index];
                        canvas.rounded_rect(
                            card,
                            6.0,
                            if self.selected == Some(index) {
                                t.accent.with_alpha(if t.is_dark() { 0.22 } else { 0.15 })
                            } else if is_below {
                                t.sunken()
                            } else {
                                t.raised()
                            },
                        );
                        if self.selected == Some(index) {
                            canvas.stroke_rect(card, 6.0, 1.0, t.accent.with_alpha(0.45));
                        }
                        let picture = if self.list {
                            Rect::new(card.x + 4.0, card.y + 3.0, 20.0, 20.0)
                        } else {
                            Rect::new(card.x + 8.0, card.y + 8.0, 40.0, 40.0)
                        };
                        let thumb = thumbs.of(path);
                        if matches!(thumb, Thumb::Icon) && row.category == Some(Category::Models) {
                            let mut bare = self.bare.borrow_mut();
                            // One of animations has no picture, and would be prepared for nothing.
                            if self.clips.is_looking() {
                                again = true;
                            } else if !bare.contains(path) {
                                bare.push(path.clone());
                                again = true;
                            }
                        }
                        match self
                            .performer
                            .as_ref()
                            .filter(|acting| acting.path == *path)
                        {
                            Some(acting) => acting.paint(canvas, t, picture),
                            None if row.category == Some(Category::Animations) => {
                                thumbs::type_symbol(canvas, ctx.font, picture, "play-circle", "\u{25b6}", t.readable_muted());
                            }
                            None => thumbs::paint(
                                canvas, t, ctx.font, picture, &thumb, path, !self.list, 1.0,
                            ),
                        }
                        let mut chip = None;
                        canvas.clipped(card, |canvas| {
                            let mut right = card.right() - 6.0;
                            let end = right;
                            if !row.textures.is_empty() && self.category != Category::Textures {
                                let count = row.textures.len().to_string();
                                let wide = ctx.font.measure(&count, 11.0).x + 42.0;
                                right -= wide;
                                let area = Rect::new(right, card.bottom() - 21.0, wide, 18.0);
                                canvas.rounded_rect(area, 3.0, t.sunken());
                                let is_open = self.unfolded.contains(path);
                                let (arrow, plain) = if is_open { ("chevron-down", "⌄") } else { ("chevron-right", "›") };
                                let ink = t.readable_muted();
                                let sign = Rect::new(area.x + 2.0, area.y, 18.0, 18.0);
                                thumbs::type_symbol(canvas, ctx.font, sign, "file-media", "", ink);
                                let down = (area.height - ctx.font.line_height(11.0)) * 0.5;
                                canvas.text(ctx.font, &count, glam::Vec2::new(area.x + 21.0, area.y + down), 11.0, ink);
                                let sign = Rect::new(area.right() - 19.0, area.y, 18.0, 18.0);
                                thumbs::type_symbol(canvas, ctx.font, sign, arrow, plain, ink);
                                right -= 3.0;
                                chip = area.intersection(body).map(|area| (area, is_open));
                            }
                            for (bit, (_, badge)) in MAP_ENDINGS.iter().enumerate().rev() {
                                if row.maps & (1 << bit) == 0 {
                                    continue;
                                }
                                let wide = ctx.font.measure(badge, 10.0).x + 8.0;
                                right -= wide;
                                let chip = Rect::new(right, card.bottom() - 18.0, wide, 14.0);
                                canvas.rounded_rect(chip, 3.0, t.sunken());
                                canvas.text(
                                    ctx.font,
                                    badge,
                                    glam::Vec2::new(chip.x + 4.0, chip.y + 1.0),
                                    10.0,
                                    t.readable_muted(),
                                );
                                right -= 3.0;
                            }
                            let x = picture.right() + 8.0;
                            let mut write = |text: &str, down: f32, until: f32, ink| {
                                let text = on_card(ctx.font, text, until - x);
                                label(canvas, ctx.font, &text, x, card.y + down, ink);
                            };
                            if self.list {
                                write(&row.relative, 5.0, right, t.text);
                            } else {
                                write(&row.name, 10.0, end, t.text);
                                let clips = self.clips.of(path).map(Clips::says);
                                let below: &str = match (&clips, self.notes.get(path)) {
                                    (Some(clips), _) => clips,
                                    (None, Some(note)) => note,
                                    (None, None) => row.category.map_or("Asset", Category::label),
                                };
                                write(below, 31.0, right, t.readable_muted());
                            }
                        });
                        let hint: Hint = match thumb {
                            Thumb::Missing(reason) => reason.into(),
                            _ => Rc::clone(self.reasons.get(path).unwrap_or(&row.relative)).into(),
                        };
                        hits.push(Region::new(visible, Hit::Asset(index), hint));
                        if let Some((area, is_open)) = chip {
                            let textures = counted(row.textures.len(), "texture");
                            let does = if is_open { "Hide" } else { "Show" };
                            hits.push(Region::new(area, Hit::AssetFold(index), format!("{does} {textures} of this model")));
                        }
                    }
                });
                if again {
                    ctx.redraw_after(0.05);
                }
                // Frames are asked for only while a card acts.
                if let Some(acting) = &self.performer {
                    ctx.redraw_after(acting.wait());
                }
            }
            Tab::Console => {
                let mut x = body.x;
                for (value, name) in [
                    (None, "All"),
                    (Some(Severity::Info), "Info"),
                    (Some(Severity::Warn), "Warn"),
                    (Some(Severity::Error), "Error"),
                ] {
                    let rect = Rect::new(x, body.y - 3.0, 57.0, 23.0);
                    pill(ctx, rect, name, self.severity == value);
                    hits.push(Region::new(rect, Hit::Severity(value), name));
                    x += 60.0;
                }
                body.y += 23.0;
                body.height = (body.height - 23.0).max(0.0);
                let rows: Vec<_> = self
                    .console
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| self.severity.is_none_or(|s| l.severity == s))
                    .collect();
                let origin = body.y - (rows.len() as f32 * 22.0 - body.height).max(0.0) + offset;
                ctx.canvas.clipped(body, |canvas| {
                    for (n, (index, line)) in rows.into_iter().enumerate() {
                        let row = Rect::new(body.x, origin + n as f32 * 22.0, body.width, 22.0);
                        let Some(visible) = row.intersection(body) else {
                            continue;
                        };
                        label(
                            canvas,
                            ctx.font,
                            &line.text,
                            row.x + 4.0,
                            row.y + 3.0,
                            match line.severity {
                                Severity::Info => t.text,
                                Severity::Warn => t.warning(),
                                Severity::Error => t.danger,
                            },
                        );
                        if location(&line.text).is_some() {
                            hits.push(Region::new(
                                visible,
                                Hit::ConsoleLocation(index),
                                "Open source location",
                            ));
                        }
                    }
                });
            }
            Tab::Animation => {
                let selected = self
                    .selected
                    .and_then(|i| self.files.get(i))
                    .filter(|path| Category::path(path) == Some(Category::Sprites));
                self.anim.paint(
                    ctx,
                    body,
                    selected.map(PathBuf::as_path),
                    hits,
                );
            }
            Tab::Profiler => {
                let lane_x = body.x + 148.0;
                let lane_w = (body.width - 154.0).max(0.0);
                let scale_ms = 25.0_f32;
                let worker_lanes = self
                    .worker_count
                    .max(
                        self.worker_tasks
                            .iter()
                            .map(|task| task.worker + 1)
                            .max()
                            .unwrap_or(0),
                    )
                    .max(2);
                let info = t.info();
                ctx.canvas.clipped(body, |canvas| {
                    let y0 = body.y - offset;
                    let (title, frame_ms) = self.metrics.as_ref().map_or_else(
                        || ("Editor frame", frame_ms),
                        |m| ("Runtime frame", m.frame_time_ms as f32),
                    );
                    let readout = format!("{title} {frame_ms:.1} ms");
                    label(canvas, ctx.font, &readout, body.x + 5.0, y0, t.text);
                    // The bar starts past the readout, so that neither cuts the other.
                    let from = lane_x.max(body.x + ctx.font.measure(&readout, 13.0).x + 16.0);
                    let bar = Rect::new(
                        from,
                        y0 + 3.0,
                        (lane_x + lane_w - from).max(0.0) * (frame_ms / scale_ms).clamp(0.0, 1.0),
                        12.0,
                    );
                    canvas.rounded_rect(bar, 3.0, t.accent);

                    // Frame budget vertical guides (120 fps = 8.33 ms, 60 fps = 16.67 ms).
                    for (time, ink) in [(8.33, t.success), (16.67, t.warning())] {
                        let x = lane_x + lane_w * (time / scale_ms);
                        canvas.line(
                            glam::Vec2::new(x, body.y),
                            glam::Vec2::new(x, body.bottom()),
                            1.0,
                            ink.with_alpha(0.65),
                        );
                    }

                    // Primary Simulation lane.
                    let sim_y = y0 + 22.0;
                    let sim_track = Rect::new(lane_x, sim_y, lane_w, 18.0);
                    canvas.rounded_rect(sim_track, 3.0, t.sunken());
                    label(canvas, ctx.font, "Simulation", body.x + 5.0, sim_y + 1.0, t.text);
                    if let Some(cpu_ms) = self.metrics.as_ref().and_then(|m| m.cpu_frame_ms) {
                        canvas.rounded_rect(
                            Rect::new(
                                lane_x,
                                sim_y + 2.0,
                                lane_w * (cpu_ms as f32 / scale_ms).clamp(0.0, 1.0),
                                14.0,
                            ),
                            3.0,
                            t.accent.with_alpha(0.28),
                        );
                        label(
                            canvas,
                            ctx.font,
                            &format!("Input · FixedTick · Physics2D · HIDL ({cpu_ms:.2} ms)"),
                            lane_x + 6.0,
                            sim_y + 1.0,
                            t.text,
                        );
                    } else {
                        label(
                            canvas,
                            ctx.font,
                            "Input · FixedTick · Physics2D · HIDL Scripts",
                            lane_x + 6.0,
                            sim_y + 1.0,
                            t.readable_muted(),
                        );
                    }

                    // Primary Render lane.
                    let ren_y = sim_y + 22.0;
                    let ren_track = Rect::new(lane_x, ren_y, lane_w, 18.0);
                    canvas.rounded_rect(ren_track, 3.0, t.sunken());
                    label(canvas, ctx.font, "Render", body.x + 5.0, ren_y + 1.0, t.text);
                    if let Some(metrics) = &self.metrics {
                        let mut gpu_cursor = lane_x;
                        if let Some(passes) = metrics.gpu_passes.as_ref().and_then(|v| v.as_array())
                            && !passes.is_empty()
                        {
                            for pass in passes.iter().take(6) {
                                let name = pass["name"].as_str().unwrap_or("GPU pass");
                                let ms = pass["ms"]
                                    .as_f64()
                                    .or_else(|| pass["durationMs"].as_f64())
                                    .unwrap_or(0.0);
                                let pw = (lane_w * (ms as f32 / scale_ms)).max(24.0);
                                let max_w = (lane_x + lane_w - gpu_cursor).max(0.0);
                                if max_w <= 2.0 {
                                    break;
                                }
                                let pw = pw.min(max_w);
                                let pass_rect = Rect::new(gpu_cursor, ren_y + 2.0, pw, 14.0);
                                canvas.rounded_rect(
                                    pass_rect,
                                    3.0,
                                    t.accent.with_alpha(if t.is_dark() { 0.22 } else { 0.15 }),
                                );
                                canvas.stroke_rect(pass_rect, 3.0, 1.0, t.accent.with_alpha(0.45));
                                canvas.clipped(pass_rect, |c| {
                                    label(
                                        c,
                                        ctx.font,
                                        &format!("{name} · {ms:.1} ms"),
                                        pass_rect.x + 4.0,
                                        ren_y + 1.0,
                                        t.text,
                                    );
                                });
                                gpu_cursor += pw + 2.0;
                            }
                        } else if let Some(gpu_ms) = metrics.gpu_frame_ms {
                            canvas.rounded_rect(
                                Rect::new(
                                    lane_x,
                                    ren_y + 2.0,
                                    lane_w * (gpu_ms as f32 / scale_ms).clamp(0.0, 1.0),
                                    14.0,
                                ),
                                3.0,
                                t.accent.with_alpha(0.22),
                            );
                            label(
                                canvas,
                                ctx.font,
                                &format!("RenderExtract · GPU Pass2D ({gpu_ms:.2} ms)"),
                                lane_x + 6.0,
                                ren_y + 1.0,
                                t.text,
                            );
                        }
                    } else {
                        label(
                            canvas,
                            ctx.font,
                            "RenderExtract · GPU Pass2D (no runtime samples)",
                            lane_x + 6.0,
                            ren_y + 1.0,
                            t.readable_muted(),
                        );
                    }

                    // Worker Pool Lanes (Worker 1 .. Worker N) below Simulation and Render.
                    let worker_top = ren_y + 24.0;
                    let sim_anchor_y = sim_track.bottom();
                    for w in 0..worker_lanes {
                        let wy = worker_top + w as f32 * 22.0;
                        let track = Rect::new(lane_x, wy, lane_w, 18.0);
                        canvas.rounded_rect(track, 3.0, t.sunken());
                        label(
                            canvas,
                            ctx.font,
                            &format!("Worker {}", w + 1),
                            body.x + 5.0,
                            wy + 1.0,
                            info,
                        );
                        let has_task = self.worker_tasks.iter().any(|task| task.worker == w);
                        if !has_task && w == 0 && self.worker_tasks.is_empty() {
                            label(
                                canvas,
                                ctx.font,
                                "Idle — awaiting thread func / par map",
                                lane_x + 6.0,
                                wy + 1.0,
                                t.readable_muted(),
                            );
                        }
                    }

                    // Render off-thread task spans & spawn -> await dependency connectors.
                    for task in &self.worker_tasks {
                        if task.worker >= worker_lanes {
                            continue;
                        }
                        let wy = worker_top + task.worker as f32 * 22.0;
                        let sx = lane_x + lane_w * (task.start_ms / scale_ms).clamp(0.0, 1.0);
                        let max_w = (lane_x + lane_w - sx).max(0.0);
                        if max_w < 2.0 {
                            continue;
                        }
                        let sw = (lane_w * (task.duration_ms / scale_ms))
                            .max(28.0)
                            .min(max_w);
                        let span_rect = Rect::new(sx, wy + 2.0, sw, 14.0);
                        let mid_y = span_rect.center().y;

                        // Spawn connector: Simulation tick -> task start.
                        let spawn_x =
                            lane_x + lane_w * (task.spawn_ms / scale_ms).clamp(0.0, 1.0);
                        let wire = info.with_alpha(0.55);
                        canvas.line(
                            glam::Vec2::new(spawn_x, sim_anchor_y),
                            glam::Vec2::new(spawn_x, mid_y),
                            1.0,
                            wire,
                        );
                        canvas.line(
                            glam::Vec2::new(spawn_x, mid_y),
                            glam::Vec2::new(span_rect.x, mid_y),
                            1.0,
                            wire,
                        );
                        canvas.circle(glam::Vec2::new(spawn_x, sim_anchor_y), 2.2, info);

                        // Await connector: task end -> Simulation tick boundary.
                        let await_x =
                            lane_x + lane_w * (task.await_ms / scale_ms).clamp(0.0, 1.0);
                        canvas.line(
                            glam::Vec2::new(span_rect.right(), mid_y),
                            glam::Vec2::new(await_x, mid_y),
                            1.0,
                            wire,
                        );
                        canvas.line(
                            glam::Vec2::new(await_x, mid_y),
                            glam::Vec2::new(await_x, sim_anchor_y),
                            1.0,
                            wire,
                        );
                        // Small upward arrowhead at await arrival on the Simulation lane.
                        canvas.line(
                            glam::Vec2::new(await_x - 3.0, sim_anchor_y + 4.0),
                            glam::Vec2::new(await_x, sim_anchor_y),
                            1.0,
                            info,
                        );
                        canvas.line(
                            glam::Vec2::new(await_x + 3.0, sim_anchor_y + 4.0),
                            glam::Vec2::new(await_x, sim_anchor_y),
                            1.0,
                            info,
                        );

                        // Task span pill in cool theme-derived cyan/teal (theme.info()).
                        canvas.rounded_rect(span_rect, 3.0, info.with_alpha(0.24));
                        canvas.stroke_rect(span_rect, 3.0, 1.0, info.with_alpha(0.65));
                        let text = format!("{} · {:.1} ms", task.name, task.duration_ms);
                        canvas.clipped(span_rect, |c| {
                            label(c, ctx.font, &text, span_rect.x + 5.0, wy + 1.0, t.text);
                        });
                        if let Some(visible) = span_rect.intersection(body) {
                            hits.push(Region::new(
                                visible,
                                Hit::ProfilerHint,
                                format!(
                                    "Task #{} · {}\nSpawn tick {} -> Await tick {}\nDuration: {:.2} ms (Worker {})",
                                    task.id,
                                    task.name,
                                    task.spawn_tick,
                                    task.await_tick,
                                    task.duration_ms,
                                    task.worker + 1
                                ),
                            ));
                        }
                    }
                });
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

    #[test]
    fn a_long_name_keeps_its_ending_and_stays_on_the_card() {
        let font = Font::default();
        let wide = |text: &str| font.measure(text, 13.0).x;
        let (long, room) = ("misty_hollow.environment.hor", 122.0);
        assert!(wide(long) > room);
        let shown = on_card(&font, long, room);
        assert!(wide(&shown) <= room && shown.starts_with("misty") && shown.ends_with(".hor"), "{shown}");
        assert_eq!(on_card(&font, "yard.scene.hor", room), "yard.scene.hor");
        assert!(wide(&on_card(&font, long, -4.0)) < 20.0);
    }

    #[test]
    fn pictures_of_models_are_textures() {
        let files = [
            "cat.png", "cat_n.png", "hall.glb", "models/chair.glb", "models/maps/Seat.png",
            "sprites/tree.png", "surfaces/Wood_BaseColor.png", "textures/moss.jpg",
        ];
        let kinds: Vec<_> = rows(Some(Path::new("game")), &files.map(|file| Path::new("game").join(file)))
            .into_iter()
            .map(|row| row.category.unwrap().label())
            .collect();
        // A model beside the project file doesn't turn every sprite of the game into a texture.
        let expected =
            ["Sprites", "Sprites", "Models", "Models", "Textures", "Sprites", "Textures", "Textures"];
        assert_eq!(kinds, expected);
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
            dock.rows.iter().map(|row| row.category.unwrap().label()).collect::<Vec<_>>()
        };
        assert_eq!(read(&mut dock), ["Models", "Models", "Animations"]);
        assert_eq!(dock.clips.of(&files[2]).map(Clips::says).as_deref(), Some("Animation, 3.3 s"));
        dock.category = Category::Animations;
        let shown = |dock: &AssetsDock| dock.shown().iter().map(|card| card.file).collect::<Vec<_>>();
        assert_eq!(shown(&dock), [2]);
        dock.category = Category::Models;
        assert_eq!(shown(&dock), [0, 1]);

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
        let kinds: Vec<_> = rows.iter().map(|row| row.category.unwrap().label()).collect();
        assert_eq!(kinds, ["Textures", "Textures", "Textures", "Sprites", "Sprites", "Sprites"]);
    }
}
