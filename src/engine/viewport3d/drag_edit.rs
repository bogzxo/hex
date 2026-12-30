use glam::{Vec3, Vec4};
use horizon::components3d::{AudioArea3D, AudioSource3D, OmniLight3D, PrototypeBlock3D, SpotLight3D, Water3D};
use horizon::scene::{ComponentId, World};

use super::{Document, Viewport3D, document};

/// The authored state that a viewport drag started from.
pub(super) struct DragEdit {
    before: String,
    revision: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum FieldValue {
    Number(f32),
    Angle(f32),
    Size(Vec3),
    Opening(Vec4),
}

impl FieldValue {
    pub(super) fn text(self) -> String {
        match self {
            Self::Number(value) => format!("{value:.2}"),
            Self::Angle(value) => format!("{value:.2}deg"),
            Self::Size(size) => document::triple(size),
            Self::Opening(opening) => document::quadruple(opening),
        }
    }

    pub(super) fn number(self) -> Option<f32> {
        match self {
            Self::Number(value) | Self::Angle(value) => Some(value),
            Self::Size(_) | Self::Opening(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct FieldPreview {
    pub(super) entity: usize,
    pub(super) component: usize,
    pub(super) field: &'static str,
    pub(super) value: FieldValue,
}

impl FieldPreview {
    pub(super) fn authored(self) -> (usize, usize, &'static str, String) {
        (self.entity, self.component, self.field, self.value.text())
    }

    pub(super) fn matches(self, entity: usize, component: Option<usize>, field: &str) -> bool {
        self.entity == entity && Some(self.component) == component && self.field == field
    }

    pub(super) fn take(self, view: &mut Viewport3D, document: &Document) -> Option<RenderPreview> {
        let component = view.scene.components_of(document, self.entity).get(self.component).copied().flatten()?;
        let before = swap_value(&mut view.scene.world, component, self.field, self.value)?;
        Some(RenderPreview { component, field: self.field, before })
    }
}

pub(super) struct RenderPreview {
    component: ComponentId,
    field: &'static str,
    before: FieldValue,
}

impl RenderPreview {
    pub(super) fn restore(self, world: &mut World) {
        swap_value(world, self.component, self.field, self.before);
    }
}

fn swap_value(world: &mut World, component: ComponentId, field: &str, value: FieldValue) -> Option<FieldValue> {
    let number = |target: &mut f32, value| FieldValue::Number(std::mem::replace(target, value));
    match (field, value) {
        ("range", FieldValue::Number(value)) => {
            if let Some(light) = world.component_mut::<OmniLight3D>(component) {
                Some(number(&mut light.range, value))
            } else {
                Some(number(&mut world.component_mut::<SpotLight3D>(component)?.range, value))
            }
        }
        ("outer_angle", FieldValue::Angle(value)) => {
            let light = world.component_mut::<SpotLight3D>(component)?;
            Some(FieldValue::Angle(std::mem::replace(&mut light.outer_angle, value)))
        }
        ("min_distance", FieldValue::Number(value)) => Some(number(&mut world.component_mut::<AudioSource3D>(component)?.min_distance, value)),
        ("max_distance", FieldValue::Number(value)) => Some(number(&mut world.component_mut::<AudioSource3D>(component)?.max_distance, value)),
        ("fade", FieldValue::Number(value)) => Some(number(&mut world.component_mut::<AudioArea3D>(component)?.fade, value)),
        ("size", FieldValue::Size(value)) => {
            let field = if let Some(block) = world.component_mut::<PrototypeBlock3D>(component) {
                &mut block.size
            } else if let Some(water) = world.component_mut::<Water3D>(component) {
                &mut water.size
            } else {
                &mut world.component_mut::<AudioArea3D>(component)?.size
            };
            Some(FieldValue::Size(std::mem::replace(field, value)))
        }
        ("opening", FieldValue::Opening(value)) => {
            let block = world.component_mut::<PrototypeBlock3D>(component)?;
            Some(FieldValue::Opening(std::mem::replace(&mut block.opening, value)))
        }
        _ => None,
    }
}

impl DragEdit {
    pub(super) fn new(document: &Document, before: String) -> Self {
        Self { before, revision: document.revision() }
    }

    pub(super) fn matches(&self, document: &Document) -> bool {
        self.revision == document.revision()
    }

    pub(super) fn write_live(&mut self, document: &mut Document, write: impl FnOnce(&mut Document) -> Result<(), String>) -> Result<(), String> {
        let result = write(document);
        self.revision = document.revision();
        result
    }

    pub(super) fn finish(
        self,
        document: &mut Document,
        keep: bool,
        commit: impl FnOnce(&mut Document) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.matches(document) {
            return Ok(());
        }
        let result = if keep { commit(document) } else { Ok(()) };
        if keep && result.is_ok() {
            document.finish_edit(self.before);
        } else if self.before != document.source {
            document.cancel_edit(self.before);
        }
        result
    }
}
