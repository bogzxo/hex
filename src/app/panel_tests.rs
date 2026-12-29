//! Every panel ends at its lower edge. What is below it nobody sees, neither the last entry of a list nor the line that
//! somebody types into a full terminal.

use horizon_core::Rect;
use horizon_ui::Ui;
use horizon_ui::lists::TabStripView;
use horizon_ui::theme::Tone;

use super::shortcut_tests::{app, with_a_file};
use super::typing_tests::Window;
use crate::bridge::{AppAction, BottomTab};
use crate::workspace::{ExplorerPanel, QuickLookView};

/// A window with this scale of the screen, and the place where its status bar begins. Panels at the side and at the bottom end there.
pub(super) fn with_an_edge(name: &str, scale: f32) -> (Window, std::path::PathBuf, f32) {
    let (mut window, folder) = with_a_file(&format!("{name}-{scale}"));
    window.0.resize([(1600.0 * scale) as u32, (1000.0 * scale) as u32], scale);
    window.frame();
    let hex = app(&mut window);
    let edge = hex.status_bar.and_then(|bar| hex.ui.bounds(bar)).expect("the status bar").y;
    (window, folder, edge)
}

#[test]
fn the_panels_at_the_bottom_end_at_the_status_bar() {
    for scale in [1.0, 2.0] {
        let (mut window, folder, edge) = with_an_edge("last-line", scale);
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        hex.tools_mount_debug_widgets();
        // Without a shell, the lines come from the test.
        hex.terminal_with(|terminal| terminal.open_tab(None, None, false));
        hex.terminal_reveal();
        window.frame();
        window.comes_to_rest();

        let hex = app(&mut window);
        let ids = hex.tools_state.panel_ids;
        let panels = [
            ("Problems", hex.problems_panel),
            ("Output", hex.output_panel),
            ("Debug Console", ids.console),
            ("the values", ids.values),
            ("the terminal", hex.terminal_panel),
        ]
        .map(|(name, id)| (name, id.expect(name)));
        let mut place = Rect::default();
        for (name, panel) in panels {
            app(&mut window).with_bottom_ui(|ui| panels.iter().for_each(|(_, id)| ui.set_visible(*id, *id == panel)));
            window.frame();
            window.frame();
            let shown = |ui: &mut horizon_ui::Ui| ui.bounds(panel).filter(|_| ui.is_visible(panel));
            place = app(&mut window).with_bottom_ui(shown).flatten().expect(name);
            assert!(place.height > 100.0, "{name} has no room, {place:?}");
            assert!(place.bottom() <= edge + 0.5, "{name} goes to {}, the edge is at {edge}, scale {scale}", place.bottom());
        }

        // The last of these panels is the terminal, and it is full.
        let lines: String = (1..100).map(|line| format!("{line}\r\n")).collect();
        let (height, last) = app(&mut window)
            .terminal_with(|terminal| {
                let pane = terminal.active_pane_mut().expect("a pane");
                pane.feed_str(&lines);
                pane.feed_str("typed");
                (pane.source().rows() as f32 * pane.cell_size().y, pane.source().cursor().y)
            })
            .expect("the terminal");
        let rows = app(&mut window).terminal_with(|terminal| terminal.active_pane().expect("a pane").source().rows());
        assert_eq!(Some(last + 1), rows, "what is typed is in the last row");
        let row = app(&mut window).terminal_with(|terminal| terminal.strip_height()).expect("the terminal");
        let top = place.y + row;
        assert!(top + height <= edge + 0.5, "the last row ends at {}, the edge is at {edge}, scale {scale}", top + height);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}

#[test]
fn the_gear_stays_in_its_corner_when_the_panel_opens() {
    let (mut window, folder, edge) = with_an_edge("gear", 1.0);
    let mut places = Vec::new();
    for open in [false, true] {
        let hex = app(&mut window);
        if hex.bottom_visible != open {
            hex.dispatch(crate::bridge::AppAction::ToggleBottomPanel);
        }
        window.frame();
        window.comes_to_rest();
        let hex = app(&mut window);
        assert_eq!(hex.bottom_visible, open);
        let bar = hex.activity_bar.expect("the activity bar");
        let rail = hex.ui.bounds(bar).expect("a place");
        let gear = hex.ui.get::<horizon_ui::controls::Rail>(bar).expect("its entries").place_of(rail, 5);
        assert!((rail.bottom() - edge).abs() < 0.5, "the bar ends at {}, the status bar begins at {edge}", rail.bottom());
        places.push(gear);
    }
    assert_eq!(places[0], places[1]);
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_tabs_of_the_panel_say_how_things_are() {
    let (mut window, folder, _) = with_an_edge("tab-words", 1.0);
    app(&mut window).dispatch(AppAction::ShowBottomTab(BottomTab::Output));
    window.frame();
    let strip = app(&mut window).bottom_tabs.expect("the tabs");
    let says = |window: &mut Window| {
        let read = |ui: &mut Ui| {
            let tabs = ui.get::<TabStripView>(strip).expect("the tabs").strip.tabs();
            tabs.iter().map(|tab| format!("{} {}", tab.label, tab.note).trim_end().to_owned()).collect::<Vec<_>>()
        };
        app(window).with_bottom_ui(read).expect("the panel")
    };
    assert_eq!(says(&mut window), ["Terminal", "Problems not checked", "Output", "Debug Console", "Tests"]);
    let hex = app(&mut window);
    hex.terminal_state.last_task = Some(("done in 0.4 s".to_owned(), Tone::Neutral));
    hex.terminal_state.tasks_ended += 1;
    window.frame();
    assert_eq!(says(&mut window)[2], "Output done in 0.4 s");

    // Tests are in the side bar, so the panel stays at its page.
    // The panel was just opened and still slides up by more than the height of a tab.
    window.comes_to_rest();
    let tests = app(&mut window).with_bottom_ui(|ui| {
        let bounds = ui.bounds(strip).expect("a place");
        ui.get::<TabStripView>(strip).expect("the tabs").strip.tab_bounds(&ui.font, bounds, 4)
    });
    let at = tests.expect("the panel").center();
    window.click(at.x, at.y);
    window.frame();
    let hex = app(&mut window);
    assert!(hex.testing_sidebar_active());
    assert_eq!(hex.bottom_tab, BottomTab::Output);
    let marked = hex.with_bottom_ui(|ui| ui.get::<TabStripView>(strip).and_then(|view| view.strip.active()));
    assert_eq!(marked.flatten(), Some(2));
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_channels_of_the_output_begin_at_its_left() {
    let (mut window, folder, _) = with_an_edge("channels", 1.0);
    app(&mut window).dispatch(AppAction::ShowBottomTab(BottomTab::Output));
    window.frame();
    let hex = app(&mut window);
    let [log, channels] = [hex.output_panel, hex.tools_state.panel_ids.channels].map(|id| id.expect("the output"));
    let [log, channels] = hex.with_bottom_ui(|ui| [log, channels].map(|id| ui.bounds(id).expect("a place"))).expect("the panel");
    assert!(channels.x >= log.x && channels.x - log.x < 20.0, "{channels:?} in {log:?}");
    assert!(channels.bottom() <= log.y + 0.5, "{channels:?} is above {log:?}");
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The view under the tests counted as shown, so its icon closed the side bar in place of showing it.
#[test]
fn an_icon_of_the_activity_bar_shows_its_view_and_closes_it_the_second_time() {
    let (mut window, folder, _) = with_an_edge("activity-bar", 1.0);
    let press = |window: &mut Window, entry: usize| {
        let hex = app(window);
        let bar = hex.activity_bar.expect("the activity bar");
        let place = hex.ui.bounds(bar).expect("a place");
        let place = hex.ui.get::<horizon_ui::controls::Rail>(bar).expect("its entries").place_of(place, entry);
        window.click(place.center().x, place.center().y);
        window.comes_to_rest();
        let hex = app(window);
        let chosen = hex.ui.get::<horizon_ui::controls::Rail>(bar).expect("its entries").chosen();
        assert_eq!(chosen.is_some(), hex.sidebar_visible);
        chosen
    };
    if app(&mut window).sidebar_visible {
        app(&mut window).dispatch(crate::bridge::AppAction::ToggleSidebar);
        window.comes_to_rest();
    }
    let [explorer, search, tests] = [0, 1, 4];
    let steps = [(explorer, true), (tests, true), (explorer, true), (search, true), (tests, true), (tests, false), (search, true), (search, false)];
    for (at, (entry, is_open)) in steps.into_iter().enumerate() {
        assert_eq!(press(&mut window, entry), is_open.then_some(entry), "step {at}");
    }
    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

/// It stood in the lower right corner, as its way to the middle was counted twice.
#[test]
fn quick_look_stands_in_the_middle_of_the_window() {
    for scale in [1.0, 2.0] {
        let (mut window, folder, _) = with_an_edge("middle", scale);
        let file = folder.join("project").join("main.rs");
        let hex = app(&mut window);
        let panel = hex.explorer_panel.expect("the Explorer");
        let shown = hex.with_sidebar_ui(|ui| ui.get_mut::<ExplorerPanel>(panel).map(|panel| panel.reveal_path(&file)));
        assert_eq!(shown.flatten(), Some(true));
        hex.workspace_toggle_quicklook();
        window.frame();
        let hex = app(&mut window);
        let id = hex.workspace_state.quicklook_widget.expect("Quick Look");
        assert_eq!(hex.ui.get::<QuickLookView>(id).and_then(|look| look.path().map(Into::into)), Some(file));
        let card = hex.ui.bounds(id).expect("its place");
        assert_eq!((card.width, card.height), (720.0, 520.0));
        assert_eq!((card.center().x, card.center().y), (800.0, 500.0), "{card:?}, scale {scale}");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
