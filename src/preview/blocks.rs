//! Splits Markdown source into the blocks a preview lays out itself.
//!
//! Horizon's `RichText` renders headings, lists, quotes, rules, tables of text, fenced code, inline
//! styles, links and formulas, but not pictures or collapsible sections. The C# preview handled those as
//! rich blocks beside the text (`NotebookController.MarkdownRich.cs`: `BuildMarkdownImageBlock`,
//! `BuildDetailsBlock`). This splitter finds the same blocks:
//!
//! * a line made only of images (`![alt](src "title")`, `[![alt](src)](href)`, `<img ...>`,
//!   `<a href><img></a>`, badge rows), each as an [`ImageRef`];
//! * `<details>` / `<summary>` sections, with their content split again;
//! * formulas with lines for themselves (`$$...$$` or a fence with the language `math`);
//! * everything else stays Markdown text for `RichText`.
//!
//! Fenced code is never searched for blocks. HTML comments and bare layout tags (`<p align>`, `<div>`,
//! `<br>`) are dropped. Pure functions over `&str`, no file system access.

use horizon_ui::formulas;

/// A picture named by the Markdown.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRef {
    /// The alt text, possibly empty.
    pub alt: String,
    /// The `src` exactly as written.
    pub source: String,
    /// Where clicking the picture goes, when it is wrapped in a link.
    pub link: Option<String>,
    /// A width asked for by `width=` in pixels.
    pub width: Option<f32>,
    /// A height asked for by `height=` in pixels.
    pub height: Option<f32>,
}

impl ImageRef {
    /// The text shown for it when the picture is not: the alt text, else the file name of the source
    /// (C# `Path.GetFileName(block.Source ?? "image")`).
    #[must_use]
    pub fn display_alt(&self) -> String {
        let alt = self.alt.trim();
        if !alt.is_empty() {
            return alt.to_owned();
        }
        let source = self.source.split(['?', '#']).next().unwrap_or("");
        source
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("image")
            .to_owned()
    }
}

/// A GitHub-Flavored Markdown alert / callout kind (`> [!NOTE]`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "NOTE" => Some(Self::Note),
            "TIP" => Some(Self::Tip),
            "IMPORTANT" => Some(Self::Important),
            "WARNING" => Some(Self::Warning),
            "CAUTION" => Some(Self::Caution),
            _ => None,
        }
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Tip => "TIP",
            Self::Important => "IMPORTANT",
            Self::Warning => "WARNING",
            Self::Caution => "CAUTION",
        }
    }

    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Note => "info",
            Self::Tip => "lightbulb",
            Self::Important => "bell",
            Self::Warning => "warning",
            Self::Caution => "flame",
        }
    }
}

/// A piece of a Markdown document.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Leading YAML frontmatter (`--- ... ---`) rendered as a metadata card.
    Frontmatter(Vec<(String, String)>),
    /// A GFM alert / callout card (`> [!NOTE]`, `> [!TIP]`, ...).
    Alert { kind: AlertKind, body: Vec<Block> },
    /// Markdown for a `RichText`.
    Text(String),
    /// One or more pictures that were alone on a line (a badge row), laid out left to right.
    Images(Vec<ImageRef>),
    /// A collapsible `<details>` section.
    Details {
        summary: String,
        open: bool,
        body: Vec<Block>,
    },
    /// A fenced code block: a framed card with its language and a Copy button
    /// (`NotebookController.BuildCodeCard`). `code` is the text between the fences.
    Code { language: String, code: String },
    /// A table (`| a | b |` over `|---|---|`), laid out as a grid of cells.
    Table(TableBlock),
    /// A formula in LaTeX, without its dollars, and the line it begins in, counted from 0.
    Formula { latex: String, line: usize },
}

/// How a table column is aligned (`:---`, `:---:`, `---:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// A table of inline Markdown cells.
#[derive(Debug, Clone, PartialEq)]
pub struct TableBlock {
    pub header: Vec<String>,
    pub aligns: Vec<ColumnAlign>,
    /// Every row has exactly as many cells as the header.
    pub rows: Vec<Vec<String>>,
}

/// Splits `source` into blocks. Never fails: what is not recognised stays text.
#[must_use]
pub fn split_blocks(source: &str) -> Vec<Block> {
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = Vec::new();
    let mut start = 0;
    if let Some((entries, next)) = parse_frontmatter(&lines) {
        blocks.push(Block::Frontmatter(entries));
        start = next;
    }
    blocks.extend(parse(&lines[start..], start, 0));
    blocks
}

/// Extracts `(level, title, slug)` for `H1`–`H3` headings outside fenced code blocks and YAML
/// frontmatter, for the preview's quick heading jump bar.
#[must_use]
pub fn extract_headings(source: &str) -> Vec<(u8, String, String)> {
    let all = headings(source).into_iter();
    let shown = all.filter(|heading| heading.level <= 3);
    shown.map(|heading| (heading.level, heading.title.to_owned(), heading_slug(heading.title))).collect()
}

/// The line of the heading that a link such as `#the-first-one` names. Upper case, `_` and several dashes make no
/// difference, because the pages that show Markdown don't agree on them.
#[must_use]
pub fn line_of_heading(source: &str, anchor: &str) -> Option<usize> {
    let wanted = Some(heading_slug(anchor)).filter(|slug| !slug.is_empty())?;
    headings(source).into_iter().find(|heading| heading_slug(heading.title) == wanted).map(|heading| heading.line)
}

struct Heading<'a> {
    line: usize,
    level: u8,
    title: &'a str,
}

fn headings(source: &str) -> Vec<Heading<'_>> {
    let lines: Vec<&str> = source.lines().collect();
    let start = parse_frontmatter(&lines).map_or(0, |(_, next)| next);
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in lines.iter().enumerate().skip(start) {
        let trimmed = line.trim();
        if let Some((mark, run)) = fence {
            if closes_fence(trimmed, mark, run) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opens_fence(trimmed) {
            fence = Some(opened);
            continue;
        }
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            let title = trimmed[hashes + 1..].trim().trim_end_matches('#').trim();
            if !title.is_empty() {
                out.push(Heading { line: index, level: hashes as u8, title });
            }
        }
    }
    out
}

fn heading_slug(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            for low in ch.to_lowercase() {
                out.push(low);
            }
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}

fn parse_frontmatter(lines: &[&str]) -> Option<(Vec<(String, String)>, usize)> {
    if lines.first()?.trim() != "---" {
        return None;
    }
    let limit = lines.len().min(42);
    let mut entries = Vec::new();
    for (idx, &line) in lines.iter().enumerate().take(limit).skip(1) {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            return (!entries.is_empty()).then_some((entries, idx + 1));
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (key, val) = trimmed.split_once(':')?;
        let key = key.trim();
        if key.is_empty() || key.contains(' ') {
            return None;
        }
        let val = val.trim().trim_matches('"').trim_matches('\'');
        entries.push((key.to_owned(), val.to_owned()));
    }
    None
}

fn parse_alert(
    lines: &[&str],
    start: usize,
    first_line: usize,
    depth: usize,
) -> Option<(AlertKind, Vec<Block>, usize)> {
    let first = lines.get(start)?.trim();
    let after_gt = first.strip_prefix('>')?.trim();
    let rest = after_gt.strip_prefix("[!")?;
    let end_bracket = rest.find(']')?;
    let kind = AlertKind::parse(&rest[..end_bracket])?;
    let trailing = rest[end_bracket + 1..].trim();
    let mut inner_lines: Vec<String> = Vec::new();
    if !trailing.is_empty() {
        inner_lines.push(trailing.to_owned());
    }
    let mut i = start + 1;
    while i < lines.len() {
        let t = lines[i].trim_start();
        if let Some(after) = t.strip_prefix('>') {
            let content = after.strip_prefix(' ').unwrap_or(after);
            inner_lines.push(content.to_owned());
            i += 1;
        } else {
            break;
        }
    }
    let refs: Vec<&str> = inner_lines.iter().map(String::as_str).collect();
    let body = parse(&refs, first_line + i - refs.len(), depth + 1);
    Some((kind, body, i))
}

/// Nesting of `<details>` deeper than this is shown as text (a template that names itself would
/// never end).
const MAX_DEPTH: usize = 6;

/// `first_line` is where the first of `lines` stands in the document.
fn parse(lines: &[&str], first_line: usize, depth: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut text: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut language = String::new();
    let mut code: Vec<&str> = Vec::new();
    let mut in_comment = false;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        let indent = leading_indent(line);

        if let Some((mark, run)) = fence {
            if closes_fence(trimmed, mark, run) {
                let line = first_line + i - code.len();
                blocks.push(code_or_formula(std::mem::take(&mut language), code.join("\n"), line));
                code.clear();
                fence = None;
            } else {
                code.push(line);
            }
            i += 1;
            continue;
        }
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if indent < 4 {
            if let Some(opened) = opens_fence(trimmed) {
                flush(&mut blocks, &mut text);
                language = trimmed[opened.1..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c| matches!(c, '{' | '}' | '.'))
                    .to_owned();
                fence = Some(opened);
                i += 1;
                continue;
            }
            if depth < MAX_DEPTH
                && let Some((kind, body, next)) = parse_alert(lines, i, first_line, depth)
            {
                flush(&mut blocks, &mut text);
                blocks.push(Block::Alert { kind, body });
                i = next;
                continue;
            }
            // One in a list or below an item stays in the text, or the list would end there
            if indent == 0
                && let Some((latex, count)) = formulas::block(&lines[i..])
            {
                flush(&mut blocks, &mut text);
                blocks.push(Block::Formula { latex, line: first_line + i });
                i += count;
                continue;
            }
            if let Some((table, next)) = parse_table(lines, i) {
                flush(&mut blocks, &mut text);
                blocks.push(Block::Table(table));
                i = next;
                continue;
            }
            if trimmed.starts_with("<!--") {
                in_comment = !trimmed.contains("-->");
                i += 1;
                continue;
            }
            if depth < MAX_DEPTH
                && starts_details(trimmed)
                && let Some(end) = details_end(lines, i)
            {
                flush(&mut blocks, &mut text);
                blocks.push(build_details(&lines[i..=end], first_line + i, depth));
                i = end + 1;
                continue;
            }
            if is_layout_tag_line(trimmed) {
                text.push(String::new());
                i += 1;
                continue;
            }
            if let Some(images) = parse_image_line(trimmed) {
                flush(&mut blocks, &mut text);
                blocks.push(Block::Images(images));
                i += 1;
                continue;
            }
        }
        text.push(if indent < 4 {
            let line = task_item(line).unwrap_or_else(|| line.to_owned());
            inline_images_to_links(&line)
        } else {
            line.to_owned()
        });
        // The other lines of a formula that began in this one are no tables, pictures or tags
        let together = if indent < 4 { formulas::lines_together(&lines[i..]) } else { 1 };
        text.extend(lines[i + 1..i + together].iter().map(|&line| line.to_owned()));
        i += together;
    }
    if fence.is_some() {
        // A fence never closed runs to the end of the document, the way it reads in the editor
        let line = first_line + lines.len() - code.len();
        blocks.push(code_or_formula(language, code.join("\n"), line));
    }
    flush(&mut blocks, &mut text);
    blocks
}

/// What a fence holds, whose first line of code is `line`.
fn code_or_formula(language: String, code: String, line: usize) -> Block {
    if language == "math" { Block::Formula { latex: code, line } } else { Block::Code { language, code } }
}

// ----- task lists -----

/// `- [ ] item` and `- [x] item` as a line with a drawn check in place of the bullet and the
/// brackets, a full-size (14 px) box: `$(circle_large)` for open and `$(pass_filled)` for done.
/// `None` for any other line.
fn task_item(line: &str) -> Option<String> {
    let rest = line.trim_start();
    let indent = &line[..line.len() - rest.len()];
    let after_bullet = ["- ", "* ", "+ "]
        .iter()
        .find_map(|bullet| rest.strip_prefix(bullet))?
        .trim_start();
    let (done, body) = if let Some(body) = after_bullet.strip_prefix("[ ]") {
        (false, body)
    } else {
        let body = after_bullet
            .strip_prefix("[x]")
            .or_else(|| after_bullet.strip_prefix("[X]"))?;
        (true, body)
    };
    if !(body.is_empty() || body.starts_with(' ')) {
        return None;
    }
    Some(format!(
        "{indent}{} {}",
        if done {
            "$(pass_filled)"
        } else {
            "$(circle_large)"
        },
        body.trim_start()
    ))
}

// ----- tables -----

/// The cells of one table row: the edge bars dropped, split at bars that are not escaped and not
/// inside a code span, each trimmed.
fn split_row(line: &str) -> Vec<String> {
    let line = line.trim().trim_end_matches('\r');
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = match line.strip_suffix('|') {
        Some(rest) if !rest.ends_with('\\') => rest,
        _ => line,
    };
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut in_code = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cell.push('|');
                chars.next();
            }
            '`' => {
                in_code = !in_code;
                cell.push(c);
            }
            '|' if !in_code => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            _ => cell.push(c),
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

/// The alignments a delimiter row (`|:--|:-:|--:|`) says, `None` when the line is not one.
fn delimiter_row(line: &str) -> Option<Vec<ColumnAlign>> {
    if !line.contains('-') {
        return None;
    }
    split_row(line)
        .iter()
        .map(|cell| {
            let core = cell.trim_matches(':');
            if core.is_empty() || !core.bytes().all(|b| b == b'-') {
                return None;
            }
            Some(match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => ColumnAlign::Center,
                (false, true) => ColumnAlign::Right,
                _ => ColumnAlign::Left,
            })
        })
        .collect()
}

/// A table starting at `lines[at]`, with the line after which it ends.
fn parse_table(lines: &[&str], at: usize) -> Option<(TableBlock, usize)> {
    let head = lines[at];
    if !head.contains('|') {
        return None;
    }
    let aligns = delimiter_row(lines.get(at + 1)?)?;
    let header = split_row(head);
    if header.len() != aligns.len() || header.iter().all(String::is_empty) && header.len() < 2 {
        return None;
    }
    let mut rows = Vec::new();
    let mut next = at + 2;
    while let Some(line) = lines.get(next) {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains('|') || opens_fence(trimmed).is_some() {
            break;
        }
        let mut cells = split_row(line);
        cells.resize(header.len(), String::new());
        rows.push(cells);
        next += 1;
    }
    Some((
        TableBlock {
            header,
            aligns,
            rows,
        },
        next,
    ))
}

fn flush(blocks: &mut Vec<Block>, text: &mut Vec<String>) {
    while text.first().is_some_and(|l| l.trim().is_empty()) {
        text.remove(0);
    }
    while text.last().is_some_and(|l| l.trim().is_empty()) {
        text.pop();
    }
    if !text.is_empty() {
        blocks.push(Block::Text(text.join("\n")));
    }
    text.clear();
}

fn leading_indent(line: &str) -> usize {
    let mut width = 0;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += 4,
            _ => break,
        }
    }
    width
}

fn opens_fence(trimmed: &str) -> Option<(char, usize)> {
    let mark = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = trimmed.chars().take_while(|&c| c == mark).count();
    if run < 3 {
        return None;
    }
    // A backtick fence's info string holds no backtick (that is inline code)
    if mark == '`' && trimmed[run..].contains('`') {
        return None;
    }
    Some((mark, run))
}

fn closes_fence(trimmed: &str, mark: char, run: usize) -> bool {
    let closing = trimmed.chars().take_while(|&c| c == mark).count();
    closing >= run && trimmed[closing..].trim().is_empty()
}

// ----- <details> -----

fn starts_details(trimmed: &str) -> bool {
    let lower = trimmed.get(..8).map(str::to_ascii_lowercase);
    lower.as_deref() == Some("<details")
        && trimmed[8..]
            .chars()
            .next()
            .is_none_or(|c| c == '>' || c.is_whitespace() || c == '/')
}

/// The line holding the `</details>` that closes the one opening at `start`.
fn details_end(lines: &[&str], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (offset, line) in lines[start..].iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        depth += count_open_tags(&lower, "<details") as i32;
        depth -= lower.matches("</details>").count() as i32;
        if depth <= 0 {
            return (offset > 0 || lower.contains("</details>")).then_some(start + offset);
        }
    }
    None
}

fn count_open_tags(lower: &str, tag: &str) -> usize {
    lower
        .match_indices(tag)
        .filter(|(at, _)| {
            lower[at + tag.len()..]
                .chars()
                .next()
                .is_none_or(|c| c == '>' || c.is_whitespace() || c == '/')
        })
        .count()
}

fn build_details(lines: &[&str], first_line: usize, depth: usize) -> Block {
    let joined_owned = lines.join("\n");
    let joined = joined_owned.trim_start();
    let lower = joined.to_ascii_lowercase();

    let tag = parse_html_tag(joined);
    let open_end = tag.as_ref().map_or(0, |tag| tag.len);
    let open = tag
        .as_ref()
        .is_some_and(|tag| tag.attrs.iter().any(|(name, _)| name == "open"));

    let mut body_start = open_end;
    let mut summary = String::new();
    if let Some(s_at) = lower[open_end..].find("<summary").map(|at| at + open_end)
        && let Some(tag_end) = lower[s_at..].find('>').map(|at| at + s_at + 1)
        && let Some(s_close) = lower[tag_end..].find("</summary>").map(|at| at + tag_end)
        && joined[open_end..s_at].trim().is_empty()
    {
        summary = strip_tags(&joined[tag_end..s_close]);
        body_start = s_close + "</summary>".len();
    }
    let body_end = lower
        .rfind("</details>")
        .unwrap_or(joined.len())
        .max(body_start);
    let body_text = &joined[body_start..body_end];
    let body_lines: Vec<&str> = body_text.lines().collect();
    let summary = if summary.trim().is_empty() {
        "Details".to_owned()
    } else {
        summary.trim().to_owned()
    };
    Block::Details {
        summary,
        open,
        body: parse(&body_lines, first_line + joined[..body_start].matches('\n').count(), depth + 1),
    }
}

/// Text with every `<...>` tag removed and entities left alone.
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ----- HTML tags -----

#[derive(Debug)]
struct HtmlTag {
    name: String,
    closing: bool,
    attrs: Vec<(String, String)>,
    len: usize,
}

impl HtmlTag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn parse_html_tag(s: &str) -> Option<HtmlTag> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let mut at = 1;
    let closing = bytes.get(at) == Some(&b'/');
    if closing {
        at += 1;
    }
    let name_start = at;
    while at < bytes.len() && (bytes[at].is_ascii_alphanumeric()) {
        at += 1;
    }
    if at == name_start {
        return None;
    }
    let name = s[name_start..at].to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'/') {
            at += 1;
        }
        match bytes.get(at) {
            None => return None,
            Some(b'>') => {
                at += 1;
                break;
            }
            _ => {}
        }
        let key_start = at;
        while at < bytes.len()
            && !bytes[at].is_ascii_whitespace()
            && !matches!(bytes[at], b'=' | b'>' | b'/')
        {
            at += 1;
        }
        if at == key_start {
            // An unexpected character: skip it so a stray byte cannot loop forever
            at += 1;
            continue;
        }
        let key = s[key_start..at].to_ascii_lowercase();
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let mut value = String::new();
        if bytes.get(at) == Some(&b'=') {
            at += 1;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            match bytes.get(at) {
                Some(&quote @ (b'"' | b'\'')) => {
                    at += 1;
                    let value_start = at;
                    while at < bytes.len() && bytes[at] != quote {
                        at += 1;
                    }
                    if at >= bytes.len() {
                        return None;
                    }
                    value = s[value_start..at].to_owned();
                    at += 1;
                }
                _ => {
                    let value_start = at;
                    while at < bytes.len() && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>'
                    {
                        at += 1;
                    }
                    value = s[value_start..at].to_owned();
                }
            }
        }
        attrs.push((key, value));
    }
    Some(HtmlTag {
        name,
        closing,
        attrs,
        len: at,
    })
}

const LAYOUT_TAGS: [&str; 9] = [
    "p", "div", "center", "br", "figure", "picture", "source", "section", "span",
];

fn is_layout_tag_line(trimmed: &str) -> bool {
    let mut rest = trimmed;
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        match skip_layout_tag(rest) {
            Some(used) => rest = rest[used..].trim_start(),
            None => return false,
        }
    }
    true
}

fn skip_layout_tag(s: &str) -> Option<usize> {
    let tag = parse_html_tag(s)?;
    LAYOUT_TAGS.contains(&tag.name.as_str()).then_some(tag.len)
}

// ----- images -----

fn parse_image_line(line: &str) -> Option<Vec<ImageRef>> {
    let mut out = Vec::new();
    let mut rest = line.trim();
    if rest.is_empty() {
        return None;
    }
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some((image, used)) = parse_linked_image(rest)
            .or_else(|| parse_md_image(rest))
            .or_else(|| parse_html_image(rest))
        {
            out.push(image);
            rest = &rest[used..];
        } else if let Some(used) = skip_layout_tag(rest) {
            rest = &rest[used..];
        } else {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The byte index of the `]` closing a bracket already opened, honouring nesting and `\` escapes.
fn find_bracket_end(inner: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (at, c) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' if depth == 0 => return Some(at),
            ']' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Parses `dest "title")` after an opening parenthesis. Gives the destination and the bytes used
/// including the closing parenthesis.
fn parse_destination(after: &str) -> Option<(String, usize)> {
    let bytes = after.as_bytes();
    let mut at = 0;
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    let dest;
    if bytes.get(at) == Some(&b'<') {
        let start = at + 1;
        let end = after[start..].find('>')? + start;
        dest = after[start..end].to_owned();
        at = end + 1;
    } else {
        let start = at;
        let mut depth = 0usize;
        while at < bytes.len() {
            match bytes[at] {
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                b if b.is_ascii_whitespace() => break,
                _ => {}
            }
            at += 1;
        }
        dest = after[start..at].to_owned();
    }
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    if let Some(&open) = bytes.get(at)
        && matches!(open, b'"' | b'\'' | b'(')
    {
        let close = if open == b'(' { b')' } else { open };
        at += 1;
        while at < bytes.len() && bytes[at] != close {
            at += 1;
        }
        if at >= bytes.len() {
            return None;
        }
        at += 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
    }
    (bytes.get(at) == Some(&b')')).then_some((dest, at + 1))
}

fn parse_md_image(s: &str) -> Option<(ImageRef, usize)> {
    let inner = s.strip_prefix("![")?;
    let close = find_bracket_end(inner)?;
    let alt = inner[..close].to_owned();
    let after = inner[close + 1..].strip_prefix('(')?;
    let (source, used) = parse_destination(after)?;
    if source.is_empty() {
        return None;
    }
    Some((
        ImageRef {
            alt,
            source,
            link: None,
            width: None,
            height: None,
        },
        2 + close + 1 + 1 + used,
    ))
}

fn parse_html_image(s: &str) -> Option<(ImageRef, usize)> {
    let tag = parse_html_tag(s)?;
    if tag.closing || tag.name != "img" {
        return None;
    }
    let source = tag.attr("src")?.trim().to_owned();
    if source.is_empty() {
        return None;
    }
    Some((
        ImageRef {
            alt: tag.attr("alt").unwrap_or("").to_owned(),
            source,
            link: None,
            width: tag.attr("width").and_then(parse_pixels),
            height: tag.attr("height").and_then(parse_pixels),
        },
        tag.len,
    ))
}

fn parse_pixels(text: &str) -> Option<f32> {
    let text = text.trim().trim_end_matches("px").trim();
    // A percentage depends on a page this splitter does not know
    let value: f32 = text.parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value.min(8192.0))
}

/// `[![alt](src)](href)` and `<a href="..">` around one image.
fn parse_linked_image(s: &str) -> Option<(ImageRef, usize)> {
    if let Some(inner) = s.strip_prefix('[')
        && inner.starts_with("![")
    {
        let (mut image, used) = parse_md_image(inner)?;
        let after = inner[used..].strip_prefix("](")?;
        let (href, href_used) = parse_destination(after)?;
        image.link = Some(href).filter(|h| !h.is_empty());
        return Some((image, 1 + used + 2 + href_used));
    }
    let anchor = parse_html_tag(s)?;
    if anchor.closing || anchor.name != "a" {
        return None;
    }
    let href = anchor.attr("href")?.trim().to_owned();
    let mut at = anchor.len;
    let skip_space = |at: &mut usize| {
        while let Some(c) = s[*at..].chars().next()
            && c.is_whitespace()
        {
            *at += c.len_utf8();
        }
    };
    skip_space(&mut at);
    let (mut image, used) = parse_md_image(&s[at..]).or_else(|| parse_html_image(&s[at..]))?;
    at += used;
    skip_space(&mut at);
    let close = parse_html_tag(&s[at..])?;
    if !close.closing || close.name != "a" {
        return None;
    }
    image.link = Some(href).filter(|h| !h.is_empty());
    Some((image, at + close.len))
}

/// A picture in the middle of a sentence cannot be laid out as a block. It becomes a link (with the
/// picture icon in front) so the text still reads and the file is one click away.
fn inline_images_to_links(line: &str) -> String {
    if !line.contains("![") {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    let mut in_code = false;
    while at < line.len() {
        let rest = &line[at..];
        let c = rest.chars().next().unwrap_or(' ');
        if c == '`' {
            in_code = !in_code;
        }
        if !in_code
            && rest.starts_with("![")
            && let Some((image, used)) = parse_md_image(rest)
        {
            let label = image.display_alt().replace(['[', ']'], "");
            let dest = if image.source.contains([' ', '(', ')']) {
                format!("<{}>", image.source)
            } else {
                image.source.clone()
            };
            out.push_str(&format!("$(file-media) [{label}]({dest})"));
            at += used;
            continue;
        }
        out.push(c);
        at += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formulas of a document with their lines, those in alerts and sections too.
    fn all_formulas(blocks: &[Block]) -> Vec<(String, usize)> {
        let mut found = Vec::new();
        for block in blocks {
            match block {
                Block::Formula { latex, line } => found.push((latex.trim().to_owned(), *line)),
                Block::Alert { body, .. } | Block::Details { body, .. } => found.extend(all_formulas(body)),
                _ => {}
            }
        }
        found
    }

    #[test]
    fn a_formula_with_its_own_lines_is_a_block_and_knows_its_line() {
        let source = "\
---
title: T
---
Text with $a$ in it.
$$
b
$$

```math
c
```

> [!NOTE]
> Said.
> $$d$$

<details>
<summary>More</summary>

$$e$$

</details>
";
        let of = |latex: &str, line: usize| (latex.to_owned(), line);
        assert_eq!(all_formulas(&split_blocks(source)), [of("b", 4), of("c", 9), of("d", 14), of("e", 19)]);
        let at = |line: usize| source.lines().nth(line).unwrap();
        assert_eq!((at(4), at(9), at(14), at(19)), ("$$", "c", "> $$d$$", "$$e$$"));
    }

    #[test]
    fn the_lines_of_a_formula_in_a_text_stay_together() {
        let source = "So $$\n![a](b.png)\n| a | b |\n|---|---|\n$$ is one.";
        assert_eq!(split_blocks(source), [Block::Text(source.to_owned())]);
        let list = "- first\n  $$\n  x\n  $$\n- second";
        assert_eq!(split_blocks(list), [Block::Text(list.to_owned())]);
        let money = "It costs $5.\n\n| a | b |\n|---|---|\n| $6 | 7$ |";
        assert!(matches!(&split_blocks(money)[..], [Block::Text(_), Block::Table(_)]));
    }
}
