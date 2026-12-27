//! Small pictures of sprites and prefabs for the asset grid, the scene tree, the menus and the
//! inspector. One worker thread, started on the first miss, reads the files and makes one
//! finished image each; painting then is a single image draw. A hit allocates nothing and reads
//! no disk: whether a file changed is asked of the worker too.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use glam::{Affine2, Vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Filter, Image};
use horizon_ui::Theme;

use super::document::Document;
use super::{prefab_picture, prefabs};
use crate::look::{Family, Icon, Look, card, icon, parts, space};

/// The longest side of a thumbnail in a row, a list or the gutter.
const SMALL: u32 = 64;
/// That of one on a card, which is as sharp on a display at 200 %.
pub(super) const LARGE: u32 = card::PICTURE as u32 * 2;
/// The empty rim around the drawn sprites of a prefab.
const MARGIN: u32 = 2;
/// Thumbnails kept, the least recently shown leaving first: at most 4 MiB of pixels in the small ones.
const CAPACITY: usize = 256;
/// Of these as many as may have a large one: at most 21 MiB of pixels.
const MOST_LARGE: usize = 160;
/// How long a shown thumbnail is taken as it is before its files are looked at again.
const RECHECK: Duration = Duration::from_millis(250);
const MAX_FILE: u64 = 32 * 1024 * 1024;
/// The most sprites drawn into one prefab thumbnail.
const MAX_SPRITES: usize = 32;
/// Frames a second of a card that performs under the pointer.
const PERFORM_FPS: f32 = 8.0;
/// The most frames one card acts out.
const MOST_FRAMES: usize = 32;
/// The largest file read while the pointer waits, and the most texels kept for one card.
const PERFORM_FILE: u64 = 4 * 1024 * 1024;
const PERFORM_TEXELS: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) enum Thumb {
    Loading,
    Ready(Shot),
    /// There is nothing to draw, as for a prefab without a sprite: show the type's icon.
    Icon,
    /// A file could not be read, and why.
    Missing(Arc<str>),
}

/// A thumbnail in the two sizes it is drawn in. Drawing the large one as small as a row would leave out most of its pixels.
#[derive(Clone, Debug)]
pub(crate) struct Shot {
    pub small: Image,
    /// None when the small one is all there is of it.
    large: Option<Image>,
    /// How large the file is that it was made of, for one that is an image.
    pub of: Option<[u32; 2]>,
}

impl Shot {
    pub fn new(image: Image) -> Self {
        let small = shrink(&image, SMALL);
        let is_all = small.size() == image.size();
        Self { small, large: (!is_all).then(|| shrink(&image, LARGE)), of: None }
    }

    /// The one to draw over so many pixels of the screen.
    pub fn over(&self, pixels: f32) -> &Image {
        self.large.as_ref().filter(|_| pixels > SMALL as f32).unwrap_or(&self.small)
    }
}

/// A file a thumbnail was made from, and when it was last written.
type Stamp = (PathBuf, Option<SystemTime>);

struct Job {
    path: Arc<Path>,
    root: Option<Arc<Path>>,
    /// Make it again only if one of these changed.
    check: Option<Arc<[Stamp]>>,
}

struct Done {
    path: Arc<Path>,
    /// None if nothing changed.
    built: Option<(Thumb, Arc<[Stamp]>)>,
}

struct Entry {
    key: Arc<Path>,
    thumb: Thumb,
    stamps: Arc<[Stamp]>,
    used: u64,
    checked: Instant,
    queued: bool,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Arc<Path>, Entry>,
    clock: u64,
    jobs: Option<SyncSender<Job>>,
    results: Option<Receiver<Done>>,
    worker: Option<JoinHandle<()>>,
    /// Jobs the worker has not answered.
    pending: usize,
    root: Option<Arc<Path>>,
}

impl Inner {
    fn start(&mut self) {
        if self.jobs.is_some() {
            return;
        }
        let (jobs, job_queue) = sync_channel::<Job>(CAPACITY * 2);
        let (done, results) = sync_channel::<Done>(CAPACITY * 2);
        let worker = std::thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || work(&job_queue, &done));
        if let Ok(worker) = worker {
            self.jobs = Some(jobs);
            self.results = Some(results);
            self.worker = Some(worker);
        }
    }

    fn send(&mut self, job: Job) -> bool {
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.try_send(job).is_ok());
        self.pending += usize::from(sent);
        sent
    }

    /// Lets those go that were shown least recently while there are too many large ones.
    fn drop_large(&mut self) {
        let has_large = |entry: &&Entry| matches!(&entry.thumb, Thumb::Ready(shot) if shot.large.is_some());
        let mut large: Vec<_> = self.entries.values().filter(has_large).map(|entry| (entry.used, Arc::clone(&entry.key))).collect();
        let over = large.len().saturating_sub(MOST_LARGE);
        large.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in large.into_iter().take(over) {
            self.entries.remove(&key);
        }
    }
}

#[derive(Default)]
pub(crate) struct ThumbCache {
    inner: RefCell<Inner>,
    /// Pictures that were made elsewhere.
    given: HashMap<PathBuf, Shot>,
    /// Those of them that have a large one, the oldest first.
    large: VecDeque<PathBuf>,
}

impl ThumbCache {
    /// The directory prefab and texture references start from.
    pub(crate) fn set_root(&mut self, root: Option<&Path>) {
        let inner = self.inner.get_mut();
        if inner.root.as_deref() != root {
            inner.root = root.map(Arc::from);
            inner.entries.clear();
            self.given.clear();
            self.large.clear();
        }
    }

    /// The thumbnail of the picture or prefab at `path`. Allocation-free on a hit. Queues work
    /// on a miss, and every [`RECHECK`] for a file that is still being shown.
    pub(super) fn get(&self, path: &Path) -> Thumb {
        let mut inner = self.inner.borrow_mut();
        inner.clock += 1;
        let clock = inner.clock;
        let now = Instant::now();
        let root = inner.root.clone();
        let mut check = None;
        if let Some(entry) = inner.entries.get_mut(path) {
            entry.used = clock;
            let thumb = entry.thumb.clone();
            if !entry.queued && now.duration_since(entry.checked) >= RECHECK {
                entry.queued = true;
                check = Some(Job {
                    path: Arc::clone(&entry.key),
                    root,
                    check: Some(Arc::clone(&entry.stamps)),
                });
            }
            if let Some(job) = check
                && !inner.send(job)
                && let Some(entry) = inner.entries.get_mut(path)
            {
                entry.queued = false;
            }
            return thumb;
        }
        inner.start();
        let key: Arc<Path> = Arc::from(path);
        if !inner.send(Job {
            path: Arc::clone(&key),
            root,
            check: None,
        }) {
            return Thumb::Loading;
        }
        if inner.entries.len() >= CAPACITY
            && let Some(oldest) = inner
                .entries
                .values()
                .min_by_key(|entry| entry.used)
                .map(|entry| Arc::clone(&entry.key))
        {
            inner.entries.remove(&oldest);
        }
        inner.entries.insert(
            Arc::clone(&key),
            Entry {
                key,
                thumb: Thumb::Loading,
                stamps: Arc::from([]),
                used: clock,
                checked: now,
                queued: true,
            },
        );
        Thumb::Loading
    }

    /// Takes a picture that was made elsewhere, as those of models are, which come from their cooked mesh.
    pub(super) fn give(&mut self, path: PathBuf, picture: Image) {
        self.large.retain(|other| *other != path);
        self.large.push_back(path.clone());
        self.given.insert(path, Shot::new(picture));
        // The model isn't drawn again, so its small one stays.
        if self.large.len() > MOST_LARGE
            && let Some(shot) = self.large.pop_front().and_then(|oldest| self.given.get_mut(&oldest))
        {
            shot.large = None;
        }
    }

    /// The thumbnail of a file of any kind; one with no picture to make shows its type.
    pub(crate) fn of(&self, path: &Path) -> Thumb {
        if let Some(picture) = self.given.get(path) {
            Thumb::Ready(picture.clone())
        } else if drawable(path) {
            self.get(path)
        } else {
            Thumb::Icon
        }
    }

    /// Takes the finished work. True when a shown thumbnail changed.
    pub(crate) fn poll(&self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let mut changed = false;
        while let Some(Ok(done)) = inner.results.as_ref().map(Receiver::try_recv) {
            inner.pending = inner.pending.saturating_sub(1);
            if let Some(entry) = inner.entries.get_mut(&*done.path) {
                entry.queued = false;
                entry.checked = Instant::now();
                if let Some((thumb, stamps)) = done.built {
                    entry.thumb = thumb;
                    entry.stamps = stamps;
                    changed = true;
                }
            }
        }
        if changed {
            inner.drop_large();
        }
        changed
    }

    /// Whether the worker still owes an answer, so that another frame is wanted.
    pub(crate) fn pending(&self) -> bool {
        self.inner.borrow().pending > 0
    }

    /// Makes every thumbnail again when it is next shown.
    pub(super) fn clear(&mut self) {
        self.inner.get_mut().entries.clear();
    }
}

impl Drop for ThumbCache {
    fn drop(&mut self) {
        let inner = self.inner.get_mut();
        // With both queues gone the worker's next receive or send ends it.
        inner.jobs = None;
        inner.results = None;
        if let Some(worker) = inner.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Whether `text` ends with `ending`, whatever its case.
fn ends_with(text: &str, ending: &str) -> bool {
    text.len() >= ending.len()
        && text.as_bytes()[text.len() - ending.len()..].eq_ignore_ascii_case(ending.as_bytes())
}

/// Whether a picture can be made of the file.
pub(super) fn drawable(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            [".prefab.hor", ".scene.hor", ".sheet.hor", ".png", ".jpg", ".jpeg"]
                .iter()
                .any(|ending| ends_with(name, ending))
        })
}

/// What a file is, by its ending.
#[derive(Clone, Copy, Debug)]
pub(super) struct Kind {
    pub icon: Icon,
    pub family: Family,
    /// What a card says below its name.
    pub word: &'static str,
}

/// The endings of the files of a project, the longer ones first.
const KINDS: [(&str, Icon, Family, &str); 28] = [
    ("project.hor", Icon::Gear, Family::Other, "project settings"),
    (".prefab.hor", Icon::Prefab, Family::Model, "prefab"),
    (".scene.hor", Icon::Scene, Family::Scene, "scene"),
    (".layout.hor", Icon::Layout, Family::Other, "layout"),
    (super::presets3d::ENDING, Icon::Cloud, Family::Weather, "environment"),
    (".sheet.hor", Icon::Sprite, Family::Motion, "sprite sheet"),
    (".tiles.hor", Icon::Layers, Family::Scene, "tile set"),
    (".hor", Icon::Script, Family::Script, "script"),
    (".png", Icon::Sprite, Family::Material, "sprite"),
    (".jpg", Icon::Sprite, Family::Material, "sprite"),
    (".jpeg", Icon::Sprite, Family::Material, "sprite"),
    (".ase", Icon::Sprite, Family::Material, "sprite"),
    (".aseprite", Icon::Sprite, Family::Material, "sprite"),
    (".glb", Icon::Mesh, Family::Model, "model"),
    (".gltf", Icon::Mesh, Family::Model, "model"),
    (".obj", Icon::Mesh, Family::Model, "model"),
    (".fbx", Icon::Mesh, Family::Model, "model"),
    (".ogg", Icon::Sound, Family::Sound, "sound"),
    (".wav", Icon::Sound, Family::Sound, "sound"),
    (".mp3", Icon::Sound, Family::Sound, "sound"),
    (".flac", Icon::Sound, Family::Sound, "sound"),
    (".tmx", Icon::Layers, Family::Scene, "tilemap"),
    (".tsx", Icon::Layers, Family::Scene, "tile set"),
    (".ldtk", Icon::Layers, Family::Scene, "tilemap"),
    (".ttf", Icon::File, Family::Other, "font"),
    (".otf", Icon::File, Family::Other, "font"),
    (".wgsl", Icon::Script, Family::Material, "shader"),
    (".json", Icon::File, Family::Other, "file"),
];

/// What the file is, and its name without the ending that says so.
pub(super) fn kind_of(path: &Path) -> (Kind, &str) {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let is_one = |ending: &str| if ending.starts_with('.') { ends_with(name, ending) } else { name.eq_ignore_ascii_case(ending) };
    let known = KINDS.iter().find(|(ending, ..)| is_one(ending));
    let &(ending, icon, family, word) = known.unwrap_or(&("", Icon::File, Family::Other, "file"));
    let short = &name[..name.len() - ending.len()];
    // One that is nothing but its ending keeps it.
    (Kind { icon, family, word }, if short.is_empty() { name } else { short })
}

/// How much of its square the icon of a type fills. Beside the thumbnails of other files a smaller one looks lost.
const ICON_SHARE: f32 = 0.7;
/// While a card grows into the preview of its file, the icon stops growing here.
const LARGEST_ICON: f32 = 40.0;

/// The icon of a file in its color, in proportion to `area`.
fn paint_kind(canvas: &mut Canvas, theme: &Theme, area: Rect, path: &Path, opacity: f32) {
    let (kind, _) = kind_of(path);
    let px = (area.width.min(area.height) * ICON_SHARE).round().clamp(icon::ARROW, LARGEST_ICON);
    parts::sign(canvas, area, kind.icon, px, theme.kind(kind.family).with_alpha(opacity));
}

/// A checkerboard behind pictures, so that clear and dark texels are told apart.
pub(super) fn checkerboard(canvas: &mut Canvas, theme: &Theme, area: Rect) {
    canvas.fill_rect(area, theme.sunken());
    let size = (area.width / 4.0).max(4.0);
    let ink = theme.text.with_alpha(0.07);
    canvas.clipped(area, |canvas| {
        for row in 0..(area.height / size).ceil() as u32 {
            for column in 0..(area.width / size).ceil() as u32 {
                if (row + column) % 2 == 0 {
                    let min = area.min() + Vec2::new(column as f32, row as f32) * size;
                    canvas.fill_rect(Rect::from_min_size(min, Vec2::splat(size)), ink);
                }
            }
        }
    });
}

/// Where a picture `size` large goes in `area`: centred with its aspect, by whole multiples when
/// it is enlarged so that pixel art stays even.
pub(super) fn fit(area: Rect, size: Vec2) -> Rect {
    let mut scale = (area.width / size.x.max(1.0)).min(area.height / size.y.max(1.0));
    if scale > 1.0 {
        scale = scale.floor();
    }
    let size = size * scale;
    Rect::from_min_size((area.center() - size * 0.5).round(), size)
}

/// The image of a thumbnail as large as fits into `area`.
pub(super) fn paint_shot(canvas: &mut Canvas, area: Rect, shot: &Shot, opacity: f32) {
    let image = shot.over(area.width.max(area.height) * canvas.pixel_scale());
    // What is as many pixels as the screen has isn't pixel art, and fills the area.
    let size = if image.size().max_element() > SMALL as f32 {
        image.size() * (area.width / image.size().x).min(area.height / image.size().y)
    } else {
        fit(area, image.size()).size()
    };
    canvas.image(image, Rect::from_min_size(area.center() - size * 0.5, size), Color::WHITE.with_alpha(opacity));
}

/// Draws a thumbnail into `area`, or the icon of the type of `path` while there is none.
pub(super) fn paint(canvas: &mut Canvas, theme: &Theme, area: Rect, thumb: &Thumb, path: &Path, backed: bool, opacity: f32) {
    match thumb {
        Thumb::Ready(shot) => {
            if backed {
                checkerboard(canvas, theme, area);
            }
            paint_shot(canvas, area, shot, opacity);
        }
        Thumb::Loading => paint_kind(canvas, theme, area, path, 0.4 * opacity),
        Thumb::Icon => paint_kind(canvas, theme, area, path, opacity),
        Thumb::Missing(_) => {
            paint_kind(canvas, theme, area, path, opacity);
            canvas.circle(area.max() - Vec2::splat(space::HAIR * 1.5), space::HAIR * 1.5, theme.held());
        }
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The pictures of 3D prefabs and scenes. They may wait for a model to be prepared, which must not hold up the others.
fn work_3d(jobs: &Receiver<Job>, done: &SyncSender<Done>) {
    while let Ok(job) = jobs.recv() {
        let mut files = vec![job.path.to_path_buf()];
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let root = prefabs::base_dir(job.root.as_deref(), &job.path);
            let root = root.as_deref().or(job.path.parent()).ok_or("The prefab has no directory")?;
            prefab_picture::draw(root, &job.path, &mut files)
        }));
        let thumb = match drawn {
            Ok(Ok(Some(picture))) => Thumb::Ready(Shot::new(picture)),
            Ok(Ok(None)) => Thumb::Icon,
            Ok(Err(why)) => missing(why),
            Err(_) => missing("The prefab could not be drawn"),
        };
        let stamps = files.into_iter().map(|file| (mtime(&file), file)).map(|(time, file)| (file, time)).collect();
        if done.send(Done { path: job.path, built: Some((thumb, stamps)) }).is_err() {
            break;
        }
    }
}

fn is_3d(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    let named = name.is_some_and(|name| ends_with(name, ".prefab.hor") || ends_with(name, ".scene.hor"));
    named && std::fs::read_to_string(path).is_ok_and(|text| prefab_picture::is_3d(&text))
}

fn work(jobs: &Receiver<Job>, done: &SyncSender<Done>) {
    let mut slow: Option<SyncSender<Job>> = None;
    while let Ok(job) = jobs.recv() {
        let unchanged = job
            .check
            .as_ref()
            .is_some_and(|stamps| stamps.iter().all(|(path, time)| mtime(path) == *time));
        if !unchanged && is_3d(&job.path) {
            let slow = slow.get_or_insert_with(|| {
                // There is room for every job that can be on its way, so this thread never waits for the other.
                let (send, jobs) = sync_channel(CAPACITY * 2);
                let done = done.clone();
                _ = std::thread::Builder::new().name("prefab pictures".into()).spawn(move || work_3d(&jobs, &done));
                send
            });
            if let Err(error) = slow.send(job) {
                let built = Some((missing("The prefab could not be drawn"), Arc::from([])));
                if done.send(Done { path: error.0.path, built }).is_err() {
                    break;
                }
            }
            continue;
        }
        let built = (!unchanged).then(|| {
            // A broken file must not take the worker with it.
            std::panic::catch_unwind(|| build(&job.path, job.root.as_deref()))
                .unwrap_or_else(|_| (missing("The file could not be drawn"), Arc::from([])))
        });
        if done
            .send(Done {
                path: job.path,
                built,
            })
            .is_err()
        {
            break;
        }
    }
}

fn missing(reason: impl Into<Arc<str>>) -> Thumb {
    Thumb::Missing(reason.into())
}

fn build(path: &Path, root: Option<&Path>) -> (Thumb, Arc<[Stamp]>) {
    let mut stamps = vec![(path.to_path_buf(), mtime(path))];
    if is_sheet(path)
        && let Ok(clip) = read_sheet(path)
    {
        stamps.push((clip.picture.clone(), mtime(&clip.picture)));
    }
    let prefab = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".prefab.hor"));
    let is_scene = path.file_name().and_then(|name| name.to_str()).is_some_and(|name| ends_with(name, ".scene.hor"));
    let thumb = if prefab {
        composite(path, root, &mut stamps)
    } else if is_scene {
        // A level in 2D is far too large for a card.
        Ok(Thumb::Icon)
    } else {
        load_picture(path).map(|image| {
            let of = Some([image.width(), image.height()]);
            Thumb::Ready(Shot { of, ..Shot::new(image) })
        })
    };
    (thumb.unwrap_or_else(missing), stamps.into())
}

/// Whether the file is a sprite sheet written in `.hor`.
fn is_sheet(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| ends_with(name, ".sheet.hor"))
}

/// What a picture of a sprite sheet shows: the first sprite of the first image.
struct SheetClip {
    picture: PathBuf,
    /// The size of one frame; none for a sprite that is the whole picture.
    cell: Option<Vec2>,
    /// Where each frame starts, in texels.
    frames: Vec<Vec2>,
}

/// Every `(a, b)` in `text` from its start, up to `most` of them.
fn pairs(text: &str, most: usize) -> impl Iterator<Item = Vec2> {
    text.split('(')
        .skip(1)
        .filter_map(|part| {
            let (inside, _) = part.split_once(')')?;
            let (x, y) = inside.split_once(',')?;
            Some(Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .take(most)
}

/// What follows `key:` in `text`.
fn after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.match_indices(key).find_map(|(at, _)| {
        let whole = !text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let rest = text[at + key.len()..].trim_start();
        rest.strip_prefix(':')
            .filter(|_| whole)
            .map(str::trim_start)
    })
}

fn read_sheet(path: &Path) -> Result<SheetClip, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let size = std::fs::metadata(path)
        .map_err(|error| format!("{name}: {error}"))?
        .len();
    if size > 1024 * 1024 {
        return Err(format!("{name} is larger than 1 MiB"));
    }
    let source: String = std::fs::read_to_string(path)
        .map_err(|error| format!("{name}: {error}"))?
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| [line, "\n"])
        .collect();
    let file = after(&source, "file")
        .and_then(|rest| rest.strip_prefix('"'))
        .and_then(|rest| rest.split_once('"'))
        .map(|(file, _)| file)
        .ok_or_else(|| format!("{name} names no image"))?;
    let picture = path.parent().unwrap_or(Path::new("")).join(file);
    let (image_part, sprites) = source
        .find("sprites")
        .map_or((source.as_str(), ""), |at| source.split_at(at));
    let pair = |text: &str, key: &str| after(text, key).and_then(|rest| pairs(rest, 1).next());
    let number = |text: &str, key: &str| {
        let rest = after(text, key)?;
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        rest[..end].parse::<f32>().ok()
    };
    // Only the first sprite, which ends at its closing brace.
    let sprite = sprites
        .split_once('{')
        .and_then(|(_, rest)| rest.split_once('{'))
        .and_then(|(_, rest)| rest.split_once('}'))
        .map_or("", |(body, _)| body);
    let image_cell = pair(image_part, "cell").filter(|cell| cell.cmpgt(Vec2::ZERO).all());
    let (cell, first) = match (pair(sprite, "cell"), image_cell) {
        (Some(index), Some(cell)) => (Some(cell), index * cell),
        _ => {
            let at = Vec2::new(
                number(sprite, "x").unwrap_or(0.0),
                number(sprite, "y").unwrap_or(0.0),
            );
            let size = number(sprite, "w")
                .zip(number(sprite, "h"))
                .map(|(w, h)| Vec2::new(w, h));
            (size.or(image_cell), at)
        }
    };
    let mut frames = vec![first];
    if let Some(cell) = cell {
        match after(sprite, "frames") {
            Some(list) if list.starts_with('[') => {
                let list = list.split_once(']').map_or(list, |(list, _)| list);
                frames.extend(pairs(list, MOST_FRAMES - 1));
            }
            _ => {
                let count = number(sprite, "frames").unwrap_or(1.0) as usize;
                let step = pair(sprite, "step")
                    .filter(|step| *step != Vec2::ZERO)
                    .unwrap_or(Vec2::new(cell.x, 0.0));
                frames.extend((1..count.min(MOST_FRAMES)).map(|i| first + step * i as f32));
            }
        }
    }
    Ok(SheetClip {
        picture,
        cell,
        frames,
    })
}

/// The part of a picture at `origin`, as a picture of its own.
fn crop(image: &Image, origin: Vec2, size: Vec2) -> Option<Image> {
    let (width, height) = (image.width(), image.height());
    let x = (origin.x.max(0.0) as u32).min(width);
    let y = (origin.y.max(0.0) as u32).min(height);
    let (w, h) = (
        (size.x as u32).min(width - x),
        (size.y as u32).min(height - y),
    );
    if w == 0 || h == 0 {
        return None;
    }
    let pixels = image.rgba();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let from = ((row * width + x) * 4) as usize;
        out.extend_from_slice(&pixels[from..from + (w * 4) as usize]);
    }
    Image::from_rgba(w, h, out, Filter::Nearest).ok()
}

/// The picture at `path`; of a sprite sheet, the first frame of its first sprite.
pub(super) fn load_picture(path: &Path) -> Result<Image, String> {
    if !is_sheet(path) {
        return load_file(path);
    }
    let clip = read_sheet(path)?;
    let image = load_file(&clip.picture)?;
    Ok(clip
        .cell
        .zip(clip.frames.first())
        .and_then(|(cell, origin)| crop(&image, *origin, cell))
        .unwrap_or(image))
}

/// The frames of a card that acts while the pointer is on it. It is made when the pointer
/// arrives and dropped when it leaves; painting it allocates nothing.
pub(super) struct Performer {
    pub path: PathBuf,
    /// Each frame's picture and the texels of it.
    frames: Vec<(Image, Rect)>,
    started: Instant,
}

impl Performer {
    /// None for a card with nothing to act out.
    pub fn new(path: &Path, root: Option<&Path>) -> Option<Self> {
        let frames = perform_frames(path, root)?;
        (frames.len() > 1).then(|| Self {
            path: path.to_owned(),
            frames,
            started: Instant::now(),
        })
    }

    pub fn paint(&self, canvas: &mut Canvas, area: Rect) {
        let at = (self.started.elapsed().as_secs_f32() * PERFORM_FPS) as usize % self.frames.len();
        let (image, source) = &self.frames[at];
        canvas.sprite(image, *source, fit(area, source.size()), Color::WHITE);
    }

    /// Seconds until the next frame.
    pub fn wait(&self) -> f32 {
        let at = self.started.elapsed().as_secs_f32() * PERFORM_FPS;
        (1.0 - at.fract()) / PERFORM_FPS
    }
}

fn small_file(path: &Path) -> Option<Image> {
    let size = std::fs::metadata(path).ok()?.len();
    (size <= PERFORM_FILE)
        .then(|| load_file(path).ok())
        .flatten()
}

/// The cells of a picture, row by row.
fn cells(image: Image, cell: Vec2) -> Vec<(Image, Rect)> {
    let columns = (image.width() as f32 / cell.x).floor() as usize;
    let rows = (image.height() as f32 / cell.y).floor() as usize;
    (0..columns.saturating_mul(rows).min(MOST_FRAMES))
        .map(|i| {
            let at = Vec2::new((i % columns) as f32, (i / columns) as f32) * cell;
            (image.clone(), Rect::from_min_size(at, cell))
        })
        .collect()
}

fn perform_frames(path: &Path, root: Option<&Path>) -> Option<Vec<(Image, Rect)>> {
    let name = path.file_name()?.to_str()?;
    if is_sheet(path) {
        let clip = read_sheet(path).ok()?;
        let cell = clip.cell?;
        let image = small_file(&clip.picture)?;
        return Some(
            clip.frames
                .iter()
                .map(|origin| (image.clone(), Rect::from_min_size(*origin, cell)))
                .collect(),
        );
    }
    if ends_with(name, ".prefab.hor") {
        let project = prefabs::base_dir(root, path)?;
        let doc = Document::load(path).ok()?;
        if doc.entities.is_empty() {
            return None;
        }
        let look = prefabs::look(&doc, 0, &mut |base| {
            let path = prefabs::locate(&project, base).ok()?;
            Document::load(&path).ok().map(Rc::new)
        });
        let asset = look
            .asset_path
            .filter(|asset| !asset.is_empty())
            .or_else(|| look.children.first().map(|child| child.asset.clone()))?;
        let picture = project.join(asset);
        let file = picture.file_name()?.to_str()?;
        if ends_with(file, ".prefab.hor") {
            return None;
        }
        return perform_frames(&picture, root);
    }
    numbered_siblings(path).or_else(|| {
        // A strip of square frames.
        let image = small_file(path)?;
        let (width, height) = (image.width(), image.height());
        (width >= height * 2 && width % height == 0)
            .then(|| cells(image, Vec2::splat(height as f32)))
    })
}

/// `name_0.png`, `name_1.png` and the rest, in the order of their numbers.
fn numbered_siblings(path: &Path) -> Option<Vec<(Image, Rect)>> {
    let stem = path.file_stem()?.to_str()?;
    let prefix = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if prefix.len() == stem.len() {
        return None;
    }
    let extension = path.extension()?;
    let mut numbered: Vec<(u64, PathBuf)> = std::fs::read_dir(path.parent()?)
        .ok()?
        .take(4096)
        .filter_map(|entry| {
            let other = entry.ok()?.path();
            let digits = other.file_stem()?.to_str()?.strip_prefix(prefix)?;
            let number = digits.parse().ok()?;
            (other.extension() == Some(extension)).then_some((number, other))
        })
        .collect();
    if numbered.len() < 2 {
        return None;
    }
    numbered.sort();
    let mut texels = 0;
    let mut frames = Vec::new();
    for (_, path) in numbered.into_iter().take(MOST_FRAMES) {
        let image = small_file(&path)?;
        texels += u64::from(image.width()) * u64::from(image.height());
        if texels > PERFORM_TEXELS {
            break;
        }
        let size = image.size();
        frames.push((image, Rect::from_min_size(Vec2::ZERO, size)));
    }
    Some(frames)
}

fn load_file(path: &Path) -> Result<Image, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let size = std::fs::metadata(path)
        .map_err(|error| format!("{name}: {error}"))?
        .len();
    if size > MAX_FILE {
        return Err(format!("{name} is larger than 32 MiB"));
    }
    Image::load(path, Filter::Nearest).map_err(|error| format!("{name}: {error}"))
}

/// A picture as it is if it fits, else averaged down to `side` with its aspect kept.
fn shrink(image: &Image, side: u32) -> Image {
    let (width, height) = (image.width(), image.height());
    if width <= side && height <= side {
        return image.clone();
    }
    let scale = side as f32 / width.max(height) as f32;
    let new_width = ((width as f32 * scale).round() as u32).clamp(1, side);
    let new_height = ((height as f32 * scale).round() as u32).clamp(1, side);
    let pixels = image.rgba();
    let mut out = vec![0u8; (new_width * new_height * 4) as usize];
    // The source texels of one destination texel along an axis.
    let span = |at: u32, from: u32, to: u32| {
        let first = (u64::from(at) * u64::from(from) / u64::from(to)) as u32;
        let end = (u64::from(at + 1) * u64::from(from) / u64::from(to)) as u32;
        first..end.clamp(first + 1, from)
    };
    for y in 0..new_height {
        for x in 0..new_width {
            let mut color = [0u64; 3];
            let (mut alpha, mut count) = (0u64, 0u64);
            for source_y in span(y, height, new_height) {
                for source_x in span(x, width, new_width) {
                    let at = ((source_y * width + source_x) * 4) as usize;
                    let texel = &pixels[at..at + 4];
                    // Weighted by coverage, so clear texels don't darken the edges.
                    for channel in 0..3 {
                        color[channel] += u64::from(texel[channel]) * u64::from(texel[3]);
                    }
                    alpha += u64::from(texel[3]);
                    count += 1;
                }
            }
            let at = ((y * new_width + x) * 4) as usize;
            if alpha > 0 {
                for channel in 0..3 {
                    out[at + channel] = (color[channel] / alpha) as u8;
                }
                out[at + 3] = (alpha / count.max(1)) as u8;
            }
        }
    }
    Image::from_rgba(new_width, new_height, out, Filter::Linear).unwrap_or_else(|_| image.clone())
}

struct Sprite {
    /// From the sprite's space to the prefab root's, Y up.
    world: Affine2,
    size: Option<Vec2>,
    plain_size: Vec2,
    pivot: Vec2,
    asset: String,
    tiled: bool,
    tint: Color,
    order: (i32, i32),
}

/// Draws the root and child sprites of the prefab at `path` into one picture.
fn composite(path: &Path, root: Option<&Path>, stamps: &mut Vec<Stamp>) -> Result<Thumb, String> {
    // A prefab's references start from its own project, which may be nested in the workspace.
    let project = prefabs::base_dir(root, path)
        .or_else(|| path.parent().map(Path::to_path_buf))
        .ok_or("The prefab has no directory")?;
    let root = project.as_path();
    let doc = Document::load(path)?;
    if doc.entities.is_empty() {
        return Ok(Thumb::Icon);
    }
    let project = root.join("project.hor");
    stamps.push((project.clone(), mtime(&project)));
    let layers = std::fs::read_to_string(&project)
        .map(|source| prefabs::parse_project_layers(&source))
        .unwrap_or_default();
    let rank = |layer: Option<&str>| {
        layer.map_or(0, |name| {
            layers
                .get(&name.trim().to_ascii_lowercase())
                .copied()
                .unwrap_or_else(|| prefabs::default_layer_rank(name))
        })
    };

    let mut parents: HashMap<String, Option<Rc<Document>>> = HashMap::new();
    let mut load = |base: &str| {
        parents
            .entry(base.to_owned())
            .or_insert_with(|| {
                let path = prefabs::locate(root, base).ok()?;
                stamps.push((path.clone(), mtime(&path)));
                Document::load(&path).ok().map(Rc::new)
            })
            .clone()
    };
    let root_shape = Affine2::from_mat2(doc.entities[0].transform(&doc.source).affine().matrix2);
    let mut sprites: Vec<Sprite> = Vec::new();
    for id in 0..doc.entities.len() {
        if sprites.len() >= MAX_SPRITES {
            break;
        }
        let Some(placed) = prefabs::relative(&doc, id) else {
            continue;
        };
        let mut look = prefabs::look(&doc, id, &mut load);
        let flip = Affine2::from_scale(Vec2::new(
            if look.flip_x { -1.0 } else { 1.0 },
            if look.flip_y { -1.0 } else { 1.0 },
        ));
        let world = root_shape * placed * flip;
        if let Some(asset) = look.asset_path.take().filter(|asset| !asset.is_empty()) {
            sprites.push(Sprite {
                world,
                size: look.size,
                plain_size: doc.entities[id].transform(&doc.source).size,
                pivot: look.pivot,
                asset,
                tiled: look.tiled,
                tint: look.tint,
                order: (rank(look.layer.as_deref()), look.z_order),
            });
        }
        sprites.extend(look.children.into_iter().map(|child| Sprite {
            world: world * child.world,
            size: child.size,
            plain_size: child.plain_size,
            pivot: child.pivot,
            asset: child.asset,
            tiled: child.tiled,
            tint: child.tint,
            order: (rank(child.layer.as_deref()), child.z_order),
        }));
    }
    sprites.truncate(MAX_SPRITES);
    if sprites.is_empty() {
        return Ok(Thumb::Icon);
    }
    sprites.sort_by_key(|sprite| sprite.order);

    let canon_root = root.canonicalize().map_err(|error| error.to_string())?;
    let mut pictures: HashMap<String, Result<(Image, Vec<u8>), String>> = HashMap::new();
    for sprite in &sprites {
        pictures.entry(sprite.asset.clone()).or_insert_with(|| {
            let found = prefabs::find_image(Some(&canon_root), &sprite.asset);
            // A picture that is not there yet is watched for.
            let watched = root.join(&sprite.asset);
            stamps.push((watched.clone(), mtime(&watched)));
            if found.is_none() {
                return Err(format!("There is no image '{}'", sprite.asset));
            }
            load_picture(&watched).map(|image| {
                let pixels = image.rgba();
                (image, pixels)
            })
        });
    }

    // Where each sprite's rectangle is in its own space, with Y up.
    let rect = |sprite: &Sprite, image: &Image| {
        let size = prefabs::sprite_size(
            sprite.size,
            Some(image.size()),
            sprite.plain_size,
        );
        let min = -size * sprite.pivot;
        (min, size)
    };
    let mut low = Vec2::splat(f32::INFINITY);
    let mut high = Vec2::splat(f32::NEG_INFINITY);
    let mut reason = None;
    for sprite in &sprites {
        match &pictures[&sprite.asset] {
            Ok((image, _)) => {
                let (min, size) = rect(sprite, image);
                for corner in [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE] {
                    let world = sprite.world.transform_point2(min + size * corner);
                    let screen = Vec2::new(world.x, -world.y);
                    low = low.min(screen);
                    high = high.max(screen);
                }
            }
            Err(error) => reason = Some(error.clone()),
        }
    }
    let extent = high - low;
    if !(extent.is_finite() && extent.x > 0.0 && extent.y > 0.0) {
        return match reason {
            Some(reason) => Err(reason),
            None => Ok(Thumb::Icon),
        };
    }
    let room = (LARGE - MARGIN * 2) as f32;
    let scale = (room / extent.x.max(extent.y)).min(1.0);
    let width = ((extent.x * scale).ceil() as u32).clamp(1, LARGE - MARGIN * 2) + MARGIN * 2;
    let height = ((extent.y * scale).ceil() as u32).clamp(1, LARGE - MARGIN * 2) + MARGIN * 2;
    let mut out = vec![0u8; (width * height * 4) as usize];
    for sprite in &sprites {
        let Ok((image, pixels)) = &pictures[&sprite.asset] else {
            continue;
        };
        let (min, size) = rect(sprite, image);
        // From the sprite's space to thumbnail pixels.
        let to_pixels = Affine2::from_translation(Vec2::splat(MARGIN as f32))
            * Affine2::from_scale(Vec2::splat(scale))
            * Affine2::from_translation(-low)
            * Affine2::from_scale(Vec2::new(1.0, -1.0))
            * sprite.world;
        if to_pixels.matrix2.determinant().abs() < 1e-6 {
            continue;
        }
        let from_pixels = to_pixels.inverse();
        let picture = image.size();
        let tint = [sprite.tint.r, sprite.tint.g, sprite.tint.b, sprite.tint.a];
        for y in 0..height {
            for x in 0..width {
                let local = from_pixels.transform_point2(Vec2::new(x as f32, y as f32) + 0.5);
                // Across from the left and down from the top, both 0..1 inside the sprite.
                let across = (local.x - min.x) / size.x;
                let down = (min.y + size.y - local.y) / size.y;
                if !(0.0..1.0).contains(&across) || !(0.0..1.0).contains(&down) {
                    continue;
                }
                let texel = if sprite.tiled {
                    Vec2::new(
                        (across * size.x).rem_euclid(picture.x),
                        (down * size.y).rem_euclid(picture.y),
                    )
                } else {
                    Vec2::new(across, down) * picture
                };
                let texel_x = (texel.x as u32).min(image.width() - 1);
                let texel_y = (texel.y as u32).min(image.height() - 1);
                let from = ((texel_y * image.width() + texel_x) * 4) as usize;
                let source: [f32; 4] = std::array::from_fn(|channel| {
                    f32::from(pixels[from + channel]) / 255.0 * tint[channel].clamp(0.0, 1.0)
                });
                let to = ((y * width + x) * 4) as usize;
                blend(&mut out[to..to + 4], source);
            }
        }
    }
    Image::from_rgba(width, height, out, Filter::Nearest)
        .map(|image| Thumb::Ready(Shot::new(image)))
        .map_err(|error| error.to_string())
}

/// Puts `source` over the straight-alpha texel `under`.
fn blend(under: &mut [u8], source: [f32; 4]) {
    let alpha = source[3];
    if alpha <= 0.0 {
        return;
    }
    let beneath = f32::from(under[3]) / 255.0 * (1.0 - alpha);
    let total = alpha + beneath;
    for channel in 0..3 {
        let value = (source[channel] * alpha + f32::from(under[channel]) / 255.0 * beneath) / total;
        under[channel] = (value * 255.0).round() as u8;
    }
    under[3] = (total * 255.0).round() as u8;
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |mut crc, &byte| {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1)));
            }
            crc
        })
    }

    /// An RGBA PNG with one stored deflate block.
    pub(in crate::engine) fn png(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
        let mut raw = Vec::new();
        for row in pixels.chunks(width as usize) {
            raw.push(0);
            raw.extend(row.iter().flatten());
        }
        let adler = raw.iter().fold((1u32, 0u32), |(a, b), &byte| {
            let a = (a + u32::from(byte)) % 65521;
            (a, (b + a) % 65521)
        });
        let length = raw.len() as u16;
        let mut data = vec![0x78, 0x01, 0x01];
        data.extend(length.to_le_bytes());
        data.extend((!length).to_le_bytes());
        data.extend(&raw);
        data.extend(((adler.1 << 16) | adler.0).to_be_bytes());
        let mut header = Vec::new();
        header.extend(width.to_be_bytes());
        header.extend(height.to_be_bytes());
        header.extend([8, 6, 0, 0, 0]);
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, body) in [(b"IHDR", header), (b"IDAT", data), (b"IEND", Vec::new())] {
            file.extend((body.len() as u32).to_be_bytes());
            let mut chunk = kind.to_vec();
            chunk.extend(body);
            file.extend(&chunk);
            file.extend(crc(&chunk).to_be_bytes());
        }
        file
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hex-thumbs-{}-{name}", std::process::id()));
            std::fs::create_dir_all(path.join("prefabs")).unwrap();
            Self(path)
        }
        fn write(&self, file: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(file);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait(cache: &ThumbCache, path: &Path) -> Thumb {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            cache.poll();
            let thumb = cache.get(path);
            if !matches!(thumb, Thumb::Loading) || Instant::now() > end {
                return thumb;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ready(thumb: Thumb) -> Image {
        match thumb {
            Thumb::Ready(shot) => shot.small,
            other => panic!("not drawn: {other:?}"),
        }
    }

    fn texel(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * image.width() + x) * 4) as usize;
        image.rgba()[at..at + 4].try_into().unwrap()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    #[test]
    fn a_dotted_parent_supplies_the_texture_and_a_flipped_tinted_child_is_drawn() {
        let folder = Folder::new("composite");
        folder.write("block.png", &png(2, 1, &[RED, WHITE]));
        folder.write(
            "prefabs/block.prefab.hor",
            b"prefab 2d\nentity Block {\n  Sprite2D sprite { asset: \"block.png\" },\n}\n",
        );
        let path = folder.write(
            "prefabs/both.prefab.hor",
            b"prefab 2d\nentity Both : \"prefabs.block\" {\n  entity child {\n    position: (2, 0),\n    Sprite2D sprite { asset: \"block.png\", tint: 0x00FF00, flip_x: true },\n  },\n}\n",
        );
        let mut cache = ThumbCache::default();
        cache.set_root(Some(&folder.0));
        let image = ready(wait(&cache, &path));
        // Two 2x1 sprites side by side, with a 2 px rim.
        assert_eq!((image.width(), image.height()), (8, 5));
        assert_eq!(texel(&image, 2, 2), RED);
        assert_eq!(texel(&image, 3, 2), WHITE);
        // The child is mirrored, so its white comes first, and tinted green.
        assert_eq!(texel(&image, 4, 2), [0, 255, 0, 255]);
        assert_eq!(texel(&image, 5, 2), [0, 0, 0, 255]);
        assert_eq!(texel(&image, 0, 0)[3], 0);
    }

    #[test]
    fn a_changed_texture_refreshes_the_prefab() {
        let folder = Folder::new("refresh");
        let picture = folder.write("dot.png", &png(1, 1, &[RED]));
        let path = folder.write(
            "prefabs/dot.prefab.hor",
            b"prefab 2d\nentity Dot {\n  Sprite2D sprite { asset: \"dot.png\" },\n}\n",
        );
        let mut cache = ThumbCache::default();
        cache.set_root(Some(&folder.0));
        assert_eq!(texel(&ready(wait(&cache, &path)), 2, 2), RED);
        let before = mtime(&picture);
        let end = Instant::now() + Duration::from_secs(10);
        while mtime(&picture) == before && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(&picture, png(1, 1, &[WHITE])).unwrap();
        }
        while texel(&ready(wait(&cache, &path)), 2, 2) != WHITE {
            assert!(Instant::now() < end, "the thumbnail stayed stale");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The icon stands where the thumbnails of the other cards stand and is about as large as they are, on large cards and in the list.
    #[test]
    fn the_icon_of_a_type_fills_most_of_its_square() {
        for side in [40.0, 20.0] {
            let area = Rect::new(10.0, 30.0, side, side);
            for name in ["step.wav", "Coin.hor", "hud.layout.hor", "storm.environment.hor"] {
                let mut canvas = Canvas::new();
                paint(&mut canvas, &Theme::default(), area, &Thumb::Icon, Path::new(name), true, 1.0);
                let ink = canvas.quad_geometry().map(|(_, quad)| quad).reduce(|all, quad| all.union(quad)).expect("an icon");
                let share = ink.width.max(ink.height) / side;
                assert!((0.55..0.85).contains(&share), "{name} fills {share} of {side}");
                let off = (ink.center() - area.center()).abs().max_element() / side;
                assert!(off < 0.08, "{name} is {off} of its square beside the middle");
            }
        }
    }

    #[test]
    fn a_large_picture_is_averaged_down_and_a_broken_one_is_missing() {
        let folder = Folder::new("shrink");
        let large = folder.write("large.png", &png(128, 64, &vec![RED; 128 * 64]));
        let broken = folder.write("broken.png", b"not a picture");
        let cache = ThumbCache::default();
        let Thumb::Ready(shot) = wait(&cache, &large) else { panic!("not drawn") };
        assert_eq!(shot.of, Some([128, 64]));
        // The large one is the file as it is, which is smaller than a card may be.
        assert_eq!((shot.over(40.0).width(), shot.over(150.0).width()), (64, 128));
        let image = shot.small;
        assert_eq!((image.width(), image.height()), (64, 32));
        assert_eq!(texel(&image, 10, 10), RED);
        assert!(matches!(wait(&cache, &broken), Thumb::Missing(_)));
    }

    #[test]
    fn too_many_large_thumbnails_let_the_least_recently_shown_go() {
        let folder = Folder::new("large");
        let large = Shot::new(Image::from_rgba(200, 100, RED.repeat(200 * 100), Filter::Linear).unwrap());
        assert_eq!((large.over(150.0).width(), large.over(40.0).width()), (LARGE, SMALL));
        let mut cache = ThumbCache::default();
        let paths: Vec<PathBuf> = (0..=MOST_LARGE).map(|i| folder.0.join(format!("{i}.png"))).collect();
        for path in &paths {
            cache.get(path);
        }
        let inner = cache.inner.get_mut();
        for entry in inner.entries.values_mut() {
            entry.thumb = Thumb::Ready(large.clone());
        }
        inner.drop_large();
        assert_eq!(inner.entries.len(), MOST_LARGE);
        assert!(!inner.entries.contains_key(paths[0].as_path()));

        // A model isn't drawn a second time, so one of those keeps what is needed in a list.
        let image = Image::from_rgba(200, 200, RED.repeat(200 * 200), Filter::Linear).unwrap();
        for path in &paths {
            cache.give(path.with_extension("glb"), image.clone());
        }
        let width = |at: usize| match cache.of(&paths[at].with_extension("glb")) {
            Thumb::Ready(shot) => shot.over(150.0).width(),
            other => panic!("{other:?}"),
        };
        assert_eq!((width(0), width(1), width(MOST_LARGE)), (SMALL, LARGE, LARGE));
    }

    #[test]
    fn a_file_is_named_without_the_ending_that_says_what_it_is() {
        for (file, name, word) in [
            ("scenes/Fall.scene.hor", "Fall", "scene"),
            ("Gate.hor", "Gate", "script"),
            ("scripts/new_project.hor", "new_project", "script"),
            ("cold_morning.environment.hor", "cold_morning", "environment"),
            ("maps/Moss.PNG", "Moss", "sprite"),
            ("project.hor", "project.hor", "project settings"),
            ("LICENSE", "LICENSE", "file"),
        ] {
            let (kind, short) = kind_of(Path::new(file));
            assert_eq!((short, kind.word), (name, word), "{file}");
        }
    }

    #[test]
    fn the_257th_thumbnail_removes_the_least_recently_shown() {
        let folder = Folder::new("capacity");
        let cache = ThumbCache::default();
        let paths: Vec<PathBuf> = (0..=CAPACITY)
            .map(|i| folder.0.join(format!("{i}.png")))
            .collect();
        for path in &paths[..CAPACITY] {
            cache.get(path);
        }
        cache.get(&paths[0]);
        cache.get(&paths[CAPACITY]);
        let inner = cache.inner.borrow();
        assert_eq!(inner.entries.len(), CAPACITY);
        assert!(inner.entries.contains_key(paths[0].as_path()));
        assert!(!inner.entries.contains_key(paths[1].as_path()));
    }
}
