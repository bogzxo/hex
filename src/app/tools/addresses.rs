//! Where the servers that run can be reached: the item in the status bar, and what opens one of them in the browser.
//!
//! - `run.open_address`: opens the address, or asks which one if there are several.
//! - `run.open_address:<url>`: opens this one, if it leads to this machine.
//!
//! They are read from what the programs write, see [`crate::tools::addresses`]. Nothing opens without a click.

use super::super::HexApp;
use crate::app::previews::open_external_url;
use crate::bridge::AppAction;
use crate::palette::PaletteCommand;
use crate::tools::addresses::{is_local, short};

pub(super) const OPEN_THIS: &str = "run.open_address:";

impl HexApp {
    /// What runs in the debugger comes first, then what runs in the terminal, the newest first.
    pub(in crate::app) fn addresses(&self) -> Vec<String> {
        let mut all = self.tools.debug.addresses().to_vec();
        for url in self.terminal_state.addresses().into_iter().chain(self.tools.page_addresses()) {
            if !all.contains(&url) {
                all.push(url);
            }
        }
        all
    }

    /// What the status bar says of them, and its tip.
    pub(in crate::app) fn addresses_said(&self) -> [String; 2] {
        match &self.addresses()[..] {
            [] => Default::default(),
            [url] => [short(url).to_owned(), format!("Open {url} in the browser")],
            [url, more @ ..] => [format!("{} +{}", short(url), more.len()), "Select a server address to open in the browser".to_owned()],
        }
    }

    pub(super) fn addresses_open(&mut self) {
        match &self.addresses()[..] {
            [] => self.set_status("No server is running, or its output has no address of this machine", false),
            [url] => self.address_open(url),
            all => {
                let row = |url: &String| {
                    let id = format!("{OPEN_THIS}{url}");
                    let mut row = PaletteCommand::new(id.clone(), url.clone(), AppAction::RunCommand(id));
                    row.icon = "globe".to_owned();
                    row
                };
                let rows = all.iter().map(row).collect();
                self.dawn_pick_command("Select an address to open in the browser", rows);
            }
        }
    }

    /// Opens an address of this machine in the browser. Another one is asked about where it is written.
    pub(in crate::app) fn address_open(&mut self, url: &str) {
        let opened = if is_local(url) { open_external_url(url) } else { Err("it doesn't lead to this machine".to_owned()) };
        match opened {
            Ok(()) => self.set_status(format!("Opened {url}"), false),
            Err(why) => self.set_status(format!("Can't open {url}: {why}"), true),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::shortcut_tests::{app, with_a_file};
    use horizon_ui::terminal_tabs::TerminalEvent;

    #[test]
    fn a_server_in_the_terminal_is_shown_until_it_ends() {
        let (mut window, folder) = with_a_file("addresses");
        let app_ = app(&mut window);
        app_.ensure_bottom_mounted();
        let tab = app_.terminal_with(|term| term.task_tab("dev", "dev", "", None)).expect("a tab");
        let prints = |app: &mut crate::app::HexApp, text: &str| {
            app.terminal_with(|term| term.active_pane_mut().expect("a pane").feed_str(text));
        };
        prints(app_, "Local: http://localhost:4000/\r\n");
        assert!(app_.addresses().is_empty(), "only programs that Hex started count");
        app_.terminal_state.addresses_of_new(tab);
        prints(app_, "Local: http://localhost:5173/\r\nready\r\n");
        assert_eq!(app_.addresses(), ["http://localhost:5173/"]);
        window.frame();
        let app_ = app(&mut window);
        assert_eq!(app_.shell_address_item().as_deref(), Some("localhost:5173"));
        prints(app_, "API: http://localhost:3000/\r\n");
        assert_eq!(app_.addresses_said()[0], "localhost:5173 +1");
        app_.tools_handle_command("run.open_address");
        assert_eq!(app_.dawn_picker_rows(), ["http://localhost:5173/", "http://localhost:3000/"]);
        app_.dawn_close_picker(true);
        app_.tools_handle_command("run.open_address:https://example.com/");
        assert!(app_.status.message.contains("Can't open https://example.com/"), "{}", app_.status.message);
        app_.terminal_route_events(vec![TerminalEvent::TaskFinished { tab, key: None, code: 0, output: String::new() }]);
        assert!(app_.addresses().is_empty());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
