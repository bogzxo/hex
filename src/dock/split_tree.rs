//! N-pane binary editor split tree and side-column drag sizing.
//!
//! Direct Rust port of C# `Hex.Dawn.DawnEditorSplitTree`, `EditorPaneGroup`,
//! `EditorSplitNode`, `EditorSplitDivider`, and `HexSideColumns`.
//!
//! Documents are stored strictly as lightweight metadata descriptors
//! ([`DocumentRef`]); text buffers remain owned by `Editor`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use horizon_core::{Rect, Vec2};

/// Orientation of an editor split branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditorSplitAxis {
    /// Side by side: first child on the left, second child on the right.
    Horizontal,
    /// Stacked: first child on top, second child on the bottom (Y-down screen space).
    Vertical,
}

/// Cardinal direction for spatial focus navigation between editor panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Lightweight document metadata held inside an editor pane group.
///
/// Buffer contents are owned by `Editor`; `Dock` only tracks identity, display
/// labels, and tab flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentRef {
    /// Stable identity key (normalized file path or synthetic id like `"untitled:1"`).
    pub key: String,
    /// Backing filesystem path, if the document is saved or opened from disk.
    pub path: Option<PathBuf>,
    /// Display title shown on the tab (usually filename or `"Untitled"`).
    pub title: String,
    /// Whether this document is a text buffer (eligible for split/tear-off).
    pub is_text: bool,
    /// Whether this document is currently a merge conflict view (blocks tear-off).
    pub has_merge: bool,
    /// Whether the buffer has unsaved edits.
    pub modified: bool,
    /// Whether the tab is pinned to the front of its pane group.
    pub pinned: bool,
    /// Whether the tab is an ephemeral preview tab (replaced on next preview open).
    pub preview: bool,
}

impl DocumentRef {
    /// Creates a document reference backed by a filesystem path.
    #[must_use]
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let key = path_key(&path);
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self {
            key,
            path: Some(path),
            title,
            is_text: true,
            has_merge: false,
            modified: false,
            pinned: false,
            preview: false,
        }
    }

    /// Creates an untitled/virtual document reference with an explicit stable key.
    #[must_use]
    pub fn untitled(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            path: None,
            title: title.into(),
            is_text: true,
            has_merge: false,
            modified: false,
            pinned: false,
            preview: false,
        }
    }

    /// Whether this document can be split or torn off into another pane.
    #[must_use]
    pub const fn can_split(&self) -> bool {
        self.is_text && !self.has_merge
    }
}

/// Normalizes a path into a stable tab key (lowercased forward slashes on Windows).
#[must_use]
pub fn path_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        raw.to_lowercase()
    } else {
        raw
    }
}

/// A single editor pane group holding an ordered tab list and active document key.
#[derive(Clone, Debug)]
pub struct EditorPaneGroup {
    id: u32,
    documents: Vec<DocumentRef>,
    active_key: Option<String>,
    maximized: bool,
    bounds: Rect,
}

impl EditorPaneGroup {
    /// Creates a pane group with an optional initial document.
    #[must_use]
    pub fn new(id: u32, initial_document: Option<DocumentRef>) -> Self {
        let mut group = Self {
            id,
            documents: Vec::new(),
            active_key: None,
            maximized: false,
            bounds: Rect::ZERO,
        };
        if let Some(doc) = initial_document {
            group.add_or_activate(doc);
        }
        group
    }

    /// Stable numeric identifier for this pane group within its [`EditorSplitTree`].
    #[must_use]
    pub const fn id(&self) -> u32 {
        self.id
    }

    /// Ordered document references associated with this pane group.
    #[must_use]
    pub fn documents(&self) -> &[DocumentRef] {
        &self.documents
    }

    /// Mutable ordered document references (used by tab reorder/preview helpers).
    pub fn documents_mut(&mut self) -> &mut Vec<DocumentRef> {
        &mut self.documents
    }

    /// Key of the currently active document in this pane group, if any.
    #[must_use]
    pub fn active_key(&self) -> Option<&str> {
        self.active_key.as_deref()
    }

    /// Currently active document in this pane group, if any.
    #[must_use]
    pub fn active_document(&self) -> Option<&DocumentRef> {
        let key = self.active_key.as_deref()?;
        self.documents.iter().find(|d| d.key == key)
    }

    /// Index of the currently active document in this pane group, if any.
    #[must_use]
    pub fn active_index(&self) -> Option<usize> {
        let key = self.active_key.as_deref()?;
        self.documents.iter().position(|d| d.key == key)
    }

    /// Whether this pane group is temporarily maximized over the editor area.
    #[must_use]
    pub const fn is_maximized(&self) -> bool {
        self.maximized
    }

    /// Most recent rectangle assigned by [`EditorSplitTree::compute_layout`].
    #[must_use]
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Number of pinned tabs in this pane group.
    #[must_use]
    pub fn pinned_count(&self) -> usize {
        self.documents.iter().filter(|d| d.pinned).count()
    }

    /// Whether this pane group contains a document with `key`.
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.documents.iter().any(|d| d.key == key)
    }

    /// Index of the document matching `key`, if present.
    #[must_use]
    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.documents.iter().position(|d| d.key == key)
    }

    /// Reference to the document matching `key`, if present.
    #[must_use]
    pub fn document(&self, key: &str) -> Option<&DocumentRef> {
        self.documents.iter().find(|d| d.key == key)
    }

    /// Mutable reference to the document matching `key`, if present.
    pub fn document_mut(&mut self, key: &str) -> Option<&mut DocumentRef> {
        self.documents.iter_mut().find(|d| d.key == key)
    }

    /// Adds `doc` if absent and makes it active.
    pub fn add_or_activate(&mut self, doc: DocumentRef) {
        let key = doc.key.clone();
        if let Some(existing) = self.documents.iter_mut().find(|d| d.key == key) {
            // Preserve user pin state when re-activating; refresh metadata only if caller passed updates.
            existing.title = doc.title;
            existing.path = doc.path;
            existing.is_text = doc.is_text;
            existing.has_merge = doc.has_merge;
        } else {
            self.documents.push(doc);
        }
        self.active_key = Some(key);
    }

    /// Activates an existing document by key. Returns `false` if not in this group.
    pub fn activate(&mut self, key: &str) -> bool {
        if self.contains(key) {
            self.active_key = Some(key.to_owned());
            true
        } else {
            false
        }
    }

    /// Removes the document with `key`. Mirrors C# selection fallback (`clamp(index - 1, 0, len - 1)`).
    pub fn remove_document(&mut self, key: &str) -> Option<DocumentRef> {
        let index = self.documents.iter().position(|d| d.key == key)?;
        let removed = self.documents.remove(index);
        if self.active_key.as_deref() == Some(key) {
            self.active_key = if self.documents.is_empty() {
                None
            } else {
                let next_idx = index.saturating_sub(1).min(self.documents.len() - 1);
                Some(self.documents[next_idx].key.clone())
            };
        }
        Some(removed)
    }
}

/// Binary split node or leaf pane group.
#[derive(Clone, Debug)]
enum SplitNode {
    Leaf {
        group: EditorPaneGroup,
        bounds: Rect,
    },
    Branch {
        axis: EditorSplitAxis,
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
        bounds: Rect,
    },
}

impl SplitNode {
    /// Minimum ratio allowed for the first child of a split branch.
    pub const MIN_RATIO: f32 = 0.15;
    /// Maximum ratio allowed for the first child of a split branch.
    pub const MAX_RATIO: f32 = 0.85;

    fn clamp_ratio(value: f32) -> f32 {
        if !value.is_finite() {
            0.5
        } else {
            value.clamp(Self::MIN_RATIO, Self::MAX_RATIO)
        }
    }

    fn bounds(&self) -> Rect {
        match self {
            Self::Leaf { bounds, .. } | Self::Branch { bounds, .. } => *bounds,
        }
    }

    fn span_count(&self, axis: EditorSplitAxis) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Branch {
                axis: node_axis,
                first,
                second,
                ..
            } => {
                let a = first.span_count(axis);
                let b = second.span_count(axis);
                if *node_axis == axis { a + b } else { a.max(b) }
            }
        }
    }

    fn clear_bounds(&mut self) {
        match self {
            Self::Leaf { group, bounds } => {
                *bounds = Rect::ZERO;
                group.bounds = Rect::ZERO;
            }
            Self::Branch {
                first,
                second,
                bounds,
                ..
            } => {
                *bounds = Rect::ZERO;
                first.clear_bounds();
                second.clear_bounds();
            }
        }
    }

    fn first_leaf_id(&self) -> u32 {
        match self {
            Self::Leaf { group, .. } => group.id,
            Self::Branch { first, .. } => first.first_leaf_id(),
        }
    }

    fn find_group(&self, pane_id: u32) -> Option<&EditorPaneGroup> {
        match self {
            Self::Leaf { group, .. } => (group.id == pane_id).then_some(group),
            Self::Branch { first, second, .. } => {
                first.find_group(pane_id).or_else(|| second.find_group(pane_id))
            }
        }
    }

    fn find_group_mut(&mut self, pane_id: u32) -> Option<&mut EditorPaneGroup> {
        match self {
            Self::Leaf { group, .. } => (group.id == pane_id).then_some(group),
            Self::Branch { first, second, .. } => first
                .find_group_mut(pane_id)
                .or_else(|| second.find_group_mut(pane_id)),
        }
    }

    fn collect_groups(&self, out: &mut Vec<u32>) {
        match self {
            Self::Leaf { group, .. } => out.push(group.id),
            Self::Branch { first, second, .. } => {
                first.collect_groups(out);
                second.collect_groups(out);
            }
        }
    }

    fn clear_maximized(&mut self) {
        match self {
            Self::Leaf { group, .. } => group.maximized = false,
            Self::Branch { first, second, .. } => {
                first.clear_maximized();
                second.clear_maximized();
            }
        }
    }

    fn find_maximized_mut(&mut self) -> Option<&mut EditorPaneGroup> {
        match self {
            Self::Leaf { group, .. } => group.maximized.then_some(group),
            Self::Branch { first, second, .. } => first
                .find_maximized_mut()
                .or_else(|| second.find_maximized_mut()),
        }
    }

    fn find_maximized_id(&self) -> Option<u32> {
        match self {
            Self::Leaf { group, .. } => group.maximized.then_some(group.id),
            Self::Branch { first, second, .. } => first
                .find_maximized_id()
                .or_else(|| second.find_maximized_id()),
        }
    }

    fn equalize(&mut self) {
        if let Self::Branch {
            axis,
            ratio,
            first,
            second,
            ..
        } = self
        {
            let a = first.span_count(*axis);
            let b = second.span_count(*axis);
            let total = a + b;
            *ratio = Self::clamp_ratio(if total > 0 { a as f32 / total as f32 } else { 0.5 });
            first.equalize();
            second.equalize();
        }
    }

    fn compute_layout(
        &mut self,
        area: Rect,
        rects: &mut HashMap<u32, Rect>,
        gap: f32,
        min_extent: f32,
    ) {
        match self {
            Self::Leaf { group, bounds } => {
                *bounds = area;
                group.bounds = area;
                rects.insert(group.id, area);
            }
            Self::Branch {
                axis,
                ratio,
                first,
                second,
                bounds,
            } => {
                *bounds = area;
                let horizontal = *axis == EditorSplitAxis::Horizontal;
                let total = if horizontal { area.width } else { area.height };
                let effective_gap = gap.min(total.max(0.0));
                let available = (total - effective_gap).max(0.0);
                let mut first_size = (available * Self::clamp_ratio(*ratio)).round();

                if available >= min_extent * 2.0 {
                    first_size = first_size.clamp(min_extent, available - min_extent);
                } else {
                    first_size = first_size.clamp(0.0, available);
                }

                let (first_rect, second_rect) = if horizontal {
                    (
                        Rect::new(area.x, area.y, first_size, area.height),
                        Rect::new(
                            area.x + first_size + effective_gap,
                            area.y,
                            (available - first_size).max(0.0),
                            area.height,
                        ),
                    )
                } else {
                    // Screen/UI space in Rust Horizon is Y-down: first is top, second is bottom.
                    (
                        Rect::new(area.x, area.y, area.width, first_size),
                        Rect::new(
                            area.x,
                            area.y + first_size + effective_gap,
                            area.width,
                            (available - first_size).max(0.0),
                        ),
                    )
                };

                first.compute_layout(first_rect, rects, gap, min_extent);
                second.compute_layout(second_rect, rects, gap, min_extent);
            }
        }
    }

    fn collect_dividers(&self, path: &mut Vec<u8>, out: &mut Vec<EditorSplitDivider>) {
        if let Self::Branch {
            axis,
            ratio,
            first,
            second,
            bounds,
        } = self
        {
            let first_bounds = first.bounds();
            let second_bounds = second.bounds();
            if !bounds.is_empty() && !first_bounds.is_empty() && !second_bounds.is_empty() {
                let divider_rect = match axis {
                    EditorSplitAxis::Horizontal => Rect::new(
                        first_bounds.right(),
                        bounds.y,
                        (second_bounds.x - first_bounds.right()).max(0.0),
                        bounds.height,
                    ),
                    EditorSplitAxis::Vertical => Rect::new(
                        bounds.x,
                        first_bounds.bottom(),
                        bounds.width,
                        (second_bounds.y - first_bounds.bottom()).max(0.0),
                    ),
                };
                out.push(EditorSplitDivider {
                    path: path.clone(),
                    axis: *axis,
                    ratio: *ratio,
                    branch_bounds: *bounds,
                    first_bounds,
                    second_bounds,
                    divider_rect,
                });
            }
            path.push(0);
            first.collect_dividers(path, out);
            path.pop();
            path.push(1);
            second.collect_dividers(path, out);
            path.pop();
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Leaf { group, .. } => match group.active_document() {
                Some(doc) => doc.title.clone(),
                None => format!("pane-{}", group.id),
            },
            Self::Branch {
                axis,
                first,
                second,
                ..
            } => {
                let sep = if *axis == EditorSplitAxis::Horizontal {
                    '|'
                } else {
                    '/'
                };
                format!("[{}{sep}{}]", first.describe(), second.describe())
            }
        }
    }

    fn split_leaf(
        self,
        target_id: u32,
        axis: EditorSplitAxis,
        new_group: EditorPaneGroup,
    ) -> (Self, bool) {
        match self {
            Self::Leaf { group, bounds } if group.id == target_id => {
                let first = Self::Leaf { group, bounds };
                let second = Self::Leaf {
                    group: new_group,
                    bounds: Rect::ZERO,
                };
                (
                    Self::Branch {
                        axis,
                        ratio: 0.5,
                        first: Box::new(first),
                        second: Box::new(second),
                        bounds,
                    },
                    true,
                )
            }
            Self::Leaf { .. } => (self, false),
            Self::Branch {
                axis: node_axis,
                ratio,
                first,
                second,
                bounds,
            } => {
                let (first, split_first) = first.split_leaf(target_id, axis, new_group.clone());
                if split_first {
                    return (
                        Self::Branch {
                            axis: node_axis,
                            ratio,
                            first: Box::new(first),
                            second,
                            bounds,
                        },
                        true,
                    );
                }
                let (second, split_second) = second.split_leaf(target_id, axis, new_group);
                (
                    Self::Branch {
                        axis: node_axis,
                        ratio,
                        first: Box::new(first),
                        second: Box::new(second),
                        bounds,
                    },
                    split_second,
                )
            }
        }
    }

    /// Removes `target_id`, returning `(remaining_node, removed, replacement_focus)`.
    fn close_leaf(self, target_id: u32) -> (Option<Self>, bool, Option<u32>) {
        match self {
            Self::Leaf { group, .. } if group.id == target_id => (None, true, None),
            Self::Leaf { .. } => (Some(self), false, None),
            Self::Branch {
                axis,
                ratio,
                first,
                second,
                bounds,
            } => {
                let (first_res, removed_first, focus_first) = first.close_leaf(target_id);
                if removed_first {
                    return match first_res {
                        None => {
                            let next_focus = second.first_leaf_id();
                            (Some(*second), true, Some(next_focus))
                        }
                        Some(f) => (
                            Some(Self::Branch {
                                axis,
                                ratio,
                                first: Box::new(f),
                                second,
                                bounds,
                            }),
                            true,
                            focus_first,
                        ),
                    };
                }
                let first_node = first_res.expect("unmodified first branch must remain");
                let (second_res, removed_second, focus_second) = second.close_leaf(target_id);
                if removed_second {
                    return match second_res {
                        None => {
                            let next_focus = first_node.first_leaf_id();
                            (Some(first_node), true, Some(next_focus))
                        }
                        Some(s) => (
                            Some(Self::Branch {
                                axis,
                                ratio,
                                first: Box::new(first_node),
                                second: Box::new(s),
                                bounds,
                            }),
                            true,
                            focus_second,
                        ),
                    };
                }
                let second_node = second_res.expect("unmodified second branch must remain");
                (
                    Some(Self::Branch {
                        axis,
                        ratio,
                        first: Box::new(first_node),
                        second: Box::new(second_node),
                        bounds,
                    }),
                    false,
                    None,
                )
            }
        }
    }

    fn branch_at_path_mut(&mut self, path: &[u8]) -> Option<&mut Self> {
        let mut cursor = self;
        for &step in path {
            cursor = match cursor {
                Self::Branch { first, second, .. } => {
                    if step == 0 {
                        first.as_mut()
                    } else {
                        second.as_mut()
                    }
                }
                Self::Leaf { .. } => return None,
            };
        }
        matches!(cursor, Self::Branch { .. }).then_some(cursor)
    }

    fn for_each_leaf(&self, f: &mut impl FnMut(&EditorPaneGroup)) {
        match self {
            Self::Leaf { group, .. } => f(group),
            Self::Branch { first, second, .. } => {
                first.for_each_leaf(f);
                second.for_each_leaf(f);
            }
        }
    }

    fn for_each_leaf_mut(&mut self, f: &mut impl FnMut(&mut EditorPaneGroup)) {
        match self {
            Self::Leaf { group, .. } => f(group),
            Self::Branch { first, second, .. } => {
                first.for_each_leaf_mut(f);
                second.for_each_leaf_mut(f);
            }
        }
    }
}

/// Geometry metadata for an interactive divider belonging to an interior split branch.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorSplitDivider {
    /// Path from root (`0` = first child, `1` = second child).
    pub path: Vec<u8>,
    pub axis: EditorSplitAxis,
    pub ratio: f32,
    pub branch_bounds: Rect,
    pub first_bounds: Rect,
    pub second_bounds: Rect,
    pub divider_rect: Rect,
}

/// Arbitrary N-pane binary split tree for Hex's editor area.
///
/// Mirrors C# `DawnEditorSplitTree` with Y-down coordinates matching Rust Horizon UI.
#[derive(Clone, Debug)]
pub struct EditorSplitTree {
    next_pane_id: u32,
    root: SplitNode,
    active_pane_id: u32,
    leaf_ids: Vec<u32>,
}

impl Default for EditorSplitTree {
    fn default() -> Self {
        Self::new(None)
    }
}

impl EditorSplitTree {
    /// Default gap between split panes in logical pixels.
    pub const DEFAULT_GAP: f32 = 4.0;
    /// Default minimum extent of a split pane along the split axis.
    pub const DEFAULT_MIN_PANE_EXTENT: f32 = 80.0;
    /// Magnetic center snap zone in logical pixels while dragging split dividers.
    pub const SPLIT_SNAP_UNITS: f32 = 12.0;
    /// Minimum split ratio for the first child.
    pub const MIN_RATIO: f32 = SplitNode::MIN_RATIO;
    /// Maximum split ratio for the first child.
    pub const MAX_RATIO: f32 = SplitNode::MAX_RATIO;

    /// Creates a single-pane split tree with an optional initial document.
    #[must_use]
    pub fn new(initial_document: Option<DocumentRef>) -> Self {
        let group = EditorPaneGroup::new(1, initial_document);
        Self {
            next_pane_id: 2,
            root: SplitNode::Leaf {
                group,
                bounds: Rect::ZERO,
            },
            active_pane_id: 1,
            leaf_ids: vec![1],
        }
    }

    /// Number of leaf pane groups in the tree.
    #[must_use]
    pub fn leaf_count(&self) -> usize {
        self.leaf_ids.len()
    }

    /// Whether more than one editor pane is currently visible.
    #[must_use]
    pub fn is_split(&self) -> bool {
        self.leaf_ids.len() > 1
    }

    /// Identifier of the active editor pane group.
    #[must_use]
    pub const fn active_pane_id(&self) -> u32 {
        self.active_pane_id
    }

    /// Ordered pane ids (left-to-right / top-to-bottom DFS).
    #[must_use]
    pub fn pane_ids(&self) -> &[u32] {
        &self.leaf_ids
    }

    /// Returns the active pane group.
    #[must_use]
    pub fn active_group(&self) -> &EditorPaneGroup {
        self.root
            .find_group(self.active_pane_id)
            .expect("active pane must always exist in split tree")
    }

    /// Returns a mutable reference to the active pane group.
    pub fn active_group_mut(&mut self) -> &mut EditorPaneGroup {
        let id = self.active_pane_id;
        self.root
            .find_group_mut(id)
            .expect("active pane must always exist in split tree")
    }

    /// Finds a pane group by numeric id.
    #[must_use]
    pub fn find_group(&self, pane_id: u32) -> Option<&EditorPaneGroup> {
        self.root.find_group(pane_id)
    }

    /// Finds a mutable pane group by numeric id.
    pub fn find_group_mut(&mut self, pane_id: u32) -> Option<&mut EditorPaneGroup> {
        self.root.find_group_mut(pane_id)
    }

    /// Finds a pane group containing `key`, preferring the active pane.
    #[must_use]
    pub fn find_group_containing(&self, key: &str) -> Option<&EditorPaneGroup> {
        if self.active_group().contains(key) {
            return Some(self.active_group());
        }
        let mut found = None;
        self.root.for_each_leaf(&mut |group| {
            if found.is_none() && group.contains(key) {
                found = Some(group.id);
            }
        });
        found.and_then(|id| self.find_group(id))
    }

    /// Finds a pane group whose active document matches `key`, preferring the active pane.
    #[must_use]
    pub fn find_group_with_active(&self, key: &str) -> Option<&EditorPaneGroup> {
        if self.active_group().active_key() == Some(key) {
            return Some(self.active_group());
        }
        let mut found = None;
        self.root.for_each_leaf(&mut |group| {
            if found.is_none() && group.active_key() == Some(key) {
                found = Some(group.id);
            }
        });
        found.and_then(|id| self.find_group(id))
    }

    /// Applies `f` to every pane group.
    pub fn for_each_group(&self, mut f: impl FnMut(&EditorPaneGroup)) {
        self.root.for_each_leaf(&mut f);
    }

    /// Applies `f` mutably to every pane group.
    pub fn for_each_group_mut(&mut self, mut f: impl FnMut(&mut EditorPaneGroup)) {
        self.root.for_each_leaf_mut(&mut f);
    }

    /// Whether any pane group is currently maximized.
    #[must_use]
    pub fn has_maximized_pane(&self) -> bool {
        self.root.find_maximized_id().is_some()
    }

    /// Sets the active pane group by id. Returns `false` if no such pane exists.
    pub fn set_active_pane(&mut self, pane_id: u32) -> bool {
        if self.leaf_ids.contains(&pane_id) {
            self.active_pane_id = pane_id;
            true
        } else {
            false
        }
    }

    /// Splits the active pane along `axis`, activating and returning the new pane id.
    ///
    /// If `initial_doc` is `None`, the active document of the split pane is seeded into
    /// the new pane, matching C# `DawnEditorSplitTree.SplitActive`.
    pub fn split_active(
        &mut self,
        axis: EditorSplitAxis,
        initial_doc: Option<DocumentRef>,
    ) -> u32 {
        self.root.clear_maximized();
        let seeded = initial_doc.or_else(|| self.active_group().active_document().cloned());
        let new_id = self.next_pane_id;
        self.next_pane_id = self.next_pane_id.saturating_add(1);
        let new_group = EditorPaneGroup::new(new_id, seeded);
        let target_id = self.active_pane_id;

        let placeholder = SplitNode::Leaf {
            group: EditorPaneGroup::new(0, None),
            bounds: Rect::ZERO,
        };
        let old_root = std::mem::replace(&mut self.root, placeholder);
        let (new_root, did_split) = old_root.split_leaf(target_id, axis, new_group);
        self.root = new_root;
        if did_split {
            self.active_pane_id = new_id;
            self.rebuild_leaf_ids();
        }
        self.active_pane_id
    }

    /// Closes `pane_id`, collapsing its parent branch so its sibling takes over.
    /// Returns `false` if the pane does not exist or is the sole remaining pane.
    pub fn close_pane(&mut self, pane_id: u32) -> bool {
        if self.leaf_ids.len() <= 1 || !self.leaf_ids.contains(&pane_id) {
            return false;
        }
        let was_maximized = self
            .find_group(pane_id)
            .is_some_and(EditorPaneGroup::is_maximized);

        let placeholder = SplitNode::Leaf {
            group: EditorPaneGroup::new(0, None),
            bounds: Rect::ZERO,
        };
        let old_root = std::mem::replace(&mut self.root, placeholder);
        let (remaining, removed, replacement_focus) = old_root.close_leaf(pane_id);
        self.root = remaining.expect("closing one pane when count > 1 must leave a root");
        if !removed {
            return false;
        }
        if was_maximized {
            self.root.clear_maximized();
        }
        if self.active_pane_id == pane_id {
            self.active_pane_id = replacement_focus.unwrap_or_else(|| self.root.first_leaf_id());
        }
        self.rebuild_leaf_ids();
        true
    }

    /// Collapses the split tree back to a single root pane holding `active_document`.
    pub fn collapse_to_single(&mut self, active_document: Option<DocumentRef>) {
        let kept_id = match &self.root {
            SplitNode::Leaf { group, .. } => group.id,
            SplitNode::Branch { .. } => {
                let id = self.next_pane_id;
                self.next_pane_id = self.next_pane_id.saturating_add(1);
                id
            }
        };
        self.root = SplitNode::Leaf {
            group: EditorPaneGroup::new(kept_id, active_document),
            bounds: Rect::ZERO,
        };
        self.active_pane_id = kept_id;
        self.rebuild_leaf_ids();
    }

    /// Balances split ratios across all interior branches proportional to span count.
    pub fn equalize(&mut self) {
        self.root.equalize();
    }

    /// Toggles maximized state on the active pane group, returning the new maximized state.
    pub fn toggle_maximize_active(&mut self) -> bool {
        let active_id = self.active_pane_id;
        let next = !self.active_group().maximized;
        self.root.for_each_leaf_mut(&mut |group| {
            group.maximized = group.id == active_id && next;
        });
        next
    }

    /// Moves focus from the active pane to the nearest neighbor in `dir` using the bounds
    /// last produced by [`Self::compute_layout`]. Returns `true` if focus moved.
    pub fn focus_direction(&mut self, dir: SplitDirection) -> bool {
        let from = self.active_group().bounds;
        if from.is_empty() {
            return false;
        }
        let active_id = self.active_pane_id;
        let mut best_id = None;
        let mut best_overlap = -1.0_f32;
        let mut best_distance = f32::MAX;

        self.root.for_each_leaf(&mut |candidate| {
            if candidate.id == active_id || candidate.bounds.is_empty() {
                return;
            }
            let to = candidate.bounds;
            // Horizon Rust UI coordinates are Y-down (min.y is top, max.y is bottom).
            let (distance, overlap) = match dir {
                SplitDirection::Left => (
                    from.x - to.right(),
                    span_overlap(from.y, from.bottom(), to.y, to.bottom()),
                ),
                SplitDirection::Right => (
                    to.x - from.right(),
                    span_overlap(from.y, from.bottom(), to.y, to.bottom()),
                ),
                SplitDirection::Up => (
                    from.y - to.bottom(),
                    span_overlap(from.x, from.right(), to.x, to.right()),
                ),
                SplitDirection::Down => (
                    to.y - from.bottom(),
                    span_overlap(from.x, from.right(), to.x, to.right()),
                ),
            };
            if distance < -0.5 || overlap <= 0.0 {
                return;
            }
            if distance < best_distance - 0.5
                || ((distance - best_distance).abs() <= 0.5 && overlap > best_overlap)
            {
                best_id = Some(candidate.id);
                best_distance = distance;
                best_overlap = overlap;
            }
        });

        if let Some(id) = best_id {
            self.active_pane_id = id;
            true
        } else {
            false
        }
    }

    /// Moves a document from any other pane group into `target_pane_id` and activates it.
    pub fn move_document_to_pane(&mut self, key: &str, target_pane_id: u32) -> bool {
        if !self.leaf_ids.contains(&target_pane_id) {
            return false;
        }
        let mut extracted: Option<DocumentRef> = None;
        self.root.for_each_leaf_mut(&mut |group| {
            if group.id != target_pane_id
                && let Some(removed) = group.remove_document(key)
            {
                extracted = Some(removed);
            }
        });
        let Some(target) = self.root.find_group_mut(target_pane_id) else {
            return false;
        };
        if let Some(doc) = extracted {
            target.add_or_activate(doc);
            self.active_pane_id = target_pane_id;
            true
        } else if target.activate(key) {
            self.active_pane_id = target_pane_id;
            true
        } else {
            false
        }
    }

    /// Computes non-overlapping rectangles for every visible pane into `rects`.
    pub fn compute_layout(
        &mut self,
        area: Rect,
        rects: &mut HashMap<u32, Rect>,
        gap: f32,
        min_extent: f32,
    ) {
        rects.clear();
        if area.is_empty() {
            self.root.clear_bounds();
            return;
        }
        if self.root.find_maximized_id().is_some() {
            self.root.clear_bounds();
            if let Some(max_group) = self.root.find_maximized_mut() {
                max_group.bounds = area;
                rects.insert(max_group.id, area);
            }
            match &mut self.root {
                SplitNode::Branch { bounds, .. } | SplitNode::Leaf { bounds, .. } => {
                    *bounds = area;
                }
            }
            return;
        }
        self.root
            .compute_layout(area, rects, gap.max(0.0), min_extent.max(0.0));
    }

    /// Populates `out` with geometry for every visible interior split divider.
    pub fn collect_dividers(&self, out: &mut Vec<EditorSplitDivider>) {
        out.clear();
        if self.has_maximized_pane() {
            return;
        }
        let mut path = Vec::new();
        self.root.collect_dividers(&mut path, out);
    }

    /// Sets the split ratio for the branch at `path`, clamped to `[MIN_RATIO, MAX_RATIO]`.
    pub fn set_branch_ratio(&mut self, path: &[u8], ratio: f32) -> bool {
        let Some(SplitNode::Branch { ratio: slot, .. }) = self.root.branch_at_path_mut(path)
        else {
            return false;
        };
        *slot = SplitNode::clamp_ratio(ratio);
        true
    }

    /// Adjusts the branch ratio at `path` by a pointer delta in logical pixels.
    pub fn resize_divider(
        &mut self,
        path: &[u8],
        delta_px: f32,
        gap: f32,
        min_extent: f32,
    ) -> bool {
        let Some(SplitNode::Branch {
            axis,
            ratio,
            bounds,
            ..
        }) = self.root.branch_at_path_mut(path)
        else {
            return false;
        };
        let total = if *axis == EditorSplitAxis::Horizontal {
            bounds.width
        } else {
            bounds.height
        };
        let available = (total - gap.max(0.0).min(total.max(0.0))).max(0.0);
        if available <= 0.0 {
            return false;
        }
        let current_first = available * SplitNode::clamp_ratio(*ratio);
        let min_e = min_extent.max(0.0);
        let next_first = if available >= min_e * 2.0 {
            (current_first + delta_px).clamp(min_e, available - min_e)
        } else {
            (current_first + delta_px).clamp(0.0, available)
        };
        let next_ratio = SplitNode::clamp_ratio(next_first / available);
        if (next_ratio - *ratio).abs() <= f32::EPSILON {
            return false;
        }
        *ratio = next_ratio;
        true
    }

    /// Returns the split ratio of the root branch (`0.5` when unsplit).
    #[must_use]
    pub fn root_ratio(&self) -> f32 {
        match &self.root {
            SplitNode::Branch { ratio, .. } => *ratio,
            SplitNode::Leaf { .. } => 0.5,
        }
    }

    /// Returns the split ratio of the branch at `path`, if it exists.
    #[must_use]
    pub fn branch_ratio(&self, path: &[u8]) -> Option<f32> {
        let mut cursor = &self.root;
        for &step in path {
            cursor = match cursor {
                SplitNode::Branch { first, second, .. } => {
                    if step == 0 {
                        first.as_ref()
                    } else {
                        second.as_ref()
                    }
                }
                SplitNode::Leaf { .. } => return None,
            };
        }
        match cursor {
            SplitNode::Branch { ratio, .. } => Some(*ratio),
            SplitNode::Leaf { .. } => None,
        }
    }

    /// Resets the branch divider at `path` to center (`0.5`).
    pub fn reset_branch_divider(&mut self, path: &[u8]) -> bool {
        self.set_branch_ratio(path, 0.5)
    }

    /// Drags the branch divider at `path` to `point` within `editor_area`, snapping to
    /// center (`0.5`) when within [`Self::SPLIT_SNAP_UNITS`].
    ///
    /// Returns `(changed, snapped_center)`.
    pub fn drag_divider_snapped(
        &mut self,
        path: &[u8],
        point: Vec2,
        editor_area: Rect,
        gap: f32,
    ) -> (bool, bool) {
        let Some(SplitNode::Branch {
            axis,
            ratio,
            bounds,
            ..
        }) = self.root.branch_at_path_mut(path)
        else {
            return (false, false);
        };
        if editor_area.is_empty() || bounds.is_empty() {
            return (false, false);
        }
        let branch_world = Rect::new(
            editor_area.x + bounds.x,
            editor_area.y + bounds.y,
            bounds.width,
            bounds.height,
        );
        let horizontal = *axis == EditorSplitAxis::Horizontal;
        let span = if horizontal {
            branch_world.width
        } else {
            branch_world.height
        };
        let effective_gap = gap.max(0.0);
        if span <= effective_gap + 1.0 {
            return (false, false);
        }
        let available = span - effective_gap;
        // Y-down screen space: vertical first child is on top.
        let raw = if horizontal {
            point.x - branch_world.x - effective_gap * 0.5
        } else {
            point.y - branch_world.y - effective_gap * 0.5
        };
        let center = available * 0.5;
        let snapped_center = (raw - center).abs() <= Self::SPLIT_SNAP_UNITS;
        let next_ratio = if snapped_center {
            0.5
        } else {
            SplitNode::clamp_ratio(raw / available)
        };
        let changed = (next_ratio - *ratio).abs() > f32::EPSILON;
        if changed {
            *ratio = next_ratio;
        }
        (changed, snapped_center)
    }

    /// Returns the pane id immediately following the active pane in DFS order, if split.
    #[must_use]
    pub fn next_pane_after_active(&self) -> Option<u32> {
        if self.leaf_ids.len() < 2 {
            return None;
        }
        let pos = self
            .leaf_ids
            .iter()
            .position(|&id| id == self.active_pane_id)
            .unwrap_or(0);
        Some(self.leaf_ids[(pos + 1) % self.leaf_ids.len()])
    }

    /// Prunes documents for which `keep` returns `false` across every pane group and
    /// collapses any emptied split pane when more than one pane exists.
    pub fn prune_documents(&mut self, keep: impl Fn(&DocumentRef) -> bool) -> bool {
        let mut changed = false;
        let ids = self.leaf_ids.clone();
        for pane_id in ids.into_iter().rev() {
            let remove_keys: Vec<String> = self
                .find_group(pane_id)
                .map(|g| {
                    g.documents()
                        .iter()
                        .filter(|d| !keep(d))
                        .map(|d| d.key.clone())
                        .collect()
                })
                .unwrap_or_default();
            if !remove_keys.is_empty()
                && let Some(group) = self.find_group_mut(pane_id)
            {
                for key in remove_keys {
                    if group.remove_document(&key).is_some() {
                        changed = true;
                    }
                }
            }
            let empty = self
                .find_group(pane_id)
                .is_some_and(|g| g.active_key().is_none());
            if empty && self.leaf_ids.len() > 1 && self.close_pane(pane_id) {
                changed = true;
            }
        }
        changed
    }

    /// Hit-tests interior dividers at `point` with at least `hit_thickness` logical pixels.
    #[must_use]
    pub fn hit_test_divider(
        &self,
        point: Vec2,
        hit_thickness: f32,
    ) -> Option<EditorSplitDivider> {
        let mut dividers = Vec::new();
        self.collect_dividers(&mut dividers);
        dividers.into_iter().find(|d| {
            let rect = expand_divider_hit(d.divider_rect, d.axis, hit_thickness);
            rect.contains(point)
        })
    }

    /// Compact tree summary matching C# `DawnEditorSplitTree.Describe`.
    #[must_use]
    pub fn describe(&self) -> String {
        self.root.describe()
    }

    fn rebuild_leaf_ids(&mut self) {
        self.leaf_ids.clear();
        self.root.collect_groups(&mut self.leaf_ids);
    }
}

fn expand_divider_hit(rect: Rect, axis: EditorSplitAxis, min_thickness: f32) -> Rect {
    let min_t = min_thickness.max(1.0);
    match axis {
        EditorSplitAxis::Horizontal => {
            let pad = ((min_t - rect.width) * 0.5).max(0.0);
            Rect::new(rect.x - pad, rect.y, rect.width + pad * 2.0, rect.height)
        }
        EditorSplitAxis::Vertical => {
            let pad = ((min_t - rect.height) * 0.5).max(0.0);
            Rect::new(rect.x, rect.y - pad, rect.width, rect.height + pad * 2.0)
        }
    }
}

fn span_overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    a1.min(b1) - a0.max(b0)
}

/// Computes the pixel-snapped width of a side column being dragged while keeping the
/// opposite side fixed and preserving `middle_least` for the center editor area.
///
/// Direct port of C# `HexSideColumns.Dragged`.
#[must_use]
pub fn dragged_side_width(
    drag: f32,
    least: f32,
    most: f32,
    room: f32,
    middle_least: f32,
    pixels_per_unit: f32,
) -> f32 {
    let widest = least.max(most.min(room - middle_least));
    snap_to_pixel(drag.clamp(least, widest), pixels_per_unit).clamp(least, widest)
}

/// Floors a logical width onto whole device pixels.
///
/// Direct port of C# `HexSideColumns.Snap`.
#[must_use]
pub fn snap_to_pixel(width: f32, pixels_per_unit: f32) -> f32 {
    if pixels_per_unit > 0.0 && pixels_per_unit.is_finite() {
        (width * pixels_per_unit + 0.001).floor() / pixels_per_unit
    } else {
        width.floor()
    }
}
