//! The designer without a server: what it shows, what it asks for, and what it says.

use horizon_ui::board::BoardEvent;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page};
use horizon_ui::theme::Tone;
use serde_json::json;

use super::*;

/// A layout with what the server says of it.
fn read() -> Designer {
    let text = "layout\nstack page {\n    panel a {},\n    label b { text: \"b\" },\n}\n";
    let mut view = Designer::open(text, None, Trust::Untrusted);
    let node = |id: &str, kind: &str, name: &str, line: u32| {
        json!({ "id": id, "kind": kind, "name": name, "propertyList": [], "range": {
            "start": { "line": line, "character": 4 }, "end": { "line": line, "character": 14 } } })
    };
    let text = json!({ "name": "text", "kind": "field", "value": { "type": "text", "value": "b" }, "source": "\"b\"" });
    let mut root = node("0", "stack", "page", 1);
    let mut label = node("0.1", "label", "b", 3);
    label["propertyList"] = json!([text]);
    root["children"] = json!([node("0.0", "panel", "a", 2), label]);
    let tree = json!({ "isLayout": true, "nodes": [root] });
    view.set_service_available(true);
    view.accept_service_reply(&ServiceRequest::LayoutTree { at: None }, Ok(tree), false);
    view.take_service_requests();
    view
}

fn asked(view: &mut Designer) -> Vec<Value> {
    let edits = view.take_service_requests().into_iter().filter_map(|request| match request {
        ServiceRequest::Edit { operations, .. } => Some(operations),
        _ => None,
    });
    edits.flatten().map(|operation| operation.to_json()).collect()
}

fn holds(page: &Page, id: &str) -> Holds {
    let rows = page.blocks.iter().filter_map(|block| if let Block::Row(row) = block { Some(row) } else { None });
    rows.clone().find(|row| row.id == id).unwrap_or_else(|| panic!("{id} is no row of {page:?}")).holds.clone()
}

#[test]
fn a_layout_is_shown_on_the_screen_it_is_made_for_until_another_is_chosen() {
    let text = "layout\n@design { size: (1280, 720), fit: stretch }\npanel all { fill: both }\n";
    let mut view = Designer::open(text, None, Trust::Trusted);
    let shown = |view: &Designer| {
        view.refresh();
        let shown = view.shown.borrow();
        assert_eq!(shown.live_error, None);
        shown.live.as_ref().map(|live| live.size())
    };
    assert_eq!(shown(&view), Some((1280.0, 720.0)));
    // The layout itself follows the screen that is chosen, without a change of the code.
    view.does(Pick::Screen(Some((2560.0, 720.0))));
    assert_eq!(shown(&view), Some((2560.0, 720.0)));
    view.does(Pick::Screen(None));
    assert_eq!(shown(&view), Some((1280.0, 720.0)));
}

#[test]
fn what_is_copied_is_asked_for_as_it_is_written() {
    let mut view = read();
    view.choose(vec!["a".to_owned()]);
    assert_eq!(view.copy_selection().as_deref(), Some("panel a {}"));
    view.choose(vec!["b".to_owned()]);
    view.paste(Some("no components at all"));
    assert_eq!(asked(&mut view), [json!({ "op": "insertCode", "parent": "0", "code": "panel a {}" })]);
}

#[test]
fn neighbors_are_grouped_and_moved_by_the_server() {
    let mut view = read();
    view.choose(vec!["a".to_owned()]);
    view.reorder_selection(true, false);
    assert_eq!(asked(&mut view), [json!({ "op": "moveComponent", "node": "0.0", "parent": "0", "index": 1 })]);
    let mut view = read();
    view.choose(vec!["b".to_owned(), "a".to_owned()]);
    view.group_selection("panel");
    let nodes = json!(["0.0", "0.1"]);
    assert_eq!(asked(&mut view), [json!({ "op": "wrapComponents", "nodes": nodes, "kind": "panel", "name": "panel" })]);
}

#[test]
fn without_a_server_nothing_is_changed_and_it_says_so() {
    let mut view = read();
    view.set_service_available(false);
    view.choose(vec!["a".to_owned()]);
    view.delete_selection();
    assert!(view.notice().is_some_and(|notice| notice.is_error), "{:?}", view.notice());
    assert_eq!(view.foot().1, Tone::Warning);
    assert!(asked(&mut view).is_empty() && !view.has_actions());
}

#[test]
fn locked_components_are_remembered_with_the_view() {
    let mut view = read();
    view.choose(vec!["b".to_owned()]);
    view.toggle_lock_selection();
    let state = view.view_state();
    assert_eq!(state.locked, ["b"]);
    // The view is there before the server has read the layout.
    let mut other = Designer::open(view.session.text(), None, Trust::Untrusted);
    other.apply_view_state(&state);
    assert!(other.is_locked("b"));
}

/// Whatever the bar has no room for in a narrow view is in its menu.
#[test]
fn a_narrow_view_reaches_what_a_wide_one_does() {
    let mut view = read();
    view.choose(vec!["a".to_owned()]);
    let ids = |view: &Designer| {
        let nameless = |tool: &Tool| tool.text.is_empty() && tool.icon.is_none();
        view.bar().iter().for_each(|tool| assert!(!nameless(tool), "{} is an empty button", tool.id));
        view.bar().iter().map(|tool| tool.id.clone()).collect::<Vec<_>>()
    };
    let wide = ids(&view);
    assert!(view.sized(Vec2::new(700.0, 500.0)) && view.is_narrow);
    let narrow = ids(&view);
    assert!(narrow.len() < wide.len());
    let menu = format!("{:?}", view.menu_of("more").labels());
    for (id, entry) in [("duplicate", "Duplicate"), ("delete", "Delete"), ("ground", "Background"), ("grid", "Grid"), ("snap", "Smart Guides")] {
        assert!(wide.iter().any(|wide| wide == id) && (narrow.iter().any(|narrow| narrow == id) || menu.contains(entry)), "{id}: {menu}");
    }
    // The lists open over the canvas, one at a time.
    view.press("hierarchy");
    assert_eq!(view.open, Some(Side::Left));
    view.press("inspector");
    assert_eq!(view.open, Some(Side::Right));
    assert!(view.sized(Vec2::new(1600.0, 900.0)) && view.open.is_none());
}

#[test]
fn the_inspector_shows_what_is_written_and_what_can_be() {
    let mut view = read();
    view.choose(vec!["b".to_owned()]);
    let page = view.page();
    assert_eq!((page.title.as_str(), page.says.as_str()), ("b", "label"));
    assert!(matches!(holds(&page, "text"), Holds::Text { text, .. } if text == "b"));
    // What isn't written says so, a switch is a switch from the start, and the stack places what is in it.
    assert!(matches!(holds(&page, "size"), Holds::Text { text, hint, .. } if text.is_empty() && hint == "default"));
    assert_eq!(holds(&page, "bold"), Holds::Switch(false));
    assert!(matches!(holds(&page, "anchor"), Holds::Choice { names, chosen: 0 } if names[0] == "set by stack"));
    let changed = |page: &Page| {
        let rows = page.blocks.iter().filter_map(|block| if let Block::Row(row) = block { Some(row) } else { None });
        rows.filter(|row| row.is_changed).map(|row| row.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(changed(&page), ["text"]);
    // The others of a group come with a press.
    let count = |view: &Designer| view.page().blocks.len();
    let before = count(&view);
    view.page_says(DetailsEvent::Pressed("more:Text".to_owned()));
    assert!(count(&view) > before);
    view.page_says(DetailsEvent::Pressed("fold:Text".to_owned()));
    assert!(count(&view) < before);
}

/// The value is on the page while the server is still writing it, and a wrong one stays in the field with the reason.
#[test]
fn what_is_typed_stands_there_before_the_server_answers() {
    let mut view = read();
    view.choose(vec!["b".to_owned()]);
    view.page_says(DetailsEvent::Switched("bold".to_owned(), true));
    assert_eq!(holds(&view.page(), "bold"), Holds::Switch(true));
    assert_eq!(asked(&mut view), [json!({ "op": "setProperty", "node": "0.1", "name": "bold", "value": { "type": "bool", "value": true } })]);
    view.page_says(DetailsEvent::Typed("size".to_owned(), "wide".to_owned()));
    view.page_says(DetailsEvent::Entered("size".to_owned()));
    assert!(matches!(holds(&view.page(), "size"), Holds::Text { text, is_wrong: true, .. } if text == "wide"));
    view.page_says(DetailsEvent::Left("size".to_owned()));
    assert!(matches!(holds(&view.page(), "size"), Holds::Text { text, is_wrong: false, .. } if text.is_empty()));
    assert!(view.notice().is_some_and(|notice| notice.text.contains("Invalid value \"wide\"")), "{:?}", view.notice());
}

#[test]
fn a_part_that_is_placed_by_a_stack_stays_and_says_why() {
    let mut view = read();
    view.board_did(BoardEvent::Moved { ids: vec!["a".to_owned()], by: Vec2::new(30.0, 0.0) });
    assert!(asked(&mut view).is_empty());
    assert!(view.notice().is_some_and(|notice| notice.text.contains("a not moved")), "{:?}", view.notice());
    view.refresh();
    let page = view.board_page();
    let stays = page.parts.iter().find(|part| part.id == "a").map(|part| part.stays.clone());
    assert_eq!(stays.as_deref(), Some("Positioned by page. Reorder it in the Hierarchy."));
}

/// An error is shown where it is in the code, and changes wait for it.
#[test]
fn code_that_cannot_be_read_says_where() {
    let mut view = read();
    view.sync_text("layout\nstack page {\n    panel a {\n");
    view.refresh();
    let (says, tone, tools) = view.foot();
    assert!(says.starts_with("Line ") && tone == Tone::Danger && tools.len() == 1, "{says}");
    view.press(&tools[0].id);
    assert!(matches!(view.drain_actions().as_slice(), [DesignerAction::ShowSource { .. }]));
    assert!(view.bar().iter().any(|tool| tool.id == bar::ADD && tool.is_off));
}

#[test]
fn a_folder_that_nobody_trusts_runs_nothing_and_says_so() {
    let mut view = read();
    view.refresh();
    assert!(view.shown.borrow().live.is_none());
    let (says, _, tools) = view.foot();
    assert!(says.contains("No code runs"), "{says}");
    view.press(&tools[0].id);
    assert_eq!(view.drain_actions(), [DesignerAction::RequestTrust]);
    view.set_trust(Trust::Trusted);
    view.refresh();
    assert!(view.shown.borrow().live.is_some(), "{:?}", view.shown.borrow().live_error);
    view.does(Pick::Do(Command::TextOnly));
    view.refresh();
    assert!(view.shown.borrow().live.is_none());
}

/// The page is as long as it is asked for, so a frame in which nothing happens asks for nothing.
#[test]
fn a_layout_that_rests_asks_for_nothing() {
    let mut view = read();
    view.revision_seen = (view.session.code_revision(), Instant::now());
    assert!(!view.has_requests(true));
    assert!(view.has_requests(false), "the server went away");
    view.sync_text("layout\nstack page {}\n");
    assert!(view.has_requests(true), "the text is another one");
}
