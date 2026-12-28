use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use glam::{Affine2, Vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Draw2D, Font, Image};
use horizon_input::{Scroll, ScrollUnit};
use horizon_ui::draw_list::{PaintContext, RetainedPaint, Revision};
use horizon_ui::{Paint, Theme};

use super::document::{Document, Entity, Parts, field_value, vector};
use super::gizmos::{self, Tool};
use super::nothing::Nothing;
use super::prefabs::{self, Collider, Light, Look, find_image};
use super::thumbs;
use super::trails::{ARC, KEYFRAME, Trails};
use super::{Region, Unread, label};

/// The most pictures kept, the least recently drawn leaving first.
const MAX_IMAGES: usize = 160;
/// The closest a prefab is first shown.
const PREFAB_ZOOM: f32 = 8.0;
/// The most memory for a scene that stands still, drawn once and shown from there. Six thousand sprites take about 2 MB.
const KEPT: usize = 32 << 20;
/// How far the picture of particles and the mark of an entity without one go out from its middle.
const SPREAD: f32 = 40.0;
/// How far the sun of a scene goes out from its middle, in pixels.
const SUN: f32 = 48.0;
/// The height the tool and view buttons take at the top of the viewport.
const CHIPS: f32 = 64.0;

/// How long what the disk said about prefabs, layers and pictures is taken as it was.
const RECHECK: Duration = Duration::from_millis(250);

/// What a `base` of an entity stands for.
struct CachedPrefab {
    path: Option<PathBuf>,
    mtime: Option<SystemTime>,
    doc: Option<Rc<Document>>,
}

struct CachedLayers {
    mtime: Option<SystemTime>,
    order: HashMap<String, i32>,
}

/// An entity with everything the paint asks about it.
struct SceneEntity {
    look: Look,
    /// The size of its transform, for one with neither a size nor a picture.
    plain_size: Vec2,
    /// How many of the child sprites of its prefab are drawn behind it.
    behind: usize,
    visible: bool,
    rank: i32,
    local: Affine2,
    world: Affine2,
}

/// One sprite of the picture that follows a dragged asset.
struct GhostSprite {
    image: Image,
    tiled: bool,
    /// Where it is drawn, Y down, in the space `place` leads out of.
    rect: Rect,
    place: Affine2,
    tint: Color,
}

/// What an asset would look like once dropped, made when its drag begins.
pub(super) struct Ghost {
    sprites: Vec<GhostSprite>,
}

/// What is drawn over the scene that is not in the document.
#[derive(Default)]
pub(super) struct Overlay<'a> {
    /// The local transforms the running game has given entities of the document.
    pub live: Option<&'a HashMap<usize, Affine2>>,
    /// A dragged asset, at its place in the world.
    pub drag: Option<(&'a Ghost, Vec2)>,
    /// The paths of the followed entity.
    pub trails: Option<&'a Trails>,
    /// The entity whose sprite stands along the paths.
    pub followed: Option<usize>,
    /// Where the movement numbers would send the followed entity, and where they would have
    /// when the drag of one began.
    pub arc: Option<&'a [Vec2; ARC]>,
    pub arc_before: Option<&'a [Vec2; ARC]>,
}

/// The entities of a document as they are drawn. It is kept until the text of the document, a
/// prefab it uses or the layers of the project change.
struct ResolvedScene {
    revision: u64,
    root: Option<PathBuf>,
    entities: Vec<SceneEntity>,
    /// The visible entities from the back to the front.
    order: Vec<usize>,
}

/// From where the scene is looked at.
#[derive(Clone, Copy)]
struct Sight {
    area: Rect,
    pan: Vec2,
    zoom: f32,
}

/// The entities that are marked as chosen.
struct Chosen<'a> {
    first: Option<usize>,
    also: &'a [usize],
}

/// The bounds of a rectangle after a matrix turned it.
fn bounds_after(matrix: Affine2, rect: Rect) -> Rect {
    let corners = [rect.min(), Vec2::new(rect.right(), rect.y), rect.max(), Vec2::new(rect.x, rect.bottom())];
    let corners = corners.map(|corner| matrix.transform_point2(corner));
    let (low, high) = corners.into_iter().fold((corners[0], corners[0]), |(low, high), at| (low.min(at), high.max(at)));
    Rect::from_corners(low, high)
}

/// Repeats a picture at its own size over `area` from the top left, as the engine draws a tiled
/// sprite. One with too many repeats is stretched, there as here.
fn tile(canvas: &mut impl Draw2D, image: &Image, area: Rect, tint: Color) {
    let size = image.size();
    let count = (area.size() / size - 1e-3).ceil();
    if !(count.x >= 1.0 && count.y >= 1.0 && count.x * count.y <= 16384.0) {
        canvas.image(image, area, tint);
        return;
    }
    for y in 0..count.y as u32 {
        for x in 0..count.x as u32 {
            let min = area.min() + Vec2::new(x as f32, y as f32) * size;
            let part = size.min(area.max() - min);
            let source = Rect::from_min_size(Vec2::ZERO, part);
            canvas.sprite(image, source, Rect::from_min_size(min, part), tint);
        }
    }
}

pub(super) struct Viewport {
    pub pan: Vec2,
    pub zoom: f32,
    pub zoom_goal: f32,
    pub zoom_at: Vec2,
    pub grid: bool,
    pub colliders: bool,
    pub hitboxes: bool,
    pub cameras: bool,
    pub gizmos: bool,
    /// Whether a running game shows what its scripts draw with `debug`.
    pub drawings: bool,
    pub snap: Option<f32>,
    pub guides: [Option<f32>; 2],
    pub tool: Tool,
    /// The pictures by path, each with when it was last drawn.
    images: RefCell<HashMap<PathBuf, (u64, Option<Image>)>>,
    image_clock: Cell<u64>,
    /// Where the file of a picture is, by its name in the scene; none if there is no such file.
    image_paths: RefCell<HashMap<String, Option<PathBuf>>>,
    prefabs: RefCell<HashMap<String, CachedPrefab>>,
    layers: RefCell<Option<(PathBuf, CachedLayers)>>,
    scene: RefCell<Option<Rc<ResolvedScene>>>,
    /// The root the kept answers of the disk are for.
    cached_root: RefCell<Option<PathBuf>>,
    checked: Cell<Option<Instant>>,
    /// Whether something was painted from answers that were not checked again.
    unchecked: Cell<bool>,
    last_root: RefCell<Option<PathBuf>>,
    framed_doc: RefCell<Option<PathBuf>>,
    pending_frame: RefCell<Option<(Vec2, f32)>>,
    /// The world transforms of the entities as last posed, kept to not allocate for them.
    worlds: RefCell<Vec<Affine2>>,
    /// The entities as they were drawn last, for as long as nothing about them changes.
    kept: RefCell<RetainedPaint>,
    /// What they were drawn from, to see whether they stand still.
    drawn_from: Cell<u64>,
    /// Another number whenever a file of the scene became another one.
    files: Cell<u64>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
            zoom_goal: 1.0,
            zoom_at: Vec2::ZERO,
            grid: true,
            colliders: false,
            hitboxes: false,
            cameras: true,
            gizmos: true,
            drawings: true,
            snap: Some(1.0),
            guides: [None, None],
            tool: Tool::Move,
            images: RefCell::new(HashMap::new()),
            image_clock: Cell::new(0),
            image_paths: RefCell::new(HashMap::new()),
            prefabs: RefCell::new(HashMap::new()),
            layers: RefCell::new(None),
            scene: RefCell::new(None),
            cached_root: RefCell::new(None),
            checked: Cell::new(None),
            unchecked: Cell::new(false),
            last_root: RefCell::new(None),
            framed_doc: RefCell::new(None),
            pending_frame: RefCell::new(None),
            worlds: RefCell::new(Vec::new()),
            kept: RefCell::new(RetainedPaint::with_limit(KEPT)),
            drawn_from: Cell::new(0),
            files: Cell::new(0),
        }
    }
}

/// Converts a local Y-up rectangle (`y = bottom..top`) into a right-side-up local Y-down screen
/// rectangle (`y = -top..-bottom`) so PNG textures render upright under a Y-up world coordinate system.
fn y_up_to_screen_rect(rect: Rect) -> Rect {
    Rect::from_min_size(Vec2::new(rect.x, -rect.bottom()), rect.size())
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

impl Viewport {
    pub fn reset_assets(&mut self) {
        self.files.set(self.files.get() + 1);
        self.images.get_mut().clear();
        self.image_paths.get_mut().clear();
        self.prefabs.get_mut().clear();
        *self.layers.get_mut() = None;
        *self.scene.get_mut() = None;
        self.checked.set(None);
        *self.last_root.get_mut() = None;
        *self.framed_doc.get_mut() = None;
        *self.pending_frame.get_mut() = None;
    }

    #[inline]
    fn y_up_scale(zoom: f32) -> Vec2 {
        Vec2::new(zoom, -zoom)
    }

    #[inline]
    fn to_screen_with(area: Rect, world: Vec2, pan: Vec2, zoom: f32) -> Vec2 {
        area.center() + pan + world * Self::y_up_scale(zoom)
    }

    pub fn to_screen(&self, area: Rect, world: Vec2) -> Vec2 {
        Self::to_screen_with(area, world, self.pan, self.zoom)
    }

    pub fn to_world(&self, area: Rect, screen: Vec2) -> Vec2 {
        (screen - area.center() - self.pan) / Self::y_up_scale(self.zoom)
    }

    pub fn tick(&mut self, area: Rect, dt: f32) -> bool {
        let mut applied_pending = false;
        // The last paint may have been from before a change on disk.
        if self.unchecked.get()
            && self
                .checked
                .get()
                .is_none_or(|checked| checked.elapsed() >= RECHECK)
        {
            applied_pending = self.recheck();
        }
        if let Some((pan, zoom)) = self.pending_frame.get_mut().take() {
            self.pan = pan;
            self.zoom = zoom;
            self.zoom_goal = zoom;
            applied_pending = true;
        }
        if self.zoom == self.zoom_goal {
            return applied_pending;
        }
        let anchor = self.to_world(area, self.zoom_at);
        self.zoom += (self.zoom_goal - self.zoom) * (1.0 - (-22.0 * dt.max(0.0)).exp());
        if (self.zoom_goal - self.zoom).abs() < 0.001 {
            self.zoom = self.zoom_goal;
        }
        self.pan = self.zoom_at - area.center() - anchor * Self::y_up_scale(self.zoom);
        true
    }

    pub fn zoom_by(&mut self, point: Vec2, notches: f32) {
        self.zoom_at = point;
        self.zoom_goal = (self.zoom_goal * 1.14_f32.powf(notches)).clamp(0.1, 16.0);
    }

    /// Two fingers pull the scene apart by a share of its size, at once and about the point between them.
    pub fn pinch(&mut self, area: Rect, point: Vec2, amount: f32) {
        let anchor = self.to_world(area, point);
        self.zoom = (self.zoom * amount.exp()).clamp(0.1, 16.0);
        self.zoom_goal = self.zoom;
        self.pan = point - area.center() - anchor * Self::y_up_scale(self.zoom);
    }

    /// What a wheel or two fingers do over the scene. A wheel, which counts in lines, zooms, and so do the fingers
    /// with the key for it held. The fingers alone, which count in pixels, move the scene along with them.
    pub fn scroll(&mut self, area: Rect, point: Vec2, scroll: &Scroll, zooms: bool) {
        let pixels = scroll.pixels(area.size());
        match scroll.unit {
            ScrollUnit::Lines => self.zoom_by(point, scroll.delta.y),
            // The fingers are up, and the zoom is where they left it.
            _ if zooms && scroll.glides() => {}
            _ if zooms => self.zoom_by(point, pixels.y / (super::scene_tree::ROW * 3.0)),
            _ => {
                // A zoom that still glides would pull the scene back to where it began.
                self.zoom_goal = self.zoom;
                self.pan += pixels;
            }
        }
    }

    /// Looks at the disk again on the next paint.
    pub fn assets_changed(&self) {
        self.checked.set(None);
    }

    /// Makes the kept answers of the disk those for `root`, and not older than [`RECHECK`].
    fn refresh(&self, root: Option<&Path>) {
        if self.cached_root.borrow().as_deref() != root {
            *self.cached_root.borrow_mut() = root.map(Path::to_path_buf);
            self.image_paths.borrow_mut().clear();
            self.prefabs.borrow_mut().clear();
            *self.layers.borrow_mut() = None;
            *self.scene.borrow_mut() = None;
            self.checked.set(Some(Instant::now()));
            self.unchecked.set(false);
            self.files.set(self.files.get() + 1);
        } else if self
            .checked
            .get()
            .is_none_or(|checked| checked.elapsed() >= RECHECK)
        {
            self.recheck();
        } else {
            self.unchecked.set(true);
        }
    }

    /// Drops the answers of the disk that are no longer right. Whether there were any.
    fn recheck(&self) -> bool {
        self.checked.set(Some(Instant::now()));
        self.unchecked.set(false);
        let root = self.cached_root.borrow();
        let root = root.as_deref();
        let mut paths = self.image_paths.borrow_mut();
        let known = paths.len();
        if known > 0 {
            let canonical = root.and_then(|root| root.canonicalize().ok());
            paths.retain(|file, path| find_image(canonical.as_deref(), file) == *path);
        }
        let mut changed = paths.len() != known;
        let mut prefabs = self.prefabs.borrow_mut();
        let known = prefabs.len();
        prefabs.retain(|base, prefab| {
            let path = root.and_then(|root| prefabs::locate(root, base).ok());
            path == prefab.path && path.as_deref().and_then(file_mtime) == prefab.mtime
        });
        let mut layers = self.layers.borrow_mut();
        let stale = layers
            .as_ref()
            .is_some_and(|(project, cached)| file_mtime(project) != cached.mtime);
        if stale {
            *layers = None;
        }
        // The others may have taken over where the changed one puts something.
        let is_changed = prefabs.len() != known;
        if is_changed {
            prefabs.clear();
            Parts::forget_known();
        }
        if stale || is_changed {
            *self.scene.borrow_mut() = None;
            changed = true;
        }
        if changed {
            self.files.set(self.files.get() + 1);
        }
        changed
    }

    fn load_prefab(&self, root: Option<&Path>, base: &str) -> Option<Rc<Document>> {
        if let Some(entry) = self.prefabs.borrow().get(base) {
            return entry.doc.clone();
        }
        let path = prefabs::locate(root?, base).ok();
        let mtime = path.as_deref().and_then(file_mtime);
        let doc = path
            .as_ref()
            .and_then(|path| {
                let text = std::fs::read_to_string(path).ok()?;
                Document::parse(path.clone(), text).ok()
            })
            .map(Rc::new);
        let mut cache = self.prefabs.borrow_mut();
        if cache.len() > 128 {
            cache.clear();
        }
        cache.insert(
            base.to_owned(),
            CachedPrefab {
                path,
                mtime,
                doc: doc.clone(),
            },
        );
        doc
    }

    fn layer_rank(&self, root: Option<&Path>, layer: Option<&str>) -> i32 {
        let Some(name) = layer else {
            return 0;
        };
        let key = name.trim().to_ascii_lowercase();
        if let Some(root) = root {
            let mut layers = self.layers.borrow_mut();
            let (_, cached) = layers.get_or_insert_with(|| {
                let project = root.join("project.hor");
                let mtime = file_mtime(&project);
                let order = std::fs::read_to_string(&project)
                    .map(|src| prefabs::parse_project_layers(&src))
                    .unwrap_or_default();
                (project, CachedLayers { mtime, order })
            });
            if let Some(&rank) = cached.order.get(&key) {
                return rank;
            }
        }
        prefabs::default_layer_rank(&key)
    }

    /// The entities of `doc` as they are drawn, worked out again only if something changed.
    fn scene(&self, doc: &Document, root: Option<&Path>) -> Rc<ResolvedScene> {
        self.refresh(root);
        if let Some(scene) = self.scene.borrow().as_ref()
            && scene.revision == doc.revision()
            && scene.root.as_deref() == root
        {
            return Rc::clone(scene);
        }
        let mut entities: Vec<SceneEntity> = Vec::with_capacity(doc.entities.len());
        for (id, node) in doc.entities.iter().enumerate() {
            let mut look = prefabs::look(doc, id, &mut |base| self.load_prefab(root, base));
            let transform = node.transform(&doc.source);
            // A parent comes before its children in the document.
            let parent = node.parent.map(|parent| &entities[parent]);
            let rank = self.layer_rank(root, look.layer.as_deref());
            // The child sprites of a prefab, back to front by the layers of this project.
            look.children.sort_by_cached_key(|child| {
                (self.layer_rank(root, child.layer.as_deref()), child.z_order)
            });
            let behind = look.children.partition_point(|child| {
                (self.layer_rank(root, child.layer.as_deref()), child.z_order)
                    < (rank, look.z_order)
            });
            let entity = SceneEntity {
                behind,
                plain_size: transform.size,
                visible: node.visible(&doc.source) && parent.is_none_or(|parent| parent.visible),
                rank,
                local: transform.affine(),
                world: parent.map_or(transform.affine(), |parent| {
                    parent.world * transform.affine()
                }),
                look,
            };
            entities.push(entity);
        }
        let mut order: Vec<usize> = (0..entities.len())
            .filter(|&id| entities[id].visible)
            .collect();
        order.sort_unstable_by_key(|&id| (entities[id].rank, entities[id].look.z_order, id));
        let scene = Rc::new(ResolvedScene {
            revision: doc.revision(),
            root: root.map(Path::to_path_buf),
            entities,
            order,
        });
        *self.scene.borrow_mut() = Some(Rc::clone(&scene));
        scene
    }

    fn local_rect(&self, entity: &SceneEntity) -> Rect {
        let resolved = &entity.look;
        let natural = resolved
            .asset_path
            .as_deref()
            .and_then(|path| self.image(path))
            .map(|img| img.size());
        let size = prefabs::sprite_size(resolved.size, natural, entity.plain_size);
        Rect::from_min_size(-size * resolved.pivot, size)
    }

    /// How large an entity is that has no size of its own: as its picture, which the file doesn't say.
    pub fn plain_size(&self, doc: &Document, id: usize) -> Option<Vec2> {
        if doc.is_3d() || super::document::field_value(&doc.entities.get(id)?.fields, &doc.source, &["size"]).is_some() {
            return None;
        }
        let root = self.last_root.borrow().clone();
        Some(self.local_rect(self.scene(doc, root.as_deref()).entities.get(id)?).size())
    }

    /// The bounds on the screen of `local`, a rectangle in the space `world` leads out of.
    fn screen_bounds(area: Rect, local: Rect, world: Affine2, pan: Vec2, zoom: f32) -> Rect {
        [
            local.min(),
            Vec2::new(local.right(), local.y),
            local.max(),
            Vec2::new(local.x, local.bottom()),
        ]
        .into_iter()
        .map(|p| Self::to_screen_with(area, world.transform_point2(p), pan, zoom))
        .fold(None, |bounds: Option<(Vec2, Vec2)>, p| {
            Some(bounds.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
        })
        .map_or(Rect::ZERO, |(lo, hi)| Rect::from_corners(lo, hi))
    }

    pub fn screen_rect(&self, area: Rect, doc: &Document, id: usize) -> Rect {
        let root = self.last_root.borrow().clone();
        let scene = self.scene(doc, root.as_deref());
        let entity = &scene.entities[id];
        let local = self.local_rect(entity);
        // Where the last paint or pick had it, which is the running game's place during Play.
        let world = self
            .worlds
            .borrow()
            .get(id)
            .copied()
            .unwrap_or(entity.world);
        Self::screen_bounds(area, local, world, self.pan, self.zoom)
    }

    pub fn pick(&self, area: Rect, doc: &Document, point: Vec2) -> Option<usize> {
        self.pick_live(area, doc, point, None)
    }

    /// Picks among the entities where the running game has them.
    pub fn pick_live(
        &self,
        area: Rect,
        doc: &Document,
        point: Vec2,
        live: Option<&HashMap<usize, Affine2>>,
    ) -> Option<usize> {
        let point = self.to_world(area, point);
        let root = self.last_root.borrow().clone();
        let scene = self.scene(doc, root.as_deref());
        self.pose(&scene, doc, live);
        let worlds = self.worlds.borrow();
        scene.order.iter().rev().copied().find(|&id| {
            let entity = &scene.entities[id];
            let world = worlds[id];
            !doc.entities[id].locked(&doc.source)
                && world.matrix2.determinant().abs() > 0.00001
                && self
                    .local_rect(entity)
                    .contains(world.inverse().transform_point2(point))
        })
    }

    /// What lies in a frame on the screen, however little of it. What is locked or covers the whole frame, as a
    /// background does, isn't meant by it.
    pub fn within(&self, area: Rect, doc: &Document, frame: Rect) -> Vec<usize> {
        let meant = |id: &usize| {
            let node = &doc.entities[*id];
            let rect = self.screen_rect(area, doc, *id);
            let covers = rect.contains(frame.min()) && rect.contains(frame.max());
            node.visible(&doc.source) && !node.locked(&doc.source) && rect.intersects(frame) && !covers
        };
        (0..doc.entities.len()).filter(meant).collect()
    }

    /// Works out where every entity is, taking the place the game gives over the document's.
    fn pose(&self, scene: &ResolvedScene, doc: &Document, live: Option<&HashMap<usize, Affine2>>) {
        let mut worlds = self.worlds.borrow_mut();
        worlds.clear();
        for (id, entity) in scene.entities.iter().enumerate() {
            let world = match live {
                None => entity.world,
                Some(live) => {
                    let local = live.get(&id).copied().unwrap_or(entity.local);
                    // A parent comes before its children in the document.
                    doc.entities[id]
                        .parent
                        .and_then(|parent| worlds.get(parent))
                        .map_or(local, |parent| *parent * local)
                }
            };
            worlds.push(world);
        }
    }

    /// `world` on the grid that entities snap to.
    pub fn snapped(&self, world: Vec2) -> Vec2 {
        self.snap
            .map_or(world, |step| (world / step).round() * step)
    }

    /// The picture of the asset at `path` as a drop into the project at `root` would place it.
    pub fn ghost(&self, root: &Path, path: &Path) -> Option<Ghost> {
        self.refresh(Some(root));
        let relative = path
            .strip_prefix(root)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        let mirror = Affine2::from_scale(Vec2::new(1.0, -1.0));
        let mut sprites = Vec::new();
        if relative.ends_with(".prefab.hor") {
            let source = format!(
                "scene 2d\nentity Ghost: {} {{}}\n",
                super::document::quoted(&relative)
            );
            let doc = Document::parse(root.join("ghost.scene.hor"), source).ok()?;
            let look = prefabs::look(&doc, 0, &mut |base| self.load_prefab(Some(root), base));
            let flip = Affine2::from_scale(Vec2::new(
                if look.flip_x { -1.0 } else { 1.0 },
                if look.flip_y { -1.0 } else { 1.0 },
            ));
            if let Some(asset) = look.asset_path.as_deref()
                && let Some(image) = self.image(asset)
            {
                let size = prefabs::sprite_size(
                    look.size,
                    Some(image.size()),
                    Vec2::splat(40.0),
                );
                sprites.push(GhostSprite {
                    image,
                    tiled: look.tiled,
                    rect: y_up_to_screen_rect(Rect::from_min_size(-size * look.pivot, size)),
                    place: mirror * flip * mirror,
                    tint: look.tint,
                });
            }
            for child in look.children.iter().take(64) {
                let Some(image) = self.image(&child.asset) else {
                    continue;
                };
                let size = prefabs::sprite_size(
                    child.size,
                    Some(image.size()),
                    child.plain_size,
                );
                sprites.push(GhostSprite {
                    image,
                    tiled: child.tiled,
                    rect: y_up_to_screen_rect(Rect::from_min_size(-size * child.pivot, size)),
                    place: mirror * flip * child.world * mirror,
                    tint: child.tint,
                });
            }
        } else if let Some(image) = self.image(&relative) {
            let size = image.size();
            sprites.push(GhostSprite {
                image,
                tiled: false,
                rect: Rect::from_min_size(-size * 0.5, size),
                place: Affine2::IDENTITY,
                tint: Color::WHITE,
            });
        }
        (!sprites.is_empty()).then_some(Ghost { sprites })
    }

    fn paint_ghost(&self, canvas: &mut Canvas, ghost: &Ghost, at: Vec2, zoom: f32) {
        let out = Affine2::from_translation(at) * Affine2::from_scale(Vec2::splat(zoom));
        for sprite in &ghost.sprites {
            canvas.transformed(out * sprite.place, |canvas| {
                let tint = sprite.tint.with_alpha(sprite.tint.a * 0.55);
                if sprite.tiled {
                    tile(canvas, &sprite.image, sprite.rect, tint);
                } else {
                    canvas.image(&sprite.image, sprite.rect, tint);
                }
            });
        }
    }

    fn compute_scene_frame(&self, area: Rect, doc: &Document, root: Option<&Path>) -> (Vec2, f32) {
        let scene = self.scene(doc, root);
        if let Some((cam_id, cam_node)) = doc.entities.iter().enumerate().find(|(id, node)| {
            scene.entities[*id].visible && node.components.iter().any(|c| c.kind.contains("Camera"))
        }) {
            let center = scene.entities[cam_id].world.translation;
            let size = Self::field(cam_node, doc, &["viewport"])
                .and_then(vector)
                .unwrap_or(Vec2::new(1280.0, 720.0))
                .abs()
                .max(Vec2::ONE);
            let zoom = ((area.width - 48.0).max(64.0) / size.x)
                .min((area.height - 48.0).max(64.0) / size.y)
                .clamp(0.1, 16.0);
            return (-center * Self::y_up_scale(zoom), zoom);
        }
        let mut bounds: Option<(Vec2, Vec2)> = None;
        for entity in scene.entities.iter().filter(|entity| entity.visible) {
            let local = self.local_rect(entity);
            let world = entity.world;
            for p in [
                local.min(),
                Vec2::new(local.right(), local.y),
                local.max(),
                Vec2::new(local.x, local.bottom()),
            ] {
                let wp = world.transform_point2(p);
                bounds = Some(bounds.map_or((wp, wp), |(lo, hi)| (lo.min(wp), hi.max(wp))));
            }
        }
        let Some((lo, hi)) = bounds else {
            return (Vec2::ZERO, 1.0);
        };
        let extent = (hi - lo).max(Vec2::ONE);
        let center = (lo + hi) * 0.5;
        let (top, most) = if doc.format.prefab() {
            (CHIPS.min(area.height * 0.4), PREFAB_ZOOM)
        } else {
            (0.0, 16.0)
        };
        let zoom = ((area.width - 64.0).max(64.0) / extent.x)
            .min((area.height - top - 64.0).max(64.0) / extent.y)
            .clamp(0.1, most);
        (
            -center * Self::y_up_scale(zoom) + Vec2::new(0.0, top * 0.5),
            zoom,
        )
    }

    pub fn frame(&mut self, area: Rect, doc: &Document, selected: Option<usize>) {
        let Some(id) = selected else {
            let root = self.last_root.borrow().clone();
            let (pan, zoom) = self.compute_scene_frame(area, doc, root.as_deref());
            self.pan = pan;
            self.zoom = zoom;
            self.zoom_goal = zoom;
            *self.pending_frame.get_mut() = None;
            return;
        };
        let extents = self.screen_rect(area, doc, id);
        if extents.is_empty() {
            self.reset(area);
            return;
        }
        let center = self.to_world(area, extents.center());
        let scale =
            (area.width / (extents.width + 64.0)).min(area.height / (extents.height + 64.0));
        self.zoom = (self.zoom * scale).clamp(0.1, 16.0);
        self.zoom_goal = self.zoom;
        self.pan = -center * Self::y_up_scale(self.zoom);
        *self.pending_frame.get_mut() = None;
    }

    pub fn reset(&mut self, area: Rect) {
        self.zoom_at = area.center();
        self.zoom_goal = 1.0;
        self.pan = Vec2::ZERO;
    }

    pub fn adjusted(
        &mut self,
        doc: &Document,
        selected: usize,
        along: &[usize],
        mut world: Vec2,
        invert: bool,
        zoom: f32,
    ) -> Vec2 {
        self.guides = [None, None];
        let step = if invert {
            self.snap.is_none().then_some(1.0)
        } else {
            self.snap
        };
        if let Some(step) = step {
            world = (world / step).round() * step;
            let parent = doc.entities[selected].parent;
            let raw = world;
            let mut distances = [6.0 / zoom; 2];
            for (id, node) in doc.entities.iter().enumerate() {
                if id == selected || along.contains(&id) || node.parent != parent || !node.visible(&doc.source) {
                    continue;
                }
                let other = doc.world(id).translation;
                let half = node.transform(&doc.source).size * 0.5;
                for axis in 0..2 {
                    for target in [
                        other[axis],
                        other[axis] - half[axis],
                        other[axis] + half[axis],
                    ] {
                        let distance = (target - raw[axis]).abs();
                        if distance < distances[axis] {
                            world[axis] = target;
                            distances[axis] = distance;
                            self.guides[axis] = Some(target);
                        }
                    }
                }
            }
        }
        world
    }

    /// The picture `file` of the project the last [`Self::refresh`] was for.
    fn image(&self, file: &str) -> Option<Image> {
        let known = self.image_paths.borrow().get(file).cloned();
        let path = known.unwrap_or_else(|| {
            let root = self.cached_root.borrow();
            let root = root.as_ref().and_then(|root| root.canonicalize().ok());
            let path = find_image(root.as_deref(), file);
            self.image_paths
                .borrow_mut()
                .insert(file.to_owned(), path.clone());
            path
        })?;
        let clock = self.image_clock.get() + 1;
        self.image_clock.set(clock);
        let mut cache = self.images.borrow_mut();
        if let Some((used, image)) = cache.get_mut(&path) {
            *used = clock;
            return image.clone();
        }
        if cache.len() >= MAX_IMAGES
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(path, _)| path.clone())
        {
            cache.remove(&oldest);
        }
        let image = thumbs::load_picture(&path).ok();
        cache.insert(path, (clock, image.clone()));
        image
    }

    /// The picture of a child sprite, its matrix in its instance's space, and its rectangle in that.
    fn child_place(&self, child: &prefabs::Child) -> Option<(Image, Affine2, Rect)> {
        let image = self.image(&child.asset)?;
        let size = prefabs::sprite_size(child.size, Some(image.size()), child.plain_size);
        let rect = y_up_to_screen_rect(Rect::from_min_size(-size * child.pivot, size));
        // The child's place is Y up; mirroring both sides of it gives the Y down one.
        let mirror = Affine2::from_scale(Vec2::new(1.0, -1.0));
        Some((image, mirror * child.world * mirror, rect))
    }

    /// All that an entity shows, in its own space with Y down. `own` is the rectangle of its picture.
    fn reach(&self, look: &Look, own: Rect) -> Rect {
        let mut all = own;
        for child in &look.children {
            if let Some((_, place, rect)) = self.child_place(child) {
                all = all.union(bounds_after(place, rect));
            }
        }
        if self.cameras && look.has_camera {
            all = all.union(Rect::from_min_size(-look.camera_size * 0.5, look.camera_size));
        }
        for collider in look.colliders.iter().filter(|_| self.colliders || self.hitboxes) {
            all = all.union(collider_place(collider, own));
        }
        // The mark of one that shows nothing stands at its place, which may be beside what was said of its size.
        all.union(Rect::from_center_size(Vec2::ZERO, Vec2::splat(SPREAD * 2.0)))
    }

    /// Draws a child sprite of a prefab inside its instance's space, which has Y down.
    fn paint_child(&self, canvas: &mut impl Draw2D, child: &prefabs::Child) {
        let Some((image, place, rect)) = self.child_place(child) else {
            return;
        };
        canvas.transformed(place, |canvas| {
            if child.tiled {
                tile(canvas, &image, rect, child.tint);
            } else {
                canvas.image(&image, rect, child.tint);
            }
        });
    }

    /// The entities from the back to the front. While nothing about them changes they are drawn once and shown from there, so
    /// that the pointer can go over a large scene without all of it being drawn anew.
    fn paint_scene(
        &self,
        ctx: &mut Paint<'_>,
        doc: &Document,
        scene: &ResolvedScene,
        sight: Sight,
        chosen: &Chosen<'_>,
        live: Option<&HashMap<usize, Affine2>>,
    ) {
        let Sight { area, pan, zoom } = sight;
        let (font, theme) = (ctx.font, ctx.theme);
        let shown = [self.gizmos, self.cameras, self.colliders, self.hitboxes];
        let from = [pan.x, pan.y, zoom].map(f32::to_bits);
        let revision = Revision::new().with(&(scene.revision, self.files.get(), from, shown, chosen.first, chosen.also));
        let context = PaintContext::new(area, ctx.scale).font(font).theme(theme).pinned();
        // What moves is another scene in each frame, and keeping it would only cost more.
        if live.is_some() || self.drawn_from.replace(revision) != revision {
            ctx.canvas.clipped(area, |canvas| self.paint_entities(canvas, (font, theme), doc, scene, sight, chosen, live));
            return;
        }
        self.kept.borrow_mut().paint_root(ctx.canvas, revision, &context, |list| {
            list.clipped(area, |list| self.paint_entities(list, (font, theme), doc, scene, sight, chosen, None));
        });
    }

    /// Every visible entity (with `.prefab.hor` inheritance & dotted overrides) in the order
    /// of `(layer_rank, z_order, doc_index)`, so backgrounds draw behind
    /// road strips, props, enemies, and the player. What nobody can see is left out.
    #[allow(clippy::too_many_arguments)]
    fn paint_entities<D: Draw2D>(
        &self,
        canvas: &mut D,
        (font, t): (&Font, &Theme),
        doc: &Document,
        scene: &ResolvedScene,
        Sight { area, pan, zoom }: Sight,
        chosen: &Chosen<'_>,
        live: Option<&HashMap<usize, Affine2>>,
    ) {
        let worlds = self.worlds.borrow();
        let mut is_chosen = vec![false; scene.entities.len()];
        for &id in chosen.first.iter().chain(chosen.also) {
            if let Some(is_chosen) = is_chosen.get_mut(id) {
                *is_chosen = true;
            }
        }
        for &id in &scene.order {
            let entity = &scene.entities[id];
            let resolved = &entity.look;
            let node = &doc.entities[id];
            let is_selected = is_chosen[id];
            let rect = self.local_rect(entity);
            let srect = y_up_to_screen_rect(rect);
            let world = worlds[id];
            let (wscale, wrot, wtrans) = world.to_scale_angle_translation();
            let ent_screen = Self::to_screen_with(area, wtrans, pan, zoom);
            let flip_scale = Vec2::new(
                if resolved.flip_x { -1.0 } else { 1.0 },
                if resolved.flip_y { -1.0 } else { 1.0 },
            );
            // Keep texture Y upright in screen space while honoring Y-up world translation and CCW rotation.
            let affine = Affine2::from_scale_angle_translation(
                wscale * flip_scale * zoom,
                -wrot,
                ent_screen,
            );
            let image = resolved
                .asset_path
                .as_deref()
                .and_then(|path| self.image(path));
            let screen_rect = Self::screen_bounds(area, rect, world, pan, zoom);
            let ink = if is_selected {
                t.accent
            } else {
                t.quiet()
            };

            // Thousands of others are somewhere else in a large scene.
            if is_selected || bounds_after(affine, self.reach(resolved, srect)).intersects(area) {
                canvas.transformed(affine, |canvas| {
                    // Child sprites of the prefab, those behind the root first.
                    let (behind, front) = resolved.children.split_at(entity.behind);
                    for child in behind {
                        self.paint_child(canvas, child);
                    }
                    if let Some(image) = &image {
                        if resolved.tiled {
                            tile(canvas, image, srect, resolved.tint);
                        } else {
                            canvas.image(image, srect, resolved.tint);
                        }
                    } else if is_selected && screen_rect.intersects(area) {
                        canvas.fill_rect(srect, ink.with_alpha(0.10));
                        canvas.stroke_rect(srect, 0.0, 1.5 / zoom, t.accent);
                    } else if self.gizmos
                        && !resolved.has_camera
                        && resolved.lights.is_empty()
                        && !resolved.has_particle
                        && resolved.children.is_empty()
                    {
                        // Discrete origin diamond for invisible director/HUD/anchor nodes.
                        let r = (4.0 / zoom).max(2.0);
                        canvas.circle(Vec2::ZERO, r, t.muted.with_alpha(0.45));
                    }
                    for child in front {
                        self.paint_child(canvas, child);
                    }

                    if resolved.has_tilemap {
                        let cell = Vec2::splat(16.0);
                        for i in 1..((srect.width / cell.x) as usize).min(128) {
                            let x = srect.x + i as f32 * cell.x;
                            canvas.line(
                                Vec2::new(x, srect.y),
                                Vec2::new(x, srect.bottom()),
                                1.0 / zoom,
                                t.line(),
                            );
                        }
                        for i in 1..((srect.height / cell.y) as usize).min(128) {
                            let y = srect.y + i as f32 * cell.y;
                            canvas.line(
                                Vec2::new(srect.x, y),
                                Vec2::new(srect.right(), y),
                                1.0 / zoom,
                                t.line(),
                            );
                        }
                    }
                    if self.cameras && resolved.has_camera {
                        let size = resolved.camera_size;
                        canvas.stroke_rect(
                            Rect::from_min_size(-size * 0.5, size),
                            0.0,
                            1.5 / zoom,
                            t.accent,
                        );
                    }
                    if resolved.has_particle {
                        for i in 0..12 {
                            let angle = i as f32 * 2.399;
                            let distance = 3.0 + i as f32 * 2.0;
                            canvas.circle(
                                Vec2::new(angle.cos(), -angle.sin()) * distance,
                                1.5,
                                t.warning().with_alpha(0.7),
                            );
                        }
                    }
                    for collider in &resolved.colliders {
                        let (shown, color) = match collider.kind.as_str() {
                            "Collider" => (self.colliders, t.info()),
                            "Hitbox" => (self.hitboxes, t.danger),
                            "Hurtbox" => (self.hitboxes, t.success),
                            _ => (false, t.info()),
                        };
                        if shown {
                            canvas.stroke_rect(collider_place(collider, srect), 0.0, 2.0 / zoom, color);
                        }
                    }
                });
            }

            for (_, light) in &resolved.lights {
                let at = Self::to_screen_with(area, world.transform_point2(light.offset), pan, zoom);
                let far = if light.kind == "directional" { SUN } else { light.range * zoom + 1.0 };
                if Rect::from_center_size(at, Vec2::splat(far * 2.0)).intersects(area) {
                    paint_light(canvas, light, at, turn_of(doc, id, live), zoom, t.warning());
                }
            }

            // Only draw selection outline and name badge for the selected entity so sprites
            // stay crisp and free of overlapping wireframe boxes / label spam.
            if is_selected && screen_rect.intersects(area) {
                if image.is_some() {
                    canvas.stroke_rect(screen_rect, 0.0, 1.5, t.accent);
                }
                label(
                    canvas,
                    font,
                    &node.name,
                    screen_rect.x + 2.0,
                    screen_rect.y - 17.0,
                    t.accent,
                );
            }
        }
    }

    fn field<'a>(entity: &'a Entity, doc: &'a Document, keys: &[&str]) -> Option<&'a str> {
        entity
            .components
            .iter()
            .find_map(|c| field_value(&c.fields, &doc.source, keys))
            .or_else(|| field_value(&entity.fields, &doc.source, keys))
    }

    pub fn paint(
        &self,
        ctx: &mut Paint<'_>,
        area: Rect,
        doc: Option<&Document>,
        root: Option<&Path>,
        (unread, first): (Option<&Unread>, Option<(usize, &Path)>),
        pointer: Option<Vec2>,
        selected: Option<usize>,
        also: &[usize],
        eject: bool,
        overlay: &Overlay<'_>,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        if let Some(root_path) = root {
            let mut last = self.last_root.borrow_mut();
            if last.as_deref() != Some(root_path) {
                *last = Some(root_path.to_path_buf());
            }
        }
        let (view_pan, view_zoom) = if let Some(doc) = doc
            && area.width > 16.0
            && area.height > 16.0
            && self.framed_doc.borrow().as_deref() != Some(doc.path.as_path())
        {
            let (pan, zoom) = self.compute_scene_frame(area, doc, root);
            *self.framed_doc.borrow_mut() = Some(doc.path.clone());
            *self.pending_frame.borrow_mut() = Some((pan, zoom));
            (pan, zoom)
        } else {
            (self.pan, self.zoom)
        };
        // The kept answers of the disk are for this root before any picture is asked for.
        self.refresh(root);
        let origin = Self::to_screen_with(area, Vec2::ZERO, view_pan, view_zoom);
        ctx.canvas.fill_rect(area, t.field());
        ctx.canvas.clipped(area, |canvas| {
            if self.grid && doc.is_some() {
                let step = (self.snap.unwrap_or(16.0).max(16.0) * view_zoom).max(12.0);
                // Light themes get faint ink lines, every fourth one stronger.
                let (minor, major) = if t.is_dark() {
                    let ink = t.line().with_alpha(0.35);
                    (ink, ink)
                } else {
                    (t.text.with_alpha(0.08), t.text.with_alpha(0.16))
                };
                let ink_of = |line: f32| {
                    if (line.round() as i64).rem_euclid(4) == 0 {
                        major
                    } else {
                        minor
                    }
                };
                let first_x = area.x + (origin.x - area.x).rem_euclid(step);
                let first_y = area.y + (origin.y - area.y).rem_euclid(step);
                for col in 0..((area.width / step).ceil() as usize + 1) {
                    let x = first_x + col as f32 * step;
                    canvas.line(
                        Vec2::new(x, area.y),
                        Vec2::new(x, area.bottom()),
                        1.0,
                        ink_of((x - origin.x) / step),
                    );
                }
                for row in 0..((area.height / step).ceil() as usize + 1) {
                    let y = first_y + row as f32 * step;
                    canvas.line(
                        Vec2::new(area.x, y),
                        Vec2::new(area.right(), y),
                        1.0,
                        ink_of((y - origin.y) / step),
                    );
                }
                canvas.line(
                    Vec2::new(area.x, origin.y),
                    Vec2::new(area.right(), origin.y),
                    1.0,
                    t.danger.with_alpha(0.32),
                );
                canvas.line(
                    Vec2::new(origin.x, area.y),
                    Vec2::new(origin.x, area.bottom()),
                    1.0,
                    t.success.with_alpha(0.32),
                );
            }
        });
        let Some(doc) = doc else {
            ctx.canvas.clipped(area, |canvas| {
                Nothing::new(root, unread, first).paint(canvas, (ctx.font, t), area, pointer, hits);
            });
            return;
        };
        let scene = self.scene(doc, root);
        self.pose(&scene, doc, overlay.live);
        let sight = Sight { area, pan: view_pan, zoom: view_zoom };
        let chosen = Chosen { first: selected, also };
        self.paint_scene(ctx, doc, &scene, sight, &chosen, overlay.live);
        let worlds = self.worlds.borrow();
        ctx.canvas.clipped(area, |canvas| {
            if self.gizmos
                && !eject
                && let Some(id) = selected.filter(|id| *id < doc.entities.len())
            {
                let entity = &scene.entities[id];
                let local = self.local_rect(entity);
                let rect = Self::screen_bounds(area, local, worlds[id], view_pan, view_zoom);
                gizmos::paint(
                    canvas,
                    t,
                    self.tool,
                    Self::to_screen_with(area, worlds[id].translation, view_pan, view_zoom),
                    rect,
                );
            }
            let screen = |world: Vec2| Self::to_screen_with(area, world, view_pan, view_zoom);
            if let Some(trails) = overlay.trails {
                let ghost_ink = Trails::ghost_ink();
                trails.ghost.paint(canvas, screen, 2.0, ghost_ink);
                trails
                    .live
                    .paint(canvas, screen, 2.0, t.accent.with_alpha(0.85));
                // Faint figures of the followed sprite at every few poses.
                if let Some(id) = overlay.followed.filter(|id| *id < scene.entities.len())
                    && let Some(image) = scene.entities[id]
                        .look
                        .asset_path
                        .as_deref()
                        .and_then(|path| self.image(path))
                {
                    let resolved = &scene.entities[id].look;
                    let srect = y_up_to_screen_rect(self.local_rect(&scene.entities[id]));
                    let (wscale, _, _) = worlds[id].to_scale_angle_translation();
                    let flip = Vec2::new(
                        if resolved.flip_x { -1.0 } else { 1.0 },
                        if resolved.flip_y { -1.0 } else { 1.0 },
                    );
                    let source = image.size();
                    for (trail, tint) in [
                        (&trails.ghost, ghost_ink.with_alpha(0.22)),
                        (&trails.live, resolved.tint.with_alpha(0.28)),
                    ] {
                        for index in (0..trail.len()).step_by(KEYFRAME) {
                            let Some(pose) = trail.pose(index) else {
                                continue;
                            };
                            let affine = Affine2::from_scale_angle_translation(
                                wscale * flip * view_zoom,
                                -pose.rotation.to_radians(),
                                screen(pose.position),
                            );
                            canvas.transformed(affine, |canvas| {
                                let source = Rect::from_min_size(Vec2::ZERO, source);
                                canvas.sprite(&image, source, srect, tint);
                            });
                        }
                    }
                }
            }
            for (arc, ink) in [
                (overlay.arc_before, t.quiet().with_alpha(0.35)),
                (overlay.arc, t.warning()),
            ] {
                let Some(arc) = arc else {
                    continue;
                };
                // Dashed, so that it is not mistaken for a path that was run.
                for pair in arc.windows(2).step_by(2) {
                    canvas.line(screen(pair[0]), screen(pair[1]), 2.0, ink);
                }
                canvas.circle(screen(arc[ARC - 1]), 3.0, ink);
            }
            if let Some((ghost, at)) = overlay.drag {
                self.paint_ghost(canvas, ghost, screen(at), view_zoom);
                canvas.stroke_circle(screen(at), 4.0, 1.5, t.accent);
            }
            if let Some(x) = self.guides[0] {
                let x = Self::to_screen_with(area, Vec2::new(x, 0.0), view_pan, view_zoom).x;
                canvas.line(
                    Vec2::new(x, area.y),
                    Vec2::new(x, area.bottom()),
                    1.0,
                    t.accent,
                );
            }
            if let Some(y) = self.guides[1] {
                let y = Self::to_screen_with(area, Vec2::new(0.0, y), view_pan, view_zoom).y;
                canvas.line(
                    Vec2::new(area.x, y),
                    Vec2::new(area.right(), y),
                    1.0,
                    t.accent,
                );
            }
        });
    }
}

/// Where the shape of a collider is in the space of its entity, with Y down. One without a size is as large as its picture.
fn collider_place(collider: &Collider, own: Rect) -> Rect {
    let size = if collider.size == Vec2::ZERO { own.size() } else { collider.size.abs() };
    Rect::from_min_size(Vec2::new(collider.offset.x, -collider.offset.y) - size * 0.5, size)
}

/// How far an entity is turned for its light, in radians. The game adds up the turns of it and its parents, and takes no
/// scale into it, not even one that mirrors.
fn turn_of(doc: &Document, id: usize, live: Option<&HashMap<usize, Affine2>>) -> f32 {
    let node = &doc.entities[id];
    let said = node.transform(&doc.source);
    let own = match live.and_then(|live| live.get(&id)) {
        // A matrix that mirrors up and down reads as half a turn more.
        Some(pose) => pose.to_scale_angle_translation().1 - if said.scale.y < 0.0 { PI } else { 0.0 },
        None => said.rotation.to_radians(),
    };
    own + node.parent.map_or(0.0, |parent| turn_of(doc, parent, live))
}

/// How far a light shines. A spot light shows where it points, the sun has no place and only shows its direction.
fn paint_light(canvas: &mut impl Draw2D, light: &Light, at: Vec2, turn: f32, zoom: f32, color: Color) {
    let (fill, line) = (color.with_alpha(0.05), color.with_alpha(0.55));
    let radius = light.range * zoom;
    // Angles go against the clock in the scene, and with it on the screen.
    let direction = -(light.direction + turn);
    let half = light.outer_angle.clamp(0.0, PI);
    match light.kind.as_str() {
        "directional" => {
            let along = Vec2::from_angle(direction);
            canvas.stroke_circle(at, 7.0, 1.0, line);
            for aside in [-8.0, 0.0, 8.0] {
                let from = at + along * 12.0 + along.perp() * aside;
                canvas.line(from, from + along * 26.0, 1.0, line);
            }
        }
        "spot" if half < PI => {
            canvas.fill_sector(at, radius, direction - half, direction + half, fill);
            let steps = ((radius * half).sqrt() as usize).clamp(8, 96);
            let arc = (0..=steps).map(|step| {
                let angle = direction - half + 2.0 * half * step as f32 / steps as f32;
                at + Vec2::from_angle(angle) * radius
            });
            let outline: Vec<_> = std::iter::once(at).chain(arc).collect();
            canvas.stroke_polyline(&outline, 1.0, line, true);
        }
        _ => {
            canvas.circle(at, radius, fill);
            canvas.stroke_circle(at, radius, 1.0, line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_ui::draw_list::Reuse;

    #[test]
    fn a_copy_shows_its_own_values_of_lights_and_shapes() {
        let prefab = "prefab 2d\n\nentity Lamp {\n    Light2D glow {\n        type: spot,\n        range: 30,\n    },\n    Collider2D body {\n        size: (16, 16),\n        offset: (1, 2),\n    },\n}\n";
        let prefab = Rc::new(Document::parse("lamp.prefab.hor".into(), prefab.into()).unwrap());
        let look = |inside: &str| {
            let source = format!("scene 2d\n\nentity A: prefabs.lamp {{\n{inside}}}\n");
            let document = Document::parse("Main.scene.hor".into(), source).unwrap();
            prefabs::look(&document, 0, &mut |_| Some(Rc::clone(&prefab)))
        };
        let shapes = |look: &Look| look.colliders.iter().map(|c| (c.kind.clone(), c.size, c.offset)).collect::<Vec<_>>();
        let body = |size: f32| ("Collider".to_owned(), Vec2::splat(size), Vec2::new(1.0, 2.0));

        let plain = look("");
        assert_eq!(plain.lights, [("glow".to_owned(), Light { kind: "spot".into(), range: 30.0, ..Light::default() })]);
        assert_eq!(shapes(&plain), [body(16.0)]);
        let own = look("    glow.range: 80,\n    glow.direction: 90deg,\n    Collider2D body {\n        size: (9, 9),\n    },\n");
        let light = &own.lights[0].1;
        assert!(light.range == 80.0 && light.kind == "spot" && (light.direction - PI / 2.0).abs() < 1e-6);
        assert_eq!(shapes(&own), [body(9.0)], "it is the same one, not a second");

        // One is taken away, and another gets the place of the other.
        let other = look("    remove glow,\n    remove body,\n    Hitbox2D body {\n        size: (4, 4),\n    },\n    body.offset: (5, 5),\n");
        assert!(other.lights.is_empty());
        assert_eq!(shapes(&other), [("Hitbox".to_owned(), Vec2::splat(4.0), Vec2::splat(5.0))]);
    }

    #[test]
    fn what_a_copy_takes_away_leaves_nothing_of_it() {
        let prefab = "prefab 2d\n\nentity Lamp {\n    Light2D glow {\n        type: spot,\n    },\n    Light2D shine {\n        range: 9,\n    },\n    Sprite2D look {\n        asset: \"a.png\",\n        tint: 0xff0000,\n        flip_x: true,\n    },\n    entity Arm {\n        Sprite2D hand {\n            asset: \"b.png\",\n        },\n        entity Ring {\n            Sprite2D gold {\n                asset: \"c.png\",\n            },\n        },\n    },\n}\n";
        let prefab = Rc::new(Document::parse("lamp.prefab.hor".into(), prefab.into()).unwrap());
        let look = |inside: &str| {
            let document = Document::parse("Main.scene.hor".into(), format!("scene 2d\n\nentity A: prefabs.lamp {{\n{inside}}}\n")).unwrap();
            prefabs::look(&document, 0, &mut |_| Some(Rc::clone(&prefab)))
        };
        // The game shines with both, and the second has nothing from the first.
        let lights = look("").lights;
        assert!(lights[0].1.kind == "spot" && lights[1].1.kind == "point" && lights[1].1.range == 9.0);
        let left = look("    remove glow,\n").lights;
        assert!(left.len() == 1 && left[0].0 == "shine");

        let own = look("    remove look,\n    Sprite2D other {\n        asset: \"d.png\",\n    },\n");
        assert!(own.asset_path.as_deref() == Some("d.png") && own.tint == Color::WHITE && !own.flip_x);

        let pictures = |inside: &str| look(inside).children.into_iter().map(|child| child.asset).collect::<Vec<_>>();
        assert_eq!(pictures(""), ["b.png", "c.png"]);
        assert_eq!(pictures("    remove Arm,\n"), [""; 0]);
        assert_eq!(pictures("    entity Arm {\n        remove Ring,\n    },\n"), ["b.png"]);
        assert_eq!(pictures("    entity Arm {\n        remove hand,\n    },\n"), ["c.png"]);
        assert_eq!(pictures("    entity Arm {\n        entity Ring {\n            remove gold,\n        },\n    },\n"), ["b.png"]);
    }

    /// A variant that says something of a child has the children of its own prefab all the same.
    #[test]
    fn a_copy_of_a_variant_shows_the_children_of_both() {
        let read = |name: &str, text: String| Rc::new(Document::parse(name.into(), text).unwrap());
        let lamp = read("lamp.prefab.hor", "prefab 2d\n\nentity Lamp {\n    entity Arm {\n        position: (3, 4),\n        Sprite2D hand {\n            asset: \"b.png\",\n        },\n        entity Ring {\n            position: (1, 2),\n            Sprite2D gold {\n                asset: \"c.png\",\n            },\n        },\n    },\n}\n".to_owned());
        let pictures = |variant: &str, copy: &str| {
            let variant = read("variant.prefab.hor", format!("prefab 2d\n\nentity V: prefabs.lamp {{\n{variant}}}\n"));
            let scene = read("Main.scene.hor", format!("scene 2d\n\nentity A: prefabs.variant {{\n{copy}}}\n"));
            let look = prefabs::look(&scene, 0, &mut |base| Some(Rc::clone(if base.ends_with("lamp") { &lamp } else { &variant })));
            look.children.into_iter().map(|child| (child.asset, child.world.translation)).collect::<Vec<_>>()
        };
        let at = |asset: &str, x: f32, y: f32| (asset.to_owned(), Vec2::new(x, y));
        assert_eq!(pictures("", ""), [at("b.png", 3.0, 4.0), at("c.png", 4.0, 6.0)]);
        assert_eq!(pictures("    entity Arm {\n        remove hand,\n    },\n", ""), [at("c.png", 4.0, 6.0)]);
        assert_eq!(pictures("    entity Arm {\n        entity Ring {\n            enabled: false,\n        },\n    },\n", ""), [at("b.png", 3.0, 4.0)]);

        // What is said nearer counts, wherever it is said.
        let moved = "    entity Arm {\n        position: (10, 0),\n    },\n";
        assert_eq!(pictures(moved, ""), [at("b.png", 10.0, 0.0), at("c.png", 11.0, 2.0)]);
        assert_eq!(pictures(moved, "    Arm.position: (20, 0),\n"), [at("b.png", 20.0, 0.0), at("c.png", 21.0, 2.0)]);
        let other = "    entity Arm {\n        Sprite2D hand {\n            asset: \"d.png\",\n        },\n    },\n";
        assert_eq!(pictures(other, ""), [at("d.png", 3.0, 4.0), at("c.png", 4.0, 6.0)], "it is drawn once");
        assert_eq!(pictures("    remove Arm,\n    entity Arm {},\n", ""), []);
    }

    /// What the prefab of a child says of its place counts where nobody nearer says anything.
    #[test]
    fn a_copy_inside_a_prefab_stands_as_its_own_prefab_says() {
        let root = std::env::temp_dir().join(format!("hex-placed-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.join(format!("prefabs/{name}.prefab.hor")), text).unwrap();
        write("lamp", "prefab 2d\n\nentity Lamp {\n    scale: (2, 2),\n    rotation: 90deg,\n    Sprite2D look {\n        asset: \"a.png\",\n    },\n    entity Arm {\n        position: (5, 0),\n        Sprite2D hand {\n            asset: \"b.png\",\n        },\n    },\n}\n");
        write("post", "prefab 2d\n\nentity Post {\n    entity Second: prefabs.lamp {\n        position: (2, 2),\n    },\n}\n");
        let view = Viewport::default();
        let second = |copy: &str| {
            let source = format!("scene 2d\n\nentity A: prefabs.post {{\n{copy}}}\n");
            let document = Document::parse(root.join("Main.scene.hor"), source).unwrap();
            let look = prefabs::look(&document, 0, &mut |base| view.load_prefab(Some(&root), base));
            let world = look.children.iter().find(|child| child.asset == "a.png").unwrap().world;
            let (scale, turn, at) = world.to_scale_angle_translation();
            (scale.round(), turn.to_degrees().round(), at.round())
        };
        let two = Vec2::splat(2.0);
        assert_eq!(second(""), (two, 90.0, two));
        assert_eq!(second("    Second.scale: (3, 3),\n"), (Vec2::splat(3.0), 90.0, two));
        assert_eq!(second("    entity Second {\n        position: (7, 0),\n    },\n"), (two, 90.0, Vec2::new(7.0, 0.0)));

        // The same for one in it that the outer prefab says something else of.
        write("sign", "prefab 2d\n\nentity Sign {\n    entity Second: prefabs.lamp {\n        entity Arm {\n            Sprite2D other {\n                asset: \"d.png\",\n            },\n        },\n    },\n}\n");
        let source = "scene 2d\n\nentity A: prefabs.sign {}\n";
        let document = Document::parse(root.join("Main.scene.hor"), source.into()).unwrap();
        let look = prefabs::look(&document, 0, &mut |base| view.load_prefab(Some(&root), base));
        let other = look.children.iter().find(|child| child.asset == "d.png").unwrap().world;
        assert!(other.translation.distance(Vec2::new(0.0, 10.0)) < 1e-3, "{other:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Calls that draw something of a scene, seen from its middle in a viewport of 400 x 300.
    fn calls(view: &Viewport, document: &Document, chosen: Option<usize>) -> usize {
        let (font, theme) = (Font::default(), Theme::default());
        let scene = view.scene(document, None);
        view.pose(&scene, document, None);
        let sight = Sight { area: Rect::new(100.0, 50.0, 400.0, 300.0), pan: view.pan, zoom: view.zoom };
        let mut list = horizon_graphics::DrawList::new();
        view.paint_entities(&mut list, (&font, &theme), document, &scene, sight, &Chosen { first: chosen, also: &[] }, None);
        list.len()
    }

    #[test]
    fn what_is_out_of_sight_is_not_drawn_and_what_reaches_into_it_is() {
        let scene = |inside: &str| {
            let source = format!("scene 2d\n\nentity Near {{}}\nentity Far {{\n    position: (260, 0),\n{inside}}}\n");
            Document::parse("Main.scene.hor".into(), source).unwrap()
        };
        let mut view = Viewport::default();
        let one = calls(&view, &scene(""), None);
        assert!(one > 0, "the one in the middle is drawn");
        // The viewport ends 200 from the middle.
        assert_eq!(calls(&view, &scene("    Collider2D body {\n        size: (10, 10),\n    },\n"), None), one);
        let wide = scene("    Collider2D body {\n        size: (200, 10),\n    },\n");
        assert_eq!(calls(&view, &wide, None), one, "colliders are hidden");
        view.colliders = true;
        assert!(calls(&view, &wide, None) > one);
        let lamp = |range: u32| scene(&format!("    Light2D glow {{\n        type: point,\n        range: {range},\n    }},\n"));
        assert_eq!(calls(&view, &lamp(50), None), one);
        assert!(calls(&view, &lamp(80), None) > one);
        // Its handles and its name are looked for elsewhere.
        assert!(calls(&view, &scene(""), Some(1)) >= one);
        view.pan.x = -100.0;
        assert_eq!(calls(&view, &scene(""), None), one * 2, "it is in sight now");
    }

    #[test]
    fn a_scene_that_stands_still_is_drawn_once() {
        let entities: String = (0..200).map(|i| format!("entity E{i} {{\n    position: ({}, 0),\n}}\n", i % 40)).collect();
        let read = |text: String| Document::parse("Main.scene.hor".into(), text).unwrap();
        let document = read(format!("scene 2d\n\n{entities}"));
        let mut view = Viewport::default();
        let (font, theme) = (Font::default(), Theme::default());
        let area = Rect::new(0.0, 0.0, 400.0, 300.0);
        let paint = |view: &Viewport, document: &Document, chosen: Option<usize>| {
            let mut canvas = Canvas::new();
            let mut ctx = Paint {
                canvas: &mut canvas,
                font: &font,
                theme: &theme,
                bounds: area,
                viewport: area,
                scale: 1.0,
                focused: false,
                hovered: false,
                pressed: false,
                enabled: true,
            };
            let overlay = Overlay::default();
            view.paint(&mut ctx, area, Some(document), None, (None, None), None, chosen, &[], true, &overlay, &mut vec![]);
            (canvas.len(), view.kept.borrow().last())
        };
        // The first look at a scene moves it into the middle.
        paint(&view, &document, None);
        view.tick(area, 0.1);
        let (first, _) = paint(&view, &document, None);
        let (second, how) = paint(&view, &document, None);
        assert_eq!((second, how), (first, Some(Reuse::Painted)));
        for _ in 0..3 {
            assert_eq!(paint(&view, &document, None), (first, Some(Reuse::Reused)), "it looks the same and isn't drawn again");
        }

        let kept = |view: &Viewport| (view.kept.borrow().is_recorded(), view.drawn_from.get());
        let before = kept(&view);
        paint(&view, &document, Some(3));
        assert_ne!(kept(&view), before, "another one is chosen");
        let before = kept(&view);
        view.pan.x += 3.0;
        paint(&view, &document, Some(3));
        assert_ne!(kept(&view), before, "it is looked at from elsewhere");
        let before = kept(&view);
        view.files.set(view.files.get() + 1);
        paint(&view, &document, Some(3));
        assert_ne!(kept(&view), before, "a file of it is another one");
        let before = kept(&view);
        let other = read(format!("scene 2d\n\n{entities}entity More {{}}\n"));
        let (more, _) = paint(&view, &other, Some(3));
        assert!(more > 0 && kept(&view) != before, "it says something else");
    }

    #[test]
    fn a_light_turns_with_its_parents_and_not_with_a_mirrored_scale() {
        let source = "scene 2d\n\nentity A {\n    scale: (-1, 1),\n    rotation: 20deg,\n    entity B {\n        rotation: 30deg,\n    },\n}\n\nentity C {\n    scale: (1, -1),\n}\n";
        let document = Document::parse("Main.scene.hor".into(), source.into()).unwrap();
        let turn = |id| turn_of(&document, id, None).to_degrees();
        assert!((turn(1) - 50.0).abs() < 1e-3 && turn(2) == 0.0, "{} {}", turn(1), turn(2));
        // The same places from a running game.
        let live = (0..3).map(|id| (id, document.entities[id].transform(&document.source).affine())).collect();
        for id in 0..3 {
            let live = Vec2::from_angle(turn_of(&document, id, Some(&live)));
            let said = Vec2::from_angle(turn_of(&document, id, None));
            assert!(live.distance(said) < 1e-3, "{id} points to {live} and not to {said}");
        }
    }

    #[test]
    fn a_prefab_inside_a_prefab_is_followed_too() {
        let root = std::env::temp_dir().join(format!("hex-inner-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let write = |name: &str, text: String| std::fs::write(root.join(format!("prefabs/{name}.prefab.hor")), text).unwrap();
        let inner = |scale: u32| {
            write("inner", format!("prefab 2d\n\nentity Inner {{\n    scale: ({scale}, {scale}),\n    Sprite2D look {{\n        asset: \"a.png\",\n    }},\n}}\n"));
        };
        inner(2);
        write("outer", "prefab 2d\n\nentity Outer {\n    entity Part: prefabs.inner {},\n}\n".into());
        let source = "scene 2d\n\nentity Copy: prefabs.outer {\n    position: (0, 0),\n}\n";
        let document = Document::parse(root.join("Main.scene.hor"), source.into()).unwrap();

        let view = Viewport::default();
        let width = || {
            view.refresh(Some(&root));
            let look = prefabs::look(&document, 0, &mut |base| view.load_prefab(Some(&root), base));
            look.children[0].world.matrix2.x_axis.length()
        };
        assert_eq!(width(), 2.0);
        // At once, so that what is kept of the inner one for a moment is asked for as well.
        std::thread::sleep(Duration::from_millis(20));
        inner(3);
        view.assets_changed();
        assert_eq!(width(), 3.0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
