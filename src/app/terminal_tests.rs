//! The terminal with real shells, and with the settings that were read before it was there.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon_input::{Key, Modifiers};
use horizon_terminal::sessions::SessionPane;
use horizon_terminal::split_tree::SplitOrientation;

use super::HexApp;
use super::shortcut_tests::{app, with_a_file};
use super::terminal::may_look_for;
use super::typing_tests::Window;
use horizon_ui::terminal_tabs::TerminalTabs;
use crate::test_parts::{Part, in_parts};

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
        settings.completion = false;
    }
    app.ensure_bottom_mounted();
    app.terminal_with(|terminal| {
        let options = terminal.options();
        assert_eq!(options.default_profile.as_deref(), Some("cmd"));
        assert_eq!(options.scrollback, 777);
        assert!(options.copy_on_select && options.highlight_output && !options.completion);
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

fn terminal<R>(window: &mut Window, ask: impl FnOnce(&mut TerminalTabs) -> R) -> R {
    app(window).terminal_with(ask).expect("the terminal")
}

/// Goes on until it is so. A shell takes its time to start, more of it while other tests run.
fn until(window: &mut Window, what: &str, mut is_so: impl FnMut(&mut HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(50);
    while !is_so(app(window)) {
        if Instant::now() > end {
            let screen = terminal(window, |terminal| {
                terminal.active_pane().and_then(|pane| pane.emulator()).map(|screen| screen.terminal().all_text())
            });
            panic!("{what} never came: {}", screen.unwrap_or_default().trim());
        }
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Runs a line and gives what it wrote and the code it ended with, both as the shell said them.
///
/// Git Bash can lose the first key after its terminal got another size, which is among the known faults, and here the panel
/// has only just opened. A line that has lost its first letter there is typed once more, up to three times. Nothing else may differ,
/// and the other shells lose nothing.
fn run(window: &mut Window, line: &str) -> (String, Option<i32>) {
    for _ in 0..3 {
        let (command, output, exit) = run_once(window, line);
        let is_git_bash = terminal(window, |terminal| terminal.active_pane()?.profile_id().map(str::to_owned)).as_deref() == Some("git_bash");
        if is_git_bash && line.get(1..) == Some(command.as_str()) {
            println!("known fault, Git Bash lost the first letter of {line}");
            continue;
        }
        assert_eq!(command, line);
        return (output, exit);
    }
    panic!("Git Bash lost the first letter of {line} three times in a row");
}

/// The command as the shell has it, what it wrote and the code it ended with.
fn run_once(window: &mut Window, line: &str) -> (String, String, Option<i32>) {
    let runs = |app: &mut HexApp| {
        app.terminal_with(|terminal| {
            let pane = terminal.active_pane()?;
            pane.emulator()?.tracker().at_prompt().then(|| pane.blocks().len())
        })
        .flatten()
    };
    let before = runs(app(window)).expect("a shell at its prompt");
    terminal(window, |terminal| terminal.type_text(&format!("{line}\r")));
    until(window, line, |app| runs(app).is_some_and(|now| now > before));
    terminal(window, |terminal| {
        let pane = terminal.active_pane().expect("a pane");
        let block = pane.last_run().expect("a command that ran");
        (pane.command_of(&block).trim().to_owned(), pane.output_of(&block).trim().to_owned(), block.exit)
    })
}

/// Each of the three shells says where its prompt is, what a command wrote, how it ended and which folder it is in, and
/// its execution policy, its files and its settings stay as they were.
fn says_what_ran(part: Part) {
    let id = ["cmd", "powershell", "git_bash"][part.at];
    let (mut window, folder) = with_a_file(&format!("shell-{id}"));
    let odd = folder.join("project").join("100% new");
    fs::create_dir_all(&odd).expect("a folder");
    app(&mut window).ensure_bottom_mounted();
    let is_here = terminal(&mut window, |terminal| {
        terminal.discover_machine_profiles(false);
        terminal.profile_called(id).is_some()
    });
    if !is_here {
        return;
    }
    app(&mut window).terminal_new_tab(Some(id.to_owned()));
    until(&mut window, "a prompt", |app| {
        app.terminal_with(|terminal| Some(terminal.active_pane()?.emulator()?.tracker().at_prompt())).flatten() == Some(true)
    });
    let place = |window: &mut Window| terminal(window, |terminal| terminal.active_cwd()).map(PathBuf::from).expect("a folder");
    let same = |one: &Path, two: &Path| one.canonicalize().expect("it is there") == two.canonicalize().expect("it is there");
    let start = place(&mut window);
    assert!(same(&start, &folder.join("project")), "{}", start.display());

    assert_eq!(run(&mut window, "echo hello").0, "hello");
    run(&mut window, "cd \"100% new\"");
    let now = place(&mut window);
    assert!(same(&now, &odd), "{}", now.display());
    match id {
        "powershell" => {
            assert_eq!(run(&mut window, "cmd /c exit 3").1, Some(3));
            assert_eq!(run(&mut window, "$null = 1").1, Some(0));
            assert_eq!(run(&mut window, "Get-ExecutionPolicy -Scope Process").0, "Undefined");
        }
        "git_bash" => {
            assert_eq!(run(&mut window, "(exit 3)").1, Some(3));
            assert_eq!(run(&mut window, "true").1, Some(0));
        }
        _ => {}
    }
    // Ctrl+R is the shell's own search. What was run is also in Hex's list, for every shell that is open.
    let ctrl = Modifiers { control: true, ..Modifiers::default() };
    let ran = terminal(&mut window, |terminal| {
        assert_eq!(terminal.match_shortcut(Key::R, ctrl), None);
        terminal.recent_commands()
    });
    // The newest is first. Git Bash can have a line between them that lost its first letter.
    let place_of = |line: &str| ran.iter().position(|ran| ran == line).unwrap_or_else(|| panic!("{line} in {ran:?}"));
    assert!(place_of("cd \"100% new\"") < place_of("echo hello"), "{ran:?}");
    terminal(&mut window, |terminal| {
        let pane = terminal.active_pane().expect("a pane");
        assert!(pane.colours_line());
        let help = pane.shell_help().expect("a shell that is helped");
        assert_eq!((help.complete, help.tools_only), (true, id == "powershell"));
    });
    // A shell in a split is the same one, and so is the one that starts when its own has ended.
    terminal(&mut window, |terminal| {
        terminal.split_active(SplitOrientation::Horizontal).expect("a split");
        assert_eq!(terminal.active_pane().expect("a pane").profile_id(), Some(id));
    });
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[cfg(windows)]
in_parts!(a_shell_says_what_ran_and_where_it_is, says_what_ran, cmd powershell git_bash);

/// Without the setting a shell is started as its profile says, and nothing is written for it.
#[cfg(windows)]
#[test]
fn a_shell_starts_as_it_is_when_nobody_wants_the_integration() {
    let (mut window, folder) = with_a_file("shell-plain");
    app(&mut window).settings.borrow_mut().terminal.shell_integration = false;
    app(&mut window).terminal_new_tab(Some("cmd".to_owned()));
    until(&mut window, "a prompt", |app| {
        app.terminal_with(|terminal| Some(terminal.active_pane()?.emulator()?.terminal().all_text().contains('>'))).flatten()
            == Some(true)
    });
    let is_marked = terminal(&mut window, |terminal| {
        terminal.active_pane().and_then(|pane| pane.emulator()).is_some_and(|screen| screen.tracker().marks_seen())
    });
    assert!(!is_marked);
    assert!(!folder.join("data").join("terminal").join("shell").exists());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// A terminal that comes back after a restart, a split of it and the shell that is started again in it are all the shell
/// that somebody chose, not the usual one.
#[cfg(windows)]
#[test]
fn a_terminal_keeps_its_shell() {
    let shell = |terminal: &TerminalTabs| terminal.active_pane().and_then(|pane| pane.profile_id()).map(str::to_owned);
    let mut terminal = TerminalTabs::new();
    terminal.discover_machine_profiles(false);
    let cmd = terminal.profile_called("cmd").cloned().expect("every Windows has it");
    assert_ne!(terminal.usual_profile().map(|usual| usual.id.as_str()), Some("cmd"), "or this test says nothing");
    let tab = terminal.open_tab(Some(&cmd), None, false);
    terminal.split_active(SplitOrientation::Horizontal).expect("a split");
    assert_eq!(shell(&terminal).as_deref(), Some("cmd"));
    assert_eq!(terminal.profile_of(tab), Some(&cmd));

    // The next start of Hex knows no shell yet when it reads this.
    let saved = terminal.capture_session();
    let mut next = TerminalTabs::new();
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
