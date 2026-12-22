//! Prefab references, and what an entity looks like once its prefabs are merged into it. The
//! viewport, the inspector, the prefab commands and the thumbnails all resolve them here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::{Affine2, Vec2};
use horizon_core::Color;

use super::document::{Document, Entity, field_value, number, unquote, vector};

/// How many prefabs deep a `base` chain or a nest of prefab children is followed.
pub(super) const MAX_PREFAB_DEPTH: usize = 8;
/// The most sprites a prefab's children add to one entity.
const MAX_CHILDREN: usize = 64;
const SPRITE_ASSET_KEYS: &[&str] = &["asset_path", "texture", "image", "sprite", "asset"];
const SIZE_KEYS: &[&str] = &["size", "cell"];

/// Gives the document a `base` names, or none.
pub(super) type Load<'a> = dyn FnMut(&str) -> Option<Rc<Document>> + 'a;

/// Effective rendering properties of an entity after merging `.prefab.hor` inheritance and
/// inline or dotted overrides (`strip.asset_path`, `Sprite2D.asset_path`, etc.).
#[derive(Default)]
pub(super) struct Look {
    pub asset_path: Option<String>,
    pub cell: Option<Vec2>,
    pub size: Option<Vec2>,
    pub pivot: Vec2,
    pub flip_x: bool,
    pub flip_y: bool,
    pub tiled: bool,
    pub tint: Color,
    pub layer: Option<String>,
    pub z_order: i32,
    pub has_sprite_comp: bool,
    pub has_tilemap: bool,
    pub has_camera: bool,
    pub camera_size: Vec2,
    pub has_light: bool,
    pub light_radius: f32,
    pub has_particle: bool,
    pub colliders: Vec<(String, Vec2, Vec2)>,
    /// The sprites of the prefab's child entities, back to front.
    pub children: Vec<Child>,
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
    pub cell: Option<Vec2>,
    pub tiled: bool,
    pub tint: Color,
    pub layer: Option<String>,
    pub z_order: i32,
}

/// The rectangle a sprite covers is this big: its written size, else the size of its frame or
/// picture, else that of its transform.
pub(super) fn sprite_size(
    size: Option<Vec2>,
    cell: Option<Vec2>,
    picture: Option<Vec2>,
    plain: Vec2,
) -> Vec2 {
    match size {
        Some(size) if size != Vec2::ONE => size.abs().max(Vec2::ONE),
        _ => picture
            .map(|picture| {
                cell.filter(|cell| cell.cmpgt(Vec2::ZERO).all())
                    .map_or(picture, |cell| cell.min(picture))
            })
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

pub(super) fn parse_bool_field(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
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
        _ => 0,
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

fn dotted_field_value<'a>(
    entity: &'a Entity,
    source: &'a str,
    keys: &[&str],
    sprite_names: &[String],
) -> Option<&'a str> {
    for field in &entity.fields {
        let Some((prefix, attr)) = field.name.split_once('.') else {
            continue;
        };
        if !keys.iter().any(|k| attr.eq_ignore_ascii_case(k)) {
            continue;
        }
        let pl = prefix.to_ascii_lowercase();
        let matches_sprite = pl == "strip"
            || pl.contains("sprite")
            || sprite_names.iter().any(|n| n.eq_ignore_ascii_case(prefix));
        if matches_sprite
            && let Some(val) = field_value(std::slice::from_ref(field), source, &[&field.name])
        {
            return Some(val);
        }
    }
    None
}

fn any_dotted_field_value<'a>(
    entity: &'a Entity,
    source: &'a str,
    keys: &[&str],
) -> Option<&'a str> {
    for field in &entity.fields {
        let Some((_prefix, attr)) = field.name.split_once('.') else {
            continue;
        };
        if keys.iter().any(|k| attr.eq_ignore_ascii_case(k))
            && let Some(val) = field_value(std::slice::from_ref(field), source, &[&field.name])
        {
            return Some(val);
        }
    }
    None
}

fn explicit_size(doc: &Document, id: usize) -> Option<Vec2> {
    let node = &doc.entities[id];
    if let Some(size) = node
        .components
        .iter()
        .find_map(|c| field_value(&c.fields, &doc.source, SIZE_KEYS).and_then(vector))
    {
        return Some(size);
    }
    let fields = node
        .component("Transform2D")
        .map_or(node.fields.as_slice(), |c| &c.fields);
    field_value(fields, &doc.source, &["size"])
        .or_else(|| field_value(&node.fields, &doc.source, &["size"]))
        .and_then(vector)
}

/// Writes what entity `idx` of `d` says of its looks over what `out` already has.
fn apply_layer(out: &mut Look, d: &Document, idx: usize, sprite_names: &[String]) {
    let node = &d.entities[idx];
    let transform = node.transform(&d.source);
    if field_value(&node.fields, &d.source, &["pivot"]).is_some()
        || node
            .component("Transform2D")
            .and_then(|c| field_value(&c.fields, &d.source, &["pivot"]))
            .is_some()
    {
        out.pivot = transform.pivot;
    }
    if let Some(layer) = field_value(&node.fields, &d.source, &["layer"]) {
        out.layer = Some(unquote(layer).trim().to_owned());
    }
    if let Some(z) = field_value(
        &node.fields,
        &d.source,
        &["sorting_order", "z_index", "z", "order"],
    )
    .and_then(number)
    {
        out.z_order = (z * 100.0).round() as i32;
    }
    if let Some(sz) = explicit_size(d, idx) {
        out.size = Some(sz);
    }
    if let Some(asset) = field_value(&node.fields, &d.source, SPRITE_ASSET_KEYS) {
        out.asset_path = Some(unquote(asset));
    }
    for c in &node.components {
        let kind_l = c.kind.to_ascii_lowercase();
        if kind_l.contains("sprite") || kind_l.contains("image") {
            out.has_sprite_comp = true;
            if let Some(asset) = field_value(&c.fields, &d.source, SPRITE_ASSET_KEYS) {
                out.asset_path = Some(unquote(asset));
            }
            if let Some(cell) =
                field_value(&c.fields, &d.source, &["cell", "frame_size"]).and_then(vector)
            {
                out.cell = Some(cell);
            }
            if let Some(sz) = field_value(&c.fields, &d.source, &["size"]).and_then(vector) {
                out.size = Some(sz);
            }
            if let Some(tiled) =
                field_value(&c.fields, &d.source, &["tiled"]).and_then(parse_bool_field)
            {
                out.tiled = tiled;
            }
            if let Some(fx) =
                field_value(&c.fields, &d.source, &["flip_x"]).and_then(parse_bool_field)
            {
                out.flip_x = fx;
            }
            if let Some(fy) =
                field_value(&c.fields, &d.source, &["flip_y"]).and_then(parse_bool_field)
            {
                out.flip_y = fy;
            }
            if let Some(tint) =
                field_value(&c.fields, &d.source, &["tint", "color"]).and_then(parse_tint)
            {
                out.tint = tint;
            }
            if let Some(z) = field_value(
                &c.fields,
                &d.source,
                &["sorting_order", "order_in_layer", "z_index", "order"],
            )
            .and_then(number)
            {
                out.z_order = (z * 100.0).round() as i32;
            }
        }
        if kind_l.contains("tilemap") {
            out.has_tilemap = true;
        }
        if kind_l.contains("camera") {
            out.has_camera = true;
            if let Some(sz) =
                field_value(&c.fields, &d.source, &["viewport", "size"]).and_then(vector)
            {
                out.camera_size = sz;
            }
        }
        if kind_l.contains("light") {
            out.has_light = true;
            if let Some(r) = field_value(&c.fields, &d.source, &["radius"]).and_then(number) {
                out.light_radius = r.clamp(1.0, 4096.0);
            }
        }
        if kind_l.contains("particle") {
            out.has_particle = true;
        }
        for key in ["Collider", "Hitbox", "Hurtbox"] {
            if c.kind.contains(key) {
                let size = field_value(&c.fields, &d.source, &["size"])
                    .and_then(vector)
                    .unwrap_or(Vec2::ZERO);
                let offset = field_value(&c.fields, &d.source, &["offset", "at"])
                    .and_then(vector)
                    .unwrap_or_default();
                out.colliders.push((key.to_owned(), size, offset));
            }
        }
    }
    // Apply v2 dotted overrides (`strip.asset_path`, `Sprite2D.tint`, etc.) last so they
    // win over inherited/inline component defaults.
    if let Some(asset) = dotted_field_value(node, &d.source, SPRITE_ASSET_KEYS, sprite_names)
        .or_else(|| any_dotted_field_value(node, &d.source, &["asset_path"]))
    {
        out.asset_path = Some(unquote(asset));
    }
    if let Some(sz) = dotted_field_value(node, &d.source, SIZE_KEYS, sprite_names).and_then(vector)
    {
        out.size = Some(sz);
    }
    if let Some(fx) =
        dotted_field_value(node, &d.source, &["flip_x"], sprite_names).and_then(parse_bool_field)
    {
        out.flip_x = fx;
    }
    if let Some(tiled) =
        dotted_field_value(node, &d.source, &["tiled"], sprite_names).and_then(parse_bool_field)
    {
        out.tiled = tiled;
    }
    if let Some(fy) =
        dotted_field_value(node, &d.source, &["flip_y"], sprite_names).and_then(parse_bool_field)
    {
        out.flip_y = fy;
    }
    if let Some(tint) =
        dotted_field_value(node, &d.source, &["tint", "color"], sprite_names).and_then(parse_tint)
    {
        out.tint = tint;
    }
    if let Some(z) = dotted_field_value(
        node,
        &d.source,
        &["sorting_order", "order_in_layer", "z_index", "order"],
        sprite_names,
    )
    .and_then(number)
    {
        out.z_order = (z * 100.0).round() as i32;
    }
}

/// What entity `id` of `doc` looks like, its prefabs and their child sprites included.
pub(super) fn look(doc: &Document, id: usize, load: &mut Load<'_>) -> Look {
    look_at(doc, id, load, &mut HashSet::new(), 0)
}

fn look_at(
    doc: &Document,
    id: usize,
    load: &mut Load<'_>,
    nesting: &mut HashSet<PathBuf>,
    depth: usize,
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
        camera_size: Vec2::new(320.0, 180.0),
        light_radius: 64.0,
        ..Default::default()
    };

    // Sprite component instance names across the inheritance chain, so dotted overrides like
    // `strip.asset_path` resolve.
    let mut sprite_names: Vec<String> = Vec::new();
    let layers = chain
        .iter()
        .rev()
        .map(|prefab| (prefab.as_ref(), 0))
        .chain(std::iter::once((doc, id)));
    for (d, idx) in layers.clone() {
        for c in &d.entities[idx].components {
            let kind_l = c.kind.to_ascii_lowercase();
            if (kind_l.contains("sprite") || kind_l.contains("image")) && !c.name.is_empty() {
                sprite_names.push(c.name.clone());
            }
        }
    }
    // Base prefabs first, then the entity's own overrides on top.
    for (d, idx) in layers {
        apply_layer(&mut out, d, idx, &sprite_names);
    }

    // The children of the nearest prefab in the chain that has any come with the instance.
    if depth + 1 < MAX_PREFAB_DEPTH
        && let Some(prefab) = chain.iter().find(|prefab| prefab.entities.len() > 1)
        && nesting.insert(prefab.path.clone())
    {
        for child in 1..prefab.entities.len() {
            if out.children.len() >= MAX_CHILDREN {
                break;
            }
            let Some(world) = relative(prefab, child) else {
                continue;
            };
            let mut look = look_at(prefab, child, load, nesting, depth + 1);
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
                    cell: look.cell,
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
