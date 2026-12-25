//! Prefab references, and what an entity looks like once its prefabs are merged into it. The
//! viewport, the inspector, the prefab commands and the thumbnails all resolve them here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::{Affine2, Vec2};
use horizon_core::Color;

use super::document::{Document, Field, angle, field_value, number, pivot_of, unquote, vector};

/// How many prefabs deep a `base` chain or a nest of prefab children is followed.
pub(super) const MAX_PREFAB_DEPTH: usize = 8;
/// What a camera shows that doesn't say how much.
const CAMERA_SIZE: Vec2 = Vec2::new(1280.0, 720.0);
/// The most sprites a prefab's children add to one entity.
const MAX_CHILDREN: usize = 64;

/// Gives the document a `base` names, or none.
pub(super) type Load<'a> = dyn FnMut(&str) -> Option<Rc<Document>> + 'a;

/// Effective rendering properties of an entity after merging `.prefab.hor` inheritance and
/// dotted overrides such as `sprite.tint`.
#[derive(Default)]
pub(super) struct Look {
    pub asset_path: Option<String>,
    pub size: Option<Vec2>,
    pub pivot: Vec2,
    pub flip_x: bool,
    pub flip_y: bool,
    pub tiled: bool,
    pub tint: Color,
    /// What its sprite is drawn with, else what the entity is in.
    pub layer: Option<String>,
    pub z_order: i32,
    sorting_layer: Option<String>,
    order_in_layer: f32,
    z_offset: f32,
    pub has_sprite_comp: bool,
    pub has_tilemap: bool,
    pub has_camera: bool,
    pub camera_size: Vec2,
    /// Each with the name of its component.
    pub lights: Vec<(String, Light)>,
    pub has_particle: bool,
    pub colliders: Vec<Collider>,
    /// The sprites of the prefab's child entities, back to front.
    pub children: Vec<Child>,
}

/// A light as the game takes it. How its entity is scaled doesn't change how far it shines.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Light {
    pub kind: String,
    pub offset: Vec2,
    pub radius: f32,
    /// Where a spot light points, in radians from the right against the clock, and how wide it opens.
    pub direction: f32,
    pub aperture: f32,
}

impl Default for Light {
    fn default() -> Self {
        use std::f32::consts::FRAC_PI_2;
        Self { kind: "point".into(), offset: Vec2::ZERO, radius: 128.0, direction: -FRAC_PI_2, aperture: FRAC_PI_2 }
    }
}

/// A shape of the physics or of a fight, by the name of its component.
#[derive(Clone, Debug)]
pub(super) struct Collider {
    name: String,
    /// Its component, without the `2D`.
    pub kind: String,
    pub size: Vec2,
    pub offset: Vec2,
}

/// A sprite of a child entity of a prefab, placed relative to the entity that instances it.
pub(super) struct Child {
    /// From the child's space to the instance's, in the Y-up world, its own flip included.
    pub world: Affine2,
    pub size: Option<Vec2>,
    /// The size of its transform, for one with neither a size nor a readable picture.
    pub plain_size: Vec2,
    pub pivot: Vec2,
    pub asset: String,
    pub tiled: bool,
    pub tint: Color,
    pub layer: Option<String>,
    pub z_order: i32,
}

/// The rectangle a sprite covers is this big: its written size, else the size of its picture,
/// else that of its transform.
pub(super) fn sprite_size(
    size: Option<Vec2>,
    picture: Option<Vec2>,
    plain: Vec2,
) -> Vec2 {
    match size {
        Some(size) if size != Vec2::ONE => size.abs().max(Vec2::ONE),
        _ => picture
            .filter(|size| size.cmpgt(Vec2::ZERO).all())
            .unwrap_or_else(|| size.unwrap_or(plain).abs().max(Vec2::ONE)),
    }
}

/// The directory the references of the document at `doc` start from: the nearest project at or
/// above it that is inside `workspace`, else `workspace` itself.
pub(super) fn base_dir(workspace: Option<&Path>, doc: &Path) -> Option<PathBuf> {
    let mut current = doc.parent();
    while let Some(dir) = current {
        if workspace.is_some_and(|workspace| !dir.starts_with(workspace)) {
            break;
        }
        if dir.join("project.hor").is_file() || dir.join("prefabs").is_dir() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    workspace.map(Path::to_path_buf)
}

/// The prefab `base` names under `root`, written as a path (`prefabs/x.prefab.hor`), a dotted
/// name (`prefabs.x`) or a bare name (`x`). The result is a file inside `root`, expressed under
/// `root` as it was given, so that it is the same path the file list has.
pub(super) fn locate(root: &Path, base: &str) -> Result<PathBuf, String> {
    let clean = unquote(base).trim().to_owned();
    if clean.is_empty() {
        return Err("The prefab reference is empty".into());
    }
    let canon_root = root.canonicalize().map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    if clean.ends_with(".prefab.hor") {
        candidates.push(root.join(&clean));
    } else if clean.contains('/') || clean.contains('\\') {
        candidates.push(root.join(format!("{clean}.prefab.hor")));
        candidates.push(root.join(&clean));
    } else {
        candidates.push(root.join(format!("{}.prefab.hor", clean.replace('.', "/"))));
        candidates.push(root.join("prefabs").join(format!("{clean}.prefab.hor")));
    }
    let mut outside = false;
    for candidate in candidates {
        let Ok(canon) = candidate.canonicalize() else {
            continue;
        };
        if !canon.is_file() {
            continue;
        }
        match canon.strip_prefix(&canon_root) {
            Ok(inside) => return Ok(root.join(inside)),
            Err(_) => outside = true,
        }
    }
    Err(if outside {
        "The prefab is outside the workspace".into()
    } else {
        format!("There is no prefab '{clean}'")
    })
}

/// Where the picture `file` is, if it is under `root`, which is canonical.
pub(super) fn find_image(root: Option<&Path>, file: &str) -> Option<PathBuf> {
    let root = root?;
    let path = root.join(file).canonicalize().ok()?;
    path.starts_with(root).then_some(path)
}

fn parse_bool_field(raw: &str) -> Option<bool> {
    raw.trim().parse().ok()
}

/// A colour as a scene file writes it: `0xRRGGBB`, `#RRGGBB`, or either with alpha.
pub(super) fn parse_tint(raw: &str) -> Option<Color> {
    let trimmed = raw.trim().trim_matches('"');
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .or_else(|| trimmed.strip_prefix('#'))?;
    let val = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(Color::rgb8(
            ((val >> 16) & 0xFF) as u8,
            ((val >> 8) & 0xFF) as u8,
            (val & 0xFF) as u8,
        )),
        8 => Some(Color::rgba8(
            ((val >> 24) & 0xFF) as u8,
            ((val >> 16) & 0xFF) as u8,
            ((val >> 8) & 0xFF) as u8,
            (val & 0xFF) as u8,
        )),
        _ => None,
    }
}

pub(super) fn default_layer_rank(layer: &str) -> i32 {
    match layer.trim().to_ascii_lowercase().as_str() {
        "sky" | "background" | "backdrop" => -20,
        "scenery" | "parallax" => -10,
        "floor" | "ground" | "road" | "track" | "world" => 0,
        "walls" | "blocks" | "props" | "triggers" => 10,
        "pickups" | "projectiles" | "traffic" | "actors" | "entities" | "enemy" | "enemies" => 20,
        "player" | "player_car" => 30,
        "fx" | "foreground" | "particles" => 40,
        "ui" | "hud" => 50,
        // A layer can also be its number.
        number => number.parse().unwrap_or(0),
    }
}

/// Parses `layers: [sky, scenery, road, ...]` from `project.hor`.
pub(super) fn parse_project_layers(source: &str) -> HashMap<String, i32> {
    let mut map = HashMap::new();
    let Some(idx) = source.find("layers") else {
        return map;
    };
    let rest = &source[idx + 6..];
    let Some(open) = rest.find('[') else {
        return map;
    };
    let after = &rest[open + 1..];
    let Some(close) = after.find(']') else {
        return map;
    };
    for (rank, raw) in after[..close].split(',').enumerate() {
        let name = unquote(raw).trim().to_ascii_lowercase();
        if !name.is_empty() {
            map.insert(name, rank as i32);
        }
    }
    map
}

/// Writes what a file says of a sprite over what `out` already has. `value` is what it has for a field.
fn apply_sprite<'a>(out: &mut Look, value: impl Fn(&str) -> Option<&'a str>) {
    if let Some(asset) = value("asset") {
        out.asset_path = Some(unquote(asset));
    }
    for (key, on) in [("tiled", &mut out.tiled), ("flip_x", &mut out.flip_x), ("flip_y", &mut out.flip_y)] {
        if let Some(now) = value(key).and_then(parse_bool_field) {
            *on = now;
        }
    }
    if let Some(tint) = value("tint").and_then(parse_tint) {
        out.tint = tint;
    }
    if let Some(layer) = value("sorting_layer") {
        out.sorting_layer = Some(unquote(layer).trim().to_owned());
    }
    if let Some(order) = value("order_in_layer").and_then(number) {
        out.order_in_layer = order;
    }
}

/// Writes what entity `idx` of `d` says of its looks over what `out` already has. `parts` are the kinds and names of the
/// components there are so far.
fn apply_layer(out: &mut Look, d: &Document, idx: usize, parts: &mut Vec<(String, String)>) {
    let node = &d.entities[idx];
    let own = |key: &str| field_value(&node.fields, &d.source, &[key]);
    if let Some(pivot) = own("origin").and_then(pivot_of) {
        out.pivot = pivot;
    }
    if let Some(layer) = own("layer") {
        out.layer = Some(unquote(layer).trim().to_owned());
    }
    if let Some(offset) = own("z_offset").and_then(number) {
        out.z_offset = offset;
    }
    if let Some(size) = own("size").and_then(vector) {
        out.size = Some(size);
    }
    // What a copy takes away is gone before it adds something of its own.
    for name in node.removed_names() {
        take_away(out, parts, name);
    }
    for c in &node.components {
        if !parts.iter().any(|(_, name)| *name == c.name) {
            parts.push((c.kind.clone(), c.name.clone()));
        }
        apply_component(out, &c.kind, &c.name, |key| field_value(&c.fields, &d.source, &[key]));
    }
    // `glow.radius` of a copy is over what its prefab says of the light.
    for (kind, name) in parts.iter() {
        let is_said = |field: &Field| field.name.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with('.'));
        if node.fields.iter().any(is_said) {
            apply_component(out, kind, name, |key| own(&format!("{name}.{key}")));
        }
    }
}

/// Takes the component `name` away, with all that `out` has of it.
fn take_away(out: &mut Look, parts: &mut Vec<(String, String)>, name: &str) {
    let Some(at) = parts.iter().position(|(_, part)| part == name) else { return };
    match parts.remove(at).0.as_str() {
        "Tilemap2D" => out.has_tilemap = false,
        "Camera2D" => (out.has_camera, out.camera_size) = (false, CAMERA_SIZE),
        "Light2D" => out.lights.retain(|(light, _)| light != name),
        "ParticleEmitter2D" => out.has_particle = false,
        "Sprite2D" => {
            (out.has_sprite_comp, out.asset_path, out.tint) = (false, None, Color::WHITE);
            (out.tiled, out.flip_x, out.flip_y) = (false, false, false);
            (out.sorting_layer, out.order_in_layer) = (None, 0.0);
        }
        _ => out.colliders.retain(|collider| collider.name != name),
    }
}

/// Writes the values of a component over what `out` already has of it.
fn apply_component<'a>(out: &mut Look, kind: &str, name: &str, value: impl Fn(&str) -> Option<&'a str>) {
    match kind {
        "Sprite2D" => {
            out.has_sprite_comp = true;
            apply_sprite(out, value);
        }
        "Tilemap2D" => out.has_tilemap = true,
        "Camera2D" => {
            out.has_camera = true;
            if let Some(size) = value("viewport").and_then(vector) {
                out.camera_size = size;
            }
        }
        "Light2D" => {
            let at = out.lights.iter().position(|(light, _)| light == name).unwrap_or_else(|| {
                out.lights.push((name.to_owned(), Light::default()));
                out.lights.len() - 1
            });
            let light = &mut out.lights[at].1;
            if let Some(kind) = value("type") {
                light.kind = kind.trim().to_ascii_lowercase();
            }
            light.offset = value("offset").and_then(vector).unwrap_or(light.offset);
            light.radius = value("radius").and_then(number).map_or(light.radius, |radius| radius.clamp(1.0, 4096.0));
            light.direction = value("direction").and_then(angle).map_or(light.direction, f32::to_radians);
            light.aperture = value("aperture").and_then(angle).map_or(light.aperture, f32::to_radians);
        }
        "ParticleEmitter2D" => out.has_particle = true,
        "Collider2D" | "Hitbox2D" | "Hurtbox2D" => {
            let at = out.colliders.iter().position(|collider| collider.name == name).unwrap_or_else(|| {
                let kind = kind.trim_end_matches("2D").to_owned();
                out.colliders.push(Collider { name: name.to_owned(), kind, size: Vec2::ZERO, offset: Vec2::ZERO });
                out.colliders.len() - 1
            });
            let collider = &mut out.colliders[at];
            collider.size = value("size").and_then(vector).unwrap_or(collider.size);
            collider.offset = value("offset").and_then(vector).unwrap_or(collider.offset);
        }
        _ => {}
    }
}

/// What entity `id` of `doc` looks like, its prefabs and their child sprites included.
pub(super) fn look(doc: &Document, id: usize, load: &mut Load<'_>) -> Look {
    look_at(doc, id, load, &mut HashSet::new(), 0, &[])
}

/// `removed` is what a copy around it takes away of the entity, by names such as `look` or `Arm.look`.
fn look_at(
    doc: &Document,
    id: usize,
    load: &mut Load<'_>,
    nesting: &mut HashSet<PathBuf>,
    depth: usize,
    removed: &[&str],
) -> Look {
    let mut chain: Vec<Rc<Document>> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for _ in depth..MAX_PREFAB_DEPTH {
        let node = match chain.last() {
            Some(prefab) => prefab.entities.first(),
            None => doc.entities.get(id),
        };
        let Some(base) = node.and_then(|node| node.base.as_deref()) else {
            break;
        };
        let Some(prefab) = load(base) else {
            break;
        };
        if prefab.entities.is_empty() || !seen.insert(prefab.path.clone()) {
            break;
        }
        chain.push(prefab);
    }

    let mut out = Look {
        pivot: Vec2::splat(0.5),
        tint: Color::WHITE,
        camera_size: CAMERA_SIZE,
        ..Default::default()
    };

    let layers = chain
        .iter()
        .rev()
        .map(|prefab| (prefab.as_ref(), 0))
        .chain(std::iter::once((doc, id)));
    // Base prefabs first, then the entity's own overrides on top.
    let mut parts = vec![];
    for (d, idx) in layers {
        apply_layer(&mut out, d, idx, &mut parts);
    }
    for name in removed {
        take_away(&mut out, &mut parts, name);
    }
    if out.sorting_layer.is_some() {
        out.layer = out.sorting_layer.take();
    }
    // The offset only decides between those of one order.
    out.z_order = (out.order_in_layer * 1000.0 + out.z_offset.clamp(-499.0, 499.0)).round() as i32;

    // The children of the nearest prefab in the chain that has any come with the instance.
    if depth + 1 < MAX_PREFAB_DEPTH
        && let Some(at) = chain.iter().position(|prefab| prefab.entities.len() > 1)
        && let prefab = &chain[at]
        && nesting.insert(prefab.path.clone())
    {
        // What stands between that prefab and here can take some of them away.
        let mut gone = vec![];
        for (nearer, root) in chain[..at].iter().map(|prefab| (prefab.as_ref(), 0)).chain(std::iter::once((doc, id))) {
            removed_below(nearer, root, "", &mut gone);
        }
        let removed: Vec<_> = removed.iter().copied().chain(gone.iter().map(String::as_str)).collect();
        for child in 1..prefab.entities.len() {
            if out.children.len() >= MAX_CHILDREN {
                break;
            }
            let path = path_of(prefab, child);
            let is_gone = |name: &&str| path.strip_prefix(*name).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
            if removed.iter().any(is_gone) {
                continue;
            }
            let inside = |name: &&'_ str| name.strip_prefix(path.as_str()).and_then(|rest| rest.strip_prefix('.')).map(str::to_owned);
            let below: Vec<String> = removed.iter().filter_map(inside).collect();
            let below: Vec<_> = below.iter().map(String::as_str).collect();
            let Some(world) = relative(prefab, child) else {
                continue;
            };
            let mut look = look_at(prefab, child, load, nesting, depth + 1, &below);
            let flip = Affine2::from_scale(Vec2::new(
                if look.flip_x { -1.0 } else { 1.0 },
                if look.flip_y { -1.0 } else { 1.0 },
            ));
            let world = world * flip;
            if let Some(asset) = look.asset_path.take().filter(|asset| !asset.is_empty()) {
                out.children.push(Child {
                    world,
                    size: look.size,
                    plain_size: prefab.entities[child].transform(&prefab.source).size,
                    pivot: look.pivot,
                    asset,
                    tiled: look.tiled,
                    tint: look.tint,
                    layer: look.layer.take(),
                    z_order: look.z_order,
                });
            }
            out.children
                .extend(look.children.into_iter().map(|mut nested| {
                    nested.world = world * nested.world;
                    nested
                }));
        }
        out.children.truncate(MAX_CHILDREN);
        out.children.sort_by_key(|child| {
            (
                child.layer.as_deref().map_or(0, default_layer_rank),
                child.z_order,
            )
        });
        nesting.remove(&prefab.path);
    }
    out
}

/// The names of all that entity `id` and its children take away of a prefab, from `id` down, such as `Arm.look`. `of` is
/// what stands before them. A child with a prefab of its own takes away of that one.
fn removed_below(doc: &Document, id: usize, of: &str, names: &mut Vec<String>) {
    names.extend(doc.entities[id].removed_names().map(|name| format!("{of}{name}")));
    for child in doc.children_of(id) {
        if doc.entities[child].base.is_none() {
            removed_below(doc, child, &format!("{of}{}.", doc.entities[child].name), names);
        }
    }
}

/// The names from the root of a prefab down to entity `id`, such as `Arm.Ring`. The root itself has none.
fn path_of(prefab: &Document, id: usize) -> String {
    let node = &prefab.entities[id];
    match node.parent {
        Some(parent) if parent != 0 => format!("{}.{}", path_of(prefab, parent), node.name),
        _ => node.name.clone(),
    }
}

/// Where entity `id` of a prefab is relative to the prefab's root, through its parents. None if
/// it or one of them is disabled.
pub(super) fn relative(doc: &Document, id: usize) -> Option<Affine2> {
    let mut world = Affine2::IDENTITY;
    let mut current = Some(id);
    while let Some(index) = current.filter(|&index| index != 0) {
        let node = &doc.entities[index];
        if !node.visible(&doc.source) {
            return None;
        }
        world = node.transform(&doc.source).affine() * world;
        current = node.parent;
    }
    Some(world)
}
