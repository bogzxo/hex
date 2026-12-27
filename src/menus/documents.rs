//! The menus of the layout designer and of a notebook, which are on the bar while one is on screen, and those of the terminal
//! workspace, which are there in place of all others.

use super::row::{Row, line, run};

pub(super) fn layout() -> Vec<Row> {
    vec![
        run("Group", "designer.group"),
        run("Ungroup", "designer.ungroup"),
        line(),
        run("Re-anchor on Drop", "designer.toggle_auto_anchor"),
        run("Anchor to Nearest Edge", "designer.anchor_nearest"),
        line(),
        run("Select All", "designer.select_all").named("Select Everything in the Layout"),
        run("Deselect All", "designer.deselect_all"),
        run("Show All Layers", "designer.show_all_layers"),
        run("Unlock All", "designer.unlock_all"),
        run("Show All Hidden", "designer.show_all_hidden"),
        line(),
        run("Edit Text", "designer.edit_text"),
        run("Show Code", "designer.show_code"),
        run("Go to Text", "designer.go_to_text"),
        line(),
        run("Open Comparison Report...", "designer.open_matrix_report"),
        run("Jump to Next Issue", "designer.next_screen_issue"),
    ]
}

/// The keys of a cell are only its own while it is chosen, so the table of keys doesn't have them.
pub(super) fn notebook() -> Vec<Row> {
    vec![
        run("Run Cell", "notebook.run_cell").keys("Ctrl+Enter"),
        run("Run Cell and Select Next", "notebook.run_and_next").keys("Shift+Enter"),
        run("Run Cell and Insert Below", "notebook.run_and_insert").keys("Alt+Enter"),
        run("Run All", "notebook.run_all"),
        run("Run All Above", "notebook.run_above"),
        run("Run All Below", "notebook.run_below"),
        line(),
        run("Add Code Cell Below", "notebook.add_code").keys("B"),
        run("Add Code Cell Above", "notebook.add_code_above").keys("A"),
        run("Add Markdown Cell", "notebook.add_markdown"),
        run("Delete Cell", "notebook.delete_cell").keys("D D"),
        run("Move Cell Up", "notebook.move_up").keys("Ctrl+Shift+Up"),
        run("Move Cell Down", "notebook.move_down").keys("Ctrl+Shift+Down"),
        run("Change to Code", "notebook.to_code").keys("Y"),
        run("Change to Markdown", "notebook.to_markdown").keys("M"),
        run("Change to Raw", "notebook.to_raw").keys("R"),
        line(),
        run("Toggle Output", "notebook.toggle_output").keys("O"),
        run("Copy Output", "notebook.copy_output"),
        run("Clear Outputs", "notebook.clear_outputs"),
        run("Clear All Outputs", "notebook.clear_all"),
        line(),
        run("Restart Kernel", "notebook.restart_kernel"),
        run("Interrupt Kernel", "notebook.interrupt_kernel"),
    ]
}

/// Terminal, View and Help of the terminal workspace.
pub(super) fn terminal_workspace() -> Vec<(&'static str, Vec<Row>)> {
    let terminal = vec![
        run("New Tab", "dusk.new_tab"),
        run("New Tab With...", "dusk.new_tab_with"),
        line(),
        run("Split Right", "dusk.split_right"),
        run("Split Down", "dusk.split_down"),
        run("Close Pane", "dusk.close_pane"),
        line(),
        run("Rename Tab...", "dusk.rename_tab"),
        run("Close Tab", "dusk.close_tab"),
        run("Close Whole Tab", "dusk.close_whole_tab"),
        line(),
        run("Settings File", "dusk.open_settings"),
        run("Keys File", "dusk.open_keys"),
        line(),
        run("Exit", "dusk.quit"),
    ];
    let view = vec![
        run("Command Palette...", "dusk.palette"),
        line(),
        run("Next Theme", "dusk.theme_next"),
        run("Zoom In", "dusk.zoom_in"),
        run("Zoom Out", "dusk.zoom_out"),
        run("Reset Zoom", "dusk.zoom_reset"),
        line(),
        run("Focus Pane Left", "dusk.focus_left"),
        run("Focus Pane Right", "dusk.focus_right"),
        run("Focus Pane Up", "dusk.focus_up"),
        run("Focus Pane Down", "dusk.focus_down"),
        line(),
        run("Output Page", "dusk.page").keys("F6"),
        run("Drop-Down Terminal", "dusk.toggle_quake"),
        run("Back to Code", "dusk.leave").keys("Ctrl+Alt+Shift+D"),
    ];
    let help = vec![run("Keyboard Shortcuts", "dusk.keys"), run("About the Terminal", "dusk.about")];
    vec![("Terminal", terminal), ("View", view), ("Help", help)]
}
