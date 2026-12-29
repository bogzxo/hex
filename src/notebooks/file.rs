//! A notebook read from and written to the JSON of its `.ipynb` file (C# `NotebookFile`). A notebook that came out of a
//! file goes back into it with only the bytes changed that somebody changed, see [`super::json`]. A new one is written
//! the way Jupyter does it: keys sorted, one space of indent, text as a list of its lines, a new line at the end. Read
//! in whatever shape nbformat allows (a string or a list of lines for any text).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value};

use super::json::{Entry, Form, after_space, changed, elements, inner_indent, members, with_entries};
use super::model::{CellKind, InFile, Notebook, NotebookCell, new_id, text_of};

/// Why a file is not a notebook Hex reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotebookError {
    #[error("not valid JSON: {0}")]
    Json(String),
    #[error("a notebook must be a JSON object")]
    NotAnObject,
    #[error(
        "nbformat {0} isn't supported. Open and save the notebook in Jupyter to convert it to nbformat 4"
    )]
    TooOld(i64),
    #[error("its cells are not a list of cells")]
    NoCells,
}

/// The files of Windows begin with it now and then. It is no part of the JSON.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// Where the object of `file` begins.
fn start(file: &str) -> usize {
    let mark = if file.starts_with(BYTE_ORDER_MARK) { BYTE_ORDER_MARK.len_utf8() } else { 0 };
    after_space(file.as_bytes(), mark)
}

/// A notebook out of its file's text; an empty one for an empty file.
///
/// # Errors
/// [`NotebookError`] for text that is not a notebook.
pub fn read(json: &str) -> Result<Notebook, NotebookError> {
    let start = start(json);
    if start == json.len() {
        return Ok(Notebook::empty());
    }
    let parsed: Value =
        serde_json::from_str(&json[start..]).map_err(|error| NotebookError::Json(error.to_string()))?;
    let Value::Object(top) = parsed else {
        return Err(NotebookError::NotAnObject);
    };

    let mut notebook = Notebook {
        format: top.get("nbformat").and_then(Value::as_i64).unwrap_or(4),
        format_minor: top
            .get("nbformat_minor")
            .and_then(Value::as_i64)
            .unwrap_or(5),
        metadata: top
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        ..Notebook::default()
    };
    if notebook.format < 4 {
        return Err(NotebookError::TooOld(notebook.format));
    }
    let file: Arc<str> = json.into();
    if let Some(cells) = top.get("cells") {
        let cells: Vec<&Map<String, Value>> = cells
            .as_array()
            .and_then(|cells| cells.iter().map(Value::as_object).collect())
            .ok_or(NotebookError::NoCells)?;
        let places = cells_in(json, start);
        let mut ids = HashSet::new();
        for (cell, place) in cells.into_iter().zip(places) {
            let mut cell = read_cell(cell);
            // Some tools copy a cell with its id. A run has to find its own.
            if !ids.insert(cell.id.clone()) {
                cell.id = new_id();
            }
            cell.in_file = InFile::new(&file, place);
            notebook.cells.push(cell);
        }
    }
    for (name, value) in top {
        if !matches!(
            name.as_str(),
            "cells" | "metadata" | "nbformat" | "nbformat_minor"
        ) {
            notebook.rest.insert(name, value);
        }
    }
    notebook.in_file = InFile::new(&file, 0..json.len());
    Ok(notebook)
}

/// Where each cell stands in `file`, whose object begins at `start`.
fn cells_in(file: &str, start: usize) -> Vec<std::ops::Range<usize>> {
    // Of two entries with one name, the last one counts.
    let Some(cells) = members(&file[start..]).into_iter().rfind(|member| member.key == "cells") else {
        return Vec::new();
    };
    let from = start + cells.value.start;
    elements(&file[from..start + cells.value.end]).into_iter().map(|at| from + at.start..from + at.end).collect()
}

fn read_cell(cell: &Map<String, Value>) -> NotebookCell {
    let mut read = NotebookCell {
        kind: CellKind::from_name(
            cell.get("cell_type")
                .and_then(Value::as_str)
                .unwrap_or("code"),
        ),
        source: cell.get("source").map(text_of).unwrap_or_default(),
        metadata: cell
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        ..NotebookCell::default()
    };
    read.id = match cell.get("id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => new_id(),
    };
    read.execution_count = cell.get("execution_count").and_then(Value::as_i64);
    if let Some(outputs) = cell.get("outputs").and_then(Value::as_array) {
        read.outputs = outputs
            .iter()
            .filter(|o| o.is_object())
            .map(joined)
            .collect();
    }
    for (name, value) in cell {
        if !matches!(
            name.as_str(),
            "cell_type" | "source" | "metadata" | "id" | "execution_count" | "outputs"
        ) {
            read.rest.insert(name.clone(), value.clone());
        }
    }
    read
}

/// Whether what is under a type of data is JSON of its own rather than text.
fn is_json(mime: &str) -> bool {
    mime == "application/json" || mime.ends_with("+json")
}

/// Whether text of a type is written as a list of its lines (the base64 of a picture is not).
fn is_lined(mime: &str) -> bool {
    mime.starts_with("text/") || matches!(mime, "image/svg+xml" | "application/javascript")
}

/// An output with its text as one string each (the stream's text, the data's); a traceback's
/// lines stay a list.
fn joined(output: &Value) -> Value {
    let mut joined = output.clone();
    if let Some(text) = joined.get_mut("text") {
        let whole = text.is_array().then(|| text_of(text));
        if let Some(whole) = whole {
            *text = Value::String(whole);
        }
    }
    if let Some(data) = joined.get_mut("data").and_then(Value::as_object_mut) {
        for (mime, value) in data.iter_mut() {
            let whole = (value.is_array() && !is_json(mime)).then(|| text_of(value));
            if let Some(whole) = whole {
                *value = Value::String(whole);
            }
        }
    }
    joined
}

/// Text as a list of its lines, each with its new line on the end but the last, as nbformat
/// writes it.
#[must_use]
pub fn lines(text: &str) -> Value {
    Value::Array(
        text.split_inclusive('\n')
            .map(|line| Value::String(line.to_owned()))
            .collect(),
    )
}

/// An output as it is written, its text as lists of lines.
fn lined(output: &Value) -> Value {
    let mut lined = output.clone();
    if let Some(Value::String(text)) = lined.get("text").cloned() {
        lined["text"] = lines(&text);
    }
    if let Some(data) = lined.get_mut("data").and_then(Value::as_object_mut) {
        for (mime, value) in data.iter_mut() {
            let replacement = match &*value {
                Value::String(said) if is_lined(mime) => Some(lines(said)),
                _ => None,
            };
            if let Some(replacement) = replacement {
                *value = replacement;
            }
        }
    }
    lined
}

fn write_cell(cell: &NotebookCell, minor: i64) -> Value {
    let mut written = Map::new();
    written.insert(
        "cell_type".to_owned(),
        Value::String(cell.kind.name().to_owned()),
    );
    written.insert("metadata".to_owned(), Value::Object(cell.metadata.clone()));
    written.insert("source".to_owned(), lines(&cell.source));
    // Ids came in with 4.5, a notebook older than that has none and gets none.
    if minor >= 5 {
        written.insert("id".to_owned(), Value::String(cell.id.clone()));
    }
    if cell.kind == CellKind::Code {
        written.insert(
            "execution_count".to_owned(),
            cell.execution_count.map_or(Value::Null, Value::from),
        );
        written.insert(
            "outputs".to_owned(),
            Value::Array(cell.outputs.iter().map(lined).collect()),
        );
    }
    for (name, value) in &cell.rest {
        written.insert(name.clone(), value.clone());
    }
    Value::Object(written)
}

/// The notebook's file text. One that was read from a file differs from it only where it was changed.
#[must_use]
pub fn write(notebook: &Notebook) -> String {
    if let Some((file, place)) = notebook.in_file.get() {
        return write_into(notebook, file, &file[place.clone()]);
    }
    let mut top = Map::new();
    let cells = notebook.cells.iter().map(|cell| write_cell(cell, notebook.format_minor)).collect();
    top.insert("cells".to_owned(), Value::Array(cells));
    top.insert(
        "metadata".to_owned(),
        Value::Object(notebook.metadata.clone()),
    );
    top.insert("nbformat".to_owned(), Value::from(notebook.format));
    top.insert(
        "nbformat_minor".to_owned(),
        Value::from(notebook.format_minor),
    );
    for (name, value) in &notebook.rest {
        top.insert(name.clone(), value.clone());
    }
    let mut text = Form::default().write(&Value::Object(top), "");
    text.push('\n');
    text
}

/// `notebook` in the text it was read from. `file` is what its cells know as their file.
fn write_into(notebook: &Notebook, file: &Arc<str>, text: &str) -> String {
    let start = start(text);
    let object = &text[start..];
    let object = &object[..object.trim_end().len()];
    let form = Form::of(object);
    let members = members(object);
    let inner = inner_indent(object, members.first().map(|first| first.whole.start), "", &form);
    let had_cells = members.iter().rposition(|member| member.key == "cells");
    let mut entries: Vec<Entry> = Vec::with_capacity(members.len());
    for (at, member) in members.iter().enumerate() {
        let value = &object[member.value.clone()];
        let now = if Some(at) == had_cells {
            write_cells(notebook, file, start + member.value.start, value, &inner, &form)
        } else if member.key == "metadata" {
            // The rest at the top is never changed by Hex.
            let was: Value = serde_json::from_str(value).unwrap_or_default();
            if was.as_object().map_or(notebook.metadata.is_empty(), |was| *was == notebook.metadata) {
                value.to_owned()
            } else {
                changed(value, &was, &Value::Object(notebook.metadata.clone()), &inner, &form)
            }
        } else {
            value.to_owned()
        };
        entries.push(Entry { was: Some(at), text: format!("{}{now}", &object[member.whole.start..member.value.start]) });
    }
    let mut add = |name: &str, value: &Value| {
        entries.push(Entry { was: None, text: form.entry(name, value, &inner) });
    };
    if had_cells.is_none() && !notebook.cells.is_empty() {
        add("cells", &Value::Array(notebook.cells.iter().map(|cell| write_cell(cell, notebook.format_minor)).collect()));
    }
    if !notebook.metadata.is_empty() && !members.iter().any(|member| member.key == "metadata") {
        add("metadata", &Value::Object(notebook.metadata.clone()));
    }
    let spots: Vec<_> = members.iter().map(|member| member.whole.clone()).collect();
    format!("{}{}{}", &text[..start], with_entries(object, &spots, &entries, "", &form), &text[start + object.len()..])
}

/// The list of the cells, `list` in the file from `at` on.
fn write_cells(notebook: &Notebook, file: &Arc<str>, at: usize, list: &str, indent: &str, form: &Form) -> String {
    let spots = elements(list);
    // Each place is taken once. A copy of a cell is a new one.
    let mut free: HashMap<usize, usize> = spots.iter().enumerate().map(|(index, spot)| (at + spot.start, index)).collect();
    let inner = inner_indent(list, spots.first().map(|first| first.start), indent, form);
    let entries: Vec<Entry> = notebook
        .cells
        .iter()
        .map(|cell| {
            let place = cell.in_file.get().filter(|(of, _)| Arc::ptr_eq(of, file)).map(|(_, place)| place);
            match place.and_then(|place| Some((free.remove(&place.start)?, place))) {
                Some((was, place)) => {
                    Entry { was: Some(was), text: cell_into(cell, &file[place.clone()], notebook.format_minor, &inner, form) }
                }
                None => Entry { was: None, text: form.write(&write_cell(cell, notebook.format_minor), &inner) },
            }
        })
        .collect();
    with_entries(list, &spots, &entries, indent, form)
}

/// `cell` in the `text` it was read from.
fn cell_into(cell: &NotebookCell, text: &str, minor: i64, indent: &str, form: &Form) -> String {
    let Ok(was @ Value::Object(_)) = serde_json::from_str::<Value>(text) else {
        return form.write(&write_cell(cell, minor), indent);
    };
    let Value::Object(old) = &was else { return text.to_owned() };
    let before = read_cell(old);
    let mut now = old.clone();
    let mut set = |name: &str, value: Value| {
        now.insert(name.to_owned(), value);
    };
    if before.kind != cell.kind {
        set("cell_type", Value::String(cell.kind.name().to_owned()));
    }
    if before.source != cell.source {
        let whole = old.get("source").is_some_and(Value::is_string);
        set("source", if whole { Value::String(cell.source.clone()) } else { lines(&cell.source) });
    }
    if before.metadata != cell.metadata {
        set("metadata", Value::Object(cell.metadata.clone()));
    }
    let became_code = before.kind != cell.kind && cell.kind == CellKind::Code;
    if before.execution_count != cell.execution_count || became_code {
        set("execution_count", cell.execution_count.map_or(Value::Null, Value::from));
    }
    if before.outputs != cell.outputs || became_code {
        let had: Vec<&Value> =
            old.get("outputs").and_then(Value::as_array).into_iter().flatten().filter(|output| output.is_object()).collect();
        let same = |output: &Value| before.outputs.iter().position(|before| before == output);
        let outputs = cell.outputs.iter().map(|output| same(output).map_or_else(|| lined(output), |at| had[at].clone()));
        set("outputs", Value::Array(outputs.collect()));
    }
    if before.kind != cell.kind && cell.kind != CellKind::Code {
        now.remove("outputs");
        now.remove("execution_count");
    }
    changed(text, &was, &Value::Object(now), indent, form)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SAMPLE: &str = r##"{
 "cells": [
  {
   "cell_type": "markdown",
   "id": "aaaaaaaa",
   "metadata": {},
   "source": [
    "# Title\n",
    "text"
   ]
  },
  {
   "cell_type": "code",
   "execution_count": 2,
   "id": "bbbbbbbb",
   "metadata": {"tags": ["x"]},
   "outputs": [
    {
     "name": "stdout",
     "output_type": "stream",
     "text": [
      "hi\n",
      "there\n"
     ]
    },
    {
     "data": {
      "image/png": "iVBORw0KGgo=",
      "text/plain": [
       "<Figure>"
      ]
     },
     "execution_count": 2,
     "metadata": {},
     "output_type": "execute_result"
    }
   ],
   "source": [
    "print('hi')\n",
    "1+1"
   ],
   "extra_key": 7
  }
 ],
 "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}},
 "nbformat": 4,
 "nbformat_minor": 5,
 "unknown_top": {"a": 1}
}"##;

    #[test]
    fn reads_cells_outputs_and_keeps_the_rest() {
        let nb = read(SAMPLE).expect("reads");
        assert_eq!(nb.cells.len(), 2);
        assert_eq!(nb.cells[0].kind, CellKind::Markdown);
        assert_eq!(nb.cells[0].source, "# Title\ntext");
        assert_eq!(nb.cells[1].execution_count, Some(2));
        assert_eq!(nb.cells[1].source, "print('hi')\n1+1");
        assert_eq!(nb.cells[1].outputs[0]["text"], "hi\nthere\n");
        assert_eq!(nb.cells[1].outputs[1]["data"]["text/plain"], "<Figure>");
        assert_eq!(nb.cells[1].rest["extra_key"], 7);
        assert_eq!(nb.rest["unknown_top"], json!({"a": 1}));
        assert_eq!(nb.kernel_name(), Some("python3"));
        assert_eq!(nb.cells[1].id, "bbbbbbbb");
    }

    #[test]
    fn writing_what_was_read_reads_back_the_same() {
        // Without the file it came from, as a new one.
        let nb = Notebook { in_file: InFile::default(), ..read(SAMPLE).expect("reads") };
        let text = write(&nb);
        assert!(text.ends_with("}\n"));
        let again = read(&text).expect("reads again");
        assert_eq!(again, nb);
        // One space of indent and the keys in order, as Jupyter writes them.
        assert!(text.starts_with("{\n \"cells\": [\n  {\n   \"cell_type\": \"markdown\","));
        assert!(text.contains("\"text\": [\n      \"hi\\n\",\n      \"there\\n\"\n     ]"));
        // The picture's base64 is one string, not lines.
        assert!(text.contains("\"image/png\": \"iVBORw0KGgo=\""));
        assert_eq!(write(&again), text);
    }

    #[test]
    fn an_empty_file_is_one_empty_code_cell() {
        let nb = read("  \n").expect("empty");
        assert_eq!(nb.cells.len(), 1);
        assert_eq!(nb.cells[0].kind, CellKind::Code);
    }

    #[test]
    fn old_and_broken_files_are_refused() {
        assert_eq!(read("{\"nbformat\": 3}"), Err(NotebookError::TooOld(3)));
        assert_eq!(read("[1]"), Err(NotebookError::NotAnObject));
        assert!(matches!(read("{"), Err(NotebookError::Json(_))));
    }

    #[test]
    fn a_notebook_older_than_4_5_gets_no_cell_ids() {
        let mut nb = Notebook::empty();
        nb.format_minor = 4;
        assert!(!write(&nb).contains("\"id\""));
        nb.format_minor = 5;
        assert!(write(&nb).contains("\"id\""));
    }

    #[test]
    fn lines_keep_their_new_lines_but_the_last() {
        assert_eq!(lines("a\nb\n"), json!(["a\n", "b\n"]));
        assert_eq!(lines("a\nb"), json!(["a\n", "b"]));
        assert_eq!(lines(""), json!([]));
    }
}
