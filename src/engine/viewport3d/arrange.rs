//! What is done to everything that is chosen at once: lined up, spread out, put into a group, copied once more, or
//! brought to where the view is.

use glam::{Affine3A, Vec3};

use super::super::document::{Document, Place3, Swapped, With};
use super::super::{Category, Edit, EngineWorkspaceView, Hit, Popup};
use super::selection;
use horizon::scene_view::ViewCamera;
use super::{Span, Viewport3D, join};

/// One entry of the menu "Arrange". The numbers are axes of the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Arrange {
    /// The menu itself.
    Menu,
    Low(usize),
    Middle(usize),
    High(usize),
    /// The same gap between all of them.
    Spread(usize),
    SetDown,
    Replace,
    Drop,
    Isolate,
    SaveSelection,
    Group,
    Ungroup,
    /// What is chosen as its mirror image.
    Mirror(usize),
    /// The panel for copies in a line, around a center or behind a mirror.
    Array,
    /// The panel for models and prefabs at random places.
    Scatter,
    /// Lets the chosen thing break, with the panel for it.
    Break,
    CutRegion,
    Ruin,
    /// Another copy, as far from the last one as that is from what it was copied from.
    Again,
    /// Puts what is chosen where the view looks from, as one places a camera.
    ToView,
    /// Lets the view look from there.
    FromView,
}

/// What can be lined up, with its words.
const LINES: [(Arrange, &str); 9] = [
    (Arrange::Low(0), "Align Left"),
    (Arrange::Middle(0), "Align Centers"),
    (Arrange::High(0), "Align Right"),
    (Arrange::Low(1), "Align Bottom"),
    (Arrange::Middle(1), "Align Middle"),
    (Arrange::High(1), "Align Top"),
    (Arrange::Low(2), "Align Back"),
    (Arrange::Middle(2), "Align Centers"),
    (Arrange::High(2), "Align Front"),
];
const SPREADS: [(Arrange, &str); 3] = [
    (Arrange::Spread(0), "Distribute Horizontally"),
    (Arrange::Spread(1), "Distribute Vertically"),
    (Arrange::Spread(2), "Distribute in Depth"),
];

const MIRRORS: [(Arrange, &str); 3] = [
    (Arrange::Mirror(0), "Mirror Horizontally"),
    (Arrange::Mirror(1), "Mirror Vertically"),
    (Arrange::Mirror(2), "Mirror in Depth"),
];

/// How far each box goes along an axis so that all have their side, or their middle, where the last one has it.
fn lined_up(spans: &[Span], axis: usize, share: f32) -> Vec<f32> {
    let at = |(low, high): &Span| low[axis] + (high[axis] - low[axis]) * share;
    let goal = spans.last().map_or(0.0, at);
    spans.iter().map(|span| goal - at(span)).collect()
}

/// How far each box goes along an axis so that all have the same gap between them. The first and the last one stay.
fn spread(spans: &[Span], axis: usize) -> Vec<f32> {
    let size = |(low, high): &Span| high[axis] - low[axis];
    let mut order: Vec<_> = (0..spans.len()).collect();
    order.sort_by(|a, b| (spans[*a].0[axis] + spans[*a].1[axis]).total_cmp(&(spans[*b].0[axis] + spans[*b].1[axis])));
    let mut by = vec![0.0; spans.len()];
    let (Some(first), Some(last)) = (order.first(), order.last()) else { return by };
    if order.len() < 3 {
        return by;
    }
    let taken: f32 = spans.iter().map(size).sum();
    let gap = (spans[*last].1[axis] - spans[*first].0[axis] - taken) / (order.len() - 1) as f32;
    let mut at = spans[*first].0[axis];
    for index in &order {
        by[*index] = at - spans[*index].0[axis];
        at += size(&spans[*index]) + gap;
    }
    // Rounding must not move the one at the end.
    by[*last] = 0.0;
    by
}

/// Where an entity is after it went `by` metres in the world. `None` below a parent that is flat.
pub(in crate::engine) fn shifted(document: &Document, index: usize, by: Vec3) -> Option<(usize, Place3)> {
    let node = &document.entities[index];
    let parent = node.parent.map_or(Affine3A::IDENTITY, |parent| document.world3(parent));
    let place = node.place(&document.source);
    let by = (parent.matrix3.determinant().abs() > 1e-9).then(|| parent.inverse().transform_vector3(by))?;
    Some((index, Place3 { position: place.position + by, ..place }))
}

impl Viewport3D {
    /// The box round an entity and what is below it. Around a lamp or a mark it has no size.
    pub(in super::super) fn span(&self, document: &Document, index: usize) -> Span {
        let at = Vec3::from(document.world3(index).translation);
        join(self.scene.family(index).into_iter().filter_map(|id| self.box_of(id))).unwrap_or((at, at))
    }
}

impl EngineWorkspaceView {
    /// What can be done with what is chosen now.
    pub(in super::super) fn arrange_menu(&self) -> Vec<(String, Hit)> {
        let chosen = self.chosen();
        let Some(document) = self.document.as_ref().filter(|_| !chosen.is_empty()) else { return vec![] };
        let several = selection::tops(document, &chosen).len();
        let mut entries: Vec<(Arrange, &str)> = vec![];
        if several > 1 {
            entries.extend(LINES);
        }
        if several > 2 {
            entries.extend(SPREADS);
        }
        entries.push((Arrange::SetDown, "Snap to Ground"));
        entries.push((Arrange::Replace, "Replace\u{2026}"));
        entries.push((Arrange::Drop, "Drop"));
        let isolated = self.view3d.borrow().as_ref().is_some_and(|view| view.scene.isolation_counts().is_some());
        entries.push((Arrange::Isolate, if isolated { "Exit Isolate" } else { "Isolate" }));
        entries.push((Arrange::SaveSelection, "Save Selection\u{2026}"));
        entries.push((Arrange::Array, "Array\u{2026}"));
        entries.extend(MIRRORS);
        entries.push((Arrange::Group, "Group"));
        if chosen.iter().any(|index| document.is_group(*index)) {
            entries.push((Arrange::Ungroup, "Ungroup"));
        }
        if self.view3d.borrow().as_ref().is_some_and(|view| view.copied.is_some()) {
            entries.push((Arrange::Again, "Duplicate with Last Offset"));
        }
        entries.push((Arrange::ToView, "Align with View"));
        entries.push((Arrange::FromView, "Align View to Selection"));
        entries.into_iter().map(|(entry, name)| (name.to_owned(), Hit::Arrange(entry))).collect()
    }

    pub(in super::super) fn arrange(&mut self, entry: Arrange) {
        if entry == Arrange::Menu {
            self.popup = match self.popup {
                Some(Popup::Arrange) => None,
                _ => Some(Popup::Arrange),
            };
            return;
        }
        self.popup = None;
        if !self.is_3d() || self.view3d.get_mut().as_ref().is_some_and(|view| view.drags()) {
            return;
        }
        match entry {
            Arrange::Menu => {}
            Arrange::Low(axis) => self.shift_all(axis, |spans| lined_up(spans, axis, 0.0)),
            Arrange::Middle(axis) => self.shift_all(axis, |spans| lined_up(spans, axis, 0.5)),
            Arrange::High(axis) => self.shift_all(axis, |spans| lined_up(spans, axis, 1.0)),
            Arrange::Spread(axis) => self.shift_all(axis, |spans| spread(spans, axis)),
            Arrange::SetDown => self.set_down_3d(),
            Arrange::Replace => self.begin_replacing(),
            Arrange::Drop => self.drop_chosen(),
            Arrange::Isolate => self.toggle_isolate(),
            Arrange::SaveSelection => self.begin_save_selection(),
            Arrange::Group => self.group_chosen(),
            Arrange::Ungroup => self.ungroup_chosen(),
            Arrange::Mirror(axis) => self.mirror_chosen(axis),
            Arrange::Array => self.begin_array(),
            Arrange::Scatter => self.begin_scatter(),
            Arrange::Break => self.begin_break(),
            Arrange::CutRegion => self.begin_region(),
            Arrange::Ruin => self.begin_ruin(),
            Arrange::Again => self.copy_again(),
            Arrange::ToView => self.place_at_view(),
            Arrange::FromView => self.look_from_chosen(),
        }
    }

    fn begin_replacing(&mut self) {
        if self.running || self.chosen().is_empty() {
            return;
        }
        let files = self.models_and_prefabs();
        if files.is_empty() {
            self.push_console("Add a 3D model or prefab to the project to replace this selection.".to_owned(), false);
            return;
        }
        self.popup = Some(Popup::Replace(files.into()));
        self.begin_edit(Edit::File, String::new());
    }

    pub(in crate::engine) fn replace_chosen(&mut self, file: &str) {
        (self.popup, self.edit) = (None, None);
        if self.running {
            return;
        }
        let chosen = self.chosen();
        let Some(document) = &mut self.document else { return };
        let with = match Category::path(std::path::Path::new(file)) {
            Some(Category::Models) => With::Model(file),
            Some(Category::Prefabs) => With::Prefab(file),
            _ => return,
        };
        match document.swap_all(&chosen, with) {
            Ok(Swapped { entities, lost }) => {
                self.choose(entities);
                if !lost.is_empty() {
                    self.push_console(format!("Replace could not keep {}", lost.join(", ")), false);
                }
                self.result(Ok(()));
            }
            Err(why) => self.result(Err(why)),
        }
    }

    pub(in crate::engine) fn toggle_isolate(&mut self) {
        if self.running {
            return;
        }
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        if view.scene.clear_isolation().is_none() && !chosen.is_empty() {
            view.read_now(document);
            let numbered = super::super::pipeline::numbered_paths(document);
            let paths = chosen.into_iter().filter_map(|index| numbered.get(index).cloned()).collect();
            view.scene.isolate(document, paths);
        }
        view.ground_known = false;
    }

    /// Moves everything that is chosen along an axis of the world, by what `far` says for the boxes of all. One step of
    /// undo.
    fn shift_all(&mut self, axis: usize, far: impl Fn(&[Span]) -> Vec<f32>) {
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let goes = selection::tops(document, &chosen);
        let spans: Vec<_> = goes.iter().map(|index| view.span(document, *index)).collect();
        // Less than that is what the numbers are rounded to in the text.
        let moved = goes.iter().zip(far(&spans)).filter(|(_, by)| by.abs() > 1e-4);
        let places: Vec<_> = moved.filter_map(|(index, by)| shifted(document, *index, super::gizmos3d::unit(axis) * by)).collect();
        let result = if places.is_empty() { Ok(()) } else { document.set_places(&places, true) };
        self.result(result);
    }

    /// Puts what is chosen below a new entity that stands in the middle of it, on the ground of it.
    fn group_chosen(&mut self) {
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let goes = selection::tops(document, &chosen);
        let Some((low, high)) = join(goes.iter().map(|index| view.span(document, *index))) else { return };
        let middle = (low + high) * 0.5;
        // Whole centimetres are nicer to read, and the group may stand anywhere.
        let at = (Vec3::new(middle.x, low.y, middle.z) * 100.0).round() / 100.0;
        match document.group(&goes, at) {
            Ok(group) => {
                self.result(Ok(()));
                self.select(Some(group));
            }
            Err(error) => self.result(Err(error)),
        }
    }

    fn ungroup_chosen(&mut self) {
        let chosen = self.chosen();
        let Some(document) = &mut self.document else { return };
        match document.ungroup(&chosen) {
            Ok(free) => {
                self.result(Ok(()));
                self.choose(free);
            }
            Err(error) => self.result(Err(error)),
        }
    }

    /// One more copy, as far on as the last one that was dragged away.
    pub(super) fn copy_again(&mut self) {
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(by) = view.copied else { return };
        let before = document.source.clone();
        let made = document.copy_all(&chosen).and_then(|copies| {
            let places: Vec<_> = copies.iter().filter_map(|index| shifted(document, *index, by)).collect();
            document.set_places(&places, false).map(|()| copies)
        });
        match made {
            Ok(copies) => {
                document.finish_edit(before);
                self.result(Ok(()));
                self.choose(copies);
            }
            Err(error) => {
                document.cancel_edit(before);
                self.result(Err(error));
            }
        }
    }

    fn place_at_view(&mut self) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let node = &document.entities[index];
        let parent = node.parent.map_or(Affine3A::IDENTITY, |parent| document.world3(parent));
        if node.locked(&document.source) || parent.matrix3.determinant().abs() < 1e-9 {
            return;
        }
        let was = node.place(&document.source);
        let seen = Affine3A::from_rotation_translation(view.stage.camera.rotation(), view.stage.camera.position);
        let place = Place3 { scale: was.scale, ..Place3::of(parent.inverse() * seen) };
        let result = document.set_place(index, place, true);
        self.result(result);
    }

    fn look_from_chosen(&mut self) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let world = document.world3(index);
        let ahead = world.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
        let at = Vec3::from(world.translation);
        let (speed, reach) = (view.stage.camera.speed, view.stage.camera.distance);
        view.stage.camera = ViewCamera::towards(at, at + ahead);
        (view.stage.camera.speed, view.stage.camera.distance) = (speed, reach);
        view.stage.extractor.cut();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(of: &[(f32, f32)]) -> Vec<Span> {
        of.iter().map(|(low, high)| (Vec3::new(*low, 0.0, 0.0), Vec3::new(*high, 1.0, 1.0))).collect()
    }

    #[test]
    fn alignment_uses_the_drawn_bounds_of_a_generated_tube() {
        use crate::engine::script_saved_tests::Shown;
        use horizon::scene3d::ViewRequest3D;
        use std::time::{Duration, Instant};

        let text = r#"scene 3d
entity Cable {
    position: (3, 0, 0),
    Path3D path { points: [(4, 0, 0), (8, 0, 0)] },
    Tube3D tube { radius: 0.2, collision: false },
}
entity Block { PrototypeBlock3D block {} }
"#;
        let root = tempfile::tempdir().unwrap();
        let mut shown = Shown::new(text);
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        let view = shown.view_mut();
        let mut before = None;
        {
            let stage = view.view3d.get_mut().as_mut().unwrap();
            let tube = stage.scene.id_of(0).unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                stage.library.provide(&mut stage.scene.world);
                drop(stage.stage.extractor.extract(&stage.scene.world, 1.0, &[ViewRequest3D::default()]));
                before = join(stage.scene.world.children_of(tube).unwrap_or_default().iter().filter_map(|&id| stage.box_of(id)));
                if before.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let (low, _) = before.expect("the visible tube has a box");
        assert!(low.x > 6.9, "{low}");
        view.choose(vec![0, 1]);
        view.arrange(Arrange::Low(0));
        let document = view.document.as_ref().unwrap();
        let place = document.entities[0].place(&document.source);
        assert!((place.position.x - (3.0 - low.x - 0.5)).abs() < 0.025, "{place:?}");
    }

    #[test]
    fn all_sides_go_to_the_side_of_the_last_one() {
        let spans = boxes(&[(0.0, 1.0), (5.0, 9.0), (2.0, 4.0)]);
        assert_eq!(lined_up(&spans, 0, 0.0), [2.0, -3.0, 0.0]);
        assert_eq!(lined_up(&spans, 0, 0.5), [2.5, -4.0, 0.0]);
        assert_eq!(lined_up(&spans, 0, 1.0), [3.0, -5.0, 0.0]);
    }

    /// What counts is the gap and not the distance of the middles, because they aren't all of the same size.
    #[test]
    fn spreading_leaves_the_same_gap_everywhere() {
        let spans = boxes(&[(10.0, 11.0), (0.0, 2.0), (2.5, 5.5)]);
        let by = spread(&spans, 0);
        assert_eq!(by, [0.0, 0.0, 2.0]);
        assert_eq!(spread(&spans[..2], 0), [0.0, 0.0], "there is nothing between two");
        assert_eq!(spread(&[], 0), [0.0; 0]);
    }
}
