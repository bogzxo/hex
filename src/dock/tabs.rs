//! Document tab ordering, pinned clustering, preview tab lifecycle, tear-off drop
//! zones, and `horizon_ui::choices::TabStrip` binding.
//!
//! Direct Rust port of C# `DawnScene.Tabs.cs`.

use horizon_core::{Rect, Vec2};
use horizon_ui::choices::{TabItem, TabStrip};
use horizon_ui::lists::TabStripView;

use super::split_tree::DocumentRef;

/// Threshold (seconds) for double-clicking a preview tab to promote it.
pub const TAB_DOUBLE_CLICK_SECONDS: f64 = 0.45;

/// Internal drop target highlighted while tearing a tab or dragging a document proxy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum InternalDropZone {
    #[default]
    None,
    Terminal,
    Agents,
    SplitLeft,
    SplitRight,
}

/// Visual overlay descriptor for an active internal drop target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropPreview {
    pub zone: InternalDropZone,
    pub label: &'static str,
    pub icon: &'static str,
    pub bounds: Rect,
}

/// Logical destination resolved from a tab strip index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabSlotTarget {
    None,
    Preview,
    Document(usize),
}

/// In-flight tab tear-off drag state.
#[derive(Clone, Debug, PartialEq)]
pub struct TabTearState {
    pub pane_id: u32,
    pub tab_index: usize,
    pub doc_key: String,
    pub pointer: Vec2,
    pub preview: Option<DropPreview>,
}

/// Tracks the last tab click to detect double-click promotion of preview tabs.
#[derive(Clone, Debug, Default)]
pub struct TabClickTracker {
    last_key: Option<String>,
    last_time_s: f64,
}

impl TabClickTracker {
    /// Records a click on `key` at monotonic `now_s` seconds and returns `true` when
    /// it qualifies as a double-click within [`TAB_DOUBLE_CLICK_SECONDS`].
    pub fn record_click(&mut self, key: &str, now_s: f64) -> bool {
        let double_clicked = self.last_key.as_deref() == Some(key)
            && (now_s - self.last_time_s) >= 0.0
            && (now_s - self.last_time_s) < TAB_DOUBLE_CLICK_SECONDS;
        self.last_key = Some(key.to_owned());
        self.last_time_s = now_s;
        double_clicked
    }

    pub fn clear(&mut self) {
        self.last_key = None;
        self.last_time_s = 0.0;
    }
}

/// Resolves the tab-strip index occupied by the Horizon Game Preview tab, if open.
#[must_use]
pub fn resolve_horizon_tab_slot(
    document_count: usize,
    pinned_count: usize,
    has_horizon_tab: bool,
    stored_index: usize,
) -> Option<usize> {
    if !has_horizon_tab {
        return None;
    }
    let min_slot = pinned_count.min(document_count);
    let max_slot = document_count.max(min_slot);
    Some(stored_index.clamp(min_slot, max_slot))
}

/// Maps a visible tab-strip index to either the Horizon preview tab or a document index.
#[must_use]
pub fn resolve_tab_target(
    tab_index: usize,
    document_count: usize,
    horizon_slot: Option<usize>,
) -> TabSlotTarget {
    if let Some(slot) = horizon_slot {
        if tab_index == slot {
            return TabSlotTarget::Preview;
        }
        let doc_index = if tab_index < slot {
            tab_index
        } else {
            tab_index - 1
        };
        if doc_index < document_count {
            TabSlotTarget::Document(doc_index)
        } else {
            TabSlotTarget::None
        }
    } else if tab_index < document_count {
        TabSlotTarget::Document(tab_index)
    } else {
        TabSlotTarget::None
    }
}

/// Maps a document list index to its visible tab-strip index accounting for the preview slot.
#[must_use]
pub fn document_to_tab_index(doc_index: usize, horizon_slot: Option<usize>) -> usize {
    match horizon_slot {
        Some(slot) if doc_index >= slot => doc_index + 1,
        _ => doc_index,
    }
}

/// Reorders tabs while keeping pinned documents clustered at the front and non-pinned
/// documents after them, matching C# `DawnScene.ReorderTabs`.
///
/// Returns `(moved, clamped_differed)`.
pub fn reorder_tabs<T>(
    docs: &mut Vec<T>,
    is_pinned: impl Fn(&T) -> bool,
    has_horizon_tab: bool,
    stored_horizon_index: &mut usize,
    from: usize,
    to: usize,
) -> (bool, bool) {
    let total_tabs = docs.len() + usize::from(has_horizon_tab);
    if from >= total_tabs || to >= total_tabs || from == to {
        return (false, false);
    }

    let pinned_before = docs.iter().filter(|d| is_pinned(d)).count();
    let preview_slot = resolve_horizon_tab_slot(
        docs.len(),
        pinned_before,
        has_horizon_tab,
        *stored_horizon_index,
    );

    let mut unified: Vec<Option<T>> = Vec::with_capacity(total_tabs);
    for doc in docs.drain(..) {
        if has_horizon_tab && Some(unified.len()) == preview_slot {
            unified.push(None);
        }
        unified.push(Some(doc));
    }
    if has_horizon_tab && Some(unified.len()) == preview_slot {
        unified.push(None);
    }

    let moved = unified.remove(from);
    let pinned_remaining = unified
        .iter()
        .filter(|entry| entry.as_ref().is_some_and(&is_pinned))
        .count();

    let moved_pinned = moved.as_ref().is_some_and(&is_pinned);
    let clamped = if moved_pinned {
        to.min(pinned_remaining)
    } else {
        to.clamp(pinned_remaining, unified.len())
    };
    let clamped_differed = clamped != to;

    unified.insert(clamped, moved);

    let mut new_horizon_slot = usize::MAX;
    for (i, entry) in unified.into_iter().enumerate() {
        match entry {
            Some(doc) => docs.push(doc),
            None => new_horizon_slot = i,
        }
    }
    if has_horizon_tab {
        *stored_horizon_index = new_horizon_slot;
    }
    (true, clamped_differed)
}

/// Pins or unpins the document matching `key` and repositions it at the boundary
/// between pinned and unpinned tabs so pinned tabs stay clustered at the front.
pub fn pin_document_in_list(docs: &mut Vec<DocumentRef>, key: &str, pin: bool) -> bool {
    let Some(idx) = docs.iter().position(|d| d.key == key) else {
        return false;
    };
    if docs[idx].pinned == pin {
        return false;
    }
    let mut doc = docs.remove(idx);
    doc.pinned = pin;
    if pin {
        doc.preview = false;
    }
    let insert_at = docs.iter().take_while(|d| d.pinned).count();
    docs.insert(insert_at, doc);
    true
}

/// Promotes an ephemeral preview tab to a permanent tab.
pub fn promote_preview_in_list(docs: &mut [DocumentRef], key: &str) -> bool {
    let Some(doc) = docs.iter_mut().find(|d| d.key == key) else {
        return false;
    };
    if !doc.preview {
        return false;
    }
    doc.preview = false;
    true
}

/// Inserts or replaces an unmodified preview tab in place, returning the replaced key if any.
pub fn open_preview_in_list(
    docs: &mut Vec<DocumentRef>,
    mut new_doc: DocumentRef,
) -> Option<String> {
    if docs.iter().any(|d| d.key == new_doc.key) {
        return None;
    }
    new_doc.preview = true;
    if let Some(prev_idx) = docs
        .iter()
        .position(|d| d.preview && !d.modified && !d.pinned)
    {
        let replaced = std::mem::replace(&mut docs[prev_idx], new_doc);
        Some(replaced.key)
    } else {
        docs.push(new_doc);
        None
    }
}

/// Resolves an internal drop zone while dragging a file proxy across the workbench.
#[must_use]
pub fn find_internal_drop_zone(
    point: Vec2,
    terminal_bounds: Option<Rect>,
    agents_bounds: Option<Rect>,
    editor_bounds: Option<Rect>,
    allow_split: bool,
) -> DropPreview {
    if let Some(rect) = terminal_bounds
        && !rect.is_empty()
        && rect.contains(point)
    {
        return DropPreview {
            zone: InternalDropZone::Terminal,
            label: "Insert path in Terminal",
            icon: "terminal",
            bounds: rect,
        };
    }
    if let Some(rect) = agents_bounds
        && !rect.is_empty()
        && rect.contains(point)
    {
        return DropPreview {
            zone: InternalDropZone::Agents,
            label: "Mention @file in Agent",
            icon: "robot",
            bounds: rect,
        };
    }
    if allow_split
        && let Some(area) = editor_bounds
        && !area.is_empty()
        && area.contains(point)
    {
        let right_half = point.x >= area.center().x;
        let half = if right_half {
            Rect::new(area.center().x, area.y, area.width * 0.5, area.height)
        } else {
            Rect::new(area.x, area.y, area.width * 0.5, area.height)
        };
        return DropPreview {
            zone: if right_half {
                InternalDropZone::SplitRight
            } else {
                InternalDropZone::SplitLeft
            },
            label: "Open to the side",
            icon: "split-horizontal",
            bounds: half,
        };
    }
    DropPreview {
        zone: InternalDropZone::None,
        label: "",
        icon: "",
        bounds: Rect::ZERO,
    }
}

/// Resolves the split preview for tearing a document tab over the editor viewport.
#[must_use]
pub fn find_tab_tear_off_zone(
    doc: &DocumentRef,
    point: Vec2,
    editor_bounds: Rect,
) -> Option<DropPreview> {
    if !doc.can_split() || editor_bounds.is_empty() || !editor_bounds.contains(point) {
        return None;
    }
    let right_half = point.x >= editor_bounds.center().x;
    let half = if right_half {
        Rect::new(
            editor_bounds.center().x,
            editor_bounds.y,
            editor_bounds.width * 0.5,
            editor_bounds.height,
        )
    } else {
        Rect::new(
            editor_bounds.x,
            editor_bounds.y,
            editor_bounds.width * 0.5,
            editor_bounds.height,
        )
    };
    Some(DropPreview {
        zone: if right_half {
            InternalDropZone::SplitRight
        } else {
            InternalDropZone::SplitLeft
        },
        label: "Open to the side",
        icon: "split-horizontal",
        bounds: half,
    })
}

/// Stable identifier used for the Horizon Game Preview tab inside `TabStrip<String>`.
pub const HORIZON_PREVIEW_TAB_ID: &str = "__hex_horizon_preview__";

/// Builds a `horizon_ui::choices::TabStrip<String>` representing `docs` and the optional
/// Horizon Game Preview tab.
#[must_use]
pub fn build_tab_strip(
    docs: &[DocumentRef],
    active_key: Option<&str>,
    has_horizon_tab: bool,
    horizon_active: bool,
    stored_horizon_index: usize,
) -> TabStrip<String> {
    let pinned_count = docs.iter().filter(|d| d.pinned).count();
    let preview_slot = resolve_horizon_tab_slot(
        docs.len(),
        pinned_count,
        has_horizon_tab,
        stored_horizon_index,
    );

    let mut items = Vec::with_capacity(docs.len() + usize::from(has_horizon_tab));
    for doc in docs {
        if has_horizon_tab && Some(items.len()) == preview_slot {
            items.push(TabItem::new(
                HORIZON_PREVIEW_TAB_ID.to_owned(),
                "Game Preview",
            ));
        }
        items.push(tab_item_for_doc(doc));
    }
    if has_horizon_tab && Some(items.len()) == preview_slot {
        items.push(TabItem::new(
            HORIZON_PREVIEW_TAB_ID.to_owned(),
            "Game Preview",
        ));
    }

    let mut strip = TabStrip::new(items);
    strip.set_hide_clipped_tabs(true);
    if horizon_active && let Some(slot) = preview_slot {
        strip.set_active(slot);
    } else if let Some(key) = active_key
        && let Some(doc_idx) = docs.iter().position(|d| d.key == key)
    {
        strip.set_active(document_to_tab_index(doc_idx, preview_slot));
    }
    strip
}

/// Wraps [`build_tab_strip`] in a retained [`TabStripView`] widget.
#[must_use]
pub fn build_tab_strip_view(
    docs: &[DocumentRef],
    active_key: Option<&str>,
    has_horizon_tab: bool,
    horizon_active: bool,
    stored_horizon_index: usize,
) -> TabStripView {
    TabStripView::new(build_tab_strip(
        docs,
        active_key,
        has_horizon_tab,
        horizon_active,
        stored_horizon_index,
    ))
    .with_hide_clipped_tabs(true)
}

/// Rebuilds `strip` in place while preserving user-configured display settings.
pub fn sync_tab_strip(
    strip: &mut TabStrip<String>,
    docs: &[DocumentRef],
    active_key: Option<&str>,
    has_horizon_tab: bool,
    horizon_active: bool,
    stored_horizon_index: usize,
) {
    let text_scale = strip.text_scale();
    let max_tab_width = strip.max_tab_width();
    let hide_clipped = strip.hide_clipped_tabs();
    let scroll_x = strip.scroll_x();

    let mut next = build_tab_strip(
        docs,
        active_key,
        has_horizon_tab,
        horizon_active,
        stored_horizon_index,
    );
    next.set_text_scale(text_scale);
    next.set_max_tab_width(max_tab_width);
    next.set_hide_clipped_tabs(hide_clipped);
    next.set_scroll_x(scroll_x);
    *strip = next;
}

fn tab_item_for_doc(doc: &DocumentRef) -> TabItem<String> {
    let mut label = String::new();
    if doc.pinned {
        label.push_str("[P] ");
    }
    label.push_str(&doc.title);
    if doc.modified {
        label.push_str(" •");
    }
    let item = TabItem::new(doc.key.clone(), label).with_closable(!doc.pinned);
    match doc
        .path
        .as_deref()
        .and_then(crate::workspace::hor_kind_icon)
    {
        Some(icon) => item.with_icon(icon),
        None => item,
    }
}
