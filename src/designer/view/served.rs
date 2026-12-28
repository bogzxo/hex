//! The designer with the language server itself: what somebody does to a layout is in its code afterwards, written the
//! way a layout is written, and the engine shows it.
//!
//! The server is the `hidl` that was built into the same target folder. Without it there is nothing to test here, which
//! is said.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::json;

use horizon_core::Color;
use horizon_ui::board::BoardEvent;
use horizon_ui::details::DetailsEvent;

use super::*;
use crate::designer::inspector::Editor;
use crate::designer::catalog::PALETTE;
use crate::designer::preview::LivePreview;
use crate::designer::wire::WireError;

const URI: &str = "file:///tmp/designer/hud.layout.hor";

struct Served {
    view: Designer,
    server: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    version: i64,
    told: String,
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

impl Served {
    fn new(text: &str) -> Self {
        let mut server = horizon_tooling::process::hidden(crate::app::session_tests::built("hidl"));
        let server = server
            .args(["lsp", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut server = server.spawn().unwrap();
        let (input, output) = (
            server.stdin.take().unwrap(),
            BufReader::new(server.stdout.take().unwrap()),
        );
        let mut view = Designer::open(text, None, Trust::Trusted);
        view.set_service_available(true);
        let mut served = Self {
            view,
            server,
            input,
            output,
            version: 1,
            told: text.to_owned(),
        };
        served.ask(json!({ "id": 7, "method": "initialize", "params": { "rootUri": null, "capabilities": {} } }));
        served.send(json!({ "method": "initialized", "params": {} }));
        let document = json!({ "uri": URI, "languageId": "hidl", "version": 1, "text": text });
        served.send(
            json!({ "method": "textDocument/didOpen", "params": { "textDocument": document } }),
        );
        served.settle();
        served
    }

    fn send(&mut self, mut message: Value) {
        message["jsonrpc"] = json!("2.0");
        let text = message.to_string();
        write!(self.input, "Content-Length: {}\r\n\r\n{text}", text.len()).unwrap();
        self.input.flush().unwrap();
    }

    /// Sends a request with the id 7 and waits for its answer.
    fn ask(&mut self, message: Value) -> Value {
        self.send(message);
        loop {
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert!(
                    self.output.read_line(&mut line).unwrap() > 0,
                    "the server ended"
                );
                match line.trim_end().split_once(": ") {
                    Some((name, value)) if name == "Content-Length" => {
                        length = value.parse().unwrap()
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            let mut body = vec![0; length];
            self.output.read_exact(&mut body).unwrap();
            let answer: Value = serde_json::from_slice(&body).unwrap();
            if answer["id"] == 7 {
                return answer;
            }
        }
    }

    /// Answers what the view asks until it asks for nothing more.
    fn settle(&mut self) {
        for _ in 0..200 {
            // As if nothing had been done for a second
            let before = Instant::now() - Duration::from_secs(1);
            self.view.revision_seen = (self.view.session.code_revision(), before);
            let requests = self.view.take_service_requests();
            if requests.is_empty() {
                // What follows comes at once, however long the server took.
                if let Some(step) = &mut self.view.step {
                    step.at = Instant::now();
                }
                return;
            }
            for request in requests {
                let params = request.params(URI, Some(self.version)).unwrap();
                let answer =
                    self.ask(json!({ "id": 7, "method": request.method(), "params": params }));
                let reply = match answer.get("error") {
                    Some(error) => {
                        let code = error["code"].as_i64().unwrap_or(0);
                        Err(WireError::from_remote(
                            code,
                            error["message"].as_str().unwrap_or(""),
                            error.get("data"),
                        ))
                    }
                    None => Ok(answer["result"].clone()),
                };
                self.view.accept_service_reply(&request, reply, false);
                self.tell();
            }
        }
        panic!("the designer never rests");
    }

    /// Tells the server of the code the designer has now.
    fn tell(&mut self) {
        if self.told != self.view.session.text() {
            self.told = self.view.session.text().to_owned();
            self.version += 1;
            let document = json!({ "uri": URI, "version": self.version });
            let changes = json!([{ "text": self.told }]);
            let params = json!({ "textDocument": document, "contentChanges": changes });
            self.send(json!({ "method": "textDocument/didChange", "params": params }));
        }
    }

    fn select(&mut self, name: &str) {
        self.view.session.select(Some(name));
        assert_eq!(self.view.session.selection(), [name]);
    }

    fn text(&self) -> &str {
        self.view.session.text()
    }

    /// Types into the field of a value as somebody does, letter by letter, and goes on with something else.
    fn type_into(&mut self, owner: &str, key: &str, typed: &str) {
        self.select(owner);
        let letters = typed.char_indices().map(|(at, letter)| at + letter.len_utf8());
        for end in letters {
            self.view.page_says(DetailsEvent::Typed(key.to_owned(), typed[..end].to_owned()));
        }
        self.view.page_says(DetailsEvent::Left(key.to_owned()));
        assert!(self.view.notice().is_none_or(|notice| !notice.is_error), "{:?}", self.view.notice());
        self.settle();
    }

    /// Chooses a word for a value.
    fn choose(&mut self, owner: &str, key: &str, word: &str) {
        self.select(owner);
        let part = self.view.session.primary().unwrap();
        let now = self.view.now(part, key);
        let Editor::Choice(words) = self.view.editor_of(part, key, &now) else {
            panic!("{key} is no choice");
        };
        let (names, _) = self.view.names_of(part, key, &words, &now);
        let at = names.iter().position(|name| name == word).unwrap_or_else(|| panic!("{word} is none of {names:?}"));
        self.view.page_says(DetailsEvent::Chose(key.to_owned(), at));
        self.settle();
    }
}

#[test]
fn values_are_written_the_way_a_layout_is_written() {
    let mut hud = Served::new("layout\nstack hud {\n    label coins { text: \"COINS\" },\n}\n");
    hud.choose("hud", "anchor", "top_left");
    hud.choose("hud", "direction", "horizontal");
    hud.type_into("hud", "padding", "8, 4, 8, 4");
    hud.type_into("coins", "size", "120, 24");
    let gold = Color::from_hex("#ffd24a").unwrap();
    hud.view.page_says(DetailsEvent::Colored("color".to_owned(), gold));
    hud.view.page_says(DetailsEvent::Picked("color".to_owned()));
    hud.settle();
    hud.type_into("coins", "text", "GOLD");
    hud.view.page_says(DetailsEvent::Switched("bold".to_owned(), true));
    hud.settle();
    assert_eq!(
        hud.text(),
        "layout\nstack hud {\n    anchor: top_left,\n    direction: horizontal,\n    padding: (8, 4, 8, 4),\n    \
         label coins { text: \"GOLD\", size: 120x24, color: 0xffd24a, bold: true },\n}\n"
    );
    LivePreview::build(hud.text(), None, (0.0, 0.0)).unwrap();
}

#[test]
fn steps_that_come_faster_than_the_server_are_all_made_and_are_one_step_back() {
    let start = "layout\npanel page {\n    label a { pos: (10, 20) },\n}\n";
    let mut page = Served::new(start);
    page.select("a");
    for _ in 0..5 {
        page.view.board_did(BoardEvent::Moved { ids: vec!["a".to_owned()], by: Vec2::new(1.0, 0.0) });
    }
    page.settle();
    assert_eq!(page.text(), start.replace("(10, 20)", "(15, 20)"));
    page.view.undo();
    assert_eq!(page.text(), start);
}

#[test]
fn a_slider_and_a_color_change_the_layout_while_they_are_dragged_and_are_one_step_back_each() {
    let start = "layout\nstack hud {\n    label a { text: \"A\", text_scale: 0.1, color: 0xff0000 },\n}\n";
    let mut page = Served::new(start);
    page.select("a");
    for number in [0.3, 0.5, 0.2] {
        page.view.page_says(DetailsEvent::Number("text_scale".to_owned(), number));
        page.settle();
        assert_eq!(page.text(), start.replace("0.1", &number.to_string()));
    }
    let scaled = page.text().to_owned();
    for (color, written) in [(Color::rgb8(0x12, 0xab, 0x34), "0x12ab34"), (Color::rgb8(0x65, 0x43, 0x21), "0x654321")] {
        page.view.page_says(DetailsEvent::Colored("color".to_owned(), color));
        page.settle();
        assert_eq!(page.text(), scaled.replace("0xff0000", written));
    }
    page.view.page_says(DetailsEvent::Picked("color".to_owned()));

    page.view.undo();
    assert_eq!(page.text(), scaled);
    page.view.undo();
    assert_eq!(page.text(), start);
}

/// A text with a value in it is code, which counts when it is complete. Below it stands what it comes to.
#[test]
fn a_text_with_a_value_is_written_as_code_and_says_what_it_comes_to() {
    let start = "layout\n@preview { scene.Hero.coins: 7 }\nstack hud {\n    label coins { text: $\"COINS {scene.Hero.coins}\" },\n}\n";
    let mut page = Served::new(start);
    page.select("coins");
    let says = format!("{:?}", page.view.page());
    assert!(says.contains("Result") && says.contains("COINS 7"), "{says}");
    page.type_into("coins", "text", "$\"GOLD {scene.Hero.coins}\"");
    assert_eq!(page.text(), start.replace("COINS", "GOLD"));
    page.view.undo();
    assert_eq!(page.text(), start, "it is one step");
}

#[test]
fn an_empty_field_takes_the_value_out_of_the_file() {
    let start = "layout\nstack hud {\n    label coins { text: \"COINS\", size: 120x24 },\n}\n";
    let mut page = Served::new(start);
    page.select("coins");
    page.view.page_says(DetailsEvent::Typed("size".to_owned(), String::new()));
    page.settle();
    assert_eq!(page.text(), start, "it isn't meant before the field is left");
    page.view.page_says(DetailsEvent::Entered("size".to_owned()));
    page.settle();
    assert_eq!(page.text(), start.replace(", size: 120x24", ""));
}

#[test]
fn components_are_added_copied_grouped_and_taken_away() {
    let mut page = Served::new("layout\nstack page {\n    spacing: 4,\n}\n");
    page.view.add("label");
    page.settle();
    page.select("label");
    page.view.duplicate_selection();
    page.settle();
    assert_eq!(page.view.session.selection(), ["label_2"]);
    page.view.session.toggle_selected("label");
    page.view.group_selection("panel");
    page.settle();
    assert_eq!(page.view.session.selection(), ["panel"]);
    let group = "    panel panel {\n        label label {\n            text: \"Label\",\n        },\n        \
                 label label_2 {\n            text: \"Label\",\n        },\n    },\n";
    assert_eq!(
        page.text(),
        format!("layout\nstack page {{\n    spacing: 4,\n{group}}}\n")
    );
    // What is copied has everything in it, also into another place.
    let code = page.view.copy_selection().unwrap();
    page.view.session.clear_selection();
    page.view.paste(Some(&code));
    page.settle();
    assert_eq!(page.view.session.shape().parts.len(), 7);
    assert_eq!(page.view.session.selection(), ["panel_2"]);
    page.view.delete_selection();
    page.settle();
    assert_eq!(
        page.text(),
        format!("layout\nstack page {{\n    spacing: 4,\n{group}}}\n")
    );
}

/// A button can hold a label of its own, which is there for icons and small pictures. Nobody who selects a button and
/// picks another part means that, so the part goes beside the button.
#[test]
fn a_part_that_is_added_or_pasted_at_a_button_goes_beside_it() {
    let mut page = Served::new("layout\nstack page {\n    button save { text: \"Save\" },\n}\n");
    let parent = |page: &Served, name: &str| {
        let shape = page.view.session.shape();
        shape.find(name).expect("the part").parent().map(str::to_owned)
    };
    page.select("save");
    let code = page.view.copy_selection().unwrap();
    let added = page.view.add("label").expect("a label");
    page.settle();
    assert_eq!(parent(&page, &added).as_deref(), Some("page"));
    page.select("save");
    page.view.paste(Some(&code));
    page.settle();
    let pasted = page.view.session.selection()[0].clone();
    assert_eq!(parent(&page, &pasted).as_deref(), Some("page"));
}

/// Every kind the palette offers can be added, and the engine shows it.
#[test]
fn everything_that_can_be_added_is_a_layout() {
    for kind in PALETTE.iter().filter(|kind| **kind != "include") {
        let mut page = Served::new("layout\nstack page {\n    spacing: 4,\n}\n");
        page.view.add(kind);
        page.settle();
        assert_eq!(
            page.view.session.shape().parts.len(),
            2,
            "{kind}: {:?}\n{}",
            page.view.notice(),
            page.text()
        );
        if let Err(why) = LivePreview::build(
            page.text(),
            Some(Path::new("/nowhere/a.layout.hor")),
            (0.0, 0.0),
        ) {
            panic!("{kind}: {why}\n{}", page.text());
        }
    }
}
