//! The terminal has the settings that were read before it was there, and the shell that somebody chose for it.

use std::fs;
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
use horizon_terminal::sessions::SessionPane;
#[cfg(windows)]
use horizon_terminal::split_tree::SplitOrientation;

use super::shortcut_tests::{app, with_a_file};
#[cfg(windows)]
use super::terminal::may_look_for;
#[cfg(windows)]
use crate::terminal::Terminal;

/// The panel at the bottom is built when it is first shown, long after the settings were read.
#[test]
fn the_first_terminal_has_the_settings_that_were_read_before() {
    let (mut window, folder) = with_a_file("terminal-settings");
    let app = app(&mut window);
    assert!(app.terminal_panel.is_none(), "it was built before, and this test says nothing");
    {
        let settings = &mut app.settings.borrow_mut().terminal;
        settings.profile = "cmd".to_owned();
        settings.scrollback = 777;
        settings.copy_on_select = true;
        settings.highlight_output = true;
    }
    app.ensure_bottom_mounted();
    app.terminal_with(|terminal| {
        let options = terminal.options();
        assert_eq!(options.default_profile.as_deref(), Some("cmd"));
        assert_eq!(options.scrollback, 777);
        assert!(options.copy_on_select && options.highlight_output);
        terminal.open_tab(None, None, false);
        assert!(terminal.active_pane_mut().expect("a pane").output_highlighter_mut().is_some());
    })
    .expect("the terminal");
    // What is changed later still arrives, also at a terminal that is open.
    let mut settings = app.settings.borrow().terminal.clone();
    settings.highlight_output = false;
    app.preferences_apply_terminal(&settings, false, false);
    let is_coloured = app.terminal_with(|terminal| terminal.active_pane_mut().expect("a pane").output_highlighter_mut().is_some());
    assert_eq!(is_coloured, Some(false));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// A terminal that comes back after a restart, a split of it and the shell that is started again in it are all the shell
/// that somebody chose, not the usual one.
#[cfg(windows)]
#[test]
fn a_terminal_keeps_its_shell() {
    let shell = |terminal: &Terminal| terminal.active_pane().and_then(|pane| pane.profile_id()).map(str::to_owned);
    let mut terminal = Terminal::new();
    terminal.discover_machine_profiles(false);
    let cmd = terminal.profile_called("cmd").cloned().expect("every Windows has it");
    assert_ne!(terminal.usual_profile().map(|usual| usual.id.as_str()), Some("cmd"), "or this test says nothing");
    let tab = terminal.open_tab(Some(&cmd), None, false);
    terminal.split_active(SplitOrientation::Horizontal).expect("a split");
    assert_eq!(shell(&terminal).as_deref(), Some("cmd"));
    assert_eq!(terminal.profile_of(tab), Some(&cmd));

    // The next start of Hex knows no shell yet when it reads this.
    let saved = terminal.capture_session();
    let mut next = Terminal::new();
    assert!(next.restore_session(&saved, &|_| true, false));
    assert_eq!(shell(&next).as_deref(), Some("cmd"));
    assert!(next.wants_profiles(), "nobody has asked for the WSL distributions yet");
}

#[cfg(windows)]
#[test]
fn another_machine_is_only_asked_about_what_is_open() {
    let own = [PathBuf::from(r"\\nas\work\Game"), PathBuf::from(r"C:\work")];
    for path in [r"C:\other\x.rs", "src/main.rs", r"\\nas\work\Game", r"\\NAS\work\game\src\main.rs", "//nas/work/Game/x.rs"] {
        assert!(may_look_for(path, &own), "{path}");
    }
    for path in [r"\\nas\work\Games\x.rs", r"\\nas\other\x.rs", "//server/share/x.rs", r"\\nas"] {
        assert!(!may_look_for(path, &own), "{path}");
    }
}
