//! A Jupyter notebook in memory (C# `Hex.Core.Notebooks.Notebook`, `NotebookCell`): its cells, their
//! outputs as nbformat has them, and the cell operations of the Notebook menu (add, delete, move,
//! change the kind, clear outputs). Whatever else the file had (metadata, attachments, anything
//! newer) is kept as it was, so a notebook opened and saved by Hex only changes where it was
//! changed. [`super::file`] reads and writes the JSON.

use std::ops::Range;
use std::sync::Arc;

use serde_json::{Map, Value, json};

/// Where something stands in the text of the file that it was read from, or nowhere yet. The text is shared by all the
/// cells of a notebook. Two cells that say the same are equal wherever they stand.
#[derive(Debug, Clone, Default)]
pub struct InFile(Option<(Arc<str>, Range<usize>)>);

impl InFile {
    #[must_use]
    pub fn new(file: &Arc<str>, place: Range<usize>) -> Self {
        Self(Some((file.clone(), place)))
    }

    /// The text of the whole file and the place in it.
    #[must_use]
    pub const fn get(&self) -> Option<&(Arc<str>, Range<usize>)> {
        self.0.as_ref()
    }
}

impl PartialEq for InFile {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// What a cell is: code run by the kernel, markdown shown written out, or raw text left as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellKind {
    #[default]
    Code,
    Markdown,
    Raw,
}

impl CellKind {
    /// The `cell_type` nbformat names it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Markdown => "markdown",
            Self::Raw => "raw",
        }
    }

    /// The kind nbformat's `cell_type` names; code for anything else.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "markdown" => Self::Markdown,
            "raw" => Self::Raw,
            _ => Self::Code,
        }
    }
}

/// One cell: its source and, for code, what running it came to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotebookCell {
    pub kind: CellKind,
    pub source: String,
    pub id: String,
    /// Each an nbformat output (`output_type` and the rest), multi line text as one string.
    pub outputs: Vec<Value>,
    /// Which run of the kernel it was, `None` for never run.
    pub execution_count: Option<i64>,
    pub metadata: Map<String, Value>,
    /// Everything else the cell had in the file, written back as it came.
    pub rest: Map<String, Value>,
    pub in_file: InFile,
}

impl NotebookCell {
    /// A new empty cell of `kind` with an id of its own.
    #[must_use]
    pub fn new(kind: CellKind) -> Self {
        Self {
            kind,
            id: new_id(),
            ..Self::default()
        }
    }

    /// A new cell of `kind` with `source`.
    #[must_use]
    pub fn with_source(kind: CellKind, source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            ..Self::new(kind)
        }
    }

    /// Whether the cell's source is shown (`metadata.jupyter.source_hidden`, as Jupyter folds it).
    #[must_use]
    pub fn source_hidden(&self) -> bool {
        self.metadata
            .get("jupyter")
            .and_then(|j| j.get("source_hidden"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Whether the cell's outputs are folded (`metadata.collapsed` or `jupyter.outputs_hidden`).
    #[must_use]
    pub fn outputs_hidden(&self) -> bool {
        self.metadata
            .get("collapsed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || self
                .metadata
                .get("jupyter")
                .and_then(|j| j.get("outputs_hidden"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
    }

    /// Folds or unfolds the source.
    pub fn set_source_hidden(&mut self, hidden: bool) {
        set_jupyter_flag(&mut self.metadata, "source_hidden", hidden);
    }

    /// Folds or unfolds the outputs.
    pub fn set_outputs_hidden(&mut self, hidden: bool) {
        self.metadata.remove("collapsed");
        set_jupyter_flag(&mut self.metadata, "outputs_hidden", hidden);
    }

    /// Takes the outputs and the run count away. Returns whether there was anything.
    pub fn clear_outputs(&mut self) -> bool {
        let had = !self.outputs.is_empty() || self.execution_count.is_some();
        self.outputs.clear();
        self.execution_count = None;
        had
    }

    /// All the text of the outputs that is text (streams, results, errors), for Copy Output.
    #[must_use]
    pub fn output_text(&self) -> String {
        let mut text = String::new();
        for output in &self.outputs {
            let piece = match output.get("output_type").and_then(Value::as_str) {
                Some("stream") => output
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                Some("execute_result" | "display_data") => output
                    .get("data")
                    .and_then(|d| d.get("text/plain"))
                    .map(text_of)
                    .unwrap_or_default(),
                Some("error") => {
                    let traceback = output
                        .get("traceback")
                        .and_then(Value::as_array)
                        .map(|lines| {
                            lines
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default();
                    if traceback.is_empty() {
                        format!(
                            "{}: {}",
                            output
                                .get("ename")
                                .and_then(Value::as_str)
                                .unwrap_or("Error"),
                            output
                                .get("evalue")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                        )
                    } else {
                        traceback
                    }
                }
                _ => String::new(),
            };
            if !piece.is_empty() {
                text.push_str(&piece);
                if !piece.ends_with('\n') {
                    text.push('\n');
                }
            }
        }
        text
    }
}

fn set_jupyter_flag(metadata: &mut Map<String, Value>, key: &str, on: bool) {
    let jupyter = metadata
        .entry("jupyter".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(object) = jupyter.as_object_mut() {
        if on {
            object.insert(key.to_owned(), Value::Bool(true));
        } else {
            object.remove(key);
        }
        if object.is_empty() {
            metadata.remove("jupyter");
        }
    }
}

/// nbformat text as one string: a string, or a list of lines.
#[must_use]
pub fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(lines) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// A new cell id, eight letters and numbers the way Jupyter makes them.
#[must_use]
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    // A cheap mix, the ids only have to differ inside a notebook.
    let mut mixed = nanos ^ sequence.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    mixed ^= mixed >> 29;
    mixed = mixed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed ^= mixed >> 32;
    format!("{:08x}", mixed as u32)
}

/// A Jupyter notebook (nbformat 4).
#[derive(Debug, Clone, PartialEq)]
pub struct Notebook {
    pub cells: Vec<NotebookCell>,
    pub metadata: Map<String, Value>,
    pub format: i64,
    pub format_minor: i64,
    /// Everything else the file had at the top, written back as it came.
    pub rest: Map<String, Value>,
    pub in_file: InFile,
}

impl Default for Notebook {
    fn default() -> Self {
        Self {
            cells: Vec::new(),
            metadata: Map::new(),
            format: 4,
            format_minor: 5,
            rest: Map::new(),
            in_file: InFile::default(),
        }
    }
}

impl Notebook {
    /// An empty notebook with one empty code cell, what a new `.ipynb` starts as.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            cells: vec![NotebookCell::new(CellKind::Code)],
            ..Self::default()
        }
    }

    /// The kernel the notebook says it was made with, by name.
    #[must_use]
    pub fn kernel_name(&self) -> Option<&str> {
        self.metadata
            .get("kernelspec")
            .and_then(|k| k.get("name"))
            .and_then(Value::as_str)
    }

    /// The language its code is in: what it says of its language or kernel, python when nothing.
    #[must_use]
    pub fn language(&self) -> &str {
        self.metadata
            .get("language_info")
            .and_then(|l| l.get("name"))
            .and_then(Value::as_str)
            .or_else(|| {
                self.metadata
                    .get("kernelspec")
                    .and_then(|k| k.get("language"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("python")
    }

    /// Writes the kernel into the metadata the way Jupyter does once a kernel is picked.
    pub fn use_kernel(&mut self, name: &str, display_name: &str, language: &str) {
        self.metadata.insert(
            "kernelspec".to_owned(),
            json!({ "display_name": display_name, "language": language, "name": name }),
        );
    }

    /// Adds a cell of `kind` at `index` (at the end when it is past it). Returns where it is.
    pub fn insert_cell(&mut self, index: usize, kind: CellKind) -> usize {
        let at = index.min(self.cells.len());
        self.cells.insert(at, NotebookCell::new(kind));
        at
    }

    /// Adds a cell above or below `index`. Returns where the new one is.
    pub fn add_cell(&mut self, index: usize, kind: CellKind, below: bool) -> usize {
        if self.cells.is_empty() {
            return self.insert_cell(0, kind);
        }
        let index = index.min(self.cells.len() - 1);
        self.insert_cell(if below { index + 1 } else { index }, kind)
    }

    /// Deletes cell `index`. A notebook is never left with no cell: the last one is emptied.
    /// Returns the index that is selected after.
    pub fn delete_cell(&mut self, index: usize) -> usize {
        if index >= self.cells.len() {
            return index.min(self.cells.len().saturating_sub(1));
        }
        if self.cells.len() == 1 {
            self.cells[0] = NotebookCell::new(CellKind::Code);
            return 0;
        }
        self.cells.remove(index);
        index.min(self.cells.len() - 1)
    }

    /// Moves cell `index` up (`-1`) or down (`1`). Returns its new index, `None` when it cannot.
    pub fn move_cell(&mut self, index: usize, delta: isize) -> Option<usize> {
        let to = index.checked_add_signed(delta)?;
        if index >= self.cells.len() || to >= self.cells.len() {
            return None;
        }
        self.cells.swap(index, to);
        Some(to)
    }

    /// Changes the kind of cell `index`. Outputs and the run count go when it stops being code.
    /// Returns whether it changed.
    pub fn change_kind(&mut self, index: usize, kind: CellKind) -> bool {
        let Some(cell) = self.cells.get_mut(index) else {
            return false;
        };
        if cell.kind == kind {
            return false;
        }
        cell.kind = kind;
        if kind != CellKind::Code {
            cell.clear_outputs();
        }
        true
    }

    /// Clears the outputs of the cells at `indices`. Returns how many had any.
    pub fn clear_outputs(&mut self, indices: impl IntoIterator<Item = usize>) -> usize {
        let mut count = 0;
        for index in indices {
            if let Some(cell) = self.cells.get_mut(index) {
                if cell.clear_outputs() {
                    count += 1;
                }
            }
        }
        count
    }

    /// The indices of the code cells in `range` of cells, the ones Run All, Run Above and Run
    /// Below run.
    #[must_use]
    pub fn code_cells_in(&self, range: std::ops::Range<usize>) -> Vec<usize> {
        range
            .filter(|index| {
                self.cells
                    .get(*index)
                    .is_some_and(|c| c.kind == CellKind::Code)
            })
            .collect()
    }

    /// The index of the cell with `id`.
    #[must_use]
    pub fn position_of(&self, id: &str) -> Option<usize> {
        self.cells.iter().position(|cell| cell.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notebook(sources: &[&str]) -> Notebook {
        Notebook {
            cells: sources
                .iter()
                .map(|s| NotebookCell::with_source(CellKind::Code, *s))
                .collect(),
            ..Notebook::default()
        }
    }

    fn sources(notebook: &Notebook) -> Vec<&str> {
        notebook.cells.iter().map(|c| c.source.as_str()).collect()
    }

    #[test]
    fn ids_are_eight_hex_and_differ() {
        let (a, b) = (new_id(), new_id());
        assert_eq!(a.len(), 8);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn add_delete_and_move_keep_the_cells_in_order() {
        let mut nb = notebook(&["a", "b", "c"]);
        assert_eq!(nb.add_cell(0, CellKind::Markdown, true), 1);
        assert_eq!(nb.cells[1].kind, CellKind::Markdown);
        assert_eq!(nb.add_cell(0, CellKind::Code, false), 0);
        nb.cells[0].source = "new".into();
        assert_eq!(sources(&nb), ["new", "a", "", "b", "c"]);
        assert_eq!(nb.move_cell(0, 1), Some(1));
        assert_eq!(sources(&nb), ["a", "new", "", "b", "c"]);
        assert_eq!(nb.move_cell(0, -1), None);
        assert_eq!(nb.move_cell(4, 1), None);
        assert_eq!(nb.delete_cell(4), 3);
        assert_eq!(nb.delete_cell(0), 0);
        assert_eq!(sources(&nb), ["new", "", "b"]);
    }

    #[test]
    fn the_last_cell_is_emptied_not_removed() {
        let mut nb = notebook(&["only"]);
        nb.cells[0].execution_count = Some(3);
        assert_eq!(nb.delete_cell(0), 0);
        assert_eq!(nb.cells.len(), 1);
        assert_eq!(nb.cells[0].source, "");
        assert_eq!(nb.cells[0].execution_count, None);
    }

    #[test]
    fn changing_to_markdown_drops_outputs() {
        let mut nb = notebook(&["1+1"]);
        nb.cells[0]
            .outputs
            .push(json!({"output_type": "stream", "name": "stdout", "text": "2\n"}));
        nb.cells[0].execution_count = Some(1);
        assert!(nb.change_kind(0, CellKind::Markdown));
        assert!(nb.cells[0].outputs.is_empty() && nb.cells[0].execution_count.is_none());
        assert!(!nb.change_kind(0, CellKind::Markdown));
        assert!(!nb.change_kind(9, CellKind::Raw));
    }

    #[test]
    fn code_cells_in_skips_markdown() {
        let mut nb = notebook(&["a", "b", "c"]);
        nb.cells[1].kind = CellKind::Markdown;
        assert_eq!(nb.code_cells_in(0..3), [0, 2]);
        assert_eq!(nb.code_cells_in(1..3), [2]);
    }

    #[test]
    fn folding_writes_and_removes_the_jupyter_flags() {
        let mut cell = NotebookCell::new(CellKind::Code);
        assert!(!cell.source_hidden() && !cell.outputs_hidden());
        cell.set_source_hidden(true);
        cell.set_outputs_hidden(true);
        assert!(cell.source_hidden() && cell.outputs_hidden());
        cell.set_source_hidden(false);
        cell.set_outputs_hidden(false);
        assert!(cell.metadata.is_empty());
    }

    #[test]
    fn output_text_joins_streams_results_and_errors() {
        let mut cell = NotebookCell::new(CellKind::Code);
        cell.outputs = vec![
            json!({"output_type": "stream", "name": "stdout", "text": "hi\n"}),
            json!({"output_type": "execute_result", "data": {"text/plain": "3"}}),
            json!({"output_type": "error", "ename": "ValueError", "evalue": "bad", "traceback": []}),
        ];
        assert_eq!(cell.output_text(), "hi\n3\nValueError: bad\n");
    }

    #[test]
    fn language_and_kernel_come_from_the_metadata() {
        let mut nb = Notebook::empty();
        assert_eq!(nb.language(), "python");
        assert_eq!(nb.kernel_name(), None);
        nb.use_kernel("rust", "Rust", "rust");
        assert_eq!(nb.kernel_name(), Some("rust"));
        assert_eq!(nb.language(), "rust");
    }
}
