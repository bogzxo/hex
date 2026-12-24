//! Reads the fields of a `project.hor` and changes single ones in its text. Everything else in the file stays as it is: comments,
//! functions beside the project, fields that Hex doesn't know, and the ends of its lines.

use std::ops::Range;

use hidl_syntax::{ParseOptions, Token, TokenKind, lex};

/// The braces of a project, or of a group of fields in it.
struct Block {
    /// The names with the places of their values.
    fields: Vec<(Range<usize>, Range<usize>)>,
    /// Where the last field ends, if no comma follows it.
    open_end: Option<usize>,
    /// Where the closing brace is.
    close: usize,
}

impl Block {
    /// Reads from the brace at `tokens[at]` on. `None` if it isn't closed, or something in it is no field.
    fn read(source: &str, tokens: &[Token], at: usize) -> Option<Self> {
        let text = |i: usize| tokens.get(i).and_then(|token| token.span.text(source));
        let range = |i: usize| tokens[i].span.start as usize..tokens[i].span.end as usize;
        (text(at) == Some("{")).then_some(())?;
        let (mut fields, mut open_end, mut i) = (vec![], None, at + 1);
        loop {
            if text(i)? == "}" {
                return Some(Self { fields, open_end, close: range(i).start });
            }
            (text(i + 1)? == ":").then_some(())?;
            let (name, first, mut depth) = (range(i), i + 2, 0);
            i = first;
            loop {
                match text(i)? {
                    "," | "}" if depth == 0 => break,
                    "{" | "[" | "(" => depth += 1,
                    "}" | "]" | ")" => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            (i > first).then_some(())?;
            fields.push((name, range(first).start..range(i - 1).end));
            open_end = Some(range(i - 1).end);
            if text(i)? == "," {
                (open_end, i) = (None, i + 1);
            }
        }
    }

    fn get(&self, source: &str, name: &str) -> Option<Range<usize>> {
        self.fields.iter().find(|(key, _)| &source[key.clone()] == name).map(|(_, value)| value.clone())
    }
}

/// The fields of the project itself, or of the group `group` in it. The second one is `None` when there is no such group.
fn block(source: &str, group: &str) -> Option<Option<Block>> {
    let lexed = lex(source, ParseOptions::default());
    let tokens: Vec<Token> = lexed.tokens.into_iter().filter(|token| !token.kind.is_trivia() && token.kind != TokenKind::Eof).collect();
    let text = |i: usize| tokens.get(i).and_then(|token| token.span.text(source));
    let mut depth = 0;
    let at = (0..tokens.len()).find(|&i| {
        match text(i) {
            Some("{") => depth += 1,
            Some("}") => depth -= 1,
            Some("project") => return depth == 0 && text(i + 1) == Some("{"),
            _ => {}
        }
        false
    })?;
    let project = Block::read(source, &tokens, at + 1)?;
    if group.is_empty() {
        return Some(Some(project));
    }
    let Some(value) = project.get(source, group) else {
        return Some(None);
    };
    let at = tokens.iter().position(|token| token.span.start as usize == value.start)?;
    Block::read(source, &tokens, at).map(Some)
}

/// The text of the value of `name` in `group`, or in the project itself if `group` is empty.
pub(super) fn get<'a>(source: &'a str, group: &str, name: &str) -> Option<&'a str> {
    block(source, group)??.get(source, name).map(|value| &source[value])
}

/// Whether the file has a project that can be read to its end.
pub(super) fn is_whole(source: &str) -> bool {
    block(source, "").is_some()
}

/// The file with `value` as the value of `name`, which comes to the end of its group if it isn't there yet.
pub(super) fn set(source: &str, group: &str, name: &str, value: &str) -> Option<String> {
    let line = if source.contains("\r\n") { "\r\n" } else { "\n" };
    let Some(block) = block(source, group)? else {
        let value = format!("{{{line}        {name}: {value},{line}    }}");
        return set(source, "", group, &value);
    };
    let mut out = source.to_owned();
    if let Some(place) = block.get(source, name) {
        out.replace_range(place, value);
        return Some(out);
    }
    let outer = if group.is_empty() { "" } else { "    " };
    let start = source[..block.close].rfind('\n').map_or(0, |at| at + 1);
    if source[start..block.close].trim().is_empty() {
        out.insert_str(start, &format!("{outer}    {name}: {value},{line}"));
    } else {
        out.insert_str(block.close, &format!("{line}{outer}    {name}: {value},{line}{outer}"));
    }
    if let Some(end) = block.open_end {
        out.insert(end, ',');
    }
    Some(out)
}
