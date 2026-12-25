//! The words of the open files, for suggestions where no language server gives any.
use std::cmp::Reverse;
use std::collections::HashMap;

/// How many lines around the caret, and of every other file from its top, are read for words.
const LINES: usize = 10_000;
/// More rows than anybody looks through.
const MOST: usize = 1_000;
/// A shorter word is typed quicker than it is chosen.
const SHORTEST: usize = 3;

/// The words that go with `typed`, the best first: those of the file the caret is in before the others', the ones
/// used near it before the ones far away. The word being typed is none of them unless it is written elsewhere too.
pub(super) fn words_like<'a>(
    here: &'a [String],
    (line, column): (usize, usize),
    others: impl Iterator<Item = &'a [String]>,
    typed: &str,
) -> Vec<String> {
    let first = typed.chars().next().map(|ch| ch.to_lowercase().collect::<String>());
    let mut found: HashMap<&str, usize> = HashMap::new();
    let mut read = |lines: &'a [String], from: usize, distance: &dyn Fn(usize) -> usize, skip: Option<(usize, usize)>| {
        for (at, text) in lines.iter().enumerate().skip(from).take(LINES) {
            for (start, word) in words(text) {
                let typing = skip.is_some_and(|(line, column)| line == at && (start..=start + word.len()).contains(&column));
                if typing || word.chars().nth(SHORTEST - 1).is_none() {
                    continue;
                }
                if first.as_deref().is_some_and(|first| !word.to_lowercase().contains(first)) {
                    continue;
                }
                let away = distance(at);
                found.entry(word).and_modify(|old| *old = away.min(*old)).or_insert(away);
            }
        }
    };
    read(here, line.saturating_sub(LINES / 2), &|at| at.abs_diff(line), Some((line, column)));
    for lines in others {
        read(lines, 0, &|at| LINES + at, None);
    }
    let mut found: Vec<(&str, usize)> = found.into_iter().collect();
    let begins = |word: &str| word.to_lowercase().starts_with(&typed.to_lowercase());
    found.sort_by_cached_key(|(word, away)| (Reverse(begins(word)), *away, word.to_string()));
    found.into_iter().take(MOST).map(|(word, _)| word.to_owned()).collect()
}

/// The names in a line and where they begin. A number is none.
fn words(line: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        loop {
            let start = from + line[from..].find(|ch: char| ch.is_alphanumeric() || ch == '_')?;
            let end = line[start..].find(|ch: char| !ch.is_alphanumeric() && ch != '_').map_or(line.len(), |at| start + at);
            from = end;
            if !line[start..].starts_with(char::is_numeric) {
                return Some((start, &line[start..end]));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn words_come_from_near_the_caret_first_and_from_other_files_last() {
        let here = lines("def far_state():\n\n\n\n    start = 12state\n    stats = st\n    sta");
        let other = lines("stamp = no\nstart");
        let found = words_like(&here, (6, 7), std::iter::once(&other[..]), "sta");
        assert_eq!(found, ["stats", "start", "stamp", "far_state"]);
    }

    #[test]
    fn the_word_being_typed_is_offered_only_when_it_is_written_elsewhere() {
        let here = lines("stat\nstat");
        assert_eq!(words_like(&here, (1, 4), std::iter::empty(), "stat"), ["stat"]);
        assert!(words_like(&here[1..], (0, 4), std::iter::empty(), "stat").is_empty());
    }
}
