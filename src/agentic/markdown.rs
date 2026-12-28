//! Reads the Markdown of a chat into blocks.

/// One styled run inside a paragraph, heading, list item, blockquote, or table cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
}

impl InlineSpan {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Text(s) | Self::Bold(s) | Self::Italic(s) | Self::Code(s) => s.as_str(),
        }
    }
}

/// One parsed Markdown block for assistant responses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading {
        level: u8,
        spans: Vec<InlineSpan>,
    },
    Paragraph(Vec<InlineSpan>),
    ListItem {
        ordered: bool,
        marker: String,
        depth: usize,
        spans: Vec<InlineSpan>,
    },
    Blockquote(Vec<InlineSpan>),
    CodeBlock {
        lang: String,
        code: String,
    },
    Table {
        headers: Vec<Vec<InlineSpan>>,
        rows: Vec<Vec<Vec<InlineSpan>>>,
    },
    Rule,
}

/// Parses inline `**bold**`, `*italic*`, and `` `code` `` spans without leaving raw delimiters.
pub fn parse_inline(input: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush = |out: &mut Vec<InlineSpan>, buf: &mut String| {
        if !buf.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        // Inline code: `...`
        if bytes[i] == b'`' {
            if let Some(rel) = input[i + 1..].find('`') {
                flush(&mut out, &mut buf);
                let end = i + 1 + rel;
                out.push(InlineSpan::Code(input[i + 1..end].to_owned()));
                i = end + 1;
                continue;
            }
        }
        // Bold: **...** or __...__
        if i + 1 < bytes.len()
            && ((bytes[i] == b'*' && bytes[i + 1] == b'*')
                || (bytes[i] == b'_' && bytes[i + 1] == b'_'))
        {
            let delim = if bytes[i] == b'*' { "**" } else { "__" };
            if let Some(rel) = input[i + 2..].find(delim) {
                if rel > 0 {
                    flush(&mut out, &mut buf);
                    let end = i + 2 + rel;
                    out.push(InlineSpan::Bold(input[i + 2..end].to_owned()));
                    i = end + 2;
                    continue;
                }
            }
        }
        // Italic: *...*
        if bytes[i] == b'*' && (i + 1 < bytes.len() && bytes[i + 1] != b' ' && bytes[i + 1] != b'*')
        {
            if let Some(rel) = input[i + 1..].find('*') {
                let candidate = &input[i + 1..i + 1 + rel];
                if !candidate.is_empty() && !candidate.ends_with(' ') {
                    flush(&mut out, &mut buf);
                    out.push(InlineSpan::Italic(candidate.to_owned()));
                    i = i + 1 + rel + 1;
                    continue;
                }
            }
        }
        // Advance one UTF-8 char.
        let ch = input[i..].chars().next().unwrap_or(' ');
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut out, &mut buf);
    if out.is_empty() {
        out.push(InlineSpan::Text(String::new()));
    }
    out
}

fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') && !t.contains('-') {
        return false;
    }
    let cells: Vec<&str> = t.trim_matches('|').split('|').collect();
    !cells.is_empty()
        && cells.iter().all(|c| {
            let s = c.trim();
            !s.is_empty() && s.bytes().all(|b| matches!(b, b'-' | b':' | b' ')) && s.contains('-')
        })
}

fn split_table_row(line: &str) -> Vec<Vec<InlineSpan>> {
    let t = line.trim().trim_matches('|');
    t.split('|').map(|cell| parse_inline(cell.trim())).collect()
}

fn parse_list_prefix(line: &str) -> Option<(usize, bool, String, &str)> {
    let leading_spaces = line
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    let depth = (leading_spaces / 2).min(4);
    let rest = &line[leading_spaces..];
    // Unordered: `- `, `* `, `+ `
    if let Some(body) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        return Some((depth, false, "•".to_owned(), body));
    }
    // Ordered: `1. ` or `1) `
    let digit_end = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_end > 0 && digit_end <= 4 {
        let after = &rest[digit_end..];
        if let Some(body) = after
            .strip_prefix(". ")
            .or_else(|| after.strip_prefix(") "))
        {
            return Some((depth, true, format!("{}.", &rest[..digit_end]), body));
        }
    }
    None
}

fn is_rule(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let mut non_space = trimmed.bytes().filter(|b| *b != b' ');
    let Some(first) = non_space.next() else {
        return false;
    };
    if !matches!(first, b'-' | b'*' | b'_') {
        return false;
    }
    let count = 1 + non_space.clone().count();
    count >= 3 && non_space.all(|b| b == first)
}

/// Parses a Markdown document into structured blocks for crisp rich rendering.
pub fn parse_markdown(text: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut blocks = Vec::new();
    let mut para_buf: Vec<&str> = Vec::new();
    let mut i = 0;

    let flush_para = |blocks: &mut Vec<MdBlock>, para_buf: &mut Vec<&str>| {
        if !para_buf.is_empty() {
            let joined = para_buf.join(" ");
            blocks.push(MdBlock::Paragraph(parse_inline(&joined)));
            para_buf.clear();
        }
    };

    while i < lines.len() {
        let raw = lines[i].trim_end_matches('\r');
        let trimmed = raw.trim();

        // Fenced code block: ```lang
        if let Some(after_fence) = trimmed.strip_prefix("```") {
            flush_para(&mut blocks, &mut para_buf);
            let lang = after_fence.trim().to_owned();
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() {
                let cl = lines[i].trim_end_matches('\r');
                if cl.trim_start().starts_with("```") {
                    i += 1;
                    break;
                }
                code_lines.push(cl);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Blank line
        if trimmed.is_empty() {
            flush_para(&mut blocks, &mut para_buf);
            i += 1;
            continue;
        }

        // Horizontal rule
        if is_rule(trimmed) {
            flush_para(&mut blocks, &mut para_buf);
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        // Headings: # .. ######
        let hash_count = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hash_count) && trimmed.as_bytes().get(hash_count) == Some(&b' ') {
            flush_para(&mut blocks, &mut para_buf);
            let content = trimmed[hash_count + 1..].trim();
            blocks.push(MdBlock::Heading {
                level: hash_count as u8,
                spans: parse_inline(content),
            });
            i += 1;
            continue;
        }

        // Blockquote: > ...
        if let Some(rest) = trimmed
            .strip_prefix('>')
            .map(|s| s.strip_prefix(' ').unwrap_or(s))
        {
            flush_para(&mut blocks, &mut para_buf);
            let mut quote_lines = vec![rest];
            i += 1;
            while i < lines.len() {
                let next = lines[i].trim_end_matches('\r').trim();
                if let Some(q) = next
                    .strip_prefix('>')
                    .map(|s| s.strip_prefix(' ').unwrap_or(s))
                {
                    quote_lines.push(q);
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Blockquote(parse_inline(&quote_lines.join(" "))));
            continue;
        }

        // GFM table: header row + separator row
        if trimmed.contains('|')
            && i + 1 < lines.len()
            && is_table_separator(lines[i + 1].trim_end_matches('\r'))
        {
            flush_para(&mut blocks, &mut para_buf);
            let headers = split_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let rl = lines[i].trim_end_matches('\r').trim();
                if rl.is_empty() || !rl.contains('|') {
                    break;
                }
                rows.push(split_table_row(rl));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // List item
        if let Some((depth, ordered, marker, body)) = parse_list_prefix(raw) {
            flush_para(&mut blocks, &mut para_buf);
            blocks.push(MdBlock::ListItem {
                ordered,
                marker,
                depth,
                spans: parse_inline(body.trim()),
            });
            i += 1;
            continue;
        }

        para_buf.push(trimmed);
        i += 1;
    }

    flush_para(&mut blocks, &mut para_buf);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_lists_quotes_and_fences() {
        let src = "# Title\n\nA **bold** and `code` line.\n\n- one\n- two\n\n> quoted\n\n```rust\nfn main() {}\n```";
        let blocks = parse_markdown(src);
        assert!(matches!(&blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(&blocks[1], MdBlock::Paragraph(s) if s.len() >= 4));
        assert!(matches!(
            &blocks[2],
            MdBlock::ListItem { ordered: false, .. }
        ));
        assert!(matches!(
            &blocks[3],
            MdBlock::ListItem { ordered: false, .. }
        ));
        assert!(matches!(&blocks[4], MdBlock::Blockquote(_)));
        assert!(matches!(
            &blocks[5],
            MdBlock::CodeBlock { lang, code } if lang == "rust" && code == "fn main() {}"
        ));
    }

    #[test]
    fn parses_gfm_table() {
        let src = "| A | B |\n|---|---|\n| 1 | `x` |";
        let blocks = parse_markdown(src);
        assert_eq!(blocks.len(), 1);
        assert!(matches!(
            &blocks[0],
            MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1
        ));
    }
}
