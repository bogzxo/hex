use std::fs::{self, OpenOptions};
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use glam::{Affine2, Affine3A, EulerRot, Quat, Vec2, Vec3, Vec4};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const UNDO_LIMIT: usize = 80;

/// A number no other text of a document has had in this process.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Scene,
    Prefab,
    LegacyScene,
    LegacyPrefab,
}

impl Format {
    fn legacy(self) -> bool {
        matches!(self, Self::LegacyScene | Self::LegacyPrefab)
    }

    pub(super) fn prefab(self) -> bool {
        matches!(self, Self::Prefab | Self::LegacyPrefab)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    pub name: String,
    value: Range<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct Component {
    pub kind: String,
    /// The instance name of `Kind name { ... }`; empty for the older `component Kind { ... }`.
    pub name: String,
    pub fields: Vec<Field>,
    range: Range<usize>,
    insert: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Entity {
    pub name: String,
    pub parent: Option<usize>,
    pub base: Option<String>,
    pub fields: Vec<Field>,
    pub components: Vec<Component>,
    range: Range<usize>,
    name_range: Range<usize>,
    base_range: Option<Range<usize>>,
    insert: usize,
    children: Option<usize>,
    component_list: Option<usize>,
}

impl Entity {
    pub fn component(&self, name: &str) -> Option<&Component> {
        self.components
            .iter()
            .find(|c| c.kind.eq_ignore_ascii_case(name))
    }

    pub fn transform(&self, source: &str) -> Transform {
        let fields = self
            .component("Transform2D")
            .map_or(self.fields.as_slice(), |c| &c.fields);
        let value = |keys: &[&str]| {
            field_value(fields, source, keys).or_else(|| field_value(&self.fields, source, keys))
        };
        Transform {
            position: value(&["at", "pos", "position"])
                .and_then(vector)
                .unwrap_or(Vec2::ZERO),
            rotation: value(&["rotation", "rotate"])
                .and_then(number)
                .unwrap_or(0.0),
            scale: value(&["scale"]).and_then(vector).unwrap_or(Vec2::ONE),
            size: value(&["size"])
                .and_then(vector)
                .unwrap_or(Vec2::splat(40.0))
                .abs()
                .max(Vec2::ONE),
            pivot: value(&["pivot"])
                .and_then(vector)
                .unwrap_or(Vec2::splat(0.5)),
        }
    }

    pub fn place(&self, source: &str) -> Place3 {
        let value = |keys: &[&str]| field_value(&self.fields, source, keys).and_then(vector3);
        let none = Place3::default();
        Place3 {
            position: value(PLACE_KEYS[0]).unwrap_or(none.position),
            rotation: value(PLACE_KEYS[1]).unwrap_or(none.rotation),
            scale: value(PLACE_KEYS[2]).unwrap_or(none.scale),
        }
    }

    pub fn visible(&self, source: &str) -> bool {
        field_value(&self.fields, source, &["enabled", "visible"]) != Some("false")
    }

    pub fn locked(&self, source: &str) -> bool {
        field_value(&self.fields, source, &["locked"]) == Some("true")
    }
}

/// Where an entity of a 3D document is in its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place3 {
    pub position: Vec3,
    /// Pitch, yaw and roll in degrees, as the file has them.
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Default for Place3 {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

impl Place3 {
    pub fn turn(self) -> Quat {
        let [x, y, z] = self.rotation.to_array().map(f32::to_radians);
        Quat::from_euler(EulerRot::YXZ, y, x, z)
    }

    pub fn matrix(self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(self.scale, self.turn(), self.position)
    }

    /// The nearest place to a matrix. What is sheared by it has none that is the same.
    pub fn of(matrix: Affine3A) -> Self {
        let (scale, turn, position) = matrix.to_scale_rotation_translation();
        Self {
            position,
            rotation: Self::angles(turn),
            scale,
        }
    }

    pub fn angles(turn: Quat) -> Vec3 {
        let (y, x, z) = turn.normalize().to_euler(EulerRot::YXZ);
        Vec3::new(x, y, z).map(f32::to_degrees)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Transform {
    pub position: Vec2,
    pub rotation: f32,
    pub scale: Vec2,
    pub size: Vec2,
    pub pivot: Vec2,
}

impl Transform {
    pub fn affine(self) -> Affine2 {
        Affine2::from_scale_angle_translation(self.scale, self.rotation, self.position)
    }
}

pub(super) fn field_value<'a>(fields: &[Field], source: &'a str, keys: &[&str]) -> Option<&'a str> {
    fields
        .iter()
        .find(|f| keys.iter().any(|key| f.name.eq_ignore_ascii_case(key)))
        .map(|f| &source[f.value.clone()])
}

pub(super) fn number(value: &str) -> Option<f32> {
    let number = value.trim().parse::<f32>().ok()?;
    number.is_finite().then_some(number)
}

pub(super) fn vector(value: &str) -> Option<Vec2> {
    let (_, value) = value.split_once('(').or_else(|| value.split_once('['))?;
    let (a, b) = value.trim_end_matches([')', ']']).split_once(',')?;
    Some(Vec2::new(number(a)?, number(b)?))
}

/// The names the engine takes for the position, rotation and scale in a 3D document.
/// A 3D scene that shows something when it is played.
const NEW_3D: &str = "\
scene 3d
entity Camera {
  at: (6, 4, 8)
  rotation: (-20, 37, 0)
  Camera3D view { }
}
entity Sun {
  at: (0, 10, 0)
  rotation: (-48, 38, 0)
  DirectionalLight3D light { }
}
entity Sky {
  WorldEnvironment3D environment { }
}
";

const PLACE_KEYS: [&[&str]; 3] = [&["at", "pos", "position"], &["rotation"], &["scale"]];

pub(super) fn vector3(value: &str) -> Option<Vec3> {
    let (_, value) = value.split_once('(').or_else(|| value.split_once('['))?;
    let mut parts = value.trim_end().trim_end_matches([')', ']']).split(',');
    let numbers = [parts.next()?, parts.next()?, parts.next()?].map(number);
    match (numbers, parts.next()) {
        ([Some(x), Some(y), Some(z)], None) => Some(Vec3::new(x, y, z)),
        _ => None,
    }
}

pub(super) fn vector4(value: &str) -> Option<Vec4> {
    let (_, value) = value.split_once('(').or_else(|| value.split_once('['))?;
    let numbers: Option<Vec<f32>> = value.trim_end().trim_end_matches([')', ']']).split(',').map(number).collect();
    Some(Vec4::from_array(numbers?.try_into().ok()?))
}

/// Without the noise that arithmetic leaves behind the fourth place.
fn tidy(value: f32) -> f64 {
    let value = (f64::from(value) * 1e4).round() / 1e4;
    // No minus before a nought.
    if value == 0.0 { 0.0 } else { value }
}

pub(super) fn triple(value: Vec3) -> String {
    let [x, y, z] = value.to_array().map(tidy);
    format!("({x}, {y}, {z})")
}

pub(super) fn quadruple(value: Vec4) -> String {
    let [x, y, z, w] = value.to_array().map(tidy);
    format!("({x}, {y}, {z}, {w})")
}

pub(super) fn unquote(value: &str) -> String {
    serde_json::from_str::<String>(value).unwrap_or_else(|_| value.to_owned())
}

pub(super) fn quoted(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn tuple(value: Vec2) -> String {
    format!("({}, {})", value.x, value.y)
}

#[derive(Clone, Debug)]
struct Token {
    range: Range<usize>,
    close: Option<usize>,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    entities: Vec<Entity>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Result<Self, String> {
        if source.len() > MAX_BYTES {
            return Err("Scene document is larger than 8 MiB".into());
        }
        let mut tokens: Vec<Token> = Vec::new();
        let mut stack: Vec<(usize, u8)> = Vec::new();
        let bytes = source.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            match bytes[i] {
                b if b.is_ascii_whitespace() => {
                    i += 1;
                    continue;
                }
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
                    continue;
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i = source[i + 2..]
                        .find("*/")
                        .map(|n| i + n + 4)
                        .ok_or("Unclosed comment")?;
                    continue;
                }
                b'"' => {
                    i += 1;
                    loop {
                        match bytes.get(i) {
                            Some(b'\\') => i += 2,
                            Some(b'"') => {
                                i += 1;
                                break;
                            }
                            Some(_) => i += 1,
                            None => return Err("Unclosed string".into()),
                        }
                    }
                }
                b @ (b'{' | b'[' | b'(') => {
                    if stack.len() >= 128 {
                        return Err("Scene document nests too deeply".into());
                    }
                    stack.push((tokens.len(), b));
                    i += 1;
                }
                b @ (b'}' | b']' | b')') => {
                    let Some((open, left)) = stack.pop() else {
                        return Err("Unexpected closing delimiter".into());
                    };
                    if !matches!((left, b), (b'{', b'}') | (b'[', b']') | (b'(', b')')) {
                        return Err("Mismatched delimiters".into());
                    }
                    tokens[open].close = Some(tokens.len());
                    i += 1;
                }
                b':' | b',' | b';' | b'=' => i += 1,
                _ => {
                    while i < bytes.len()
                        && !bytes[i].is_ascii_whitespace()
                        && !b"{}[]():,;=\"".contains(&bytes[i])
                        && !(bytes[i] == b'/' && matches!(bytes.get(i + 1), Some(b'/' | b'*')))
                    {
                        i += 1;
                    }
                }
            }
            tokens.push(Token {
                range: start..i,
                close: None,
            });
        }
        if !stack.is_empty() {
            return Err("Unclosed scene block".into());
        }
        Ok(Self {
            source,
            tokens,
            entities: Vec::new(),
        })
    }

    fn text(&self, at: usize) -> &str {
        self.tokens
            .get(at)
            .map_or("", |t| &self.source[t.range.clone()])
    }

    fn close(&self, at: usize) -> usize {
        self.tokens[at].close.unwrap_or(at)
    }

    fn members(&self, open: usize) -> Vec<usize> {
        let mut members = Vec::new();
        let mut i = open + 1;
        while i < self.close(open) {
            members.push(i);
            i = self.close(i) + 1;
        }
        members
    }

    fn fields(&self, open: usize) -> Vec<Field> {
        let members = self.members(open);
        let mut fields = Vec::new();
        let mut at = 0;
        while at + 2 < members.len() {
            let key = members[at];
            let first = members[at + 2];
            if !matches!(self.text(members[at + 1]), ":" | "=")
                || matches!(self.text(first), "," | ";")
            {
                at += 1;
                continue;
            }
            let mut end = at + 3;
            while end < members.len() {
                let candidate = members[end];
                if matches!(
                    self.text(candidate),
                    "," | ";" | "entity" | "component" | "use"
                ) || members
                    .get(end + 1)
                    .is_some_and(|i| matches!(self.text(*i), ":" | "="))
                    || self.begins_a_component(&members[end..])
                    || self.source[self.tokens[self.close(members[end - 1])].range.end
                        ..self.tokens[candidate].range.start]
                        .contains('\n')
                {
                    break;
                }
                end += 1;
            }
            let last = self.close(members[end - 1]);
            fields.push(Field {
                name: unquote(self.text(key)),
                value: self.tokens[first].range.start..self.tokens[last].range.end,
            });
            at = end;
        }
        fields
    }

    /// Whether a component begins here, on the same line as the field before it: `Kind {` or `Kind name {`.
    fn begins_a_component(&self, members: &[usize]) -> bool {
        let word = |at: usize| self.text(at).starts_with(|c: char| c.is_alphabetic() || c == '_');
        match members {
            [kind, open, ..] if word(*kind) && self.text(*open).starts_with('{') => true,
            [kind, name, open, ..] => word(*kind) && word(*name) && self.text(*open).starts_with('{'),
            _ => false,
        }
    }

    fn field_token(&self, fields: &[Field], key: &str) -> Option<usize> {
        let field = fields.iter().find(|f| f.name.eq_ignore_ascii_case(key))?;
        self.tokens
            .binary_search_by_key(&field.value.start, |t| t.range.start)
            .ok()
    }

    fn read_v2(&mut self, start: usize, end: usize, parent: Option<usize>) -> Result<(), String> {
        let mut i = start;
        while i < end {
            if self.text(i) != "entity" {
                i = self.close(i) + 1;
                continue;
            }
            let name_at = i + 1;
            let mut body = i + 2;
            let base_at = if matches!(self.text(body), ":" | "from") {
                body += 2;
                Some(body - 1)
            } else {
                None
            };
            if self.text(body) != "{" {
                return Err(format!("Missing body for {}", self.text(name_at)));
            }
            let mut components = Vec::new();
            for member in self.members(body) {
                let (kind, name, block) = match self.text(member) {
                    "component" => (member + 1, None, member + 2),
                    word if component_word(word)
                        && component_name(self.text(member + 1))
                        && self.text(member + 2) == "{" =>
                    {
                        (member, Some(member + 1), member + 2)
                    }
                    word if builtin(word) && self.text(member + 1) == "{" => {
                        (member, None, member + 1)
                    }
                    _ => continue,
                };
                if self.text(block) == "{" {
                    components.push(Component {
                        kind: unquote(self.text(kind)),
                        name: name.map_or_else(String::new, |at| unquote(self.text(at))),
                        fields: self.fields(block),
                        range: self.tokens[member].range.start
                            ..self.tokens[self.close(block)].range.end,
                        insert: self.tokens[self.close(block)].range.start,
                    });
                }
            }
            let child = self.entities.len();
            let body_end = self.close(body);
            self.entities.push(Entity {
                name: unquote(self.text(name_at)),
                parent,
                base: base_at.map(|at| unquote(self.text(at))),
                fields: self.fields(body),
                components,
                range: self.tokens[i].range.start..self.tokens[body_end].range.end,
                name_range: self.tokens[name_at].range.clone(),
                base_range: base_at
                    .map(|at| self.tokens[at - 1].range.start..self.tokens[at].range.end),
                insert: self.tokens[body_end].range.start,
                children: None,
                component_list: None,
            });
            self.read_v2(body + 1, body_end, Some(child))?;
            i = body_end + 1;
        }
        Ok(())
    }

    fn read_legacy(&mut self, open: usize, parent: Option<usize>) -> Result<(), String> {
        if self.text(open) != "{" {
            return Err("Expected a legacy entity object".into());
        }
        let mut fields = self.fields(open);
        let at = |key| self.field_token(&fields, key);
        let name_at = at("name").ok_or("Legacy entity has no name")?;
        let children = at("children").filter(|i| self.text(*i) == "[");
        let component_list = at("components").filter(|i| self.text(*i) == "[");
        let mut components = Vec::new();
        if let Some(list) = component_list {
            for item in self
                .members(list)
                .into_iter()
                .filter(|i| self.text(*i) == "{")
            {
                let fields = self.fields(item);
                let Some(kind) = self.field_token(&fields, "type") else {
                    continue;
                };
                let properties = self
                    .field_token(&fields, "properties")
                    .filter(|i| self.text(*i) == "{")
                    .unwrap_or(item);
                components.push(Component {
                    kind: unquote(self.text(kind)),
                    name: String::new(),
                    fields: self.fields(properties),
                    range: self.tokens[item].range.start..self.tokens[self.close(item)].range.end,
                    insert: self.tokens[self.close(properties)].range.start,
                });
            }
        }
        if let Some(transform) = at("transform_2d").filter(|i| self.text(*i) == "{") {
            components.push(Component {
                kind: "Transform2D".into(),
                name: String::new(),
                fields: self.fields(transform),
                range: self.tokens[transform].range.start
                    ..self.tokens[self.close(transform)].range.end,
                insert: self.tokens[self.close(transform)].range.start,
            });
        }
        fields.retain(|f| {
            !matches!(
                f.name.as_str(),
                "name" | "components" | "children" | "transform_2d"
            )
        });
        let index = self.entities.len();
        let end = self.close(open);
        self.entities.push(Entity {
            name: unquote(self.text(name_at)),
            parent,
            base: None,
            fields,
            components,
            range: self.tokens[open].range.start..self.tokens[end].range.end,
            name_range: self.tokens[name_at].range.clone(),
            base_range: None,
            insert: self.tokens[end].range.start,
            children: children.map(|i| self.tokens[self.close(i)].range.start),
            component_list: component_list.map(|i| self.tokens[self.close(i)].range.start),
        });
        if let Some(children) = children {
            for child in self.members(children) {
                if self.text(child) == "{" {
                    self.read_legacy(child, Some(index))?;
                }
            }
        }
        Ok(())
    }

    /// The format, whether it is of a 3D scene, where new entities go, and those there are.
    fn parse(mut self) -> Result<(Format, bool, usize, Vec<Entity>), String> {
        let mut header = None;
        let mut cursor = 0;
        while cursor < self.tokens.len() {
            let token = self.text(cursor);
            if token == "let" && matches!(self.text(cursor + 1), "scene" | "prefab") {
                break;
            }
            if token == "prefab" && self.text(cursor + 1) != "="
                || token == "scene" && matches!(self.text(cursor + 1), "2d" | "3d" | "{")
            {
                header = Some(cursor);
                break;
            }
            cursor = self.close(cursor) + 1;
        }
        let legacy = header.is_none();
        if legacy {
            let start = (0..self.tokens.len())
                .find(|&i| {
                    self.text(i) == "let"
                        && matches!(self.text(i + 1), "scene" | "prefab")
                        && self.text(i + 3) == "{"
                })
                .ok_or("Expected a scene or prefab document")?;
            let prefab = self.text(start + 1) == "prefab";
            let root = start + 3;
            let fields = self.fields(root);
            let list = self.field_token(&fields, if prefab { "root" } else { "entities" });
            let list = list.ok_or(if prefab {
                "Missing prefab root"
            } else {
                "Missing scene entities"
            })?;
            if prefab {
                self.read_legacy(list, None)?;
            } else if self.text(list) == "[" {
                for item in self.members(list) {
                    if self.text(item) == "{" {
                        self.read_legacy(item, None)?;
                    }
                }
            } else {
                return Err("Scene entities must be an array".into());
            }
            Ok((
                if prefab {
                    Format::LegacyPrefab
                } else {
                    Format::LegacyScene
                },
                false,
                self.tokens[self.close(list)].range.start,
                self.entities,
            ))
        } else {
            let head = header.ok_or("Missing document declaration")?;
            let prefab = self.text(head) == "prefab";
            // `scene 2d` and `prefab` may carry a title, then a `;`, then the entities, either
            // loose or inside one pair of braces.
            let mut start = head + 1;
            let solid = self.text(start) == "3d";
            if solid || self.text(start) == "2d" {
                start += 1;
            }
            while start < self.tokens.len()
                && !matches!(
                    self.text(start),
                    "{" | "entity" | "namespace" | "settings" | ";"
                )
            {
                start += 1;
            }
            if self.text(start) == ";" {
                start += 1;
            }
            let (first, last, insert) = if self.text(start) == "{" {
                let close = self.close(start);
                (start + 1, close, self.tokens[close].range.start)
            } else {
                (start, self.tokens.len(), self.source.len())
            };
            self.read_v2(first, last, None)?;
            Ok((
                if prefab {
                    Format::Prefab
                } else {
                    Format::Scene
                },
                solid,
                insert,
                self.entities,
            ))
        }
    }
}

pub(super) const COMPONENTS: &[&str] = &[
    "Transform2D",
    "Sprite2D",
    "Animator2D",
    "Camera2D",
    "RigidBody2D",
    "CharacterBody2D",
    "Collider2D",
    "Hitbox2D",
    "Hurtbox2D",
    "Tilemap2D",
    "ParticleEmitter2D",
    "Light2D",
    "RenderPipeline2D",
    "AudioSource2D",
    "CanvasLayer",
];

/// The words of a document body that start something other than a component instance.
const RESERVED: &[&str] = &[
    "entity",
    "component",
    "remove",
    "settings",
    "namespace",
    "use",
    "let",
    "scene",
    "prefab",
];

/// Whether `word` can be the type of a `Kind name { ... }` component instance.
fn component_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        && !RESERVED.contains(&word)
}

/// Whether `word` can be the instance name of a component.
fn component_name(word: &str) -> bool {
    word.starts_with('"')
        || (word.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && word.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

/// The instance name given to a new `kind` component: its last word in lower camel case, made
/// unique among `taken`.
fn instance_name(kind: &str, taken: &[Component]) -> String {
    let last = kind.rsplit('.').next().unwrap_or(kind);
    let mut chars = last.chars();
    let base: String = chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_else(|| "component".into());
    let mut name = base.clone();
    let mut index = 2;
    while taken.iter().any(|component| component.name == name) {
        name = format!("{base}{index}");
        index += 1;
    }
    name
}

/// An entity or instance name as written: bare when it is an identifier, quoted otherwise.
fn entity_label(name: &str) -> String {
    let bare = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !RESERVED.contains(&name);
    if bare { name.to_owned() } else { quoted(name) }
}

pub(super) fn builtin(name: &str) -> bool {
    COMPONENTS.contains(&name)
}

#[derive(Clone)]
pub(super) struct Document {
    pub path: PathBuf,
    pub source: String,
    pub entities: Vec<Entity>,
    pub format: Format,
    /// Changes whenever `source` does, so what was worked out from the text can be kept.
    revision: u64,
    /// A place has three numbers.
    solid: bool,
    insert: usize,
    saved: String,
    undo: Vec<String>,
    redo: Vec<String>,
}

impl Document {
    /// The line `entity` starts on, counted from 0.
    pub(super) fn line_of(&self, entity: usize) -> usize {
        let start = self.entities.get(entity).map_or(0, |e| e.range.start);
        self.source.as_bytes()[..start.min(self.source.len())]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
    }

    /// The line each entity starts on, counted from 0, read in one go through the text.
    pub(super) fn entity_lines(&self) -> Vec<usize> {
        let source = self.source.as_bytes();
        let (mut at, mut line) = (0, 0);
        (self.entities.iter())
            .map(|entity| {
                let start = entity.range.start.min(source.len());
                if start < at {
                    (at, line) = (0, 0);
                }
                line += source[at..start]
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count();
                at = start;
                line
            })
            .collect()
    }

    /// The innermost entity with something on `line`, counted from 0.
    pub(super) fn entity_at_line(&self, line: usize) -> Option<usize> {
        let mut ends = (self.source.bytes().enumerate())
            .filter(|&(_, byte)| byte == b'\n')
            .map(|(at, _)| at);
        let start = match line.checked_sub(1) {
            Some(before) => ends.nth(before)? + 1,
            None => 0,
        };
        let end = ends.next().unwrap_or(self.source.len());
        self.entities.iter().rposition(|entity| {
            entity.range.start <= end && entity.range.end.saturating_sub(1) >= start
        })
    }

    pub fn parse(path: PathBuf, source: String) -> Result<Self, String> {
        let (format, solid, insert, entities) = Parser::new(&source)?.parse()?;
        Ok(Self {
            path,
            saved: source.clone(),
            source,
            entities,
            format,
            revision: next_revision(),
            solid,
            insert,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
        Self::parse(path.to_owned(), source)
    }

    pub fn new_file(root: &Path, prefab: bool, solid: bool) -> Result<Self, String> {
        let (stem, suffix, source) = match (prefab, solid) {
            (true, false) => ("New Prefab", "prefab.hor", "prefab\nentity Root {\n  at: (0, 0)\n}\n"),
            (true, true) => ("New Prefab", "prefab.hor", "prefab 3d\nentity Root {\n  at: (0, 0, 0)\n}\n"),
            (false, false) => ("New Scene", "scene.hor", "scene 2d\n"),
            (false, true) => ("New Scene", "scene.hor", NEW_3D),
        };
        for index in 1..=1000 {
            let name = if index == 1 {
                format!("{stem}.{suffix}")
            } else {
                format!("{stem} {index}.{suffix}")
            };
            let path = root.join(name);
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(source.as_bytes()) {
                        let _ = fs::remove_file(&path);
                        return Err(error.to_string());
                    }
                    return Self::parse(path, source.into());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("Too many documents with that name".into())
    }

    /// Two documents with the same revision have the same text and entities.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether it is a `scene 3d` or a `prefab 3d`, whose places have three numbers.
    pub fn is_3d(&self) -> bool {
        self.solid
    }

    pub fn dirty(&self) -> bool {
        self.source != self.saved
    }

    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty() {
            return Ok(());
        }
        if fs::read_to_string(&self.path).map_err(|e| e.to_string())? != self.saved {
            return Err("The document changed on disk. Reopen it before saving.".into());
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = self.path.with_extension(format!(
            "hor.{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        let result = file
            .write_all(self.source.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = result.and_then(|()| fs::rename(&temporary, &self.path)) {
            let _ = fs::remove_file(temporary);
            return Err(error.to_string());
        }
        self.saved.clone_from(&self.source);
        Ok(())
    }

    fn replace_source(&mut self, source: String) -> Result<(), String> {
        let (format, solid, insert, entities) = Parser::new(&source)?.parse()?;
        self.solid = solid;
        self.source = source;
        self.revision = next_revision();
        self.format = format;
        self.insert = insert;
        self.entities = entities;
        Ok(())
    }

    fn patch(
        &mut self,
        mut edits: Vec<(Range<usize>, String)>,
        record: bool,
    ) -> Result<(), String> {
        let mut source = self.source.clone();
        edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        for (range, text) in edits {
            source.replace_range(range, &text);
        }
        if source == self.source {
            return Ok(());
        }
        let before = record.then(|| self.source.clone());
        self.replace_source(source)?;
        if let Some(before) = before {
            self.finish_edit(before);
        }
        Ok(())
    }

    pub fn finish_edit(&mut self, before: String) {
        if before != self.source {
            if self.undo.len() >= UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.undo.push(before);
            self.redo.clear();
        }
    }

    pub fn cancel_edit(&mut self, before: String) {
        let _ = self.replace_source(before);
    }

    /// Takes the text that another program wrote to its file, as one step that can be undone. `Ok(false)` if it is no
    /// news. What was edited here and isn't saved comes first, and then it is an error.
    pub fn follow_file(&mut self, text: String) -> Result<bool, String> {
        if text == self.saved {
            return Ok(false);
        }
        if text == self.source {
            self.saved = text;
            return Ok(false);
        }
        if self.dirty() {
            return Err("It was changed by another program and has unsaved changes here. Undo them or save under \
                        another name."
                .into());
        }
        let before = self.source.clone();
        self.replace_source(text)?;
        self.saved.clone_from(&self.source);
        self.undo.push(before);
        self.redo.clear();
        Ok(true)
    }

    pub fn undo(&mut self) {
        if let Some(source) = self.undo.pop() {
            self.redo.push(self.source.clone());
            let _ = self.replace_source(source);
        }
    }

    pub fn redo(&mut self) {
        if let Some(source) = self.redo.pop() {
            self.undo.push(self.source.clone());
            let _ = self.replace_source(source);
        }
    }

    pub fn world(&self, index: usize) -> Affine2 {
        let node = &self.entities[index];
        let local = node.transform(&self.source).affine();
        node.parent
            .map_or(local, |parent| self.world(parent) * local)
    }

    /// Where an entity of a 3D document is in the world.
    pub fn world3(&self, index: usize) -> Affine3A {
        let node = &self.entities[index];
        let local = node.place(&self.source).matrix();
        node.parent.map_or(local, |parent| self.world3(parent) * local)
    }

    /// Writes what differs of where an entity of a 3D document is.
    pub fn set_place(&mut self, index: usize, value: Place3, record: bool) -> Result<(), String> {
        self.set_places(&[(index, value)], record)
    }

    /// The same for several, for which the text is read only once.
    pub fn set_places(&mut self, places: &[(usize, Place3)], record: bool) -> Result<(), String> {
        let mut edits = Vec::new();
        for (index, value) in places {
            edits.extend(self.place_edits(*index, *value)?);
        }
        self.patch(edits, record)
    }

    fn place_edits(&self, index: usize, value: Place3) -> Result<Vec<(Range<usize>, String)>, String> {
        let node = &self.entities[index];
        let old = node.place(&self.source);
        let values = [
            (old.position, value.position),
            (old.rotation, value.rotation),
            (old.scale, value.scale),
        ];
        let (mut edits, mut insertions) = (Vec::new(), String::new());
        for (keys, (old, new)) in PLACE_KEYS.iter().zip(values) {
            if !new.is_finite() {
                return Err("This place is not a number".into());
            }
            if triple(old) == triple(new) {
                continue;
            }
            let edit = self.value_patch(&node.fields, node.insert, keys, triple(new));
            if edit.0.is_empty() {
                insertions.push_str(&format!("\n    {}: {}", keys[0], triple(new)));
            } else {
                edits.push(edit);
            }
        }
        if !insertions.is_empty() {
            edits.push((node.insert..node.insert, insertions + "\n"));
        }
        Ok(edits)
    }

    pub fn depth(&self, index: usize) -> usize {
        let mut depth = 0;
        let mut parent = self.entities[index].parent;
        while let Some(index) = parent {
            depth += 1;
            parent = self.entities[index].parent;
        }
        depth
    }

    pub fn rename(&mut self, index: usize, value: &str) -> Result<(), String> {
        if value.trim().is_empty() {
            return Err("Enter an entity name".into());
        }
        self.patch(
            vec![(
                self.entities[index].name_range.clone(),
                quoted(value.trim()),
            )],
            true,
        )
    }

    fn value_patch(
        &self,
        fields: &[Field],
        insert: usize,
        names: &[&str],
        value: String,
    ) -> (Range<usize>, String) {
        if let Some(field) = fields
            .iter()
            .find(|field| names.iter().any(|key| field.name.eq_ignore_ascii_case(key)))
        {
            return (field.value.clone(), value);
        }
        let prefix =
            if self.format.legacy() && !self.source[..insert].trim_end().ends_with(['{', ',']) {
                ","
            } else {
                ""
            };
        (
            insert..insert,
            format!("{prefix}\n    {}: {value}\n", names[0]),
        )
    }

    pub fn write_field(
        &mut self,
        index: usize,
        component: Option<usize>,
        key: &str,
        value: String,
    ) -> Result<(), String> {
        let node = &self.entities[index];
        let (fields, insert) = component.map_or((node.fields.as_slice(), node.insert), |i| {
            let component = &node.components[i];
            (component.fields.as_slice(), component.insert)
        });
        self.patch(vec![self.value_patch(fields, insert, &[key], value)], true)
    }

    /// Writes several fields as one step back.
    pub fn write_fields(
        &mut self,
        index: usize,
        component: Option<usize>,
        values: Vec<(String, String)>,
    ) -> Result<(), String> {
        let before = self.source.clone();
        for (key, value) in values {
            if let Err(error) = self.preview_field(index, component, &key, value) {
                self.cancel_edit(before);
                return Err(error);
            }
        }
        self.finish_edit(before);
        Ok(())
    }

    pub fn transform(
        &mut self,
        index: usize,
        value: Transform,
        record: bool,
    ) -> Result<(), String> {
        if self.solid {
            return Err("A place in a 3D document has three numbers".into());
        }
        let node = &self.entities[index];
        let before = node.transform(&self.source);
        let (fields, insert) = node
            .component("Transform2D")
            .map_or((node.fields.as_slice(), node.insert), |c| {
                (c.fields.as_slice(), c.insert)
            });
        let pos_name = if self.format.legacy() { "pos" } else { "at" };
        let vector = |v| {
            if self.format.legacy() {
                format!("vec{}", tuple(v))
            } else {
                tuple(v)
            }
        };
        let values: [(&[&str], bool, String); 5] = [
            (
                &[pos_name, "position"],
                before.position != value.position,
                vector(value.position),
            ),
            (
                &["rotation", "rotate"],
                before.rotation != value.rotation,
                value.rotation.to_string(),
            ),
            (&["scale"], before.scale != value.scale, vector(value.scale)),
            (&["size"], before.size != value.size, vector(value.size)),
            (&["pivot"], before.pivot != value.pivot, vector(value.pivot)),
        ];
        let mut edits = Vec::new();
        let mut insertions = Vec::new();
        for (keys, changed, value) in values {
            if !changed {
                continue;
            }
            let edit = self.value_patch(fields, insert, keys, value.clone());
            if edit.0.is_empty() {
                insertions.push(format!("{}: {value}", keys[0]));
            } else {
                edits.push(edit);
            }
        }
        if !insertions.is_empty() {
            if self.format.legacy() && node.component("Transform2D").is_none() {
                edits.push(self.value_patch(
                    &node.fields,
                    node.insert,
                    &["transform_2d"],
                    format!("{{ {} }}", insertions.join(", ")),
                ));
            } else {
                let separator = if self.format.legacy() {
                    ",\n    "
                } else {
                    "\n    "
                };
                let prefix = if self.format.legacy()
                    && !fields.is_empty()
                    && !self.source[..insert].trim_end().ends_with(',')
                {
                    ","
                } else {
                    ""
                };
                edits.push((
                    insert..insert,
                    format!("{prefix}\n    {}\n", insertions.join(separator)),
                ));
            }
        }
        self.patch(edits, record)
    }

    fn insertion(&self, parent: Option<usize>, text: &str) -> (Range<usize>, String) {
        if !self.format.legacy() {
            let at = parent.map_or(self.insert, |id| self.entities[id].insert);
            return (at..at, format!("\n  {text}\n"));
        }
        if let Some(parent) = parent
            && self.entities[parent].children.is_none()
        {
            let entity = &self.entities[parent];
            let prefix = if self.source[..entity.insert]
                .trim_end()
                .ends_with(['{', ','])
            {
                ""
            } else {
                ","
            };
            return (
                entity.insert..entity.insert,
                format!("{prefix}\n children: [\n {text}\n ]\n"),
            );
        }
        let at = parent
            .and_then(|id| self.entities[id].children)
            .unwrap_or(self.insert);
        let prefix = if self.source[..at].trim_end().ends_with(['[', ',']) {
            ""
        } else {
            ","
        };
        (at..at, format!("{prefix}\n {text}\n"))
    }

    pub fn create(
        &mut self,
        parent: Option<usize>,
        name: &str,
        kind: Option<&str>,
        position: Vec2,
        reference: Option<(&str, &str)>,
    ) -> Result<(), String> {
        if self.solid {
            return self.create_3d(parent, name, kind.map(|kind| (kind, "")), Vec3::ZERO, reference);
        }
        let node = if self.format.legacy() {
            if self.format.prefab() && parent.is_none() {
                return Err("Add children beneath the prefab root".into());
            }
            let component = kind.map_or_else(String::new, |kind| {
                let property = reference.map_or_else(String::new, |(key, path)| {
                    format!("{key}: {}", quoted(path))
                });
                format!(
                    ", components: [{{ type: {}, properties: {{ {property} }} }}]",
                    quoted(kind)
                )
            });
            format!(
                "{{ name: {}, transform_2d: {{ pos: vec{} }}{component} }}",
                quoted(name),
                tuple(position)
            )
        } else {
            let mut header = format!("entity {}", entity_label(name));
            if let Some(("prefab", path)) = reference {
                header.push_str(&format!(" : {}", quoted(path)));
            }
            let component = kind.map_or_else(String::new, |kind| {
                let property = reference.map_or_else(String::new, |(key, path)| {
                    format!("{key}: {}", quoted(path))
                });
                format!("\n    {kind} {} {{ {property} }}", instance_name(kind, &[]))
            });
            format!("{header} {{\n    at: {}{component}\n  }}", tuple(position))
        };
        self.patch(vec![self.insertion(parent, &node)], true)
    }

    /// A new entity of a 3D document, with a component and its fields, one on each line, or with a prefab.
    pub fn create_3d(
        &mut self,
        parent: Option<usize>,
        name: &str,
        component: Option<(&str, &str)>,
        position: Vec3,
        reference: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let mut text = format!("entity {}", entity_label(&self.free_name(parent, name)));
        if let Some(("prefab", path)) = reference {
            text.push_str(&format!(" : {}", quoted(path)));
        }
        text.push_str(&format!(" {{\n    at: {}", triple(position)));
        if let Some((kind, fields)) = component {
            let asset = reference
                .filter(|(key, _)| *key != "prefab")
                .map(|(key, path)| format!("{key}: {}", quoted(path)));
            // One field on each line, because on one line the language wants commas.
            let lines = asset.as_deref().into_iter().chain(fields.lines());
            let fields: String = lines.map(|line| format!("\n      {line}")).collect();
            text.push_str(&format!("\n    {kind} {} {{{fields}\n    }}", instance_name(kind, &[])));
        }
        text.push_str("\n  }");
        self.patch(vec![self.insertion(parent, &text)], true)
    }

    /// A new entity of a 3D document with the lines of its children.
    pub fn create_group(&mut self, name: &str, position: Vec3, children: &str) -> Result<(), String> {
        let label = entity_label(&self.free_name(None, name));
        let text = format!("entity {label} {{\n    at: {}{children}\n  }}", triple(position));
        self.patch(vec![self.insertion(None, &text)], true)
    }

    /// `name`, or with a number behind it when a sibling has it. The world is matched to the text by names.
    pub fn free_name(&self, parent: Option<usize>, name: &str) -> String {
        let taken = |name: &str| {
            let mut siblings = self.entities.iter().filter(|node| node.parent == parent);
            siblings.any(|node| node.name == name)
        };
        if !taken(name) {
            return name.to_owned();
        }
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        (2..)
            .map(|number| format!("{stem}{number}"))
            .find(|name| !taken(name))
            .unwrap_or_default()
    }

    /// What the file has of an entity, with everything in it.
    pub fn text_of(&self, index: usize) -> &str {
        &self.source[self.entities[index].range.clone()]
    }

    fn removal(&self, range: Range<usize>) -> Range<usize> {
        if !self.format.legacy() {
            return range;
        }
        let tail = &self.source[range.end..];
        let gap = tail.len() - tail.trim_start().len();
        if tail[gap..].starts_with(',') {
            range.start..range.end + gap + 1
        } else {
            range
        }
    }

    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        if self.format == Format::LegacyPrefab && self.entities[index].parent.is_none() {
            return Err("A legacy prefab must keep its root".into());
        }
        self.patch(
            vec![(
                self.removal(self.entities[index].range.clone()),
                String::new(),
            )],
            true,
        )
    }

    /// Those of `chosen` that aren't below another one of them.
    fn topmost(&self, chosen: &[usize]) -> Vec<usize> {
        let below = |id: usize| {
            let mut parent = self.entities[id].parent;
            while let Some(above) = parent {
                if chosen.contains(&above) {
                    return true;
                }
                parent = self.entities[above].parent;
            }
            false
        };
        chosen.iter().copied().filter(|id| !below(*id)).collect()
    }

    pub fn delete_all(&mut self, chosen: &[usize]) -> Result<(), String> {
        let gone = self.topmost(chosen);
        if self.format == Format::LegacyPrefab && gone.iter().any(|id| self.entities[*id].parent.is_none()) {
            return Err("A legacy prefab must keep its root".into());
        }
        let removal = |id: usize| (self.removal(self.entities[id].range.clone()), String::new());
        self.patch(gone.into_iter().map(removal).collect(), true)
    }

    /// Copies several and answers with where the copies are, in the same order. It is no step of undo yet.
    pub fn copy_all(&mut self, chosen: &[usize]) -> Result<Vec<usize>, String> {
        let paths: Vec<_> = self.topmost(chosen).iter().map(|id| super::pipeline::path(self, *id)).collect();
        let mut copies = Vec::with_capacity(paths.len());
        for path in &paths {
            let index = self.at_path(path).ok_or("What is copied can't be found")?;
            let copy = self.copy_to_drag(index)?;
            copies.push(super::pipeline::path(self, copy));
        }
        // A copy moves what stands after it.
        let found: Option<Vec<_>> = copies.iter().map(|path| self.at_path(path)).collect();
        found.ok_or_else(|| "The copies can't be found".into())
    }

    /// The entity that the names from the root down lead to.
    fn at_path(&self, path: &[String]) -> Option<usize> {
        let mut found = None;
        for name in path {
            let child = |node: &Entity| node.parent == found && node.name == *name;
            found = Some(self.entities.iter().position(child)?);
        }
        found
    }

    pub fn duplicate(&mut self, index: usize) -> Result<(), String> {
        self.copy_entity(index, true)
    }

    /// A copy that is dragged away at once. It becomes a step of undo together with the drag. Answers with the
    /// index of the copy.
    pub fn copy_to_drag(&mut self, index: usize) -> Result<usize, String> {
        let (parent, count) = (self.entities[index].parent, self.entities.len());
        let name = self.free_name(parent, &self.entities[index].name);
        self.copy_entity(index, false)?;
        let copy = |node: &Entity| node.name == name && node.parent == parent;
        let found = self.entities.iter().rposition(copy).filter(|_| self.entities.len() > count);
        found.ok_or_else(|| "The copy can't be found".into())
    }

    fn copy_entity(&mut self, index: usize, record: bool) -> Result<(), String> {
        let node = &self.entities[index];
        if self.format == Format::LegacyPrefab && node.parent.is_none() {
            return Err("Duplicate a child of the prefab root".into());
        }
        let mut copy = self.source[node.range.clone()].to_owned();
        copy.replace_range(
            node.name_range.start - node.range.start..node.name_range.end - node.range.start,
            &quoted(&if self.solid {
                self.free_name(node.parent, &node.name)
            } else {
                format!("{} Copy", node.name)
            }),
        );
        self.patch(vec![self.insertion(node.parent, &copy)], record)
    }

    pub fn reparent(
        &mut self,
        index: usize,
        parent: Option<usize>,
        before: Option<usize>,
        keep_local: bool,
    ) -> Result<(), String> {
        let node = &self.entities[index];
        if self.format == Format::LegacyPrefab && (node.parent.is_none() || parent.is_none()) {
            return Err("A legacy prefab must keep its root".into());
        }
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if id == index {
                return Err("An entity cannot be parented to its own subtree".into());
            }
            ancestor = self.entities[id].parent;
        }
        if before == Some(index) {
            return Ok(());
        }
        let mut copy = self.source[node.range.clone()].to_owned();
        if !keep_local && node.parent != parent && self.solid {
            let above = parent.map_or(Affine3A::IDENTITY, |parent| self.world3(parent));
            if above.matrix3.determinant().abs() < 1e-9 {
                return Err("Cannot reparent under a zero-scale transform".into());
            }
            let place = Place3::of(above.inverse() * self.world3(index));
            let mut temp = Self::parse(PathBuf::new(), format!("scene 3d\n{copy}\n"))?;
            temp.set_place(0, place, false)?;
            copy = temp.source[temp.entities[0].range.clone()].to_owned();
        } else if !keep_local && node.parent != parent {
            let world = self.world(index).translation;
            let parent_world = parent.map_or(Affine2::IDENTITY, |parent| self.world(parent));
            if parent_world.matrix2.determinant().abs() < 0.00001 {
                return Err("Cannot reparent under a zero-scale transform".into());
            }
            let position = parent_world.inverse().transform_point2(world);
            // Patch the moved fragment by parsing it in a temporary document of the same format.
            let wrapper = if self.format.legacy() {
                "let scene = { entities: ["
            } else {
                "scene 2d {
"
            };
            let footer = if self.format.legacy() { "] }" } else { "\n}" };
            let mut temp = Self::parse(PathBuf::new(), format!("{wrapper}{copy}{footer}"))?;
            let mut transform = temp.entities[0].transform(&temp.source);
            transform.position = position;
            temp.transform(0, transform, false)?;
            copy = temp.source[temp.entities[0].range.clone()].to_owned();
        }
        let removal = self.removal(node.range.clone());
        let insertion = before.map_or_else(
            || self.insertion(parent, &copy),
            |before| {
                let at = self.entities[before].range.start;
                (
                    at..at,
                    format!("{copy}{}\n", if self.format.legacy() { "," } else { "" }),
                )
            },
        );
        if removal.start < insertion.0.start && insertion.0.start < removal.end {
            return Ok(());
        }
        self.patch(vec![(removal, String::new()), insertion], true)
    }

    pub fn add_component(&mut self, index: usize, kind: &str) -> Result<(), String> {
        self.add_component_with_fields(index, kind, &[])
    }

    pub fn add_component_with_fields(
        &mut self,
        index: usize,
        kind: &str,
        fields: &[(&str, &str)],
    ) -> Result<(), String> {
        let node = &self.entities[index];
        if node.components.iter().any(|c| c.kind == kind) {
            return Ok(());
        }
        let entries = fields
            .iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>();
        let (at, text) = if self.format.legacy() {
            let value = format!(
                "{{ type: {}, properties: {{ {} }} }}",
                quoted(kind),
                entries.join(", ")
            );
            if let Some(at) = node.component_list {
                let prefix = if self.source[..at].trim_end().ends_with(['[', ',']) {
                    ""
                } else {
                    ","
                };
                (at, format!("{prefix}\n {value}\n"))
            } else {
                let prefix = if self.source[..node.insert].trim_end().ends_with(['{', ',']) {
                    ""
                } else {
                    ","
                };
                (node.insert, format!("{prefix}\n components: [{value}]\n"))
            }
        } else {
            let body = if entries.is_empty() {
                String::new()
            } else {
                format!("\n      {}\n    ", entries.join("\n      "))
            };
            let name = instance_name(kind, &node.components);
            (node.insert, format!("\n    {kind} {name} {{{body}}}\n"))
        };
        self.patch(vec![(at..at, text)], true)
    }

    pub fn remove_component(&mut self, index: usize, component: usize) -> Result<(), String> {
        let c = &self.entities[index].components[component];
        if self.format.legacy() && c.kind == "Transform2D" {
            return Err("Keep the legacy transform block".into());
        }
        self.patch(vec![(self.removal(c.range.clone()), String::new())], true)
    }

    pub fn prefab_source(&self, index: usize) -> String {
        let entity = &self.entities[index];
        let body = &self.source[entity.range.clone()];
        if self.format.legacy() {
            format!(
                "let prefab = {{ name: {}, root: {body} }};\n",
                quoted(&entity.name)
            )
        } else {
            format!("prefab{}\n{body}\n", if self.solid { " 3d" } else { "" })
        }
    }

    pub fn preview_field(
        &mut self,
        index: usize,
        component: Option<usize>,
        key: &str,
        value: String,
    ) -> Result<(), String> {
        let node = &self.entities[index];
        let (fields, insert) = component.map_or((node.fields.as_slice(), node.insert), |i| {
            let component = &node.components[i];
            (component.fields.as_slice(), component.insert)
        });
        self.patch(vec![self.value_patch(fields, insert, &[key], value)], false)
    }

    fn merge_entity(
        &mut self,
        target: usize,
        source: &Document,
        source_id: usize,
    ) -> Result<(), String> {
        let source_entity = &source.entities[source_id];
        for field in &source_entity.fields {
            self.write_field(
                target,
                None,
                &field.name,
                source.source[field.value.clone()].to_owned(),
            )?;
        }
        for component in &source_entity.components {
            self.add_component(target, &component.kind)?;
            let position = self.entities[target]
                .components
                .iter()
                .position(|c| c.kind == component.kind)
                .ok_or("Missing prefab component")?;
            for field in &component.fields {
                self.write_field(
                    target,
                    Some(position),
                    &field.name,
                    source.source[field.value.clone()].to_owned(),
                )?;
            }
        }
        Ok(())
    }

    pub fn apply_to_prefab(&self, index: usize, prefab: &mut Document) -> Result<(), String> {
        if self.format.legacy() || prefab.format.legacy() {
            return Err("Convert the prefab to v2 before applying overrides".into());
        }
        prefab.merge_entity(0, self, index)
    }

    pub fn revert_from_prefab(&mut self, index: usize, prefab: &Document) -> Result<(), String> {
        let mut revised = self.clone();
        let apply = (|| {
            let instance = self.entities[index].clone();
            let root = &prefab.entities[0];
            for field in &instance.fields {
                if matches!(field.name.as_str(), "at" | "position" | "pos") {
                    continue;
                }
                if let Some(value) = field_value(&root.fields, &prefab.source, &[&field.name]) {
                    revised.write_field(index, None, &field.name, value.to_owned())?;
                }
            }
            for (id, component) in instance.components.iter().enumerate() {
                let Some(base) = root.component(&component.kind) else {
                    continue;
                };
                for field in &component.fields {
                    if let Some(value) = field_value(&base.fields, &prefab.source, &[&field.name]) {
                        revised.write_field(index, Some(id), &field.name, value.to_owned())?;
                    }
                }
            }
            Ok::<_, String>(())
        })();
        apply?;
        self.patch(vec![(0..self.source.len(), revised.source)], true)
    }

    pub fn unpack_from(&mut self, index: usize, prefab: &Document) -> Result<(), String> {
        if self.format.legacy() || prefab.format.legacy() {
            return Err("Convert the prefab to v2 before unpacking it".into());
        }
        let node = &self.entities[index];
        let mut merged = prefab.clone();
        merged.rename(0, &node.name)?;
        merged.merge_entity(0, self, index)?;
        for child in self
            .entities
            .iter()
            .filter(|entity| entity.parent == Some(index))
        {
            let text = &self.source[child.range.clone()];
            merged.patch(vec![merged.insertion(Some(0), text)], false)?;
        }
        if self.solid {
            merged.set_place(0, node.place(&self.source), false)?;
        } else {
            merged.transform(0, node.transform(&self.source), false)?;
        }
        let root = &merged.entities[0];
        let mut fragment = merged.source[root.range.clone()].to_owned();
        if let Some(base) = &root.base_range {
            fragment.replace_range(
                base.start - root.range.start..base.end - root.range.start,
                "",
            );
        }
        self.patch(vec![(node.range.clone(), fragment)], true)
    }
}

#[derive(Debug)]
pub(super) struct SchemaField {
    pub name: String,
    pub value: String,
    pub range: Option<(f32, f32)>,
}

pub(super) fn behaviour_locations(source: &str) -> Vec<(String, usize, usize)> {
    let Ok(parser) = Parser::new(source) else {
        return Vec::new();
    };
    parser
        .tokens
        .iter()
        .enumerate()
        .filter_map(|(i, token)| {
            if !matches!(parser.text(i), "behaviour" | "behavior") {
                return None;
            }
            let name = parser.text(i + 1);
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return None;
            }
            let prefix = &source[..token.range.start];
            let line = prefix.bytes().filter(|&byte| byte == b'\n').count();
            let column = prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count();
            Some((name.to_owned(), line, column))
        })
        .collect()
}

pub(super) fn script_components(source: &str) -> Vec<(String, Vec<SchemaField>)> {
    let Ok(parser) = Parser::new(source) else {
        return Vec::new();
    };
    let mut components = Vec::new();
    for at in 0..parser.tokens.len() {
        // A behaviour declares its fields in a body or as parameters after its name.
        let declares = match parser.text(at) {
            "component" => parser.text(at + 2) == "{",
            "behaviour" | "behavior" => matches!(parser.text(at + 2), "{" | "("),
            _ => false,
        };
        if !declares {
            continue;
        }
        let name = parser.text(at + 1);
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))
        {
            continue;
        }
        let members = parser.members(at + 2);
        let mut fields = Vec::new();
        let mut range = None;
        let mut i = 0;
        while i + 2 < members.len() {
            let key = parser.text(members[i]);
            if key == "@range" && parser.text(members[i + 1]) == "(" {
                let group = members[i + 1];
                let close = parser.close(group);
                let raw = &source[parser.tokens[group].range.start..parser.tokens[close].range.end];
                range = vector(raw).filter(|v| v.x < v.y).map(|v| (v.x, v.y));
                i += 2;
                continue;
            }
            let kind = parser.text(members[i + 2]);
            if parser.text(members[i + 1]) != ":"
                || !key.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                i += 1;
                continue;
            }
            let default = match kind {
                "bool" => "false",
                "vec2" => "(0, 0)",
                "rect" | "Rect" => "(0, 0, 32, 32)",
                "color" | "Color" => "0xFFFFFF",
                "int" | "float" | "number" | "frames" => "0",
                _ => "\"\"",
            };
            let mut end = i + 3;
            let raw = if members
                .get(end)
                .is_some_and(|&token| parser.text(token) == "=")
                && end + 1 < members.len()
            {
                let a = members[end + 1];
                end += 2;
                while end < members.len() {
                    let next = members[end];
                    let prev = parser.close(members[end - 1]);
                    if matches!(parser.text(next), "," | ";")
                        || members.get(end + 1).is_some_and(|&n| parser.text(n) == ":")
                        || source[parser.tokens[prev].range.end..parser.tokens[next].range.start]
                            .contains('\n')
                    {
                        break;
                    }
                    end += 1;
                }
                &source[parser.tokens[a].range.start
                    ..parser.tokens[parser.close(members[end - 1])].range.end]
            } else {
                default
            };
            fields.push(SchemaField {
                name: key.to_owned(),
                value: raw.to_owned(),
                range: range.take(),
            });
            i = end;
        }
        components.push((name.to_owned(), fields));
    }
    components
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_document_follows_its_file_unless_it_was_edited() {
        let text = |x: u32| format!("scene 3d\nentity A {{\n  at: ({x}, 0, 0)\n}}\n");
        let mut document = Document::parse("A.scene.hor".into(), text(1)).unwrap();
        assert_eq!(document.follow_file(text(1)), Ok(false));
        assert!(document.follow_file("scene 3d\nentity A {".into()).is_err(), "it is only half written");
        assert_eq!((&*document.source, document.dirty()), (&*text(1), false));
        assert_eq!(document.follow_file(text(2)), Ok(true));
        assert_eq!((&*document.source, document.dirty()), (&*text(2), false));
        document.undo();
        assert_eq!((&*document.source, document.dirty()), (&*text(1), true));
        assert!(document.follow_file(text(3)).is_err(), "the own change would be lost");
        assert_eq!(document.follow_file(text(1)), Ok(false));
        assert!(!document.dirty(), "the other program wrote the same");
    }

    use super::*;

    fn doc(source: &str) -> Document {
        Document::parse("test.scene.hor".into(), source.into()).unwrap()
    }

    #[test]
    fn a_line_knows_its_entity_and_an_entity_its_line() {
        let document = doc(
            "scene 2d\n\nentity One {\n  at: (0, 0)\n  entity Inside {\n    at: (1, 1)\n  }\n}\n\nentity Two { at: (2, 2) }\nentity Three {\n}",
        );
        let named = |line| {
            let id = document.entity_at_line(line)?;
            Some(document.entities[id].name.as_str())
        };
        let found: Vec<_> = (0..14).map(named).collect();
        assert_eq!(
            found,
            [
                None,
                None,
                Some("One"),
                Some("One"),
                Some("Inside"),
                Some("Inside"),
                Some("Inside"),
                Some("One"),
                None,
                Some("Two"),
                Some("Three"),
                Some("Three"),
                None,
                None,
            ]
        );
        let one_by_one: Vec<_> = (0..document.entities.len())
            .map(|id| document.line_of(id))
            .collect();
        assert_eq!(document.entity_lines(), one_by_one);
        assert_eq!(one_by_one, [2, 4, 9, 10]);
    }

    #[test]
    fn a_behaviours_parameters_are_its_fields() {
        let source = "behaviour Hero(\n    @range(80, 260) walk_speed: f32 = 145,\n    jump_velocity: f32 = 375,\n) for prefabs.player {\n    var facing: f32 = 1.0;\n}\n";
        let found = script_components(source);
        let fields: Vec<_> = found[0]
            .1
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str(), field.range))
            .collect();
        assert_eq!(found[0].0, "Hero");
        assert_eq!(
            fields,
            [
                ("walk_speed", "145", Some((80.0, 260.0))),
                ("jump_velocity", "375", None),
            ]
        );
    }

    #[test]
    fn a_component_on_the_line_of_a_field_is_not_part_of_its_value() {
        let input = "scene 3d\nentity Lamp { at: (0, 3, 0), OmniLight3D light { range: 6 } }\nentity Cup { at: (1, 0, 0), Collider3D { } }\n";
        let mut document = Document::parse("Test.scene.hor".into(), input.into()).unwrap();
        assert_eq!(document.entities[0].place(&document.source).position, Vec3::new(0.0, 3.0, 0.0));
        assert_eq!(document.entities[1].place(&document.source).position, Vec3::X);
        // Moving it used to write over its light.
        document.write_field(0, None, "at", "(0, 4, 0)".into()).unwrap();
        assert_eq!(document.source, input.replace("(0, 3, 0)", "(0, 4, 0)"));
    }

    #[test]
    fn scene_and_prefab_v2_preserve_comments_and_unknown_fields() {
        let input = "// header\nscene 2d {\n entity Root {\n  // position\n  at: (10, 4)\n  component Sprite2D { texture: \"hero.png\" }\n }\n}";
        let mut document = doc(input);
        let mut t = document.entities[0].transform(&document.source);
        t.position.x = 12.0;
        document.transform(0, t, true).unwrap();
        assert_eq!(document.source, input.replace("(10, 4)", "(12, 4)"));
        document.undo();
        assert_eq!(document.source, input);
        document.redo();
        assert_eq!(
            document.entities[0].transform(&document.source).position.x,
            12.0
        );
        let prefab = doc("prefab Player { entity Player : \"base.prefab.hor\" { at: (1, 2) } }");
        assert_eq!(prefab.format, Format::Prefab);
        assert_eq!(prefab.entities[0].base.as_deref(), Some("base.prefab.hor"));
    }

    #[test]
    fn reparent_preserves_world_position_and_undo() {
        let mut document = doc(
            "scene 2d { entity Child { at: (7, 5) } entity Parent { at: (3, 2) rotation: 0.5 scale: (2, 2) } }",
        );
        document.reparent(0, Some(1), None, false).unwrap();
        assert_eq!(document.entities[1].parent, Some(0));
        assert!(document.world(1).translation.distance(Vec2::new(7.0, 5.0)) < 0.001);
        document.undo();
        assert_eq!(document.entities[0].parent, None);
    }

    #[test]
    fn a_place_in_3d_is_written_as_little_as_it_changed_and_undone() {
        let input = "scene 3d\n\n// the hall\nentity Box {\n  at: (1, 2, 3) // here\n  PrototypeBlock3D block { }\n}\n";
        let mut document = doc(input);
        assert!(document.is_3d());
        let mut place = document.entities[0].place(&document.source);
        assert_eq!(place.position, Vec3::new(1.0, 2.0, 3.0));
        place.position.y = 2.5;
        document.set_place(0, place, true).unwrap();
        assert_eq!(document.source, input.replace("(1, 2, 3)", "(1, 2.5, 3)"));
        place.scale = Vec3::splat(2.0);
        document.set_place(0, place, true).unwrap();
        assert_eq!(document.entities[0].place(&document.source), place);
        document.undo();
        document.undo();
        assert_eq!(document.source, input);
    }

    #[test]
    fn reparenting_in_3d_keeps_the_place_in_the_world() {
        let input = "scene 3d\nentity Child {\n  at: (7, 5, -2)\n  rotation: (10, 20, 30)\n}\nentity Parent {\n  at: (3, 2, 1)\n  rotation: (0, 90, 0)\n  scale: (2, 2, 2)\n}\n";
        let mut document = doc(input);
        let before = document.world3(0);
        document.reparent(0, Some(1), None, false).unwrap();
        let child = document.entities.iter().position(|node| node.name == "Child").unwrap();
        assert!(document.entities[child].parent.is_some());
        let after = document.world3(child);
        assert!(before.abs_diff_eq(after, 1e-3), "{before} became {after}");
        document.undo();
        assert_eq!(document.source, input);
    }

    #[test]
    fn what_is_made_in_3d_has_a_name_of_its_own() {
        let mut document = doc("scene 3d\n");
        for _ in 0..3 {
            document.create_3d(None, "Block", Some(("PrototypeBlock3D", "")), Vec3::Y, None).unwrap();
        }
        let names: Vec<_> = document.entities.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["Block", "Block2", "Block3"]);
        assert_eq!(document.entities[2].place(&document.source).position, Vec3::Y);
        document.duplicate(0).unwrap();
        let mut names: Vec<_> = document.entities.iter().map(|node| node.name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4);
    }

    #[test]
    fn a_new_3d_scene_and_prefab_are_3d() {
        let root = std::env::temp_dir().join(format!("hex-new-3d-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        for prefab in [false, true] {
            assert!(Document::new_file(&root, prefab, true).unwrap().is_3d());
            assert!(!Document::new_file(&root, prefab, false).unwrap().is_3d());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn script_schema_keeps_range_and_defaults() {
        let schemas = script_components(
            "behaviour Movement { @range(0, 20) speed: float = 4, active: bool, offset: vec2 }",
        );
        assert_eq!(schemas[0].0, "Movement");
        let fields = &schemas[0].1;
        assert_eq!(fields[0].range, Some((0.0, 20.0)));
        assert_eq!(
            (
                fields[0].value.as_str(),
                fields[1].value.as_str(),
                fields[2].value.as_str()
            ),
            ("4", "false", "(0, 0)")
        );
    }

    #[test]
    fn unpack_materializes_children_and_preserves_instance_edits() {
        let prefab = doc(
            "prefab Sprite { entity Base { component Sprite2D { size: (10, 10) } entity Glow {} } }",
        );
        let mut scene = doc(
            "scene 2d { entity Instance : \"sprite.prefab.hor\" { at: (2, 3) component Sprite2D { size: (20, 30) } } }",
        );
        scene.unpack_from(0, &prefab).unwrap();
        assert!(scene.entities[0].base.is_none());
        assert_eq!(scene.entities[0].name, "Instance");
        assert_eq!(scene.entities[1].parent, Some(0));
        assert_eq!(
            field_value(
                &scene.entities[0].components[0].fields,
                &scene.source,
                &["size"]
            ),
            Some("(20, 30)")
        );
        scene.undo();
        assert!(scene.entities[0].base.is_some());
    }

    #[test]
    fn legacy_and_round_trip_save() {
        static ID: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hex-engine-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("legacy.scene.hor");
        let source = "#define scene\nlet scene = { entities: [{ name: \"Hero\", transform_2d: { pos: vec(1, 5) }, children: [{ name: \"Light\" }] }] };";
        fs::write(&path, source).unwrap();
        let mut document = Document::load(&path).unwrap();
        assert_eq!(document.entities[1].parent, Some(0));
        assert_eq!(
            document.entities[0].transform(&document.source).position,
            Vec2::new(1.0, 5.0)
        );
        document.rename(1, "Glow").unwrap();
        document.save().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            source.replace("Light", "Glow")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
