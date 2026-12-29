//! Command catalog, menu bar model, and keyboard shortcut routing for Hex IDE.

use horizon::prelude::Key;
use horizon_input::{InputEvent, InputState};
use horizon_ui::commands::{
    Choice, KeyChord, KeyStroke, MenuModel, format_key_stroke, parse_chord,
};
use horizon_ui::menus::MenuBar;

use super::HexApp;
use crate::bridge::{AppAction, BottomTab, CommandDescriptor, SidebarView};
use crate::settings::{
    DEFAULT_EXTRAS, KeyBindingEntry, KeySource, Keybindings, VISUAL_STUDIO_EXTRAS, keys_shown,
};

/// Maximum wait between the first and second key of a chord (matches `horizon-ui` and C# Hex).
pub const CHORD_WAIT_SECONDS: f64 = 2.0;

/// How long a missed-chord status hint stays visible.
pub const CHORD_HINT_MISSED_SECONDS: f64 = 1.5;

/// Stable numeric command IDs used by `MenuBar` items (`Action::Command(id)`).
pub mod cmd_id {
    pub const NEW_FILE: u64 = 1001;
    pub const OPEN_FILE: u64 = 1002;
    pub const OPEN_FOLDER: u64 = 1003;
    pub const SAVE: u64 = 1004;
    pub const SAVE_AS: u64 = 1005;
    pub const SAVE_ALL: u64 = 1006;
    pub const REVERT: u64 = 1007;
    pub const CLOSE_TAB: u64 = 1008;
    pub const QUIT: u64 = 1009;

    pub const UNDO: u64 = 2001;
    pub const REDO: u64 = 2002;
    pub const FIND_IN_FILE: u64 = 2003;
    pub const FIND_IN_FILES: u64 = 2004;
    pub const FORMAT_DOCUMENT: u64 = 2005;
    pub const TRIGGER_COMPLETION: u64 = 2006;
    pub const REPLACE_IN_FILE: u64 = 2007;
    pub const REPLACE_IN_FILES: u64 = 2008;

    pub const COMMAND_PALETTE: u64 = 3001;
    pub const QUICK_OPEN: u64 = 3002;
    pub const TOGGLE_SIDEBAR: u64 = 3003;
    pub const TOGGLE_BOTTOM: u64 = 3004;
    pub const SHOW_EXPLORER: u64 = 3005;
    pub const SHOW_SEARCH: u64 = 3006;
    pub const SHOW_VCS: u64 = 3007;
    pub const SHOW_TOOLS: u64 = 3008;
    pub const SHOW_SETTINGS: u64 = 3009;
    pub const ZOOM_IN: u64 = 3010;
    pub const ZOOM_OUT: u64 = 3011;
    pub const ZOOM_RESET: u64 = 3012;
    pub const REFRESH_VCS: u64 = 3013;

    pub const NEXT_TAB: u64 = 4001;
    pub const PREV_TAB: u64 = 4002;
    pub const GO_TO_DEFINITION: u64 = 4003;
    pub const FIND_REFERENCES: u64 = 4004;
    pub const REFRESH_WORKSPACE: u64 = 4005;
    pub const GO_TO_LINE: u64 = 4006;
    pub const GO_TO_SYMBOL: u64 = 4007;
    pub const GO_TO_ALL: u64 = 4008;
    pub const SHOW_CALLERS: u64 = 4009;
    pub const SHOW_CALLED: u64 = 4010;

    pub const SHOW_TERMINAL: u64 = 5001;
    pub const SHOW_PROBLEMS: u64 = 5002;
    pub const SHOW_OUTPUT: u64 = 5003;
    pub const NEW_TERMINAL: u64 = 5004;
}

/// The Dawn workflows' commands (`DawnScene`), run by `HexApp::dawn_run_command`. The outline and
/// the editor's own chords are here too, so the palette and the keybindings list them.
pub fn dawn_catalog() -> Vec<CommandDescriptor> {
    const ROWS: &[(&str, &str, &str, &str)] = &[
        (
            "dawn.outline",
            "View: Structure / Outline",
            "View",
            "Ctrl+Shift+O",
        ),
        (
            "dawn.outline_sort_position",
            "Outline: Sort by Position",
            "View",
            "",
        ),
        (
            "dawn.outline_sort_name",
            "Outline: Sort by Name",
            "View",
            "",
        ),
        (
            "dawn.outline_sort_kind",
            "Outline: Sort by Kind",
            "View",
            "",
        ),
        (
            "dawn.new_scratchpad",
            "File: New Scratchpad",
            "File",
            "Ctrl+N",
        ),
        (
            "dawn.new_scratchpad_in",
            "File: New Scratchpad in...",
            "File",
            "Ctrl+Alt+N",
        ),
        (
            "dawn.open_scratchpad",
            "File: Open Scratchpad...",
            "File",
            "",
        ),
        (
            "dawn.move_scratchpad",
            "File: Move Scratchpad into Workspace",
            "File",
            "",
        ),
        (
            "dawn.time_machine",
            "File: Time Machine (Local History)",
            "File",
            crate::settings::TIME_MACHINE,
        ),
        (
            "dawn.time_machine_restore",
            "File: Restore Last Saved Version",
            "File",
            "",
        ),
        (
            "dawn.bookmark_toggle",
            "Go: Toggle Bookmark",
            "Go",
            "Ctrl+Alt+K",
        ),
        ("dawn.bookmark_next", "Go: Next Bookmark", "Go", ""),
        ("dawn.bookmark_prev", "Go: Previous Bookmark", "Go", ""),
        ("dawn.bookmark_list", "Go: List Bookmarks", "Go", ""),
        ("dawn.bookmark_clear", "Go: Clear Bookmarks", "Go", ""),
        ("dawn.next_problem", "Go: Next Problem", "Go", "F8"),
        (
            "dawn.prev_problem",
            "Go: Previous Problem",
            "Go",
            "Shift+F8",
        ),
        (
            "dawn.clipboard_history",
            "Edit: Clipboard History",
            "Edit",
            "Ctrl+Shift+V",
        ),
        ("dawn.clipboard_pin", "Edit: Pin Clipboard Item", "Edit", ""),
        (
            "dawn.clipboard_clear",
            "Edit: Clear Clipboard History",
            "Edit",
            "",
        ),
        (
            "dawn.macro_toggle",
            "Edit: Record / Stop Macro",
            "Edit",
            "Ctrl+Shift+R",
        ),
        (
            "dawn.macro_replay",
            "Edit: Replay Last Macro",
            "Edit",
            "Ctrl+Shift+E",
        ),
        (
            "dawn.macro_replay_10",
            "Edit: Replay Last Macro 10 Times",
            "Edit",
            "",
        ),
        ("dawn.macro_list", "Edit: Replay Saved Macro...", "Edit", ""),
        (
            "dawn.carets_line_ends",
            "Edit: Add Cursors to Line Ends",
            "Edit",
            "Shift+Alt+I",
        ),
        ("dawn.quick_note", "View: Quick Note", "View", "Ctrl+K N"),
        ("dawn.zen", "View: Zen Mode", "View", "Ctrl+K Z"),
        (
            "dawn.focus",
            "View: Full Focus Mode",
            "View",
            "Shift+Alt+Z",
        ),
        ("dawn.word_wrap", "View: Toggle Word Wrap", "View", "Alt+Z"),
        ("view.show_tip", "View: Show Tooltip", "View", "Ctrl+K Ctrl+I"),
        ("view.toggle_minimap", "View: Toggle Minimap", "View", ""),
        ("view.toggle_hidden_files", "View: Toggle Hidden Files", "View", ""),
        ("view.toggle_line_numbers", "View: Toggle Line Numbers", "View", ""),
        ("view.toggle_whitespace", "View: Toggle Render Whitespace", "View", ""),
        ("view.toggle_sticky_scroll", "View: Toggle Sticky Scroll", "View", ""),
        ("view.toggle_inlay_hints", "View: Toggle Inlay Hints", "View", ""),
        ("view.toggle_breadcrumbs", "View: Toggle Breadcrumbs", "View", ""),
        ("view.toggle_column_selection", "Edit: Toggle Column Selection Mode", "Edit", ""),
        ("file.encoding", "File: Change Line Endings or Encoding...", "File", ""),
        ("encoding.reopen", "File: Reopen with Encoding...", "File", ""),
        ("encoding.save", "File: Save with Encoding...", "File", ""),
        ("file.open_recent", "File: Open Recent...", "File", ""),
        ("file.clear_recent", "File: Clear Recently Opened", "File", ""),
        ("file.new_window", "File: New Window", "File", "Ctrl+Shift+N"),
        ("file.open_folder_in_new_window", "File: Open Folder in New Window...", "File", ""),
        ("file.close_folder", "File: Close Folder", "File", "Ctrl+K F"),
        ("workspace.add_folder", "File: Add Folder to Workspace...", "File", ""),
        ("workspace.open", "File: Open Workspace from File...", "File", ""),
        ("workspace.save_as", "File: Save Workspace As...", "File", ""),
        ("view.full_screen", "View: Toggle Full Screen", "View", "Shift+Alt+Enter"),
        ("view.focus_editor", "View: Focus Editor", "View", "Ctrl+1"),
        ("view.focus_side_bar", "View: Focus Side Bar", "View", ""),
        ("view.focus_panel", "View: Focus Panel", "View", ""),
        ("view.focus_next_part", "View: Focus Next Part", "View", "F6"),
        ("view.focus_previous_part", "View: Focus Previous Part", "View", "Shift+F6"),
        ("notifications.accept", "Notifications: Accept Primary Action", "View", "Ctrl+Shift+A"),
        ("notifications.close_all", "Notifications: Close All", "View", ""),
        (
            "dawn.language_mode",
            "View: Change Language Mode",
            "View",
            "Ctrl+K M",
        ),
        ("dawn.switch_view", "View: Toggle Preview or Designer", "View", ""),
    ];
    ROWS.iter()
        .map(|&(id, label, category, shortcut)| CommandDescriptor {
            id,
            label,
            category,
            shortcut,
            action: AppAction::RunCommand(id.to_owned()),
        })
        .collect()
}

/// Complete command catalog exposed to the command palette.
pub fn catalog() -> Vec<CommandDescriptor> {
    vec![
        CommandDescriptor {
            id: "file.new",
            label: "File: New File",
            category: "File",
            shortcut: "",
            action: AppAction::NewFile,
        },
        CommandDescriptor {
            id: "file.open",
            label: "File: Open File...",
            category: "File",
            shortcut: "Ctrl+O",
            action: AppAction::OpenFileDialog,
        },
        CommandDescriptor {
            id: "file.open_folder",
            label: "File: Open Folder...",
            category: "File",
            shortcut: "Ctrl+Alt+O",
            action: AppAction::OpenFolderDialog,
        },
        CommandDescriptor {
            id: "file.save",
            label: "File: Save",
            category: "File",
            shortcut: "Ctrl+S",
            action: AppAction::SaveActive,
        },
        CommandDescriptor {
            id: "file.save_as",
            label: "File: Save As...",
            category: "File",
            shortcut: "",
            action: AppAction::SaveActiveAs,
        },
        CommandDescriptor {
            id: "file.save_all",
            label: "File: Save All",
            category: "File",
            shortcut: "Ctrl+Shift+S",
            action: AppAction::SaveAll,
        },
        CommandDescriptor {
            id: "file.revert",
            label: "File: Revert File",
            category: "File",
            shortcut: "",
            action: AppAction::RevertActive,
        },
        CommandDescriptor {
            id: "file.close_tab",
            label: "File: Close Tab",
            category: "File",
            shortcut: "Ctrl+W",
            action: AppAction::CloseActiveTab,
        },
        CommandDescriptor {
            id: "edit.undo",
            label: "Edit: Undo",
            category: "Edit",
            shortcut: "Ctrl+Z",
            action: AppAction::Undo,
        },
        CommandDescriptor {
            id: "edit.redo",
            label: "Edit: Redo",
            category: "Edit",
            shortcut: crate::settings::REDO,
            action: AppAction::Redo,
        },
        CommandDescriptor {
            id: "edit.find_in_file",
            label: "Edit: Find in File",
            category: "Edit",
            shortcut: "Ctrl+F",
            action: AppAction::FindInFile,
        },
        CommandDescriptor {
            id: "edit.replace_in_file",
            label: "Edit: Replace in File",
            category: "Edit",
            shortcut: crate::settings::REPLACE,
            action: AppAction::ReplaceInFile,
        },
        CommandDescriptor {
            id: "edit.find_in_files",
            label: "Edit: Find in Files",
            category: "Edit",
            shortcut: "Ctrl+Shift+F",
            action: AppAction::OpenFindInFiles,
        },
        CommandDescriptor {
            id: "edit.replace_in_files",
            label: "Edit: Replace in Files",
            category: "Edit",
            shortcut: "Ctrl+Shift+H",
            action: AppAction::ReplaceInFiles,
        },
        CommandDescriptor {
            id: "view.command_palette",
            label: "View: Command Palette...",
            category: "View",
            shortcut: "Ctrl+Shift+P",
            action: AppAction::ToggleCommandPalette,
        },
        CommandDescriptor {
            id: "view.quick_open",
            label: "Go to File...",
            category: "Go",
            shortcut: "Ctrl+P",
            action: AppAction::OpenQuickOpen,
        },
        CommandDescriptor {
            id: "go.all",
            label: "Go to All...",
            category: "Go",
            shortcut: "Ctrl+T",
            action: AppAction::GoToAll,
        },
        CommandDescriptor {
            id: "go.line",
            label: "Go to Line...",
            category: "Go",
            shortcut: "Ctrl+G",
            action: AppAction::OpenGoToLine,
        },
        CommandDescriptor {
            id: "go.symbol",
            label: "Go to Symbol...",
            category: "Go",
            shortcut: "Ctrl+Shift+.",
            action: AppAction::OpenGoToSymbol,
        },
        CommandDescriptor {
            id: "view.toggle_sidebar",
            label: "View: Toggle Side Bar",
            category: "View",
            shortcut: "Ctrl+B",
            action: AppAction::ToggleSidebar,
        },
        CommandDescriptor {
            id: "view.toggle_bottom",
            label: "View: Toggle Panel",
            category: "View",
            shortcut: "Ctrl+J",
            action: AppAction::ToggleBottomPanel,
        },
        CommandDescriptor {
            id: "view.maximize_panel",
            label: "View: Toggle Maximized Panel",
            category: "View",
            shortcut: "",
            action: AppAction::ToggleMaximizedPanel,
        },
        CommandDescriptor {
            id: "view.explorer",
            label: "View: Show Explorer",
            category: "View",
            shortcut: "Ctrl+Shift+E",
            action: AppAction::ShowSidebarView(SidebarView::Explorer),
        },
        CommandDescriptor {
            id: "view.search",
            label: "View: Show Search",
            category: "View",
            shortcut: "",
            action: AppAction::ShowSidebarView(SidebarView::Search),
        },
        CommandDescriptor {
            id: "view.vcs",
            label: "View: Show Source Control",
            category: "View",
            shortcut: "Ctrl+Shift+G",
            action: AppAction::ShowSidebarView(SidebarView::SourceControl),
        },
        CommandDescriptor {
            id: "vcs.refresh",
            label: "Source Control: Refresh",
            category: "Source Control",
            shortcut: "",
            action: AppAction::RefreshVcs,
        },
        CommandDescriptor {
            id: "view.tools",
            label: "View: Show Tools",
            category: "View",
            shortcut: "",
            action: AppAction::ShowSidebarView(SidebarView::Tools),
        },
        CommandDescriptor {
            id: "view.settings",
            label: "Preferences: Open Settings",
            category: "View",
            shortcut: "Ctrl+,",
            action: AppAction::OpenSettings,
        },
        CommandDescriptor {
            id: "settings.open_file",
            label: "Preferences: Open User Settings (File)",
            category: "View",
            shortcut: "",
            action: AppAction::RunCommand("settings.open_file".to_string()),
        },
        CommandDescriptor {
            id: "settings.open_project_file",
            label: "Preferences: Open Workspace Settings (File)",
            category: "View",
            shortcut: "",
            action: AppAction::RunCommand("settings.open_project_file".to_string()),
        },
        CommandDescriptor {
            id: "keybindings.open_file",
            label: "Preferences: Open Keyboard Shortcuts (File)",
            category: "View",
            shortcut: "",
            action: AppAction::RunCommand("keybindings.open_file".to_string()),
        },
        CommandDescriptor {
            id: "settings.export",
            label: "Preferences: Export Settings...",
            category: "View",
            shortcut: "",
            action: AppAction::RunCommand("settings.export".to_string()),
        },
        CommandDescriptor {
            id: "settings.import",
            label: "Preferences: Import Settings...",
            category: "View",
            shortcut: "",
            action: AppAction::RunCommand("settings.import".to_string()),
        },
        CommandDescriptor {
            id: "view.zoom_in",
            label: "View: Zoom In",
            category: "View",
            shortcut: "Ctrl+=",
            action: AppAction::ZoomIn,
        },
        CommandDescriptor {
            id: "view.zoom_out",
            label: "View: Zoom Out",
            category: "View",
            shortcut: "Ctrl+-",
            action: AppAction::ZoomOut,
        },
        CommandDescriptor {
            id: "view.zoom_reset",
            label: "View: Reset Zoom",
            category: "View",
            shortcut: "Ctrl+0",
            action: AppAction::ZoomReset,
        },
        CommandDescriptor {
            id: super::navigation::RECENT_TAB,
            label: "Go: Previous Recently Used Tab",
            category: "Go",
            shortcut: "Ctrl+Tab",
            action: AppAction::RunCommand(super::navigation::RECENT_TAB.to_owned()),
        },
        CommandDescriptor {
            id: super::navigation::RECENT_TAB_BACK,
            label: "Go: Next Recently Used Tab",
            category: "Go",
            shortcut: "Ctrl+Shift+Tab",
            action: AppAction::RunCommand(super::navigation::RECENT_TAB_BACK.to_owned()),
        },
        CommandDescriptor {
            id: "search.next_result",
            label: "Search: Go to Next Result",
            category: "Search",
            shortcut: "F4",
            action: AppAction::RunCommand("search.next_result".to_owned()),
        },
        CommandDescriptor {
            id: "search.previous_result",
            label: "Search: Go to Previous Result",
            category: "Search",
            shortcut: "Shift+F4",
            action: AppAction::RunCommand("search.previous_result".to_owned()),
        },
        CommandDescriptor {
            id: "go.next_tab",
            label: "View: Next Editor Tab",
            category: "Go",
            shortcut: "Ctrl+PageDown",
            action: AppAction::NextTab,
        },
        CommandDescriptor {
            id: "go.prev_tab",
            label: "View: Previous Editor Tab",
            category: "Go",
            shortcut: "Ctrl+PageUp",
            action: AppAction::PrevTab,
        },
        CommandDescriptor {
            id: "workspace.refresh",
            label: "Workspace: Refresh File Tree",
            category: "Workspace",
            shortcut: "",
            action: AppAction::RefreshWorkspace,
        },
        CommandDescriptor {
            id: "terminal.new",
            label: "Terminal: New Terminal",
            category: "Terminal",
            shortcut: "Ctrl+Shift+`",
            action: AppAction::NewTerminal,
        },
        CommandDescriptor {
            id: "panel.terminal",
            label: "Panel: Show Terminal",
            category: "Terminal",
            shortcut: "Ctrl+`",
            action: AppAction::ToggleOrFocusTerminal,
        },
        CommandDescriptor {
            id: "panel.problems",
            label: "Panel: Show Problems",
            category: "Terminal",
            shortcut: "Ctrl+Shift+M",
            action: AppAction::ShowBottomTab(BottomTab::Problems),
        },
        CommandDescriptor {
            id: "panel.output",
            label: "Panel: Show Output",
            category: "Terminal",
            shortcut: "Ctrl+Shift+U",
            action: AppAction::ShowBottomTab(BottomTab::Output),
        },
        CommandDescriptor {
            id: "app.quit",
            label: "File: Exit Hex",
            category: "File",
            shortcut: crate::settings::QUIT,
            action: AppAction::Quit,
        },
    ]
}

/// Build the top-level menu bar matching C# Hex.Dawn's main menus.
pub fn build_menu_bar() -> MenuBar {
    let mut bar = MenuBar::new();

    let file = bar.add_menu_title("File");
    bar.add_item_action(file, "New File", cmd_id::NEW_FILE, "");
    bar.add_item_action(file, "Open File...", cmd_id::OPEN_FILE, "Ctrl+O");
    bar.add_item_action(file, "Open Folder...", cmd_id::OPEN_FOLDER, "Ctrl+Alt+O");
    bar.add_separator(file);
    bar.add_item_action(file, "Save", cmd_id::SAVE, "Ctrl+S");
    bar.add_item_action(file, "Save As...", cmd_id::SAVE_AS, "");
    bar.add_item_action(file, "Save All", cmd_id::SAVE_ALL, "Ctrl+Shift+S");
    bar.add_item_action(file, "Revert File", cmd_id::REVERT, "");
    bar.add_separator(file);
    bar.add_item_action(file, "Close Tab", cmd_id::CLOSE_TAB, "Ctrl+W");
    bar.add_separator(file);
    bar.add_item_action(file, "Exit", cmd_id::QUIT, crate::settings::QUIT);

    let edit = bar.add_menu_title("Edit");
    bar.add_item_action(edit, "Undo", cmd_id::UNDO, "Ctrl+Z");
    bar.add_item_action(edit, "Redo", cmd_id::REDO, crate::settings::REDO);
    bar.add_separator(edit);
    bar.add_item_action(edit, "Find in File", cmd_id::FIND_IN_FILE, "Ctrl+F");
    bar.add_item_action(edit, "Replace in File", cmd_id::REPLACE_IN_FILE, crate::settings::REPLACE);
    bar.add_item_action(edit, "Find in Files", cmd_id::FIND_IN_FILES, "Ctrl+Shift+F");
    bar.add_item_action(
        edit,
        "Replace in Files",
        cmd_id::REPLACE_IN_FILES,
        "Ctrl+Shift+H",
    );
    bar.add_item_action(
        edit,
        "Format Document",
        cmd_id::FORMAT_DOCUMENT,
        "Shift+Alt+F",
    );
    bar.add_item_action(
        edit,
        "Trigger Completion",
        cmd_id::TRIGGER_COMPLETION,
        "Ctrl+Space",
    );

    let view = bar.add_menu_title("View");
    bar.add_item_action(
        view,
        "Command Palette...",
        cmd_id::COMMAND_PALETTE,
        "Ctrl+Shift+P",
    );
    bar.add_item_action(view, "Quick Open...", cmd_id::QUICK_OPEN, "Ctrl+P");
    bar.add_separator(view);
    bar.add_item_action(view, "Toggle Side Bar", cmd_id::TOGGLE_SIDEBAR, "Ctrl+B");
    bar.add_item_action(view, "Toggle Panel", cmd_id::TOGGLE_BOTTOM, "Ctrl+J");
    bar.add_separator(view);
    bar.add_item_action(view, "Explorer", cmd_id::SHOW_EXPLORER, "Ctrl+Shift+E");
    bar.add_item_action(view, "Search", cmd_id::SHOW_SEARCH, "");
    bar.add_item_action(view, "Source Control", cmd_id::SHOW_VCS, "Ctrl+Shift+G");
    bar.add_item_action(view, "Refresh Source Control", cmd_id::REFRESH_VCS, "");
    bar.add_item_action(view, "Tools", cmd_id::SHOW_TOOLS, "");
    bar.add_item_action(view, "Settings", cmd_id::SHOW_SETTINGS, "Ctrl+,");
    bar.add_separator(view);
    bar.add_item_action(view, "Zoom In", cmd_id::ZOOM_IN, "Ctrl+=");
    bar.add_item_action(view, "Zoom Out", cmd_id::ZOOM_OUT, "Ctrl+-");
    bar.add_item_action(view, "Reset Zoom", cmd_id::ZOOM_RESET, "Ctrl+0");

    let go = bar.add_menu_title("Go");
    bar.add_item_action(go, "Next Tab", cmd_id::NEXT_TAB, "Ctrl+PageDown");
    bar.add_item_action(go, "Previous Tab", cmd_id::PREV_TAB, "Ctrl+PageUp");
    bar.add_separator(go);
    bar.add_item_action(go, "Go to All...", cmd_id::GO_TO_ALL, "Ctrl+T");
    bar.add_item_action(go, "Go to Line...", cmd_id::GO_TO_LINE, "Ctrl+G");
    bar.add_item_action(go, "Go to Symbol...", cmd_id::GO_TO_SYMBOL, "");
    bar.add_separator(go);
    bar.add_item_action(go, "Go to Definition", cmd_id::GO_TO_DEFINITION, "F12");
    bar.add_item_action(go, "Find References", cmd_id::FIND_REFERENCES, "Shift+F12");
    bar.add_item_action(go, "Show Incoming Calls", cmd_id::SHOW_CALLERS, "Alt+Shift+H");
    bar.add_item_action(go, "Show Outgoing Calls", cmd_id::SHOW_CALLED, "");
    bar.add_separator(go);
    bar.add_item_action(go, "Refresh Workspace", cmd_id::REFRESH_WORKSPACE, "");

    let terminal = bar.add_menu_title("Terminal");
    bar.add_item_action(
        terminal,
        "New Terminal",
        cmd_id::NEW_TERMINAL,
        "Ctrl+Shift+`",
    );
    bar.add_separator(terminal);
    bar.add_item_action(terminal, "Terminal", cmd_id::SHOW_TERMINAL, "Ctrl+`");
    bar.add_item_action(terminal, "Problems", cmd_id::SHOW_PROBLEMS, "");
    bar.add_item_action(terminal, "Output", cmd_id::SHOW_OUTPUT, "");

    bar
}

/// Map a `MenuBar` numeric command ID to an `AppAction`.
pub fn action_from_menu_id(id: u64) -> Option<AppAction> {
    Some(match id {
        cmd_id::NEW_FILE => AppAction::NewFile,
        cmd_id::OPEN_FILE => AppAction::OpenFileDialog,
        cmd_id::OPEN_FOLDER => AppAction::OpenFolderDialog,
        cmd_id::SAVE => AppAction::SaveActive,
        cmd_id::SAVE_AS => AppAction::SaveActiveAs,
        cmd_id::SAVE_ALL => AppAction::SaveAll,
        cmd_id::REVERT => AppAction::RevertActive,
        cmd_id::CLOSE_TAB => AppAction::CloseActiveTab,
        cmd_id::QUIT => AppAction::Quit,

        cmd_id::UNDO => AppAction::Undo,
        cmd_id::REDO => AppAction::Redo,
        cmd_id::FIND_IN_FILE => AppAction::FindInFile,
        cmd_id::REPLACE_IN_FILE => AppAction::ReplaceInFile,
        cmd_id::FIND_IN_FILES => AppAction::OpenFindInFiles,
        cmd_id::REPLACE_IN_FILES => AppAction::ReplaceInFiles,
        cmd_id::FORMAT_DOCUMENT => AppAction::FormatActive,
        cmd_id::TRIGGER_COMPLETION => AppAction::TriggerCompletion,

        cmd_id::COMMAND_PALETTE => AppAction::ToggleCommandPalette,
        cmd_id::QUICK_OPEN => AppAction::OpenQuickOpen,
        cmd_id::TOGGLE_SIDEBAR => AppAction::ToggleSidebar,
        cmd_id::TOGGLE_BOTTOM => AppAction::ToggleBottomPanel,
        cmd_id::SHOW_EXPLORER => AppAction::ShowSidebarView(SidebarView::Explorer),
        cmd_id::SHOW_SEARCH => AppAction::ShowSidebarView(SidebarView::Search),
        cmd_id::SHOW_VCS => AppAction::ShowSidebarView(SidebarView::SourceControl),
        cmd_id::SHOW_TOOLS => AppAction::ShowSidebarView(SidebarView::Tools),
        cmd_id::SHOW_SETTINGS => AppAction::OpenSettings,
        cmd_id::ZOOM_IN => AppAction::ZoomIn,
        cmd_id::ZOOM_OUT => AppAction::ZoomOut,
        cmd_id::ZOOM_RESET => AppAction::ZoomReset,
        cmd_id::REFRESH_VCS => AppAction::RefreshVcs,

        cmd_id::NEXT_TAB => AppAction::NextTab,
        cmd_id::PREV_TAB => AppAction::PrevTab,
        cmd_id::GO_TO_LINE => AppAction::OpenGoToLine,
        cmd_id::GO_TO_SYMBOL => AppAction::OpenGoToSymbol,
        cmd_id::GO_TO_ALL => AppAction::GoToAll,
        cmd_id::GO_TO_DEFINITION => AppAction::GoToDefinition,
        cmd_id::FIND_REFERENCES => AppAction::FindReferences,
        cmd_id::SHOW_CALLERS => AppAction::RunCommand("editor.callers".to_owned()),
        cmd_id::SHOW_CALLED => AppAction::RunCommand("editor.called".to_owned()),
        cmd_id::REFRESH_WORKSPACE => AppAction::RefreshWorkspace,

        cmd_id::NEW_TERMINAL => AppAction::NewTerminal,
        cmd_id::SHOW_TERMINAL => AppAction::ToggleOrFocusTerminal,
        cmd_id::SHOW_PROBLEMS => AppAction::ShowBottomTab(BottomTab::Problems),
        cmd_id::SHOW_OUTPUT => AppAction::ShowBottomTab(BottomTab::Output),
        _ => return None,
    })
}

/// Convert the command catalog into `CommandPalette` choices.
///
/// Mirrors C# `DawnScene.PaletteChoices`: shortcuts live in `Choice::keys`
/// (rendered right-aligned by `CommandPalette`), and unprefixed labels receive
/// `cmd.category` in `Choice::quiet` so `display_text()` matches `"Category: Label"`
/// without doubling already-prefixed entries.
pub fn palette_choices(commands: &[CommandDescriptor]) -> Vec<Choice> {
    commands
        .iter()
        .map(|cmd| {
            let mut choice = Choice::new(cmd.id, cmd.label);
            if !cmd.label.contains(':') && !cmd.category.is_empty() {
                choice.quiet = cmd.category.to_string();
            }
            if !cmd.shortcut.is_empty() {
                choice.keys = cmd.shortcut.to_string();
            }
            choice
        })
        .collect()
}

/// Convert the command catalog into `CommandPalette` choices showing live shortcuts from
/// [`Keybindings`] (so user rebinds and the Visual Studio layer appear immediately).
pub fn palette_choices_with_keybindings(
    commands: &[CommandDescriptor],
    keybindings: &Keybindings,
) -> Vec<Choice> {
    commands
        .iter()
        .map(|cmd| {
            let mut choice = Choice::new(cmd.id, cmd.label);
            if !cmd.label.contains(':') && !cmd.category.is_empty() {
                choice.quiet = cmd.category.to_string();
            }
            let shortcut = shortcut_for_command_id(cmd.id, keybindings).unwrap_or(cmd.shortcut);
            if !shortcut.is_empty() {
                choice.keys = shortcut.to_string();
            }
            choice
        })
        .collect()
}

/// Update displayed shortcut labels across a [`MenuBar`] (including submenus) from
/// [`Keybindings`], matching C# `DawnScene.MarkReboundKeys`.
pub fn sync_menu_shortcuts(bar: &mut MenuBar, keybindings: &Keybindings) {
    fn sync_model(menu: &mut MenuModel, keybindings: &Keybindings) {
        for item in &mut menu.items {
            if let Some(sub) = item.submenu.as_mut() {
                sync_model(sub, keybindings);
                continue;
            }
            let Some(menu_id) = item.id else {
                continue;
            };
            if let Some(cmd_id) = menu_command_id(menu_id) {
                if let Some(shortcut) = shortcut_for_command_id(cmd_id, keybindings) {
                    item.shortcut = shortcut.to_string();
                }
            }
        }
    }

    let mut index = 0;
    while let Some(menu) = bar.menu_mut(index) {
        sync_model(menu, keybindings);
        index += 1;
    }
}

/// Live focus and workbench state evaluated on each key press.
///
/// Mirrors C# `DawnScene.Keys.cs` (`UpdateKeys`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CommandContext {
    /// A modal dialog, key-capture prompt, or release-notes window owns the keyboard.
    pub modal_open: bool,
    /// Command Palette or Quick Open chooser overlay owns the keyboard.
    pub palette_open: bool,
    /// An open menu bar popup owns the keyboard.
    pub popup_open: bool,
    /// A terminal widget currently has keyboard focus (`TerminalView`).
    pub terminal_focused: bool,
    /// The active editor widget currently has keyboard focus.
    pub editor_focused: bool,
    /// The in-editor Find/Replace bar currently has keyboard focus.
    pub find_bar_focused: bool,
    /// Any text editing control (editor, find bar, search/filter box) has keyboard focus.
    pub text_focused: bool,
    /// At least one document tab is open in the editor.
    pub has_active_document: bool,
    /// A folder is open.
    pub has_folder: bool,
    /// A debug session is currently running or stopped at a breakpoint.
    pub is_debugging: bool,
    /// A game Hex started is running, so Shift+F5 has something to stop without a debug session.
    pub game_running: bool,
    /// The Engine is in front.
    pub engine_active: bool,
    /// A notebook is the tab in front.
    pub notebook_active: bool,
    /// A `.sql` file is the tab in front.
    pub sql_active: bool,
    /// The layout designer is in front.
    pub designer_active: bool,
    /// An edit by the AI is asked for or waits for an answer.
    pub ai_editing: bool,
    /// The search in all files lists something, and no comparison is in front, where its keys mean something else.
    pub has_results: bool,
    /// A recorded macro can be replayed, which goes before the Explorer on the same key.
    pub macro_ready: bool,
    /// Monotonic time in seconds used for chord wait and missed-hint expiration.
    pub now_seconds: f64,
}

impl CommandContext {
    /// Whether an active modal, popup, palette, or terminal owns the keyboard and suppresses
    /// workbench shortcuts.
    pub const fn blocks_commands(self) -> bool {
        self.modal_open || self.palette_open || self.popup_open || self.terminal_focused
    }

    /// Whether typed characters must stay with the focused input control.
    pub const fn is_typing(self) -> bool {
        self.text_focused || self.editor_focused || self.find_bar_focused || self.palette_open
    }

}

/// Result of feeding a key press or frame input into [`CommandRouter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Key did not match any available command; leave it for the focused widget.
    None,
    /// Key was consumed without executing a command (e.g. `Escape` cancelled a pending chord).
    Consumed,
    /// First key of a two-step chord matched; wait for the second key.
    ChordPending { first: KeyStroke, hint: String },
    /// A chord was pending, and the second key completed no available command.
    ChordMissed {
        first: KeyStroke,
        second: KeyStroke,
        hint: String,
    },
    /// A command matched and should be dispatched by the host app.
    Action(AppAction),
}

/// Status-bar hint describing an active or recently missed key chord.
#[derive(Debug, Clone, PartialEq)]
pub struct ChordHint {
    pub text: String,
    pub missed: bool,
    started_at: f64,
}

/// Stateful command and multi-step chord router backed directly by [`Keybindings`].
///
/// Stores **no** copy of user keybindings; only tracks the in-flight chord prefix and
/// optional status hint. `CommandRouter::default()` is zero-allocation and side-effect-free.
#[derive(Debug, Clone, Default)]
pub struct CommandRouter {
    pending: Option<(KeyStroke, f64)>,
    hint: Option<ChordHint>,
}

impl CommandRouter {
    pub const fn new() -> Self {
        Self {
            pending: None,
            hint: None,
        }
    }

    /// Currently awaited chord prefix, if any.
    pub fn pending(&self) -> Option<KeyStroke> {
        self.pending.map(|(stroke, _)| stroke)
    }

    /// Active status-bar chord hint text, if waiting or briefly reporting a miss.
    pub fn hint_text(&self) -> Option<&str> {
        self.hint.as_ref().map(|h| h.text.as_str())
    }

    /// Cancel any in-flight chord and clear a waiting hint.
    pub fn cancel_chord(&mut self) {
        self.pending = None;
        if self.hint.as_ref().is_some_and(|h| !h.missed) {
            self.hint = None;
        }
    }

    /// How long until [`tick`](Self::tick) has something to put away.
    pub fn turns_in(&self, now_seconds: f64) -> Option<std::time::Duration> {
        let pending = self.pending.map(|(_, at)| at + CHORD_WAIT_SECONDS);
        let missed = self.hint.as_ref().filter(|hint| hint.missed).map(|hint| hint.started_at + CHORD_HINT_MISSED_SECONDS);
        let next = pending.into_iter().chain(missed).reduce(f64::min)?;
        Some(std::time::Duration::from_secs_f64((next - now_seconds).max(0.0)))
    }

    /// Expire stale pending chords and missed-chord status hints.
    /// Returns `true` when the displayed status hint changed (so the caller can clear it).
    pub fn tick(&mut self, now_seconds: f64) -> bool {
        let mut hint_cleared = false;
        if let Some((_, at)) = self.pending
            && now_seconds - at > CHORD_WAIT_SECONDS
        {
            self.pending = None;
            if self.hint.as_ref().is_some_and(|h| !h.missed) {
                self.hint = None;
                hint_cleared = true;
            }
        }
        if let Some(hint) = self.hint.as_ref()
            && hint.missed
            && now_seconds - hint.started_at > CHORD_HINT_MISSED_SECONDS
        {
            self.hint = None;
            hint_cleared = true;
        }
        hint_cleared
    }

    /// Poll non-repeat key-down events from the current frame's [`InputState`] against
    /// `keybindings` and `commands`, applying default focus and availability guards.
    pub fn poll(
        &mut self,
        input: &InputState,
        keybindings: &Keybindings,
        commands: &[CommandDescriptor],
        ctx: CommandContext,
    ) -> CommandOutcome {
        self.poll_with(input, keybindings, commands, ctx, |id| {
            is_command_available(ctx, id)
        })
    }

    /// Same as [`Self::poll`], allowing the host app to supply live `IsEnabled`/`IsVisible`
    /// checks matching C# `UICommands.CanPick`.
    pub fn poll_with(
        &mut self,
        input: &InputState,
        keybindings: &Keybindings,
        commands: &[CommandDescriptor],
        ctx: CommandContext,
        can_pick: impl Fn(&str) -> bool,
    ) -> CommandOutcome {
        self.tick(ctx.now_seconds);

        if ctx.blocks_commands() {
            self.cancel_chord();
            return CommandOutcome::None;
        }

        for ev in input.events() {
            let InputEvent::Key {
                key,
                down: true,
                repeat: false,
            } = ev.event
            else {
                continue;
            };
            if key.is_modifier() {
                continue;
            }
            let stroke = KeyStroke::pressed(key, ev.modifiers);
            let outcome = self.handle_stroke(stroke, keybindings, commands, ctx, &can_pick);
            if outcome != CommandOutcome::None {
                return outcome;
            }
        }

        CommandOutcome::None
    }

    /// Resolve a single key stroke against `keybindings` and `commands` with context,
    /// focus, availability, priority ordering (`InKeyOrder`), and chord handling.
    pub fn handle_stroke(
        &mut self,
        stroke: KeyStroke,
        keybindings: &Keybindings,
        commands: &[CommandDescriptor],
        ctx: CommandContext,
        can_pick: &impl Fn(&str) -> bool,
    ) -> CommandOutcome {
        self.tick(ctx.now_seconds);

        if ctx.blocks_commands() {
            self.cancel_chord();
            return CommandOutcome::None;
        }

        // Let the focused Find/Replace bar handle its own navigation, toggle, and edit keys.
        if ctx.find_bar_focused && self.pending.is_none() && find_bar_owns_stroke(stroke) {
            return CommandOutcome::None;
        }

        // Resolve the second stroke of a pending chord before single-stroke bindings.
        if let Some((first, _)) = self.pending.take() {
            if stroke.key == Key::Escape && !stroke.control && !stroke.shift && !stroke.alt {
                self.hint = None;
                return CommandOutcome::Consumed;
            }
            if let Some(action) =
                match_chord(first, Some(stroke), keybindings, commands, ctx, can_pick)
            {
                self.hint = None;
                return CommandOutcome::Action(action);
            }
            let text = format!(
                "{} {} isn't available here",
                format_key_stroke(first),
                format_key_stroke(stroke)
            );
            self.hint = Some(ChordHint {
                text: text.clone(),
                missed: true,
                started_at: ctx.now_seconds,
            });
            return CommandOutcome::ChordMissed {
                first,
                second: stroke,
                hint: text,
            };
        }

        let typing = ctx.is_typing();

        // While typing, keep plain text-producing keys (no Ctrl/Alt) with the focused control.
        let runs_cell = ctx.notebook_active && stroke.shift && stroke.key == Key::Enter;
        if typing
            && !stroke.control
            && !stroke.alt
            && !stroke.raw_control
            && types_text(stroke.key)
            && !runs_cell
        {
            return CommandOutcome::None;
        }

        // What only counts in a mode comes before the chords that start with the same key.
        let of_mode = keybindings.entries().iter().find(|entry| {
            let single = || {
                parse_chord(&entry.shortcut)
                    .is_some_and(|c| c.second.is_none() && c.first == stroke)
            };
            belongs_to_a_mode(&entry.command_id) && can_pick(&entry.command_id) && single()
        });
        if let Some(action) =
            of_mode.and_then(|entry| resolve_command_action(&entry.command_id, commands))
        {
            self.hint = None;
            return CommandOutcome::Action(action);
        }

        // A pending-chord prefix takes precedence over a single-stroke binding on the same key.
        if has_chord_start(stroke, typing, keybindings, commands, can_pick) {
            let text = format!("{} …", format_key_stroke(stroke));
            self.pending = Some((stroke, ctx.now_seconds));
            self.hint = Some(ChordHint {
                text: text.clone(),
                missed: false,
                started_at: ctx.now_seconds,
            });
            return CommandOutcome::ChordPending {
                first: stroke,
                hint: text,
            };
        }

        if let Some(action) = match_chord(stroke, None, keybindings, commands, ctx, can_pick) {
            self.hint = None;
            return CommandOutcome::Action(action);
        }

        // Clear any lingering waiting hint once an unmatched stroke arrives.
        if self.hint.as_ref().is_some_and(|h| !h.missed) {
            self.hint = None;
        }
        CommandOutcome::None
    }
}

/// Whether an action works on the text of the file in front. Behind a scene nobody would see what it changes there.
pub(super) fn changes_the_code(action: &AppAction) -> bool {
    match action {
        AppAction::Undo | AppAction::Redo | AppAction::FormatActive => true,
        AppAction::RunCommand(id) => match canonical_command_id(id) {
            "edit.find_in_files" | "edit.replace_in_files" => false,
            "lsp.format_document" | "lsp.rename" | "lsp.code_actions" => true,
            "lsp.fix_all" | "lsp.organize_imports" | "hidl.fix_all_performance" => true,
            id => id.starts_with("edit."),
        },
        _ => false,
    }
}

/// The commands whose keys mean something else, or nothing, outside of their mode.
fn belongs_to_a_mode(command_id: &str) -> bool {
    matches!(
        command_id,
        "engine.run"
            | "engine.step"
            | "engine.pause_resume"
            | "notebook.run_cell"
            | "notebook.run_and_next"
            | "notebook.run_and_insert"
            | "sql.run"
            | "ai.accept"
            | "ai.retry"
            | "dawn.macro_replay"
    )
}

/// Where the keys of a command count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyPlace {
    #[default]
    Everywhere,
    Code,
    Engine,
    Designer,
    Notebook,
    Sql,
    Preview,
    /// The workspace of the terminal.
    Terminal,
    /// While a program is debugged.
    Debugging,
    /// While the search in all files has hits.
    Hits,
    /// While an edit of the AI waits for an answer. It ends when another tab comes to the front.
    AiEdit,
    /// Once a macro is recorded.
    Macro,
}

impl KeyPlace {
    /// The place in words, nothing for everywhere.
    pub const fn says(self) -> &'static str {
        match self {
            Self::Everywhere => "",
            Self::Code => "in code",
            Self::Engine => "in Engine",
            Self::Designer => "in the designer",
            Self::Notebook => "in a notebook",
            Self::Sql => "in a SQL file",
            Self::Preview => "in a preview",
            Self::Terminal => "in the terminal",
            Self::Debugging => "while debugging",
            Self::Hits => "with search results",
            Self::AiEdit => "during an AI edit",
            Self::Macro => "with a recorded macro",
        }
    }

    /// Only one of these is in front at a time.
    const fn is_in_front(self) -> bool {
        use KeyPlace::{AiEdit, Code, Designer, Engine, Notebook, Preview, Sql, Terminal};
        matches!(self, Code | Engine | Designer | Notebook | Sql | Preview | Terminal | AiEdit)
    }

    /// Whether a key can mean something in both places at once.
    pub fn meets(self, other: Self) -> bool {
        // The edit stands in the code.
        let is_in_the_code = |one, other| one == Self::AiEdit && other == Self::Code;
        self == other
            || is_in_the_code(self, other)
            || is_in_the_code(other, self)
            || !(self.is_in_front() && other.is_in_front())
    }
}

/// Where the keys of `command` count, as [`is_command_available`] has it.
pub fn key_place(command: &str) -> KeyPlace {
    let id = canonical_command_id(command);
    let (group, _) = id.split_once('.').unwrap_or((id, ""));
    match id {
        "edit.find_in_files" | "edit.replace_in_files" => KeyPlace::Everywhere,
        "go.line" | "go.symbol" => KeyPlace::Code,
        "search.next_result" | "search.previous_result" => KeyPlace::Hits,
        "dusk.page" => KeyPlace::Terminal,
        // It opens the designer.
        "designer.toggle" | "designer.side_by_side" => KeyPlace::Everywhere,
        "debug.stop" | "debug.restart" | "debug.detach" | "debug.step_back" | "debug.reverse_continue" | "debug.step_over"
        | "debug.step_into" | "debug.step_out" | "debug.run_to_cursor" | "debug.copy_call_stack" => KeyPlace::Debugging,
        _ if belongs_to_a_mode(id) => match group {
            "engine" => KeyPlace::Engine,
            "notebook" => KeyPlace::Notebook,
            "sql" => KeyPlace::Sql,
            "dawn" => KeyPlace::Macro,
            _ => KeyPlace::AiEdit,
        },
        _ => match group {
            "edit" | "lsp" => KeyPlace::Code,
            "designer" => KeyPlace::Designer,
            "preview" => KeyPlace::Preview,
            _ if id.starts_with("dawn.carets") => KeyPlace::Code,
            _ => KeyPlace::Everywhere,
        },
    }
}

/// Whether nobody can say which of two commands with the same keys is meant. One that counts in a place of its own goes first there.
pub fn keys_clash(one: &str, other: &str) -> bool {
    // The workspace of the terminal looks for its own keys first.
    let has_its_own = |command: &str| belongs_to_a_mode(command) || key_place(command) == KeyPlace::Terminal;
    let rank = |command: &str| (!has_its_own(command), !is_conditional_command(command));
    key_place(one).meets(key_place(other)) && rank(one) == rank(other)
}

/// Default availability guard matching C# `IsEnabled` / `IsVisible` checks for built-in commands.
pub fn is_command_available(ctx: CommandContext, command_id: &str) -> bool {
    let canonical = canonical_command_id(command_id);
    // Keep Ctrl+Z / Ctrl+Y owned by the focused editor, find bar, or text input.
    // Escape closes the suggestions or ends a snippet before it gives up the carets, and the text knows that order.
    if canonical == "edit.collapse_carets" && ctx.editor_focused {
        return false;
    }
    if matches!(canonical, "edit.undo" | "edit.redo")
        && (ctx.editor_focused || ctx.find_bar_focused || ctx.text_focused)
    {
        return false;
    }
    match canonical {
        // The Engine workspace has a scene to save.
        "file.save" | "file.save_as" => ctx.has_active_document || ctx.engine_active,
        "file.save_without_formatting" | "file.encoding" | "encoding.reopen" | "encoding.save" => {
            ctx.has_active_document && !ctx.engine_active
        }
        "file.close_folder" | "workspace.save_as" => ctx.has_folder,
        // The scene lies over the text of the file and has its own way back.
        "edit.undo"
        | "edit.redo"
        | "edit.find_in_file"
        | "edit.replace_in_file"
        | "lsp.format_document"
        | "lsp.format_selection"
        | "lsp.trigger_completion"
        | "lsp.code_actions"
        | "lsp.fix_all"
        | "lsp.organize_imports"
        | "hidl.fix_all_performance" => ctx.has_active_document && !ctx.engine_active,
        "file.revert"
        | "file.close_tab"
        | "go.line"
        | "go.symbol"
        | "lsp.go_to_definition"
        | "lsp.go_to_implementation"
        | "lsp.go_to_declaration"
        | "lsp.go_to_type_definition"
        | "lsp.find_references"
        | "go.recent_tab"
        | "go.recent_tab_back"
        | "go.next_tab"
        | "go.prev_tab" => ctx.has_active_document,
        "debug.stop" | "debug.restart" => ctx.is_debugging || ctx.game_running,
        "search.next_result" | "search.previous_result" => ctx.has_results,
        // The file tree, the designer and tables rename with the same key.
        "lsp.rename" | "lsp.hover" => ctx.editor_focused,
        // The fields for text use these keys to move by words.
        "places.back" | "places.forward" | "editor.split" | "editor.split_down" => {
            !ctx.find_bar_focused && !ctx.text_focused
        }
        // Someone who types into a box or walks through the tree does not mean the text of the file.
        "edit.find_in_files" | "edit.replace_in_files" => true,
        id if id.starts_with("edit.") || id.starts_with("dawn.carets") => ctx.editor_focused,
        id if belongs_to_a_mode(id) => match id.split('.').next() {
            Some("engine") => ctx.engine_active,
            Some("notebook") => ctx.notebook_active,
            // An edit of the AI in the file is accepted with the same keys.
            Some("sql") => ctx.sql_active && !ctx.ai_editing,
            Some("dawn") => ctx.macro_ready,
            _ => ctx.ai_editing,
        },
        "debug.detach"
        | "debug.step_back"
        | "debug.reverse_continue"
        | "debug.step_over"
        | "debug.step_into"
        | "debug.step_out"
        | "debug.run_to_cursor"
        | "debug.copy_call_stack" => ctx.is_debugging,
        id if key_place(id) == KeyPlace::Designer => ctx.designer_active,
        _ => true,
    }
}

/// Resolve a `Keybindings` command ID (or catalog/Tools ID alias) to its live [`AppAction`].
pub fn resolve_command_action(
    command_id: &str,
    commands: &[CommandDescriptor],
) -> Option<AppAction> {
    if let Some(found) = commands.iter().find(|c| c.id == command_id) {
        return Some(found.action.clone());
    }
    for alias in command_id_aliases(command_id)
        .iter()
        .chain(&[canonical_command_id(command_id)])
    {
        if let Some(found) = commands.iter().find(|c| c.id == *alias) {
            return Some(found.action.clone());
        }
    }
    match command_id {
        "menus.shortcuts" => Some(AppAction::RunCommand("open_shortcuts".to_string())),
        // Extension commands and views are not in the catalog; the extension host routes them
        // by id (`ext:<extension>:<command>`, `ext-view:<extension>:<view>`).
        id if is_extension_command_id(id) => Some(AppAction::RunCommand(id.to_string())),
        _ => None,
    }
}

/// Whether `action`, for example of a menu, does what `known` does, also under another name of the same command.
pub fn is_same_command(known: &CommandDescriptor, action: &AppAction) -> bool {
    let AppAction::RunCommand(id) = action else { return known.action == *action };
    let of_terminal = id.strip_prefix("terminal:").zip(known.id.strip_prefix("terminal."));
    known.action == *action
        || known.id == id.as_str()
        || known.id == canonical_command_id(id)
        || of_terminal.is_some_and(|(mine, theirs)| mine == theirs)
}

/// Whether `command_id` names an extension command (`ext:`), a view (`ext-view:`) or the question whether it may run.
pub fn is_extension_command_id(command_id: &str) -> bool {
    command_id
        .strip_prefix("ext:")
        .or_else(|| command_id.strip_prefix("ext-view:"))
        .or_else(|| command_id.strip_prefix(crate::extensions::ASK_FOR_TRUST))
        .is_some_and(|rest| !rest.is_empty())
}

/// Look up the active shortcut string in `keybindings` for a command ID (checking aliases).
pub(super) fn shortcut_for_command_id<'a>(command_id: &str, keybindings: &'a Keybindings) -> Option<&'a str> {
    if let Some(s) = keybindings.shortcut_of(command_id) {
        return Some(s);
    }
    for alias in command_id_aliases(command_id) {
        if let Some(s) = keybindings.shortcut_of(alias) {
            return Some(s);
        }
    }
    None
}

impl HexApp {
    /// `text` with the keys that `command` has now in place of `{keys}`. If it has none, the brackets or the sentence they stand in
    /// go too.
    pub(super) fn with_keys(&self, text: &str, command: &str) -> String {
        let keybindings = self.keybindings.borrow();
        let keys = shortcut_for_command_id(command, &keybindings).filter(|keys| !keys.is_empty());
        said_with_keys(text, keys.map(keys_shown).as_deref())
    }
}

fn said_with_keys(text: &str, keys: Option<&str>) -> String {
    let Some((before, after)) = text.split_once("{keys}") else { return text.to_owned() };
    if let Some(keys) = keys {
        return format!("{before}{keys}{after}");
    }
    if let (Some((before, _)), Some((_, after))) = (before.rsplit_once(" ("), after.split_once(')')) {
        return format!("{before}{after}");
    }
    // Without its keys the sentence says nothing.
    let after = after.find(". ").map_or("", |at| &after[at + 1..]);
    match before.rfind([',', '.', ':']) {
        Some(at) => format!("{}{after}", &before[..at]),
        None => after.trim_start().to_owned(),
    }
}

fn menu_command_id(menu_id: u64) -> Option<&'static str> {
    Some(match menu_id {
        cmd_id::NEW_FILE => "file.new",
        cmd_id::OPEN_FILE => "file.open",
        cmd_id::OPEN_FOLDER => "file.open_folder",
        cmd_id::SAVE => "file.save",
        cmd_id::SAVE_AS => "file.save_as",
        cmd_id::SAVE_ALL => "file.save_all",
        cmd_id::REVERT => "file.revert",
        cmd_id::CLOSE_TAB => "file.close_tab",
        cmd_id::QUIT => "app.quit",
        cmd_id::UNDO => "edit.undo",
        cmd_id::REDO => "edit.redo",
        cmd_id::FIND_IN_FILE => "edit.find_in_file",
        cmd_id::REPLACE_IN_FILE => "edit.replace_in_file",
        cmd_id::FIND_IN_FILES => "edit.find_in_files",
        cmd_id::REPLACE_IN_FILES => "edit.replace_in_files",
        cmd_id::FORMAT_DOCUMENT => "lsp.format_document",
        cmd_id::TRIGGER_COMPLETION => "lsp.trigger_completion",
        cmd_id::COMMAND_PALETTE => "view.command_palette",
        cmd_id::QUICK_OPEN => "view.quick_open",
        cmd_id::TOGGLE_SIDEBAR => "view.toggle_sidebar",
        cmd_id::TOGGLE_BOTTOM => "view.toggle_bottom",
        cmd_id::SHOW_EXPLORER => "view.explorer",
        cmd_id::SHOW_SEARCH => "view.search",
        cmd_id::SHOW_VCS => "view.vcs",
        cmd_id::SHOW_TOOLS => "view.tools",
        cmd_id::SHOW_SETTINGS => "view.settings",
        cmd_id::ZOOM_IN => "view.zoom_in",
        cmd_id::ZOOM_OUT => "view.zoom_out",
        cmd_id::ZOOM_RESET => "view.zoom_reset",
        cmd_id::REFRESH_VCS => "vcs.refresh",
        cmd_id::NEXT_TAB => "go.next_tab",
        cmd_id::PREV_TAB => "go.prev_tab",
        cmd_id::GO_TO_LINE => "go.line",
        cmd_id::GO_TO_SYMBOL => "go.symbol",
        cmd_id::GO_TO_ALL => "go.all",
        cmd_id::GO_TO_DEFINITION => "lsp.go_to_definition",
        cmd_id::FIND_REFERENCES => "lsp.find_references",
        cmd_id::SHOW_CALLERS => "editor.callers",
        cmd_id::SHOW_CALLED => "editor.called",
        cmd_id::REFRESH_WORKSPACE => "workspace.refresh",
        cmd_id::NEW_TERMINAL => "terminal.new",
        cmd_id::SHOW_TERMINAL => "panel.terminal",
        cmd_id::SHOW_PROBLEMS => "panel.problems",
        cmd_id::SHOW_OUTPUT => "panel.output",
        _ => return None,
    })
}

pub(crate) fn canonical_command_id(command_id: &str) -> &str {
    match command_id {
        "welcome.open_folder" => "file.open_folder",
        "documents.close" => "file.close_tab",
        "settings_window.open" => "view.settings",
        "file.exit" => "app.quit",
        "edit.find" | "code_findbar.find" => "edit.find_in_file",
        "code_findbar.replace" => "edit.replace_in_file",
        "designer_selection.zoom_in" => "designer.zoom_in",
        "designer_selection.zoom_out" => "designer.zoom_out",
        "code.collapse_to_definitions" => "edit.fold_all",
        "code.toggle_all_outlining" => "edit.toggle_all_folds",
        "code.duplicate_line" => "edit.duplicate_line",
        "code.add_next_occurrence" => "edit.add_next_occurrence",
        "code.select_all_occurrences" => "edit.select_all_occurrences",
        "code.copy_line_up" => "edit.copy_line_up",
        "code.copy_line_down" => "edit.copy_line_down",
        "code.toggle_comment" => "edit.toggle_comment",
        "code.go_to_bracket" => "edit.go_to_bracket",
        "code.next_problem" => "dawn.next_problem",
        "code.rename_symbol" => "lsp.rename",
        "code_server.show_hover" => "lsp.hover",
        "tests.show" => "test.explorer",
        "menus.split_editor" => "editor.split",
        "menus.tab_moves_focus" => "view.toggle_tab_moves_focus",
        "menus.shortcuts" => "open_shortcuts",
        "find_menu.find_in_files" => "edit.find_in_files",
        "find_menu.replace_in_files" => "edit.replace_in_files",
        "find_menu.go_to_line" => "go.line",
        "find_menu.go_to_symbol" => "go.symbol",
        "go_to_all.command" => "go.all",
        "code_server.format_document" => "lsp.format_document",
        "code_server.trigger_completion" => "lsp.trigger_completion",
        "code_server.go_to_definition" => "lsp.go_to_definition",
        "code_server.quick_fix" => "lsp.code_actions",
        "code_server.find_references" => "lsp.find_references",
        "find_menu.go_to_file" => "view.quick_open",
        "menus.command_palette" => "view.command_palette",
        "view.toggle_panel" => "view.toggle_bottom",
        "menus.explorer" => "view.explorer",
        "menus.source_control" => "view.vcs",
        "menus.terminal" => "panel.terminal",
        "menus.problems" => "panel.problems",
        "menus.output" => "panel.output",
        "tabs.next" => "go.next_tab",
        "tabs.prev" => "go.prev_tab",
        other => other,
    }
}

fn command_id_aliases(command_id: &str) -> &'static [&'static str] {
    match command_id {
        "file.open_folder" => &["welcome.open_folder"],
        "welcome.open_folder" => &["file.open_folder"],
        "file.close_tab" => &["documents.close"],
        "documents.close" => &["file.close_tab"],
        "view.settings" => &["settings_window.open"],
        "settings_window.open" => &["view.settings"],
        "app.quit" => &["file.exit"],
        "file.exit" => &["app.quit"],
        "edit.find_in_file" => &["edit.find", "code_findbar.find"],
        "edit.find" => &["edit.find_in_file", "code_findbar.find"],
        "code_findbar.find" => &["edit.find_in_file", "edit.find"],
        "edit.replace_in_file" => &["code_findbar.replace"],
        "code_findbar.replace" => &["edit.replace_in_file"],
        "edit.find_in_files" => &["find_menu.find_in_files"],
        "find_menu.find_in_files" => &["edit.find_in_files"],
        "edit.replace_in_files" => &["find_menu.replace_in_files"],
        "find_menu.replace_in_files" => &["edit.replace_in_files"],
        "go.line" => &["find_menu.go_to_line"],
        "find_menu.go_to_line" => &["go.line"],
        "go.symbol" => &["find_menu.go_to_symbol"],
        "find_menu.go_to_symbol" => &["go.symbol"],
        "go.all" => &["go_to_all.command"],
        "go_to_all.command" => &["go.all"],
        "lsp.format_document" => &["code_server.format_document"],
        "code_server.format_document" => &["lsp.format_document"],
        "lsp.trigger_completion" => &["code_server.trigger_completion"],
        "code_server.trigger_completion" => &["lsp.trigger_completion"],
        "lsp.go_to_definition" => &["code_server.go_to_definition"],
        "lsp.code_actions" => &["code_server.quick_fix"],
        "code_server.quick_fix" => &["lsp.code_actions"],
        "code_server.go_to_definition" => &["lsp.go_to_definition"],
        "lsp.find_references" => &["code_server.find_references"],
        "code_server.find_references" => &["lsp.find_references"],
        "view.quick_open" => &["find_menu.go_to_file"],
        "find_menu.go_to_file" => &["view.quick_open"],
        "open_shortcuts" => &["menus.shortcuts"],
        "menus.shortcuts" => &["open_shortcuts"],
        "view.command_palette" => &["menus.command_palette"],
        "menus.command_palette" => &["view.command_palette"],
        "view.toggle_bottom" => &["view.toggle_panel"],
        "view.toggle_panel" => &["view.toggle_bottom"],
        "view.explorer" => &["menus.explorer"],
        "menus.explorer" => &["view.explorer"],
        "view.vcs" => &["menus.source_control"],
        "menus.source_control" => &["view.vcs"],
        "panel.terminal" => &["menus.terminal"],
        "menus.terminal" => &["panel.terminal"],
        "panel.problems" => &["menus.problems"],
        "menus.problems" => &["panel.problems"],
        "panel.output" => &["menus.output"],
        "menus.output" => &["panel.output"],
        "go.next_tab" => &["tabs.next"],
        "tabs.next" => &["go.next_tab"],
        "go.prev_tab" => &["tabs.prev"],
        "tabs.prev" => &["go.prev_tab"],
        _ => &[],
    }
}

/// Priority tuple mirroring C# `DawnScene.KeysWindow.When.InKeyOrder`:
/// conditional commands first, then user overrides, then source order.
fn entry_priority(entry: &KeyBindingEntry, order: usize) -> (u8, u8, usize) {
    let conditional_rank = if is_conditional_command(&entry.command_id) {
        0
    } else {
        1
    };
    let source_rank = match entry.source {
        KeySource::User => 0,
        KeySource::Default => 1,
    };
    (conditional_rank, source_rank, order)
}

fn is_conditional_command(command_id: &str) -> bool {
    // Preview and designer commands only make sense with a matching document in front.
    let id = canonical_command_id(command_id);
    if id.starts_with("preview.") || id.starts_with("designer.") {
        return true;
    }
    matches!(
        canonical_command_id(command_id),
        "file.save"
            | "file.save_as"
            | "file.revert"
            | "file.close_tab"
            | "edit.undo"
            | "edit.redo"
            | "edit.find_in_file"
            | "edit.replace_in_file"
            | "go.line"
            | "go.symbol"
            | "lsp.format_document"
            | "lsp.trigger_completion"
            | "lsp.go_to_definition"
            | "lsp.go_to_implementation"
            | "lsp.go_to_declaration"
            | "lsp.go_to_type_definition"
            | "lsp.code_actions"
            | "lsp.find_references"
            | "go.recent_tab"
            | "go.recent_tab_back"
            | "go.next_tab"
            | "go.prev_tab"
            | "debug.stop"
            | "debug.restart"
            | "debug.detach"
            | "debug.step_back"
            | "debug.reverse_continue"
            | "debug.step_over"
            | "debug.step_into"
            | "debug.step_out"
            | "debug.run_to_cursor"
            | "debug.copy_call_stack"
    )
}

fn is_available_entry(
    command_id: &str,
    commands: &[CommandDescriptor],
    can_pick: &impl Fn(&str) -> bool,
) -> Option<AppAction> {
    if !can_pick(command_id) {
        return None;
    }
    resolve_command_action(command_id, commands)
}

fn extra_chord_tables(
    keybindings: &Keybindings,
) -> impl Iterator<Item = (&'static str, &'static str)> {
    let vs = if keybindings.visual_studio_layer_on() {
        VISUAL_STUDIO_EXTRAS
    } else {
        &[]
    };
    DEFAULT_EXTRAS.iter().chain(vs.iter()).copied()
}

fn has_chord_start(
    first: KeyStroke,
    typing: bool,
    keybindings: &Keybindings,
    commands: &[CommandDescriptor],
    can_pick: &impl Fn(&str) -> bool,
) -> bool {
    for entry in keybindings.entries() {
        if entry.shortcut.is_empty() {
            continue;
        }
        if typing && !entry.while_typing {
            continue;
        }
        let Some(chord) = parse_chord(&entry.shortcut) else {
            continue;
        };
        if chord.second.is_some()
            && chord.first == first
            && is_available_entry(&entry.command_id, commands, can_pick).is_some()
        {
            return true;
        }
    }

    for (cmd_id, written) in extra_chord_tables(keybindings) {
        let Some(chord) = parse_chord(written) else {
            continue;
        };
        if chord.second.is_some()
            && chord.first == first
            && is_available_entry(cmd_id, commands, can_pick).is_some()
        {
            return true;
        }
    }

    false
}

fn match_chord(
    first: KeyStroke,
    second: Option<KeyStroke>,
    keybindings: &Keybindings,
    commands: &[CommandDescriptor],
    ctx: CommandContext,
    can_pick: &impl Fn(&str) -> bool,
) -> Option<AppAction> {
    let target = KeyChord { first, second };
    let typing = ctx.is_typing();
    let is_second = second.is_some();

    let mut best: Option<((u8, u8, usize), AppAction)> = None;
    for (order, entry) in keybindings.entries().iter().enumerate() {
        if entry.shortcut.is_empty() {
            continue;
        }
        if typing && !is_second && !entry.while_typing {
            continue;
        }
        let Some(chord) = parse_chord(&entry.shortcut) else {
            continue;
        };
        if chord != target {
            continue;
        }
        let Some(action) = is_available_entry(&entry.command_id, commands, can_pick) else {
            continue;
        };
        let rank = entry_priority(entry, order);
        if best.as_ref().is_none_or(|(best_rank, _)| rank < *best_rank) {
            best = Some((rank, action));
        }
    }
    if let Some((_, action)) = best {
        return Some(action);
    }

    // Secondary chord/shortcut tables owned by `settings::keybindings`.
    for (cmd_id, written) in extra_chord_tables(keybindings) {
        let Some(chord) = parse_chord(written) else {
            continue;
        };
        if chord != target {
            continue;
        }
        if let Some(action) = is_available_entry(cmd_id, commands, can_pick) {
            return Some(action);
        }
    }

    None
}

fn find_bar_owns_stroke(stroke: KeyStroke) -> bool {
    match stroke.key {
        Key::Escape | Key::Tab | Key::F3 => !stroke.control && !stroke.alt,
        Key::Enter | Key::KeypadEnter => {
            (!stroke.control && !stroke.alt) || (stroke.alt && !stroke.shift)
        }
        Key::F | Key::H => stroke.control && !stroke.shift && !stroke.alt,
        Key::Z | Key::Y => stroke.control && !stroke.alt,
        Key::C | Key::W | Key::R => stroke.alt && !stroke.control && !stroke.shift,
        _ => false,
    }
}

/// Whether a key types a character when held without Ctrl or Alt (mirrors `horizon-ui` and
/// C# `DawnScene.Keys.TypesNothing`).
fn types_text(key: Key) -> bool {
    !matches!(
        key,
        Key::Escape
            | Key::Up
            | Key::Down
            | Key::Left
            | Key::Right
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Insert
            | Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
            | Key::F13
            | Key::F14
            | Key::F15
            | Key::F16
            | Key::F17
            | Key::F18
            | Key::F19
            | Key::F20
            | Key::F21
            | Key::F22
            | Key::F23
            | Key::F24
            | Key::F25
            | Key::Menu
            | Key::Unknown
    ) && !key.is_modifier()
}

/// Poll global IDE keyboard shortcuts from the current frame's `InputState`.
///
/// Compatibility wrapper for callers that have not yet migrated to [`CommandRouter`] and
/// [`Keybindings`]. Edit-local keys (`Ctrl+Z`, `Ctrl+Y`, `Ctrl+H`, `F3`) are intentionally
/// left to focused text/editor/find widgets so global dispatch cannot steal them.
pub fn poll_global_shortcut(input: &InputState) -> Option<AppAction> {
    let ctrl = input.down(Key::ControlLeft)
        || input.down(Key::ControlRight)
        || input.down(Key::SuperLeft)
        || input.down(Key::SuperRight);
    let shift = input.down(Key::ShiftLeft) || input.down(Key::ShiftRight);
    let alt = input.down(Key::AltLeft) || input.down(Key::AltRight);

    if !ctrl {
        if alt {
            if shift && input.pressed(Key::F) {
                return Some(AppAction::FormatActive);
            }
            if !shift && input.pressed(Key::F4) {
                return Some(AppAction::Quit);
            }
            if input.pressed(Key::F12) {
                let peek = if shift {
                    "editor.peek_references"
                } else {
                    "editor.peek_definition"
                };
                return Some(AppAction::RunCommand(peek.to_string()));
            }
            if !shift && input.pressed(Key::F8) {
                return Some(AppAction::RunCommand("editor.peek_problem".to_string()));
            }
            return None;
        }
        if !shift && input.pressed(Key::F1) {
            return Some(AppAction::ToggleCommandPalette);
        }
        if input.pressed(Key::F5) {
            return Some(AppAction::RunCommand(
                if shift {
                    "debug.stop"
                } else {
                    "debug.continue"
                }
                .to_string(),
            ));
        }
        if !shift && input.pressed(Key::F9) {
            return Some(AppAction::RunCommand("debug.toggle_breakpoint".to_string()));
        }
        if !shift && input.pressed(Key::F10) {
            return Some(AppAction::RunCommand("debug.step_over".to_string()));
        }
        if input.pressed(Key::F11) {
            return Some(AppAction::RunCommand(
                if shift {
                    "debug.step_out"
                } else {
                    "debug.step_into"
                }
                .to_string(),
            ));
        }
        if input.pressed(Key::F12) {
            return Some(if shift {
                AppAction::FindReferences
            } else {
                AppAction::GoToDefinition
            });
        }
        return None;
    }

    if shift && !alt {
        if input.pressed(Key::P) {
            return Some(AppAction::ToggleCommandPalette);
        }
        if input.pressed(Key::O) {
            // C# `Outline`: the Structure view (Go to Symbol is the picker's `@`).
            return Some(AppAction::RunCommand("dawn.outline".to_string()));
        }
        if input.pressed(Key::Period) {
            return Some(AppAction::OpenGoToSymbol);
        }
        if input.pressed(Key::S) {
            return Some(AppAction::SaveAll);
        }
        if input.pressed(Key::B) {
            return Some(AppAction::RunCommand("tasks.run_build_task".to_string()));
        }
        if input.pressed(Key::E) {
            return Some(AppAction::ShowSidebarView(SidebarView::Explorer));
        }
        if input.pressed(Key::F) {
            return Some(AppAction::OpenFindInFiles);
        }
        if input.pressed(Key::H) {
            return Some(AppAction::ReplaceInFiles);
        }
        if input.pressed(Key::G) {
            return Some(AppAction::ShowSidebarView(SidebarView::SourceControl));
        }
        if input.pressed(Key::F5) {
            return Some(AppAction::RunCommand("debug.restart".to_string()));
        }
        if input.pressed(Key::GraveAccent) {
            return Some(AppAction::NewTerminal);
        }
        if input.pressed(Key::Tab) {
            return Some(AppAction::PrevTab);
        }
        return None;
    }

    if alt && !shift {
        if input.pressed(Key::O) {
            return Some(AppAction::OpenFolderDialog);
        }
        if input.pressed(Key::N) {
            return Some(AppAction::RunCommand("dawn.new_scratchpad_in".to_string()));
        }
        return None;
    }

    if !shift && !alt {
        if input.pressed(Key::N) {
            // C# `NewScratchpad`; New File has no key.
            return Some(AppAction::RunCommand("dawn.new_scratchpad".to_string()));
        }
        if input.pressed(Key::O) {
            return Some(AppAction::OpenFileDialog);
        }
        if input.pressed(Key::S) {
            return Some(AppAction::SaveActive);
        }
        if input.pressed(Key::W) {
            return Some(AppAction::CloseActiveTab);
        }
        if input.pressed(Key::B) {
            return Some(AppAction::ToggleSidebar);
        }
        if input.pressed(Key::F) {
            return Some(AppAction::FindInFile);
        }
        if input.pressed(Key::H) {
            return Some(AppAction::ReplaceInFile);
        }
        if input.pressed(Key::G) {
            return Some(AppAction::OpenGoToLine);
        }
        if input.pressed(Key::T) {
            return Some(AppAction::GoToAll);
        }
        if input.pressed(Key::F5) {
            return Some(AppAction::RunCommand("run.without_debugging".to_string()));
        }
        if input.pressed(Key::J) {
            return Some(AppAction::ToggleBottomPanel);
        }
        if input.pressed(Key::GraveAccent) {
            return Some(AppAction::ToggleOrFocusTerminal);
        }
        if input.pressed(Key::Space) {
            return Some(AppAction::TriggerCompletion);
        }
        if input.pressed(Key::P) {
            return Some(AppAction::OpenQuickOpen);
        }
        if input.pressed(Key::Comma) {
            return Some(AppAction::OpenSettings);
        }
        if input.pressed(Key::Equal) {
            return Some(AppAction::ZoomIn);
        }
        if input.pressed(Key::Minus) {
            return Some(AppAction::ZoomOut);
        }
        if input.pressed(Key::Number0) {
            return Some(AppAction::ZoomReset);
        }
        if input.pressed(Key::F9) {
            return Some(AppAction::RunCommand(
                "debug.toggle_breakpoint_enabled".to_string(),
            ));
        }
        if input.pressed(Key::F10) {
            return Some(AppAction::RunCommand("debug.run_to_cursor".to_string()));
        }
        if input.pressed(Key::Tab) {
            return Some(AppAction::NextTab);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_game_can_be_stopped_and_started_again_without_a_debug_session() {
        let idle = CommandContext::default();
        assert!(!is_command_available(idle, "debug.stop"));
        assert!(!is_command_available(idle, "debug.restart"));
        let game = CommandContext {
            game_running: true,
            ..idle
        };
        assert!(is_command_available(game, "debug.stop"));
        assert!(!is_command_available(game, "debug.step_over"));
        assert!(is_command_available(game, "debug.restart"));
    }
}
