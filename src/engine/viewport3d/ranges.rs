//! Viewport outlines and single-step edits for local lights and spatial sounds.

use std::f32::consts::TAU;
use std::time::Instant;

use glam::{Affine3A, Vec2, Vec3};
use horizon::components3d::{AudioArea3D, AudioSource3D, OmniLight3D, SpotLight3D};
use horizon::core::diagnostics::SlowRender;
use horizon::scene_view::CameraSight;
use horizon_core::{Color, Rect};
use horizon_ui::overlay::{Form, Handle, HandleForm, Handles, Knob, SceneLabel, Shape, plane_meets, secondary_ink, stepped};
use horizon_ui::Cursor;

use super::{EngineWorkspaceView, Grasp, OverScene, SLOW_STEP, Viewport3D};
use super::super::{document, markers3d};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Grip {
    component: usize,
    field: &'static str,
    axis: Option<usize>,
}

#[derive(Clone, Copy)]
enum Value {
    Distance { least: f32, most: f32 },
    Angle { reach: f32, least: f32 },
    Size { size: Vec3, axis: usize, metres_per_unit: f32 },
}

#[derive(Clone, Copy, PartialEq)]
enum Preview {
    Number(f32),
    Angle(f32),
    Size(Vec3),
}

impl Preview {
    fn text(self) -> String {
        match self {
            Self::Number(value) => format!("{value:.2}"),
            Self::Angle(value) => format!("{value:.2}deg"),
            Self::Size(size) => document::triple(size),
        }
    }

    fn number(self) -> Option<f32> {
        match self {
            Self::Number(value) | Self::Angle(value) => Some(value),
            Self::Size(_) => None,
        }
    }
}

impl Value {
    fn read(self, amount: f32, grid: Option<f32>) -> Option<(Preview, String)> {
        if !amount.is_finite() {
            return None;
        }
        Some(match self {
            Self::Distance { least, most } => {
                let metres = stepped(amount, grid).clamp(least, most);
                (Preview::Number(metres), format!("{metres:.2} m"))
            }
            Self::Angle { reach, least } => {
                let angle = (amount / reach).clamp(0.0, 1.0).asin().to_degrees();
                let angle = stepped(angle, grid.map(|_| 1.0)).clamp(least, 89.0);
                (Preview::Angle(angle), format!("{angle:.2}°"))
            }
            Self::Size { mut size, axis, metres_per_unit } => {
                let metres = stepped(amount * 2.0, grid).max(0.01);
                size[axis] = metres / metres_per_unit;
                (Preview::Size(size), format!("{metres:.2} m"))
            }
        })
    }
}

#[derive(Clone, Copy)]
struct Range {
    grip: Option<Grip>,
    label: &'static str,
    at: Vec3,
    along: Vec3,
    value: f32,
    edit: Value,
    ink: Color,
}

impl Range {
    fn end(&self) -> Vec3 {
        self.at + self.along * self.value
    }

    fn handle<Id: Copy + PartialEq>(&self, sight: &CameraSight, into: &mut Handles<Id>, id: impl Fn(Grip) -> Id) {
        let Some((grip, at)) = self.grip.zip(sight.on_screen(self.end())) else { return };
        into.push(Handle {
            id: id(grip),
            name: self.label.into(),
            form: HandleForm::Knob { at, knob: Knob::Round, size: 5.0 },
            ink: self.ink,
            cursor: Cursor::Grab,
        });
    }
}

pub(super) struct Drag {
    index: usize,
    range: Range,
    revision: u64,
    before: String,
    offset: f32,
    plane: Vec3,
    preview: Option<Preview>,
    written: Option<Preview>,
    large: bool,
    pub(super) says: String,
}

impl Drag {
    pub(super) fn grip(&self) -> Option<Grip> {
        self.range.grip
    }
}

fn circle(at: Vec3, across: Vec3, up: Vec3, radius: f32, ink: Color) -> Shape {
    let places = (0..40).map(|step| {
        let (sin, cos) = (step as f32 * TAU / 40.0).sin_cos();
        at + (across * cos + up * sin) * radius
    }).collect();
    Shape::new(Form::Line { places, is_closed: true }).lined(1.5, ink)
}

fn cone(at: Vec3, ahead: Vec3, right: Vec3, up: Vec3, reach: f32, angle: f32, ink: Color, into: &mut Vec<Shape>) {
    let (sin, cos) = angle.to_radians().sin_cos();
    let base = at + ahead * reach * cos;
    let radius = reach * sin;
    into.push(circle(base, right, up, radius, ink));
    for side in [right, -right, up, -up] {
        into.push(Shape::new(Form::Line { places: vec![at, base + side * radius], is_closed: false }).lined(1.5, ink));
    }
}

impl EngineWorkspaceView {
    pub(super) fn resized_audio_area(&self, view: &Viewport3D) -> Option<usize> {
        let drag = view.range_drag.as_ref().filter(|drag| drag.preview.is_some())?;
        let document = self.document.as_ref().filter(|document| document.revision() == drag.revision)?;
        let component = document.entities.get(drag.index)?.components.get(drag.grip()?.component)?;
        (component.kind == "AudioArea3D").then_some(drag.index)
    }

    fn ranges(&self, view: &Viewport3D, sight: &CameraSight, into: &mut Vec<Shape>) -> Vec<Range> {
        let Some((document, index)) = self.document.as_ref().zip(self.selected()) else { return vec![] };
        let Some(node) = document.entities.get(index) else { return vec![] };
        let Some(entity) = view.scene.id_of(index) else { return vec![] };
        let world = &view.scene.world;
        let Some(place) = world.world_matrix(entity) else { return vec![] };
        let (_, turn, at) = place.to_scale_rotation_translation();
        let (ahead, right, up) = (turn * Vec3::NEG_Z, turn * Vec3::X, turn * Vec3::Y);
        let (camera_right, camera_up) = (sight.camera().rotation() * Vec3::X, sight.camera().rotation() * Vec3::Y);
        let bulb = markers3d::light_ink();
        let sound = markers3d::sound_ink();
        let preview = |kind: &str, field| {
            let drag = view.range_drag.as_ref().filter(|drag| drag.index == index && drag.revision == document.revision())?;
            let grip = drag.grip()?;
            (grip.field == field && node.components.get(grip.component)?.kind == kind).then_some(drag.preview).flatten()
        };
        let number = |kind, field, usual| preview(kind, field).and_then(Preview::number).unwrap_or(usual);
        let mut ranges = Vec::new();
        let mut add = |kind: &str, field, label, at, along, value: f32, edit, ink| {
            if !value.is_finite() {
                return;
            }
            let axis = if let Value::Size { axis, .. } = edit { Some(axis) } else { None };
            let component = node.components.iter().position(|component| component.kind == kind);
            let grip = component.filter(|_| !node.locked(&document.source) && !self.running).map(|component| Grip { component, field, axis });
            ranges.push(Range { grip, label, at, along, value, edit, ink });
        };
        let metres = |least, most| Value::Distance { least, most };
        let outline = |reach, ink| Shape::new(Form::Ellipsoid { place: Affine3A::from_translation(at), half: Vec3::splat(reach) }).lined(1.5, ink);
        if let Some(light) = world.get::<OmniLight3D>(entity).filter(|light| light.range.is_finite() && light.range > 0.0) {
            let range = number("OmniLight3D", "range", light.range);
            into.push(outline(range, bulb));
            add("OmniLight3D", "range", "Light Range", at, camera_right, range, metres(0.01, f32::MAX), bulb);
        }
        if let Some(light) = world.get::<SpotLight3D>(entity).filter(|light| light.range.is_finite() && light.range > 0.0) {
            let range = number("SpotLight3D", "range", light.range);
            let outer = number("SpotLight3D", "outer_angle", light.outer_angle).clamp(0.1, 89.0);
            if outer.is_finite() {
                cone(at, ahead, right, up, range, outer, bulb, into);
                add("SpotLight3D", "range", "Light Range", at, ahead, range, metres(0.01, f32::MAX), bulb);
                let base = at + ahead * range * outer.to_radians().cos();
                let least = if light.inner_angle.is_finite() { light.inner_angle.clamp(0.1, 89.0) } else { 0.1 };
                add("SpotLight3D", "outer_angle", "Outer Cone Angle", base, right, range * outer.to_radians().sin(),
                    Value::Angle { reach: range, least }, bulb);
            }
        }
        if let Some(source) = world.get::<AudioSource3D>(entity).filter(|source| source.spatialize) {
            let near = number("AudioSource3D", "min_distance", source.min_distance).max(0.0);
            let far = number("AudioSource3D", "max_distance", source.max_distance).max(near);
            if far.is_finite() {
                if source.cone_angle.is_finite() && source.cone_angle < 360.0 {
                    let half = (source.cone_angle * 0.5).max(0.1);
                    cone(at, ahead, right, up, far, half, sound, into);
                    cone(at, ahead, right, up, near, half, secondary_ink(sound), into);
                    add("AudioSource3D", "max_distance", "Maximum Sound Distance", at, ahead, far, metres(near, f32::MAX), sound);
                    add("AudioSource3D", "min_distance", "Full Volume Distance", at, ahead, near, metres(0.0, far), sound);
                } else {
                    into.push(outline(far, sound));
                    if near > 0.0 {
                        into.push(outline(near, secondary_ink(sound)));
                    }
                    add("AudioSource3D", "max_distance", "Maximum Sound Distance", at, camera_up, far, metres(near, f32::MAX), sound);
                    add("AudioSource3D", "min_distance", "Full Volume Distance", at, camera_right, near, metres(0.0, far), sound);
                }
            }
        }
        if let Some(mut area) = world.get::<AudioArea3D>(entity).cloned() {
            let size = preview("AudioArea3D", "size");
            if let Some(Preview::Size(size)) = size {
                area.size = size;
            }
            let fade = preview("AudioArea3D", "fade");
            if let Some(Preview::Number(fade)) = fade {
                area.fade = fade;
            }
            if size.is_some() || fade.is_some() {
                into.extend(markers3d::audio_area_shapes(&area, place.into(), sound, true));
            }
            let Some((pose, half)) = area.outline(place) else { return ranges };
            for (axis, direction) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
                let along = pose.transform_vector3(direction);
                let size = area.size.abs();
                let edit = Value::Size { size, axis, metres_per_unit: half[axis] * 2.0 / size[axis] };
                let label = ["Audio Area Width", "Audio Area Height", "Audio Area Depth"][axis];
                add("AudioArea3D", "size", label, at, along, half[axis], edit, sound);
            }
            if area.fade > 0.0 {
                add("AudioArea3D", "fade", "Audio Area Fade", at - right * half.x, -right, area.fade, metres(0.0, f32::MAX), sound);
            }
        }
        ranges
    }

    pub(super) fn lay_ranges(&self, view: &Viewport3D, sight: &CameraSight, over: &mut OverScene) {
        let mut shapes = Vec::new();
        let held = view.range_drag.as_ref().and_then(Drag::grip);
        for range in self.ranges(view, sight, &mut shapes) {
            range.handle(sight, &mut over.handles, Grasp::Range);
            if (held.is_none() || held != range.grip) && let Some((_, text)) = range.edit.read(range.value, None) {
                over.labels.push(SceneLabel { at: range.end(), offset: Vec2::new(0.0, -14.0), text });
            }
        }
        for shape in shapes {
            over.shapes.push(shape);
        }
    }

    pub(super) fn grab_range(&mut self, point: Vec2, area: Rect) -> bool {
        let Some(index) = self.selected() else { return false };
        let Some(document) = self.document.as_ref() else { return false };
        let found = {
            let view = self.view3d.borrow();
            view.as_ref().and_then(|view| {
                let sight = view.stage.sight(area);
                let ranges = self.ranges(view, &sight, &mut Vec::new());
                let mut handles = Handles::default();
                for range in &ranges {
                    range.handle(&sight, &mut handles, |id| id);
                }
                let handle = handles.at(point)?;
                let range = ranges.into_iter().find(|range| range.grip == Some(handle.id))?;
                Some((range, sight.ray(point)))
            })
        };
        let Some((range, ray)) = found else { return false };
        let Some(plane) = (ray.1 - range.along * ray.1.dot(range.along)).try_normalize() else { return false };
        let Some(start) = plane_meets(ray, range.end(), plane) else { return false };
        let revision = document.revision();
        let before = document.source.clone();
        let offset = (start - range.end()).dot(range.along);
        if let Some(view) = self.view3d.get_mut() {
            view.range_drag = Some(Drag { index, range, revision, before, offset, plane, preview: None, written: None, large: false, says: String::new() });
        }
        true
    }

    pub(super) fn pull_range(&mut self, point: Vec2, area: Rect, free: bool) -> bool {
        let Some((document, view)) = self.document.as_mut().zip(self.view3d.get_mut().as_mut()) else { return false };
        let Some(drag) = &mut view.range_drag else { return false };
        let _slow = SlowRender::scope("a viewport range handle", "drag");
        if document.revision() != drag.revision {
            view.range_drag = None;
            return true;
        }
        let range = drag.range;
        let Some(to) = plane_meets(view.stage.ray(point, area), range.end(), drag.plane) else { return true };
        let value = (to - range.at).dot(range.along) - drag.offset;
        let Some((value, says)) = range.edit.read(value, view.grid.filter(|_| !free)) else { return true };
        (drag.preview, drag.says) = (Some(value), says);
        self.hover = Some(point);
        if !drag.large && drag.written != drag.preview && let Some(grip) = drag.grip() {
            let began = Instant::now();
            let result = document.preview_field(drag.index, Some(grip.component), grip.field, value.text());
            drag.large = began.elapsed() > SLOW_STEP;
            drag.revision = document.revision();
            if result.is_ok() {
                drag.written = Some(value);
            }
            self.result(result);
        }
        true
    }

    pub(in crate::engine) fn end_range(&mut self, keep: bool) -> bool {
        let Some(drag) = self.view3d.get_mut().as_mut().and_then(|view| view.range_drag.take()) else { return false };
        if let Some(document) = self.document.as_mut().filter(|document| document.revision() == drag.revision) {
            if keep {
                let result = if drag.written != drag.preview && let Some((grip, value)) = drag.grip().zip(drag.preview) {
                    document.preview_field(drag.index, Some(grip.component), grip.field, value.text())
                } else {
                    Ok(())
                };
                if result.is_ok() {
                    document.finish_edit(drag.before);
                } else {
                    document.cancel_edit(drag.before);
                }
                self.result(result);
            } else {
                document.cancel_edit(drag.before);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::script_saved_tests::Shown;
    use super::*;

    fn drag_points(shown: &Shown, label: &str, change: impl FnOnce(Range) -> f32) -> (Vec2, Vec2) {
        let editor = shown.view();
        let view = editor.view3d.borrow();
        let view = view.as_ref().unwrap();
        let sight = view.stage.sight(Shown::BOUNDS);
        let ranges = editor.ranges(view, &sight, &mut Vec::new());
        let range = ranges.into_iter().find(|range| range.label == label).unwrap();
        let to = range.end() + range.along * change(range);
        (sight.on_screen(range.end()).unwrap(), sight.on_screen(to).unwrap())
    }

    #[test]
    fn dragging_a_light_range_is_one_step_of_undo() {
        let source = "scene 3d\nentity Lamp {\n    OmniLight3D lamp { range: 8 },\n}\n";
        let mut shown = Shown::new(source);
        shown.look();
        let area = Shown::BOUNDS;
        let (from, to) = drag_points(&shown, "Light Range", |_| 3.0);
        assert!(shown.view_mut().grab_range(from, area));
        assert!(shown.view_mut().pull_range(to, area, true));
        assert!(shown.source().contains("range: 11.00"), "the light changes while held");
        assert!(shown.view_mut().end_range(true));
        assert!(shown.source().contains("range: 11.00"), "{}", shown.source());
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), source);
    }

    #[test]
    fn a_slow_range_drag_defers_document_edits_and_escape_restores_the_original() {
        let source = "scene 3d\nentity Lamp {\n    OmniLight3D lamp { range: 8 },\n}\n";
        let mut shown = Shown::new(source);
        shown.look();
        let area = Shown::BOUNDS;
        let (from, to) = drag_points(&shown, "Light Range", |_| 3.0);
        assert!(shown.view_mut().grab_range(from, area));
        shown.view_mut().view3d.get_mut().as_mut().unwrap().range_drag.as_mut().unwrap().large = true;
        assert!(shown.view_mut().pull_range(to, area, true));
        assert_eq!(shown.source(), source);
        assert!(shown.view_mut().end_range(true));
        assert!(shown.source().contains("range: 11.00"));
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), source);
        shown.look();
        assert!(shown.view_mut().grab_range(from, area));
        assert!(shown.view_mut().pull_range(to, area, true));
        assert!(shown.view_mut().end_range(false));
        assert_eq!(shown.source(), source);
    }

    #[test]
    fn the_outer_cone_drags_in_degrees() {
        let source = "scene 3d\nentity Lamp {\n    SpotLight3D lamp { range: 8, inner_angle: 12deg, outer_angle: 30deg },\n}\n";
        let mut shown = Shown::new(source);
        shown.look();
        let (from, to) = drag_points(&shown, "Outer Cone Angle", |range| 8.0 * 45.0_f32.to_radians().sin() - range.value);
        assert!(shown.view_mut().grab_range(from, Shown::BOUNDS));
        assert!(shown.view_mut().pull_range(to, Shown::BOUNDS, true));
        assert!(shown.view_mut().end_range(true));
        assert!(shown.source().contains("outer_angle: 45.00deg"), "{}", shown.source());
    }

    #[test]
    fn an_audio_area_drag_changes_only_the_held_axis() {
        let source = "scene 3d\nentity Wind {\n    AudioArea3D area { size: (4, 5, 6) },\n}\n";
        let mut shown = Shown::new(source);
        shown.look();
        let (from, to) = drag_points(&shown, "Audio Area Width", |_| 1.0);
        assert!(shown.view_mut().grab_range(from, Shown::BOUNDS));
        assert!(shown.view_mut().pull_range(to, Shown::BOUNDS, true));
        assert!(shown.view_mut().end_range(true));
        let document = shown.view().document.as_ref().unwrap();
        let field = document.entities[0].component("AudioArea3D").unwrap();
        let size = document::field_value(&field.fields, &document.source, &["size"]).unwrap();
        let written = size.trim_matches(['(', ')']).split(',').map(|axis| axis.trim().parse::<f32>().unwrap()).collect::<Vec<_>>();
        assert!((written[0] - 6.0).abs() < 0.01 && written[1..] == [5.0, 6.0], "{size}");
    }
}
