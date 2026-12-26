//! The designer with the language server itself: what somebody does to a layout is in its code afterwards, written the
//! way a layout is written, and the engine shows it.
//!
//! The server is the `hidl` that was built into the same target folder. Without it there is nothing to test here, which
//! is said.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::json;

use super::editors::PickerPart;
use super::*;
use crate::designer::catalog::PALETTE;
use crate::designer::preview::LivePreview;
use crate::designer::wire::WireError;

const URI: &str = "file:///tmp/designer/hud.layout.hor";

struct Served {
    view: DesignerView,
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
        let mut view = DesignerView::open(text, None, Trust::Trusted);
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
            let before = Instant::now() - std::time::Duration::from_secs(1);
            self.view.revision_seen = (self.view.session.code_revision(), before);
            let requests = self.view.take_service_requests();
            if requests.is_empty() {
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

    fn type_into(&mut self, owner: &str, key: &str, typed: &str) {
        self.view.begin_edit(Target::Property {
            owner: owner.to_owned(),
            key: key.to_owned(),
        });
        self.view.edit.as_mut().unwrap().buffer = typed.to_owned();
        self.view.commit_edit();
        let status = self.view.status.as_ref().filter(|status| status.is_error);
        assert!(status.is_none(), "{status:?}");
        self.settle();
    }
}

#[test]
fn values_are_written_the_way_a_layout_is_written() {
    let mut hud = Served::new("layout\nstack hud {\n    label coins { text: \"COINS\" },\n}\n");
    let word = |owner: &str, key: &str, word: &str| MenuAction::Word {
        owner: owner.to_owned(),
        key: key.to_owned(),
        word: word.to_owned(),
    };
    hud.view.run_menu(word("hud", "anchor", "top_left"));
    hud.view.run_menu(word("hud", "direction", "horizontal"));
    hud.settle();
    hud.type_into("hud", "padding", "8, 4, 8, 4");
    hud.type_into("coins", "size", "120, 24");
    hud.type_into("coins", "color", "0xffd24a");
    hud.type_into("coins", "text", "GOLD");
    hud.type_into("coins", "bold", "true");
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
        page.view.nudge(1.0, 0.0);
    }
    page.settle();
    assert_eq!(page.text(), start.replace("(10, 20)", "(15, 20)"));
    page.view.undo();
    assert_eq!(page.text(), start);
}

#[test]
fn a_slider_and_a_colour_change_the_layout_while_they_are_dragged_and_are_one_step_back_each() {
    let start = "layout\nstack hud {\n    label a { text: \"A\", text_scale: 1, color: 0xff0000 },\n}\n";
    let mut page = Served::new(start);
    page.select("a");
    let track = Rect::new(0.0, 0.0, 100.0, 10.0);
    let spec = inspector::SliderSpec { min: 0.0, max: 10.0, step: Some(1.0), integral: false };
    page.view.begin_slider("a", "text_scale", spec, track, 30.0);
    for (x, number) in [(30.0, 3), (50.0, 5), (72.0, 7)] {
        page.view.move_slider(x);
        page.settle();
        assert_eq!(page.text(), start.replace("text_scale: 1", &format!("text_scale: {number}")), "at {x}");
    }
    page.view.end_slider();
    page.settle();
    let scaled = page.text().to_owned();

    page.view.open_picker("a", "color", Rect::new(0.0, 0.0, 20.0, 20.0));
    let bounds = Rect::new(0.0, 0.0, 800.0, 600.0);
    let square = inspector::picker_geometry(Rect::new(0.0, 0.0, 20.0, 20.0), bounds, page.view.picker.as_ref().unwrap().swatches.len()).square;
    page.view.picker_drag_to(PickerPart::Square, Vec2::new(square.x, square.y), bounds);
    page.settle();
    assert_eq!(page.text(), scaled.replace("0xff0000", "0xffffff"), "no saturation and all of the value is white");
    page.view.picker_drag_to(PickerPart::Square, Vec2::new(square.x, square.bottom()), bounds);
    page.settle();
    page.view.picker_release();
    page.settle();
    assert_eq!(page.text(), scaled.replace("0xff0000", "0x000000"));

    page.view.undo();
    assert_eq!(page.text(), scaled);
    page.view.undo();
    assert_eq!(page.text(), start);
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
    page.view.session.select(None);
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
            page.view.status,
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
