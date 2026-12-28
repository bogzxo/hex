//! View: what the window shows, and how large.

use super::{IN_CODE, NO_FILE};
use super::row::{Row, does, line, opens, run};
use super::state::{MenuState, Workspace};
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::theme::{platform_themes, theme_title};

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let side = |label: &str, view| does(label, AppAction::ShowSidebarView(view)).checked(state.side == Some(view));
    let panel = |label: &str, tab, action| does(label, action).checked(state.panel == Some(tab));
    let shows = |tab| AppAction::ShowBottomTab(tab);
    // There the terminals are the panel, and it has the whole window.
    let is_terminal = state.workspace == Workspace::Terminal;
    vec![
        does("Command Palette...", AppAction::ToggleCommandPalette),
        line(),
        side("Explorer", SidebarView::Explorer),
        side("Search", SidebarView::Search),
        side("Source Control", SidebarView::SourceControl),
        side("Run and Debug", SidebarView::Tools),
        run("Tests", "test.explorer").named("Show Tests"),
        run("Outline", "dawn.outline"),
        line(),
        panel("Problems", BottomTab::Problems, shows(BottomTab::Problems)),
        panel("Output", BottomTab::Output, shows(BottomTab::Output)),
        panel("Debug Console", BottomTab::DebugConsole, AppAction::RunCommand("debug.show_console".to_owned())),
        panel("Terminal", BottomTab::Terminal, AppAction::ToggleOrFocusTerminal),
        line(),
        does("Side Bar", AppAction::ToggleSidebar).checked(state.side.is_some()),
        does("Panel", AppAction::ToggleBottomPanel).checked(state.panel.is_some()).off_unless(!is_terminal, IN_CODE),
        line(),
        run("Split Right", "editor.split").named("Split Editor").off_unless(state.file.is_open, NO_FILE),
        run("Split Down", "editor.split_down").named("Split Editor Down").off_unless(state.file.is_open, NO_FILE),
        opens("In the Editor", in_the_editor(state)),
        line(),
        opens("Workspace", workspaces(state)).end(state.workspace.title()),
        opens("Theme", themes(state)).end(theme_title(&state.theme)),
        opens("Zoom", zoom()).end(format!("{} %", state.zoom)),
        run("Full Screen", "view.full_screen").named("Toggle Full Screen").checked(state.is_full_screen),
    ]
}

fn in_the_editor(state: &MenuState) -> Vec<Row> {
    let shows = &state.shows;
    vec![
        run("Word Wrap", "dawn.word_wrap").named("Toggle Word Wrap").checked(shows.word_wrap),
        run("Minimap", "view.toggle_minimap").named("Toggle Minimap").checked(shows.minimap),
        run("Breadcrumbs", "view.toggle_breadcrumbs").named("Toggle Breadcrumbs").checked(shows.breadcrumbs),
        run("Sticky Scroll", "view.toggle_sticky_scroll").named("Toggle Sticky Scroll").checked(shows.sticky_scroll),
        run("Line Numbers", "view.toggle_line_numbers").named("Toggle Line Numbers").checked(shows.line_numbers),
        run("Inlay Hints", "view.toggle_inlay_hints").named("Toggle Inlay Hints").checked(shows.inlay_hints),
        run("Whitespace", "view.toggle_whitespace").named("Toggle Render Whitespace").checked(shows.whitespace),
        line(),
        run("Tab Moves Focus", "view.toggle_tab_moves_focus").named("Toggle Tab Moves Focus").checked(shows.tab_moves_focus),
    ]
}

/// The same four as on the title bar, where the window has room for their names.
fn workspaces(state: &MenuState) -> Vec<Row> {
    let there = &state.workspaces;
    let row = |workspace: Workspace, id: &str| {
        let is_here = state.workspace == workspace;
        run(workspace.title(), id).checked(is_here).only_here()
    };
    vec![
        row(Workspace::Code, "shell.mode.dawn"),
        row(Workspace::Engine, "shell.mode.engine").only_if(there.engine),
        row(Workspace::Agentic, "shell.mode.agentic").only_if(there.agentic),
        row(Workspace::Terminal, "shell.mode.dusk").only_if(there.terminal),
        line(),
        run("Engine in Its Own Window", "engine.pop_out").checked(there.engine_is_out).only_if(there.engine),
    ]
}

fn themes(state: &MenuState) -> Vec<Row> {
    let row = |(key, title): (&'static str, &'static str)| {
        let is_on = key.eq_ignore_ascii_case(&state.theme);
        does(title, AppAction::RunCommand(format!("theme.set:{key}"))).checked(is_on)
    };
    platform_themes().into_iter().map(row).collect()
}

fn zoom() -> Vec<Row> {
    vec![
        does("Zoom In", AppAction::ZoomIn),
        does("Zoom Out", AppAction::ZoomOut),
        does("Reset Zoom", AppAction::ZoomReset),
    ]
}
