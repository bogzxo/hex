//! The scene tree beside the viewport: what the workspace tells it, and what comes of what somebody does there.

use std::time::{Duration, Instant};

use glam::Vec2;
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Modifiers, Phase};
use horizon_ui::EventCtx;
use horizon_ui::lists::Landing;

use super::scene_tree::{Now, SceneTree, Wish};
use super::{Drag, EngineWorkspaceView, Hit, Popup, Regions};

/// How often the files of the small images in sight are looked at.
const LOOKS_AGAIN: Duration = Duration::from_secs(1);
/// So many lines go past in a second while an asset is held at an edge.
const PAST: f32 = 14.0;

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
        let now = Now {
            doc: self.document.as_ref(),
            pictures: &pictures,
            selected: self.selected(),
            also: &also,
            running: self.running,
        };
        let is_behind = self.tree.get().is_behind(&now);
        if is_behind {
            self.tree.get_mut().learn(&now);
        }
        if self.looked_at.elapsed() > LOOKS_AGAIN {
            self.looked_at = Instant::now();
            let has_some = self.tree.get().has_pictures();
            if has_some {
                self.tree.get_mut().look_again();
            }
        }
    }

    pub(super) fn tick_panes(&mut self, ctx: &mut EventCtx, layout: &Regions, dt: f32) {
        self.thumbs.poll();
        self.tree.place(layout.tree);
        self.tree.show(!self.editors.is_in_front());
        self.update_tree();
        self.panes.tick(ctx, dt, &mut [&mut self.tree]);
        self.grant_wishes(ctx);
        if let Some((at, held)) = self.asset_over() {
            self.tree.get_mut().scroll_at_edge(layout.tree, SceneTree::LIST, at, PAST * dt);
            self.carry_over_tree(Some(at), held, layout.tree);
        }
    }

    /// Whether something of the workspace lies over the tree at this point, such as a list that is open.
    fn is_covered(&self, point: Vec2) -> bool {
        self.hit(point).is_some_and(|hit| hit != Hit::AddEntity)
    }

    /// Gives an event to the panes around the viewport. `false` leaves it to the viewport and to what is drawn here.
    pub(super) fn event_in_panes(&mut self, ctx: &mut EventCtx, event: &Event, layout: &Regions) -> bool {
        let begins = matches!(&event.event, InputEvent::Pointer(pointer) if pointer.phase == Phase::Down);
        let points = matches!(event.event, InputEvent::Pointer(_) | InputEvent::MouseMotion(_) | InputEvent::Scroll(_));
        let is_free = self.panes.has_pointer() || self.drag.is_none() && !self.is_covered(event.mouse);
        if points && !is_free {
            self.panes.leave(ctx, &mut [&mut self.tree]);
            if begins {
                // What lies over the tree has the keyboard as well.
                self.panes.go(ctx, None, &mut [&mut self.tree]);
            }
            return false;
        }
        let is_open = self.popup.is_some() || self.edit.is_some() || self.popover.is_some();
        if is_open && !points {
            return false;
        }
        self.tree.place(layout.tree);
        if begins && is_open && self.tree.covers(event.mouse) {
            // As with a press anywhere else beside a list, what was typed counts and the list closes.
            self.leave_edit();
            let is_opener = self.add_button(layout.tree).is_some_and(|button| button.contains(event.mouse));
            if !(is_opener && matches!(self.popup, Some(Popup::Create))) {
                (self.popup, self.edit) = (None, None);
            }
            self.popover = None;
        }
        self.update_tree();
        let was_over = self.panes.over().is_some();
        let had = self.panes.event(ctx, event, &mut [&mut self.tree]);
        self.grant_wishes(ctx);
        // What was under the pointer until now hears that it went away.
        let moves = !matches!(&event.event, InputEvent::Pointer(pointer) if pointer.phase != Phase::Move);
        let comes = points && moves && !was_over && self.panes.over().is_some();
        had.is_some() && !comes
    }

    /// Does what somebody wanted in the tree.
    fn grant_wishes(&mut self, ctx: &mut EventCtx) {
        if !self.tree.get().has_wishes() {
            return;
        }
        for wish in self.tree.get_mut().take_wishes() {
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
        }
    }

    /// Where the button for a new entity is, for the list that opens below it.
    pub(super) fn add_button(&self, tree: Rect) -> Option<Rect> {
        let view = self.tree.get();
        view.button_place(tree, SceneTree::HEAD, view.add_button())
    }

    /// The entity whose menu a right press in the tree opens, and `None` where it is about the whole scene.
    pub(super) fn entity_in_tree(&self, tree: Rect, point: Vec2) -> Option<usize> {
        let view = self.tree.get();
        view.entity_on(view.line_under(tree, SceneTree::LIST, point)??)
    }

    /// The asset that is dragged and could land in the tree.
    fn asset_over(&self) -> Option<(Vec2, Modifiers)> {
        match self.drag {
            Some(Drag::Asset { start, .. }) => {
                let at = self.hover.filter(|at| start.distance(*at) > 6.0 && self.tree.covers(*at))?;
                Some((at, Modifiers::default()))
            }
            _ => None,
        }
    }

    /// Marks the line that an asset at this point would become a child of. `None` when none is held any more.
    pub(super) fn carry_over_tree(&mut self, at: Option<Vec2>, held: Modifiers, tree: Rect) {
        let landing = at.and_then(|at| {
            let view = self.tree.get();
            let over = view.over(tree, SceneTree::LIST, at, held)?;
            view.parent_for(over.line).ok()?;
            Some(over.line.map_or(Landing::All, Landing::Line))
        });
        let is_new = self.tree.get().landing() != landing;
        if is_new {
            self.tree.get_mut().set_landing(landing);
        }
    }

    /// The entity that an asset let go in the tree becomes a child of. `None` where the tree doesn't take it.
    pub(super) fn parent_in_tree(&self, tree: Rect, at: Vec2) -> Option<Option<usize>> {
        let view = self.tree.get();
        let line = view.line_under(tree, SceneTree::LIST, at)?;
        view.parent_for(line).ok()
    }
}
