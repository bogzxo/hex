//! The menus of a right click on the text, on a tab and in the terminal.

use horizon_ui::menus::MenuEntries;

use super::row::{KeysOf, Row, does, entries_of, line, opens, run};
use super::state::MenuState;
use crate::bridge::AppAction;

/// The menu of the text: what the name under the pointer is, the clipboard, and what else belongs to this line.
#[must_use]
pub fn of_editor(state: &MenuState, keys_of: KeysOf<'_, AppAction>) -> MenuEntries<AppAction> {
    let file = &state.file;
    let symbol = |row: Row| row.only_if(file.has_symbols);
    let selected = |row: Row| row.off_unless(file.has_selection, "nothing is selected");
    let ai = |label: &str, id: &str| run(label, id);
    let rows = vec![
        symbol(does("Go to Definition", AppAction::GoToDefinition)),
        symbol(run("Peek Definition", "editor.peek_definition")),
        symbol(does("Find All References", AppAction::FindReferences)),
        symbol(run("Rename Symbol...", "lsp.rename")),
        symbol(run("Quick Fix or Refactor...", "lsp.code_actions")),
        line(),
        selected(run("Cut", "edit.cut")),
        selected(run("Copy", "edit.copy")),
        run("Paste", "edit.paste"),
        line(),
        run("Toggle Breakpoint", "debug.toggle_breakpoint").only_if(file.has_symbols && file.has_path),
        run("Run Tests Here", "test.run_here").only_if(file.has_symbols && file.has_path && !state.tests.is_running),
        line(),
        opens(
            "AI",
            vec![
                ai("Edit...", "ai.edit"),
                line(),
                ai("Fix Problems Here", "ai.action_fix"),
                ai("Add Documentation Comments", "ai.action_document"),
                ai("Simplify", "ai.action_simplify"),
                ai("Add Error Handling", "ai.action_errors"),
                ai("Make It Faster", "ai.action_faster"),
            ],
        )
        .only_if(!state.agents.is_off),
    ];
    entries_of(rows, keys_of)
}

/// What a row of the menu of a tab does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabMenuAction {
    /// Close the tab, asking about unsaved work first.
    Close,
    /// Close every other tab but the pinned ones.
    CloseOthers,
    /// Close the tabs behind this one but the pinned ones.
    CloseRight,
    /// Close the tabs with nothing to save, but the pinned ones.
    CloseSaved,
    /// Close every tab but the pinned ones.
    CloseAll,
    /// Keep the tab, which the next file would take over.
    KeepOpen,
    /// Pin the tab, or unpin it.
    TogglePin,
    /// Open the tab beside the active one.
    OpenToSide,
    CopyPath,
    /// Copy the file's path from the folder that is open.
    CopyRelativePath,
    /// Show the file in the explorer of the system.
    Reveal,
}

impl TabMenuAction {
    /// The command that does the same with the active tab, for its keys.
    #[must_use]
    pub const fn command(self) -> &'static str {
        match self {
            Self::Close => "file.close_tab",
            Self::CloseOthers => "documents.close_others",
            Self::CloseRight => "documents.close_right",
            Self::CloseSaved => "documents.close_saved",
            Self::CloseAll => "documents.close_all",
            Self::KeepOpen => "documents.keep_open",
            Self::TogglePin => "documents.pin",
            Self::OpenToSide => "editor.split",
            Self::CopyPath => "file.copy_path",
            Self::CopyRelativePath => "file.copy_relative_path",
            Self::Reveal => "file.reveal",
        }
    }
}

/// How things stand with the tab that was clicked and with the others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TabMenuFacts {
    pub pinned: bool,
    /// The next file that is looked at takes the tab over, so there is a row to keep it.
    pub preview: bool,
    /// It is a file on the disk, not a new one without a path.
    pub has_path: bool,
    /// It can be opened beside the active one. The active one is then shown twice.
    pub can_open_to_side: bool,
    pub has_others: bool,
    /// At least one tab is to the right of this one.
    pub has_right: bool,
    /// At least one tab, this one or another, has nothing to save and isn't pinned.
    pub has_saved: bool,
}

#[must_use]
pub fn of_tab(facts: TabMenuFacts, keys_of: KeysOf<'_, TabMenuAction>) -> MenuEntries<TabMenuAction> {
    use TabMenuAction as Do;
    let on_disk = |row: Row<Do>| row.off_unless(facts.has_path, "not saved yet");
    let rows = vec![
        does("Close", Do::Close),
        does("Close Others", Do::CloseOthers).off_unless(facts.has_others, "no other tab"),
        does("Close to the Right", Do::CloseRight).off_unless(facts.has_right, "it is the last one"),
        does("Close Saved", Do::CloseSaved).off_unless(facts.has_saved, "none is saved"),
        does("Close All", Do::CloseAll),
        line(),
        does("Keep Open", Do::KeepOpen).only_if(facts.preview),
        does(if facts.pinned { "Unpin" } else { "Pin" }, Do::TogglePin),
        does("Open to the Side", Do::OpenToSide).off_unless(facts.can_open_to_side, "it is there already"),
        line(),
        on_disk(does("Copy Path", Do::CopyPath)),
        on_disk(does("Copy Relative Path", Do::CopyRelativePath)),
        on_disk(does("Reveal in File Explorer", Do::Reveal)),
    ];
    entries_of(rows, keys_of)
}

/// How things stand with the pane that was clicked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalMenu {
    pub has_selection: bool,
    /// The tab has several panes, so one of them can be closed alone.
    pub is_split: bool,
}

/// The menu of the terminal, and of one of its tabs without `pane`.
#[must_use]
pub fn of_terminal(pane: Option<TerminalMenu>, keys_of: KeysOf<'_, AppAction>) -> MenuEntries<AppAction> {
    let in_pane = |row: Row| row.only_if(pane.is_some());
    let facts = pane.unwrap_or_default();
    let rows = vec![
        in_pane(run("Copy", "terminal.copy")).off_unless(facts.has_selection, "nothing is selected"),
        in_pane(run("Paste", "terminal.paste")),
        in_pane(run("Select All", "terminal.select_all")),
        in_pane(run("Find...", "terminal.find")),
        line(),
        in_pane(run("Copy Output of Last Command", "terminal.copy_output")),
        in_pane(run("Clear", "terminal.clear")),
        line(),
        run("New Terminal", "terminal.new"),
        run("Split Right", "terminal.split"),
        run("Split Down", "terminal.split_down"),
        line(),
        run("Rename...", "terminal.rename_tab"),
        run("Close Pane", "terminal.close_pane").only_if(facts.is_split),
        run("Kill Terminal", "terminal.close_tab"),
    ];
    entries_of(rows, keys_of)
}
