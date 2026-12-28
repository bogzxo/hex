//! What a click with Ctrl in the text leads to, on a Mac with Command. A name leads to where it comes from, an address
//! to its page in the browser, and a Markdown link to the file or the heading that it names.

use horizon::ui::Action;
use horizon::ui::editor::{DEFINITION_BESIDE, GO_TO_DEFINITION, OPEN_ADDRESS};

use super::open_external_url;
use crate::app::HexApp;
use crate::bridge::AppAction;
use crate::preview::{LinkTarget, PreviewEvent, PreviewScope, line_of_heading};

impl HexApp {
    pub(in crate::app) fn followed_handle_center_action(&mut self, action: &Action) -> bool {
        let Action::Custom(raw) = action else {
            return false;
        };
        let address = raw.strip_prefix(OPEN_ADDRESS);
        if address.is_none() && raw != GO_TO_DEFINITION && raw != DEFINITION_BESIDE {
            return false;
        }
        // Of two editors the one that was clicked is meant.
        self.documents_follow_split_focus();
        match address {
            Some(address) => self.follow_address(address),
            None => {
                let command = if raw == DEFINITION_BESIDE { "editor.definition_to_side" } else { "lsp.go_to_definition" };
                self.queue.push(AppAction::RunCommand(command.to_owned()));
            }
        }
        true
    }

    /// Scrolls the page of the active Markdown file to a heading. False when it hasn't got one, or isn't placed yet.
    pub(in crate::app) fn previews_go_to_heading(&mut self, heading: &str) -> bool {
        self.previews_covers_editor() && self.previews_parts().is_some_and(|parts| parts.state.markdown.scroll_to_anchor(parts.ui, heading))
    }

    fn follow_address(&mut self, address: &str) {
        let mut scope = PreviewScope::new().with_roots(self.workspace_folders());
        scope.set_document(self.editor.active_path().map(Into::into));
        let target = scope.classify_link(address);
        if let LinkTarget::Anchor(anchor) = target {
            let found = self.with_editor(|ed| {
                let line = line_of_heading(&ed.active_widget()?.document().text(), &anchor)?;
                ed.go_to_position(line, 0);
                Some(line)
            });
            self.mount_active_editor();
            if found.is_none() {
                self.set_status(format!("No heading '#{anchor}' in this document."), false);
            }
            return;
        }
        // The page asks first, because its words can hide where a link leads. In the text the address itself is clicked.
        match target.into_event() {
            Some(PreviewEvent::OpenExternal(url)) => match open_external_url(&url) {
                Ok(()) => self.set_status("Opened the page in the browser.", false),
                Err(reason) => self.set_status(format!("Link not opened: {reason}"), true),
            },
            Some(event) => self.queue.extend(event.into_app_action()),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    use horizon_input::{InputEvent, Modifiers};

    use super::*;
    use crate::app::pointer_tests::place;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    #[test]
    fn a_link_names_the_heading_with_the_same_words() {
        let text = "---\ntitle: a\n---\n# One\n```\n## Two & More\n```\n#### Two & More_2\n## Two\n";
        for (anchor, line) in [("one", Some(3)), ("two--more_2", Some(7)), ("Two", Some(8)), ("two--more", None), ("", None)] {
            assert_eq!(line_of_heading(text, anchor), line, "{anchor}");
        }
    }

    /// Clicks on a place in the text with the key held.
    fn follow(window: &mut Window, line: usize, column: usize) {
        let at = place(window, line, column);
        window.holding_shortcut_key();
        window.click(at.x, at.y);
        window.0.push_input(InputEvent::Modifiers(Modifiers::default()));
        window.frame();
    }

    /// Waits until the file is in front, and says in which line the caret is.
    fn line_in(window: &mut Window, name: &str) -> usize {
        for _ in 0..1000 {
            if app(window).editor.active_path().and_then(Path::file_name).is_some_and(|file| file == name) {
                window.frame();
                return app(window).with_mounted_editor(|code| code.document().caret().line).expect("an editor");
            }
            std::thread::sleep(Duration::from_millis(10));
            window.frame();
        }
        panic!("{name} was not opened, and the status bar says {}", app(window).status.message);
    }

    #[test]
    fn a_click_with_the_key_goes_where_a_name_or_a_link_leads() {
        let (mut window, folder) = with_a_file("followed");
        let project = folder.join("project");
        fs::write(project.join("a.lua"), "local x = 1\nharbour()\n").expect("a file");
        fs::write(project.join("b.lua"), "\nfunction harbour()\nend\n").expect("a file");
        let page = "[one](b.lua) [two](#the-end) [three](none.md) [four](data:text)\n\ntext\n\n## The End\n";
        fs::write(project.join("page.md"), page).expect("a file");
        let open = |window: &mut Window, name: &str| {
            app(window).open_file_at(project.join(name), None, None);
            window.frame();
            window.frame();
        };

        open(&mut window, "a.lua");
        let at = place(&mut window, 1, 3);
        window.click(at.x, at.y);
        window.frame();
        assert_eq!(line_in(&mut window, "a.lua"), 1, "without the key it is an ordinary click");
        follow(&mut window, 1, 3);
        assert_eq!(line_in(&mut window, "b.lua"), 1);

        open(&mut window, "page.md");
        app(&mut window).queue.push(AppAction::RunCommand("preview.show_source".to_owned()));
        window.frame();
        window.frame();
        let on = |address: &str| page.find(address).expect("it is in the page") + 2;
        follow(&mut window, 0, on("b.lua"));
        assert_eq!(line_in(&mut window, "b.lua"), 1, "where the caret was in it");
        open(&mut window, "page.md");
        follow(&mut window, 0, on("#the-end"));
        assert_eq!(line_in(&mut window, "page.md"), 4);
        for (address, said) in [
            ("none.md", "Could not find link target 'none.md'."),
            ("data:text", "Links of the kind 'data:' are not opened."),
        ] {
            follow(&mut window, 0, on(address));
            assert_eq!(app(&mut window).status.message, said);
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
