use super::*;
use horizon_core::Rect;
use horizon_input::{InputEvent, InputState, MouseButton};
use horizon_ui::accessibility::Role;
use horizon_ui::{Ui, Widget as _, WidgetId};

const PLACE: Rect = Rect::new(0.0, 0.0, 990.0, 616.0);

struct Window {
    ui: Ui,
    view: WidgetId,
    input: InputState,
}

impl Window {
    fn new() -> Self {
        let mut ui = Ui::new();
        let view = ui.add(HidlReferenceView::of(HidlReference::default()));
        ui.style_mut(view).expect("the view").fill = horizon_layout::Fill::Both;
        let mut window = Self { ui, view, input: InputState::default() };
        window.frame();
        window
    }

    fn frame(&mut self) {
        self.ui.update(&self.input, PLACE, 0.1);
        self.input.end_frame();
    }

    fn view(&mut self) -> &mut HidlReferenceView {
        self.ui.get_mut(self.view).expect("the view")
    }

    fn look_for(&mut self, query: &str) {
        self.view().look_for(query);
        self.frame();
    }

    fn said(&mut self) -> String {
        format!("{:?}", self.view().access_node(PLACE).expect("a view says what is in it"))
    }

    fn click(&mut self, role: Role, name: &str) {
        let node = self.view().access_node(PLACE).expect("the view");
        let at = node.find(role, name).unwrap_or_else(|| panic!("no {name} in {node:?}")).bounds.center();
        self.input.push(InputEvent::mouse(MouseButton::Left, true, at));
        self.frame();
        self.input.push(InputEvent::mouse(MouseButton::Left, false, at));
        self.frame();
    }
}

#[test]
fn a_search_shows_the_first_one_with_its_example_and_the_button_inserts_it() {
    let mut window = Window::new();
    window.look_for("world.query");
    let said = window.said();
    for part in ["world.query", "2D and 3D, names in a script", "Example", "Goes with"] {
        assert!(said.contains(part), "{part} isn't in {said}");
    }
    window.click(Role::Button, "Insert the Example");
    let wants = window.view().take_wants();
    assert!(matches!(&wants[..], [Wants::Insert(text)] if text.contains("world.query(")), "{wants:?}");
    window.click(Role::Button, "Copy");
    assert!(matches!(&window.view().take_wants()[..], [Wants::Copy(_)]));
    window.look_for("qqqq");
    assert!(window.said().contains("HIDL has nothing with this name"));
}

#[test]
fn a_press_on_a_line_only_shows_it() {
    let mut window = Window::new();
    window.look_for("math.pow");
    window.click(Role::ListBoxOption, "math.pow");
    assert_eq!(window.view().take_wants(), []);
    assert!(window.said().contains("math.pow(x: float, y: float): float"));
}

#[test]
fn without_a_search_there_are_the_chapters_and_every_name_that_is_part_of_nothing() {
    let mut window = Window::new();
    let all = Reference::get();
    assert_eq!(all.titles.len(), crate::hidl_reference::PAGES.len());
    assert!(all.titles.iter().all(|title| !title.is_empty()), "{:?}", all.titles);
    window.click(Role::Button, "Read the Chapter");
    assert_eq!(window.view().take_wants(), [Wants::Read { page: 0, heading: None }]);
    let view = window.view();
    let entries = view.stand_for.iter().filter(|shows| matches!(shows, Shows::Entry(_))).count();
    assert!((50..400).contains(&entries), "{entries} names at first");
    // What a script is about goes there, also when the list doesn't have it.
    view.show(Found::Entry(all.find("me.position", false).expect("me.position")));
    window.frame();
    assert!(window.said().contains("me.position"));
    window.view().show(Found::Word("position".to_owned()));
    window.frame();
    assert_eq!(window.view().query(), "position");
}

/// A name or a chapter that can't be drawn or that has nothing to say would be found here.
#[test]
fn every_page_has_something_on_it() {
    let mut model = HidlReference::default();
    let all = Reference::get();
    for (at, entry) in all.entries.iter().enumerate() {
        model.shown = Shows::Entry(at);
        let page = model.page();
        assert!(!page.blocks.is_empty(), "{} says nothing", entry.name);
        assert!(!page.title.contains('`') && !format!("{:?}", page.blocks.first()).contains("](#"), "{page:?}");
    }
    for at in 0..all.sections.len() {
        model.shown = Shows::Section(at);
        assert!(!model.page().blocks.is_empty(), "{} says nothing", all.sections[at].title);
    }
    for at in 0..all.titles.len() {
        model.shown = Shows::Chapter(at);
        assert!(!model.page().blocks.is_empty(), "{} says nothing", all.titles[at]);
    }
}

#[test]
fn a_chapter_keeps_its_lists_its_tables_and_its_examples_apart() {
    let blocks = blocks_of("First\nline.\n\n- one\n- two\n  goes on\n\n| A | B |\n| --- | --- |\n| `x` | y |\n\n```hor\nlet a = 1;\n```\nEnd.\n");
    let words = |says: &str| Block::words(says);
    assert_eq!(blocks[..3], [words("First line."), words("\u{2022} one"), words("\u{2022} two goes on")]);
    assert_eq!(blocks[3], Block::Row(PageRow::value("x", "y")));
    assert!(matches!(&blocks[4], Block::Code { lines, .. } if lines.len() == 1 && lines[0].text == "let a = 1;"));
    assert_eq!(blocks[5..], [words("End.")]);
}
