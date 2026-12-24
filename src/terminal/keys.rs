//! The terminal's own commands and the keys they come on, as C# Hex and Dusk ship them
//! (`Horizon.Terminal/Assets/terminal/keys.hor`).
//!
//! Hex's dock matches key presses against [`TerminalCommands`], so every command a key can
//! name is registered here with a no-op body; `Terminal::run_command` is what runs them by name.
//! The default key layer is plain text read by Horizon's own `keys.hor` reader: no file, shell or
//! plugin is touched. A program's or user's `keys.hor` goes over it (`Terminal::set_keys_files`).

use horizon_terminal::commands::TerminalCommands;

/// The keys the terminal's own commands come on, verbatim from C# `keys.hor`.
pub(super) const DEFAULT_KEYS_HOR: &str = r#"// The keys the terminal's own commands come on, in Dusk and in Hex's terminal page alike.
#define dusk

let keys = {
    new_tab: "Ctrl+Shift+T",
    new_tab_with: "Ctrl+Shift+N",
    close_tab: "Ctrl+Shift+W",
    close_whole_tab: "",
    next_tab: "Ctrl+Tab",
    previous_tab: "Ctrl+Shift+Tab",
    rename_tab: "Ctrl+Shift+R",
    tab_1: "Ctrl+Alt+1",
    tab_2: "Ctrl+Alt+2",
    tab_3: "Ctrl+Alt+3",
    tab_4: "Ctrl+Alt+4",
    tab_5: "Ctrl+Alt+5",

    split_right: "Ctrl+Shift+D",
    split_down: "Ctrl+Shift+E",
    close_pane: "Ctrl+Shift+Q",
    zoom_pane: "Ctrl+Shift+Z",
    move_tab_left: "Ctrl+Shift+PgUp",
    move_tab_right: "Ctrl+Shift+PgDn",
    swap_pane_left: "Ctrl+Alt+Shift+Left",
    swap_pane_right: "Ctrl+Alt+Shift+Right",
    swap_pane_up: "Ctrl+Alt+Shift+Up",
    swap_pane_down: "Ctrl+Alt+Shift+Down",
    rename_pane: "",
    tui_files: "Ctrl+Shift+O",
    tui_git: "Ctrl+Shift+G",
    tui_processes: "",
    tui_settings: "",
    tui_repl: "",
    focus_left: "Ctrl+Shift+Left",
    focus_right: "Ctrl+Shift+Right",
    focus_up: "Ctrl+Shift+Up",
    focus_down: "Ctrl+Shift+Down",

    previous_command: "Ctrl+Up",
    next_command: "Ctrl+Down",
    select_output: "Ctrl+Shift+A",
    copy_output: "",
    rerun: "",
    list_commands: "Ctrl+Shift+L",
    scroll_top: "Ctrl+Shift+Home",
    scroll_bottom: "Ctrl+Shift+End",
    find: "Ctrl+F",
    find_next: "F3",
    find_previous: "Shift+F3",
    history_search: "Ctrl+R",
    run_in_split: "Ctrl+Shift+Enter",
    broadcast: "Ctrl+Shift+B",

    palette: "",
    copy: "Ctrl+Shift+C",
    clear: "",
    clear_history: "",
    history_toggle: "",
    zoom_in: "Ctrl+Shift+=",
    zoom_out: "Ctrl+Shift+-",
    zoom_reset: "Ctrl+Shift+0",
    keys: "Ctrl+Shift+K",
    plugins: "",
    open_settings: "Ctrl+Shift+,",
    open_keys: ""
};
"#;

/// Over the default keys on macOS, where Ctrl is written for Command and the shell has Control. Command, Shift and Q
/// logs the user out there.
pub(super) const MAC_KEYS_HOR: &str = "#define dusk\n\nlet keys = {\n    clear: \"Ctrl+K\",\n    close_pane: \"Ctrl+W\"\n};\n";

/// Every command of the terminal's own: `(name, title)` as Horizon's host names them, plus the
/// aliases Hex's `run_command` also answers (`rename_tab` for `ask_rename`).
pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("new_tab", "New tab"),
    ("new_tab_with", "New tab with a shell"),
    ("close_tab", "Close tab"),
    ("close_whole_tab", "Close tab"),
    ("next_tab", "Next tab"),
    ("previous_tab", "Previous tab"),
    ("rename_tab", "Rename tab"),
    ("ask_rename", "Rename tab"),
    ("tab_1", "Tab 1"),
    ("tab_2", "Tab 2"),
    ("tab_3", "Tab 3"),
    ("tab_4", "Tab 4"),
    ("tab_5", "Tab 5"),
    ("move_tab_left", "Move tab left"),
    ("move_tab_right", "Move tab right"),
    ("split_right", "Split right"),
    ("split_down", "Split down"),
    ("close_pane", "Close pane"),
    ("zoom_pane", "Zoom pane"),
    ("rename_pane", "Rename pane"),
    ("swap_pane_left", "Swap pane left"),
    ("swap_pane_right", "Swap pane right"),
    ("swap_pane_up", "Swap pane up"),
    ("swap_pane_down", "Swap pane down"),
    ("focus_left", "Focus the pane on the left"),
    ("focus_right", "Focus the pane on the right"),
    ("focus_up", "Focus the pane above"),
    ("focus_down", "Focus the pane below"),
    ("previous_command", "Previous command"),
    ("next_command", "Next command"),
    ("select_output", "Select the last output"),
    ("copy_output", "Copy the last output"),
    ("rerun", "Run the last command again"),
    ("list_commands", "Commands of this terminal"),
    ("scroll_top", "To the top of the scrollback"),
    ("scroll_bottom", "To the bottom, where the shell is"),
    ("find", "Find"),
    ("find_next", "Find next"),
    ("find_previous", "Find previous"),
    ("find_clear", "Clear the find"),
    ("history_search", "Search the history"),
    ("palette", "Command palette"),
    ("copy", "Copy"),
    ("clear", "Clear the screen"),
    ("clear_history", "Forget the history"),
    ("history_toggle", "Toggle history on the arrows"),
    ("zoom_in", "Bigger text"),
    ("zoom_out", "Smaller text"),
    ("zoom_reset", "Text as it comes"),
    ("keys", "Keys"),
    ("plugins", "Plugins"),
    ("open_settings", "Settings"),
    ("open_keys", "Edit keys"),
    ("tui_files", "TUI \u{b7} Files, a file picker"),
    ("tui_git", "TUI \u{b7} Git, the status and the log"),
    ("tui_processes", "TUI \u{b7} Processes"),
    ("tui_settings", "TUI \u{b7} Settings in the terminal"),
    ("tui_repl", "TUI \u{b7} HIDL with a list of names"),
    ("run_in_split", "Run the line in a split"),
    ("broadcast", "Type into every pane"),
];

/// Puts every command of the terminal's own in `commands` (on no key until a keys layer says so).
pub(super) fn register_terminal_commands(commands: &mut TerminalCommands) {
    for (name, title) in COMMANDS {
        commands.register(*name, *title, || {}, "", None);
    }
}
