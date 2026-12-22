//! Where things are written in the code of a layout, read out of its tokens with nothing run, and the edits of that
//! text by place. This is the Rust form of the C# `HexLayoutText` and `HexSourceEdits`: text in, text out, every part
//! of the file an edit does not name (its comments, its spacing, its handlers, its blank lines) stays byte for byte.
//!
//! Offsets are byte offsets into the UTF-8 text, which is what the lenient lexer of `horizon-hidl` reports and what
//! slicing a [`str`] takes. Every offset used here is the start or the end of a token or the place of an ASCII line
//! break, so each is on a character boundary.

use horizon_hidl::{SyntaxToken, TokenKind, lex_lenient};

const INDENT: &str = "    ";

/// A stretch of the text, from the byte it starts at to one past the byte it ends at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }

    /// What of `text` this span is, empty when it lies outside of it.
    pub fn of(self, text: &str) -> &str {
        text.get(self.start..self.end).unwrap_or("")
    }
}

/// One key of an object as it is written, where its name is and where its value is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub name: Span,
    pub value: Span,
}

impl Entry {
    /// One past the last byte of its value.
    pub const fn end(&self) -> usize {
        self.value.end
    }
}

/// One statement at the top of a layout's code, from its first token to its semicolon. A declaration of a component
/// (`let less = compositor.button({ ... })`) knows where its kind and its braces are and the keys written in them, a
/// statement about one (`more.on_pressed = func() { ... }`) whose it is and a call of the compositor which call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    pub start: usize,
    pub end: usize,
    /// The name a `let` or `const` declares.
    pub declares: Option<String>,
    /// Where the kind of a component is written, when the declaration is `compositor.kind(...)`.
    pub kind: Option<Span>,
    /// From the `(` of the compositor's call to its `)`.
    pub arguments: Option<Span>,
    /// From the `{` of the properties to their `}`, when they are written as an object right there.
    pub braces: Option<Span>,
    pub entries: Vec<Entry>,
    /// The name a statement starts with when it is that name, a dot and something.
    pub subject: Option<String>,
    /// What of the compositor's a statement calls (`design`, `hidden_layers`).
    pub call: Option<String>,
}

impl Statement {
    pub const fn span(&self) -> Span {
        Span::new(self.start, self.end)
    }
}

fn is_trivia(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::Comment | TokenKind::Directive)
}

fn opens(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::OpenParenthesis | TokenKind::OpenSquare | TokenKind::OpenCurly
    )
}

fn closes(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::CloseParenthesis | TokenKind::CloseSquare | TokenKind::CloseCurly
    )
}

/// Every statement at the top of the code, in the order they are written. A statement runs to its semicolon, or to
/// the next `let` when somebody left one out.
pub fn statements(text: &str) -> Vec<Statement> {
    let tokens = lex_lenient(text);
    let mut found = Vec::new();
    let mut code: Vec<usize> = Vec::new();

    let mut i = 0;
    while i < tokens.len() && tokens[i].kind != TokenKind::EndOfFile {
        if is_trivia(tokens[i].kind) {
            i += 1;
            continue;
        }

        code.clear();
        let mut depth: i32 = 0;
        let mut j = i;
        while j < tokens.len() && tokens[j].kind != TokenKind::EndOfFile {
            let at = &tokens[j];
            if is_trivia(at.kind) {
                j += 1;
                continue;
            }
            if depth <= 0 && !code.is_empty() && matches!(at.kind, TokenKind::Let | TokenKind::Const)
            {
                break;
            }

            code.push(j);
            if opens(at.kind) {
                depth += 1;
            } else if closes(at.kind) {
                depth -= 1;
            } else if at.kind == TokenKind::Semicolon && depth <= 0 {
                j += 1;
                break;
            }
            j += 1;
        }

        if !code.is_empty() {
            found.push(read(&tokens, &code, i, j));
        }
        i = j.max(i + 1);
    }

    found
}

/// What one statement is, out of the indices of its tokens without the comments.
fn read(tokens: &[SyntaxToken], code: &[usize], from: usize, to: usize) -> Statement {
    let toks: Vec<&SyntaxToken> = code.iter().map(|&at| &tokens[at]).collect();
    let first = toks[0];
    let last = toks[toks.len() - 1];
    let start = first.index;
    let end = last.index + last.length;

    let mut declares = None;
    let mut subject = None;
    let mut call = None;
    let mut kind = None;
    let mut arguments = None;
    let mut braces = None;
    let mut entries = Vec::new();

    let is_let = matches!(first.kind, TokenKind::Let | TokenKind::Const);
    if is_let && toks.len() > 1 && toks[1].kind == TokenKind::Identifier {
        declares = Some(toks[1].text.clone());
    }

    // compositor.kind( right after the =, or a statement that is a call of the compositor's
    let call_at = if is_let { 3 } else { 0 };
    if toks.len() > call_at + 3
        && (!is_let || toks[2].kind == TokenKind::Equals)
        && toks[call_at].text == "compositor"
        && toks[call_at + 1].kind == TokenKind::Dot
        && toks[call_at + 3].kind == TokenKind::OpenParenthesis
    {
        let named = toks[call_at + 2];
        if is_let {
            kind = Some(Span::new(named.index, named.index + named.length));
        } else {
            call = Some(named.text.clone());
        }

        if let Some(close) = matching(tokens, code, call_at + 3) {
            let open_paren = toks[call_at + 3];
            arguments = Some(Span::new(open_paren.index, toks[close].index + 1));
            if toks.len() > call_at + 4 && toks[call_at + 4].kind == TokenKind::OpenCurly {
                if let Some(close_brace) = matching(tokens, code, call_at + 4) {
                    let open_brace = toks[call_at + 4];
                    braces = Some(Span::new(open_brace.index, toks[close_brace].index + 1));
                    entries = entries_of(tokens, from, to, open_brace.index, toks[close_brace].index);
                }
            }
        }
    }

    if !is_let
        && toks.len() > 1
        && first.kind == TokenKind::Identifier
        && toks[1].kind == TokenKind::Dot
        && first.text != "compositor"
    {
        subject = Some(first.text.clone());
    }

    Statement {
        start,
        end,
        declares,
        kind,
        arguments,
        braces,
        entries,
        subject,
        call,
    }
}

/// The keys written between a `{` and its `}`, comments skipped, each with where its value is.
fn entries_of(
    tokens: &[SyntaxToken],
    from: usize,
    to: usize,
    open: usize,
    close: usize,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    let to = to.min(tokens.len());
    let mut i = from;
    while i < to && tokens[i].index != open {
        i += 1;
    }
    i += 1;

    let mut depth: i32 = 0;
    let mut key: Option<usize> = None;
    let mut value_start: Option<usize> = None;
    let mut value_end: usize = 0;

    let mut finish = |key: &mut Option<usize>, value_start: &mut Option<usize>, value_end: &mut usize| {
        if let (Some(named), Some(start)) = (*key, *value_start) {
            if *value_end > start {
                let name = &tokens[named];
                entries.push(Entry {
                    key: name.text.clone(),
                    name: Span::new(name.index, name.index + name.length),
                    value: Span::new(start, *value_end),
                });
            }
        }
        *key = None;
        *value_start = None;
        *value_end = 0;
    };

    while i < to && tokens[i].index < close {
        let at = &tokens[i];
        if at.kind == TokenKind::Comment {
            i += 1;
            continue;
        }

        if depth == 0 && at.kind == TokenKind::Comma {
            finish(&mut key, &mut value_start, &mut value_end);
            i += 1;
            continue;
        }

        // A key is a word or a text with a colon after it, at the top of the braces
        if depth == 0 && key.is_none() && value_start.is_none() {
            if let Some(colon) = next_code(tokens, i + 1, to) {
                if tokens[colon].kind == TokenKind::Colon {
                    key = Some(i);
                    i = colon + 1;
                    continue;
                }
            }
        }

        if key.is_some() && value_start.is_none() {
            value_start = Some(at.index);
        }
        value_end = at.index + at.length;

        if opens(at.kind) {
            depth += 1;
        } else if closes(at.kind) {
            depth -= 1;
        }
        i += 1;
    }

    finish(&mut key, &mut value_start, &mut value_end);
    entries
}

/// Where the next token that is not a comment is.
fn next_code(tokens: &[SyntaxToken], from: usize, to: usize) -> Option<usize> {
    (from..to.min(tokens.len())).find(|&i| tokens[i].kind != TokenKind::Comment)
}

/// The position in `code` of the bracket that closes the one at `open`.
fn matching(tokens: &[SyntaxToken], code: &[usize], open: usize) -> Option<usize> {
    let mut depth: i32 = 0;
    for (at, &index) in code.iter().enumerate().skip(open) {
        let kind = tokens[index].kind;
        if opens(kind) {
            depth += 1;
        } else if closes(kind) {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// Where a name is used as a variable, the declaration of it too. Not a key of an object (`{ panel: 1 }`) and not a
/// member of something (`this.panel`), which only look the same.
pub fn uses(text: &str, name: &str) -> Vec<Span> {
    let tokens = lex_lenient(text);
    let mut found = Vec::new();
    let mut previous: Option<TokenKind> = None;
    for (i, at) in tokens.iter().enumerate() {
        if at.kind == TokenKind::Comment {
            continue;
        }

        if at.kind == TokenKind::Identifier
            && at.text == name
            && !matches!(previous, Some(TokenKind::Dot | TokenKind::QuestionDot))
        {
            let key_like = next_code(&tokens, i + 1, tokens.len())
                .is_some_and(|next| tokens[next].kind == TokenKind::Colon)
                && matches!(previous, Some(TokenKind::OpenCurly | TokenKind::Comma));
            if !key_like {
                found.push(Span::new(at.index, at.index + at.length));
            }
        }

        previous = Some(at.kind);
    }
    found
}

/// Where the `#define` directive of the code is, if it has one.
pub fn find_define_directive(text: &str) -> Option<usize> {
    lex_lenient(text).into_iter().find_map(|token| {
        if token.kind != TokenKind::Directive {
            return None;
        }
        let trimmed = token.text.trim_start();
        let rest = trimmed.strip_prefix("#define")?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(token.index)
    })
}

/* The text of a file as lines */

pub fn line_start(text: &str, index: usize) -> usize {
    if index == 0 {
        return 0;
    }
    let index = index.min(text.len());
    text.as_bytes()[..index]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |at| at + 1)
}

pub fn line_end(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    text.as_bytes()[index..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(text.len(), |at| index + at)
}

pub fn is_blank_or_comment(text: &str, from: usize, to: usize) -> bool {
    let rest = text.get(from..to.max(from)).unwrap_or("").trim();
    rest.is_empty() || rest.starts_with("//")
}

/// The spaces and tabs at the start of the line a place is on.
pub fn indent_of(text: &str, index: usize) -> String {
    let line = line_start(text, index);
    text.as_bytes()[line..]
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .map(|&b| b as char)
        .collect()
}

pub fn first_on_line(text: &str, index: usize) -> bool {
    text.get(line_start(text, index)..index)
        .unwrap_or("")
        .trim()
        .is_empty()
}

/// Where the comments right over a statement start, the statement itself when there are none.
pub fn comments_over(text: &str, start: usize) -> usize {
    let mut start = start;
    let mut line = line_start(text, start);
    while line > 0 {
        let above = line_start(text, line - 1);
        let over = text.get(above..line - 1).unwrap_or("").trim();
        if !over.starts_with("//") {
            break;
        }
        start = above;
        line = above;
    }
    start
}

/// The comma after a value, past spaces and line breaks but nothing else, if there is one before `limit`.
pub fn comma_after(text: &str, from: usize, limit: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < limit && i < bytes.len() {
        if bytes[i] == b',' {
            return Some(i);
        }
        if !bytes[i].is_ascii_whitespace() {
            return None;
        }
        i += 1;
    }
    None
}

/// A value written over lines moved to an indentation, its first line where it already is.
pub fn indented(written: &str, indent: &str) -> String {
    written.replace('\n', &format!("\n{indent}"))
}

/// A value read back out of a place with the indentation of its line taken off the lines after the first, the way
/// [`indented`] put it there.
pub fn dedented(written: &str, indent: &str) -> String {
    if indent.is_empty() || !written.contains('\n') {
        return written.to_owned();
    }
    let mut out = String::with_capacity(written.len());
    for (i, line) in written.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(line.strip_prefix(indent).unwrap_or(line));
        } else {
            out.push_str(line);
        }
    }
    out
}

/* Changes to the text by where things are */

/// The value at a place written anew.
pub fn set_value(text: &str, value: Span, written: &str) -> String {
    format!("{}{}{}", &text[..value.start], written, &text[value.end..])
}

/// A key given another name, its value left alone.
pub fn rename_key(text: &str, name: Span, key: &str) -> String {
    set_value(text, name, key)
}

fn index_of(entries: &[Entry], key: &str) -> Option<usize> {
    entries.iter().position(|entry| entry.key == key)
}

/// Where an entry starts, the first of the comment lines right over it if it is first on its line and has some.
fn start_of(text: &str, entry: &Entry) -> usize {
    let mut start = entry.name.start;
    let mut line = line_start(text, start);
    if !text.get(line..start).unwrap_or("").trim().is_empty() {
        return start;
    }
    while line > 0 {
        let above = line_start(text, line - 1);
        let content = text.get(above..line - 1).unwrap_or("").trim();
        if !content.starts_with("//") {
            break;
        }
        start = above
            + text.as_bytes()[above..]
                .iter()
                .take_while(|&&b| b == b' ' || b == b'\t')
                .count();
        line = above;
    }
    start
}

/// A key added to an object, written the way the object is. Over lines at the indentation of its other keys, on one
/// line after the last of them, or the object opened up over lines if it was empty. After a key if it says which, at
/// the end if not. `written` is the value at no indentation, lines and all.
pub fn insert_key(
    text: &str,
    braces: Span,
    entries: &[Entry],
    key: &str,
    written: &str,
    after: Option<&str>,
) -> String {
    let close = braces.end - 1;
    let over_lines = braces.of(text).contains('\n');

    if entries.is_empty() {
        let outer = indent_of(text, braces.start);
        let inner = format!("{outer}{INDENT}");
        return format!(
            "{}\n{}{}: {}\n{}{}",
            &text[..braces.start + 1],
            inner,
            key,
            indented(written, &inner),
            outer,
            &text[close..]
        );
    }

    let at = match after {
        None => entries.len() - 1,
        Some(after) => index_of(entries, after).unwrap_or(0),
    };
    let before = &entries[at];

    // The comma of the one it goes after, written now if that one was the last and had none
    let comma = comma_after(text, before.end(), close);
    let (mut head, mut tail) = match comma {
        Some(comma) => (text[..comma + 1].to_owned(), text[comma + 1..].to_owned()),
        None => (format!("{},", &text[..before.end()]), text[before.end()..].to_owned()),
    };
    let last = at == entries.len() - 1;
    let separator = if last { "" } else { "," };

    if !over_lines {
        return format!("{head} {key}: {written}{separator}{tail}");
    }

    // Over lines it goes on a line of its own after the one it follows, past a comment at the end of that line
    let rest = comma.map_or(before.end(), |comma| comma + 1);
    let end_of_line = line_end(text, rest);
    if is_blank_or_comment(text, rest, end_of_line) {
        head.push_str(&text[rest..end_of_line]);
        tail = text[end_of_line..].to_owned();
    }

    let indent = indent_of(text, before.name.start);
    format!(
        "{head}\n{indent}{key}: {}{separator}{tail}",
        indented(written, &indent)
    )
}

/// A key taken out of an object with its value, its comma and the comments over it. Over lines the lines it was on
/// go, on one line only it. The last key of an object takes the comma of the one before it with it.
pub fn remove_key(text: &str, braces: Span, entries: &[Entry], key: &str) -> String {
    let Some(index) = index_of(entries, key) else {
        return text.to_owned();
    };

    let entry = &entries[index];
    let close = braces.end - 1;
    let last = index == entries.len() - 1;
    let mut start = start_of(text, entry);
    let comma = comma_after(text, entry.end(), close);
    let mut end = comma.map_or(entry.end(), |comma| comma + 1);

    // Whole lines when it had them to itself
    let first = line_start(text, start);
    let finish = line_end(text, end);
    let alone = text.get(first..start).unwrap_or("").trim().is_empty()
        && is_blank_or_comment(text, end, finish);
    let mut work = text.to_owned();
    if alone {
        start = first;
        end = (finish + 1).min(text.len());
    } else if comma.is_some() {
        // On one line, the space after its comma goes with it. The last one has none, the space before the } is the
        // object's own and stays
        let bytes = text.as_bytes();
        while end < close && bytes[end] == b' ' {
            end += 1;
        }
    }

    // The last one goes, the comma of the one before is the last comma left
    if last && index > 0 && comma.is_none() {
        if let Some(previous) = comma_after(text, entries[index - 1].end(), start) {
            work.remove(previous);
            start -= 1;
            end -= 1;
        }

        if !alone {
            // "a: 1, b: 2" loses ", b: 2" rather than "b: 2"
            while start > 0 && work.as_bytes()[start - 1] == b' ' {
                start -= 1;
            }
        }
    }

    format!("{}{}", &work[..start], &work[end..])
}

/// A statement taken out with the comments over it, the whole of its lines when it has them to itself, and a blank
/// line of the two round it, so taking out what was put in gives the text back as it was.
pub fn cut(text: &str, statement: &Statement) -> String {
    let mut start = statement.start;
    let mut end = statement.end;
    let finish = line_end(text, end);
    if first_on_line(text, start) && is_blank_or_comment(text, end, finish) {
        start = line_start(text, comments_over(text, start));
        end = (finish + 1).min(text.len());
    }

    let mut out = format!("{}{}", &text[..start], &text[end..]);
    if start >= 2 && out.as_bytes()[start - 1] == b'\n' && out.as_bytes()[start - 2] == b'\n' {
        out.remove(start - 1);
    }
    out
}

/// A statement with the comments right over it, as it is written.
pub fn block(text: &str, statement: &Statement) -> String {
    let start = if first_on_line(text, statement.start) {
        line_start(text, comments_over(text, statement.start))
    } else {
        statement.start
    };
    let end = line_end(text, statement.end);
    let stop = if is_blank_or_comment(text, statement.end, end) {
        end
    } else {
        statement.end
    };
    text[start..stop].to_owned()
}

/// The last statement about a component that says something to it right after its declaration, so a new one goes
/// after those.
pub fn last_of(statements: &[Statement], name: &str, declaration: usize) -> usize {
    let mut last = declaration;
    let mut i = declaration + 1;
    while i < statements.len() && statements[i].subject.as_deref() == Some(name) {
        last = i;
        i += 1;
    }
    last
}
