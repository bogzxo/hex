//! The declarations of a script, a scene, a prefab or a layout in HIDL, read from its text.
//!
//! A list of what is in a file is there to find a place by its name. So it holds what the file
//! declares, and nothing of what a function declares for itself while it runs.

use std::path::Path;

use super::quick_open::{SymbolEntry, SymbolKind};

/// What the braces that are open belong to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// The file itself, and what has members: a class, a behaviour, a component, a shape.
    Members,
    /// The cases of an enum or a union.
    Cases,
    /// An entity of a scene or a prefab.
    Entity,
    /// Anything whose inside is not listed: code, values, settings.
    Inside,
}

struct Scope {
    ground: Ground,
    name: String,
    /// How many round and square brackets were open when it began.
    brackets: usize,
}

/// What a word says is declared when it starts a line, and what its braces hold.
fn declares(word: &str) -> Option<(SymbolKind, Ground)> {
    Some(match word {
        "func" => (SymbolKind::Function, Ground::Inside),
        "let" | "var" => (SymbolKind::Variable, Ground::Inside),
        "const" => (SymbolKind::Constant, Ground::Inside),
        "class" | "behaviour" => (SymbolKind::Class, Ground::Members),
        "component" | "struct" | "panel" => (SymbolKind::Struct, Ground::Members),
        "interface" => (SymbolKind::Interface, Ground::Members),
        "extend" => (SymbolKind::Module, Ground::Members),
        "enum" | "union" => (SymbolKind::Enum, Ground::Cases),
        "entity" => (SymbolKind::Entity, Ground::Entity),
        "style" => (SymbolKind::Struct, Ground::Inside),
        _ => return None,
    })
}

/// Words that stand before a declaration and change nothing about where it is.
fn goes_before(word: &str) -> bool {
    matches!(
        word,
        "public" | "private" | "open" | "abstract" | "partial" | "static" | "thread" | "async" | "once"
    )
}

/// The word that starts at `at`, if one does.
fn word_at(line: &str, at: usize) -> Option<&str> {
    let rest = line.get(at..)?;
    let first = rest.chars().next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

fn past_spaces(line: &str, at: usize) -> usize {
    line.len() - line[at..].trim_start().len()
}

/// Where the text that starts with the quote at `at` ends, in this line.
fn past_text(line: &str, at: usize) -> usize {
    let mut escaped = false;
    for (i, c) in line[at + 1..].char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return at + 1 + i + 1,
            _ => {}
        }
    }
    line.len()
}

/// The declarations of a script in the order they are written.
pub(super) fn script_symbols<S: AsRef<str>>(
    path: &Path,
    relative: &str,
    lines: &[S],
) -> Vec<SymbolEntry> {
    let mut out = Vec::new();
    let mut scopes = vec![Scope {
        ground: Ground::Members,
        name: String::new(),
        brackets: 0,
    }];
    // What the next brace belongs to: the declaration that was read last.
    let mut pending: Option<(Ground, String)> = None;
    let mut brackets = 0usize;
    let mut comment = false;

    for (row, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        let mut at = 0;
        // Whether a declaration can start here.
        let mut fresh = true;
        while at < line.len() {
            if comment {
                match line[at..].find("*/") {
                    Some(end) => {
                        comment = false;
                        at += end + 2;
                        continue;
                    }
                    None => break,
                }
            }
            at = past_spaces(line, at);
            let Some(c) = line[at..].chars().next() else {
                break;
            };
            if line[at..].starts_with("//") {
                break;
            }
            if line[at..].starts_with("/*") {
                comment = true;
                at += 2;
                continue;
            }
            let ground = scopes.last().map_or(Ground::Inside, |scope| scope.ground);
            if let Some(word) = word_at(line, at) {
                let start = at;
                at += word.len();
                if !fresh || ground == Ground::Inside {
                    fresh = false;
                    continue;
                }
                let next = past_spaces(line, at);
                let mut add = |name: &str, container: &str, kind, column| {
                    out.push(SymbolEntry {
                        name: name.to_owned(),
                        container: container.to_owned(),
                        kind,
                        path: path.to_path_buf(),
                        relative: relative.to_owned(),
                        line: row,
                        column,
                    });
                };
                let owner = scopes.last().map_or("", |scope| scope.name.as_str());
                if brackets > 0 && line[..start].trim().is_empty() && declares(word).is_some() {
                    // A bracket somebody has not closed yet does not swallow the rest.
                    if word_at(line, next).is_some() {
                        brackets = 0;
                    }
                }
                if brackets > 0 {
                    // The values a behaviour or a class is made with are its properties.
                    if brackets == 1
                        && let Some((Ground::Members, name)) = &pending
                        && line[next..].starts_with(':')
                    {
                        add(word, name, SymbolKind::Property, start);
                    }
                    fresh = false;
                    continue;
                }
                if goes_before(word) && word_at(line, next).is_some() {
                    continue;
                }
                fresh = false;
                if ground == Ground::Cases {
                    add(word, owner, SymbolKind::Constant, start);
                    pending = None;
                } else if let Some((kind, holds)) = declares(word)
                    && let Some(name) = word_at(line, next)
                {
                    let kind = match kind {
                        SymbolKind::Function if !owner.is_empty() => SymbolKind::Method,
                        SymbolKind::Variable if !owner.is_empty() => SymbolKind::Field,
                        kind => kind,
                    };
                    add(name, owner, kind, next);
                    pending = Some((holds, name.to_owned()));
                    at = next + name.len();
                } else if word == "on" && !owner.is_empty() && word_at(line, next).is_some() {
                    // An event is found by its whole line, `on input.pressed(jump)`.
                    let head = line[start..].split(['{', '=']).next().unwrap_or("").trim();
                    add(head, owner, SymbolKind::Event, start);
                    pending = Some((Ground::Inside, String::new()));
                    at = start + head.len();
                } else if ground == Ground::Entity {
                    // `Collider2D feet {` is a part of the entity, `size: (18, 26)` a setting.
                    pending = Some((Ground::Inside, String::new()));
                    if let Some(name) = word_at(line, next)
                        && line[next + name.len()..].trim_start().starts_with('{')
                    {
                        add(name, owner, SymbolKind::Property, next);
                    }
                } else if !owner.is_empty() && line[next..].starts_with(':') {
                    add(word, owner, SymbolKind::Field, start);
                    pending = None;
                } else {
                    pending = None;
                }
                continue;
            }
            at += c.len_utf8();
            match c {
                '"' => {
                    at = past_text(line, at - 1);
                    fresh = false;
                }
                // An annotation with its values stands before what it is about.
                '@' => {
                    at += word_at(line, at).map_or(0, str::len);
                    if line[at..].starts_with('(') {
                        at = past_annotation(line, at);
                    }
                }
                '(' | '[' => {
                    brackets += 1;
                    fresh = true;
                }
                ')' | ']' => {
                    brackets = brackets.saturating_sub(1);
                    fresh = false;
                }
                '{' => {
                    let (ground, name) = match pending.take() {
                        Some(declared) if brackets == 0 => declared,
                        _ => (Ground::Inside, String::new()),
                    };
                    scopes.push(Scope {
                        ground,
                        name,
                        brackets: std::mem::take(&mut brackets),
                    });
                    fresh = true;
                }
                '}' => {
                    // One brace too many while somebody types does not end the file.
                    if scopes.len() > 1
                        && let Some(scope) = scopes.pop()
                    {
                        brackets = scope.brackets;
                    }
                    pending = None;
                    fresh = true;
                }
                ';' => {
                    pending = None;
                    fresh = true;
                }
                ',' => fresh = true,
                _ => fresh = false,
            }
        }
    }
    out
}

/// Where the bracket at `at` closes again in this line, or the end of the line.
fn past_annotation(line: &str, mut at: usize) -> usize {
    let mut open = 0usize;
    while let Some(c) = line[at..].chars().next() {
        if c == '"' {
            at = past_text(line, at);
            continue;
        }
        at += c.len_utf8();
        match c {
            '(' => open += 1,
            ')' => {
                open = open.saturating_sub(1);
                if open == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line for each declaration: where it is, what it is in, what it is.
    fn listed(source: &str) -> Vec<String> {
        let lines: Vec<&str> = source.lines().collect();
        script_symbols(Path::new("a.hor"), "a.hor", &lines)
            .into_iter()
            .map(|s| {
                assert!(lines[s.line][s.column..].starts_with(&s.name));
                format!("{} {}/{} {}", s.line, s.container, s.name, s.kind.label())
            })
            .collect()
    }

    #[test]
    fn a_script_lists_what_it_declares_and_nothing_a_function_keeps_for_itself() {
        let source = r#"namespace Game;
component Stats {
    coins: int = 0,
    lives: int = 3,
}
@icon("a (b")
behaviour Mario(
    @range(160, 520) walk_speed: f32 = 290,
    jump: f32 = max(1, 2),
) for prefabs.player {
    expects {
        body: CharacterBody2D,
    }
    var facing: f32 = 1.0; // var not_me: int
    var table = { inner: 1 };
    on ready {
        let hidden = "}{";
        if (hidden) { var deeper = 1; }
    }
    on input.pressed(jump) {
    }
    func step(dt: f32): f32 {
        let dx = dt;
        return dx;
    }
    func twice(n: int) => n * 2;
}
/* class Gone {
} */
enum Mood { calm, angry(level: int),
    sad }
class Point(x: int) { public func length(): int => 1; }
const LIMIT = 4;
func main(): int => 0
let last = main();
"#;
        assert_eq!(
            listed(source),
            [
                "1 /Stats struct",
                "2 Stats/coins field",
                "3 Stats/lives field",
                "6 /Mario class",
                "7 Mario/walk_speed property",
                "8 Mario/jump property",
                "13 Mario/facing field",
                "14 Mario/table field",
                "15 Mario/on ready event",
                "19 Mario/on input.pressed(jump) event",
                "21 Mario/step method",
                "25 Mario/twice method",
                "29 /Mood enum",
                "29 Mood/calm constant",
                "29 Mood/angry constant",
                "30 Mood/sad constant",
                "31 /Point class",
                "31 Point/x property",
                "31 Point/length method",
                "32 /LIMIT constant",
                "33 /main function",
                "34 /last variable",
            ]
        );
    }

    #[test]
    fn a_prefab_lists_its_entities_and_their_parts() {
        let source = r#"prefab 2d
entity Player : prefabs.base {
  position: (0, 0),
  Sprite2D sprite {
    asset: "a.png",
  },
  entity Muzzle {
    position: (14, 10),
  },
  Collider2D feet {
  },
}
"#;
        assert_eq!(
            listed(source),
            [
                "1 /Player entity",
                "3 Player/sprite property",
                "6 Player/Muzzle entity",
                "9 Player/feet property",
            ]
        );
    }

    #[test]
    fn words_in_front_of_a_function_dont_hide_it() {
        let source = "class Tea {\n    open async func brew() { }\n}\nonce func table() { once ready { } }\n";
        assert_eq!(listed(source), ["0 /Tea class", "1 Tea/brew method", "3 /table function"]);
    }

    #[test]
    fn half_written_scripts_are_read_to_the_end() {
        assert_eq!(
            listed("}\nfunc\nfunc a(\n}\nfunc é() { \"\nlet x\n}\nvar b"),
            ["2 /a function", "4 /é function", "7 /b variable"]
        );
        assert!(listed("behaviour\n@\n@x(\n/*\nfunc no()").is_empty());
    }
}
