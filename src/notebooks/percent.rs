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

use std::collections::HashSet;

use super::model::{CellKind, Notebook, NotebookCell};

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

/// The notebook as text, with the outputs of the code cells when `outputs` is set. A line ends with `\n` in it, as in
/// the editor, whatever the notebook has.
#[must_use]
pub fn render(notebook: &Notebook, outputs: bool) -> Rendered {
    let mut lines: Vec<String> = Vec::new();
    let mut starts = Vec::with_capacity(notebook.cells.len());
    for cell in &notebook.cells {
        starts.push(lines.len());
        render_cell(cell, outputs, &mut lines);
    }
    Rendered { text: text_of_lines(&lines), starts }
}

fn text_of_lines(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    if !lines.is_empty() {
        text.push('\n');
    }
    text
}

fn render_cell(cell: &NotebookCell, outputs: bool, lines: &mut Vec<String>) {
    lines.push(marker_line(cell));
    let source = cell.source.replace("\r\n", "\n").replace('\r', "\n");
    lines.extend(source.split('\n').map(|line| match cell.kind {
        CellKind::Code => line.to_owned(),
        CellKind::Markdown | CellKind::Raw if line.is_empty() => "#".to_owned(),
        CellKind::Markdown | CellKind::Raw => format!("# {line}"),
    }));
    if outputs {
        lines.extend(output_lines(cell));
    }
    lines.push(String::new());
}

/// The lines below the source of a cell that show its outputs.
fn output_lines(cell: &NotebookCell) -> Vec<String> {
    if cell.kind != CellKind::Code || cell.outputs_hidden() {
        return Vec::new();
    }
    let text = cell.output_text();
    if text.trim().is_empty() {
        return Vec::new();
    }
    let all: Vec<&str> = text.trim_end().split('\n').collect();
    // What was written over itself, such as a progress bar, stands as it was at the end.
    let at_the_end = |line: &&str| line.trim_end_matches('\r').rsplit('\r').next().unwrap_or_default().to_owned();
    let mut lines: Vec<String> =
        all.iter().take(MAX_OUTPUT_LINES).map(at_the_end).map(|line| format!("{OUTPUT_MARK}{line}")).collect();
    if all.len() > MAX_OUTPUT_LINES {
        lines.push(format!("{OUTPUT_MARK}... {} more lines", all.len() - MAX_OUTPUT_LINES));
    }
    lines
}

fn marker_line(cell: &NotebookCell) -> String {
    let kind = match cell.kind {
        CellKind::Code => "",
        CellKind::Markdown => " [markdown]",
        CellKind::Raw => " [raw]",
    };
    format!("{MARKER}{kind} {}", cell.id)
}

/// What the text has from one marker to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block<'a> {
    kind: CellKind,
    id: String,
    lines: Vec<&'a str>,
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

fn blocks(text: &str) -> Vec<Block<'_>> {
    let mut blocks: Vec<Block<'_>> = Vec::new();
    let mut preamble: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some((kind, id)) = parse_marker(line) {
            blocks.push(Block { kind, id, lines: Vec::new() });
        } else if let Some(last) = blocks.last_mut() {
            last.lines.push(line);
        } else {
            preamble.push(line);
        }
    }
    if preamble.iter().any(|line| !line.trim().is_empty()) {
        blocks.insert(0, Block { kind: CellKind::Code, id: String::new(), lines: preamble });
    }
    blocks
}

/// The source that `block` holds. `cell` is what its id belonged to so far.
fn source_in(block: &Block<'_>, cell: Option<&NotebookCell>) -> String {
    let is_output = |line: &str| line.starts_with(OUTPUT_MARK) || line == "#>";
    let mut lines = block.lines.clone();
    let shown = cell.map(output_lines).unwrap_or_default();
    let place = (!shown.is_empty()).then(|| lines.windows(shown.len()).rposition(|lines| lines == shown)).flatten();
    if let Some(place) = place {
        lines.drain(place..place + shown.len());
    } else {
        // Somebody wrote in the outputs. Lines that look like them, but were in the source before, stay.
        lines.retain(|line| !is_output(line) || cell.is_some_and(|cell| cell.source.lines().any(|had| had == *line)));
    }
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let source = match block.kind {
        CellKind::Code => lines.join("\n"),
        CellKind::Markdown | CellKind::Raw => {
            let bare = |line: &&'_ str| line.strip_prefix("# ").or_else(|| line.strip_prefix('#')).unwrap_or(line).to_owned();
            lines.iter().map(bare).collect::<Vec<_>>().join("\n")
        }
    };
    // A source with the line ends of Windows keeps them.
    let windows = cell.is_some_and(|cell| cell.source.contains("\r\n") && !cell.source.replace("\r\n", "").contains('\n'));
    if windows { source.replace('\n', "\r\n") } else { source }
}

/// Puts the text back into `notebook`: cells keep what they had (outputs, run count, metadata)
/// where their marker's id is found, with the new source and kind; the rest are new or gone.
/// A cell whose lines are those that [`render`] made of it stays as it is, whatever they look like.
/// Returns whether the notebook changed.
pub fn apply(notebook: &mut Notebook, text: &str) -> bool {
    let blocks = blocks(text);
    let count = notebook.cells.len();
    let mut old: Vec<Option<NotebookCell>> = std::mem::take(&mut notebook.cells).into_iter().map(Some).collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut cells = Vec::with_capacity(blocks.len());
    // Which of the old cells each one was.
    let mut came_from = Vec::with_capacity(blocks.len());
    let mut changed = false;
    let mut at = 0;
    while let Some(block) = blocks.get(at) {
        at += 1;
        let place = old.iter().position(|cell| cell.as_ref().is_some_and(|cell| !block.id.is_empty() && cell.id == block.id));
        let cell = if let Some((place, mut cell)) = place.and_then(|place| Some((place, old[place].take()?))) {
            came_from.push(place);
            let mut own = Vec::new();
            render_cell(&cell, true, &mut own);
            let own = text_of_lines(&own);
            let own = self::blocks(&own);
            if blocks[at - 1..].starts_with(&own) {
                // A line in it may look like a marker.
                at += own.len() - 1;
            } else {
                // The one that its lines had, before somebody wrote in them.
                let was = source_in(&own[0], Some(&cell));
                let source = source_in(block, Some(&cell));
                if own.len() > 1 || source != was {
                    changed |= cell.source != source;
                    cell.source = source;
                }
                if cell.kind != block.kind {
                    changed = true;
                    cell.kind = block.kind;
                    if block.kind != CellKind::Code {
                        cell.clear_outputs();
                    }
                }
            }
            cell
        } else {
            changed = true;
            let mut cell = NotebookCell::with_source(block.kind, source_in(block, None));
            if !block.id.is_empty() && !used.contains(&block.id) {
                cell.id.clone_from(&block.id);
            }
            cell
        };
        used.insert(cell.id.clone());
        cells.push(cell);
    }
    notebook.cells = cells;
    changed || came_from.len() != count || !came_from.is_sorted()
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
