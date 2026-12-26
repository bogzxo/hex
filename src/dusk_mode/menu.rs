//! Dusk's own menus (C# `DuskScene.Chrome.cs` `BuildMenus`): `Terminal`, `View` and `Help` in
//! place of Dawn's menu bar, every item a command run by its name (so keys, palette and menu say
//! the same thing). Pure data; `app/dusk_mode.rs` runs the commands.

/// One row of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DuskMenuEntry {
    Item {
        label: &'static str,
        /// The command id `HexApp::dusk_run_command` takes.
        command: &'static str,
        shortcut: &'static str,
        /// Codicon name.
        icon: &'static str,
    },
    Separator,
}

/// A menu of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuskMenu {
    pub title: &'static str,
    pub entries: Vec<DuskMenuEntry>,
}

const fn item(label: &'static str, command: &'static str, icon: &'static str) -> DuskMenuEntry {
    DuskMenuEntry::Item {
        label,
        command,
        shortcut: "",
        icon,
    }
}

const fn keyed(
    label: &'static str,
    command: &'static str,
    shortcut: &'static str,
    icon: &'static str,
) -> DuskMenuEntry {
    DuskMenuEntry::Item {
        label,
        command,
        shortcut,
        icon,
    }
}

/// `Terminal  View  Help`, in C#'s order.
#[must_use]
pub fn menus() -> Vec<DuskMenu> {
    use DuskMenuEntry::Separator;
    vec![
        DuskMenu {
            title: "Terminal",
            entries: vec![
                item("New Tab", "dusk.new_tab", "add"),
                item("New Tab With...", "dusk.new_tab_with", "list_selection"),
                Separator,
                item("Split Right", "dusk.split_right", "split_horizontal"),
                item("Split Down", "dusk.split_down", "split_vertical"),
                item("Close Pane", "dusk.close_pane", "close"),
                Separator,
                item("Close Tab", "dusk.close_tab", "close"),
                item("Close Whole Tab", "dusk.close_whole_tab", "close_all"),
                item("Rename Tab", "dusk.rename_tab", "edit"),
                Separator,
                item("Settings File", "dusk.open_settings", "settings_gear"),
                item("Keys File", "dusk.open_keys", "keyboard"),
                Separator,
                item("Quit", "dusk.quit", "sign_out"),
            ],
        },
        DuskMenu {
            title: "View",
            entries: vec![
                item("Command Palette", "dusk.palette", "search"),
                Separator,
                item("Next Theme", "dusk.theme_next", "color_mode"),
                Separator,
                item("Zoom In", "dusk.zoom_in", "zoom_in"),
                item("Zoom Out", "dusk.zoom_out", "zoom_out"),
                item("Reset Zoom", "dusk.zoom_reset", "screen_normal"),
                Separator,
                item("Focus Pane Left", "dusk.focus_left", "arrow_left"),
                item("Focus Pane Right", "dusk.focus_right", "arrow_right"),
                item("Focus Pane Up", "dusk.focus_up", "arrow_up"),
                item("Focus Pane Down", "dusk.focus_down", "arrow_down"),
                Separator,
                keyed("Output Page", "dusk.page", "F6", "output"),
                keyed("Toggle Quake Dropdown", "dusk.toggle_quake", "", "terminal"),
                keyed("Switch to Code", "dusk.leave", "Ctrl+Alt+Shift+D", "code"),
            ],
        },
        DuskMenu {
            title: "Help",
            entries: vec![
                item("Keyboard Shortcuts", "dusk.keys", "keyboard"),
                item("About the Terminal", "dusk.about", "info"),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_the_three_menus_in_order() {
        let titles: Vec<_> = menus().iter().map(|m| m.title).collect();
        assert_eq!(titles, ["Terminal", "View", "Help"]);
    }
}
