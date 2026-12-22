//! Structured tables (C# `TableView`, `NotebookTables`): CSV and TSV files as rows and columns
//! that can be edited, sorted and written back, plus the tables a notebook's markdown and HTML
//! outputs hold, read as the same rows. Pure data: the view is the host's.

/// The text of a table file's separator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delimiter {
    Comma,
    Tab,
}

impl Delimiter {
    /// The delimiter a file name says (`.csv`, `.tsv`, `.tab`), `None` for any other file.
    #[must_use]
    pub fn for_path(path: &str) -> Option<Self> {
        let extension = path.rsplit('.').next()?.to_ascii_lowercase();
        match extension.as_str() {
            "csv" => Some(Self::Comma),
            "tsv" | "tab" => Some(Self::Tab),
            _ => None,
        }
    }

    #[must_use]
    pub const fn char(self) -> char {
        match self {
            Self::Comma => ',',
            Self::Tab => '\t',
        }
    }
}

/// Reads RFC 4180 text: quoted fields may hold the delimiter, line breaks and `""` for a quote.
/// Rows end at `\n`, `\r\n` or a lone `\r`; a trailing line break does not make an empty row.
#[must_use]
pub fn parse_delimited(text: &str, delimiter: Delimiter) -> Vec<Vec<String>> {
    let delimiter = delimiter.char();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                quoted = true;
                started = true;
            }
            c if c == delimiter => {
                row.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                started = false;
            }
            c => {
                field.push(c);
                started = true;
            }
        }
    }
    if started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Writes `rows` as text with CRLF line ends (what Excel and RFC 4180 expect), quoting a field
/// that holds the delimiter, a quote or a line break.
#[must_use]
pub fn write_delimited(rows: &[Vec<String>], delimiter: Delimiter) -> String {
    let separator = delimiter.char();
    let mut out = String::new();
    for row in rows {
        for (i, field) in row.iter().enumerate() {
            if i > 0 {
                out.push(separator);
            }
            if field.contains([separator, '"', '\n', '\r']) {
                out.push('"');
                out.push_str(&field.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(field);
            }
        }
        out.push_str("\r\n");
    }
    out
}

/// A table being edited: a header row and the rows under it, every row as wide as the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDocument {
    pub delimiter: Delimiter,
    pub has_header: bool,
    rows: Vec<Vec<String>>,
    dirty: bool,
}

impl TableDocument {
    /// Reads `text`; short rows are padded to the widest.
    #[must_use]
    pub fn parse(text: &str, delimiter: Delimiter) -> Self {
        let mut rows = parse_delimited(text, delimiter);
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut rows {
            row.resize(width, String::new());
        }
        Self {
            delimiter,
            has_header: true,
            rows,
            dirty: false,
        }
    }

    /// The table of already-split rows (a markdown or HTML table).
    #[must_use]
    pub fn from_rows(mut rows: Vec<Vec<String>>, delimiter: Delimiter) -> Self {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut rows {
            row.resize(width, String::new());
        }
        Self {
            delimiter,
            has_header: true,
            rows,
            dirty: false,
        }
    }

    #[must_use]
    pub fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }

    #[must_use]
    pub fn width(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    /// The text to save.
    #[must_use]
    pub fn to_text(&self) -> String {
        write_delimited(&self.rows, self.delimiter)
    }

    #[must_use]
    pub fn cell(&self, row: usize, column: usize) -> Option<&str> {
        self.rows.get(row)?.get(column).map(String::as_str)
    }

    /// Sets a cell; false when it is outside the table.
    pub fn set_cell(&mut self, row: usize, column: usize, value: impl Into<String>) -> bool {
        let Some(cell) = self.rows.get_mut(row).and_then(|r| r.get_mut(column)) else {
            return false;
        };
        let value = value.into();
        if *cell != value {
            *cell = value;
            self.dirty = true;
        }
        true
    }

    /// Adds an empty row at `index` (the end when past it) and returns where it went.
    pub fn insert_row(&mut self, index: usize) -> usize {
        let index = index.min(self.rows.len());
        let width = self.width().max(1);
        self.rows.insert(index, vec![String::new(); width]);
        self.dirty = true;
        index
    }

    /// Removes a row; false when there is none there.
    pub fn delete_row(&mut self, index: usize) -> bool {
        if index >= self.rows.len() {
            return false;
        }
        self.rows.remove(index);
        self.dirty = true;
        true
    }

    /// Adds an empty column at `index` (the end when past it) and returns where it went.
    pub fn insert_column(&mut self, index: usize) -> usize {
        let index = index.min(self.width());
        if self.rows.is_empty() {
            self.rows.push(Vec::new());
        }
        for row in &mut self.rows {
            row.insert(index.min(row.len()), String::new());
        }
        self.dirty = true;
        index
    }

    /// Removes a column; false when there is none there.
    pub fn delete_column(&mut self, index: usize) -> bool {
        if index >= self.width() {
            return false;
        }
        for row in &mut self.rows {
            row.remove(index);
        }
        self.dirty = true;
        true
    }

    /// Sorts the rows under the header by `column`: numbers by value when every non-empty cell
    /// is one, else by text without regard to case. The sort is stable.
    pub fn sort_by_column(&mut self, column: usize, descending: bool) {
        if column >= self.width() {
            return;
        }
        let skip = usize::from(self.has_header && !self.rows.is_empty());
        let body = &mut self.rows[skip..];
        let numeric = body
            .iter()
            .map(|row| row[column].trim())
            .filter(|cell| !cell.is_empty())
            .all(|cell| cell.parse::<f64>().is_ok());
        if numeric {
            let key = |row: &Vec<String>| {
                row[column]
                    .trim()
                    .parse::<f64>()
                    .unwrap_or(f64::NEG_INFINITY)
            };
            body.sort_by(|a, b| key(a).total_cmp(&key(b)));
        } else {
            body.sort_by_key(|row| row[column].to_lowercase());
        }
        if descending {
            body.reverse();
        }
        self.dirty = true;
    }
}

/// The cells of a markdown table (a header line, a `---` rule line, rows), `None` when `lines` is
/// not one. Escaped pipes (`\|`) stay in their cell.
#[must_use]
pub fn parse_markdown_table(lines: &[&str]) -> Option<Vec<Vec<String>>> {
    let rule = lines.get(1)?.trim();
    let is_rule = rule.contains('-')
        && rule
            .chars()
            .all(|c| matches!(c, '-' | ':' | '|' | ' ' | '\t'));
    if !is_rule {
        return None;
    }
    let mut rows = vec![split_markdown_row(lines[0])];
    rows.extend(
        lines[2..]
            .iter()
            .take_while(|line| line.contains('|'))
            .map(|line| split_markdown_row(line)),
    );
    let width = rows[0].len();
    for row in &mut rows {
        row.resize(width, String::new());
    }
    Some(rows)
}

fn split_markdown_row(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cell.push('|');
            }
            '|' => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            c => cell.push(c),
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

/// The rows of the first `<table>` of `html`, with `rowspan` and `colspan` expanded so every row
/// is as wide as the table, `None` when there is no table. Tags are removed from the cells and
/// the common entities decoded.
#[must_use]
pub fn parse_html_table(html: &str) -> Option<Vec<Vec<String>>> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<table")?;
    let end = lower[start..]
        .find("</table")
        .map_or(html.len(), |e| start + e);
    let (table, table_lower) = (&html[start..end], &lower[start..end]);

    // (row, column) -> cells still held by an earlier rowspan
    let mut held: std::collections::HashMap<(usize, usize), String> =
        std::collections::HashMap::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut at = 0;
    while let Some(row_start) = table_lower[at..].find("<tr") {
        let row_start = at + row_start;
        let row_end = table_lower[row_start + 3..]
            .find("<tr")
            .map_or(table.len(), |e| row_start + 3 + e);
        let (row_html, row_lower) = (&table[row_start..row_end], &table_lower[row_start..row_end]);
        at = row_end;

        let row_index = rows.len();
        let mut row: Vec<String> = Vec::new();
        let mut scan = 0;
        while let Some(found) = next_cell(row_lower, scan) {
            let tag_end = row_lower[found..].find('>').map(|e| found + e)?;
            let tag = &row_lower[found..tag_end];
            let close = row_lower[tag_end..]
                .find("</t")
                .map_or(row_lower.len(), |e| tag_end + e);
            let text = decode_cell(&row_html[tag_end + 1..close]);
            scan = close.max(tag_end + 1);

            while let Some(value) = held.remove(&(row_index, row.len())) {
                row.push(value);
            }
            let colspan = attribute(tag, "colspan").unwrap_or(1).clamp(1, 1000);
            let rowspan = attribute(tag, "rowspan").unwrap_or(1).clamp(1, 1000);
            for c in 0..colspan {
                let column = row.len();
                for r in 1..rowspan {
                    held.insert(
                        (row_index + r, column),
                        if c == 0 { text.clone() } else { String::new() },
                    );
                }
                row.push(if c == 0 { text.clone() } else { String::new() });
            }
        }
        while let Some(value) = held.remove(&(row_index, row.len())) {
            row.push(value);
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return None;
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for row in &mut rows {
        row.resize(width, String::new());
    }
    Some(rows)
}

/// The start of the next `<td` or `<th` at or after `from`.
fn next_cell(lower: &str, from: usize) -> Option<usize> {
    let td = lower[from..].find("<td");
    let th = lower[from..].find("<th");
    let found = match (td, th) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return None,
    };
    let at = from + found;
    // `<thead` and `<tbody` are not cells.
    let after = lower.as_bytes().get(at + 3).copied();
    if matches!(after, Some(b) if b.is_ascii_alphabetic()) {
        return next_cell(lower, at + 3);
    }
    Some(at)
}

fn attribute(tag: &str, name: &str) -> Option<usize> {
    let at = tag.find(name)? + name.len();
    let rest = tag[at..].trim_start().strip_prefix('=')?.trim_start();
    let rest = rest.trim_start_matches(['"', '\'']);
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn decode_cell(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| (*c).to_owned()).collect()
    }

    #[test]
    fn quoted_fields_hold_delimiters_quotes_and_line_breaks() {
        let rows = parse_delimited(
            "a,\"b,c\",\"say \"\"hi\"\"\"\r\n1,\"two\nlines\",\n",
            Delimiter::Comma,
        );
        assert_eq!(
            rows,
            vec![
                row(&["a", "b,c", "say \"hi\""]),
                row(&["1", "two\nlines", ""])
            ]
        );
    }

    #[test]
    fn writing_quotes_what_needs_it_and_round_trips() {
        let rows = vec![row(&["a", "b,c", "q\"q"]), row(&["", "x\ny", "z"])];
        let text = write_delimited(&rows, Delimiter::Comma);
        assert_eq!(text, "a,\"b,c\",\"q\"\"q\"\r\n,\"x\ny\",z\r\n");
        assert_eq!(parse_delimited(&text, Delimiter::Comma), rows);
    }

    #[test]
    fn tabs_and_the_byte_order_mark() {
        assert_eq!(
            parse_delimited("\u{feff}a\tb\n1\t2", Delimiter::Tab),
            vec![row(&["a", "b"]), row(&["1", "2"])]
        );
        assert_eq!(Delimiter::for_path("x/Data.CSV"), Some(Delimiter::Comma));
        assert_eq!(Delimiter::for_path("a.tsv"), Some(Delimiter::Tab));
        assert_eq!(Delimiter::for_path("a.txt"), None);
    }

    #[test]
    fn short_rows_are_padded_and_edits_mark_the_table_dirty() {
        let mut table = TableDocument::parse("a,b,c\n1\n", Delimiter::Comma);
        assert_eq!(table.rows()[1], row(&["1", "", ""]));
        assert!(!table.is_dirty());
        assert!(table.set_cell(1, 2, "x"));
        assert!(table.is_dirty());
        assert!(!table.set_cell(9, 0, "x"));
        assert_eq!(table.to_text(), "a,b,c\r\n1,,x\r\n");
    }

    #[test]
    fn rows_and_columns_come_and_go() {
        let mut table = TableDocument::parse("a,b\n1,2\n", Delimiter::Comma);
        assert_eq!(table.insert_row(99), 2);
        assert_eq!(table.insert_column(1), 1);
        assert_eq!(table.rows()[0], row(&["a", "", "b"]));
        assert!(table.delete_column(1));
        assert!(table.delete_row(2));
        assert!(!table.delete_row(2));
        assert_eq!(table.to_text(), "a,b\r\n1,2\r\n");
    }

    #[test]
    fn sorting_is_numeric_for_numbers_and_keeps_the_header() {
        let mut table = TableDocument::parse("n,s\n10,b\n9,A\n100,c\n", Delimiter::Comma);
        table.sort_by_column(0, false);
        assert_eq!(table.cell(1, 0), Some("9"));
        assert_eq!(table.cell(3, 0), Some("100"));
        table.sort_by_column(1, true);
        assert_eq!(table.cell(0, 0), Some("n"));
        assert_eq!(table.cell(1, 1), Some("c"));
        assert_eq!(table.cell(3, 1), Some("A"));
    }

    #[test]
    fn markdown_tables_split_on_unescaped_pipes() {
        let lines = ["| a | b |", "|---|:-:|", "| 1 | x\\|y |", "| 2 |", "text"];
        let rows = parse_markdown_table(&lines).expect("table");
        assert_eq!(
            rows,
            vec![row(&["a", "b"]), row(&["1", "x|y"]), row(&["2", ""])]
        );
        assert_eq!(parse_markdown_table(&["a | b", "c | d"]), None);
    }

    #[test]
    fn html_tables_expand_spans_and_strip_tags() {
        let html = "<table><thead><tr><th>A</th><th colspan=2>B &amp; C</th></tr></thead>\
                    <tbody><tr><td rowspan=\"2\">1</td><td><b>x</b></td><td>y</td></tr>\
                    <tr><td>z</td><td>w</td></tr></tbody></table>";
        let rows = parse_html_table(html).expect("table");
        assert_eq!(
            rows,
            vec![
                row(&["A", "B & C", ""]),
                row(&["1", "x", "y"]),
                row(&["1", "z", "w"])
            ]
        );
        assert_eq!(parse_html_table("<p>none</p>"), None);
    }
}
