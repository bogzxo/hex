//! What is left of unsaved text when Hex is killed. A Hex of its own process types, saves and is
//! killed without a warning; the next one has to have the text.

use std::fs;
use std::io::{BufRead, BufReader, Lines, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::time::{Duration, Instant};

use horizon::GameEngine;
use horizon_text::TextPosition;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::shortcut_tests::app;
use crate::app::typing_tests::Window;
use crate::editor::DiffKind;
use crate::engine::EngineWorkspaceView;
use crate::test_parts::{Part, in_parts};

const JOB: &str = "HEX_TEST_TO_KILL";
const TEXT: &str = "first line\nsecond line\nthird line\n";
/// In the middle of a word of [`TEXT`], and somewhere above it.
const INSIDE: TextPosition = TextPosition::new(1, 6);
const MOVED: TextPosition = TextPosition::new(0, 2);
/// A change is copied after a second. The rest is for a busy machine that writes slowly. A disk that is slower
/// still is measured, see [`disk_waits`].
const MAY_BE_LOST: Duration = Duration::from_millis(2500);
/// No disk needs longer for a small file unless something else keeps it busy.
const SLOW_DISK: Duration = Duration::from_millis(200);

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-killed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("project")).expect("a temporary folder");
        fs::write(folder.join("project/main.rs"), TEXT).expect("a file");
        Self(folder)
    }

    fn file(&self) -> PathBuf {
        self.0.join("project/main.rs")
    }

    fn backups(&self) -> PathBuf {
        self.0.join("data").join("backups")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hex(folder: &Path) -> Window {
    hex_with(folder, None)
}

/// Opens a project of its own with it.
fn hex_with(folder: &Path, project: Option<PathBuf>) -> Window {
    let mut app = HexApp::new(LaunchOptions { folder: project, ..LaunchOptions::default() });
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    window.frame();
    window
}

/// The names and texts of all tabs, and which of them are not saved.
fn tabs(window: &mut Window) -> Vec<(String, String, bool)> {
    app(window).with_editor(|editor| {
        editor
            .tabs()
            .iter()
            .map(|tab| {
                let text = tab.document().text();
                (tab.name().to_owned(), text, tab.is_dirty())
            })
            .collect()
    })
}

fn said(window: &mut Window) -> String {
    app(window).shell_said()
}

pub(super) fn copies(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for item in fs::read_dir(folder).into_iter().flatten().flatten() {
        if item.path().is_dir() {
            found.extend(copies(&item.path()));
        } else if item.path().extension().is_some_and(|ext| ext == "hor") {
            found.push(item.path());
        }
    }
    found
}

/// Opens the project and its file, and says so once the session knows it.
fn has_a_folder_open(window: &mut Window, folder: &Path) {
    app(window).open_folder(folder.join("project"));
    app(window).open_file_at(folder.join("project/main.rs"), Some(INSIDE.line), Some(INSIDE.column));
    println!("\nopen");
    let session = folder.join("data/hex_session.hor");
    let mut is_kept = false;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        window.frame();
        if !is_kept && fs::read_to_string(&session).is_ok_and(|text| text.contains("main.rs")) {
            println!("kept");
            is_kept = true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// How many starts in a row weren't done.
fn failed_starts(folder: &Folder) -> Option<String> {
    fs::read_to_string(folder.0.join("data/hex_start.txt")).ok()
}

/// The process that is killed. The other tests start it; alone it does nothing.
#[test]
fn a_hex_to_be_killed() {
    let Ok(job) = std::env::var(JOB) else {
        return;
    };
    let (what, folder) = job.split_once('|').expect("what to do and where");
    let folder = Path::new(folder);
    let mut window = hex(folder);
    if what == "scene" {
        return moves_a_scene(&mut window, folder);
    }
    if what == "folder" {
        return has_a_folder_open(&mut window, folder);
    }
    if what == "untitled" {
        app(&mut window).dispatch(crate::bridge::AppAction::NewFile);
    } else {
        app(&mut window).open_file_at(folder.join("project/main.rs"), None, None);
    }
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    app(&mut window).with_mounted_editor(|code| match what {
        "inside" | "moved" => code.document_mut().move_to(INSIDE, false),
        _ => code.document_mut().select_all(),
    });
    println!("\nopen");
    let word = if what == "second" { "b" } else { "a" };
    let mut typed = 0;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        if !matches!(what, "still" | "moved") || typed < 20 {
            println!("types {}", typed + 1);
            window.types(word);
            typed += 1;
            if what == "save" && typed % 5 == 0 {
                println!("saves {typed}");
                app(&mut window).save_active(false);
                println!("saved {typed}");
            }
            println!("typed {typed}");
            if what == "moved" && typed == 20 {
                std::thread::sleep(MAY_BE_LOST);
                window.frame();
                app(&mut window)
                    .with_mounted_editor(|code| code.document_mut().move_to(MOVED, false));
                println!("moved");
            }
        }
        window.frame();
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn a_scene(x: usize) -> String {
    format!("scene 3d\nentity A {{\n    position: ({x}, 0, 0),\n}}\n")
}

/// Counts its places like the letters that others type.
fn moves_a_scene(window: &mut Window, folder: &Path) {
    let id = app(window).engine_mount();
    println!("\nopen");
    let started = Instant::now();
    for x in 1.. {
        println!("types {x}");
        let view = app(window).ui.get_mut::<EngineWorkspaceView>(id).expect("the Engine workspace");
        view.move_first(&folder.join("project/Main.scene.hor"), &format!("({x}, 0, 0)"));
        println!("typed {x}");
        window.frame();
        std::thread::sleep(Duration::from_millis(15));
        if started.elapsed() > Duration::from_secs(60) {
            return;
        }
    }
}

struct Running {
    child: Child,
    said: Lines<BufReader<ChildStdout>>,
    folder: PathBuf,
}

/// What is known of a Hex after it was killed.
struct Killed {
    /// How many letters it had typed when it still had long enough to live to keep them.
    safe: usize,
    /// How many there can be at the end.
    all: usize,
    /// The last things it said, how slow the disk was and which files it left, for when a text is missing.
    story: String,
}

/// Writes small files through to the disk until `until` and says how long the slowest one took. Hex writes its copies
/// and saves in the same way, so beside a build that fills the disk they can't be there any sooner.
fn disk_waits(folder: &Path, until: Instant) -> Duration {
    let file = folder.join("probe");
    let mut slowest = Duration::ZERO;
    while Instant::now() < until {
        let started = Instant::now();
        let written = fs::File::create(&file).and_then(|mut out| {
            out.write_all(b"probe")?;
            out.sync_all()
        });
        written.expect("the probe is written");
        slowest = slowest.max(started.elapsed());
        std::thread::sleep(Duration::from_millis(50));
    }
    slowest
}

fn files_in(folder: &Path, said: &mut String) {
    for item in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = item.path();
        if path.is_dir() {
            files_in(&path, said);
        } else {
            let size = item.metadata().map_or(0, |data| data.len());
            said.push_str(&format!("\n  {} {size} bytes", path.display()));
        }
    }
}

impl Running {
    fn start(what: &str, folder: &Folder) -> Self {
        let exe = std::env::current_exe().expect("this program");
        let mut child = horizon_tooling::process::hidden(exe)
            .args(["--exact", "app::recovery_tests::a_hex_to_be_killed"])
            .args(["--nocapture", "--test-threads=1"])
            .env(JOB, format!("{what}|{}", folder.0.display()))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("a Hex to kill");
        let mut said = BufReader::new(child.stdout.take().expect("what it says")).lines();
        while said.next().expect("it lives").expect("a line") != "open" {}
        Self {
            child,
            said,
            folder: folder.0.clone(),
        }
    }

    /// Waits until it has typed so many letters, which on a busy machine takes longer than any fixed time.
    fn has_typed(&mut self, count: usize) {
        self.has_said(&format!("typed {count}"));
    }

    fn has_said(&mut self, last: &str) {
        while self.said.next().expect("it lives").expect("a line") != last {}
    }

    /// Lets it go on for `time` and kills it. A letter is safe when Hex still had `MAY_BE_LOST` to live after it, and
    /// three times as long as the disk took for one file: a copy may wait for the save before it. The last letter
    /// counts from before it is typed, since a kill can come when it is saved and nothing was said about it yet.
    fn kill_after(mut self, time: Duration) -> Killed {
        let kill_at = Instant::now() + time;
        let killer = std::thread::spawn(move || {
            std::thread::sleep(time);
            self.child.kill().expect("killed");
            self.child.wait().expect("gone");
        });
        let folder = self.folder.clone();
        let probe = std::thread::spawn(move || disk_waits(&folder, kill_at));
        let lines: Vec<_> = self.said.map_while(Result::ok).map(|line| (Instant::now(), line)).collect();
        killer.join().expect("killed");
        let slowest = probe.join().expect("a disk");
        let enough = MAY_BE_LOST + if slowest > SLOW_DISK { slowest * 3 } else { Duration::ZERO };
        let (mut safe, mut all) = (0, 0);
        for (at, line) in &lines {
            if let Some(count) = line.strip_prefix("types ") {
                all = count.parse().unwrap_or(all);
            } else if let Some(count) = line.strip_prefix("typed ")
                && *at + enough < kill_at
            {
                safe = count.parse().unwrap_or(safe);
            }
        }
        let mut story = format!("\n  the disk took up to {} ms for a file", slowest.as_millis());
        for (at, line) in lines.iter().rev().take(8).rev() {
            let before = kill_at.saturating_duration_since(*at).as_millis();
            story.push_str(&format!("\n  {before} ms before the kill: {line}"));
        }
        files_in(&self.folder, &mut story);
        Killed { safe, all, story }
    }
}

fn only(letter: char, text: &str) -> usize {
    assert!(text.chars().all(|c| c == letter), "{text:?}");
    text.len()
}

in_parts!(typed_text_survives_a_kill_at_any_moment, kills_while_it_is_typed, one two three four five);

fn kills_while_it_is_typed(part: Part) {
    for (n, time) in [300, 1100, 2900, 3700, 4600].into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
        let folder = Folder::new(&format!("typing-{n}"));
        let Killed { safe, all, story } =
            Running::start("type", &folder).kill_after(Duration::from_millis(time));
        assert_eq!(
            fs::read_to_string(folder.file()).expect("the file"),
            TEXT,
            "the file itself was not saved"
        );
        let mut next = hex(&folder.0);
        let found = tabs(&mut next);
        if safe == 0 && (found.is_empty() || !found[0].2) {
            continue;
        }
        assert_eq!(found.len(), 1, "{found:?}");
        let (name, text, unsaved) = &found[0];
        assert_eq!(name, "main.rs");
        assert!(unsaved);
        let back = only('a', text);
        assert!(back >= safe && back <= all, "{back} of {safe} to {all}{story}");
        assert!(said(&mut next).contains("Unsaved changes restored: main.rs"));

        // One undo shows what is on the disk, and then nothing is left to come back.
        app(&mut next).dispatch(crate::bridge::AppAction::Undo);
        next.frame();
        assert_eq!(tabs(&mut next)[0].1, TEXT);
        assert!(!tabs(&mut next)[0].2);
        app(&mut next).session_shutdown();
        drop(next);
        assert_eq!(copies(&folder.backups()), Vec::<PathBuf>::new());
    }
}

fn caret(window: &mut Window) -> TextPosition {
    let caret = app(window).with_editor(|editor| editor.active_tab().map(|tab| tab.caret()));
    app(window).mount_active_editor();
    caret.expect("a tab")
}

in_parts!(typing_goes_on_right_behind_the_last_letter_after_a_kill, kills_before_the_next_letter, one two three four five);

fn kills_before_the_next_letter(part: Part) {
    for (n, time) in [1300, 2500, 3300, 4200, 5600].into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
        let folder = Folder::new(&format!("caret-{n}"));
        let _ = Running::start("inside", &folder).kill_after(Duration::from_millis(time));
        let mut next = hex(&folder.0);
        let text = tabs(&mut next)[0].1.clone();
        let typed = text.len() - TEXT.len();
        assert!(typed > 0 || Duration::from_millis(time) <= MAY_BE_LOST, "nothing came back after {time} ms");
        let behind = TextPosition::new(INSIDE.line, INSIDE.column + typed);
        if typed > 0 {
            assert_eq!(caret(&mut next), behind, "{text}");
        }
    }
}

/// Twenty letters, and then the caret goes somewhere else. The time counts from there: beside two builds the letters alone
/// can take longer than any time that is given for all of it.
fn killed_after_the_caret_moved(folder: &Folder) {
    let mut running = Running::start("moved", folder);
    running.has_said("moved");
    let _ = running.kill_after(Duration::from_secs(6));
}

#[test]
fn a_caret_that_moved_on_after_typing_is_back_there() {
    let folder = Folder::new("moved");
    killed_after_the_caret_moved(&folder);
    let mut next = hex(&folder.0);
    assert_eq!(tabs(&mut next)[0].1.len(), TEXT.len() + 20);
    assert_eq!(caret(&mut next), MOVED);
}

/// A kill can come when the session is written and the last copy is not yet.
#[test]
fn the_caret_is_the_one_of_the_copy_when_the_session_is_of_a_later_text() {
    let folder = Folder::new("older-copy");
    killed_after_the_caret_moved(&folder);
    let copy = copies(&folder.backups()).pop().expect("a copy");
    let written = fs::metadata(&copy).and_then(|data| data.modified());
    let text = fs::read_to_string(&copy).expect("its text");
    let at = |column| format!("\t{}:{column}\n", INSIDE.line);
    let older = text
        .replace(&at(INSIDE.column + 20), &at(INSIDE.column + 15))
        .replace(&"a".repeat(20), &"a".repeat(15));
    assert_eq!(older.len(), text.len() - 5);
    fs::write(&copy, older).expect("an older copy");
    let file = fs::File::options().write(true).open(&copy);
    file.and_then(|file| file.set_modified(written?))
        .expect("its time");
    let mut next = hex(&folder.0);
    let behind = TextPosition::new(INSIDE.line, INSIDE.column + 15);
    assert_eq!(caret(&mut next), behind);
}

#[test]
fn text_without_a_file_survives_and_comes_back_once() {
    let folder = Folder::new("untitled");
    let mut running = Running::start("untitled", &folder);
    running.has_typed(1);
    let Killed { safe, story, .. } = running.kill_after(Duration::from_millis(3500));
    // Restarted and killed twice more, it is still one tab and not one more every time.
    for _ in 0..3 {
        let mut next = hex(&folder.0);
        let found = tabs(&mut next);
        assert_eq!(found.len(), 1, "{found:?}{story}");
        assert_eq!(found[0].0, "Untitled");
        let back = only('a', &found[0].1);
        assert!(back >= safe.max(1), "{back} of {safe}{story}");
        app(&mut next).session_shutdown();
    }
    assert_eq!(copies(&folder.backups()).len(), 1);
}

#[test]
fn two_unsaved_sql_queries_keep_their_language_after_restart() {
    let folder = Folder::new("untitled-sql");
    let mut first = hex(&folder.0);
    app(&mut first).with_editor(|editor| {
        for sql in ["SELECT 1", "SELECT 2"] {
            let id = editor.new_file_named("Query.sql");
            editor.tab_by_id_mut(id).expect("query tab").document_mut().set_text(sql.to_owned());
        }
    });
    until_copied(&mut first, &folder, 2);
    app(&mut first).session_shutdown();
    drop(first);

    let mut restored = hex(&folder.0);
    app(&mut restored).with_editor(|editor| {
        let mut tabs: Vec<_> = editor.tabs().iter().map(|tab| (tab.name(), tab.language_id(), tab.document().text())).collect();
        tabs.sort_by_key(|(name, _, _)| *name);
        assert_eq!(tabs, [
            ("Query.sql", "sql".to_owned(), "SELECT 1".to_owned()),
            ("Query.sql 2", "sql".to_owned(), "SELECT 2".to_owned()),
        ]);
    });
}

fn unsaved(window: &mut Window) -> Vec<(PathBuf, String)> {
    let id = app(window).engine_mount();
    let view = app(window).ui.get_mut::<EngineWorkspaceView>(id).expect("the Engine workspace");
    view.unsaved_texts().map(|(path, _, text)| (path.to_owned(), text.into_owned())).collect()
}

/// A file in the folder that was open last can end Hex, and then nobody would get to a window any more.
#[test]
fn after_a_start_that_was_ended_the_last_folder_waits_for_a_button() {
    let folder = Folder::new("start");
    let project = folder.0.join("project");
    let mut running = Running::start("folder", &folder);
    running.has_said("kept");
    running.kill_after(Duration::ZERO);
    assert_eq!(failed_starts(&folder).as_deref(), Some("1"));

    // Each start that ends early counts, and the folder waits until one goes well.
    let path = folder.0.clone();
    let crashed = std::thread::spawn(move || {
        let _window = hex(&path);
        panic!("this one ends early on purpose");
    });
    assert!(crashed.join().is_err());
    assert_eq!(failed_starts(&folder).as_deref(), Some("2"));

    let mut next = hex(&folder.0);
    assert!(app(&mut next).workspace_folders().is_empty() && tabs(&mut next).is_empty());
    let words = said(&mut next);
    assert!(words.contains("Hex started without project. ") && words.contains(&project.display().to_string()), "{words}");

    // The button opens the folder with its files, each where the caret was.
    app(&mut next).dispatch(crate::bridge::AppAction::RunCommand(super::session::OPEN_LEFT_OUT.to_owned()));
    next.frame();
    next.frame();
    assert_eq!(app(&mut next).workspace_folders(), [project.clone()]);
    assert_eq!(tabs(&mut next), [("main.rs".to_owned(), TEXT.to_owned(), false)]);
    assert_eq!(caret(&mut next), INSIDE);
    app(&mut next).session_shutdown();
    drop(next);
    assert_eq!(failed_starts(&folder), None);

    let mut again = hex(&folder.0);
    assert_eq!(app(&mut again).workspace_folders(), [project]);
    assert_eq!(caret(&mut again), INSIDE);
    assert!(!said(&mut again).contains("Hex started without"), "{}", said(&mut again));
}

#[test]
fn a_window_that_is_there_for_a_while_takes_the_note_of_its_start_away() {
    let folder = Folder::new("start-done");
    let mut window = hex(&folder.0);
    // The first of these comes long after it was wanted, so it waits for one more second.
    for (at, is_there) in [(60_000, true), (60_900, true), (61_000, false)] {
        app(&mut window).test_clock = Some(at);
        window.frame();
        assert_eq!(failed_starts(&folder).is_some(), is_there, "{at}");
    }
}

/// The folder and its files are left out first. If Hex ends all the same, only the unsaved text is left as a reason.
#[test]
fn unsaved_text_that_may_end_hex_stays_in_a_file_and_hex_says_where() {
    let folder = Folder::new("start-text");
    let mut running = Running::start("still", &folder);
    running.has_typed(20);
    std::thread::sleep(MAY_BE_LOST);
    let _ = running.kill_after(Duration::ZERO);
    let note = folder.0.join("data/hex_start.txt");
    fs::write(&note, "3").expect("the note");
    let mut next = hex(&folder.0);
    assert!(tabs(&mut next).iter().all(|tab| !tab.2));
    let kept = copies(&folder.backups());
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(fs::read_to_string(&kept[0]).is_ok_and(|text| text.contains(&"a".repeat(20))));
    let words = said(&mut next);
    assert!(words.contains("The unsaved text of main.rs was not opened") && words.contains(&kept[0].display().to_string()), "{words}");
    app(&mut next).session_shutdown();
    drop(next);
    let mut again = hex(&folder.0);
    assert!(tabs(&mut again).iter().all(|tab| !tab.2) && !said(&mut again).contains("was not opened"));
    assert_eq!(copies(&folder.backups()), kept);
}

/// In another game it would be shown with the wrong prefabs, and Run would play it there and save it.
#[test]
fn an_unsaved_scene_waits_until_its_own_project_is_opened() {
    let folder = Folder::new("waits");
    let [one, two] = ["project", "other"].map(|name| folder.0.join(name));
    fs::create_dir_all(&two).expect("a folder");
    for project in [&one, &two] {
        fs::write(project.join("project.hor"), "project {\n    name: \"Game\",\n}\n").expect("a project");
        fs::write(project.join("Main.scene.hor"), a_scene(0)).expect("a scene");
    }
    let scene = two.join("Main.scene.hor");
    fs::create_dir_all(folder.backups()).expect("a folder");
    let copy = format!("// hex backup of {}\tscene\n{}", scene.display(), a_scene(7));
    fs::write(folder.backups().join("copy.hor"), copy).expect("a copy");

    // Neither the first nor the next that opens another project has it, and it isn't lost.
    for said_so in [true, false] {
        let mut window = hex_with(&folder.0, Some(one.clone()));
        assert!(unsaved(&mut window).is_empty());
        assert!(tabs(&mut window).iter().all(|(_, _, dirty)| !dirty));
        assert_eq!(said(&mut window).contains("Main.scene.hor of other"), said_so, "{}", said(&mut window));
        assert_eq!(copies(&folder.backups()).len(), 1);
        app(&mut window).session_shutdown();
    }
    // It comes back in a window that opens its project, while another one runs.
    let _first = hex_with(&folder.0, Some(one.clone()));
    let mut window = hex_with(&folder.0, Some(one.clone()));
    app(&mut window).workspace_open_path(two.clone());
    window.frame();
    let back = unsaved(&mut window);
    assert_eq!(back.len(), 1, "{back:?}");
    assert!(back[0].0.ends_with("other/Main.scene.hor"), "{back:?}");
    assert_eq!(back[0].1, a_scene(7));
    assert!(said(&mut window).contains("Main.scene.hor in the Engine workspace"), "{}", said(&mut window));
    app(&mut window).session_shutdown();
    drop(window);
    let mut window = hex_with(&folder.0, Some(two));
    assert_eq!(unsaved(&mut window).len(), 1);
}

/// A level is placed by hand, so its last second is all that a kill may cost.
#[test]
fn an_unsaved_scene_survives_a_kill() {
    let folder = Folder::new("scene");
    let scene = folder.0.join("project/Main.scene.hor");
    fs::write(&scene, a_scene(0)).expect("a scene");
    let mut running = Running::start("scene", &folder);
    running.has_typed(1);
    let Killed { safe, all, story } = running.kill_after(Duration::from_millis(3500));
    assert_eq!(fs::read_to_string(&scene).expect("the scene"), a_scene(0));
    // Whoever closes it without an answer still has it the next time.
    for _ in 0..3 {
        let mut next = hex(&folder.0);
        let found = unsaved(&mut next);
        assert_eq!(found.len(), 1, "{found:?}{story}");
        assert_eq!(found[0].0, scene);
        let x = (safe.max(1)..=all).find(|x| found[0].1 == a_scene(*x));
        assert!(x.is_some(), "{} and not {safe} to {all}{story}", found[0].1);
        assert!(said(&mut next).contains("Main.scene.hor in the Engine workspace"), "{}", said(&mut next));
        assert!(tabs(&mut next).iter().all(|(_, _, dirty)| !dirty), "it is no tab");
        app(&mut next).session_shutdown();
    }
    // Once it is saved nothing comes back.
    let mut next = hex(&folder.0);
    let id = app(&mut next).engine_mount();
    assert!(app(&mut next).ui.get_mut::<EngineWorkspaceView>(id).expect("the Engine workspace").save());
    let until = Instant::now() + Duration::from_secs(20);
    while !copies(&folder.backups()).is_empty() {
        assert!(Instant::now() < until, "a copy stays behind");
        next.frame();
        std::thread::sleep(Duration::from_millis(20));
    }

    // Another program wrote the file after the copy: it stays, and the text is in a tab beside it.
    // The program counts from 1 again and would pass the number in the file, where nothing is unsaved and no copy is kept.
    fs::write(&scene, a_scene(0)).expect("a scene");
    let mut running = Running::start("scene", &folder);
    running.has_typed(1);
    running.kill_after(Duration::from_millis(3500));
    fs::write(&scene, a_scene(0) + "// by another program\n").expect("written");
    let mut next = hex(&folder.0);
    assert!(unsaved(&mut next).is_empty());
    let found = tabs(&mut next);
    assert!(found.iter().any(|(name, text, _)| name == "Unsaved Main.scene.hor" && text.starts_with("scene 3d")), "{found:?}");
}

#[test]
fn a_kill_while_saving_leaves_a_whole_file_and_the_text() {
    for (n, time) in [700, 1500, 2600, 3300].into_iter().enumerate() {
        let folder = Folder::new(&format!("saving-{n}"));
        let Killed { safe, all, story } =
            Running::start("save", &folder).kill_after(Duration::from_millis(time));
        let on_disk = fs::read_to_string(folder.file()).expect("the file");
        if on_disk != TEXT {
            assert_eq!(only('a', &on_disk) % 5, 0, "half a save");
        }
        let mut next = hex(&folder.0);
        let found = tabs(&mut next);
        let most = found
            .iter()
            .filter(|(_, text, _)| text != TEXT)
            .map(|(_, text, _)| only('a', text))
            .max()
            .unwrap_or(0)
            .max(if on_disk == TEXT { 0 } else { on_disk.len() });
        assert!(most >= safe && most <= all, "{most} of {safe} to {all}{story}");
    }
}

#[test]
fn two_windows_with_the_same_file_lose_neither_text() {
    let folder = Folder::new("two");
    let first = Running::start("type", &folder);
    let second = Running::start("second", &folder);
    let other = std::thread::spawn(move || second.kill_after(Duration::from_millis(3600)));
    let one = first.kill_after(Duration::from_millis(3600));
    let two = other.join().expect("killed");
    // At least one letter of each, however slow the disk was.
    let (safe_a, safe_b) = (one.safe.max(1), two.safe.max(1));
    let mut next = hex(&folder.0);
    let found = tabs(&mut next);
    let with = |letter: char| {
        found
            .iter()
            .filter(|(_, text, unsaved)| *unsaved && text.starts_with(letter))
            .map(|(_, text, _)| only(letter, text))
            .max()
            .unwrap_or(0)
    };
    assert!(
        with('a') >= safe_a && with('b') >= safe_b,
        "{safe_a} and {safe_b} in {found:?}{}{}",
        one.story,
        two.story
    );
}

#[test]
fn a_running_hex_keeps_its_copies_when_another_starts() {
    let folder = Folder::new("alive");
    let mut running = Running::start("still", &folder);
    running.has_typed(20);
    std::thread::sleep(MAY_BE_LOST);
    let before = copies(&folder.backups());
    assert_eq!(before.len(), 1);
    let mut second = hex(&folder.0);
    assert!(
        tabs(&mut second).iter().all(|tab| !tab.2),
        "text of the other"
    );
    app(&mut second).session_shutdown();
    drop(second);
    assert_eq!(copies(&folder.backups()), before);
    let _ = running.kill_after(Duration::ZERO);
    let mut next = hex(&folder.0);
    assert_eq!(only('a', &tabs(&mut next)[0].1), 20);
}

#[test]
fn a_file_changed_on_disk_meanwhile_is_shown_beside_the_text() {
    let folder = Folder::new("changed");
    let mut running = Running::start("still", &folder);
    running.has_typed(20);
    std::thread::sleep(MAY_BE_LOST);
    let _ = running.kill_after(Duration::ZERO);
    fs::write(folder.file(), "from another program\n").expect("written");
    let mut next = hex(&folder.0);
    let found = tabs(&mut next);
    let at = |name: &str| found.iter().find(|tab| tab.0 == name).expect("a tab");
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(at("main.rs").1, "from another program\n");
    assert!(!at("main.rs").2);
    assert_eq!(only('a', &at("Unsaved main.rs").1), 20);
    let words = said(&mut next);
    assert!(
        words.contains("the files have changed on disk") && words.contains("main.rs"),
        "{words}"
    );
}

#[test]
fn a_file_that_is_gone_comes_back_as_a_tab_with_its_name() {
    let folder = Folder::new("gone");
    let mut running = Running::start("still", &folder);
    running.has_typed(20);
    std::thread::sleep(MAY_BE_LOST);
    let _ = running.kill_after(Duration::ZERO);
    fs::remove_file(folder.file()).expect("removed");
    let mut next = hex(&folder.0);
    let found = tabs(&mut next);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].0.as_str(), found[0].2), ("main.rs", true));
    assert_eq!(only('a', &found[0].1), 20);
}

#[test]
fn a_copy_that_can_not_be_read_stays_and_hex_says_where() {
    let folder = Folder::new("torn");
    let gone = folder.backups().join("run-1-1");
    fs::create_dir_all(&gone).expect("a folder of a Hex that is gone");
    fs::write(gone.join("0.hor"), [0x2f, 0x2f, 0xff, 0xfe, 0x00]).expect("a torn copy");
    let mut next = hex(&folder.0);
    let left = copies(&folder.backups().join("unreadable"));
    assert_eq!(left.len(), 1);
    let words = said(&mut next);
    assert!(words.contains(&left[0].display().to_string()), "{words}");
    drop(next);
    // Said once, not at every start.
    let mut again = hex(&folder.0);
    assert!(!said(&mut again).contains("can't be read"));
    assert_eq!(copies(&folder.backups()), left);
}

#[test]
fn a_copy_that_can_not_be_written_is_said_and_tried_again() {
    let folder = Folder::new("full");
    let mut window = hex(&folder.0);
    app(&mut window).open_file_at(folder.file(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    // A file where the folder should be stands for a disk that takes nothing.
    let mine = fs::read_dir(folder.backups())
        .expect("backups")
        .flatten()
        .map(|item| item.path())
        .find(|path| path.is_dir())
        .expect("the folder of this Hex");
    fs::remove_dir(&mine).expect("removed");
    fs::write(&mine, "").expect("in the way");
    window.types("x");
    let wait = |window: &mut Window, enough: &dyn Fn(&mut Window) -> bool| {
        let until = Instant::now() + Duration::from_secs(12);
        while !enough(window) {
            assert!(Instant::now() < until, "too long, it says {}", said(window));
            window.frame();
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    wait(&mut window, &|window| {
        said(window).contains("Can't back up unsaved changes in main.rs")
    });
    fs::remove_file(&mine).expect("out of the way");
    wait(&mut window, &|_| copies(&folder.backups()).len() == 1);
}

/// A window at rest draws no frame by itself, so Hex has to ask for the one that writes the copy.
#[test]
fn a_still_window_is_woken_for_the_copy_and_then_left_alone() {
    let folder = Folder::new("rest");
    let mut window = hex(&folder.0);
    app(&mut window).open_file_at(folder.file(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    window.types("x");
    let started = Instant::now();
    let mut frames = 0;
    // Only the frames it asks for, as in a window nobody touches.
    while let Some(wait) = app(&mut window).session_tick() {
        assert!(started.elapsed() < Duration::from_secs(10), "no end");
        std::thread::sleep(wait);
        window.frame();
        frames += 1;
    }
    assert_eq!(copies(&folder.backups()).len(), 1);
    assert!(frames <= 8, "{frames} frames for one letter");
}

/// Waits until the text typed last is on the disk, as a window in use does.
fn until_copied(window: &mut Window, folder: &Folder, copies_wanted: usize) {
    let until = Instant::now() + Duration::from_secs(10);
    while copies(&folder.backups()).len() != copies_wanted {
        assert!(Instant::now() < until, "too long, it says {}", said(window));
        window.frame();
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn leaving_asks_and_what_is_thrown_away_stays_away() {
    let folder = Folder::new("leaving");
    let mut window = hex(&folder.0);
    app(&mut window).open_file_at(folder.file(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    window.types("x");

    // The copy is on the disk while the question is up, and stays when the answer is to go on.
    assert!(!app(&mut window).confirm_and_shutdown());
    let asked = app(&mut window).asked().expect("a question");
    assert!(asked.contains("before Hex closes?"), "{asked}");
    assert_eq!(copies(&folder.backups()).len(), 1);
    app(&mut window).answer("Cancel");
    assert!(!app(&mut window).should_quit);
    assert_eq!(copies(&folder.backups()).len(), 1);
    assert!(!app(&mut window).confirm_and_shutdown());
    app(&mut window).answer("Don't Save");
    assert!(app(&mut window).should_quit, "it quits without being asked to once more");
    drop(window);
    assert_eq!(copies(&folder.backups()), Vec::<PathBuf>::new());
    assert_eq!(fs::read_to_string(folder.file()).expect("the file"), TEXT);
    let mut next = hex(&folder.0);
    assert!(tabs(&mut next).iter().all(|tab| !tab.2));
}

#[test]
fn a_change_typed_into_a_comparison_is_kept_as_the_text_of_the_file() {
    let folder = Folder::new("comparison");
    let mut window = hex(&folder.0);
    let file = folder.file();
    app(&mut window).with_editor(|editor| {
        editor.open_diff(&file, DiffKind::Changes, "main.rs", "old\n", TEXT, None);
    });
    window.frame();
    window.frame();
    let typed = app(&mut window).documents_with_shown_diff(|diff| {
        diff.right_editor_mut().insert_text("new ");
        diff.right_editor().document().text()
    });
    let typed = typed.expect("the comparison is shown");
    until_copied(&mut window, &folder, 1);
    let place = copies(&folder.backups()).remove(0);
    let copy = fs::read_to_string(&place).expect("the copy");
    let copy = crate::settings::parse_backup_text(&copy, place).expect("a whole copy");
    assert_eq!((copy.name.as_str(), &copy.text), ("main.rs", &typed));

    // Closed without saving, there is nothing left to bring back.
    app(&mut window).with_editor(|editor| {
        editor.close_tab_force(0);
    });
    until_copied(&mut window, &folder, 0);
}

#[test]
fn a_disk_that_is_full_at_the_start_is_asked_again() {
    let folder = Folder::new("full-start");
    fs::create_dir_all(folder.0.join("data")).expect("a folder");
    fs::write(folder.backups(), "").expect("in the way");
    let mut window = hex(&folder.0);
    assert!(said(&mut window).contains("Can't back up unsaved changes"));
    app(&mut window).open_file_at(folder.file(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    window.types("x");
    fs::remove_file(folder.backups()).expect("out of the way");
    until_copied(&mut window, &folder, 1);
}

/// A build that fills the disk makes every save wait. The window goes on, what is typed has its copy, and the file
/// gets the text of the moment it was saved in.
#[test]
fn a_busy_disk_holds_up_neither_the_window_nor_the_copies() {
    let folder = Folder::new("busy-disk");
    let file = folder.file();
    let mut window = hex(&folder.0);
    app(&mut window).open_file_at(file.clone(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    app(&mut window).with_mounted_editor(|code| code.document_mut().select_all());
    window.types("a");
    let hold = app(&mut window).editor.hold_saves();
    let held = hold.lock().expect("the disk");
    let started = Instant::now();
    app(&mut window).save_active(false);
    assert!(started.elapsed() < Duration::from_secs(2), "the window waited");
    window.frame();
    assert!(said(&mut window).contains("waiting for the disk"), "{}", said(&mut window));
    window.types("b");
    until_copied(&mut window, &folder, 1);
    assert_eq!(fs::read_to_string(&file).expect("the file"), TEXT);

    drop(held);
    let started = Instant::now();
    while app(&mut window).editor.is_writing() {
        assert!(started.elapsed() < Duration::from_secs(20), "never saved");
        window.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    window.frame();
    assert_eq!(fs::read_to_string(&file).expect("the file"), "a");
    assert!(said(&mut window).contains("Saved"));
    assert_eq!(tabs(&mut window), [("main.rs".to_owned(), "ab".to_owned(), true)]);
    app(&mut window).mount_active_editor();
    // Newer than the file, or the next Hex would take the file for one that somebody else changed.
    let written = |path: &Path| fs::metadata(path).and_then(|data| data.modified()).ok();
    let started = Instant::now();
    while !copies(&folder.backups()).first().is_some_and(|copy| written(copy) >= written(&file)) {
        assert!(started.elapsed() < Duration::from_secs(20), "the copy is older than the file");
        window.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Closing waits for a text and a scene that are still on their way, and has nothing left to ask about.
#[test]
fn hex_closes_when_a_busy_disk_has_the_last_text_and_the_last_scene() {
    let folder = Folder::new("closing-busy");
    let scene = folder.0.join("project/Main.scene.hor");
    let at = |x: u32| format!("scene 3d\nentity A {{\n    position: ({x}, 0, 0),\n}}\n");
    fs::write(&scene, at(1)).expect("a scene");
    // With a question Hex would stay.
    let mut window = hex(&folder.0);
    let hex = app(&mut window);
    hex.open_folder(folder.0.join("project"));
    hex.open_file_at(folder.file(), None, None);
    let id = hex.engine_mount();
    let hold = hex.editor.hold_saves();
    let (busy, is_busy) = std::sync::mpsc::channel();
    let (closing, is_closing) = std::sync::mpsc::channel();
    let disk = std::thread::spawn(move || {
        let _held = hold.lock().expect("the disk");
        busy.send(()).expect("somebody waits");
        // Free only a while after Hex began to close, however long the PC takes to get there.
        is_closing.recv().expect("Hex closes");
        std::thread::sleep(Duration::from_millis(300));
    });
    is_busy.recv().expect("busy");
    for (letter, x) in [("a", 2), ("b", 3)] {
        hex.with_editor(|editor| editor.insert_text(letter));
        hex.save_active(false);
        let view = hex.ui.get_mut::<EngineWorkspaceView>(id).expect("the Engine workspace");
        view.move_first(&scene, &format!("({x}, 0, 0)"));
        assert!(view.save_aside());
    }
    closing.send(()).expect("the disk is held");
    assert!(hex.confirm_and_shutdown());
    assert_eq!(fs::read_to_string(folder.file()).expect("the file"), format!("ab{TEXT}"));
    assert_eq!(fs::read_to_string(&scene).expect("the scene"), at(3));
    disk.join().expect("no panic");
}

/// The text of a save that is still on its way goes along when the file gets another name.
#[test]
fn a_file_renamed_while_it_is_saved_has_the_saved_text_under_its_new_name() {
    let folder = Folder::new("renamed");
    let (old, new) = (folder.file(), folder.0.join("project/other.rs"));
    let mut window = hex(&folder.0);
    app(&mut window).open_file_at(old.clone(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    app(&mut window).with_mounted_editor(|code| code.document_mut().select_all());
    window.types("a");
    let hold = app(&mut window).editor.hold_saves();
    let held = hold.lock().expect("the disk");
    app(&mut window).save_active(false);
    fs::rename(&old, &new).expect("another name");
    drop(held);
    app(&mut window).workspace_handle_rename(&old, &new, false);
    window.frame();
    assert_eq!(fs::read_to_string(&new).expect("the file"), "a");
    assert!(!old.exists(), "the old name came back");
    assert_eq!(tabs(&mut window), [("other.rs".to_owned(), "a".to_owned(), false)]);
    app(&mut window).mount_active_editor();
}

/// A letter typed after a file was written over is added to it, also when something was selected.
#[test]
fn a_file_read_again_from_the_disk_is_not_left_selected() {
    let folder = Folder::new("read-again");
    let file = folder.file();
    let mut window = hex(&folder.0);
    app(&mut window).open_file_at(file.clone(), None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    for (round, everything) in [(1, false), (2, true)] {
        let on_disk = format!("{TEXT}// round {round}\n");
        fs::write(&file, &on_disk).expect("changed by another program");
        app(&mut window).with_mounted_editor(|code| {
            let document = code.document_mut();
            if everything {
                document.select_all();
            } else {
                document.select(TextPosition::new(0, 0), TextPosition::new(0, 2));
            }
        });
        app(&mut window).with_editor(|editor| {
            let index = editor.index_of_path(&file).expect("the tab");
            editor.reload_tab(index).expect("read again");
        });
        app(&mut window).mount_active_editor();
        window.frame();
        assert_eq!(window.text(), on_disk);
        window.types("z");
        assert_eq!(window.text().replacen('z', "", 1), on_disk, "round {round}");
        app(&mut window).with_mounted_editor(|code| code.document_mut().undo());
    }
}

/// A full disk is said in Hex's own words. Only what Hex has no words for has the system's behind it.
#[test]
fn a_full_disk_is_said_plainly() {
    use std::io::{Error, ErrorKind};
    let full = Error::new(
        ErrorKind::StorageFull,
        "No space left on device (os error 28)",
    );
    assert_eq!(
        crate::settings::no_copy(&[], &full),
        "Can't back up unsaved changes: disk full. Save your files or free up disk space."
    );
    let names = ["main.rs".to_owned(), "lib.rs".to_owned()];
    let of_two = crate::settings::no_copy(&names, &full);
    assert!(of_two.contains("unsaved changes in main.rs, lib.rs: disk full"));
    let odd = crate::settings::no_copy(&[], &Error::other("the tape broke"));
    assert!(odd.ends_with("the tape broke. Save your files manually until this is fixed."), "{odd}");
}
