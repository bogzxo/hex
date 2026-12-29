//! A notebook that Hex saves differs from its file only where somebody changed it.

use serde_json::{Value, json};

use super::file::{read, write};
use super::model::{CellKind, Notebook};
use super::percent::{apply, render};

/// Two steps of indent, the keys in their own order and no line break at the end, as Colab saves.
const COLAB: &str = r##"{
  "nbformat": 4,
  "nbformat_minor": 0,
  "metadata": {
    "colab": {
      "provenance": [],
      "gpuType": "T4"
    },
    "kernelspec": {
      "name": "python3",
      "display_name": "Python 3"
    }
  },
  "cells": [
    {
      "cell_type": "markdown",
      "source": [
        "# Größe\n",
        "text"
      ],
      "metadata": {
        "id": "xYz12"
      }
    },
    {
      "cell_type": "code",
      "source": [
        "a = 1\n",
        "a"
      ],
      "metadata": {
        "id": "q1",
        "outputId": "77",
        "colab": {
          "height": 34
        }
      },
      "execution_count": 1,
      "outputs": [
        {
          "output_type": "execute_result",
          "data": {
            "text/plain": [
              "1"
            ]
          },
          "metadata": {},
          "execution_count": 1
        }
      ]
    },
    {
      "cell_type": "code",
      "source": [],
      "metadata": {},
      "execution_count": null,
      "outputs": []
    }
  ]
}"##;

/// All on one line, letters outside of ASCII escaped and sources as a string, as `json.dump` writes it.
const ONE_LINE: &str = r##"{"cells": [{"cell_type": "markdown", "metadata": {}, "source": "# Gr\u00f6\u00dfe \ud83d\ude42"}, {"cell_type": "code", "execution_count": 7, "metadata": {"tags": []}, "outputs": [], "source": "a = 1\na"}], "metadata": {}, "nbformat": 4, "nbformat_minor": 4}"##;

/// As a person or a small script writes it: fields nobody knows, a number that no `f64` holds, two cells of one id,
/// an escape that isn't needed.
const ODD: &str = r##"{ "nbformat":4,"nbformat_minor":5,
	"cells":[
		{"id":"same","cell_type":"code","source":["a\n","b"],"outputs":[],"metadata":{},"execution_count":null,"later":{"z":1,"a":12345678901234567890123}},

		{ "id":"same", "cell_type":"code", "source":["\u003cb\u003e\n", "http:\/\/x"], "outputs":[{"output_type":"future","x":1e5}], "metadata":{}, "execution_count":null },
		{"id":"c","cell_type":"sql","source":"select 1","metadata":{"b":1,"a":2}}
	],
	"metadata":{"zebra":1.0,"ape":[ ]}, "extra" : [1,2 , 3]
}

"##;

fn with_crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

/// Every form of a file that the tests go through.
fn files() -> Vec<(&'static str, String)> {
    let mut new = Notebook::empty();
    new.cells[0].source = "a = 1\n".to_owned();
    new.add_cell(0, CellKind::Markdown, true);
    vec![
        ("Colab's", COLAB.to_owned()),
        ("one line", ONE_LINE.to_owned()),
        ("odd", ODD.to_owned()),
        ("Colab's with CRLF", with_crlf(COLAB)),
        ("odd with CRLF", with_crlf(ODD)),
        ("odd with a byte order mark", format!("\u{feff}{ODD}")),
        ("a new one of Hex", write(&new)),
    ]
}

/// The lines of `after` that `before` doesn't have in that place, with what is the same at both ends taken off.
fn differing<'a>(before: &str, after: &'a str) -> Vec<&'a str> {
    let (before, after): (Vec<&str>, Vec<&str>) = (before.split('\n').collect(), after.split('\n').collect());
    let least = before.len().min(after.len());
    let front = (0..least).take_while(|&at| before[at] == after[at]).count();
    let back = (1..=least - front).take_while(|&at| before[before.len() - at] == after[after.len() - at]).count();
    after[front..after.len() - back].to_vec()
}

fn value(text: &str) -> Value {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|error| panic!("{error} in\n{text}"))
}

#[test]
fn a_notebook_nobody_changed_is_saved_with_the_same_bytes() {
    for (name, file) in files() {
        let notebook = read(&file).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(write(&notebook), file, "{name}");
    }
}

#[test]
fn looking_at_the_text_of_a_notebook_changes_nothing() {
    for (name, file) in files() {
        let mut notebook = read(&file).expect(name);
        let text = render(&notebook, true).text;
        assert!(!apply(&mut notebook, &text), "{name}");
        assert_eq!(write(&notebook), file, "{name}");
    }
}

#[test]
fn a_changed_line_changes_that_line_of_the_file() {
    for (name, file, was, now) in [
        ("Colab's", COLAB.to_owned(), r#"        "a = 1\n","#, r#"        "a = 2\n","#),
        ("CRLF", with_crlf(COLAB), "        \"a = 1\\n\",\r", "        \"a = 2\\n\",\r"),
    ] {
        let mut notebook = read(&file).expect(name);
        let text = render(&notebook, true).text.replace("a = 1", "a = 2");
        assert!(apply(&mut notebook, &text), "{name}");
        let saved = write(&notebook);
        assert_eq!(differing(&file, &saved), [now], "{name}");
        assert_eq!(saved, file.replacen(was, now, 1), "{name}");
    }
}

#[test]
fn a_changed_source_keeps_the_form_that_its_file_has() {
    let mut notebook = read(ONE_LINE).expect("reads");
    notebook.cells[0].source = "# Höhe 🙂".to_owned();
    assert_eq!(write(&notebook), ONE_LINE.replace(r"# Gr\u00f6\u00dfe \ud83d\ude42", r"# H\u00f6he \ud83d\ude42"));

    // The line that stayed keeps its escapes, the ones that aren't needed too.
    let mut notebook = read(ODD).expect("reads");
    notebook.cells[1].source = "<b>\nhttps://x".to_owned();
    assert_eq!(write(&notebook), ODD.replace(r"http:\/\/x", "https://x"));

    // A cell of a kind that Hex doesn't know keeps it.
    let mut notebook = read(ODD).expect("reads");
    notebook.cells[2].source = "select 2".to_owned();
    assert_eq!(write(&notebook), ODD.replace("select 1", "select 2"));
}

#[test]
fn a_run_changes_the_count_and_the_outputs_of_its_cell() {
    let mut notebook = read(COLAB).expect("reads");
    let cell = &mut notebook.cells[2];
    cell.execution_count = Some(2);
    cell.outputs = vec![json!({"name": "stdout", "output_type": "stream", "text": "one\ntwo\n"})];
    let saved = write(&notebook);
    assert_eq!(
        differing(COLAB, &saved).join("\n"),
        r##"      "execution_count": 2,
      "outputs": [
        {
          "name": "stdout",
          "output_type": "stream",
          "text": [
            "one\n",
            "two\n"
          ]
        }
      ]"##
    );
    let again = read(&saved).expect("reads again");
    assert_eq!((again.cells[2].execution_count, &again.cells[2].outputs), (Some(2), &notebook.cells[2].outputs));

    // Another line of a stream adds that line.
    notebook.cells[2].outputs[0]["text"] = json!("one\ntwo\nthree\n");
    assert_eq!(differing(&saved, &write(&notebook)), ["            \"two\\n\",", "            \"three\\n\""]);

    notebook.cells[2].clear_outputs();
    assert_eq!(write(&notebook), COLAB);
}

#[test]
fn cells_that_are_added_moved_and_deleted_leave_the_others_as_they_were() {
    let mut notebook = read(COLAB).expect("reads");
    assert_eq!(notebook.move_cell(0, 1), Some(1));
    let moved = write(&notebook);
    let mut wanted = value(COLAB);
    wanted["cells"].as_array_mut().expect("cells").swap(0, 1);
    assert_eq!(value(&moved), wanted);
    let sorted = |text: &str| {
        let mut lines: Vec<String> = text.split('\n').map(|line| line.trim_end_matches(',').to_owned()).collect();
        lines.sort();
        lines
    };
    assert_eq!(sorted(&moved), sorted(COLAB), "each line is there as it was");
    assert_eq!(notebook.move_cell(1, -1), Some(0));
    assert_eq!(write(&notebook), COLAB);

    let at = notebook.add_cell(0, CellKind::Code, true);
    notebook.cells[at].source = "new".to_owned();
    let added = write(&notebook);
    let new = differing(COLAB, &added);
    assert!(new.iter().any(|line| line.trim() == r#""new""#) && new.len() < 13, "{new:#?}");
    assert!(!added.contains(&notebook.cells[at].id), "a notebook older than 4.5 has no ids");
    assert_eq!(notebook.delete_cell(at), at);
    assert_eq!(write(&notebook), COLAB);

    let mut fewer = read(COLAB).expect("reads");
    fewer.delete_cell(2);
    let mut wanted = value(COLAB);
    wanted["cells"].as_array_mut().expect("cells").remove(2);
    assert_eq!(value(&write(&fewer)), wanted);
    assert!(differing(COLAB, &write(&fewer)).is_empty(), "lines only went away");
}

#[test]
fn every_cell_can_be_taken_out_and_put_in() {
    for (name, file) in files() {
        let whole = read(&file).expect(name);
        for at in 0..whole.cells.len() {
            let mut notebook = whole.clone();
            let cell = notebook.cells.remove(at);
            let less = write(&notebook);
            assert_eq!(value(&less)["cells"].as_array().map(Vec::len), Some(whole.cells.len() - 1), "{name}, {at}");
            notebook.cells.insert(at, cell);
            assert_eq!(write(&notebook), file, "{name}, {at}");
        }
        let mut empty = whole.clone();
        empty.cells.clear();
        assert_eq!(value(&write(&empty))["cells"], json!([]), "{name}");
        empty.add_cell(0, CellKind::Markdown, true);
        assert_eq!(value(&write(&empty))["cells"][0]["cell_type"], "markdown", "{name}");
    }
}

#[test]
fn folding_an_output_adds_its_flag_and_unfolding_takes_it_away() {
    for (name, file) in files() {
        let mut notebook = read(&file).expect(name);
        let last = notebook.cells.len() - 1;
        notebook.cells[last].set_outputs_hidden(true);
        let hidden = write(&notebook);
        assert_eq!(value(&hidden)["cells"][last]["metadata"]["jupyter"], json!({"outputs_hidden": true}), "{name}");
        notebook.cells[last].set_outputs_hidden(false);
        assert_eq!(write(&notebook), file, "{name}");
    }
}

#[test]
fn a_cell_that_changes_its_kind_has_what_that_kind_needs() {
    let mut notebook = read(COLAB).expect("reads");
    notebook.change_kind(0, CellKind::Code);
    notebook.change_kind(1, CellKind::Markdown);
    let saved = value(&write(&notebook));
    assert_eq!(saved["cells"][0]["outputs"], json!([]));
    assert_eq!(saved["cells"][0]["execution_count"], Value::Null);
    assert_eq!(saved["cells"][0]["metadata"]["id"], "xYz12");
    assert_eq!(saved["cells"][1].get("outputs"), None);
    assert_eq!(saved["cells"][1].get("execution_count"), None);
}

#[test]
fn two_cells_of_one_id_stay_two_cells() {
    let mut notebook = read(ODD).expect("reads");
    assert_ne!(notebook.cells[0].id, notebook.cells[1].id, "a run has to find its cell");
    let text = render(&notebook, true).text.replace("http:", "https:");
    assert!(apply(&mut notebook, &text));
    assert_eq!(write(&notebook), ODD.replace(r"http:\/\/x", "https://x"));
}

#[test]
fn a_file_whose_cells_are_none_is_refused() {
    for odd in [r#"{"nbformat": 4, "cells": [1]}"#, r#"{"nbformat": 4, "cells": {}}"#] {
        let refused = read(odd).expect_err("saving would lose them").to_string();
        assert!(refused.contains("cell"), "{refused}");
    }
}

fn one_cell(source: &str, output: &str) -> Notebook {
    let output = json!({"output_type": "stream", "name": "stderr", "text": output});
    let cell = json!({"cell_type": "code", "id": "a", "metadata": {}, "execution_count": 1, "outputs": [output], "source": source});
    let file = json!({"cells": [cell], "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    read(&file.to_string()).expect("reads")
}

/// The tab of the editor knows only `\n`.
fn in_the_editor(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[test]
fn a_progress_bar_does_not_become_code() {
    let mut notebook = one_cell("run()", "\r 10%|#\r 20%|##\r100%|####\ndone\n");
    let text = render(&notebook, true).text;
    assert_eq!(in_the_editor(&text), text, "the editor shows what was put there");
    assert!(text.contains("\n#> 100%|####\n#> done\n"), "the bar as it stood at the end:\n{text}");
    assert!(!apply(&mut notebook, &text));
    assert_eq!(notebook.cells[0].source, "run()");
}

#[test]
fn lines_of_a_cell_that_look_like_something_else_stay_in_it() {
    // An R example with its results, a marker inside of a cell, and line ends of Windows.
    for source in ["x\n#> [1] 2\ny", "x\n#> [1] 2", "a\n# %% part\nb", "a\n# %%\n", "a\r\nb\r\n", "\n\na\n\n", "a\rb"] {
        let mut notebook = one_cell(source, "out\n");
        notebook.insert_cell(1, CellKind::Code);
        let text = in_the_editor(&render(&notebook, true).text);
        assert!(!apply(&mut notebook, &text), "{source:?}");

        // Somebody writes in the cell below.
        let edited = format!("{}\nnew = 1\n", text.trim_end());
        assert!(apply(&mut notebook, &edited), "{source:?}");
        assert_eq!((notebook.cells.len(), notebook.cells[0].source.as_str()), (2, source));
        assert_eq!(notebook.cells[1].source, "new = 1", "{source:?}");
    }

    // Somebody writes in the cell itself.
    let mut notebook = one_cell("x\n#> [1] 2\ny", "out\n");
    let text = render(&notebook, true).text.replace("\ny\n", "\nz\n");
    assert!(apply(&mut notebook, &text));
    assert_eq!(notebook.cells[0].source, "x\n#> [1] 2\nz");
    let mut notebook = one_cell("a\r\nb", "out\n");
    let text = render(&notebook, true).text.replace("\nb\n", "\nc\n");
    assert!(apply(&mut notebook, &text));
    assert_eq!(notebook.cells[0].source, "a\r\nc");
}
