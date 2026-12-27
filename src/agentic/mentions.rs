//! The files, declarations and entities that a message names. They stand in its text in a form that every agent reads, so
//! nothing beside the text has to be kept or passed on for them.

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// Something that a message names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub name: String,
    pub path: String,
    /// The line it begins at, counted from 0. A whole file has none.
    pub line: Option<usize>,
    pub is_entity: bool,
}

/// How a file stands in a message.
pub fn file(path: &str) -> String {
    // The programs read a name with a space only in quotes.
    if path.contains(char::is_whitespace) { format!("@\"{path}\"") } else { format!("@{path}") }
}

/// How something in a file stands in a message. `line` is counted from 0.
pub fn place(name: &str, path: &str, line: usize, is_entity: bool) -> String {
    let what = if is_entity { "the entity " } else { "" };
    format!("{what}`{name}` ({path}:{})", line + 1)
}

/// What [`file`] and [`place`] write. A name after `@` without a dot or a slash isn't a file.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?P<before>^|\s)@(?:"(?P<quoted>[^"\n]+)"|(?P<file>[^\s"]*[./][^\s"]*[^\s".,;:!?)]))|(?P<entity>the entity )?`(?P<name>[^`\n]+)` \((?P<path>[^()\n]+):(?P<line>[1-9][0-9]*)\)"#).expect("it is a valid pattern")
});

/// The text as a person reads it, with nothing but the names, and what it names.
pub fn read(text: &str) -> (String, Vec<Mention>) {
    let mut named: Vec<Mention> = Vec::new();
    let said = NAMED.replace_all(text, |found: &Captures<'_>| {
        let part = |name: &str| found.name(name).map(|part| part.as_str());
        let path = part("quoted").or(part("file"));
        let one = match (path, part("name")) {
            (None, Some(name)) => Mention {
                name: name.to_owned(),
                path: part("path").unwrap_or_default().to_owned(),
                line: part("line").and_then(|line| line.parse::<usize>().ok()).map(|line| line - 1),
                is_entity: part("entity").is_some(),
            },
            (path, _) => {
                let path = path.unwrap_or_default();
                let name = path.trim_end_matches('/').rsplit(['/', '\\']).next().unwrap_or(path);
                Mention { name: name.to_owned(), path: path.to_owned(), line: None, is_entity: false }
            }
        };
        let says = format!("{}{}", part("before").unwrap_or_default(), one.name);
        if !named.contains(&one) {
            named.push(one);
        }
        says
    });
    (said.into_owned(), named)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read() {
        let text = format!("Let {} call {} when {} opens, see {}.", file("scripts/player.hor"), place("Player.jump", "scripts/player.hor", 11, false), place("Gate", "Yard.scene.hor", 0, true), file("my art/a b.png"));
        let (said, named) = read(&text);
        assert_eq!(said, "Let player.hor call Player.jump when Gate opens, see a b.png.");
        let short: Vec<_> = named.iter().map(|one| (one.name.as_str(), one.path.as_str(), one.line, one.is_entity)).collect();
        assert_eq!(short, [
            ("player.hor", "scripts/player.hor", None, false),
            ("Player.jump", "scripts/player.hor", Some(11), false),
            ("Gate", "Yard.scene.hor", Some(0), true),
            ("a b.png", "my art/a b.png", None, false),
        ]);
    }

    #[test]
    fn other_words_stay_as_they_are() {
        for text in ["Write to me@example.org", "Add @Override there", "`count` (it is 3)", "Is it 5 @ 3?"] {
            assert_eq!(read(text), (text.to_owned(), Vec::new()));
        }
        // The end of the sentence isn't a part of the name, and what is named twice is one thing.
        let (said, named) = read("Not @a/b.hor, but\n@Cargo.toml. And @a/b.hor?");
        assert_eq!((said.as_str(), named.len()), ("Not b.hor, but\nCargo.toml. And b.hor?", 2));
    }
}
