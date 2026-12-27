use std::sync::LazyLock;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

use glam::Vec2;
use horizon::ui::EmptyState;
use horizon_core::{Color, Rect};
use horizon_ui::Paint;
use horizon_ui::motion::ScrollEase;

use super::document::{Document, Entity, is_place};
use super::tags;
use super::thumbs::{self, Thumb, ThumbCache};
use super::{Hint, Hit, Region};
use crate::look::parts::{self, Face, Weight};
use crate::look::{Density, Icon, Look, OFF, State, height, icon, line, space, text};

static NO_ENTITIES: LazyLock<EmptyState> = LazyLock::new(|| {
    EmptyState::new(
        "symbol-class",
        "No entities",
        "Drag an asset into the view to add one.",
    )
});

/// What the wheel counts by in all panes of the workspace. A row of the tree is as high as the theme says.
pub(super) const ROW: f32 = 24.0;
/// Siblings whose names differ only in a trailing number fold into one row from this many.
const GROUP: usize = 4;

enum Row {
    Entity {
        id: usize,
        depth: usize,
        name: Rc<str>,
    },
    /// A run of numbered siblings, such as `RoadStrip0` to `RoadStrip95`.
    Group {
        key: u64,
        depth: usize,
        name: Rc<str>,
        members: Rc<[usize]>,
        open: bool,
    },
}

/// The rows as last listed, with what they were listed from.
struct Rows {
    revision: u64,
    filter: String,
    collapsed: u64,
    expanded: u64,
    rows: Rc<[Row]>,
}

/// What an entity is, by the first of these components it has. A lamp in its case is a lamp, and a player with a hull a
/// player.
const SIGNS: &[(&str, Icon)] = &[
    ("Camera3D", Icon::Camera),
    ("Camera2D", Icon::Camera),
    ("DirectionalLight3D", Icon::Sun),
    ("Environment3D", Icon::Sky),
    ("EnvironmentVolume3D", Icon::Cloud),
    ("Water3D", Icon::Water),
    ("River3D", Icon::Water),
    ("Path3D", Icon::Path),
    ("OmniLight3D", Icon::Light),
    ("SpotLight3D", Icon::Light),
    ("Light2D", Icon::Light),
    ("LightProbeVolume3D", Icon::Probe),
    ("ReflectionProbe3D", Icon::Probe),
    ("CharacterBody3D", Icon::Person),
    ("CharacterBody2D", Icon::Person),
    ("PlantField3D", Icon::Plants),
    ("ParticleEmitter3D", Icon::Particles),
    ("Mesh3D", Icon::Mesh),
    ("Terrain3D", Icon::Terrain),
    ("PrototypeBlock3D", Icon::Block),
    ("Sprite2D", Icon::Sprite),
    ("SpriteRenderer", Icon::Sprite),
    ("Tilemap2D", Icon::Layout),
    ("CanvasLayer", Icon::Layers),
    ("AudioSource3D", Icon::Sound),
    ("AudioSource2D", Icon::Sound),
    ("AudioListener3D", Icon::Sound),
    ("Footsteps3D", Icon::Sound),
    ("FootstepSound3D", Icon::Sound),
    ("RigidBody3D", Icon::Body),
    ("RigidBody2D", Icon::Body),
    ("SpringArm3D", Icon::Joint),
    ("Joint3D", Icon::Joint),
    ("Ragdoll3D", Icon::Person),
    ("BoneAttachment3D", Icon::Joint),
    ("Collider3D", Icon::Collider),
];

/// Whether a copy of a prefab says something else than the prefab. Where it stands, its name and its lock are its own anyway.
fn differs(node: &Entity) -> bool {
    node.base.is_some() && (!node.components.is_empty() || node.fields.iter().any(|field| !is_place(&field.name)))
}

/// The icon of a kind of component, for one that says what an entity is.
pub(super) fn sign_of_kind(kind: &str) -> Option<Icon> {
    SIGNS.iter().find(|(own, _)| *own == kind).map(|(_, icon)| *icon)
}

/// The component that says what an entity is.
pub(super) fn main_kind(node: &Entity) -> Option<&str> {
    let own = |wanted: &str| node.components.iter().map(|part| &*part.kind).find(|kind| kind.rsplit('.').next() == Some(wanted));
    SIGNS.iter().find_map(|(kind, _)| own(kind)).or_else(|| node.components.first().map(|part| &*part.kind))
}

/// The icon of an entity, in the tree and at the head of the Inspector.
pub(super) fn sign(node: &Entity, is_parent: bool) -> Icon {
    if node.base.is_some() {
        return Icon::Prefab;
    }
    let has = |wanted: &str| node.components.iter().any(|part| part.kind.rsplit('.').next() == Some(wanted));
    match SIGNS.iter().find(|(kind, _)| has(kind)) {
        Some((_, icon)) => *icon,
        // Only there to hold the others together.
        None if is_parent && node.components.is_empty() => Icon::Group,
        None => Icon::Entity,
    }
}

/// The name without its trailing number, for a name that has one.
fn numbered(name: &str) -> Option<&str> {
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (prefix.len() < name.len() && !prefix.is_empty()).then_some(prefix)
}

/// What stays the same for a group while the text is edited.
fn group_key(doc: &Document, parent: Option<usize>, prefix: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    parent
        .map(|parent| doc.entities[parent].name.as_str())
        .hash(&mut hasher);
    prefix.hash(&mut hasher);
    hasher.finish()
}

/// A number for a set that does not depend on the order it is walked in.
fn fingerprint<T: Hash>(set: &HashSet<T>) -> u64 {
    set.iter().fold(set.len() as u64, |sum, item| {
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        sum.wrapping_add(hasher.finish())
    })
}

#[derive(Default)]
pub(super) struct SceneTree {
    pub filter: String,
    pub collapsed: HashSet<usize>,
    /// The groups that are open.
    pub expanded: HashSet<u64>,
    listed: RefCell<Option<Rows>>,
    pub offset: f32,
    pub ease: ScrollEase,
    pub remote: bool,
    pub remote_rows: Vec<(usize, String, bool)>,
    hovered: Option<usize>,
    glow: f32,
    /// How high a row was when it was painted last.
    row: Cell<Option<f32>>,
}

/// What the tree shows besides itself.
pub(super) struct Shown<'a> {
    pub doc: Option<&'a Document>,
    /// The picture of each entity of `doc` that has one, by its index.
    pub pictures: &'a [Option<Rc<Path>>],
    pub thumbs: &'a ThumbCache,
    pub selected: Option<usize>,
    /// Others that are chosen with it.
    pub also: &'a [usize],
    pub playing: bool,
    /// The search is being typed.
    pub searching: bool,
    pub pointer: Option<Vec2>,
    pub drag: Option<Vec2>,
    /// Where an asset is dragged over the tree, to become a child of the row under it.
    pub drop: Option<Vec2>,
}

impl SceneTree {
    pub fn list(bounds: Rect) -> Rect {
        let head = height::HEAD + space::HAIR;
        Rect::new(bounds.x, bounds.y + head, bounds.width, (bounds.height - head).max(0.0))
    }

    fn row(&self) -> f32 {
        self.row.get().unwrap_or(Density::Comfortable.row() - line::THIN)
    }

    fn matching(&self, doc: &Document, id: usize) -> bool {
        let node = &doc.entities[id];
        self.filter.split_whitespace().all(|word| {
            let word = word.to_lowercase();
            if let Some(kind) = word.strip_prefix("t:") {
                node.components
                    .iter()
                    .any(|c| c.kind.to_lowercase().contains(kind))
                    || node
                        .base
                        .as_ref()
                        .is_some_and(|b| b.to_lowercase().contains(kind))
            } else if let Some(tag) = word.strip_prefix("tag:") {
                tags::of(node, &doc.source).any(|one| one.to_lowercase() == tag)
            } else {
                node.name.to_lowercase().contains(&word)
            }
        })
    }

    /// The rows to show, listed again only when the text, the filter or a fold changed.
    fn rows(&self, doc: &Document) -> Rc<[Row]> {
        let collapsed = fingerprint(&self.collapsed);
        let expanded = fingerprint(&self.expanded);
        if let Some(listed) = self.listed.borrow().as_ref()
            && listed.revision == doc.revision()
            && listed.filter == self.filter
            && listed.collapsed == collapsed
            && listed.expanded == expanded
        {
            return Rc::clone(&listed.rows);
        }
        let rows: Rc<[Row]> = self.list_rows(doc).into();
        *self.listed.borrow_mut() = Some(Rows {
            revision: doc.revision(),
            filter: self.filter.clone(),
            collapsed,
            expanded,
            rows: Rc::clone(&rows),
        });
        rows
    }

    fn list_rows(&self, doc: &Document) -> Vec<Row> {
        // A search lists every match by itself, so that none hides in a group.
        if !self.filter.trim().is_empty() {
            let mut shown = vec![false; doc.entities.len()];
            for id in (0..doc.entities.len()).rev() {
                if shown[id] || self.matching(doc, id) {
                    shown[id] = true;
                    if let Some(parent) = doc.entities[id].parent {
                        shown[parent] = true;
                    }
                }
            }
            return shown
                .iter()
                .enumerate()
                .filter(|(_, shown)| **shown)
                .map(|(id, _)| Row::Entity {
                    id,
                    depth: doc.depth(id),
                    name: doc.entities[id].name.as_str().into(),
                })
                .collect();
        }
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); doc.entities.len()];
        let mut roots = Vec::new();
        for (id, entity) in doc.entities.iter().enumerate() {
            match entity.parent {
                Some(parent) => children[parent].push(id),
                None => roots.push(id),
            }
        }
        let mut rows = Vec::new();
        self.list_siblings(doc, &children, None, &roots, 0, &mut rows);
        rows
    }

    fn list_siblings(
        &self,
        doc: &Document,
        children: &[Vec<usize>],
        parent: Option<usize>,
        siblings: &[usize],
        depth: usize,
        rows: &mut Vec<Row>,
    ) {
        let mut at = 0;
        while at < siblings.len() {
            let prefix = numbered(&doc.entities[siblings[at]].name);
            let run = prefix.map_or(1, |prefix| {
                siblings[at..]
                    .iter()
                    .take_while(|&&id| numbered(&doc.entities[id].name) == Some(prefix))
                    .count()
            });
            let members = &siblings[at..at + run];
            at += run;
            let (mut inner, mut open) = (depth, true);
            if run >= GROUP
                && let Some(prefix) = prefix
            {
                let key = group_key(doc, parent, prefix);
                open = self.expanded.contains(&key);
                inner += 1;
                let title = prefix.trim_end_matches(['_', '-', ' ', '.']);
                rows.push(Row::Group {
                    key,
                    depth,
                    name: title.into(),
                    members: members.into(),
                    open,
                });
            }
            if !open {
                continue;
            }
            for &id in members {
                rows.push(Row::Entity {
                    id,
                    depth: inner,
                    name: doc.entities[id].name.as_str().into(),
                });
                if !self.collapsed.contains(&id) {
                    self.list_siblings(doc, children, Some(id), &children[id], inner + 1, rows);
                }
            }
        }
    }

    /// The entity the members of the group `key` are children of.
    pub fn group_parent(&self, doc: &Document, key: u64) -> Option<usize> {
        self.rows(doc).iter().find_map(|row| match row {
            Row::Group {
                key: found,
                members,
                ..
            } if *found == key => doc.entities[*members.first()?].parent,
            _ => None,
        })
    }

    /// Opens what hides `id` and scrolls it into a list `height` high.
    pub fn reveal(&mut self, doc: &Document, id: usize, height: f32) {
        let mut current = Some(id);
        while let Some(index) = current.filter(|&index| index < doc.entities.len()) {
            let node = &doc.entities[index];
            if let Some(prefix) = numbered(&node.name) {
                self.expanded.insert(group_key(doc, node.parent, prefix));
            }
            if let Some(parent) = node.parent {
                self.collapsed.remove(&parent);
            }
            current = node.parent;
        }
        let rows = self.rows(doc);
        let found = rows
            .iter()
            .position(|row| matches!(row, Row::Entity { id: at, .. } if *at == id));
        if let Some(found) = found {
            let row = self.row();
            let top = found as f32 * row;
            self.ease.stop();
            // Not `clamp`: a list lower than one row would have the bounds the wrong way round.
            self.offset = self.offset.max(top + row - height).min(top).max(0.0);
        }
    }

    pub fn max_scroll(&self, doc: Option<&Document>, bounds: Rect) -> f32 {
        let count = if self.remote {
            let filter = self.filter.to_lowercase();
            self.remote_rows
                .iter()
                .filter(|(_, name, _)| filter.is_empty() || name.to_lowercase().contains(&filter))
                .count()
        } else {
            doc.map_or(0, |doc| self.rows(doc).len())
        };
        (count as f32 * self.row() - Self::list(bounds).height).max(0.0)
    }

    pub fn tick(&mut self, hovered: Option<usize>, dt: f32) -> bool {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.glow = 0.0;
        }
        if hovered.is_none() || self.glow >= 1.0 {
            return false;
        }
        self.glow += (1.0 - self.glow) * (1.0 - (-18.0 * dt.max(0.0)).exp());
        if self.glow > 0.99 {
            self.glow = 1.0;
        }
        true
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, bounds: Rect, shown: &Shown<'_>, hits: &mut Vec<Region>) {
        self.row.set(Some(ctx.theme.rows().list));
        ctx.canvas.fill_rect(bounds, ctx.theme.panel());
        self.paint_head(ctx, bounds, shown, hits);
        let list = Self::list(bounds);
        match shown.doc {
            _ if self.remote && shown.playing => self.paint_remote(ctx, bounds, list),
            Some(doc) => self.paint_rows(ctx, list, doc, shown, hits),
            None => {}
        }
    }

    /// The title, or the search in its place while there is one.
    fn paint_head(&self, ctx: &mut Paint<'_>, bounds: Rect, shown: &Shown<'_>, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        let head = Rect::new(bounds.x, bounds.y, bounds.width, height::HEAD);
        let button = |right: f32| Rect::new(right - height::BUTTON, head.center().y - height::BUTTON * 0.5, height::BUTTON, height::BUTTON);
        let over = |area: Rect| State::over(shown.pointer.is_some_and(|point| area.contains(point)));
        let add = button(head.right() - space::NEAR);
        parts::button(ctx.canvas, ctx.font, t, add, Face::icon(Icon::Add), Weight::Plain, over(add));
        hits.push(Region::new(add, Hit::AddEntity, "Add an entity"));
        const FILTER: &str = "Search by name, t:Component or tag:value";
        if shown.searching || !self.filter.is_empty() {
            let field = Rect::new(head.x + space::INNER, add.y + line::THIN, add.x - head.x - space::INNER - space::TIGHT, height::BUTTON - line::MARK);
            parts::field(ctx.canvas, t, field, true, over(field));
            let find = Rect::new(field.x + space::NEAR, field.y, icon::USUAL, field.height);
            parts::sign(ctx.canvas, find, Icon::Search, icon::USUAL, t.quiet());
            let close = Rect::new(field.right() - field.height, field.y, field.height, field.height);
            let room = Rect::new(find.right() + space::NEAR, field.y, (close.x - find.right() - space::NEAR).max(0.0), field.height);
            parts::word(ctx.canvas, ctx.font, room, &self.filter, text::NAME, t.ink());
            hits.push(Region::new(Rect::new(field.x, field.y, close.x - field.x, field.height), Hit::FilterTree, FILTER));
            let ink = if over(close) == State::Over { t.ink() } else { t.quiet() };
            parts::sign(ctx.canvas, close, Icon::Close, icon::USUAL, ink);
            hits.push(Region::new(close, Hit::EndTreeSearch, "End the search"));
            return;
        }
        let find = button(add.x);
        parts::button(ctx.canvas, ctx.font, t, find, Face::icon(Icon::Search), Weight::Plain, over(find));
        hits.push(Region::new(find, Hit::FilterTree, FILTER));
        let mut right = find.x - space::TIGHT;
        if shown.playing {
            let choices = [
                (true, "Remote", "The entities of the running game"),
                (false, "Local", "The entities of the scene file"),
            ];
            for (remote, name, hint) in choices {
                let wide = parts::button_width(ctx.font, Face::text(name), Weight::Plain);
                let area = Rect::new(right - wide, head.center().y - height::CHIP * 0.5, wide, height::CHIP);
                right = area.x - space::HAIR;
                let weight = if self.remote == remote { Weight::Chosen } else { Weight::Plain };
                parts::button(ctx.canvas, ctx.font, t, area, Face::text(name), weight, over(area));
                hits.push(Region::new(area, Hit::Remote(remote), hint));
            }
        }
        let title = Rect::new(head.x + space::EDGE, head.y, (right - head.x - space::EDGE).max(0.0), head.height);
        // Without room for all of it the title says nothing that the rows don't.
        if parts::bold().measure("Scene Tree", text::NAME).x <= title.width {
            parts::word(ctx.canvas, parts::bold(), title, "Scene Tree", text::NAME, t.ink());
        }
    }

    /// What the running game has, which nothing can be done with from here.
    fn paint_remote(&self, ctx: &mut Paint<'_>, bounds: Rect, list: Rect) {
        let (t, high) = (ctx.theme, self.row());
        let offset = self.offset.min(self.max_scroll(None, bounds));
        let filter = self.filter.to_lowercase();
        ctx.canvas.clipped(list, |canvas| {
            if self.remote_rows.is_empty() {
                let area = Rect::new(list.x + space::EDGE, list.y, (list.width - space::EDGE * 2.0).max(0.0), high);
                parts::word(canvas, ctx.font, area, "Waiting for the game", text::NAME, t.quiet());
            }
            let rows = self.remote_rows.iter().filter(|(_, name, _)| filter.is_empty() || name.to_lowercase().contains(&filter));
            for (at, (depth, name, enabled)) in rows.enumerate().skip((offset / high) as usize) {
                let y = list.y + at as f32 * high - offset;
                if y > list.bottom() {
                    break;
                }
                let x = list.x + space::EDGE + (*depth as f32 * space::STEP).min(list.width * 0.45);
                let area = Rect::new(x, y, (list.right() - space::EDGE - x).max(0.0), high);
                parts::word(canvas, ctx.font, area, name, text::NAME, if *enabled { t.ink() } else { t.quiet() });
            }
        });
    }

    fn paint_rows(&self, ctx: &mut Paint<'_>, list: Rect, doc: &Document, shown: &Shown<'_>, hits: &mut Vec<Region>) {
        let (t, font, high) = (ctx.theme, ctx.font, self.row());
        let rows = self.rows(doc);
        if rows.is_empty() && self.filter.is_empty() {
            NO_ENTITIES.paint_at(ctx.canvas, font, t, list, false, ctx.scale);
        }
        let offset = self.offset.min((rows.len() as f32 * high - list.height).max(0.0));
        let is_chosen = |id: usize| shown.selected == Some(id) || shown.also.contains(&id);
        ctx.canvas.clipped(list, |canvas| {
            for (at, entry) in rows.iter().enumerate().skip((offset / high) as usize) {
                let row = Rect::new(list.x + space::NEAR, list.y + high * at as f32 - offset, list.width - space::NEAR * 2.0, high);
                if row.y >= list.bottom() {
                    break;
                }
                let (Row::Entity { depth, .. } | Row::Group { depth, .. }) = entry;
                let x = row.x + space::INNER + (*depth as f32 * space::STEP).min(row.width * 0.32);
                let arrow = Rect::new(x, row.y, icon::ARROW, high);
                let picture = Rect::new(arrow.right() + space::INNER, row.y, icon::USUAL, high);
                let name_at = picture.right() + space::INNER;
                if shown.drop.is_some_and(|point| row.contains(point) && list.contains(point)) {
                    parts::row(canvas, t, row, true, 1.0);
                    canvas.stroke_rect(row, crate::look::corner::FIELD, line::THIN, t.ring());
                }
                let (id, name) = match entry {
                    Row::Entity { id, name, .. } => (*id, name),
                    Row::Group { key, name, members, open, .. } => {
                        // The name of a closed one says that something in it is chosen.
                        let holds = !*open && members.iter().any(|id| is_chosen(*id));
                        let ink = if holds { t.chosen_ink() } else { t.ink() };
                        parts::fold(canvas, t, arrow, *open);
                        parts::sign(canvas, picture, Icon::Group, icon::USUAL, if holds { ink } else { t.quiet() });
                        let room = Rect::new(name_at, row.y, (row.right() - space::INNER - name_at).max(0.0), high);
                        let end = parts::word(canvas, font, room, name, text::NAME, ink) + space::INNER;
                        let room = Rect::new(end, row.y, (room.right() - end).max(0.0), high);
                        parts::word(canvas, font, room, &members.len().to_string(), text::NAME, t.quiet());
                        if let Some(area) = row.intersection(list) {
                            hits.push(Region::new(area, Hit::Group(*key), Rc::clone(name)));
                        }
                        continue;
                    }
                };
                let node = &doc.entities[id];
                let (is_chosen, is_over) = (is_chosen(id), self.hovered == Some(id));
                let (is_seen, is_locked) = (node.visible(&doc.source), node.locked(&doc.source));
                parts::row(canvas, t, row, is_chosen, if is_over { self.glow } else { 0.0 });
                if let Some(point) = shown.drag.filter(|point| row.contains(*point)) {
                    let y = if point.y < row.y + space::TIGHT { row.y } else { row.bottom() - line::MARK };
                    canvas.fill_rect(Rect::new(row.x, y, row.width, line::MARK), t.ring());
                }
                let is_parent = doc.entities.get(id + 1).is_some_and(|child| child.parent == Some(id));
                if is_parent {
                    parts::fold(canvas, t, arrow, !self.collapsed.contains(&id));
                }
                let far = |ink: Color| if is_seen { ink } else { ink.with_alpha(ink.a * OFF) };
                let thumb = shown.pictures.get(id).and_then(Option::as_deref).filter(|_| node.base.is_none());
                match thumb.map(|path| (path, shown.thumbs.of(path))) {
                    Some((path, thumb @ Thumb::Ready(_))) => {
                        let area = Rect::new(picture.x, row.center().y - icon::USUAL * 0.5, icon::USUAL, icon::USUAL);
                        thumbs::paint(canvas, t, font, area, &thumb, path, true, if is_seen { 1.0 } else { OFF });
                    }
                    _ => {
                        let ink = if is_chosen { t.chosen_ink() } else { t.quiet() };
                        parts::sign(canvas, picture, sign(node, is_parent), icon::USUAL, far(ink));
                    }
                }
                let lock = Rect::new(row.right() - space::TIGHT - space::APART, row.y, space::APART, high);
                let eye = Rect::new(lock.x - space::APART, row.y, space::APART, high);
                // Only where somebody looks, or where the state isn't the usual one.
                let is_near = is_chosen || is_over;
                let (shows_eye, shows_lock) = (is_near || !is_seen, is_near || is_locked);
                let quiet = if is_chosen { t.chosen_ink() } else { t.quiet() };
                if shows_eye {
                    parts::sign(canvas, eye, if is_seen { Icon::Eye } else { Icon::EyeOff }, icon::USUAL, quiet);
                }
                if shows_lock {
                    parts::sign(canvas, lock, Icon::Lock, icon::USUAL, quiet.with_alpha(quiet.a * if is_locked { 1.0 } else { OFF }));
                }
                let end = if shows_eye { eye.x } else if shows_lock { lock.x } else { row.right() - space::INNER };
                let marks = if differs(node) { space::INNER } else { 0.0 };
                let room = Rect::new(name_at, row.y, (end - name_at - marks).max(0.0), high);
                let ink = if is_chosen { t.chosen_ink() } else { t.ink() };
                let after = parts::word(canvas, font, room, name, text::NAME, far(ink));
                if marks > 0.0 {
                    parts::dot(canvas, t, Vec2::new(after + space::NEAR, row.center().y));
                }
                if is_parent && let Some(area) = arrow.expand(space::TIGHT).intersection(row).and_then(|area| area.intersection(list)) {
                    hits.push(Region::new(area, Hit::Fold(id), "Show or hide its children"));
                }
                // A row is added before its trailing controls so that the controls win.
                if let Some(area) = Rect::new(picture.x - space::TIGHT, row.y, row.right() - picture.x + space::TIGHT, high).intersection(list) {
                    // The whole name is only worth a hint where the row cuts it off.
                    let is_cut = font.measure(name, text::NAME).x > room.width;
                    hits.push(Region::new(area, Hit::Entity(id), if is_cut { Hint::Kept(Rc::clone(name)) } else { Hint::Static("") }));
                }
                if let Some(area) = eye.intersection(list) {
                    hits.push(Region::new(area, Hit::Visibility(id), if is_seen { "Hide" } else { "Show" }));
                }
                if let Some(area) = lock.intersection(list) {
                    let hint = if is_locked { "Unlock" } else { "Lock, so that a click in the view doesn't choose it" };
                    hits.push(Region::new(area, Hit::Lock(id), hint));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_marked_only_when_it_says_something_else_than_its_prefab() {
        let source = "scene 3d\nentity Moved: prefabs.coin {\n    position: (1, 2, 3),\n    locked: true,\n}\n\
            entity Turned: prefabs.coin {\n    position: (1, 2, 3),\n    rotation: (0, 90, 0),\n}\n\
            entity Bigger: prefabs.coin {\n    zone.radius: 2,\n}\nentity Plain {\n    scale: (2, 2, 2),\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let marked: Vec<_> = document.entities.iter().map(differs).collect();
        assert_eq!(marked, [false, true, true, false]);
    }

    #[test]
    fn the_filter_finds_an_entity_by_each_of_its_tags() {
        let source = "scene 3d\nentity Hero {\n    tags: [player, Night],\n}\nentity Coin {\n    tags: [pickup],\n}\nentity Night {\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        for (filter, wanted) in [("tag:player", vec!["Hero"]), ("tag:night", vec!["Hero"]), ("tag:pickup", vec!["Coin"]), ("tag:play", vec![])] {
            let tree = SceneTree { filter: filter.into(), ..Default::default() };
            let found: Vec<_> = (0..document.entities.len()).filter(|&id| tree.matching(&document, id)).map(|id| &*document.entities[id].name).collect();
            assert_eq!(found, wanted, "{filter}");
        }
    }

    #[test]
    fn an_entity_shows_what_it_is() {
        let source = "scene 3d\nentity Yard {\n    entity Wall {\n        PrototypeBlock3D block {},\n    },\n}\n\
            entity Lantern {\n    PrototypeBlock3D case {},\n    OmniLight3D light {},\n}\n\
            entity Spot {\n}\nentity Coin: prefabs.coin {\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let signs: Vec<_> = (0..document.entities.len())
            .map(|id| {
                let is_parent = document.entities.get(id + 1).is_some_and(|child| child.parent == Some(id));
                (&*document.entities[id].name, sign(&document.entities[id], is_parent))
            })
            .collect();
        let wanted =
            [("Yard", Icon::Group), ("Wall", Icon::Block), ("Lantern", Icon::Light), ("Spot", Icon::Entity), ("Coin", Icon::Prefab)];
        assert_eq!(signs, wanted);
    }
}
