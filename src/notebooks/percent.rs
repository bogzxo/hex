//! A notebook as text for the editor (the "percent" format of Jupytext, the same one VS Code and
//! Spyder know): every cell starts with a `# %%` marker line, markdown cells are comments, and the
//! outputs of a code cell follow it as `#> ` lines that are ignored when the text is read back.
//!
//! ```text
//! # %% [markdown] 3f2a
//! # # Heading
//! # Some *text*.
//!
//! # %% 9c1d
//! print("hi")
//! #> hi
//! ```
//!
//! The marker's id ties a cell in the text to the cell in the notebook, so editing the text keeps
//! the outputs, run count and metadata of the cells that are still there; a marker without a known
//! id is a new cell, and a cell without a marker is deleted.

use super::model::{CellKind, Notebook, NotebookCell, new_id};

/// The start of a cell.
pub const MARKER: &str = "# %%";
/// The start of a line of output.
pub const OUTPUT_MARK: &str = "#> ";
/// Longest output shown in the text, in lines; the rest is said to be cut.
pub const MAX_OUTPUT_LINES: usize = 200;

/// The text of a notebook and where each cell starts in it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rendered {
    pub text: String,
    /// The 0-based line of each cell's marker, in cell order.
    pub starts: Vec<usize>,
}

impl Rendered {
    /// The index of the cell the 0-based `line` is in.
    #[must_use]
    pub fn cell_at(&self, line: usize) -> Option<usize> {
        self.starts.iter().rposition(|start| *start <= line)
    }
}

/// The notebook as text, with the outputs of the code cells when `outputs` is set.
#[must_use]
pub fn render(notebook: &Notebook, outputs: bool) -> Rendered {
    let mut lines: Vec<String> = Vec::new();
    let mut starts = Vec::with_capacity(notebook.cells.len());
    for cell in &notebook.cells {
        starts.push(lines.len());
        lines.push(marker_line(cell));
        for line in cell.source.split('\n') {
            lines.push(match cell.kind {
                CellKind::Code => line.to_owned(),
                CellKind::Markdown | CellKind::Raw if line.is_empty() => "#".to_owned(),
                CellKind::Markdown | CellKind::Raw => format!("# {line}"),
            });
        }
        if outputs && cell.kind == CellKind::Code && !cell.outputs_hidden() {
            let text = cell.output_text();
            let shown: Vec<&str> = text.trim_end().split('\n').collect();
            if !text.trim().is_empty() {
                for line in shown.iter().take(MAX_OUTPUT_LINES) {
                    lines.push(format!("{OUTPUT_MARK}{}", line.trim_end_matches('\r')));
                }
                if shown.len() > MAX_OUTPUT_LINES {
                    lines.push(format!(
                        "{OUTPUT_MARK}... {} more lines",
                        shown.len() - MAX_OUTPUT_LINES
                    ));
                }
            }
        }
        lines.push(String::new());
    }
    let mut text = lines.join("\n");
    if !lines.is_empty() {
        text.push('\n');
    }
    Rendered { text, starts }
}

fn marker_line(cell: &NotebookCell) -> String {
    let kind = match cell.kind {
        CellKind::Code => "",
        CellKind::Markdown => " [markdown]",
        CellKind::Raw => " [raw]",
    };
    format!("{MARKER}{kind} {}", cell.id)
}

/// One cell as the text has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Parsed {
    kind: CellKind,
    id: String,
    source: String,
}

fn parse_marker(line: &str) -> Option<(CellKind, String)> {
    let rest = line.strip_prefix(MARKER)?;
    // `# %%%` and `# %%x` are comments, not markers.
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut kind = CellKind::Code;
    let mut id = String::new();
    for word in rest.split_whitespace() {
        match word {
            "[markdown]" => kind = CellKind::Markdown,
            "[raw]" => kind = CellKind::Raw,
            "[code]" => kind = CellKind::Code,
            other if id.is_empty() && !other.starts_with('[') => id = other.to_owned(),
            _ => {}
        }
    }
    Some((kind, id))
}

fn parse(text: &str) -> Vec<Parsed> {
    let mut cells: Vec<(CellKind, String, Vec<&str>)> = Vec::new();
    let mut preamble: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some((kind, id)) = parse_marker(line) {
            cells.push((kind, id, Vec::new()));
        } else if let Some(last) = cells.last_mut() {
            last.2.push(line);
        } else {
            preamble.push(line);
        }
    }
    let mut out = Vec::new();
    if preamble.iter().any(|line| !line.trim().is_empty()) {
        cells.insert(0, (CellKind::Code, String::new(), preamble));
    }
    for (kind, id, mut lines) in cells {
        lines.retain(|line| !line.starts_with(OUTPUT_MARK) && *line != "#>");
        if lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        let source = match kind {
            CellKind::Code => lines.join("\n"),
            CellKind::Markdown | CellKind::Raw => lines
                .iter()
                .map(|line| {
                    line.strip_prefix("# ")
                        .or_else(|| line.strip_prefix('#'))
                        .unwrap_or(line)
                })
                .collect::<Vec<_>>()
                .join("\n"),
        };
        out.push(Parsed { kind, id, source });
    }
    out
}

/// Puts the text back into `notebook`: cells keep what they had (outputs, run count, metadata)
/// where their marker's id is found, with the new source and kind; the rest are new or gone.
/// Returns whether the notebook changed.
pub fn apply(notebook: &mut Notebook, text: &str) -> bool {
    let parsed = parse(text);
    let mut old: Vec<Option<NotebookCell>> = std::mem::take(&mut notebook.cells)
        .into_iter()
        .map(Some)
        .collect();
    let before: Vec<NotebookCell> = old.iter().flatten().cloned().collect();
    let mut used: Vec<String> = Vec::new();
    let mut cells = Vec::with_capacity(parsed.len());
    for item in parsed {
        let found = if item.id.is_empty() || used.contains(&item.id) {
            None
        } else {
            old.iter_mut()
                .find(|cell| cell.as_ref().is_some_and(|cell| cell.id == item.id))
                .and_then(Option::take)
        };
        let mut cell = found.unwrap_or_else(|| {
            let mut cell = NotebookCell::new(item.kind);
            if !item.id.is_empty() && !used.contains(&item.id) {
                cell.id = item.id.clone();
            }
            cell
        });
        if cell.id.is_empty() || used.contains(&cell.id) {
            cell.id = new_id();
        }
        if cell.kind != item.kind {
            cell.kind = item.kind;
            if item.kind != CellKind::Code {
                cell.outputs.clear();
                cell.execution_count = None;
            }
        }
        cell.source = item.source;
        used.push(cell.id.clone());
        cells.push(cell);
    }
    let changed = cells != before;
    notebook.cells = cells;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Notebook {
        let mut nb = Notebook::empty();
        nb.cells = vec![
            NotebookCell::with_source(CellKind::Markdown, "# Title\n\ntext"),
            NotebookCell::with_source(CellKind::Code, "print(1)\n"),
        ];
        nb.cells[0].id = "m1".into();
        nb.cells[1].id = "c1".into();
        nb.cells[1].execution_count = Some(3);
        nb.cells[1].outputs =
            vec![json!({"output_type": "stream", "name": "stdout", "text": "1\n"})];
        nb
    }

    #[test]
    fn rendering_shows_markers_comments_and_outputs() {
        let rendered = render(&sample(), true);
        assert_eq!(
            rendered.text,
            "# %% [markdown] m1\n# # Title\n#\n# text\n\n# %% c1\nprint(1)\n\n#> 1\n\n"
        );
        assert_eq!(rendered.starts, vec![0, 5]);
        assert_eq!(rendered.cell_at(3), Some(0));
        assert_eq!(rendered.cell_at(7), Some(1));
        assert!(!render(&sample(), false).text.contains("#> "));
    }

    #[test]
    fn reading_back_what_was_rendered_changes_nothing() {
        let mut nb = sample();
        let text = render(&nb, true).text;
        assert!(!apply(&mut nb, &text));
        assert_eq!(nb, sample());
    }

    #[test]
    fn edited_cells_keep_their_outputs_and_new_ones_get_ids() {
        let mut nb = sample();
        let text = "# %% [markdown] m1\n# Title\n\n# %% c1\nprint(2)\n#> stale\n\n# %%\nx = 1\n";
        assert!(apply(&mut nb, text));
        assert_eq!(nb.cells.len(), 3);
        assert_eq!(nb.cells[0].source, "Title");
        assert_eq!(nb.cells[1].source, "print(2)");
        assert_eq!(nb.cells[1].execution_count, Some(3));
        assert_eq!(nb.cells[1].outputs.len(), 1);
        assert_eq!(nb.cells[2].source, "x = 1");
        assert!(!nb.cells[2].id.is_empty());
        assert_ne!(nb.cells[2].id, nb.cells[1].id);
    }

    #[test]
    fn a_cell_without_a_marker_is_deleted_and_a_changed_kind_drops_outputs() {
        let mut nb = sample();
        assert!(apply(&mut nb, "# %% [markdown] c1\n# was code\n"));
        assert_eq!(nb.cells.len(), 1);
        assert_eq!(nb.cells[0].kind, CellKind::Markdown);
        assert!(nb.cells[0].outputs.is_empty());
        assert_eq!(nb.cells[0].source, "was code");
    }

    #[test]
    fn text_before_the_first_marker_is_a_code_cell() {
        let mut nb = Notebook::default();
        assert!(apply(&mut nb, "import os\n\n# %% [raw]\n# raw text\n"));
        assert_eq!(nb.cells.len(), 2);
        assert_eq!(nb.cells[0].source, "import os");
        assert_eq!(nb.cells[1].kind, CellKind::Raw);
        assert!(!apply(&mut Notebook::default(), "\n\n"));
    }

    #[test]
    fn duplicated_markers_do_not_share_an_id() {
        let mut nb = sample();
        apply(&mut nb, "# %% c1\na\n\n# %% c1\nb\n");
        assert_ne!(nb.cells[0].id, nb.cells[1].id);
        assert_eq!(nb.cells[0].id, "c1");
    }
}
