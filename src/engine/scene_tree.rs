use std::sync::LazyLock;

use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

use glam::Vec2;
use horizon::ui::EmptyState;
use horizon_core::Rect;
use horizon_ui::Paint;
use horizon_ui::motion::ScrollEase;

use super::document::{Document, Entity, field_value, is_place};
use super::inspector::{TAGS, tags_in};
use super::thumbs::{self, Thumb, ThumbCache};
use super::{Hint, Hit, Region, icon, label, pill};

static NO_ENTITIES: LazyLock<EmptyState> = LazyLock::new(|| {
    EmptyState::new(
        "symbol-class",
        "No entities",
        "Drag an asset into the view to add one.",
    )
});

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
        label: Rc<str>,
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
const SIGNS: &[(&str, &str, &str)] = &[
    ("Camera3D", "device-camera-video", "▱"),
    ("Camera2D", "device-camera", "▱"),
    ("DirectionalLight3D", "color-mode", "☼"),
    ("Environment3D", "cloud", "☁"),
    ("Weather", "cloud", "☂"),
    ("Water3D", "beaker", "≈"),
    ("River3D", "beaker", "≈"),
    ("Path3D", "git-commit", "~"),
    ("OmniLight3D", "lightbulb", "✦"),
    ("SpotLight3D", "lightbulb", "✦"),
    ("Light2D", "lightbulb", "✦"),
    ("LightProbeVolume3D", "sparkle", "✧"),
    ("ReflectionProbe3D", "mirror", "✧"),
    ("CharacterBody3D", "person", "◎"),
    ("CharacterBody2D", "symbol-class", "◎"),
    ("PlantField3D", "graph", "≋"),
    ("ParticleEmitter3D", "sparkle", "⁂"),
    ("Mesh3D", "ruby", "◆"),
    ("PrototypeBlock3D", "symbol-method", "■"),
    ("Sprite2D", "file-media", "▣"),
    ("SpriteRenderer", "file-media", "▣"),
    ("Tilemap2D", "layout", "▤"),
    ("CanvasLayer", "layers", "▱"),
    ("AudioSource3D", "unmute", "♫"),
    ("AudioSource2D", "unmute", "♫"),
    ("AudioListener3D", "mic", "♫"),
    ("Footsteps3D", "unmute", "♫"),
    ("FootstepSound3D", "unmute", "♫"),
    ("RigidBody3D", "symbol-class", "◎"),
    ("RigidBody2D", "symbol-class", "◎"),
    ("SpringArm3D", "link", "◇"),
    ("Joint3D", "link", "◇"),
    ("Ragdoll3D", "person", "◎"),
    ("BoneAttachment3D", "plug", "◇"),
    ("Collider3D", "shield", "▢"),
];

/// Whether a copy of a prefab says something else than the prefab. Where it stands, its name and its lock are its own anyway.
fn differs(node: &Entity) -> bool {
    node.base.is_some() && (!node.components.is_empty() || node.fields.iter().any(|field| !is_place(&field.name)))
}

/// The icon for a row, and what stands for it without the font of icons.
fn sign(node: &Entity, is_parent: bool) -> (&'static str, &'static str) {
    if node.base.is_some() {
        return ("package", "◇");
    }
    let has = |wanted: &str| node.components.iter().any(|part| part.kind.rsplit('.').next() == Some(wanted));
    match SIGNS.iter().find(|(kind, _, _)| has(kind)) {
        Some((_, glyph, fallback)) => (glyph, fallback),
        // Only there to hold the others together.
        None if is_parent && node.components.is_empty() => ("folder", "▸"),
        None => ("symbol-object", "◇"),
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
}

impl SceneTree {
    pub fn list(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + 69.0,
            bounds.width,
            (bounds.height - 69.0).max(0.0),
        )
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
                field_value(&node.fields, &doc.source, &[TAGS])
                    .is_some_and(|v| tags_in(v).iter().any(|one| one.to_lowercase() == tag))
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
                    label: format!("{title} ({run})").into(),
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
            let top = found as f32 * ROW;
            self.ease.stop();
            // Not `clamp`: a list lower than one row would have the bounds the wrong way round.
            self.offset = self.offset.max(top + ROW - height).min(top).max(0.0);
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
        (count as f32 * ROW - Self::list(bounds).height).max(0.0)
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

    pub fn paint(
        &self,
        ctx: &mut Paint<'_>,
        bounds: Rect,
        doc: Option<&Document>,
        // What each entity of `doc` shows, by its index: a prefab or a picture.
        pictures: &[Option<Rc<Path>>],
        thumbs: &ThumbCache,
        selected: Option<usize>,
        // Others that are chosen with it.
        also: &[usize],
        playing: bool,
        drag: Option<Vec2>,
        // Where an asset is dragged over the tree, to become a child of the row under it.
        drop: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        ctx.canvas.fill_rect(bounds, t.surface);
        // As wide as their words, which a larger font makes longer than any fixed width.
        let switch = ["Local", "Remote"].map(|text| (ctx.font.measure(text, 13.0).x + 16.0).max(51.0).ceil());
        label(
            ctx.canvas,
            ctx.font,
            if playing && bounds.width < 130.0 + switch.iter().sum::<f32>() {
                "Tree"
            } else {
                "Scene Tree"
            },
            bounds.x + 12.0,
            bounds.y + 9.0,
            t.text,
        );
        let add = Rect::new(bounds.right() - 32.0, bounds.y + 3.0, 28.0, 27.0);
        pill(ctx, add, "+", false);
        hits.push(Region::new(add, Hit::AddEntity, "Create entity"));
        if playing {
            let mut right = add.x - 6.0;
            for remote in [true, false] {
                let width = switch[usize::from(remote)];
                let area = Rect::new(right - width, add.y, width, add.height);
                right = area.x - 2.0;
                pill(
                    ctx,
                    area,
                    if remote { "Remote" } else { "Local" },
                    self.remote == remote,
                );
                hits.push(Region::new(
                    area,
                    Hit::Remote(remote),
                    if remote {
                        "Remote scene"
                    } else {
                        "Local scene"
                    },
                ));
            }
        }
        let filter = Rect::new(bounds.x + 8.0, bounds.y + 36.0, bounds.width - 16.0, 27.0);
        ctx.canvas.rounded_rect(filter, 5.0, t.sunken());
        ctx.canvas.clipped(filter, |canvas| {
            label(
                canvas,
                ctx.font,
                if self.filter.is_empty() {
                    "Filter entities"
                } else {
                    &self.filter
                },
                filter.x + 7.0,
                filter.y + 5.0,
                if self.filter.is_empty() {
                    t.readable_muted()
                } else {
                    t.text
                },
            )
        });
        hits.push(Region::new(
            filter,
            Hit::FilterTree,
            "Filter by name, t:Component or tag:value",
        ));
        if self.remote && playing {
            let list = Self::list(bounds);
            let offset = self.offset.min(self.max_scroll(None, bounds));
            ctx.canvas.clipped(list, |canvas| {
                if self.remote_rows.is_empty() {
                    label(
                        canvas,
                        ctx.font,
                        "Waiting for the game",
                        bounds.x + 10.0,
                        bounds.y + 78.0,
                        t.readable_muted(),
                    );
                }
                let filter = self.filter.to_lowercase();
                for (row, (depth, name, enabled)) in self
                    .remote_rows
                    .iter()
                    .filter(|(_, name, _)| {
                        filter.is_empty() || name.to_lowercase().contains(&filter)
                    })
                    .enumerate()
                {
                    let y = list.y + row as f32 * ROW - offset;
                    if y > list.bottom() {
                        break;
                    }
                    if y + ROW < list.y {
                        continue;
                    }
                    label(
                        canvas,
                        ctx.font,
                        name,
                        list.x + 10.0 + (*depth as f32 * 14.0).min(list.width * 0.45),
                        y + 4.0,
                        if *enabled { t.text } else { t.readable_muted() },
                    );
                }
            });
            return;
        }
        let Some(doc) = doc else { return };
        let list = Self::list(bounds);
        let rows = self.rows(doc);
        if rows.is_empty() && self.filter.is_empty() {
            NO_ENTITIES.paint_at(ctx.canvas, ctx.font, t, list, false, ctx.scale);
        }
        let offset = self
            .offset
            .min((rows.len() as f32 * ROW - list.height).max(0.0));
        ctx.canvas.clipped(list, |canvas| {
            for (ordinal, entry) in rows.iter().enumerate().skip((offset / ROW) as usize) {
                let row = Rect::new(
                    list.x + 4.0,
                    list.y + ROW * ordinal as f32 - offset,
                    list.width - 8.0,
                    ROW,
                );
                if row.y >= list.bottom() {
                    break;
                }
                if drop.is_some_and(|point| row.contains(point) && list.contains(point)) {
                    canvas.rounded_rect(row, 4.0, t.accent.with_alpha(0.18));
                    canvas.stroke_rect(row, 4.0, 1.0, t.accent);
                }
                let (id, depth, name) = match entry {
                    Row::Entity { id, depth, name } => (*id, *depth, name),
                    Row::Group {
                        key,
                        depth,
                        label: title,
                        members,
                        open,
                    } => {
                        if !*open && selected.is_some_and(|id| members.contains(&id)) {
                            canvas.stroke_rect(row, 4.0, 1.0, t.accent.with_alpha(0.45));
                        }
                        let x = row.x + 5.0 + (*depth as f32 * 14.0).min(row.width * 0.32);
                        icon(
                            canvas,
                            ctx.font,
                            Rect::new(x, row.y, 16.0, ROW),
                            if *open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            if *open { "⌄" } else { "›" },
                            t.readable_muted(),
                        );
                        icon(
                            canvas,
                            ctx.font,
                            Rect::new(x + 16.0, row.y, 20.0, ROW),
                            "folder",
                            "▸",
                            t.readable_muted(),
                        );
                        let bounds =
                            Rect::new(x + 38.0, row.y, (row.right() - x - 42.0).max(0.0), ROW);
                        canvas.clipped(bounds, |canvas| {
                            label(canvas, ctx.font, title, bounds.x, row.y + 4.0, t.text)
                        });
                        if let Some(r) = row.intersection(list) {
                            hits.push(Region::new(r, Hit::Group(*key), Rc::clone(title)));
                        }
                        continue;
                    }
                };
                let node = &doc.entities[id];
                let active = selected == Some(id) || also.contains(&id);
                if active || self.hovered == Some(id) {
                    let color = if active {
                        t.accent.with_alpha(if t.is_dark() { 0.22 } else { 0.15 })
                    } else {
                        t.hover.with_alpha(self.glow)
                    };
                    canvas.rounded_rect(row, 4.0, color);
                    if active {
                        canvas.stroke_rect(row, 4.0, 1.0, t.accent.with_alpha(0.45));
                    }
                }
                if let Some(point) = drag.filter(|p| row.contains(*p)) {
                    let y = if point.y < row.y + 5.0 {
                        row.y
                    } else {
                        row.bottom() - 1.0
                    };
                    canvas.fill_rect(Rect::new(row.x, y, row.width, 1.0), t.accent);
                }
                let x = row.x + 5.0 + (depth as f32 * 14.0).min(row.width * 0.32);
                let expand = Rect::new(x, row.y, 16.0, ROW);
                if doc
                    .entities
                    .get(id + 1)
                    .is_some_and(|child| child.parent == Some(id))
                {
                    icon(
                        canvas,
                        ctx.font,
                        expand,
                        if self.collapsed.contains(&id) {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        if self.collapsed.contains(&id) {
                            "›"
                        } else {
                            "⌄"
                        },
                        t.readable_muted(),
                    );
                    if let Some(r) = expand.intersection(list) {
                        hits.push(Region::new(r, Hit::Fold(id), "Expand or collapse children"));
                    }
                }
                let is_parent = doc.entities.get(id + 1).is_some_and(|child| child.parent == Some(id));
                let (glyph, fallback) = sign(node, is_parent);
                let picture = pictures.get(id).and_then(Option::as_deref);
                match picture.map(|path| (path, thumbs.of(path))) {
                    Some((path, thumb @ Thumb::Ready(_))) => thumbs::paint(
                        canvas,
                        t,
                        ctx.font,
                        Rect::new(x + 18.0, row.center().y - 8.0, 16.0, 16.0),
                        &thumb,
                        path,
                        true,
                        1.0,
                    ),
                    _ => icon(
                        canvas,
                        ctx.font,
                        Rect::new(x + 16.0, row.y, 20.0, ROW),
                        glyph,
                        fallback,
                        t.readable_muted(),
                    ),
                }
                let eye = Rect::new(row.right() - 42.0, row.y, 20.0, ROW);
                let lock = Rect::new(row.right() - 21.0, row.y, 20.0, ROW);
                let ink = if node.visible(&doc.source) {
                    t.text
                } else {
                    t.readable_muted()
                };
                let name_bounds = Rect::new(x + 38.0, row.y, (eye.x - x - 42.0).max(0.0), ROW);
                canvas.clipped(name_bounds, |canvas| {
                    label(
                        canvas,
                        ctx.font,
                        &node.name,
                        name_bounds.x,
                        row.y + 4.0,
                        ink,
                    )
                });
                if differs(node) {
                    canvas.circle(Vec2::new(eye.x - 3.0, row.center().y), 2.5, t.accent);
                }
                icon(
                    canvas,
                    ctx.font,
                    eye,
                    if node.visible(&doc.source) {
                        "eye"
                    } else {
                        "eye-closed"
                    },
                    if node.visible(&doc.source) {
                        "◉"
                    } else {
                        "○"
                    },
                    ink,
                );
                icon(
                    canvas,
                    ctx.font,
                    lock,
                    if node.locked(&doc.source) {
                        "lock"
                    } else {
                        "unlock"
                    },
                    if node.locked(&doc.source) {
                        "▣"
                    } else {
                        "□"
                    },
                    t.readable_muted(),
                );
                // Row hits are added before its trailing controls so the controls win.
                if let Some(r) = Rect::new(expand.right(), row.y, row.right() - expand.right(), ROW)
                    .intersection(list)
                {
                    // The whole name is only worth a hint where the row cuts it off.
                    let is_cut = ctx.font.measure(name, 13.0).x > name_bounds.width;
                    hits.push(Region::new(r, Hit::Entity(id), if is_cut { Hint::Kept(Rc::clone(name)) } else { Hint::Static("") }));
                }
                if let Some(r) = eye.intersection(list) {
                    hits.push(Region::new(r, Hit::Visibility(id), "Toggle visibility"));
                }
                if let Some(r) = lock.intersection(list) {
                    hits.push(Region::new(r, Hit::Lock(id), "Toggle selection lock"));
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
    fn every_kind_has_a_sign_of_its_own() {
        for (kind, glyph, _) in SIGNS {
            assert!(crate::theme::Theme::codicon(glyph).is_some(), "{kind} has no icon {glyph}");
        }
        let source = "scene 3d\nentity Yard {\n    entity Wall {\n        PrototypeBlock3D block {},\n    },\n}\n\
            entity Lantern {\n    PrototypeBlock3D case {},\n    OmniLight3D light {},\n}\n\
            entity Spot {\n}\nentity Coin: prefabs.coin {\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let signs: Vec<_> = (0..document.entities.len())
            .map(|id| {
                let is_parent = document.entities.get(id + 1).is_some_and(|child| child.parent == Some(id));
                (&*document.entities[id].name, sign(&document.entities[id], is_parent).0)
            })
            .collect();
        let wanted =
            [("Yard", "folder"), ("Wall", "symbol-method"), ("Lantern", "lightbulb"), ("Spot", "symbol-object"), ("Coin", "package")];
        assert_eq!(signs, wanted);
    }
}
