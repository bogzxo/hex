//! Floating auxiliary editor window lifecycle, Always-on-Top pinning, cascading
//! initial placement, and per-document bounds memory.
//!
//! Direct Rust port of C# `DawnScene.AuxiliaryWindow.cs`.

use std::collections::HashMap;

use horizon_core::Rect;

use super::split_tree::DocumentRef;

pub const AUX_DEFAULT_WIDTH: f32 = 560.0;
pub const AUX_DEFAULT_HEIGHT: f32 = 420.0;
pub const AUX_MIN_WIDTH: f32 = 300.0;
pub const AUX_MIN_HEIGHT: f32 = 200.0;
pub const AUX_CASCADE_STEP: f32 = 26.0;

/// Pure lifecycle, pin state, and bounds-memory model for a floating auxiliary editor window.
#[derive(Clone, Debug, PartialEq)]
pub struct AuxiliaryWindowState {
    pub id: u32,
    pub doc_key: String,
    pub title: String,
    pub bounds: Rect,
    pub always_on_top: bool,
    pub is_open: bool,
    pub uses_native_host: bool,
}

impl AuxiliaryWindowState {
    /// Creates a new open auxiliary window state.
    #[must_use]
    pub fn new(
        id: u32,
        doc_key: impl Into<String>,
        title: impl Into<String>,
        bounds: Rect,
        always_on_top: bool,
    ) -> Self {
        Self {
            id,
            doc_key: doc_key.into(),
            title: title.into(),
            bounds,
            always_on_top,
            is_open: true,
            uses_native_host: false,
        }
    }

    /// Toggles the Always-on-Top pin flag and returns the new value.
    pub fn toggle_always_on_top(&mut self) -> bool {
        self.always_on_top = !self.always_on_top;
        self.always_on_top
    }

    /// Updates stored bounds when non-empty.
    pub fn update_bounds(&mut self, bounds: Rect) {
        if !bounds.is_empty() {
            self.bounds = bounds;
        }
    }

    /// Marks the window closed.
    pub fn close(&mut self) {
        self.is_open = false;
    }
}

/// Manages open floating auxiliary editor windows and remembered bounds per document key.
#[derive(Clone, Debug, Default)]
pub struct AuxiliaryWindowManager {
    windows: Vec<AuxiliaryWindowState>,
    bounds_memory: HashMap<String, Rect>,
    next_id: u32,
}

impl AuxiliaryWindowManager {
    /// Creates an empty auxiliary window manager with zero side effects.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// All currently open auxiliary editor windows.
    #[must_use]
    pub fn windows(&self) -> &[AuxiliaryWindowState] {
        &self.windows
    }

    /// Number of currently open auxiliary windows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.windows.len()
    }

    /// Whether no auxiliary windows are open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// Finds an open auxiliary window by numeric id.
    #[must_use]
    pub fn find(&self, window_id: u32) -> Option<&AuxiliaryWindowState> {
        self.windows.iter().find(|w| w.id == window_id)
    }

    /// Finds a mutable open auxiliary window by numeric id.
    pub fn find_mut(&mut self, window_id: u32) -> Option<&mut AuxiliaryWindowState> {
        self.windows.iter_mut().find(|w| w.id == window_id)
    }

    /// Finds an open auxiliary window displaying `doc_key`.
    #[must_use]
    pub fn find_by_doc(&self, doc_key: &str) -> Option<&AuxiliaryWindowState> {
        self.windows
            .iter()
            .find(|w| w.doc_key.eq_ignore_ascii_case(doc_key))
    }

    /// Opens an auxiliary floating window for `doc`, or returns the existing one when
    /// already torn off. Returns `(window_state, newly_created)`.
    pub fn tear_off(
        &mut self,
        doc: &DocumentRef,
        frame_bounds: Rect,
    ) -> Option<(AuxiliaryWindowState, bool)> {
        if !doc.can_split() {
            return None;
        }
        if let Some(existing) = self.find_by_doc(&doc.key).cloned() {
            return Some((existing, false));
        }
        if self.next_id == 0 {
            self.next_id = 1;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let bounds = self.resolve_initial_bounds(&doc.key, frame_bounds);
        let title = format_auxiliary_title(doc, false);
        let state = AuxiliaryWindowState::new(id, doc.key.clone(), title, bounds, false);
        self.bounds_memory.insert(memory_key(&doc.key), bounds);
        self.windows.push(state.clone());
        Some((state, true))
    }

    /// Toggles the Always-on-Top state of `window_id` and updates its formatted title.
    pub fn toggle_always_on_top(
        &mut self,
        window_id: u32,
        doc: Option<&DocumentRef>,
    ) -> Option<AuxiliaryWindowState> {
        let win = self.windows.iter_mut().find(|w| w.id == window_id)?;
        let pinned = win.toggle_always_on_top();
        if let Some(doc) = doc {
            win.title = format_auxiliary_title(doc, pinned);
        }
        Some(win.clone())
    }

    /// Records updated bounds for `window_id` and persists them in bounds memory.
    pub fn update_bounds(&mut self, window_id: u32, bounds: Rect) -> bool {
        let Some(win) = self.windows.iter_mut().find(|w| w.id == window_id) else {
            return false;
        };
        if bounds.is_empty() {
            return false;
        }
        win.update_bounds(bounds);
        self.bounds_memory.insert(memory_key(&win.doc_key), bounds);
        true
    }

    /// Closes `window_id`, remembering its bounds and returning the closed state.
    pub fn close(&mut self, window_id: u32) -> Option<AuxiliaryWindowState> {
        let idx = self.windows.iter().position(|w| w.id == window_id)?;
        let mut win = self.windows.remove(idx);
        if !win.bounds.is_empty() {
            self.bounds_memory.insert(memory_key(&win.doc_key), win.bounds);
        }
        win.close();
        Some(win)
    }

    /// Remembered bounds for `doc_key`, if the document was previously floated.
    #[must_use]
    pub fn remembered_bounds(&self, doc_key: &str) -> Option<Rect> {
        self.bounds_memory.get(&memory_key(doc_key)).copied()
    }

    /// Refreshes auxiliary window titles and closes any windows whose document was closed
    /// or became non-splittable. Returns closed window states.
    pub fn sync_with_documents<'a>(
        &mut self,
        lookup: impl Fn(&str) -> Option<&'a DocumentRef>,
    ) -> Vec<AuxiliaryWindowState> {
        let mut closed = Vec::new();
        let mut i = self.windows.len();
        while i > 0 {
            i -= 1;
            let key = self.windows[i].doc_key.clone();
            match lookup(&key) {
                Some(doc) if doc.can_split() => {
                    let expected = format_auxiliary_title(doc, self.windows[i].always_on_top);
                    if self.windows[i].title != expected {
                        self.windows[i].title = expected;
                    }
                }
                _ => {
                    let mut win = self.windows.remove(i);
                    if !win.bounds.is_empty() {
                        self.bounds_memory.insert(memory_key(&win.doc_key), win.bounds);
                    }
                    win.close();
                    closed.push(win);
                }
            }
        }
        closed
    }

    /// Returns window IDs sorted back-to-front with Always-on-Top windows last (on top).
    #[must_use]
    pub fn z_ordered_ids(&self) -> Vec<u32> {
        let mut normal = Vec::new();
        let mut pinned = Vec::new();
        for win in &self.windows {
            if win.always_on_top {
                pinned.push(win.id);
            } else {
                normal.push(win.id);
            }
        }
        normal.extend(pinned);
        normal
    }

    /// Picks the target auxiliary window for commands like Toggle Always-on-Top:
    /// prefers the window displaying `active_doc_key`, otherwise the most recently opened.
    #[must_use]
    pub fn resolve_target(&self, active_doc_key: Option<&str>) -> Option<u32> {
        if let Some(key) = active_doc_key
            && let Some(win) = self.find_by_doc(key)
        {
            return Some(win.id);
        }
        self.windows.last().map(|w| w.id)
    }

    fn resolve_initial_bounds(&self, doc_key: &str, frame_bounds: Rect) -> Rect {
        if let Some(&remembered) = self.bounds_memory.get(&memory_key(doc_key))
            && !remembered.is_empty()
        {
            return clamp_auxiliary_bounds(remembered, frame_bounds);
        }
        let cascade = ((self.windows.len() % 5) as f32) * AUX_CASCADE_STEP;
        if !frame_bounds.is_empty() {
            let width = AUX_DEFAULT_WIDTH.clamp(
                AUX_MIN_WIDTH,
                AUX_MIN_WIDTH.max(frame_bounds.width - 48.0),
            );
            let height = AUX_DEFAULT_HEIGHT.clamp(
                AUX_MIN_HEIGHT,
                AUX_MIN_HEIGHT.max(frame_bounds.height - 72.0),
            );
            let x = frame_bounds.x + 24.0_f32.max((frame_bounds.width - width) * 0.5 + cascade);
            let y = frame_bounds.y + 24.0_f32.max((frame_bounds.height - height) * 0.5 + cascade);
            return clamp_auxiliary_bounds(Rect::new(x, y, width, height), frame_bounds);
        }
        Rect::new(
            120.0 + cascade,
            120.0 + cascade,
            AUX_DEFAULT_WIDTH,
            AUX_DEFAULT_HEIGHT,
        )
    }
}

/// Formats an auxiliary window title (`"<name> * · Pinned"`).
#[must_use]
pub fn format_auxiliary_title(doc: &DocumentRef, always_on_top: bool) -> String {
    let mut title = doc.title.clone();
    if doc.modified {
        title.push_str(" *");
    }
    if always_on_top {
        title.push_str(" · Pinned");
    }
    title
}

/// Clamps candidate auxiliary window bounds inside `frame_bounds`.
#[must_use]
pub fn clamp_auxiliary_bounds(candidate: Rect, frame_bounds: Rect) -> Rect {
    if frame_bounds.is_empty() {
        return candidate;
    }
    let max_w = AUX_MIN_WIDTH.max(frame_bounds.width - 24.0);
    let max_h = AUX_MIN_HEIGHT.max(frame_bounds.height - 24.0);
    let width = candidate.width.clamp(AUX_MIN_WIDTH, max_w);
    let height = candidate.height.clamp(AUX_MIN_HEIGHT, max_h);
    let min_x = frame_bounds.x + 12.0;
    let max_x = min_x.max(frame_bounds.right() - width - 12.0);
    let min_y = frame_bounds.y + 12.0;
    let max_y = min_y.max(frame_bounds.bottom() - height - 12.0);
    Rect::new(
        candidate.x.clamp(min_x, max_x),
        candidate.y.clamp(min_y, max_y),
        width,
        height,
    )
}

fn memory_key(doc_key: &str) -> String {
    doc_key.to_ascii_lowercase()
}
