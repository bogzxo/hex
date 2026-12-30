//! The parts of the workspace that are controls of their own, and which of them an event is for.
//!
//! A new one is a field of [`Children`], its name in [`Children::all`] and [`Children::with_keys`], and its place in `tick_panes` and
//! `event_in_panes`. What it is told and what comes of what somebody does there stands in a file of its own, `tree_pane.rs` and `dock.rs`.

use std::rc::Rc;

use glam::Vec2;
use horizon_input::{Event, InputEvent, Phase};
use horizon_ui::pane::{Pane, Panes, UiPane};
use horizon_ui::view::View;
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use super::assets_dock::AssetsDock;
use super::scene_tree::SceneTree;
use super::thumbs::ThumbCache;
use super::tree_pane::PAST;
use super::{EngineWorkspaceView, Hit, Popup, Regions};

pub(super) struct Children {
    pub tree: UiPane<View<SceneTree>>,
    /// The assets, the markers, the clips, the console and the profiler, below the viewport.
    pub dock: UiPane<View<AssetsDock>>,
    /// Which of them has the keyboard and the pointer.
    keys: Panes,
}

impl Children {
    pub fn new(thumbs: &Rc<ThumbCache>) -> Self {
        Self {
            tree: UiPane::new(View::of(SceneTree::new(Rc::clone(thumbs)))),
            dock: UiPane::new(View::of(AssetsDock::new(Rc::clone(thumbs)))),
            keys: Panes::new(),
        }
    }

    /// All of them, the one that lies on top of the others last.
    fn all(&self) -> [&Pane; 2] {
        [&self.tree, &self.dock]
    }

    /// The same in the same order, with what says which one has the keys.
    fn with_keys(&mut self) -> (&mut Panes, [&mut Pane; 2]) {
        (&mut self.keys, [&mut self.tree, &mut self.dock])
    }

    pub fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let (keys, mut all) = self.with_keys();
        keys.tick(ctx, dt, &mut all);
    }

    /// Whether one of them had the event.
    pub fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let (keys, mut all) = self.with_keys();
        keys.event(ctx, event, &mut all).is_some()
    }

    /// The pointer is over something of the workspace that lies on top of them.
    pub fn leave(&mut self, ctx: &mut EventCtx) {
        let (keys, mut all) = self.with_keys();
        keys.leave(ctx, &mut all);
    }

    pub fn give_keyboard_back(&mut self, ctx: &mut EventCtx) {
        let (keys, mut all) = self.with_keys();
        keys.go(ctx, None, &mut all);
    }

    pub fn have_keyboard(&self) -> bool {
        self.keys.keyboard().is_some()
    }

    /// Until it is let go.
    pub fn have_pointer(&self) -> bool {
        self.keys.has_pointer()
    }

    pub fn are_under_pointer(&self) -> bool {
        self.keys.over().is_some()
    }

    pub fn accepts_text(&self) -> bool {
        self.keys.accepts_text(&self.all())
    }

    pub fn cursor(&self) -> Option<Cursor> {
        self.keys.cursor(&self.all())
    }

    pub fn tooltip_at(&self, point: Vec2) -> Option<String> {
        self.keys.tooltip_at(point, &self.all())
    }

    pub fn paint(&self, ctx: &mut Paint<'_>) {
        self.keys.paint(ctx, &self.all());
    }

    /// Whether the middle button could scroll here, to the sides and up and down. `None` beside all of them.
    pub fn can_autoscroll_at(&self, point: Vec2) -> Option<(bool, bool)> {
        if self.tree.covers(point) {
            return Some(self.tree.get().can_autoscroll_at(self.tree.area(), point));
        }
        self.dock.covers(point).then(|| self.dock.get().can_autoscroll_at(self.dock.area(), point))
    }

    /// Scrolls what is at `anchor`, and says whether it moved. `None` beside all of them.
    pub fn autoscroll_at(&mut self, anchor: Vec2, delta: Vec2) -> Option<bool> {
        if self.tree.covers(anchor) {
            let area = self.tree.area();
            return Some(self.tree.get_mut().autoscroll_at(area, anchor, delta));
        }
        let area = self.dock.area();
        self.dock.covers(anchor).then(|| self.dock.get_mut().autoscroll_at(area, anchor, delta))
    }
}

impl EngineWorkspaceView {
    pub(super) fn tick_panes(&mut self, ctx: &mut EventCtx, layout: &Regions, dt: f32) {
        self.thumbs.poll();
        self.children.tree.place(layout.tree);
        self.children.tree.show(!self.editors.is_in_front());
        // The files of the project are there for every editor.
        self.children.dock.place(layout.dock);
        self.children.dock.show(!self.editors.hide_dock());
        self.dock().tell_frame(self.frame_ms);
        self.update_tree();
        self.update_markers();
        self.children.tick(ctx, dt);
        self.grant_wishes(ctx);
        self.grant_dock_wishes(ctx, ctx.bounds);
        if let Some(at) = self.asset_over() {
            self.children.tree.get_mut().scroll_at_edge(layout.tree, SceneTree::LIST, at, PAST * dt);
            self.carry_over_tree(Some(at), layout.tree);
        }
    }

    /// Whether something of the workspace lies over a pane at this point, such as a list that is open.
    fn is_covered(&self, point: Vec2) -> bool {
        self.hit(point).is_some_and(|hit| hit != Hit::AddEntity)
    }

    /// Gives an event to the panes around the viewport. `false` leaves it to the viewport and to what is drawn here.
    pub(super) fn event_in_panes(&mut self, ctx: &mut EventCtx, event: &Event, layout: &Regions) -> bool {
        let begins = matches!(&event.event, InputEvent::Pointer(pointer) if pointer.phase == Phase::Down);
        let points = matches!(event.event, InputEvent::Pointer(_) | InputEvent::MouseMotion(_) | InputEvent::Scroll(_));
        let is_free = self.children.have_pointer() || self.drag.is_none() && !self.is_covered(event.mouse);
        if points && !is_free {
            self.children.leave(ctx);
            if begins {
                // What lies over a pane has the keyboard as well.
                self.children.give_keyboard_back(ctx);
            }
            return false;
        }
        let is_open = self.popup.is_some() || self.edit.is_some() || self.popover.is_some();
        // Nothing moves below an open list.
        let moves_below = self.popup.is_some() && matches!(event.event, InputEvent::Scroll(_));
        if is_open && !points || moves_below {
            return false;
        }
        self.children.tree.place(layout.tree);
        // An editor may have come in front since the last frame.
        self.children.tree.show(!self.editors.is_in_front());
        self.children.dock.place(layout.dock);
        self.children.dock.show(!self.editors.hide_dock());
        let is_in_tree = self.children.tree.covers(event.mouse);
        if begins && is_open && (is_in_tree || self.children.dock.covers(event.mouse)) {
            // As with a press anywhere else beside a list, what was typed counts and the list closes.
            self.leave_edit();
            let is_opener = is_in_tree && match self.popup {
                Some(Popup::Create) => self.add_button(layout.tree).is_some_and(|button| button.contains(event.mouse)),
                Some(Popup::SelectionSets) => self.selection_sets_button(layout.tree).is_some_and(|button| button.contains(event.mouse)),
                _ => false,
            };
            if !is_opener {
                (self.popup, self.edit) = (None, None);
            }
            self.popover = None;
        }
        self.update_tree();
        self.update_markers();
        let was_over = self.children.are_under_pointer();
        let had = self.children.event(ctx, event);
        self.grant_wishes(ctx);
        self.grant_dock_wishes(ctx, ctx.bounds);
        self.follow_card(ctx, ctx.bounds);
        // What was under the pointer until now hears that it went away.
        let moves = !matches!(&event.event, InputEvent::Pointer(pointer) if pointer.phase != Phase::Move);
        let comes = points && moves && !was_over && self.children.are_under_pointer();
        had && !comes
    }
}
