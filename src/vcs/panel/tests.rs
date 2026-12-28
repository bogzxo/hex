//! The panel in a window of its own, with real repositories in a scratch folder.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_input::{InputEvent, InputState, MouseButton};
use horizon_ui::controls::Tool as Button;
use horizon_ui::{Ui, Widget as _, WidgetId};

use super::*;
use crate::vcs::SmartCommitMode;
use crate::vcs::test_repository::{make, run};

const BOUNDS: Rect = Rect::new(0.0, 0.0, 400.0, 900.0);

fn git(folder: &Path, arguments: &[&str]) -> String {
    let done = Command::new("git").arg("-C").arg(folder).args(arguments).output().unwrap();
    assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim_end().to_owned()
}

/// The panel with repositories that have a commit each.
struct Shown {
    ui: Ui,
    id: WidgetId,
    input: InputState,
    vcs: SharedSourceControl,
    folder: PathBuf,
}

impl Shown {
    /// With one repository `a`, which has the files `one` and `two`.
    fn new(name: &str) -> Self {
        Self::with(name, &["a"], |_| {})
    }

    fn with(name: &str, repositories: &[&str], prepare: impl Fn(&Path)) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-git-panel-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let made: Vec<PathBuf> = repositories.iter().map(|name| folder.join(name)).collect();
        for (repository, name) in made.iter().zip(repositories) {
            std::fs::create_dir_all(repository).unwrap();
            make(repository, &[("main", &format!("Begin {name}"), &[("one", "1\n"), ("two", "2\n")])]);
            prepare(repository);
        }
        let vcs: SharedSourceControl = Rc::new(RefCell::new(SourceControl::new()));
        vcs.borrow_mut().attach_workspace(made);
        let mut ui = Ui::new();
        let id = ui.add(SourceControlView::of(SourceControlPanel::new(Rc::clone(&vcs))));
        ui.style_mut(id).unwrap().size = BOUNDS.size();
        ui.set_focus(Some(id));
        let many = repositories.len();
        let mut shown = Self { ui, id, input: InputState::default(), vcs, folder };
        shown.until("the repositories are read", |shown| {
            let vcs = shown.vcs.borrow();
            vcs.repositories().iter().filter(|repository| repository.status.is_some() || repository.asks.is_some()).count() == many
        });
        shown
    }

    fn at(&self, file: &str) -> PathBuf {
        self.folder.join("a").join(file)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.at(file), text).unwrap();
    }

    fn git(&self, arguments: &[&str]) -> String {
        git(&self.folder.join("a"), arguments)
    }

    fn frame(&mut self) {
        self.ui.update(&self.input, BOUNDS, 0.016);
        self.input.end_frame();
        self.ui.draw(&mut Canvas::new(), 1.0);
    }

    fn until(&mut self, what: &str, is_so: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !is_so(self) {
            assert!(start.elapsed() < Duration::from_secs(30), "{what}: {:?} {:?}", self.said(), self.vcs.borrow().last_notice());
            self.vcs.borrow_mut().tick(Instant::now());
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.frame();
    }

    /// Reads the repositories again and waits for a line.
    fn reads(&mut self, line: &str) {
        self.vcs.borrow_mut().request_refresh_all();
        self.until(line, |shown| shown.said().iter().any(|said| said == line));
    }

    fn view(&self) -> &SourceControlView {
        self.ui.get(self.id).unwrap()
    }

    /// Every line with its labels, its name, its note and what is said at the right.
    fn said(&self) -> Vec<String> {
        let line = |made: &Made| {
            let line = &made.line;
            let labels = line.labels.iter().map(|(said, _)| said);
            let says = line.says.iter().map(|(said, _)| said);
            let all: Vec<&str> = labels.chain([&line.name, &line.note]).chain(says).map(String::as_str).filter(|said| !said.is_empty()).collect();
            all.join(" ")
        };
        self.view().made.0.iter().map(line).collect()
    }

    fn place_of(&self, spot: Spot) -> Option<Rect> {
        self.view().place_of(BOUNDS, spot)
    }

    /// The buttons below the message.
    fn button(&self, id: &str) -> Option<Button> {
        self.view().buttons(COMMIT).iter().find(|button| button.id == id).cloned()
    }

    /// The words below the message, once there is something to say about it.
    fn about_message(&self) -> Option<String> {
        let vcs = self.vcs.borrow();
        self.view().about_message(&vcs, vcs.commit_draft_for(vcs.active_repository()?))
    }

    fn send(&mut self, event: InputEvent) {
        self.input.push(event);
        self.frame();
    }

    fn click(&mut self, at: Vec2) {
        for down in [true, false] {
            self.send(InputEvent::mouse(MouseButton::Left, down, at));
        }
    }

    /// Presses a part of the panel in its middle.
    fn press(&mut self, spot: Spot) {
        let area = self.place_of(spot).unwrap_or_else(|| panic!("{spot:?} is there"));
        self.click(area.center());
    }

    fn press_button(&mut self, id: &str) {
        let at = self.view().buttons(COMMIT).iter().position(|button| button.id == id).unwrap_or_else(|| panic!("{id} is there"));
        let area = self.view().button_place(BOUNDS, COMMIT, at).unwrap();
        self.click(area.center());
    }

    fn line(&self, name: &str) -> usize {
        self.view().made.0.iter().position(|made| made.line.name == name).unwrap_or_else(|| panic!("{name} in {:?}", self.said()))
    }

    fn place(&self, name: &str) -> Rect {
        self.view().list(LINES).unwrap().place(self.place_of(Spot::List(LINES)).unwrap(), self.line(name))
    }

    fn press_line(&mut self, name: &str) {
        let place = self.place(name);
        self.click(Vec2::new(place.x + 60.0, place.center().y));
    }

    fn types(&mut self, text: &str) {
        for letter in text.chars() {
            self.send(InputEvent::Text(letter.to_string()));
        }
    }

    fn key(&mut self, key: Key) {
        self.send(InputEvent::key(key, true));
        self.send(InputEvent::key(key, false));
    }

    fn with_primary(&mut self, key: Key) {
        let mac = cfg!(target_os = "macos");
        self.send(InputEvent::Modifiers(Modifiers { control: !mac, super_key: mac, ..Modifiers::default() }));
        self.key(key);
        self.send(InputEvent::Modifiers(Modifiers::default()));
    }

    fn draft(&self) -> String {
        let vcs = self.vcs.borrow();
        vcs.commit_draft_for(vcs.active_repository().unwrap()).to_owned()
    }

    /// The title of the card that is there.
    fn card(&self) -> Option<String> {
        self.view().notice(CARD).map(|card| card.words.title.clone())
    }

    fn heard(&mut self) -> Vec<String> {
        let actions = self.ui.drain_actions();
        actions.filter_map(|(_, action)| if let Action::Custom(said) = action { Some(said) } else { None }).collect()
    }

    fn goes_to(&mut self, repository: &str) {
        let root = self.folder.join(repository);
        self.vcs.borrow_mut().set_active_repository(Some(root));
        self.frame();
    }

    fn end(self) {
        let folder = self.folder.clone();
        drop(self);
        let _ = std::fs::remove_dir_all(folder);
    }
}

#[test]
fn a_message_is_written_like_any_text() {
    let mut shown = Shown::new("text");
    shown.press(Spot::Area(MESSAGE));
    let high = |shown: &Shown| shown.place_of(Spot::Area(MESSAGE)).unwrap().height;
    let low = high(&shown);
    shown.types("Frst line");
    shown.key(Key::Home);
    shown.key(Key::Right);
    shown.types("i");
    assert_eq!(shown.draft(), "First line");
    shown.key(Key::End);
    shown.key(Key::Enter);
    shown.types("why");
    assert_eq!(shown.draft(), "First line\nwhy");
    assert!(high(&shown) > low + 5.0, "it grows with its text");
    shown.with_primary(Key::Z);
    assert!(shown.draft().starts_with("First line") && !shown.draft().contains("why"), "{:?}", shown.draft());
    shown.with_primary(Key::A);
    shown.types("x");
    assert_eq!(shown.draft(), "x");
    shown.end();
}

#[test]
fn a_line_that_is_too_long_is_named_while_the_caret_is_in_it() {
    let mut shown = Shown::new("long");
    shown.vcs.borrow_mut().set_message_lengths(10, 20);
    shown.press(Spot::Area(MESSAGE));
    shown.types("0123456789");
    assert_eq!(shown.about_message(), None);
    shown.types("ab");
    assert_eq!(shown.about_message().as_deref(), Some("2 characters over the limit of 10 in this line"));
    shown.key(Key::Enter);
    shown.types("0123456789ab");
    assert_eq!(shown.about_message(), None, "the other lines may be longer");
    shown.key(Key::Up);
    assert_eq!(shown.about_message().as_deref(), Some("2 characters over the limit of 10 in this line"), "the caret is back in it");
    shown.end();
}

#[test]
fn every_repository_keeps_its_message_and_older_ones_come_back() {
    let mut shown = Shown::with("drafts", &["a", "b"], |_| {});
    shown.goes_to("a");
    shown.press(Spot::Area(MESSAGE));
    shown.types("for the first");
    shown.goes_to("b");
    assert_eq!(shown.draft(), "");
    shown.types("mine");
    shown.goes_to("a");
    assert_eq!(shown.draft(), "for the first");
    shown.goes_to("b");
    assert_eq!(shown.draft(), "mine");
    // Up goes to the beginning of the text first, and from there to the messages before.
    shown.key(Key::Home);
    shown.key(Key::Up);
    let start = Instant::now();
    while shown.draft() == "mine" {
        assert!(start.elapsed() < Duration::from_secs(30), "the older message comes");
        shown.key(Key::Up);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(shown.draft(), "Begin b");
    shown.key(Key::End);
    shown.key(Key::Down);
    assert_eq!(shown.draft(), "mine");
    shown.end();
}

#[test]
fn the_lines_say_what_is_staged_what_changed_and_what_was_done() {
    let mut shown = Shown::new("lines");
    shown.write("one", "1\nmore\nand more\n");
    shown.git(&["add", "one"]);
    shown.write("two", "3\n");
    std::fs::create_dir(shown.at("tools")).unwrap();
    shown.write("tools/pick.py", "pass\n");
    shown.reads("Staged 1 file, +2");
    shown.until("the history", |shown| shown.said().last().is_some_and(|line| line.contains("Begin a")));
    assert_eq!(
        shown.said(),
        [
            "Staged 1 file, +2",
            "one +2",
            "Changes 2 files, +1 \u{2212}1",
            "pick.py tools new",
            "two +1 \u{2212}1",
            "History 1 commit",
            "main Begin a now",
        ]
    );
    assert_eq!(shown.button(column::COMMIT).unwrap().text, "Commit 1 File");
    assert_eq!(shown.view().column.says.0, "", "without a remote there is nothing to push to");

    // A press on a head folds its part, and a file opens its comparison.
    shown.press_line("Changes");
    assert!(!shown.said().iter().any(|line| line.starts_with("two")), "{:?}", shown.said());
    shown.press_line("Changes");
    shown.press_line("two");
    assert_eq!(shown.heard(), [format!("vcs:open_diff:{}", shown.at("two").display())]);
    shown.end();
}

#[test]
fn a_commit_with_nothing_staged_asks_takes_all_or_says_why_not() {
    for (mode, name) in [(SmartCommitMode::Ask, "ask"), (SmartCommitMode::Always, "always"), (SmartCommitMode::Never, "never")] {
        let mut shown = Shown::new(name);
        shown.vcs.borrow_mut().set_smart_commit(mode);
        shown.write("one", "2\n");
        shown.write("new", "1\n");
        shown.reads("Changes 2 files, +1 \u{2212}1");
        shown.press(Spot::Area(MESSAGE));
        shown.types("second");
        if mode == SmartCommitMode::Never {
            let commit = shown.button(column::COMMIT).unwrap();
            assert!(commit.is_off && commit.text == "Nothing Staged", "{commit:?}");
            shown.with_primary(Key::Enter);
            assert_eq!(shown.git(&["log", "-1", "--format=%s"]), "Begin a");
            shown.end();
            continue;
        }
        shown.with_primary(Key::Enter);
        if mode == SmartCommitMode::Ask {
            assert_eq!(shown.card().as_deref(), Some("Commit all 2 changes?"));
            // The question loses nothing, so Enter says yes.
            shown.key(Key::Enter);
        }
        assert_eq!(shown.card(), None);
        shown.until("commit", |shown| shown.git(&["log", "-1", "--format=%s"]) == "second");
        assert_eq!(shown.git(&["status", "--short"]), "");
        shown.end();
    }
}

#[test]
fn a_commit_without_a_message_asks_for_one_in_its_field() {
    let mut shown = Shown::new("empty");
    shown.write("one", "2\n");
    shown.reads("Changes 1 file, +1 \u{2212}1");
    assert_eq!(shown.about_message(), None);
    shown.press_line("one");
    shown.press_button(column::COMMIT);
    assert_eq!((shown.about_message().as_deref(), shown.card()), (Some(NO_MESSAGE), None));
    // The caret is in it already.
    shown.types("n");
    assert_eq!((shown.draft().as_str(), shown.about_message()), ("n", None));
    shown.end();
}

#[test]
fn nothing_that_loses_work_goes_without_a_question() {
    let mut shown = Shown::new("lost");
    shown.write("one", "2\n");
    shown.reads("Changes 1 file, +1 \u{2212}1");
    shown.press_line("one");
    shown.key(Key::Delete);
    assert_eq!(shown.card().as_deref(), Some("Discard the changes in one?"));
    shown.key(Key::Enter);
    assert_eq!(shown.card(), None, "Enter says no to what can't be undone");
    assert_eq!(std::fs::read_to_string(shown.at("one")).unwrap(), "2\n");

    // Going on with something else is a no as well.
    shown.press_line("one");
    shown.key(Key::Delete);
    shown.press(Spot::Area(MESSAGE));
    assert_eq!(shown.card(), None);
    let repo = PathBuf::from("no-such-repository");
    let delete = |force| SourceControlAction::DeleteBranch { repo: repo.clone(), name: "topic".to_owned(), force };
    let abort = SourceControlAction::AbortOperation { repo: repo.clone(), operation: GitOperation::Rebasing };
    for action in [delete(true), abort, SourceControlAction::StashDrop { repo: repo.clone(), index: 0 }] {
        assert!(question_before(&action).is_some(), "{action:?}");
    }
    // Git itself refuses that one if it would lose something.
    assert_eq!(question_before(&delete(false)), None);
    shown.end();
}

/// Git refuses all files at once when one of them is new.
#[test]
fn all_changes_are_discarded_and_new_files_stay() {
    let mut shown = Shown::new("discard");
    shown.write("one", "2\n");
    shown.write("two", "3\n");
    shown.write("new", "1\n");
    shown.reads("Changes 3 files, +2 \u{2212}2");
    let head = shown.line("Changes");
    let tools = shown.view().made(head).unwrap().tools.clone();
    let which = tools.iter().position(|tool| *tool == Tool::Discard).unwrap();
    let place = shown.place("Changes");
    // The icons are at the end of the line, the last one first.
    let from_end = tools.len() - which;
    shown.click(Vec2::new(place.right() - from_end as f32 * 22.0 + 9.0, place.center().y));
    assert_eq!(shown.card().as_deref(), Some("Discard the changes in 2 files?"));
    shown.key(Key::Left);
    shown.key(Key::Enter);
    shown.until("the files are back", |shown| std::fs::read_to_string(shown.at("two")).is_ok_and(|text| text.trim() == "2"));
    assert_eq!(shown.git(&["status", "--short"]), "?? new");
    shown.end();
}

#[test]
fn the_space_bar_stages_and_unstages() {
    let mut shown = Shown::new("space");
    shown.write("one", "2\n");
    shown.reads("Changes 1 file, +1 \u{2212}1");
    shown.press_line("one");
    shown.key(Key::Space);
    shown.until("it is staged", |shown| shown.said().iter().any(|line| line.starts_with("Staged 1 file")));
    shown.press_line("one");
    shown.key(Key::Space);
    shown.until("it isn't any more", |shown| !shown.said().iter().any(|line| line.starts_with("Staged")));
    shown.end();
}

#[test]
fn a_search_goes_through_all_parts_and_escape_ends_it() {
    let mut shown = Shown::new("search");
    shown.write("one", "2\n");
    shown.write("two", "3\n");
    shown.reads("Changes 2 files, +2 \u{2212}2");
    shown.until("the history", |shown| shown.said().last().is_some_and(|line| line.contains("Begin a")));
    assert_eq!(shown.place_of(Spot::Field(SEARCH)), None);
    shown.with_primary(Key::F);
    shown.types("ond");
    shown.key(Key::Left);
    shown.key(Key::Left);
    shown.key(Key::Delete);
    assert_eq!(shown.vcs.borrow().filter(), "od");
    shown.key(Key::Home);
    shown.key(Key::Delete);
    shown.key(Key::Delete);
    shown.types("on");
    assert_eq!(shown.vcs.borrow().filter(), "on");
    assert_eq!(shown.said(), ["Changes 1 of 2 files, +1 \u{2212}1", "one +1 \u{2212}1", "History 0 of 1 commit"]);
    assert_eq!(shown.draft(), "", "it isn't the message");
    // Escape empties the field, and goes with the second press.
    shown.key(Key::Escape);
    assert_eq!((shown.vcs.borrow().filter(), shown.view().is_searching), ("", true));
    shown.key(Key::Escape);
    assert_eq!(shown.place_of(Spot::Field(SEARCH)), None);
    assert_eq!(shown.view().spot(), Some(Spot::List(LINES)));
    shown.end();
}

#[test]
fn the_card_names_the_settings_that_start_programs() {
    let mut shown = Shown::with("trust", &["a"], |repository| {
        for at in 0..7 {
            git(repository, &["config", &format!("filter.x{at}.clean"), "x"]);
        }
    });
    let words = shown.view().notice(CARD).expect("a card").words.clone();
    assert_eq!(words.title, "Git is blocked for this repository");
    assert!(words.place.ends_with("a") && Path::new(&words.place).is_absolute(), "{}", words.place);
    assert_eq!(words.reason.lines().filter(|line| line.starts_with("filter.x")).count(), 5, "{}", words.reason);
    assert!(words.reason.contains("\nand 2 more\n"), "{}", words.reason);
    // Without git there is nothing else to press but the icon that reads it again.
    let there = [Spot::Row(BRANCH), Spot::Area(MESSAGE), Spot::Bar(COMMIT), Spot::Notice(CARD), Spot::Bar(HEAD)];
    assert_eq!(there.map(|spot| shown.place_of(spot).is_some()), [true, false, false, true, true]);
    assert!(!shown.view().row(BRANCH).unwrap().is_live);
    let head: Vec<&str> = shown.view().buttons(HEAD).iter().map(|button| button.id.as_str()).collect();
    assert_eq!(head, [column::REFRESH]);
    // The keyboard begins at the choice that changes nothing.
    shown.key(Key::Enter);
    assert!(shown.vcs.borrow().repositories()[0].asks.is_some());
    shown.end();
}

#[test]
fn a_merge_says_what_it_brings_and_how_it_goes_on() {
    let mut shown = Shown::with("merge", &["a"], |repository| {
        for (branch, text) in [("slower", "slow\n"), ("main", "fast\n")] {
            if branch != "main" {
                git(repository, &["switch", "-q", "-c", branch]);
            } else {
                git(repository, &["switch", "-q", "main"]);
            }
            std::fs::write(repository.join("one"), text).unwrap();
            git(repository, &["commit", "-q", "-a", "-m", branch]);
        }
        let merged = Command::new("git").arg("-C").arg(repository).args(["merge", "slower"]).output().unwrap();
        assert!(!merged.status.success());
    });
    let head = |shown: &Shown| {
        let column = &shown.view().column;
        let names: String = column.branch.iter().map(|(said, _)| said.as_str()).collect();
        (names, column.says.0.clone(), shown.button(column::COMMIT).unwrap())
    };
    shown.until("the conflicts are counted", |shown| shown.said().iter().any(|line| line.starts_with("Commits on main")));
    let (names, says, commit) = head(&shown);
    assert_eq!((names.as_str(), says.as_str()), ("Merging slower into main", "1 conflict left in 1 of 1 file"));
    assert!(commit.is_off && commit.text == "Commit Merge" && shown.button(column::WAYS).is_none(), "{commit:?}");
    assert!(shown.button(column::ABORT).is_some() && shown.place_of(Spot::Area(MESSAGE)).is_none());
    assert!(!shown.view().row(BRANCH).unwrap().is_live, "no other branch can be chosen now");
    let said = shown.said();
    assert_eq!(said[..2], ["Conflicts 1 file", "one 1 conflict"]);
    // The commits that only one side has. The times are those of now.
    let brought: Vec<&str> = said.iter().map(String::as_str).filter(|line| line.starts_with("Incoming From") || line.starts_with("Commits on") || line.ends_with(" now")).collect();
    assert_eq!(brought[..4], ["Incoming From slower 1 commit", "slower now", "Commits on main 1 commit", "main now"]);
    let path = shown.at("one");
    shown.vcs.borrow_mut().set_open_merge(Some((path.clone(), 1, 2)));
    shown.until("the merge editor is halfway", |shown| shown.said()[1] == "one 1 of 2 left");
    shown.vcs.borrow_mut().set_open_merge(Some((path, 0, 2)));
    shown.until("the merge editor is through", |shown| shown.said()[1] == "one resolved, not saved");
    assert_eq!(head(&shown).1, "Conflicts resolved, file unsaved");
    shown.vcs.borrow_mut().set_open_merge(None);
    shown.press_line("one");
    assert_eq!(shown.heard(), [format!("vcs:open_merge:{}", shown.at("one").display())]);

    shown.write("one", "both\n");
    shown.git(&["add", "one"]);
    shown.vcs.borrow_mut().request_refresh_all();
    shown.until("it is resolved", |shown| shown.said().first().is_some_and(|line| line == "Merged 1 file, +1 \u{2212}1"));
    assert_eq!(shown.said()[1], "one merged");
    let (_, says, commit) = head(&shown);
    assert_eq!(says, "All conflicts are resolved");
    assert!(!commit.is_off && shown.place_of(Spot::Area(MESSAGE)).is_some() && shown.draft().starts_with("Merge branch 'slower'"));
    shown.press_button(column::COMMIT);
    shown.until("the merge is a commit", |shown| shown.git(&["log", "-1", "--format=%P"]).contains(' '));
    shown.end();
}

#[test]
fn tab_goes_through_the_parts_and_out_at_the_end() {
    let mut shown = Shown::new("tab");
    shown.write("one", "2\n");
    shown.reads("Changes 1 file, +1 \u{2212}1");
    shown.press(Spot::Area(MESSAGE));
    let at = |shown: &Shown| shown.view().spot().unwrap();
    let mut seen = vec![at(&shown)];
    while seen.last() != Some(&Spot::List(LINES)) && seen.len() < 12 {
        shown.key(Key::Tab);
        seen.push(at(&shown));
    }
    assert_eq!(seen, [Spot::Area(MESSAGE), Spot::Bar(COMMIT), Spot::List(LINES)]);
    shown.end();
}

#[test]
fn the_other_ways_to_commit_open_with_the_keyboard_alone() {
    let mut shown = Shown::new("ways");
    shown.write("one", "2\n");
    shown.reads("Changes 1 file, +1 \u{2212}1");
    shown.press(Spot::Area(MESSAGE));
    shown.types("mended");
    shown.key(Key::Tab);
    shown.key(Key::Right);
    shown.key(Key::Enter);
    let menu = shown.view().overlay_bounds(BOUNDS, BOUNDS).expect("the menu is open");
    let button = shown.view().button_place(BOUNDS, COMMIT, 1).unwrap();
    assert!(menu.y >= button.bottom(), "below its button");
    shown.key(Key::Escape);
    assert_eq!(shown.view().overlay_bounds(BOUNDS, BOUNDS), None);
    shown.end();
}

#[test]
fn a_folder_without_a_repository_says_what_can_be_done() {
    let folder = std::env::temp_dir().join(format!("hex-git-panel-none-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let vcs: SharedSourceControl = Rc::new(RefCell::new(SourceControl::new()));
    let mut view = SourceControlPanel::new(Rc::clone(&vcs));
    assert_eq!(view.column.notes, ["Searching for repositories..."]);
    vcs.borrow_mut().attach_workspace(vec![folder.clone()]);
    let start = Instant::now();
    while view.column.offers.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(30), "{:?}", view.column.notes);
        vcs.borrow_mut().pump();
        view.look();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(view.column.offers, [Offer::Initialize, Offer::Clone]);
    vcs.borrow_mut().set_enabled(false);
    view.look();
    assert!(view.column.offers.is_empty() && view.column.notes[0].contains("disabled in the settings"));
    vcs.borrow_mut().set_enabled(true);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Commits on `main` after the first one, `Step 1` and so on.
fn makes_steps(repository: &Path, count: usize) {
    use std::fmt::Write;
    let mut told = String::new();
    for step in 1..=count {
        let message = format!("Step {step}\n");
        let from = if step == 1 { "from refs/heads/main^0\n" } else { "" };
        write!(told, "commit refs/heads/main\ncommitter Test <test@example.com> {} +0000\n", 1_700_000_000 + step).unwrap();
        write!(told, "data {}\n{message}\n{from}", message.len()).unwrap();
    }
    run(repository, &["fast-import", "--quiet"], told.as_bytes());
}

#[test]
fn the_history_says_how_far_back_it_goes_and_goes_further() {
    let mut shown = Shown::with("older", &["a"], |repository| makes_steps(repository, 360));
    let head = |shown: &Shown| shown.said().into_iter().find(|said| said.starts_with("History"));
    let is_said = |said: &'static str| move |shown: &Shown| head(shown).as_deref() == Some(said);
    shown.until("the newest", is_said("History latest 350 commits"));
    assert_eq!(shown.said().last().map(String::as_str), Some("Show Older Commits"));

    // What isn't among them can be older.
    shown.with_primary(Key::F);
    shown.types("Begin a");
    assert_eq!(shown.said(), ["Changes none", "History 0 of the latest 350", "Search Older Commits"]);
    shown.press_line("Search Older Commits");
    shown.until("the older ones", is_said("History 1 of 361 commits"));
    assert_eq!(shown.said().len(), 3, "{:?}", shown.said());
    shown.line("Begin a");

    // A look at git doesn't take them away again.
    shown.vcs.borrow_mut().request_refresh_all();
    shown.until("git was asked again", |shown| !shown.vcs.borrow().graph().loading);
    assert_eq!(head(&shown).as_deref(), Some("History 1 of 361 commits"));
    shown.vcs.borrow_mut().set_filter("Nothing is called so".to_owned());
    shown.frame();
    assert_eq!(shown.said(), ["Changes none", "History 0 of 361 commits"]);
    shown.vcs.borrow_mut().set_filter(String::new());
    shown.frame();
    assert_eq!(head(&shown).as_deref(), Some("History 361 commits"));
    assert!(!shown.said().iter().any(|said| said.contains("Older")));
    shown.end();
}

#[test]
fn the_arrow_keys_go_on_into_the_older_commits() {
    let mut shown = Shown::with("older-keys", &["a"], |repository| makes_steps(repository, 360));
    let older = "Show Older Commits";
    shown.until("the newest", |shown| shown.said().last().is_some_and(|said| said == older));
    shown.view();
    shown.ui.get_mut::<SourceControlView>(shown.id).unwrap().asks().keyboard(LINES);
    shown.frame();
    shown.key(Key::End);
    assert_eq!(shown.view().chosen, Some(shown.line(older)));
    shown.key(Key::Enter);
    shown.until("all of them", |shown| shown.said().last().is_some_and(|said| said.starts_with("Begin a")));
    assert_eq!(shown.view().chosen, Some(shown.line("Step 11")));
    shown.key(Key::Down);
    assert_eq!(shown.view().chosen, Some(shown.line("Step 10")));
    shown.end();
}

#[test]
fn a_hash_is_looked_up_in_all_of_the_history() {
    let mut shown = Shown::with("by-hash", &["a"], |repository| makes_steps(repository, 360));
    shown.until("the newest", |shown| shown.said().iter().any(|said| said == "History latest 350 commits"));
    let hash = shown.git(&["rev-parse", "main~360"]);
    for wanted in [&hash[..9], &hash.to_uppercase()] {
        shown.vcs.borrow_mut().set_filter(wanted.to_owned());
        shown.until("The first commit", |shown| shown.said().iter().any(|said| said == "History 1 found"));
        assert_eq!(shown.view().made.0.iter().filter(|made| made.line.name == "Begin a").count(), 1, "{:?}", shown.said());
        shown.heard();
        shown.press_line("Begin a");
        assert_eq!(shown.heard(), [format!("vcs:show_commit:{hash}")]);
        shown.vcs.borrow_mut().set_filter(String::new());
        shown.frame();
    }
    shown.end();
}
