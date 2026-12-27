//! Structured tables: CSV and TSV files as rows and columns, with what an edit of a cell, a row or a column changes in their
//! text, plus the tables a notebook's markdown and HTML outputs hold, read as the same rows. Pure data: the view is the host's.

use std::collections::BTreeMap;
use std::ops::Range;

use horizon_text::{TextEdit, TextPosition};
use horizon_ui::lists::CellEdit;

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

/// A table file as it is read: every cell, and where it stands in the text.
///
/// An edit answers with what changes in the text and touches nothing else of it, so that the line ends, the quotation marks and
/// the blank rows of a file stay as whoever wrote it wanted them. The first row has the names of the columns, and rows are counted
/// with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableText {
    delimiter: Delimiter,
    text: String,
    /// Where each line begins.
    lines: Vec<usize>,
    rows: Vec<Row>,
    width: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// The place of each cell, with its quotation marks. There is always one.
    cells: Vec<Range<usize>>,
    /// Where the next row begins.
    end: usize,
}

impl Row {
    fn start(&self) -> usize {
        self.cells.first().map_or(self.end, |cell| cell.start)
    }

    /// Where its last cell ends, before the line break.
    fn stop(&self) -> usize {
        self.cells.last().map_or(self.end, |cell| cell.end)
    }
}

impl TableText {
    /// Reads RFC 4180 text: cells in quotation marks may hold the delimiter, line breaks and `""` for a quotation mark. A line
    /// break at the end doesn't make an empty row.
    #[must_use]
    pub fn read(text: String, delimiter: Delimiter) -> Self {
        let bytes = text.as_bytes();
        let between = delimiter.char() as u8;
        let ends = |at: usize| bytes.get(at).is_none_or(|byte| [between, b'\n', b'\r'].contains(byte));
        let mut rows = Vec::new();
        let mut at = if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
        while at < bytes.len() {
            let mut cells = Vec::new();
            loop {
                let start = at;
                if bytes.get(at) == Some(&b'"') {
                    at = end_of_quoted(bytes, at).0;
                }
                while !ends(at) {
                    at += 1;
                }
                cells.push(start..at);
                if bytes.get(at) != Some(&between) {
                    break;
                }
                at += 1;
            }
            at += match (bytes.get(at), bytes.get(at + 1)) {
                (Some(b'\r'), Some(b'\n')) => 2,
                (Some(_), _) => 1,
                (None, _) => 0,
            };
            rows.push(Row { cells, end: at });
        }
        let lines = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();
        let width = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        Self { delimiter, text, lines, rows, width }
    }

    #[must_use]
    pub const fn delimiter(&self) -> Delimiter {
        self.delimiter
    }

    /// How many columns there are, which is how many the widest row has.
    #[must_use]
    pub const fn width(&self) -> usize {
        self.width
    }

    /// How many rows there are, with the one that has the names of the columns.
    #[must_use]
    pub const fn height(&self) -> usize {
        self.rows.len()
    }

    /// The text of a cell, empty where a row is too short.
    #[must_use]
    pub fn cell(&self, row: usize, column: usize) -> String {
        let place = self.rows.get(row).and_then(|row| row.cells.get(column)).cloned().unwrap_or_default();
        let raw = self.text.get(place).unwrap_or_default();
        match raw.strip_prefix('"') {
            // What follows the closing quotation mark is a mistake in the file, and part of the cell.
            Some(rest) => {
                let (end, is_closed) = end_of_quoted(raw.as_bytes(), 0);
                let inner = if is_closed { rest.get(..end - 2).unwrap_or(rest) } else { rest };
                format!("{}{}", inner.replace("\"\"", "\""), raw.get(end..).unwrap_or_default())
            }
            None => raw.to_owned(),
        }
    }

    /// The cells of a row, as many as the table has columns.
    #[must_use]
    pub fn row(&self, row: usize) -> Vec<String> {
        (0..self.width).map(|column| self.cell(row, column)).collect()
    }

    /// Whether everything in a column below its name is a number, so that it stands at the right.
    #[must_use]
    pub fn is_numeric(&self, column: usize) -> bool {
        let mut cells = (1..self.rows.len()).map(|row| self.cell(row, column)).filter(|cell| !cell.trim().is_empty()).peekable();
        cells.peek().is_some() && cells.all(|cell| cell.trim().parse::<f64>().is_ok())
    }

    fn position(&self, at: usize) -> TextPosition {
        let line = self.lines.partition_point(|start| *start <= at).saturating_sub(1);
        TextPosition::new(line, at - self.lines.get(line).copied().unwrap_or(0))
    }

    fn edit(&self, place: Range<usize>, text: String) -> TextEdit {
        TextEdit { start: self.position(place.start), end: self.position(place.end), text }
    }

    /// A text as it is written into the file. It stands in quotation marks where it needs them, or where the old one did.
    fn written(&self, text: &str, was_quoted: bool) -> String {
        if was_quoted || text.contains([self.delimiter.char(), '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_owned()
        }
    }

    /// Gives cells other texts. A row that is too short for one gets the cells before it.
    #[must_use]
    pub fn set_cells(&self, edits: &[CellEdit]) -> Vec<TextEdit> {
        let mut by_row: BTreeMap<usize, BTreeMap<usize, &str>> = BTreeMap::new();
        for edit in edits {
            by_row.entry(edit.row).or_default().insert(edit.column, &edit.text);
        }
        let mut all = Vec::new();
        for (row, edits) in by_row {
            let Some(row) = self.rows.get(row) else { continue };
            let mut wide = row.cells.len();
            // The last cell with what comes behind it is one edit, two at the same place have no order.
            let mut end: Option<String> = None;
            for (column, text) in edits {
                let place = row.cells.get(column).cloned();
                let written = self.written(text, place.clone().is_some_and(|place| self.text[place].starts_with('"')));
                match place {
                    Some(place) if column + 1 < row.cells.len() => all.push(self.edit(place, written)),
                    Some(_) => end = Some(written),
                    None => {
                        let last = row.cells.last().cloned().unwrap_or_default();
                        let end = end.get_or_insert_with(|| self.text[last].to_owned());
                        while wide <= column {
                            end.push(self.delimiter.char());
                            wide += 1;
                        }
                        end.push_str(&written);
                    }
                }
            }
            if let (Some(end), Some(last)) = (end, row.cells.last()) {
                all.push(self.edit(last.clone(), end));
            }
        }
        all
    }

    /// Puts an empty row before `at`, or at the end.
    #[must_use]
    pub fn insert_row(&self, at: usize) -> Vec<TextEdit> {
        let empty = self.delimiter.char().to_string().repeat(self.width.saturating_sub(1));
        match self.rows.get(at) {
            Some(row) => vec![self.edit(row.start()..row.start(), empty + "\n")],
            None => {
                let end = self.text.len();
                let is_ended = self.text.is_empty() || self.text.ends_with(['\n', '\r']);
                // A row with one empty cell is only there with a line break behind it.
                let text = match (is_ended, empty.is_empty()) {
                    (true, _) => empty + "\n",
                    (false, true) => "\n\n".to_owned(),
                    (false, false) => format!("\n{empty}"),
                };
                vec![self.edit(end..end, text)]
            }
        }
    }

    /// Takes rows out.
    #[must_use]
    pub fn delete_rows(&self, rows: &[usize]) -> Vec<TextEdit> {
        let mut gone: Vec<usize> = rows.iter().copied().filter(|row| *row < self.rows.len()).collect();
        gone.sort_unstable();
        gone.dedup();
        let beside = gone.chunk_by(|before, after| before + 1 == *after);
        beside
            .map(|rows| {
                let (first, last) = (rows[0], &self.rows[rows[rows.len() - 1]]);
                // Without a line break at the end of the file, the one before the rows goes.
                let start = match first.checked_sub(1) {
                    Some(before) if last.stop() == last.end => self.rows[before].stop(),
                    _ => self.rows[first].start(),
                };
                self.edit(start..last.end, String::new())
            })
            .collect()
    }

    /// Puts an empty column before `at`, or at the end. A row that is too short stays as it is.
    #[must_use]
    pub fn insert_column(&self, at: usize) -> Vec<TextEdit> {
        let between = self.delimiter.char().to_string();
        let places = self.rows.iter().filter_map(|row| match row.cells.get(at) {
            Some(cell) => Some(cell.start),
            None => (row.cells.len() == at).then(|| row.stop()),
        });
        places.map(|place| self.edit(place..place, between.clone())).collect()
    }

    /// Takes a column out, but not the only one.
    #[must_use]
    pub fn delete_column(&self, at: usize) -> Vec<TextEdit> {
        if self.width < 2 {
            return Vec::new();
        }
        let places = self.rows.iter().filter_map(|row| {
            let cell = row.cells.get(at)?;
            Some(match (row.cells.get(at + 1), at.checked_sub(1).and_then(|before| row.cells.get(before))) {
                (Some(next), _) => cell.start..next.start,
                (None, Some(before)) => before.end..cell.end,
                (None, None) => cell.clone(),
            })
        });
        places.map(|place| self.edit(place, String::new())).collect()
    }

    /// Writes the rows below the names of the columns in another order, `order` counting them without that row.
    #[must_use]
    pub fn reorder(&self, order: &[usize]) -> Vec<TextEdit> {
        let Some((names, rows)) = self.rows.split_first() else { return Vec::new() };
        let is_whole = order.len() == rows.len() && order.iter().copied().collect::<std::collections::BTreeSet<_>>().len() == rows.len();
        if !is_whole || order.iter().any(|row| *row >= rows.len()) || order.is_sorted() {
            return Vec::new();
        }
        let lines: Vec<&str> = order.iter().map(|row| &self.text[rows[*row].start()..rows[*row].stop()]).collect();
        let stop = rows.last().map_or(names.end, Row::stop);
        vec![self.edit(names.end..stop, lines.join("\n"))]
    }
}

/// Where a cell in quotation marks that begins at `at` ends, behind the last one, and whether there is one.
fn end_of_quoted(bytes: &[u8], at: usize) -> (usize, bool) {
    let mut at = at + 1;
    while at < bytes.len() {
        if bytes[at] == b'"' {
            if bytes.get(at + 1) != Some(&b'"') {
                return (at + 1, true);
            }
            at += 1;
        }
        at += 1;
    }
    (bytes.len(), false)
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

    fn read(text: &str) -> TableText {
        TableText::read(text.to_owned(), Delimiter::Comma)
    }

    fn cells(table: &TableText) -> Vec<Vec<String>> {
        (0..table.height()).map(|row| table.row(row)).collect()
    }

    /// The text of a file after an edit, as the document of its tab has it.
    fn after(text: &str, edits: &[TextEdit]) -> String {
        let mut document = horizon_text::TextDocument::from_text(text);
        assert!(document.apply_edits(edits), "{edits:?}");
        document.text()
    }

    fn cell(row: usize, column: usize, text: &str) -> CellEdit {
        CellEdit { row, column, text: text.to_owned() }
    }

    #[test]
    fn cells_in_quotation_marks_hold_delimiters_marks_and_line_breaks() {
        let table = read("a,\"b,c\",\"say \"\"hi\"\"\"\r\n1,\"two\nlines\",\n");
        assert_eq!(cells(&table), [row(&["a", "b,c", "say \"hi\""]), row(&["1", "two\nlines", ""])]);
        // A mark that is never closed, and text behind one that is.
        assert_eq!(cells(&read("a,\"b\n1,2")), [row(&["a", "b\n1,2"])]);
        assert_eq!(cells(&read("\"a\"b,c")), [row(&["ab", "c"])]);
    }

    #[test]
    fn tabs_and_the_byte_order_mark() {
        let table = TableText::read("\u{feff}a\tb\n1\t2".to_owned(), Delimiter::Tab);
        assert_eq!(cells(&table), [row(&["a", "b"]), row(&["1", "2"])]);
        assert_eq!(Delimiter::for_path("x/Data.CSV"), Some(Delimiter::Comma));
        assert_eq!(Delimiter::for_path("a.tsv"), Some(Delimiter::Tab));
        assert_eq!(Delimiter::for_path("a.txt"), None);
    }

    /// The table was written anew for each edit, so all quotation marks and blank lines nobody touched were gone.
    #[test]
    fn an_edit_changes_its_cell_and_nothing_else() {
        let text = "name,\"what\"\n\"Ada\",  x\n\nBo\n";
        let table = read(text);
        assert_eq!(after(text, &table.set_cells(&[cell(1, 1, "y")])), "name,\"what\"\n\"Ada\",y\n\nBo\n");
        // One that had quotation marks keeps them, one that needs them gets them.
        assert_eq!(after(text, &table.set_cells(&[cell(1, 0, "Eve")])), "name,\"what\"\n\"Eve\",  x\n\nBo\n");
        assert_eq!(after(text, &table.set_cells(&[cell(1, 1, "a,\"b\"")])), "name,\"what\"\n\"Ada\",\"a,\"\"b\"\"\"\n\nBo\n");
        // A row that is too short gets as many cells as it takes, and several edits of a row go together.
        assert_eq!(after(text, &table.set_cells(&[cell(3, 1, "2"), cell(3, 0, "B")])), "name,\"what\"\n\"Ada\",  x\n\nB,2\n");
        assert_eq!(after("a,b,c\n1\n", &read("a,b,c\n1\n").set_cells(&[cell(1, 2, "3")])), "a,b,c\n1,,3\n");
    }

    #[test]
    fn rows_come_and_go_with_and_without_a_line_break_at_the_end() {
        for end in ["", "\n"] {
            let text = format!("a,b\n1,2\n3,4\n5,6{end}");
            let table = read(&text);
            assert_eq!(cells(&read(&after(&text, &table.insert_row(1))))[1], row(&["", ""]));
            let longer = read(&after(&text, &table.insert_row(4)));
            assert_eq!((longer.height(), longer.row(4)), (5, row(&["", ""])));
            assert_eq!(after(&text, &table.delete_rows(&[3])), format!("a,b\n1,2\n3,4{end}"));
            assert_eq!(after(&text, &table.delete_rows(&[3, 1])), format!("a,b\n3,4{end}"));
            assert_eq!(after(&text, &table.delete_rows(&[1, 2])), format!("a,b\n5,6{end}"));
        }
        assert_eq!(read(&after("a\n1", &read("a\n1").insert_row(2))).height(), 3);
    }

    #[test]
    fn columns_come_and_go() {
        let text = "a,b\n1,2\n3\n";
        let table = read(text);
        assert_eq!(after(text, &table.insert_column(0)), ",a,b\n,1,2\n,3\n");
        assert_eq!(after(text, &table.insert_column(1)), "a,,b\n1,,2\n3,\n");
        assert_eq!(after(text, &table.insert_column(2)), "a,b,\n1,2,\n3\n");
        assert_eq!(after(text, &table.delete_column(0)), "b\n2\n\n");
        assert_eq!(after(text, &table.delete_column(1)), "a\n1\n3\n");
        assert_eq!(read("a\n1\n").delete_column(0), []);
    }

    #[test]
    fn another_order_moves_whole_rows() {
        let text = "n,s\n10,\"b\"\n9,a\n100,c";
        let table = read(text);
        assert_eq!(after(text, &table.reorder(&[1, 0, 2])), "n,s\n9,a\n10,\"b\"\n100,c");
        assert_eq!(table.reorder(&[0, 1, 2]), [], "it is in that order already");
        assert_eq!(table.reorder(&[1, 0]), [], "a filter hides a row");
    }

    #[test]
    fn a_column_of_numbers_is_one() {
        let table = read("n,s,e\n10,1,\n-9.5,x,\n,3,\n");
        assert_eq!([0, 1, 2].map(|column| table.is_numeric(column)), [true, false, false]);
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
