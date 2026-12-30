//! The scene tree beside the viewport: what the workspace tells it, and what comes of what somebody does there.

use std::time::{Duration, Instant};

use glam::Vec2;
use horizon_core::Rect;
use horizon_ui::EventCtx;
use horizon_ui::lists::Landing;

use super::scene_tree::{Now, SceneTree, Wish};
use super::{Drag, EngineWorkspaceView};

/// How often the files of the small images in sight are looked at.
const LOOKS_AGAIN: Duration = Duration::from_secs(1);
/// So many lines go past in a second while an asset is held at an edge.
pub(super) const PAST: f32 = 14.0;

impl EngineWorkspaceView {
    /// Whether numbers are being pulled at. Nothing that the tree shows changes with them, so it isn't told of each step.
    fn is_pulling(&self) -> bool {
        use Drag::*;
        let here = matches!(self.drag, Some(Gizmo { .. } | Scrub { .. } | Range { .. } | Environment { .. } | Popover { .. }));
        here || self.view3d.borrow().as_ref().is_some_and(|view| view.is_pulled())
    }

    /// Tells the tree what is new in the scene.
    pub(super) fn update_tree(&mut self) {
        if self.is_pulling() {
            return;
        }
        let (pictures, also) = (self.tree_pictures(), self.also());
        let viewport = self.view3d.borrow();
        let now = Now {
            doc: self.document.as_ref(),
            pictures: &pictures,
            selected: self.selected(),
            also: &also,
            running: self.running,
            isolated_out: viewport.as_ref().and_then(|view| view.scene.isolated_out()),
            sets: viewport.as_ref().map_or(&[], |view| view.selection_sets()),
        };
        let is_behind = self.children.tree.get().is_behind(&now);
        if is_behind {
            self.children.tree.get_mut().learn(&now);
        }
        if self.looked_at.elapsed() > LOOKS_AGAIN {
            self.looked_at = Instant::now();
            let has_some = self.children.tree.get().has_pictures();
            if has_some {
                self.children.tree.get_mut().look_again();
            }
        }
    }

    /// Does what somebody wanted in the tree.
    pub(super) fn grant_wishes(&mut self, ctx: &mut EventCtx) {
        if !self.children.tree.get().has_wishes() {
            return;
        }
        for wish in self.children.tree.get_mut().take_wishes() {
            self.grant(wish);
        }
        self.update_tree();
        ctx.redraw();
    }

    fn grant(&mut self, wish: Wish) {
        match wish {
            Wish::Choose(id) => self.select(Some(id)),
            Wish::ChooseAlso(id) => self.choose_also(id),
            Wish::ChooseUpTo(id) => self.choose_up_to(id),
            Wish::Open(id) => {
                self.select(Some(id));
                if let Some((path, location)) = self.entity_behaviour(id).cloned() {
                    self.files_to_open.push((path, Some(location)));
                } else {
                    self.rename();
                }
            }
            Wish::Show(id) | Wish::Lock(id) => {
                let Some(doc) = &mut self.document else { return };
                let node = &doc.entities[id];
                let (field, value) = match wish {
                    Wish::Show(_) => ("enabled", !node.visible(&doc.source)),
                    _ => ("locked", !node.locked(&doc.source)),
                };
                let result = doc.write_field(id, None, field, value.to_string());
                self.result(result);
            }
            Wish::Rename(id, name) => {
                let result = self.document.as_mut().map_or(Ok(()), |doc| doc.rename(id, &name));
                self.result(result);
            }
            Wish::Move { id, parent, before, keeps_numbers } => {
                if let Some(doc) = &mut self.document {
                    let moved = doc.reparent(id, parent, before, keeps_numbers);
                    // Chooses it at its new place.
                    if let Ok(at) = moved {
                        self.select(Some(at));
                    }
                    self.result(moved.map(drop));
                }
            }
            Wish::Add => self.toggle_create(),
            Wish::SelectionSets => self.show_selection_sets(),
            Wish::SaveSet => self.begin_save_selection(),
            Wish::RecallSet(index) => self.recall_selection_set(index),
            Wish::ManageSet(index) => self.manage_set(index),
            Wish::ExitIsolate => self.toggle_isolate(),
        }
    }

    /// Where the button for a new entity is, for the list that opens below it.
    pub(super) fn add_button(&self, tree: Rect) -> Option<Rect> {
        let view = self.children.tree.get();
        view.button_place(tree, SceneTree::HEAD, view.add_button())
    }

    pub(super) fn selection_sets_button(&self, tree: Rect) -> Option<Rect> {
        let view = self.children.tree.get();
        let (part, index) = view.sets_button()?;
        view.button_place(tree, part, index)
    }

    /// The entity whose menu a right press in the tree opens, and `None` where it is about the whole scene.
    pub(super) fn entity_in_tree(&self, tree: Rect, point: Vec2) -> Option<usize> {
        let view = self.children.tree.get();
        view.entity_on(view.line_under(tree, SceneTree::LIST, point)??)
    }

    /// The asset that is dragged and could land in the tree.
    pub(super) fn asset_over(&self) -> Option<Vec2> {
        let Some(Drag::Asset(_)) = self.drag else { return None };
        self.hover.filter(|at| self.children.tree.covers(*at))
    }

    /// Marks the line that an asset at this point would become a child of. `None` when none is held any more.
    pub(super) fn carry_over_tree(&mut self, at: Option<Vec2>, tree: Rect) {
        let landing = at.and_then(|at| {
            let view = self.children.tree.get();
            let line = view.line_under(tree, SceneTree::LIST, at)?;
            view.parent_for(line).ok()?;
            Some(line.map_or(Landing::All, Landing::Line))
        });
        let is_new = self.children.tree.get().landing() != landing;
        if is_new {
            self.children.tree.get_mut().set_landing(landing);
        }
    }

    /// The entity that an asset let go in the tree becomes a child of. `None` where the tree doesn't take it.
    pub(super) fn parent_in_tree(&self, tree: Rect, at: Vec2) -> Option<Option<usize>> {
        let view = self.children.tree.get();
        let line = view.line_under(tree, SceneTree::LIST, at)?;
        view.parent_for(line).ok()
    }
}
