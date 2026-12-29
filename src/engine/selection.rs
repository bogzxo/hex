//! Several entities of a document chosen at once. One of them is the last one chosen, which has the handles and
//! the inspector, and the others go along with it.

use glam::{Affine2, Affine3A, Vec2};
use horizon_core::Rect;

use super::EngineWorkspaceView;
use super::document::{Document, Place3, Transform, Write};
use super::gizmos::Handle;
use super::gizmos3d::Grip;

/// Those of `chosen` that go along when `index` is moved. What is below another one that goes along moves with that,
/// and what `index` itself is below stays.
fn followers(document: &Document, index: usize, chosen: &[usize]) -> Vec<usize> {
    let above = |mut at: usize| {
        std::iter::from_fn(move || {
            at = document.entities[at].parent?;
            Some(at)
        })
    };
    let goes = |id: &usize| {
        *id != index
            && !document.entities[*id].locked(&document.source)
            && !above(index).any(|parent| parent == *id)
            && !above(*id).any(|parent| parent == index || chosen.contains(&parent) && !above(index).any(|a| a == parent))
    };
    chosen.iter().copied().filter(goes).collect()
}

/// Those of `chosen` that can be moved each by itself. What is below another one of them moves with that.
pub(super) fn tops(document: &Document, chosen: &[usize]) -> Vec<usize> {
    let below = |id: usize| {
        let mut above = std::iter::successors(document.entities[id].parent, |at| document.entities[*at].parent);
        above.any(|parent| chosen.contains(&parent))
    };
    let goes = |id: &usize| !document.entities[*id].locked(&document.source) && !below(*id);
    chosen.iter().copied().filter(goes).collect()
}

/// What goes along with a handle that is dragged.
pub(super) struct Along {
    /// Where the entity with the handles was in the world.
    from: Affine3A,
    /// Each one with its place, its parent in the world and itself there.
    others: Vec<(usize, Place3, Affine3A, Affine3A)>,
}

impl Along {
    pub fn new(document: &Document, index: usize, chosen: &[usize]) -> Self {
        let other = |id: usize| {
            let node = &document.entities[id];
            let parent = node.parent.map_or(Affine3A::IDENTITY, |parent| document.world3(parent));
            let place = node.place(&document.source);
            (id, place, parent, parent * place.matrix())
        };
        let mut others: Vec<_> = followers(document, index, chosen).into_iter().map(other).collect();
        others.retain(|(_, _, parent, _)| parent.matrix3.determinant().abs() > 1e-9);
        Self { from: document.world3(index), others }
    }

    /// Where the others are when the one with the handles has come to `now` by this handle.
    pub fn places(&self, grip: Grip, now: Affine3A) -> impl Iterator<Item = (usize, Place3)> + '_ {
        let whole = !matches!(grip, Grip::Face(..) | Grip::Hole(_)) && self.from.matrix3.determinant().abs() > 1e-9;
        let by = if whole { now * self.from.inverse() } else { Affine3A::IDENTITY };
        self.others.iter().filter(move |_| whole).map(move |(id, was, parent, world)| {
            let place = Place3::of(parent.inverse() * by * *world);
            // Only what the handle changes, so that the others keep their numbers to the last digit.
            let place = match grip {
                Grip::Move(_) | Grip::Plane(_) | Grip::Corner(_) => Place3 { position: place.position, ..*was },
                Grip::Turn(_) => Place3 { scale: was.scale, ..place },
                _ => Place3 { rotation: was.rotation, ..place },
            };
            (*id, place)
        })
    }
}

/// The same in a 2D document.
pub(super) struct AlongFlat {
    from: Affine2,
    initial: Transform,
    ids: Vec<usize>,
    /// The place of each, its parent in the world and itself there.
    others: Vec<(Transform, Affine2, Affine2)>,
}

impl AlongFlat {
    pub fn new(document: &Document, index: usize, chosen: &[usize], initial: Transform) -> Self {
        let world = |id: usize| {
            let node = &document.entities[id];
            let parent = node.parent.map_or(Affine2::IDENTITY, |parent| document.world(parent));
            (node.transform(&document.source), parent, document.world(id))
        };
        let mut ids = followers(document, index, chosen);
        ids.retain(|id| world(*id).1.matrix2.determinant().abs() > 1e-9);
        Self { from: document.world(index), initial, others: ids.iter().map(|id| world(*id)).collect(), ids }
    }

    pub fn ids(&self) -> &[usize] {
        &self.ids
    }

    /// Where the others are when the one with the handles is at `now` in the world and has the place `t`. An edge and
    /// the origin are pulled at one alone.
    pub fn places(&self, handle: Handle, now: Affine2, t: &Transform) -> Vec<(usize, Write)> {
        if matches!(handle, Handle::Edge(_) | Handle::Pivot) || self.from.matrix2.determinant().abs() < 1e-9 {
            return vec![];
        }
        let by = now * self.from.inverse();
        let place = |(was, parent, world): &(Transform, Affine2, Affine2)| {
            let position = parent.inverse().transform_point2(by.transform_point2(world.translation));
            match handle {
                Handle::Rotate => Transform { position, rotation: was.rotation + t.rotation - self.initial.rotation, ..*was },
                Handle::Scale | Handle::ScaleX | Handle::ScaleY => {
                    let larger = |axis: usize| if self.initial.scale[axis] == 0.0 { 1.0 } else { t.scale[axis] / self.initial.scale[axis] };
                    Transform { position, scale: was.scale * Vec2::new(larger(0), larger(1)), ..*was }
                }
                _ => Transform { position, ..*was },
            }
        };
        self.ids.iter().copied().zip(self.others.iter().map(place).map(Write::Transform)).collect()
    }
}

impl EngineWorkspaceView {
    /// What the status bar says of the open scene: what is chosen, and how many entities there are.
    pub(crate) fn says(&self) -> [String; 2] {
        let Some(document) = &self.document else { return Default::default() };
        let chosen = match (self.selected(), self.also().len()) {
            (None, _) => String::new(),
            (Some(id), 0) => format!("{} selected", document.entities[id].name),
            (Some(_), others) => format!("{} selected", others + 1),
        };
        let count = document.entities.len();
        let mut count = if count == 1 { "1 entity".to_owned() } else { format!("{count} entities") };
        match self.left_to_cook() {
            0 => {}
            1 => count += " \u{b7} Cooking 1 asset",
            left => count += &format!(" \u{b7} Cooking {left} assets"),
        }
        [chosen, count]
    }

    /// Everything that is chosen, with the one that has the handles at the end.
    pub(super) fn chosen(&self) -> Vec<usize> {
        let Some(selected) = self.selected() else { return vec![] };
        let mut chosen = self.also();
        chosen.push(selected);
        chosen
    }

    /// What is chosen beside [`selected`](Self::selected). Nothing after an edit that made the entities others.
    pub(super) fn also(&self) -> Vec<usize> {
        let count = self.document.as_ref().map_or(0, |document| document.entities.len());
        if self.also.1 != count { vec![] } else { self.also.0.clone() }
    }

    /// The last of them gets the handles.
    pub(super) fn choose(&mut self, mut chosen: Vec<usize>) {
        let count = self.document.as_ref().map_or(0, |document| document.entities.len());
        chosen.retain(|id| *id < count);
        let last = chosen.pop();
        chosen.retain(|id| Some(*id) != last);
        self.select(last);
        self.also = (chosen, count);
    }

    /// Adds an entity to what is chosen, or takes it out.
    pub(super) fn choose_also(&mut self, id: usize) {
        let mut chosen = self.chosen();
        if chosen.contains(&id) {
            chosen.retain(|other| *other != id);
        } else {
            chosen.push(id);
        }
        self.choose(chosen);
    }

    /// Everything beside the last one chosen, as with Ctrl+A in a list.
    pub(super) fn choose_all(&mut self) {
        let last = self.selected();
        let Some(document) = &self.document else { return };
        let parent = last.and_then(|id| document.entities[id].parent);
        let beside = (0..document.entities.len()).filter(|id| document.entities[*id].parent == parent);
        let mut all: Vec<_> = beside.filter(|id| Some(*id) != last).collect();
        all.extend(last);
        self.choose(all);
    }

    /// Adds what is between the last one chosen and `id` in the tree, as far as it is beside it.
    pub(super) fn choose_up_to(&mut self, id: usize) {
        let from = self.selected().unwrap_or(id);
        let mut chosen = self.chosen();
        let Some(document) = &self.document else { return };
        let parent = document.entities[id].parent;
        let between = (from.min(id)..=from.max(id)).filter(|at| document.entities[*at].parent == parent);
        chosen.extend(between.filter(|at| *at != id).filter(|at| !chosen.contains(at)).collect::<Vec<_>>());
        chosen.retain(|at| *at != id);
        chosen.push(id);
        self.choose(chosen);
    }

    /// Tells the document what is chosen, so that undo can choose it again. While something is dragged the text is
    /// changed already, and what counts is what was chosen when that began.
    pub(super) fn remember_choice(&mut self) {
        use super::Drag;
        let changing = matches!(
            self.drag,
            Some(Drag::Gizmo { .. } | Drag::Scrub { .. } | Drag::Range { .. } | Drag::Environment { .. } | Drag::Popover { .. })
        );
        if changing || self.drags_3d() {
            return;
        }
        let chosen = self.chosen();
        if let Some(document) = &mut self.document {
            document.chosen = chosen;
        }
    }

    /// One step of undo, however many there are. Nothing is chosen after it, since the number of what is gone belongs
    /// to another entity now.
    pub(super) fn delete_chosen(&mut self) {
        let chosen = self.chosen();
        if let Some(document) = &mut self.document {
            let result = document.delete_all(&chosen);
            if result.is_ok() {
                self.select(None);
            }
            self.result(result);
        }
    }

    pub(super) fn duplicate_chosen(&mut self) {
        let chosen = self.chosen();
        let Some(document) = &mut self.document else { return };
        let before = document.source.clone();
        match document.copy_all(&chosen) {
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
}

/// The frame between two points, whichever way it is drawn.
pub(super) fn frame(from: Vec2, to: Vec2) -> Rect {
    Rect::from_min_size(from.min(to), (from - to).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str = "scene 3d
entity A { position: (0, 0, 0), entity Leaf { position: (0, 1, 0) } }
entity B { position: (2, 0, 0), rotation: (0, 45, 0) }
entity Group { position: (10, 0, 0), rotation: (0, 90, 0),
  entity C { position: (1, 0, 0), scale: (2, 1, 1) }
}
entity Fixed { locked: true }
";

    fn view() -> EngineWorkspaceView {
        let mut view = EngineWorkspaceView::new();
        view.document = Some(Document::parse("Test.scene.hor".into(), SCENE.into()).unwrap());
        view
    }

    fn at(view: &EngineWorkspaceView, name: &str) -> usize {
        view.document.as_ref().unwrap().entities.iter().position(|node| node.name == name).unwrap()
    }

    fn names(view: &EngineWorkspaceView) -> Vec<&str> {
        let document = view.document.as_ref().unwrap();
        view.chosen().iter().map(|id| document.entities[*id].name.as_str()).collect()
    }

    #[test]
    fn several_are_chosen_and_one_more_choice_ends_it() {
        let mut view = view();
        let [a, b, c] = ["A", "B", "C"].map(|name| at(&view, name));
        view.select(Some(a));
        view.choose_also(b);
        view.choose_also(c);
        assert_eq!(names(&view), ["A", "B", "C"]);
        view.choose_also(b);
        assert_eq!(names(&view), ["A", "C"]);
        // Taking out the last one gives the handles to the one before.
        view.choose_also(c);
        assert_eq!((names(&view), view.selected()), (vec!["A"], Some(a)));
        view.choose_all();
        assert_eq!(names(&view), ["B", "Group", "Fixed", "A"]);
        view.select(Some(a));
        view.choose_up_to(at(&view, "Group"));
        assert_eq!(names(&view), ["A", "B", "Group"]);
        view.select(Some(b));
        assert_eq!(names(&view), ["B"]);
    }

    #[test]
    fn undo_chooses_what_was_chosen_in_that_text() {
        let mut view = view();
        // The copy stands behind B, so its number was one of another entity before.
        let leaf = at(&view, "Leaf");
        view.select(Some(leaf));
        assert!(view.context_action("duplicate"));
        assert_eq!(names(&view), ["Leaf2"]);
        view.history(false);
        assert_eq!(names(&view), ["Leaf"]);
        view.history(true);
        assert_eq!(names(&view), ["Leaf2"]);
        view.history(false);

        view.choose(vec![at(&view, "B"), at(&view, "A")]);
        assert!(view.context_action("delete"));
        assert_eq!(names(&view), [""; 0]);
        view.history(false);
        assert_eq!(names(&view), ["B", "A"]);
        view.history(true);
        assert_eq!(names(&view), [""; 0]);
    }

    #[test]
    fn others_go_along_and_keep_what_the_handle_does_not_change() {
        let view = view();
        let document = view.document.as_ref().unwrap();
        let [a, leaf, b, group, c, fixed] = ["A", "Leaf", "B", "Group", "C", "Fixed"].map(|name| at(&view, name));
        // A leaf goes with its tree, and what is locked stays.
        assert_eq!(followers(document, a, &[leaf, b, c, fixed, a]), [b, c]);
        assert_eq!(followers(document, c, &[group, b, c]), [b]);
        assert_eq!(followers(document, a, &[group, c, a]), [group]);

        let along = Along::new(document, a, &[b, c, a]);
        let moved = Affine3A::from_translation(glam::Vec3::new(0.0, 0.0, 3.0));
        let places: Vec<_> = along.places(Grip::Move(2), moved).collect();
        let of = |id: usize| places.iter().find(|(other, _)| *other == id).unwrap().1;
        assert!(of(b).position.abs_diff_eq(glam::Vec3::new(2.0, 0.0, 3.0), 1e-5));
        assert_eq!(of(b).rotation, glam::Vec3::new(0.0, 45.0, 0.0));
        // Below a parent that is turned a quarter, the way along Z is one along X.
        assert!(of(c).position.abs_diff_eq(glam::Vec3::new(-2.0, 0.0, 0.0), 1e-4), "{:?}", of(c));

        let turned = Affine3A::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let b_then = along.places(Grip::Turn(1), turned).find(|(id, _)| *id == b).unwrap().1;
        assert!(b_then.position.abs_diff_eq(glam::Vec3::new(0.0, 0.0, -2.0), 1e-4), "{b_then:?}");
        assert!(b_then.turn().abs_diff_eq(glam::Quat::from_rotation_y(135f32.to_radians()), 1e-4));
        assert_eq!(along.places(Grip::Face(0, 1.0), moved).count(), 0);
    }

    #[test]
    fn copies_and_deletions_of_several_are_one_step_each() {
        let mut view = view();
        let chosen = ["A", "Leaf", "C", "B"].map(|name| at(&view, name));
        view.choose(chosen.to_vec());
        view.duplicate_chosen();
        assert_eq!(names(&view).len(), 3, "a leaf is copied with its tree");
        let document = view.document.as_mut().unwrap();
        assert_eq!(document.entities.len(), 6 + 4);
        document.undo();
        assert_eq!(document.source, SCENE);

        view.choose(chosen.to_vec());
        view.delete_chosen();
        let left = |view: &EngineWorkspaceView| {
            let document = view.document.as_ref().unwrap();
            document.entities.iter().map(|node| node.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(left(&view), ["Group", "Fixed"]);
        assert!(view.also().is_empty());
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, SCENE);
    }
}
