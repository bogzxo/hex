//! The menus of the layout designer and of a notebook, which are on the bar while one is on screen.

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
