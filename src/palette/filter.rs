//! Pure filtering, ranking, recents serialization, and match-span helpers
//! built directly on `horizon_ui::commands`.

use std::collections::HashSet;

use horizon_ui::commands::{Choice, RecentList, is_exact_match, match_spans, rank_match};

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

/// A command is still found by the name it had before and by other words for it, behind those that have the query in their
/// name now.
fn rank_other_words(id: &str, query: &str) -> Option<i32> {
    let rank = |words| rank_match(words, query).or_else(|| rank_words(words, query));
    super::old_names::of(id).filter_map(rank).min().map(|rank| rank.max(4))
}

/// Filter and rank `commands` against `query`, reusing [`horizon_ui::commands::rank_match`].
///
/// - Empty query: recents float to the top in MRU order (`recent_count` tracks the split),
///   followed by remaining commands in catalog order.
/// - Non-empty query: rank-first (exact prefix > word start > substring > category > initials
///   > loose runs), breaking ties by recent position, then the shorter name, of which the query is
///   the larger part, then catalog order. Loose rank-5 matches are dropped whenever stronger
///   matches exist.
/// - Enabled rows always precede unavailable rows when `show_disabled` is true.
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
            let now = best_label.into_iter().chain(best_full).min().or_else(|| rank_words(&full, trimmed));
            // Letters that are only somewhere in the new name say less than the old name itself.
            let before = if now.is_some_and(|rank| rank < 5) { None } else { rank_other_words(&cmd.id, trimmed) };
            match now.into_iter().chain(before).min() {
                Some(rank) => rank,
                None => continue,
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
                !is_exact_match(&row.choice.display_text(), trimmed),
                recent_slot.unwrap_or(usize::MAX),
                row.choice.display_text().chars().count(),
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

/// The spans for a row a host chose itself: a word of the query as it is written, else its letters in
/// their order. What comes before the last `/` is about the folder and not about the name.
#[must_use]
pub fn chosen_match_spans(text: &str, query: &str) -> Vec<(usize, usize)> {
    let query = query.trim_start_matches(['@', '#', ':', ' ']);
    // `name:12` goes to a line of the file.
    let query = match query.split_once(':') {
        Some((name, line)) if line.starts_with(|c: char| c.is_ascii_digit()) => name,
        _ => query,
    };
    let name = query.rsplit(['/', '\\']).next().unwrap_or(query).trim();
    let spans = label_match_spans(text, name);
    if !spans.is_empty() || name.is_empty() {
        return spans;
    }
    let Some((_, letters)) = crate::search::fuzzy_score(text, name) else {
        return Vec::new();
    };
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut letters = letters.into_iter().peekable();
    for (index, (byte, c)) in text.char_indices().enumerate() {
        if letters.next_if_eq(&index).is_none() {
            continue;
        }
        match spans.last_mut() {
            Some((start, length)) if *start + *length == byte => *length += c.len_utf8(),
            _ => spans.push((byte, c.len_utf8())),
        }
    }
    spans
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

#[cfg(test)]
mod chosen_tests {
    use super::chosen_match_spans;

    #[test]
    fn the_letters_of_a_chosen_row_are_marked() {
        let shown = |text: &str, query: &str| -> Vec<String> {
            chosen_match_spans(text, query)
                .into_iter()
                .map(|(start, length)| text[start..start + length].to_owned())
                .collect()
        };
        assert_eq!(
            shown("MarioController.hor", "marctr")
                .concat()
                .to_lowercase(),
            "marctr"
        );
        assert_eq!(shown("MarioController.hor", "control"), ["Control"]);
        assert_eq!(shown("MarioController.hor", "scripts/mario:12"), ["Mario"]);
        assert_eq!(shown("jump", "@ju"), ["ju"]);
        assert!(shown("Level.hor", "xyz").is_empty());
        assert!(shown("Level.hor", "").is_empty());
        // Letters of more than one byte.
        assert_eq!(shown("\u{fc}ber.txt", "br").concat(), "br");
    }
}
