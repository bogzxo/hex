//! The menus of the layout designer and of a notebook, which are on the bar while one is on screen.

use super::row::{Row, line, opens, run};

/// The keys of the canvas are only its own while it has the keyboard, so the table of keys doesn't have them.
pub(super) fn layout() -> Vec<Row> {
    vec![
        run("Select All", "designer.select_all").named("Select All in Layout"),
        run("Deselect All", "designer.deselect_all"),
        line(),
        run("Group in Stack", "designer.group").keys("Ctrl+G"),
        run("Group in Panel", "designer.group_panel").keys("Ctrl+Shift+G"),
        opens(
            "Align",
            vec![
                run("Left", "designer.align_left"),
                run("Horizontal Centers", "designer.align_center_across"),
                run("Right", "designer.align_right"),
                run("Top", "designer.align_top"),
                run("Vertical Centers", "designer.align_center_down"),
                run("Bottom", "designer.align_bottom"),
                line(),
                run("Distribute Horizontally", "designer.distribute_across"),
                run("Distribute Vertically", "designer.distribute_down"),
            ],
        ),
        line(),
        run("Toggle Lock", "designer.toggle_lock").keys("Ctrl+L"),
        run("Unlock All", "designer.unlock_all"),
        run("Toggle Visibility", "designer.toggle_hide"),
        run("Show All", "designer.show_all_hidden"),
        line(),
        run("Check All Screen Sizes", "designer.screen_check"),
        run("Check Text Contrast", "designer.check_contrast"),
        run("Check Bindings", "designer.check_bindings"),
        run("Rename Language Key...", "designer.rename_locale_key"),
        line(),
        run("Show in Code", "designer.show_source"),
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
