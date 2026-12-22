//! Tab Overview Exposé grid state, multi-token filtering, path deduplication,
//! and responsive column calculation.
//!
//! Direct Rust port of C# `DawnScene.TabOverview.cs`.

use std::collections::HashMap;
use std::path::PathBuf;

use super::split_tree::{DocumentRef, path_key};

pub const TAB_OVERVIEW_BAR_WIDTH: f32 = 560.0;
pub const TAB_OVERVIEW_BAR_HEIGHT: f32 = 44.0;
pub const TAB_OVERVIEW_BAR_MIN_TOP: f32 = 54.0;
pub const TAB_OVERVIEW_CARD_RADIUS: f32 = 14.0;
pub const TAB_OVERVIEW_CARD_GAP: f32 = 18.0;
pub const TAB_OVERVIEW_GRID_MARGIN: f32 = 28.0;

/// Entry displayed inside the Tab Overview Exposé grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabOverviewCard {
    pub key: String,
    pub title: String,
    pub path: Option<PathBuf>,
    pub modified: bool,
    pub pinned: bool,
    pub preview: bool,
    pub active: bool,
}

/// Pure controller state for the Safari-style Tab Overview grid (`Shift+Alt+O`).
#[derive(Clone, Debug, Default)]
pub struct TabOverviewState {
    open: bool,
    query: String,
    selected: usize,
    columns: usize,
    cards: Vec<TabOverviewCard>,
}

impl TabOverviewState {
    /// Creates a closed Tab Overview state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            selected: 0,
            columns: 2,
            cards: Vec::new(),
        }
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    #[must_use]
    pub const fn selected_index(&self) -> usize {
        self.selected
    }

    #[must_use]
    pub const fn columns(&self) -> usize {
        if self.columns > 0 { self.columns } else { 1 }
    }

    #[must_use]
    pub fn cards(&self) -> &[TabOverviewCard] {
        if self.open { &self.cards } else { &[] }
    }

    #[must_use]
    pub fn card_count(&self) -> usize {
        if self.open { self.cards.len() } else { 0 }
    }

    #[must_use]
    pub fn selected_card(&self) -> Option<&TabOverviewCard> {
        if self.open {
            self.cards.get(self.selected)
        } else {
            None
        }
    }

    /// Opens Tab Overview, resetting query and refreshing the card grid.
    pub fn open(
        &mut self,
        docs: &[DocumentRef],
        active_key: Option<&str>,
        available_width: f32,
    ) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.refresh(docs, active_key, available_width);
        if let Some(active_idx) = self.cards.iter().position(|c| c.active) {
            self.selected = active_idx;
        }
    }

    /// Closes Tab Overview and clears cached cards.
    pub fn close(&mut self) {
        self.open = false;
        self.cards.clear();
        self.selected = 0;
    }

    /// Updates the filter query and refreshes the visible cards.
    pub fn set_query(
        &mut self,
        query: impl Into<String>,
        docs: &[DocumentRef],
        active_key: Option<&str>,
        available_width: f32,
    ) {
        self.query = query.into();
        self.refresh(docs, active_key, available_width);
    }

    /// Rebuilds the deduplicated, filtered card list and updates responsive columns.
    pub fn refresh(
        &mut self,
        docs: &[DocumentRef],
        active_key: Option<&str>,
        available_width: f32,
    ) {
        if !self.open {
            return;
        }
        let preferred = active_key.and_then(|k| docs.iter().position(|d| d.key == k));
        let paths: Vec<Option<PathBuf>> = docs.iter().map(|d| d.path.clone()).collect();
        let kept = deduplicate_tab_overview_indices(&paths, preferred);

        let mut next = Vec::with_capacity(kept.len());
        for idx in kept {
            let doc = &docs[idx];
            let path_str = doc.path.as_ref().map(|p| p.to_string_lossy());
            if !matches_tab_overview_filter(&doc.title, path_str.as_deref(), &self.query) {
                continue;
            }
            next.push(TabOverviewCard {
                key: doc.key.clone(),
                title: doc.title.clone(),
                path: doc.path.clone(),
                modified: doc.modified,
                pinned: doc.pinned,
                preview: doc.preview,
                active: active_key == Some(doc.key.as_str()),
            });
        }
        self.columns = compute_tab_overview_columns(available_width, next.len());
        self.cards = next;
        if self.cards.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.cards.len() - 1);
        }
    }

    /// Selects a specific card index (clamped to valid range).
    pub fn select(&mut self, index: usize) {
        if self.cards.is_empty() {
            self.selected = 0;
        } else {
            self.selected = index.min(self.cards.len() - 1);
        }
    }

    /// Moves selection by `(dx, dy)` in the responsive card grid.
    pub fn move_selection(&mut self, dx: isize, dy: isize) {
        if self.cards.is_empty() {
            self.selected = 0;
            return;
        }
        let cols = self.columns().max(1) as isize;
        let len = self.cards.len() as isize;
        let next = (self.selected as isize + dx + dy * cols).clamp(0, len - 1);
        self.selected = next as usize;
    }
}

/// Returns whether a tab matches every whitespace-separated query token (case-insensitive)
/// against either its title or path. Mirrors C# `MatchesTabOverviewFilter`.
#[must_use]
pub fn matches_tab_overview_filter(title: &str, path: Option<&str>, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let title_lower = title.to_lowercase();
    let path_lower = path.map(str::to_lowercase);
    trimmed.split_whitespace().all(|token| {
        let token = token.to_lowercase();
        title_lower.contains(&token)
            || path_lower
                .as_deref()
                .is_some_and(|p| p.contains(&token))
    })
}

/// Computes a responsive 2-to-4 column count for the Tab Overview card grid.
#[must_use]
pub fn compute_tab_overview_columns(available_width: f32, card_count: usize) -> usize {
    let max_cols = if available_width >= 1220.0 {
        4
    } else if available_width >= 820.0 {
        3
    } else {
        2
    };
    if card_count <= 2 {
        return 2;
    }
    max_cols.min(card_count).clamp(2, 4)
}

/// Computes the top inset for the Tab Overview filter bar so it clears the title bar.
#[must_use]
pub fn compute_tab_overview_top_margin(title_bar_height: f32) -> f32 {
    TAB_OVERVIEW_BAR_MIN_TOP.max(title_bar_height + 16.0)
}

/// Deduplicates tab indices by normalized file path (preserving every unsaved document
/// and preferring `preferred_index` when duplicates exist).
#[must_use]
pub fn deduplicate_tab_overview_indices(
    paths: &[Option<PathBuf>],
    preferred_index: Option<usize>,
) -> Vec<usize> {
    let mut kept = Vec::with_capacity(paths.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, path) in paths.iter().enumerate() {
        let Some(p) = path else {
            kept.push(i);
            continue;
        };
        let norm = path_key(p);
        if let Some(&slot) = seen.get(&norm) {
            if preferred_index == Some(i) {
                kept[slot] = i;
            }
            continue;
        }
        seen.insert(norm, kept.len());
        kept.push(i);
    }
    kept
}
