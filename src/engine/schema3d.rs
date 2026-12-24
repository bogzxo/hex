//! What the inspector knows about the components of a 3D document, asked of the engine's own registry, so that a
//! field it gets there is here too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use horizon::assets2d::{PropertyKind, Registry, SpawnContext, SpawnReport};
use horizon::hidl::Value;
use horizon::scene::{Spatial, Transform3D, World};

use super::document::{quoted, triple};
use super::inspector::Kind;

pub(super) struct Field {
    pub name: String,
    pub kind: PropertyKind,
    /// What the engine takes when the file leaves it out, as a file has it.
    pub value: String,
}

type Fields = Option<Rc<[Field]>>;

thread_local! {
    static REGISTRY: Registry = Registry::standard();
    static KNOWN: RefCell<HashMap<String, Fields>> = RefCell::default();
    static KINDS: Rc<[String]> = REGISTRY.with(|registry| {
        let names = registry.components().into_iter().map(|component| component.short_name);
        let mut names: Vec<_> = names.filter(|name| name.ends_with("3D")).collect();
        // What a scene is mostly made of comes first.
        let first = ["PrototypeBlock3D", "NaniteMesh3D", "Material3D", "OmniLight3D", "SpotLight3D", "DirectionalLight3D"];
        names.sort_by_key(|name| (first.iter().position(|kind| kind == name).unwrap_or(first.len()), name.clone()));
        names.dedup();
        names.into()
    });
}

/// The components an entity of a 3D document can have.
pub(super) fn components() -> Rc<[String]> {
    KINDS.with(Rc::clone)
}

/// The fields of a component with their defaults, `None` for a script or anything else the engine doesn't know.
pub(super) fn fields(component: &str) -> Fields {
    if !component.ends_with("3D") {
        return None;
    }
    if let Some(fields) = KNOWN.with_borrow(|known| known.get(component).cloned()) {
        return fields;
    }
    let fields: Fields = REGISTRY.with(|registry| {
        let kinds = registry.properties(component)?;
        let mut world = World::new();
        let id = world.spawn("");
        world.set_spatial(id, Spatial::D3(Transform3D::default()));
        let (mut ctx, mut report) = (SpawnContext::new(None), SpawnReport::default());
        registry.add_component(&mut world, id, &mut ctx, component, &vec![], &mut report);
        let values = registry.read_component(&world, id, component)?;
        let fields = kinds.into_iter().filter_map(|property| {
            let (_, value) = values.iter().find(|(name, _)| name == property.name)?;
            Some(Field { name: property.name.to_owned(), kind: property.kind, value: written(value, property.kind) })
        });
        Some(fields.collect())
    });
    KNOWN.with_borrow_mut(|known| known.insert(component.to_owned(), fields.clone()));
    fields
}

/// The fields in which `component` is not as the engine makes it, as a file has them.
pub(super) fn changed<C: horizon::scene::Component>(kind: &str, component: C) -> Vec<(String, String)> {
    let Some(known) = fields(kind) else { return Vec::new() };
    let mut world = World::new();
    let id = world.spawn("");
    world.add(id, component);
    let values = REGISTRY.with(|registry| registry.read_component(&world, id, kind)).unwrap_or_default();
    let text = known.iter().filter_map(|field| {
        let (_, value) = values.iter().find(|(name, _)| *name == field.name)?;
        let value = written(value, field.kind);
        (value != field.value).then(|| (field.name.clone(), value))
    });
    text.collect()
}

pub(super) fn field<R>(component: &str, name: &str, read: impl FnOnce(&Field) -> R) -> Option<R> {
    fields(component)?.iter().find(|field| field.name == name).map(read)
}

/// What somebody should know who adds a component: a line for the inspector, and what it says at the pointer.
pub(super) fn note(component: &str) -> Option<(&'static str, &'static str)> {
    match component {
        "ReflectionProbe3D" => Some((
            "Has no effect yet",
            "The renderer doesn't capture its box yet. It is saved, and works once the renderer does.",
        )),
        _ => None,
    }
}

/// How the inspector edits a field.
pub(super) fn editor(kind: PropertyKind) -> Kind {
    match kind {
        PropertyKind::Float | PropertyKind::Angle | PropertyKind::Int => Kind::Number,
        PropertyKind::Bool => Kind::Toggle,
        PropertyKind::Text | PropertyKind::Array => Kind::Text,
        PropertyKind::Vec2 => Kind::Pair,
        PropertyKind::Vec3 | PropertyKind::Euler => Kind::Triple,
        PropertyKind::Vec4 => Kind::Rect,
        PropertyKind::Color => Kind::Color,
        PropertyKind::Asset => Kind::Reference,
        PropertyKind::Choice(_) => Kind::Choice,
    }
}

/// The words a field takes, if it takes only some.
pub(super) fn choices(component: &str, name: &str) -> Option<&'static [&'static str]> {
    field(component, name, |field| match field.kind {
        PropertyKind::Choice(words) => Some(words),
        _ => None,
    })?
}

fn written(value: &Value, kind: PropertyKind) -> String {
    match value {
        Value::Bool(on) => on.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Measure(number, unit) => format!("{number}{}", unit.ending()),
        Value::String(word) if matches!(kind, PropertyKind::Choice(_)) => word.to_string(),
        Value::String(text) => quoted(text),
        Value::Vector(v) => match (kind, &v[..]) {
            (PropertyKind::Color, [rgb @ .., a]) if rgb.len() == 3 && v.iter().all(|c| (0.0..=1.0).contains(c)) => {
                let byte = |c: &f32| (c * 255.0).round() as u8;
                let mut hex = String::from("0x");
                let alpha = (*a < 1.0).then_some(a);
                rgb.iter().chain(alpha).for_each(|c| hex.push_str(&format!("{:02x}", byte(c))));
                hex
            }
            (_, [x, y, z]) => triple(glam::Vec3::new(*x, *y, *z)),
            (_, all) => format!("({})", all.iter().map(f32::to_string).collect::<Vec<_>>().join(", ")),
        },
        Value::Array(list) => {
            format!("[{}]", list.iter().map(|value| written(value, kind)).collect::<Vec<_>>().join(", "))
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_different_is_written() {
        let copper = horizon::components3d::Material3D {
            base_color: glam::Vec4::new(1.0, 0.5, 0.0, 1.0),
            metallic: 1.0,
            ..Default::default()
        };
        let text = changed("Material3D", copper);
        assert_eq!(text, [("base_color", "0xff8000"), ("metallic", "1")].map(|(a, b)| (a.to_owned(), b.to_owned())));
    }

    #[test]
    fn a_block_has_the_engines_fields_and_defaults() {
        let value = |name: &str| field("PrototypeBlock3D", name, |field| field.value.clone());
        assert_eq!(value("collide").as_deref(), Some("true"));
        assert_eq!(value("shape").as_deref(), Some("box"));
        assert!(value("size").is_some_and(|size| size.matches(',').count() == 2));
        assert!(choices("PrototypeBlock3D", "shape").is_some_and(|words| words.contains(&"wedge")));
        assert_eq!(field("OmniLight3D", "color", |field| editor(field.kind)), Some(Kind::Color));
        assert!(fields("Mover").is_none());
        assert_eq!(components()[0], "PrototypeBlock3D");
        // A note about something that isn't there helps nobody.
        assert!(note("ReflectionProbe3D").is_some() && fields("ReflectionProbe3D").is_some());
    }
}
