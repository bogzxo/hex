//! What the workspace does with the running game: the places the game gives entities, the paths
//! they take, the timeline that rewinds it, the eject camera, and the jump from an entity to the
//! script line that moves it.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::PathBuf;

use glam::{Affine2, Vec2, Vec3};
use horizon::bridge::BridgeMessage;
use horizon::bridge::drive::Look;
use horizon::scene::Transform3D;
use horizon::scene_view::ViewCamera;
use horizon_core::Rect;
use horizon_ui::{Action, EventCtx, LineHeat, Paint};
use serde_json::Value;

use super::document::{Document, field_value, vector};
use super::world3d::Shown;
use super::pipeline;
use super::runtime::{History, Picked};
use super::states::GameState;
use super::tags;
use super::trails::{ARC, Pose, Trails, Tunables};
use super::{Drag, EngineWorkspaceView, Hit, Region, label, prefabs};

/// How far a place may be from where the document has an entity for the two to be taken as one.
const FARTHEST_MATCH: f32 = 256.0;

/// What a game can do that didn't come out the same when it was played again.
const FEW_TICKS: &str = "Only about one tick per second is available";

/// A pose as the bridge writes a `transform2D`.
struct LivePose {
    position: Vec2,
    rotation: f32,
    scale: Vec2,
    size: Vec2,
}

impl LivePose {
    fn read(value: &Value) -> Option<Self> {
        let number = |value: &Value| value.as_f64().map(|n| n as f32).filter(|n| n.is_finite());
        let pair = |key: &str| Some(Vec2::new(number(&value[key][0])?, number(&value[key][1])?));
        Some(Self {
            position: pair("position")?,
            rotation: number(&value["rotation"]).unwrap_or(0.0),
            scale: pair("scale").unwrap_or(Vec2::ONE),
            size: pair("size").unwrap_or(Vec2::ZERO),
        })
    }
}

/// A pose as the bridge writes a `transform3D`.
fn read_solid(value: &Value) -> Option<Transform3D> {
    let triple = |key: &str| {
        let part = |i: usize| value[key][i].as_f64().map(|n| n as f32).filter(|n| n.is_finite());
        Some(Vec3::new(part(0)?, part(1)?, part(2)?))
    };
    Some(Transform3D {
        position: triple("position")?,
        rotation: Transform3D::rotation_from_euler(triple("rotation")?),
        scale: triple("scale")?,
    })
}

/// Where the running game has the entities of the document.
#[derive(Default)]
pub(super) struct LivePoses {
    /// The entity each id of the game stands for, or none that could be told.
    ids: HashMap<u64, Option<usize>>,
    /// The text the ids were told against.
    revision: u64,
    /// Where the game says each of its ids stands in the scene, `None` for one it made itself.
    places: HashMap<u64, Option<String>>,
    /// The local transforms of the entities that differ from the document.
    pub local: HashMap<usize, Affine2>,
    /// What each id stood for when the game still had it.
    named: HashMap<u64, String>,
    /// What is another in a 3D scene, by the names from the root down, so that what comes from a prefab is there too.
    pub solid: BTreeMap<String, Shown>,
    /// Changes whenever `solid` does.
    pub solid_version: u64,
}

impl LivePoses {
    pub fn clear(&mut self) {
        self.ids.clear();
        self.places.clear();
        self.named.clear();
        self.local.clear();
        self.take_solid(BTreeMap::new());
    }

    /// The entity of the scene that an id of the game stands for, `None` within for one the game made itself. Nothing
    /// as long as the game hasn't said it.
    fn entity_of(&self, id: u64, doc: &Document) -> Option<Option<usize>> {
        let place = self.places.get(&id)?.as_deref();
        let entity = |place: &str| (0..doc.entities.len()).find(|&entity| pipeline::path(doc, entity).join("/") == place);
        Some(place.and_then(entity))
    }

    /// Takes the game's own list of which entity of the scene each id is.
    pub fn set_places(&mut self, places: Vec<(u64, Option<String>)>) {
        let changed = places.len() != self.places.len()
            || places
                .iter()
                .any(|(id, place)| self.places.get(id) != Some(place));
        if changed {
            let named = places.iter().filter_map(|(id, place)| Some((*id, place.clone()?)));
            self.named.extend(named);
            self.places = places.into_iter().collect();
            self.ids.clear();
        }
    }

    fn take_solid(&mut self, solid: BTreeMap<String, Shown>) {
        if self.solid != solid {
            self.solid = solid;
            self.solid_version += 1;
        }
    }

    /// What a list of runtime changes says of the places in a 3D scene, and of what is gone from it. An entity that the game made itself has no place in the
    /// scene and is left out.
    fn apply_solid(&mut self, changes: &Value) {
        let moved = changes.as_array().into_iter().flatten().filter_map(|change| {
            let place = self.named.get(&change["entityId"].as_u64()?)?.clone();
            let properties = &change["properties"];
            let is_gone = change["kind"] == "destroyed";
            let enabled = if is_gone { Some(false) } else { properties["enabled"].as_bool() };
            let shown = Shown { pose: read_solid(&properties["transform3D"]), enabled };
            (shown != Shown::default()).then_some((place, shown))
        });
        let moved = moved.collect();
        self.take_solid(moved);
    }

    /// Takes a list of runtime changes.
    ///
    /// The bridge names an entity by an id of its own and, for one that only moved, sends nothing
    /// but the new transform. The first time an id is seen it is matched to the entity of the
    /// same name, or else the one of the same shape that is nearest to where it is.
    fn apply(&mut self, changes: &Value, doc: &Document) {
        if self.revision != doc.revision() {
            self.revision = doc.revision();
            self.ids.clear();
        }
        self.local.clear();
        let Some(list) = changes.as_array() else {
            return;
        };
        for change in list {
            let Some(id) = change["entityId"].as_u64() else {
                continue;
            };
            if change["kind"] == "destroyed" {
                self.ids.remove(&id);
                continue;
            }
            let properties = &change["properties"];
            let Some(pose) = LivePose::read(&properties["transform2D"]) else {
                continue;
            };
            let entity = match self.ids.get(&id) {
                Some(entity) => *entity,
                None => {
                    let entity = self.identify(doc, id, properties["name"].as_str(), &pose);
                    self.ids.insert(id, entity);
                    entity
                }
            };
            if let Some(entity) = entity.filter(|&entity| entity < doc.entities.len()) {
                self.local.insert(
                    entity,
                    Affine2::from_scale_angle_translation(pose.scale, pose.rotation.to_radians(), pose.position),
                );
            }
        }
    }

    fn identify(
        &self,
        doc: &Document,
        id: u64,
        name: Option<&str>,
        pose: &LivePose,
    ) -> Option<usize> {
        // The game's word comes first; the guesses below serve a game that gives none.
        if let Some(known) = self.entity_of(id, doc) {
            return known;
        }
        let free = |entity: usize| !self.ids.values().any(|taken| *taken == Some(entity));
        if let Some(name) = name
            && let Some(found) = (0..doc.entities.len())
                .find(|&entity| doc.entities[entity].name == name && free(entity))
        {
            return Some(found);
        }
        // A scene spawns its entities in the order of the document.
        let index = (id & 0xFFFF_FFFF) as f32;
        (0..doc.entities.len())
            .filter(|&entity| free(entity))
            .map(|entity| {
                let transform = doc.entities[entity].transform(&doc.source);
                let mut distance = transform.position.distance(pose.position)
                    + 0.5 * (entity as f32 - index).abs();
                if transform.size.distance(pose.size) > 0.5 {
                    distance += 64.0;
                }
                if transform.scale.distance(pose.scale) > 0.01 {
                    distance += 64.0;
                }
                (entity, distance)
            })
            .filter(|(_, distance)| *distance < FARTHEST_MATCH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(entity, _)| entity)
    }
}

/// What is kept of a Play session.
#[derive(Default)]
pub(super) struct PlayState {
    pub live: LivePoses,
    pub trails: Trails,
    pub history: Option<History>,
    /// The ticks counted here for a game that keeps no history.
    samples: u32,
    /// The states that can be loaded.
    pub states: Vec<GameState>,
    /// The name of a state and the new one for it, once.
    pub renamed: Option<(String, String)>,
    /// The scene the game is in.
    pub scene: Option<String>,
    /// The script lines that ran, by the path the game knows each script by.
    pub heat: Vec<(String, LineHeat)>,
    /// A tick to ask the game for, once.
    pub rewind: Option<u64>,
    /// The entity that a debugger stopped in last, by its id in the game, and whether it has yet to be selected.
    stopped_in: Option<(u64, bool)>,
    /// The predicted arc as it was when the drag of a movement number began.
    pub arc_before: Option<[Vec2; ARC]>,
    /// The movement numbers of the last prefab looked at, by the reference to it.
    base_tunables: RefCell<Option<(String, Tunables)>>,
    /// The readout of the timeline, written again when the tick changes.
    tick_text: String,
    /// What is to be said of the timeline, nothing while every tick can be shown.
    note: String,
}

impl PlayState {
    /// A game is starting.
    pub fn begin(&mut self) {
        self.live.clear();
        self.trails.begin_run();
        self.history = None;
        self.note.clear();
        self.samples = 0;
        self.rewind = None;
        self.renamed = None;
        self.stopped_in = None;
        self.heat.clear();
    }

    /// The game is gone. Its paths stay, to be compared with the next.
    pub fn end(&mut self) {
        self.live.clear();
        self.history = None;
        self.rewind = None;
        self.stopped_in = None;
        self.heat.clear();
        // They end with the game.
        self.states.clear();
        (self.renamed, self.scene) = (None, None);
    }

    /// A script of the entity stopped. Steps within it don't select it again.
    fn stop_in(&mut self, id: u64) {
        if self.stopped_in.is_none_or(|(last, _)| last != id) {
            self.stopped_in = Some((id, true));
        }
    }

    /// The entity to select because a script of it stopped, once and as soon as the game said which one it is.
    fn take_stopped(&mut self, doc: &Document) -> Option<usize> {
        let (id, _) = self.stopped_in.filter(|(_, waits)| *waits)?;
        let entity = self.live.entity_of(id, doc)?;
        self.stopped_in = Some((id, false));
        entity
    }

    /// Forgets what was read of prefabs.
    pub fn forget(&mut self) {
        *self.base_tunables.get_mut() = None;
    }

    pub fn set_history(&mut self, history: History) {
        if self.history.and_then(|before| before.differs_at) != history.differs_at {
            self.note = history.differs_at.map_or_else(String::new, |tick| format!("Replay diverged at tick {tick}"));
        }
        self.history = Some(history);
        self.tick_text.clear();
        let _ = write!(self.tick_text, "tick {} / {}", history.tick, history.newest.max(history.tick));
    }
}

impl EngineWorkspaceView {
    /// A debugger stopped a script of this entity of the game. It is selected, so that the scene and the Inspector
    /// show which one of many it is.
    pub(crate) fn stopped_in(&mut self, id: u64) {
        self.play.stop_in(id);
        self.select_stopped();
    }

    pub(super) fn select_stopped(&mut self) {
        // In another scene than the open one the places mean others.
        if self.elsewhere.is_some() {
            return;
        }
        let Some(document) = &self.document else { return };
        if let Some(entity) = self.play.take_stopped(document) {
            self.select(Some(entity));
            self.reveal(entity);
        }
    }
}

/// Where an entity is in the world, taking the game's place over the document's.
pub(super) fn world_of(doc: &Document, id: usize, live: &HashMap<usize, Affine2>) -> Affine2 {
    let mut world = Affine2::IDENTITY;
    let mut current = Some(id);
    while let Some(index) = current {
        let node = &doc.entities[index];
        let local = live
            .get(&index)
            .copied()
            .unwrap_or_else(|| node.transform(&doc.source).affine());
        world = local * world;
        current = node.parent;
    }
    world
}

/// The entity a game is played with, by its name or one of its tags.
fn player(doc: &Document) -> Option<usize> {
    doc.entities.iter().position(|node| {
        ["player", "hero"].iter().any(|name| {
            node.name.len() >= name.len()
                && node.name.as_bytes()[..name.len()].eq_ignore_ascii_case(name.as_bytes())
        }) || tags::of(node, &doc.source).any(|tag| tag.eq_ignore_ascii_case("player"))
    })
}

/// How surely a line of script moves an entity: 2 for its place, 1 for its velocity.
fn moves(line: &str) -> u8 {
    let code = line.split("//").next().unwrap_or_default();
    let assigns = |name: &str| {
        code.match_indices(name).any(|(at, _)| {
            let rest = code[at + name.len()..].trim_start();
            let rest = rest
                .strip_prefix(".x")
                .or_else(|| rest.strip_prefix(".y"))
                .unwrap_or(rest)
                .trim_start();
            ["+=", "-=", "*="].iter().any(|op| rest.starts_with(op))
                || rest.starts_with('=') && !rest.starts_with("==")
        })
    };
    let calls = |names: &[&str]| names.iter().any(|name| code.contains(name));
    if assigns("position")
        || calls(&[
            "translate(",
            "move_and_slide(",
            "move_and_collide(",
            "set_position(",
        ])
    {
        2
    } else {
        u8::from(assigns("velocity") || calls(&["set_velocity(", "apply_impulse("]))
    }
}

/// The line, counted from 0, and column of the statement that moves an entity, within the block
/// that starts on `header`. A line that ran is preferred over one that did not.
fn movement_line(
    source: &str,
    header: usize,
    ran: impl Fn(usize) -> bool,
) -> Option<(usize, usize)> {
    let mut depth = 0_i32;
    let mut opened = false;
    let mut best: Option<((u8, bool), usize, usize)> = None;
    for (index, line) in source.lines().enumerate().skip(header) {
        let rank = moves(line);
        if rank > 0 {
            let score = (rank, ran(index));
            if best.is_none_or(|(held, _, _)| score > held) {
                let column = line.chars().take_while(|c| c.is_whitespace()).count();
                best = Some((score, index, column));
            }
        }
        for c in line.split("//").next().unwrap_or_default().chars() {
            match c {
                '{' => {
                    depth += 1;
                    opened = true;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        if opened && depth <= 0 {
            break;
        }
    }
    best.map(|(_, line, column)| (line, column))
}

/// The game camera's zoom that shows at least what a view `area` pixels large shows at
/// `scale` pixels a unit. A game camera's zoom is the part of its own view it shows, smaller
/// being closer; a camera without a stated view draws one unit a pixel.
fn game_zoom(area: Vec2, scale: f32, game_view: Option<Vec2>) -> f32 {
    match game_view {
        Some(game) => (area / (game * scale)).max_element(),
        None => scale.recip(),
    }
}

impl EngineWorkspaceView {
    /// The transforms to show in place of the document's, while a game runs.
    pub(super) fn live_transforms(&self) -> Option<&HashMap<usize, Affine2>> {
        (self.running && !self.play.live.local.is_empty()).then_some(&self.play.live.local)
    }

    /// The camera the game is to draw with while Hex's view looks around on its own: the middle
    /// of the view in the world, and its zoom.
    pub(crate) fn editor_camera(&self) -> Option<([f32; 2], f32)> {
        let view = self.view_area.get();
        (self.eject && self.running && view.width > 1.0).then(|| {
            let center = self.viewport.to_world(view, view.center());
            (
                center.to_array(),
                game_zoom(view.size(), self.viewport.zoom, self.game_view_size()),
            )
        })
    }

    /// Where the person looks from at the scene, whether a game runs or not.
    pub(crate) fn person_looks(&self) -> Option<Look> {
        if self.document.as_ref()?.is_3d() {
            let held = self.view3d.borrow();
            let camera = &held.as_ref()?.stage.camera;
            return Some(Look {
                from: Some(camera.position.to_array().to_vec()),
                at: Some((camera.position + camera.ahead() * 10.0).to_array()),
                fov: Some(camera.fov),
                ..Look::default()
            });
        }
        let view = self.view_area.get();
        let zoom = (view.width > 1.0).then(|| game_zoom(view.size(), self.viewport.zoom, self.game_view_size()))?;
        Some(Look { from: Some(self.viewport.to_world(view, view.center()).to_array().to_vec()), zoom: Some(zoom), ..Look::default() })
    }

    /// Looks at the scene from there. `false` where it has no such place any more.
    pub(crate) fn look_as(&mut self, look: &Look) -> bool {
        let Some(document) = &self.document else { return false };
        let from = look.from.as_deref().unwrap_or_default();
        let entity = look.entity.as_deref().map(|name| name.trim().trim_matches('/'));
        let is_it = |path: &Vec<String>| {
            let path = path.join("/");
            entity.is_some_and(|name| path.strip_suffix(name).is_some_and(|before| before.is_empty() || before.ends_with('/')))
        };
        let index = pipeline::numbered_paths(document).iter().position(is_it);
        if !document.is_3d() {
            let from = match (from, index) {
                (&[x, y, ..], _) => Vec2::new(x, y),
                (_, Some(index)) => document.world(index).translation,
                _ => return false,
            };
            self.viewport.pan = Vec2::new(-from.x, from.y) * self.viewport.zoom;
            return true;
        }
        let place = index.map(|index| (document.world3(index), document.entities[index].component("Camera3D").is_some()));
        let (from, to) = match (from, place) {
            (&[x, y, z], _) => {
                let from = Vec3::new(x, y, z);
                (from, look.at.map_or(from + Vec3::NEG_Z, Vec3::from))
            }
            (_, Some((place, true))) => {
                let from = Vec3::from(place.translation);
                (from, from + place.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z))
            }
            // Any other entity was to fill the frame, so it is looked at from a few steps away.
            (_, Some((place, false))) => {
                let at = Vec3::from(place.translation);
                (at + Vec3::new(3.0, 2.0, 4.0), at)
            }
            _ => return false,
        };
        let Some(view) = self.view3d.get_mut() else { return false };
        let (speed, fov) = (view.stage.camera.speed, view.stage.camera.fov);
        view.stage.camera = ViewCamera::towards(from, to);
        (view.stage.camera.speed, view.stage.camera.fov) = (speed, look.fov.unwrap_or(fov));
        view.stage.extractor.cut();
        true
    }

    /// The size of the view the scene's own camera draws, when the scene has one that says.
    fn game_view_size(&self) -> Option<Vec2> {
        let doc = self.document.as_ref()?;
        doc.entities
            .iter()
            .flat_map(|entity| &entity.components)
            .filter(|component| component.kind.rsplit('.').next() == Some("Camera2D"))
            .find(|component| {
                field_value(&component.fields, &doc.source, &["active"]) != Some("false")
            })
            .and_then(|component| {
                vector(field_value(&component.fields, &doc.source, &["viewport"])?)
            })
            .filter(|size| size.x > 0.0 && size.y > 0.0)
    }

    /// Takes the live entities and the tick from the game.
    pub(super) fn take_changes(&mut self, changes: &Value) {
        let Some(doc) = &self.document else {
            return;
        };
        if doc.is_3d() {
            // The paths of movement are drawn in 2D only.
            self.play.live.apply_solid(changes);
            return;
        }
        self.play.live.apply(changes, doc);
        if self.paused {
            return;
        }
        // The selection is followed once it moves, so that a click on the scenery keeps the path.
        let followed = self
            .selected
            .filter(|id| self.play.live.local.contains_key(id))
            .or_else(|| {
                let name = self.play.trails.entity();
                doc.entities.iter().position(|node| node.name == name)
            })
            .or_else(|| player(doc))
            .or(self.selected)
            .filter(|&id| id < doc.entities.len());
        let Some(id) = followed else {
            return;
        };
        self.play.trails.follow(&doc.entities[id].name);
        self.play.samples += 1;
        let tick = self.play.history.map_or(self.play.samples, |history| {
            u32::try_from(history.tick).unwrap_or(u32::MAX)
        });
        let (_, rotation, position) =
            world_of(doc, id, &self.play.live.local).to_scale_angle_translation();
        self.play.trails.live.push(Pose {
            tick,
            position,
            rotation,
        });
    }

    /// The entity whose paths are on show.
    pub(super) fn followed(&self) -> Option<usize> {
        let name = self.play.trails.entity();
        self.document
            .as_ref()?
            .entities
            .iter()
            .position(|node| node.name == name)
    }

    /// The movement numbers of `id`: what its scripts start with, then its prefab, then itself.
    pub(super) fn tunables(&self, id: usize) -> Tunables {
        let mut out = Tunables::default();
        let Some(doc) = &self.document else {
            return out;
        };
        let Some(node) = doc.entities.get(id) else {
            return out;
        };
        let take = |out: &mut Tunables, doc: &Document, index: usize| {
            let node = &doc.entities[index];
            for component in &node.components {
                let schema = self
                    .scripts
                    .iter()
                    .filter(|(script, _)| script.name == component.kind);
                for (script, _) in schema {
                    for field in &script.fields {
                        out.take(&field.name, &field.value);
                    }
                }
                for field in &component.fields {
                    if let Some(raw) = field_value(&component.fields, &doc.source, &[&field.name]) {
                        out.take(&field.name, raw);
                    }
                }
            }
            for field in &node.fields {
                if let Some(raw) = field_value(&node.fields, &doc.source, &[&field.name]) {
                    out.take(&field.name, raw);
                }
            }
        };
        if let Some(base) = node.base.as_deref() {
            let mut kept = self.play.base_tunables.borrow_mut();
            if kept.as_ref().is_none_or(|(known, _)| known != base) {
                let mut from = Tunables::default();
                if let Some(root) = self.project.as_deref()
                    && let Ok(path) = prefabs::locate(root, base)
                    && let Ok(prefab) = Document::load(&path)
                    && !prefab.entities.is_empty()
                {
                    take(&mut from, &prefab, 0);
                }
                *kept = Some((base.to_owned(), from));
            }
            out = kept.as_ref().map_or(out, |(_, from)| *from);
        }
        take(&mut out, doc, id);
        out
    }

    /// Where the selection would jump, while the game stands still or does not run.
    pub(super) fn predicted_arc(&self) -> Option<[Vec2; ARC]> {
        if self.running && !self.paused {
            return None;
        }
        let id = self.selected()?;
        let tunables = self.tunables(id);
        if !tunables.jumps() {
            return None;
        }
        let doc = self.document.as_ref()?;
        let origin = if self.running {
            world_of(doc, id, &self.play.live.local).translation
        } else {
            doc.world(id).translation
        };
        Some(tunables.arc(origin))
    }

    /// The bar of the timeline at the foot of the view.
    pub(super) fn paint_timeline(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) {
        let Some(history) = self.play.history else {
            return;
        };
        if !self.running || history.newest <= history.oldest || view.width < 280.0 {
            return;
        }
        let t = ctx.theme;
        let bar = Rect::new(view.x + 78.0, view.bottom() - 19.0, view.width - 204.0, 6.0);
        let at = (history.tick.saturating_sub(history.oldest)) as f32
            / (history.newest - history.oldest) as f32;
        let at = at.clamp(0.0, 1.0);
        ctx.canvas.rounded_rect(bar.expand(4.0), 7.0, t.filled());
        // Thin as far as only some of the ticks can be shown.
        let thin = history.share_of_whole_ticks();
        for (end, color) in [(1.0, t.field()), (at, t.accent)] {
            let middle = end.min(thin);
            for (from, to, height) in [(0.0, middle, 2.0), (middle, end, bar.height)] {
                if to > from {
                    let part = Rect::new(bar.x + bar.width * from, bar.center().y - height * 0.5, bar.width * (to - from), height);
                    ctx.canvas.rounded_rect(part, height * 0.5, color);
                }
            }
        }
        if !self.play.note.is_empty() {
            let full = format!("{} {FEW_TICKS}", self.play.note);
            let wide = |text: &str| ctx.font.measure(text, 11.0).x + 16.0;
            let text = if wide(&full) <= view.width - 24.0 { &full } else { &self.play.note };
            let place = Rect::new(bar.x - 8.0, bar.y - 32.0, wide(text), 20.0);
            let place = Rect { x: place.x.min(view.right() - 12.0 - place.width).max(view.x + 12.0), ..place };
            ctx.canvas.rounded_rect(place, 5.0, t.filled());
            ctx.canvas.text(ctx.font, text, Vec2::new(place.x + 8.0, place.y + 3.5), 11.0, t.warning());
        }
        ctx.canvas.circle(
            Vec2::new(bar.x + bar.width * at, bar.center().y),
            6.0,
            t.accent,
        );
        // Pressing the line there goes to it. Loading one starts a new history.
        for (place, _) in self.play.state_marks() {
            let x = bar.x + bar.width * place;
            ctx.canvas.rounded_rect(Rect::new(x - 1.5, bar.y - 5.0, 3.0, bar.height + 10.0), 1.5, t.success);
        }
        label(
            ctx.canvas,
            ctx.font,
            &self.play.tick_text,
            bar.right() + 12.0,
            bar.y - 5.0,
            t.text,
        );
        hits.push(Region::new(
            bar.expand(7.0),
            Hit::Timeline,
            if thin > 0.0 {
                "Drag to rewind the game including its variables. Green: snapshot. Thin line: about one tick per second available."
            } else {
                "Drag to rewind the game including its variables. Green: snapshot."
            },
        ));
    }

    /// A press on the timeline goes there, and on with the pointer.
    pub(super) fn press_timeline(&mut self, point: Vec2, ctx: &mut EventCtx) {
        let area = self.hits.borrow().iter().rfind(|region| region.hit == Hit::Timeline).map(|region| region.area);
        let Some(area) = area else { return };
        self.drag = Some(Drag::Timeline { area });
        self.scrub_timeline(point.x, area);
        self.ask_rewind(ctx);
    }

    /// Goes to the tick under `x` on the timeline whose hit area is `area`.
    pub(super) fn scrub_timeline(&mut self, x: f32, area: Rect) {
        let Some(mut history) = self.play.history else {
            return;
        };
        let bar = area.expand(-7.0);
        let at = ((x - bar.x) / bar.width.max(1.0)).clamp(0.0, 1.0);
        let span = history.newest.saturating_sub(history.oldest);
        let tick = history.oldest + (f64::from(at) * span as f64).round() as u64;
        if tick == history.tick {
            return;
        }
        history.tick = tick;
        self.play.set_history(history);
        self.play.trails.rewind(tick);
        self.play.rewind = Some(tick);
    }

    /// Sends the tick the timeline asked for, and holds the game there.
    pub(super) fn ask_rewind(&mut self, ctx: &mut EventCtx) {
        let Some(tick) = self.play.rewind.take() else {
            return;
        };
        if !self.paused {
            self.paused = true;
            ctx.emit(Action::Custom("engine:pause".into()));
        }
        ctx.emit(Action::Custom(format!("engine:rewind:{tick}")));
    }

    /// The timeline asked from elsewhere, as by the debugger's ribbon.
    pub(crate) fn rewound_to(&mut self, tick: u64) {
        self.is_behind = true;
        if let Some(mut history) = self.play.history {
            history.tick = tick.clamp(history.oldest, history.newest.max(history.oldest));
            self.play.set_history(history);
        }
        self.play.trails.rewind(tick);
    }

    /// The script, and the place in it, that moves `id`.
    fn movement_source(&self, id: usize) -> Option<(PathBuf, (usize, usize))> {
        let (path, header) = self.entity_behaviour(id)?.clone();
        let source = std::fs::read_to_string(&path).ok()?;
        let ran = |line: usize| {
            self.play
                .heat
                .iter()
                .any(|(script, heat)| heat.line == line && heat.count > 0 && path.ends_with(script))
        };
        let place = movement_line(&source, header.0, ran).unwrap_or(header);
        Some((path, place))
    }

    /// `Alt` and a click: selects the entity and opens the line that moves it. A running game is
    /// asked which line last did; see [`Self::picked`].
    pub(super) fn jump_to_code(&mut self, point: Vec2, view: Rect, ctx: &mut EventCtx) {
        if self.running {
            let world = self.viewport.to_world(view, point);
            self.pending_pick = Some((view, point));
            if !self.paused {
                self.paused = true;
                ctx.emit(Action::Custom("engine:pause".into()));
            }
            ctx.emit(Action::Custom(format!(
                "engine:pick:{}:{}",
                world.x, world.y
            )));
            return;
        }
        self.jump_to_scene_entity(point, view, ctx);
    }

    /// The same for the scene as written, with no game to ask.
    fn jump_to_scene_entity(&mut self, point: Vec2, view: Rect, ctx: &mut EventCtx) {
        let Some(doc) = &self.document else {
            return;
        };
        let Some(id) = self
            .viewport
            .pick_live(view, doc, point, self.live_transforms())
        else {
            return;
        };
        self.select(Some(id));
        self.reveal(id);
        if self.open_movement_of(id) {
            // The host drains what is to be opened on its next frame.
            ctx.emit(Action::Custom("engine:jump".into()));
        }
    }

    fn open_movement_of(&mut self, id: usize) -> bool {
        match self.movement_source(id) {
            Some((path, place)) => {
                self.files_to_open.push((path, Some(place)));
                true
            }
            None => {
                self.push_console(
                    "No script of this entity found in the workspace".into(),
                    false,
                );
                false
            }
        }
    }

    /// The game's answer to an `Alt` click: the line that last moved what is there. The guess from
    /// the scripts' text serves when the game knows of no line, or did not answer.
    pub(crate) fn picked(&mut self, picked: Picked) {
        let Some((view, point)) = self.pending_pick.take() else {
            return;
        };
        let Some(doc) = &self.document else {
            return;
        };
        let known = picked.scene_path.as_deref().and_then(|place| {
            (0..doc.entities.len()).find(|&entity| pipeline::path(doc, entity).join("/") == place)
        });
        let id = known.or_else(|| {
            self.viewport
                .pick_live(view, doc, point, self.live_transforms())
        });
        if let Some(id) = id {
            self.select(Some(id));
            self.reveal(id);
        }
        match (picked.writer, self.project.as_deref(), id) {
            (Some((script, line)), Some(root), _) => {
                let place = Some((line.saturating_sub(1), 0));
                self.files_to_open.push((root.join(script), place));
            }
            (_, _, Some(id)) => {
                self.open_movement_of(id);
            }
            _ => {}
        }
    }

    /// The followed entity, by the place in the scene the game knows it by.
    pub(crate) fn followed_place(&self) -> Option<String> {
        let id = self.followed()?;
        let doc = self.document.as_ref()?;
        Some(pipeline::path(doc, id).join("/"))
    }

    /// The path a replay of the recorded inputs takes takes the place of the run before.
    pub(crate) fn show_replay(&mut self, poses: &[(u32, Vec2, f32)]) {
        self.play.trails.ghost.clear();
        for &(tick, position, rotation) in poses {
            self.play.trails.ghost.push(Pose {
                tick,
                position,
                rotation,
            });
        }
    }

    /// Whether a drag is changing a number that bends the arc.
    pub(super) fn tuning(&self) -> bool {
        let property = match &self.drag {
            Some(Drag::Scrub { property, .. } | Drag::Range { property, .. }) => property,
            _ => return false,
        };
        let mut probe = Tunables::default();
        probe.take(&property.key, "1");
        probe != Tunables::default()
    }
}

/// A number that shapes a jump among `edits`, as a replay takes it: the entity's place in the
/// scene, the component, the field and the value.
pub(crate) fn movement_override(edits: &[BridgeMessage]) -> Option<(String, &str, &str, f64)> {
    edits.iter().find_map(|edit| {
        let BridgeMessage::SetComponent {
            entity,
            component,
            fields,
        } = edit
        else {
            return None;
        };
        fields.lines().find_map(|line| {
            let (field, value) = line.split_once(':')?;
            let mut probe = Tunables::default();
            probe.take(field, value);
            (probe != Tunables::default()).then_some(())?;
            let value = value.trim().parse().ok()?;
            Some((entity.join("/"), component.as_str(), field.trim(), value))
        })
    })
}

#[cfg(test)]
mod override_tests {
    use super::{BridgeMessage, movement_override};

    #[test]
    fn the_ejected_game_shows_what_the_view_shows() {
        let area = glam::Vec2::new(960.0, 540.0);
        // No stated view: a unit a pixel.
        assert!((super::game_zoom(area, 2.0, None) - 0.5).abs() < 1e-6);
        // A 480x270 view shows 480x270 units at zoom 1, just what 960x540 holds at 2 pixels a unit.
        let game = Some(glam::Vec2::new(480.0, 270.0));
        assert!((super::game_zoom(area, 2.0, game) - 1.0).abs() < 1e-6);
        // A taller view still shows the whole of Hex's height.
        let tall = glam::Vec2::new(480.0, 540.0);
        assert!((super::game_zoom(tall, 1.0, game) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn a_dragged_jump_number_becomes_a_replay_override() {
        let edit = |fields: &str| BridgeMessage::SetComponent {
            entity: vec!["Level".into(), "Hero".into()],
            component: "controller".into(),
            fields: fields.into(),
        };
        let edits = [edit("colour: red"), edit("jump_speed: 420")];
        let found =
            movement_override(&edits).map(|(a, b, c, d)| (a, b.to_owned(), c.to_owned(), d));
        assert_eq!(
            found,
            Some((
                "Level/Hero".to_owned(),
                "controller".to_owned(),
                "jump_speed".to_owned(),
                420.0
            ))
        );
        assert!(movement_override(&[edit("colour: red")]).is_none());
    }
}

/// Hex's edits go to a real game in this process, and its world comes back into Hex's 3D view.
#[cfg(test)]
mod solid_tests {
    use std::path::Path;

    use horizon::assets2d::{EntityLayer, Registry, SceneSpec};
    use horizon::bridge::MemoryLink;
    use horizon::components3d::{Material3D, OmniLight3D, PrototypeBlock3D};
    use horizon::scene::{EntityId, Spatial, World};
    use horizon::{EngineConfig, GameEngine, LocalBridge, Scene, SceneContext};

    use super::super::world3d::DocumentWorld3D;
    use super::*;

    const SCENE: &str = r#"scene 3d
entity Hall {
  entity Lift {
    position: (1, 0, 2),
    PrototypeBlock3D block { shape: box, size: (1, 1, 1) },
    Material3D paint { roughness: 0.8 },
    Material3D trim { slot: "Trim", metallic: 1 },
  },
}
entity Lamp { position: (0, 3, 0), OmniLight3D light { range: 6 } }
"#;

    struct Level;
    impl Scene for Level {
        fn initialize(&mut self, ctx: &mut SceneContext<'_>) {
            let report = SceneSpec::parse(SCENE).unwrap().apply(ctx.world, &Registry::standard());
            assert!(report.is_clean(), "{report:?}");
        }
    }

    struct Session {
        engine: GameEngine,
        link: MemoryLink,
        poses: LivePoses,
        told: Document,
    }

    impl Session {
        fn new() -> Self {
            let (game, link) = MemoryLink::pair();
            let mut engine = GameEngine::new(EngineConfig::new("test", 640, 360));
            engine.start(Level);
            let mut registry = Registry::standard();
            registry.set_layers(["ground", "actors"].map(String::from));
            let bridge = LocalBridge::new(game).with_authoring().with_registry(move |work| work(&registry));
            engine.resources.insert(bridge);
            engine.pump_local_bridge().unwrap();
            let told = Document::parse("Level.scene.hor".into(), SCENE.into()).unwrap();
            let mut session = Self { engine, link, poses: LivePoses::default(), told };
            session.tell_places();
            session
        }

        /// What the player answers when Hex asks for its entities.
        fn tell_places(&mut self) {
            let world = self.engine.scenes.world().unwrap();
            let place = |id: EntityId| {
                let names = std::iter::successors(Some(id), |id| world.parent_of(*id).flatten());
                let mut names: Vec<_> = names.map(|id| world.entity(id).unwrap().name.as_str()).collect();
                names.reverse();
                ((u64::from(id.generation()) << 32) | id.index() as u64, Some(names.join("/")))
            };
            self.poses.set_places(world.iter().map(|(id, _)| place(id)).collect());
        }

        fn world(&mut self) -> &mut World {
            self.engine.scenes.world_mut().unwrap()
        }

        /// What Hex does in a tick: the edits go out, and the game is asked how it stands.
        fn tick(&mut self, document: &Document) {
            for edit in pipeline::live_edits(&self.told, document, &|_, _, _| None) {
                self.link.send(&edit).unwrap();
            }
            self.told = document.clone();
            self.link.send(&BridgeMessage::GetRuntimeChanges).unwrap();
            self.engine.pump_local_bridge().unwrap();
            match self.link.try_read_message().unwrap() {
                Some(BridgeMessage::RuntimeChanges { changes }) => self.poses.apply_solid(&changes),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn an_entity_that_a_debugger_stopped_in_is_selected_once() {
        let document = Document::parse("Level.scene.hor".into(), SCENE.into()).unwrap();
        let lamp = document.entities.iter().position(|node| node.name == "Lamp").unwrap();
        let place = pipeline::path(&document, lamp).join("/");
        let mut play = PlayState::default();
        play.stop_in(7);
        assert_eq!(play.take_stopped(&document), None, "the game has yet to say who that is");
        play.live.set_places(vec![(7, Some(place)), (8, None)]);
        assert_eq!(play.take_stopped(&document), Some(lamp));
        // A step further is the same one, and whoever selected something else keeps it.
        play.stop_in(7);
        assert_eq!(play.take_stopped(&document), None);
        // One that the game made has no place in the scene.
        play.stop_in(8);
        assert_eq!(play.take_stopped(&document), None);
        play.stop_in(7);
        assert_eq!(play.take_stopped(&document), Some(lamp));
    }

    #[test]
    fn edits_reach_a_running_3d_game_and_its_places_come_back() {
        let mut session = Session::new();
        let mut document = session.told.clone();
        session.tick(&document);
        assert!(session.poses.solid.is_empty(), "nothing has moved yet");

        let lift = document.entities.iter().position(|node| node.name == "Lift").unwrap();
        document.write_field(lift, None, "position", "(4, 0, 2)".into()).unwrap();
        document.write_field(lift, Some(0), "size", "(2, 1, 1)".into()).unwrap();
        document.write_field(lift, Some(2), "metallic", "0.25".into()).unwrap();
        document.write_field(lift + 1, Some(0), "range", "9".into()).unwrap();
        session.tick(&document);
        let world = session.world();
        let [lift_id, lamp_id] = ["Lift", "Lamp"].map(|name| world.find(name).unwrap());
        assert_eq!(world.world_matrix(lift_id).unwrap().translation.x, 4.0);
        assert_eq!(world.get::<PrototypeBlock3D>(lift_id).unwrap().size, Vec3::new(2.0, 1.0, 1.0));
        assert_eq!(world.get::<OmniLight3D>(lamp_id).unwrap().range, 9.0);
        let metallic: Vec<_> = world.entity(lift_id).unwrap().components::<Material3D>().map(|m| m.metallic).collect();
        assert_eq!(metallic[1], 0.25);
        assert_ne!(metallic[0], 0.25);

        // The game moves it on, and the view of the scene goes along.
        let up = Transform3D { position: Vec3::new(4.0, 7.0, 2.0), ..Transform3D::default() };
        world.set_spatial(lift_id, Spatial::D3(up));
        session.tick(&document);
        let mut view = DocumentWorld3D::new(Path::new("."));
        view.read(&document);
        view.follow(&session.poses.solid, None);
        let shown = view.world.world_matrix(view.id_of(lift).unwrap()).unwrap();
        assert_eq!(shown.translation.to_array(), [4.0, 7.0, 2.0]);

        // A rewind to before the edit shows where it was then, and one to what the scene says lets go of it.
        for (x, shown) in [(1.0, 1.0), (4.0, 4.0)] {
            let then = Transform3D { position: Vec3::new(x, 0.0, 2.0), ..Transform3D::default() };
            session.world().set_spatial(lift_id, Spatial::D3(then));
            session.tick(&document);
            view.follow(&session.poses.solid, None);
            assert_eq!(view.world.world_matrix(view.id_of(lift).unwrap()).unwrap().translation.x, shown);
        }
        assert!(session.poses.solid.is_empty());
    }

    #[test]
    fn hair_changes_while_the_game_runs() {
        use horizon::components3d::Hair3D;
        let mut session = Session::new();
        let mut document = session.told.clone();
        let lift = document.entities.iter().position(|node| node.name == "Lift").unwrap();
        document.add_component_with_fields(lift, "Hair3D", &[("groom", "\"models/figure.groom\"")]).unwrap();
        session.tick(&document);
        let hair = |session: &mut Session| {
            let world = session.world();
            let id = world.find("Lift").unwrap();
            world.get::<Hair3D>(id).unwrap().clone()
        };
        let usual = hair(&mut session);
        assert_eq!((usual.length, usual.tail.length), (1.0, 1.0));
        let at = document.entities[lift].components.iter().position(|component| component.kind == "Hair3D").unwrap();
        for (field, value) in [("wave", "0.6"), ("tip_thickness", "0.1"), ("fringe.density", "1.5"), ("tail.length", "0.4")] {
            document.write_field(lift, Some(at), field, value.into()).unwrap();
            session.tick(&document);
        }
        let now = hair(&mut session);
        assert_eq!((now.wave, now.tip_thickness, now.fringe.density, now.tail.length), (0.6, 0.1, 1.5, 0.4));
        assert_eq!((now.groom, now.fringe.length), (usual.groom.clone(), 1.0));
        for field in ["wave", "tip_thickness", "fringe.density", "tail.length"] {
            document.reset_field(lift, Some(at), field).unwrap();
            session.tick(&document);
        }
        assert_eq!(hair(&mut session), usual);
    }

    #[test]
    fn what_comes_and_goes_in_the_scene_does_so_in_the_running_game() {
        let mut session = Session::new();
        let before = session.told.clone();
        let text = SCENE
            .replace(
                "  entity Lift {",
                "  entity Shelf {\n    position: (5, 0, 0),\n    entity Cup { position: (0, 1, 0), PrototypeBlock3D block { shape: cylinder } },\n  },\n  entity Lift {\n    enabled: false,\n    layer: actors,",
            )
            .replace("    Material3D paint { roughness: 0.8 },\n", "")
            .replace("entity Lamp {", "entity Lantern {");
        let after = Document::parse("Level.scene.hor".into(), text).unwrap();
        session.tick(&after);
        let world = session.world();
        let metals = |world: &World| -> Vec<f32> {
            let lift = world.find("Lift").unwrap();
            world.entity(lift).unwrap().components::<Material3D>().map(|material| material.metallic).collect()
        };
        let cup = world.find("Cup").expect("it came with the shelf");
        assert_eq!(world.world_matrix(cup).unwrap().translation.to_array(), [5.0, 1.0, 0.0]);
        assert!(world.get::<PrototypeBlock3D>(cup).is_some());
        let lift = world.find("Lift").unwrap();
        assert!(!world.entity(lift).unwrap().enabled);
        assert_eq!(world.get::<EntityLayer>(lift), Some(&EntityLayer(2)));
        assert_eq!(metals(world), [1.0]);
        assert!(world.find("Lamp").is_none());
        assert!(world.get::<OmniLight3D>(world.find("Lantern").unwrap()).is_some());
        session.tell_places();
        session.tick(&after);
        assert!(session.poses.solid.is_empty(), "the scene says all of it, so the game has changed nothing");

        session.tick(&before);
        let world = session.world();
        assert!(world.find("Shelf").is_none() && world.find("Cup").is_none() && world.find("Lantern").is_none());
        assert!(world.entity(world.find("Lift").unwrap()).unwrap().enabled);
        assert_eq!(metals(world), [0.0, 1.0]);

        // What the game takes away or hides itself is gone from the view of the scene too, and comes back with a rewind.
        session.tell_places();
        let world = session.world();
        let [lift, lamp] = ["Lift", "Lamp"].map(|name| world.find(name).unwrap());
        world.set_entity_enabled(lift, false);
        world.destroy(lamp);
        session.tell_places();
        session.tick(&before);
        let mut view = DocumentWorld3D::new(Path::new("."));
        view.read(&before);
        let seen = |view: &DocumentWorld3D| {
            ["Lift", "Lamp"].map(|name| view.world.hierarchy_enabled(view.world.find(name).unwrap()))
        };
        assert_eq!(seen(&view), [true, true]);
        view.follow(&session.poses.solid, None);
        assert_eq!(seen(&view), [false, false]);
        session.world().set_entity_enabled(lift, true);
        session.tick(&before);
        view.follow(&session.poses.solid, None);
        assert_eq!(seen(&view), [true, false]);
        view.follow(&BTreeMap::new(), None);
        assert_eq!(seen(&view), [true, true]);
    }
}
