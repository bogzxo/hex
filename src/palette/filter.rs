//! Pure filtering, ranking, recents serialization, and match-span helpers
//! built directly on `horizon_ui::commands`.

use std::collections::HashSet;

use horizon_ui::commands::{Choice, RecentList, match_spans, rank_match};

use super::model::PaletteCommand;

/// Default cap for recently executed command IDs (matching `ChooserState`).
pub const DEFAULT_MAX_RECENTS: usize = 20;

/// One ranked command row ready for display or headless inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredRow {
    pub command_index: usize,
    pub choice: Choice,
    pub is_recent: bool,
    pub enabled: bool,
    pub rank: i32,
}

/// Output of filtering and ranking a command list for a typed query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilteredList {
    pub rows: Vec<FilteredRow>,
    /// Number of leading rows that belong to the Recent section (for drawing a divider).
    pub recent_count: usize,
}

/// Filter and rank `commands` against `query`, reusing [`horizon_ui::commands::rank_match`].
///
/// Ordering matches C# `UIChooser` intent:
/// - Empty query: recents float to the top in MRU order (`recent_count` tracks the split),
///   followed by remaining commands in catalog order.
/// - Non-empty query: rank-first (exact prefix > word start > substring > category > initials
///   > loose runs), breaking ties by recent position, then catalog order. Loose rank-5 matches
///   are dropped whenever stronger matches exist.
/// - Enabled rows always precede unavailable rows when `show_disabled` is true.
/// A query of several words matches when every word does, in any order: "new hidl project" finds
/// "HIDL: New Project...". Ranked behind a match of the whole query.
fn rank_words(text: &str, query: &str) -> Option<i32> {
    let mut words = query.split_whitespace().peekable();
    words.peek()?;
    let mut worst = 0;
    let mut count = 0;
    for word in words {
        worst = worst.max(rank_match(text, word)?);
        count += 1;
    }
    (count > 1).then_some(worst + 1)
}

#[must_use]
pub fn filter_and_rank(
    commands: &[PaletteCommand],
    disabled_ids: &HashSet<String>,
    query: &str,
    recents: &RecentList,
    show_disabled: bool,
) -> FilteredList {
    let trimmed = query.trim();
    let empty = trimmed.is_empty();
    let recent_items = recents.items();

    let mut ranked: Vec<(FilteredRow, Option<usize>, usize)> = Vec::with_capacity(commands.len());
    let mut best_rank = i32::MAX;

    for (idx, cmd) in commands.iter().enumerate() {
        let enabled = cmd.enabled && !disabled_ids.contains(&cmd.id);
        if !enabled && !show_disabled {
            continue;
        }
        let choice = cmd.to_choice();
        let rank = if empty {
            0
        } else {
            let full = choice.display_text();
            let best_label = rank_match(&choice.text, trimmed);
            let best_full = rank_match(&full, trimmed);
            match (best_label, best_full) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => match rank_words(&full, trimmed) {
                    Some(rank) => rank,
                    None => continue,
                },
            }
        };
        if rank < best_rank {
            best_rank = rank;
        }
        let recent_slot = recent_items.iter().position(|id| id == &cmd.id);
        ranked.push((
            FilteredRow {
                command_index: idx,
                choice,
                is_recent: recent_slot.is_some(),
                enabled,
                rank,
            },
            recent_slot,
            idx,
        ));
    }

    if best_rank == i32::MAX {
        best_rank = 0;
    }
    if !empty {
        ranked.retain(|(row, _, _)| row.rank < 5 || best_rank >= 5);
    }

    if empty {
        ranked.sort_by_key(|(row, recent_slot, orig)| {
            (
                !row.enabled,
                recent_slot.is_none(),
                recent_slot.unwrap_or(usize::MAX),
                *orig,
            )
        });
    } else {
        ranked.sort_by_key(|(row, recent_slot, orig)| {
            (
                !row.enabled,
                row.rank,
                recent_slot.unwrap_or(usize::MAX),
                *orig,
            )
        });
    }

    let recent_count = if empty {
        ranked
            .iter()
            .take_while(|(row, _, _)| row.enabled && row.is_recent)
            .count()
    } else {
        0
    };

    FilteredList {
        rows: ranked.into_iter().map(|(row, _, _)| row).collect(),
        recent_count,
    }
}

/// Byte highlight spans `(start, len)` for `query` inside `text`, guaranteed to lie on UTF-8
/// character boundaries so drawing never panics on non-ASCII labels.
#[must_use]
pub fn label_match_spans(text: &str, query: &str) -> Vec<(usize, usize)> {
    let trimmed = query.trim();
    if trimmed.is_empty() || text.is_empty() {
        return Vec::new();
    }
    match_spans(text, trimmed)
        .into_iter()
        .filter(|&(start, len)| {
            len > 0
                && start + len <= text.len()
                && text.is_char_boundary(start)
                && text.is_char_boundary(start + len)
        })
        .collect()
}

/// Serialize a [`RecentList`] to compact JSON without performing any file I/O.
#[must_use]
pub fn encode_recents_json(recents: &RecentList) -> String {
    serde_json::to_string(recents.items()).unwrap_or_else(|_| "[]".to_owned())
}

/// Deserialize a [`RecentList`] from JSON, returning an empty list on invalid input.
#[must_use]
pub fn decode_recents_json(raw: &str, max_items: usize) -> RecentList {
    let mut list = RecentList::new(max_items);
    if let Ok(items) = serde_json::from_str::<Vec<String>>(raw) {
        list.set_items(items);
    }
    list
}
