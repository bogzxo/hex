//! A notebook read from and written to the JSON of its `.ipynb` file (C# `NotebookFile`). Written
//! the way Jupyter writes it (keys sorted, one space of indent, text as a list of its lines, a new
//! line at the end), so a notebook saved from Hex and from Jupyter come out the same and a diff of
//! one only shows what changed. Read in whatever shape nbformat allows (a string or a list of
//! lines for any text).

use serde::Serialize;
use serde_json::{Map, Value, ser::PrettyFormatter};

use super::model::{CellKind, Notebook, NotebookCell, new_id, text_of};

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
}

/// A notebook out of its file's text; an empty one for an empty file.
///
/// # Errors
/// [`NotebookError`] for text that is not a notebook.
pub fn read(json: &str) -> Result<Notebook, NotebookError> {
    if json.trim().is_empty() {
        return Ok(Notebook::empty());
    }
    let parsed: Value =
        serde_json::from_str(json).map_err(|error| NotebookError::Json(error.to_string()))?;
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
    for (name, value) in &top {
        if !matches!(
            name.as_str(),
            "cells" | "metadata" | "nbformat" | "nbformat_minor"
        ) {
            notebook.rest.insert(name.clone(), value.clone());
        }
    }
    if let Some(cells) = top.get("cells").and_then(Value::as_array) {
        notebook.cells = cells
            .iter()
            .filter_map(Value::as_object)
            .map(read_cell)
            .collect();
    }
    Ok(notebook)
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

/// `value` with every object's keys in order, as Python's `json.dumps(sort_keys=True)` has them.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// The notebook's file text, the way Jupyter writes it.
#[must_use]
pub fn write(notebook: &Notebook) -> String {
    let mut top = Map::new();
    top.insert(
        "cells".to_owned(),
        Value::Array(
            notebook
                .cells
                .iter()
                .map(|cell| write_cell(cell, notebook.format_minor))
                .collect(),
        ),
    );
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

    // Whatever order the maps keep, the file has the keys sorted.
    let mut buffer = Vec::new();
    let formatter = PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    if sorted(Value::Object(top))
        .serialize(&mut serializer)
        .is_err()
    {
        return String::new();
    }
    let mut text = String::from_utf8(buffer).unwrap_or_default();
    text.push('\n');
    text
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
        let nb = read(SAMPLE).expect("reads");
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
