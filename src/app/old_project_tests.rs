//! Looking at a project changes nothing in it, also one from the time of Hex 4 with old forms of HIDL and settings of its own.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use horizon::GameEngine;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::shortcut_tests::app;
use crate::app::typing_tests::Window;
use crate::bridge::{AppAction, SidebarView};
use crate::vcs::SectionKind;
use crate::vcs::test_repository::make;

const FILES: [(&str, &str); 8] = [
    (
        "Game.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\">\r\n  <PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup>\r\n</Project>",
    ),
    ("Program.cs", "\u{FEFF}using System;  \r\nConsole.WriteLine(\"hi\");\r\n"),
    (
        "project.hor",
        "#define game\r\n\r\nlet project = {\r\n    name: \"Old\",\r\n    main_scene: \"scenes/Main.scene.hor\"\r\n}\r\n",
    ),
    (
        "scenes/Main.scene.hor",
        "#define scene\r\n\r\nlet scene = {\r\n    entities: {\r\n        Player: { transform: { position: vec(1, 2) } }\r\n    }\r\n}\r\n",
    ),
    ("scripts/moves.hor", "#define fight_move\n\nlet moves = {\n\tidle: { stance: \"standing\", cancel: 0 }\n}"),
    (
        ".hex/settings.hor",
        "#define hex_settings\n\nlet settings = {\n    editor: {\n        tab_size: 3,\n        persistent_process: true\n    }\n};\n",
    ),
    ("notes.md", "Line ends of two kinds\r\nand spaces at the end   \n"),
    ("empty.txt", ""),
];

type There = BTreeMap<String, (Vec<u8>, Option<SystemTime>)>;

/// Every file below `folder` with its bytes and when it was written. Folders count too, an empty one would be something new.
fn all_in(folder: &Path, below: &str, into: &mut There) {
    for item in fs::read_dir(folder).expect("a folder").flatten() {
        let name = format!("{below}{}", item.file_name().to_string_lossy());
        if item.path().is_dir() {
            into.insert(format!("{name}/"), (Vec::new(), None));
            all_in(&item.path(), &format!("{name}/"), into);
        } else {
            let written = item.metadata().and_then(|data| data.modified()).ok();
            into.insert(name, (fs::read(item.path()).expect("a file"), written));
        }
    }
}

fn until(window: &mut Window, what: &str, is: impl Fn(&mut HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !is(app(window)) {
        assert!(Instant::now() < end, "{what}, {:?}", app(window).status_info().message);
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
}

fn frames(window: &mut Window, many: usize) {
    for _ in 0..many {
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn looking_at_an_old_project_changes_no_file_in_it() {
    let folder = std::env::temp_dir().join(format!("hex-old-project-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let project = folder.join("project");
    for (name, text) in FILES {
        let file = project.join(name);
        fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
        fs::write(file, text).expect("a file");
    }
    make(&project, &[("main", "All of it", &[])]);
    fs::write(project.join("notes.md"), "Changed\r\nsince   \n").expect("a file");
    let mut before = There::new();
    all_in(&project, "", &mut before);

    let mut hex = HexApp::new(LaunchOptions::default());
    hex.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(hex);
    window.frame();
    app(&mut window).open_folder(project.clone());
    app(&mut window).tools_trust(std::slice::from_ref(&project));
    for (name, _) in FILES {
        app(&mut window).open_file_at(project.join(name), None, None);
        frames(&mut window, 10);
    }
    for view in SidebarView::ALL {
        app(&mut window).dispatch(AppAction::ShowSidebarView(view));
        frames(&mut window, 10);
    }
    until(&mut window, "Git has looked", |app| {
        app.vcs.borrow().paths_in(&project, SectionKind::Changes, None).iter().any(|path| path.ends_with("notes.md"))
    });
    for workspace in ["shell.mode.engine", "shell.mode.dusk", "shell.mode.dawn"] {
        app(&mut window).dispatch(AppAction::RunCommand(workspace.to_owned()));
        frames(&mut window, 60);
    }
    assert!(app(&mut window).confirm_and_shutdown(), "nothing is unsaved, so nothing is asked");
    drop(window);

    let mut after = There::new();
    all_in(&project, "", &mut after);
    let names = |there: &There| there.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&after), names(&before));
    for (name, was) in &before {
        assert!(after[name] == *was, "{name} was written, it has {:?}", String::from_utf8_lossy(&after[name].0));
    }
    let _ = fs::remove_dir_all(folder);
}
