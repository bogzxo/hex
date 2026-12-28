//! Which commands fit to what is typed, the best ones first.

use std::collections::HashSet;

use horizon_ui::commands::{is_exact_match, match_spans, rank_match};

use super::model::PaletteCommand;

/// A match worse than this has the letters only somewhere in the name, in their order.
const LOOSE: i32 = 5;

/// A command that fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundCommand {
    /// Which of the commands it is.
    pub at: usize,
    /// How well it fits, 0 is best.
    pub rank: i32,
    pub is_recent: bool,
    /// It can run now.
    pub is_on: bool,
    /// The words it was found by, if they aren't in its name.
    pub other_name: Option<&'static str>,
}

impl FoundCommand {
    /// Whether the letters are only somewhere in its name.
    #[must_use]
    pub const fn is_a_guess(&self) -> bool {
        self.rank >= LOOSE
    }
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
fn rank_other_words(id: &str, query: &str) -> Option<(i32, &'static str)> {
    let rank = |words| rank_match(words, query).or_else(|| rank_words(words, query));
    let ranked = super::old_names::of(id).filter_map(|words| Some((rank(words)?.max(4), words)));
    ranked.min_by_key(|(rank, _)| *rank)
}

/// The commands that fit to `typed`, those of `recent` before others that fit as well. While nothing is typed all of them do, the
/// recent ones first and then in their own order. Those in `not_now` come last. The ones in `near` are about what somebody is at and
/// come before others that fit as well. What has the letters only somewhere is left out as soon as there is anything better.
#[must_use]
pub fn find_commands(
    commands: &[PaletteCommand],
    not_now: &HashSet<String>,
    near: &[&str],
    typed: &str,
    recent: &[String],
) -> Vec<FoundCommand> {
    let typed = typed.trim();
    let mut found = Vec::with_capacity(commands.len());
    for (at, command) in commands.iter().enumerate() {
        let (mut rank, mut other_name, mut is_exact, mut long) = (0, None, false, 0);
        if !typed.is_empty() {
            let whole = command.display_label();
            let now = rank_match(&command.label, typed).into_iter().chain(rank_match(&whole, typed)).min();
            let now = now.or_else(|| rank_words(&whole, typed));
            // Letters that are only somewhere in the new name say less than the old name itself.
            let before = if now.is_some_and(|rank| rank < LOOSE) { None } else { rank_other_words(&command.id, typed) };
            (rank, other_name) = match (now, before) {
                (Some(now), Some((before, words))) if before < now => (before, Some(words)),
                (Some(now), _) => (now, None),
                (None, Some((before, words))) => (before, Some(words)),
                (None, None) => continue,
            };
            (is_exact, long) = (is_exact_match(&whole, typed), whole.chars().count());
        }
        let place = recent.iter().position(|id| *id == command.id);
        let is_on = command.enabled && !not_now.contains(&command.id);
        let is_near = !typed.is_empty() && near.contains(&command.id.as_str());
        let order = (!is_on, rank, !is_exact, !is_near, place.unwrap_or(usize::MAX), long, at);
        found.push((order, FoundCommand { at, rank, is_recent: place.is_some(), is_on, other_name }));
    }
    if found.iter().any(|(_, command)| !command.is_a_guess()) {
        found.retain(|(_, command)| !command.is_a_guess());
    }
    found.sort_by_key(|(order, _)| *order);
    found.into_iter().map(|(_, command)| command).collect()
}

/// Which bytes of a name of a file or a declaration were typed: a word of the query as it is written, else its letters in their
/// order. What comes before the last `/` is about the folder and not about the name.
#[must_use]
pub fn chosen_match_spans(text: &str, query: &str) -> Vec<(usize, usize)> {
    let query = query.trim_start_matches(['@', '#', ':', ' ']);
    // `name:12` goes to a line of the file.
    let query = match query.split_once(':') {
        Some((name, line)) if line.starts_with(|c: char| c.is_ascii_digit()) => name,
        _ => query,
    };
    let name = query.rsplit(['/', '\\']).next().unwrap_or(query).trim();
    let spans = match_spans(text, name);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::AppAction;

    fn commands(named: &[(&str, &str, &str)]) -> Vec<PaletteCommand> {
        let command = |&(id, category, label): &(&str, &str, &str)| {
            PaletteCommand::new(id, label, AppAction::RunCommand(id.to_owned())).with_category(category)
        };
        named.iter().map(command).collect()
    }

    fn ids<'a>(commands: &'a [PaletteCommand], near: &[&str], typed: &str, recent: &[&str]) -> Vec<&'a str> {
        let recent: Vec<String> = recent.iter().map(|id| (*id).to_owned()).collect();
        let not_now = HashSet::from(["off".to_owned()]);
        let found = find_commands(commands, &not_now, near, typed, &recent);
        found.iter().map(|found| commands[found.at].id.as_str()).collect()
    }

    #[test]
    fn what_was_used_and_what_somebody_is_at_comes_first() {
        let all = commands(&[
            ("vcs.rename_branch", "Git", "Rename Branch..."),
            ("off", "File", "Rename File..."),
            ("lsp.rename", "Edit", "Rename Symbol..."),
        ]);
        assert_eq!(ids(&all, &[], "", &["lsp.rename"]), ["lsp.rename", "vcs.rename_branch", "off"], "what can't run is last");
        assert_eq!(ids(&all, &[], "rename", &["vcs.rename_branch"])[0], "vcs.rename_branch");
        assert_eq!(ids(&all, &["lsp.rename"], "rename", &["vcs.rename_branch"])[0], "lsp.rename", "the caret is at a name");
        assert_eq!(ids(&all, &["lsp.rename"], "rename branch", &[])[0], "vcs.rename_branch", "a name that is typed says more");
    }

    #[test]
    fn a_command_is_found_by_other_words_for_it() {
        let all = commands(&[
            ("lsp.code_actions", "Code", "Show Code Actions"),
            ("editor.callers", "Go", "Show Incoming Calls"),
            ("editor.called", "Go", "Show Outgoing Calls"),
        ]);
        assert_eq!(ids(&all, &[], "refactor", &[]), ["lsp.code_actions"]);
        assert_eq!(ids(&all, &[], "call hierarchy", &[]), ["editor.callers", "editor.called"]);
        let found = find_commands(&all, &HashSet::new(), &[], "refactor", &[]);
        assert_eq!(found[0].other_name, Some("Refactor"));
    }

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
