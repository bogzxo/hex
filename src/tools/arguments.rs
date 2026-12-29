//! The arguments of a program as one line that a person types, and back.
//!
//! Neither `shlex` nor `shell-words` fits, as both take the `\` in a Windows path for an escape. The rules are the same on every
//! system: a space ends a word, `"` and `'` keep what is between them together, and `\"` is a `"`.

/// The words of `line`. A quote that nothing closes holds up to the end.
#[must_use]
pub fn split(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    // `None` between two words, as `""` is a word too.
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut letters = line.chars().peekable();
    while let Some(letter) = letters.next() {
        match (letter, quote) {
            ('\\', None | Some('"')) if letters.next_if_eq(&'"').is_some() => word.get_or_insert_default().push('"'),
            (closing, Some(open)) if closing == open => quote = None,
            ('"' | '\'', None) => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (space, None) if space.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    words
}

/// A line that [`split`] makes the same words of.
#[must_use]
pub fn join(words: &[String]) -> String {
    let quoted = |word: &String| {
        let is_plain = !word.is_empty() && !word.contains(|letter: char| letter.is_whitespace() || matches!(letter, '"' | '\''));
        if is_plain {
            word.clone()
        } else if !word.contains('\'') {
            format!("'{word}'")
        } else if !word.contains('"') && !word.ends_with('\\') {
            format!("\"{word}\"")
        } else {
            word.split('\'').map(|part| format!("'{part}'")).collect::<Vec<_>>().join("\"'\"")
        }
    };
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_becomes_words_and_the_words_the_line_again() {
        let same = |line: &str, words: &[&str]| {
            assert_eq!(split(line), words, "{line}");
            assert_eq!(split(&join(&split(line))), words, "{line}: {}", join(&split(line)));
        };
        same("add --count 3", &["add", "--count", "3"]);
        same(r"open C:\tmp\new.txt", &["open", r"C:\tmp\new.txt"]);
        same(r#"--name "two words" 'and three more'"#, &["--name", "two words", "and three more"]);
        same(r#"--json '{"a": 1}' "" it"'"s"#, &["--json", r#"{"a": 1}"#, "", "it's"]);
        same(r#"say \"hi\" --to="a b""#, &["say", "\"hi\"", "--to=a b"]);
        same("  \"still open", &["still open"]);
        same("", &[]);
        let hard = [r#"it's "so" \"#.to_owned(), r"C:\a b\".to_owned(), "it's\\".to_owned()];
        assert_eq!(split(&join(&hard)), hard);
    }
}
