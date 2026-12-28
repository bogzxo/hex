//! Questions in the window of Hex, one at a time. Nothing in Hex waits for an answer: [`HexApp::ask`] is given what goes on
//! after it.
//!
//! A step that can't go on without the answer, such as closing a tab, uses [`HexApp::answer_to`]. It asks and says that there
//! is no answer yet, so the step stops there. Once there is one, the step is done again and finds it.
//! [`HexApp::from_the_beginning`] says where that begins.
//!
//! [`HexApp::pick`] asks for a file in the same way, in the dialog of the system.

use std::collections::VecDeque;
use std::rc::Rc;

use horizon::ui::dialogs::{Dialog, DialogChoice};
use horizon::ui::file_browser::{FileDialogRequest, UIFileDialogOutcome};
use horizon::ui::platform::{PendingDialogSlot, PlatformDialogOutcome, PlatformDialogs};
use horizon::ui::{Action, WidgetId};

use super::HexApp;
use super::engine_mode::window::front_ui;

/// The answers of [`Question::save`]. What gives up is always the last one.
pub(super) const SAVE: usize = 0;
pub(super) const DONT_SAVE: usize = 1;

/// The question that is there as long as a file dialog is open beside the window.
const FILE_DIALOG: &str = "file dialog";

/// Something that can be done once more.
type Again = Rc<dyn Fn(&mut HexApp)>;
type Then = Box<dyn FnOnce(&mut HexApp, Option<usize>)>;
/// What was answered to which question.
type Given = Vec<(String, usize)>;

pub(super) struct Question {
    /// What it is about. The same isn't asked twice at once, and an answer is found by it.
    key: String,
    heading: String,
    message: String,
    code: String,
    facts: Vec<(String, String)>,
    answers: Vec<DialogChoice>,
    can_be_left: bool,
}

impl Question {
    pub(super) fn of(key: impl Into<String>, heading: impl Into<String>, message: impl Into<String>, answers: Vec<DialogChoice>) -> Self {
        Self { key: key.into(), heading: heading.into(), message: message.into(), code: String::new(), facts: Vec::new(), answers, can_be_left: false }
    }

    /// `yes` is what most want, and Enter gives it. `no` changes nothing.
    pub(super) fn new(key: impl Into<String>, heading: impl Into<String>, message: impl Into<String>, [yes, no]: [&str; 2]) -> Self {
        Self::of(key, heading, message, vec![DialogChoice::new(yes), DialogChoice::new(no)])
    }

    /// `yes` runs foreign code or can't be undone, so Enter says `no` and neither stands out.
    pub(super) fn careful(key: impl Into<String>, heading: impl Into<String>, message: impl Into<String>, [yes, no]: [&str; 2]) -> Self {
        Self::of(key, heading, message, vec![DialogChoice::new(yes).risky(true), DialogChoice::new(no)])
    }

    /// Whether something is saved before it closes: [`SAVE`], [`DONT_SAVE`] or neither.
    pub(super) fn save(key: impl Into<String>, heading: impl Into<String>, message: impl Into<String>, save: &str) -> Self {
        let answers = [save, "Don't Save", "Cancel"].map(DialogChoice::new).to_vec();
        Self::of(key, heading, message, answers)
    }

    /// A command, a path or an address below the text, all of it.
    pub(super) fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = code.into();
        self
    }

    /// Names with what belongs to each, one below the other.
    pub(super) fn with_facts(mut self, facts: Vec<(String, String)>) -> Self {
        self.facts = facts;
        self
    }

    /// Each answer changes something. Escape closes the question without one.
    pub(super) const fn that_can_be_left(mut self) -> Self {
        self.can_be_left = true;
        self
    }
}

#[derive(Default)]
pub(super) struct AskState {
    shown: Option<Shown>,
    waiting: VecDeque<Waiting>,
    /// The answers so far to what is done again now.
    given: Given,
    /// What is done again after an answer.
    beginning: Option<Again>,
    /// Where the answer of the open file dialog will be.
    file_dialog: Option<PendingDialogSlot>,
}

struct Waiting {
    question: Question,
    then: Then,
    given: Given,
    /// In the window that the Engine workspace has of its own.
    beside: bool,
}

struct Shown {
    widget: WidgetId,
    key: String,
    then: Then,
    given: Given,
    beside: bool,
    /// What had the keyboard before.
    previous: Option<WidgetId>,
}

impl HexApp {
    /// Asks, and goes on with the number of the answer, or with none if the question was left without one. It is shown in the
    /// next frame, after what is being done now has found its end.
    pub(super) fn ask(&mut self, question: Question, then: impl FnOnce(&mut Self, Option<usize>) + 'static) {
        if self.is_asked(&question.key) {
            return;
        }
        let beside = self.engine_state.out.is_some() && self.engine_state.windows.has_keyboard;
        let given = self.ask_state.given.clone();
        self.ask_state.waiting.push_back(Waiting { question, then: Box::new(then), given, beside });
        self.ask_ui(beside).request_redraw();
    }

    /// Asks something whose first answer is the only one that does anything.
    pub(super) fn ask_if(&mut self, question: Question, then: impl FnOnce(&mut Self) + 'static) {
        self.ask(question, move |app, answer| {
            if answer == Some(0) {
                then(app);
            }
        });
    }

    /// The answer to a question, or none if nobody has given it yet. Then it is asked now, and if the answer doesn't give up,
    /// what [`Self::from_the_beginning`] was told is done once more.
    pub(super) fn answer_to(&mut self, question: Question) -> Option<usize> {
        if let Some(answer) = self.remembered_answer(&question.key) {
            return Some(answer);
        }
        let key = question.key.clone();
        let gives_up = question.answers.len() - 1;
        let again = self.ask_state.beginning.clone();
        debug_assert!(again.is_some(), "nothing would follow the answer to {key}");
        self.ask(question, move |app, answer| {
            if let Some(answer) = answer.filter(|answer| *answer != gives_up) {
                app.ask_state.given.push((key, answer));
                if let Some(again) = again {
                    again(app);
                }
            }
        });
        None
    }

    /// The answer to `key` in what is done again now, for one that was remembered with [`Self::remember_answer`].
    pub(super) fn remembered_answer(&self, key: &str) -> Option<usize> {
        self.ask_state.given.iter().find(|(given, _)| given == key).map(|(_, answer)| *answer)
    }

    /// Remembers an answer under one more key as long as the same thing is done again.
    pub(super) fn remember_answer(&mut self, key: String, answer: usize) {
        if self.remembered_answer(&key).is_none() {
            self.ask_state.given.push((key, answer));
        }
    }

    /// Does `act`. If a question comes up in it, `again` is what follows the answer, however deep in it the question was. Within
    /// another one it is what the outer one was told, so that nothing of it is left out.
    pub(super) fn from_the_beginning<R>(&mut self, again: impl Fn(&mut Self) + 'static, act: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.ask_state.beginning.take();
        self.ask_state.beginning = Some(before.clone().unwrap_or_else(|| Rc::new(again)));
        let result = act(self);
        self.ask_state.beginning = before;
        result
    }

    /// What [`Self::from_the_beginning`] was told, with the answers so far, for a step that waits for something other than an
    /// answer. Nothing when nobody told it anything.
    pub(super) fn done_again_later(&self) -> Option<Box<dyn FnOnce(&mut Self)>> {
        let again = self.ask_state.beginning.clone()?;
        let given = self.ask_state.given.clone();
        Some(Box::new(move |app| {
            app.ask_state.given = given;
            again(app);
            app.ask_state.given.clear();
        }))
    }

    /// Asks for a file or a folder in the dialog of the system, and goes on with what was picked. On Windows and macOS `then`
    /// is done when this returns. On Linux the window would stand still that long, so it goes on behind a question that can
    /// only be cancelled, and `then` comes later. It has to look whether what it is about is still there. One dialog is open
    /// at a time.
    pub(super) fn pick(&mut self, request: &FileDialogRequest, then: impl FnOnce(&mut Self, String) + 'static) {
        self.pick_to_go_on(request, |app, picked| {
            then(app, picked);
            false
        });
    }

    /// As [`Self::pick`], for a step of something longer, such as the save before a tab closes. `then` says whether the step is
    /// done, and so does this. If it comes later, what [`Self::from_the_beginning`] was told is done once more after it.
    pub(super) fn pick_to_go_on(&mut self, request: &FileDialogRequest, then: impl FnOnce(&mut Self, String) -> bool + 'static) -> bool {
        if self.is_asked(FILE_DIALOG) {
            self.set_status("A file dialog is already open", true);
            return false;
        }
        let Some(slot) = PlatformDialogs::begin_request(request, self.tools.debug.waker()) else { return false };
        if let Some(outcome) = slot.take() {
            return self.picked_in(outcome).is_some_and(|picked| then(self, picked));
        }
        self.ask_state.file_dialog = Some(slot);
        let again = self.done_again_later();
        let question = Question::of(FILE_DIALOG, request.title.clone(), "The file dialog is open.", vec![DialogChoice::new("Cancel")]);
        self.ask(question, move |app, answer| {
            let slot = app.ask_state.file_dialog.take();
            let outcome = slot.filter(|_| answer.is_none()).and_then(|slot| slot.take());
            if let Some(picked) = outcome.and_then(|outcome| app.picked_in(outcome))
                && then(app, picked)
                && let Some(again) = again
            {
                again(app);
            }
        });
        false
    }

    fn picked_in(&mut self, outcome: PlatformDialogOutcome) -> Option<String> {
        match outcome {
            PlatformDialogOutcome::File(UIFileDialogOutcome::Picked(picked)) => Some(picked),
            PlatformDialogOutcome::Unavailable => {
                self.set_status("No file dialog is available. Install xdg-desktop-portal or zenity.", true);
                None
            }
            _ => None,
        }
    }

    /// Whether this question is on the screen or will be in a moment.
    pub(super) fn is_asked(&self, key: &str) -> bool {
        let state = &self.ask_state;
        state.shown.as_ref().is_some_and(|shown| shown.key == key) || state.waiting.iter().any(|waiting| waiting.question.key == key)
    }

    /// Whether any question is on the screen or will be in a moment.
    pub(super) fn asks_something(&self) -> bool {
        self.ask_state.shown.is_some() || !self.ask_state.waiting.is_empty()
    }

    fn ask_ui(&mut self, beside: bool) -> &mut horizon::ui::Ui {
        match &mut self.engine_state.out {
            Some(out) if beside => &mut out.ui,
            _ => &mut self.ui,
        }
    }

    /// Shows the next question in the window that is drawn now. Once a frame.
    pub(super) fn ask_tick(&mut self) {
        let at_work = self.engine_state.windows.at_work;
        if let Some(shown) = &self.ask_state.shown {
            let (widget, beside) = (shown.widget, shown.beside);
            let has_picked = shown.key == FILE_DIALOG && beside == at_work && self.ask_state.file_dialog.as_ref().is_some_and(PendingDialogSlot::is_finished);
            // A window that was closed has taken its question along.
            if has_picked || !self.ask_ui(beside).is_alive(widget) {
                self.ask_finish(None);
            }
            return;
        }
        let has_own_window = self.engine_state.out.is_some();
        let Some(next) = self.ask_state.waiting.pop_front_if(|next| (next.beside && has_own_window) == at_work) else { return };
        let Question { key, heading, message, code, facts, answers, can_be_left } = next.question;
        let mut dialog = Dialog::new(heading, message, answers).with_code(code).with_facts(facts);
        if can_be_left {
            dialog = dialog.that_can_be_left();
        }
        let z = self.popup_next_z();
        let ui = front_ui!(self);
        let previous = ui.focused();
        let widget = ui.add(dialog);
        ui.set_z(widget, z);
        ui.set_modal(widget, true);
        ui.set_keyboard_focus(Some(widget));
        self.ask_state.shown = Some(Shown { widget, key, then: next.then, given: next.given, beside: at_work, previous });
    }

    /// What was pressed in the question. Whether `widget` was it.
    pub(super) fn ask_answered(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.ask_state.shown.as_ref().is_none_or(|shown| shown.widget != widget) {
            return false;
        }
        match action {
            Action::Selected(answer) => self.ask_finish(Some(*answer)),
            Action::Custom(name) if name == "dialog.cancel" || name == "dialog.closed" => self.ask_finish(None),
            _ => {}
        }
        true
    }

    fn ask_finish(&mut self, answer: Option<usize>) {
        let Some(shown) = self.ask_state.shown.take() else { return };
        let ui = self.ask_ui(shown.beside);
        ui.dismiss(shown.widget);
        ui.set_keyboard_focus(shown.previous);
        ui.request_redraw();
        self.ask_state.given = shown.given;
        (shown.then)(self, answer);
        self.ask_state.given.clear();
    }
}

#[cfg(test)]
impl HexApp {
    /// The heading and the text of the question that is on the screen, or would be in the next frame.
    pub(super) fn asked(&mut self) -> Option<String> {
        self.ask_tick();
        let shown = self.ask_state.shown.as_ref()?;
        let (widget, beside) = (shown.widget, shown.beside);
        let dialog = self.ask_ui(beside).get::<Dialog>(widget)?;
        let facts = dialog.facts().iter().map(|(name, says)| format!("\n{name}: {says}")).collect::<String>();
        Some(format!("{}\n{}\n{}{facts}", dialog.heading(), dialog.message(), dialog.code()))
    }

    /// Presses the button of the question that says `label`.
    pub(super) fn answer(&mut self, label: &str) {
        let asked = self.asked().expect("a question");
        let shown = self.ask_state.shown.as_ref().expect("a question");
        let (widget, beside) = (shown.widget, shown.beside);
        let dialog = self.ask_ui(beside).get::<Dialog>(widget).expect("the dialog");
        let at = dialog.choices().iter().position(|choice| choice.label == label);
        self.ask_finish(Some(at.unwrap_or_else(|| panic!("no {label} for {asked}"))));
    }

    /// Escape, where that is no answer.
    pub(super) fn leave_question(&mut self) {
        assert!(self.asked().is_some(), "a question");
        self.ask_finish(None);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use horizon::ui::platform::{DialogWakeCallback, PlatformDialogProvider};
    use horizon_input::Key;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;

    fn done(folder: std::path::PathBuf, window: Window) {
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Dialogs beside the window, as on Linux. They stay open until the test answers.
    #[derive(Default)]
    struct Beside(Mutex<Vec<PendingDialogSlot>>);

    impl PlatformDialogProvider for Beside {
        fn open_file(&self, _: &FileDialogRequest) -> Option<String> {
            panic!("the window would stand still")
        }

        fn open_folder(&self, _: &FileDialogRequest) -> Option<String> {
            panic!("the window would stand still")
        }

        fn save_file(&self, _: &FileDialogRequest) -> Option<String> {
            panic!("the window would stand still")
        }

        fn keeps_window_alive(&self) -> bool {
            false
        }

        fn spawn_request(&self, _: &FileDialogRequest, _: Option<DialogWakeCallback>) -> PendingDialogSlot {
            let slot = PendingDialogSlot::new();
            self.0.lock().expect("the dialogs").push(slot.clone());
            slot
        }
    }

    impl Beside {
        fn opened(&self) -> usize {
            self.0.lock().expect("the dialogs").len()
        }

        /// Answers the dialog that was opened last.
        fn picks(&self, path: &Path) {
            let picked = UIFileDialogOutcome::Picked(path.to_string_lossy().into_owned());
            self.0.lock().expect("the dialogs").last().expect("a dialog").resolve(PlatformDialogOutcome::File(picked));
        }
    }

    fn frames(window: &mut Window) {
        window.frame();
        window.frame();
    }

    #[test]
    fn the_window_goes_on_while_a_file_dialog_is_open() {
        let dialogs = Arc::new(Beside::default());
        let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
        let (mut window, folder) = with_a_file("pick-beside");
        let (old, new) = (folder.join("project/main.rs"), folder.join("project/new.rs"));
        app(&mut window).dispatch(AppAction::SaveActiveAs);
        frames(&mut window);
        assert!(app(&mut window).asked().is_some_and(|asked| asked.starts_with("Save File As")));
        // The text behind it gets no keys, and there is no second dialog.
        window.types("x");
        app(&mut window).dispatch(AppAction::OpenFileDialog);
        assert_eq!((dialogs.opened(), app(&mut window).status.message.as_str()), (1, "A file dialog is already open"));
        assert!(!new.exists());
        dialogs.picks(&new);
        frames(&mut window);
        assert_eq!(app(&mut window).asked(), None);
        let text = std::fs::read_to_string(&old).expect("the file");
        assert_eq!(std::fs::read_to_string(&new).expect("the new file"), text);
        assert_eq!(app(&mut window).editor.active_path(), Some(&*new));

        // A dialog that was given up has no say any more.
        let other = folder.join("project/other.rs");
        app(&mut window).dispatch(AppAction::SaveActiveAs);
        app(&mut window).answer("Cancel");
        dialogs.picks(&other);
        frames(&mut window);
        assert!(!other.exists() && app(&mut window).asked().is_none());
        done(folder, window);
    }

    #[test]
    fn what_was_picked_goes_to_its_own_tab_or_nowhere() {
        let dialogs = Arc::new(Beside::default());
        let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
        let (mut window, folder) = with_a_file("pick-tab");
        let (second, new) = (folder.join("project/second.rs"), folder.join("project/new.rs"));
        std::fs::write(&second, "// second\n").expect("a file");
        app(&mut window).dispatch(AppAction::SaveActiveAs);
        // An agent can open a file meanwhile.
        app(&mut window).dispatch(AppAction::OpenFile(second.clone()));
        assert_eq!(app(&mut window).editor.active_path(), Some(&*second));
        dialogs.picks(&new);
        frames(&mut window);
        let text = std::fs::read_to_string(folder.join("project/main.rs")).expect("the file");
        assert_eq!(std::fs::read_to_string(&new).expect("the new file"), text);

        let gone = folder.join("project/gone.rs");
        app(&mut window).dispatch(AppAction::SaveActiveAs);
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        dialogs.picks(&gone);
        frames(&mut window);
        assert!(!gone.exists());
        assert!(app(&mut window).status.message.starts_with("Not saved"), "{}", app(&mut window).status.message);
        done(folder, window);
    }

    /// A new notebook is asked for its file on the way to the end of its tab.
    #[test]
    fn a_tab_closes_after_its_file_was_picked_and_stays_if_nobody_picks_one() {
        let dialogs = Arc::new(Beside::default());
        let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
        let (mut window, folder) = with_a_file("pick-close");
        app(&mut window).dispatch(AppAction::RunCommand("notebook.new".to_owned()));
        frames(&mut window);
        window.types("first = 1");
        frames(&mut window);
        let open = app(&mut window).editor.tabs().len();
        for (round, action) in [AppAction::CloseActiveTab, AppAction::Quit].into_iter().enumerate() {
            app(&mut window).dispatch(action);
            app(&mut window).answer("Save");
            assert_eq!(dialogs.opened(), round + 1);
            app(&mut window).answer("Cancel");
            frames(&mut window);
            assert_eq!((app(&mut window).editor.tabs().len(), app(&mut window).asked()), (open, None));
        }
        let file = folder.join("project/mine.ipynb");
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        app(&mut window).answer("Save");
        dialogs.picks(&file);
        frames(&mut window);
        assert_eq!((app(&mut window).editor.tabs().len(), app(&mut window).asked()), (open - 1, None));
        assert!(std::fs::read_to_string(&file).expect("the notebook").contains("first = 1"));
        done(folder, window);
    }

    /// What is answered to each file dialog, at once as on Windows and macOS or a while later as on Linux.
    struct Answers {
        is_beside: bool,
        answers: Mutex<VecDeque<Option<String>>>,
        /// The names that the dialogs proposed.
        opened: Mutex<Vec<String>>,
        slot: Mutex<Option<PendingDialogSlot>>,
    }

    impl Answers {
        fn new(is_beside: bool, answers: &[Option<&Path>]) -> Arc<Self> {
            let answers = answers.iter().map(|answer| answer.map(|path| path.to_string_lossy().into_owned())).collect();
            Arc::new(Self { is_beside, answers: Mutex::new(answers), opened: Mutex::default(), slot: Mutex::default() })
        }

        fn next(&self) -> Option<String> {
            self.answers.lock().expect("the answers").pop_front().expect("no more dialogs")
        }

        /// The names proposed since the last time, after every dialog has its answer.
        fn finish(&self, window: &mut Window) -> Vec<String> {
            while let Some(slot) = { self.slot.lock().expect("the dialog").take() } {
                let answer = self.next().map_or(UIFileDialogOutcome::Cancelled, UIFileDialogOutcome::Picked);
                slot.resolve(PlatformDialogOutcome::File(answer));
                frames(window);
            }
            std::mem::take(&mut *self.opened.lock().expect("the names"))
        }
    }

    impl PlatformDialogProvider for Answers {
        fn open_file(&self, _: &FileDialogRequest) -> Option<String> {
            None
        }

        fn open_folder(&self, _: &FileDialogRequest) -> Option<String> {
            None
        }

        fn save_file(&self, request: &FileDialogRequest) -> Option<String> {
            self.opened.lock().expect("the names").push(request.name.clone());
            self.next()
        }

        fn keeps_window_alive(&self) -> bool {
            !self.is_beside
        }

        fn spawn_request(&self, request: &FileDialogRequest, _: Option<DialogWakeCallback>) -> PendingDialogSlot {
            self.opened.lock().expect("the names").push(request.name.clone());
            let slot = PendingDialogSlot::new();
            *self.slot.lock().expect("the dialog") = Some(slot.clone());
            slot
        }
    }

    /// `main.rs` with a letter that isn't saved, and a new text for each of `texts`.
    fn with_new_texts(name: &str, texts: &[&str]) -> (Window, std::path::PathBuf) {
        let (mut window, folder) = with_a_file(name);
        window.types("q");
        for text in texts {
            app(&mut window).dispatch(AppAction::NewFile);
            frames(&mut window);
            window.types(text);
            frames(&mut window);
        }
        (window, folder)
    }

    fn names(window: &mut Window) -> Vec<String> {
        app(window).editor.tabs().iter().map(|tab| tab.name().to_owned()).collect()
    }

    fn text_of(window: &mut Window, tab: usize) -> String {
        let text = app(window).with_editor(|editor| editor.tabs()[tab].document().text());
        app(window).mount_active_editor();
        text
    }

    fn read(file: &Path) -> String {
        std::fs::read_to_string(file).unwrap_or_default()
    }

    #[test]
    fn a_new_text_is_saved_in_the_file_that_was_picked_before_it_closes() {
        for beside in [false, true] {
            let (mut window, folder) = with_new_texts("close-new", &["first"]);
            let file = folder.join("project/first.txt");
            let dialogs = Answers::new(beside, &[None, Some(&file)]);
            let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
            app(&mut window).dispatch(AppAction::CloseActiveTab);
            app(&mut window).answer("Save");
            assert_eq!(dialogs.finish(&mut window), ["Untitled"]);
            assert_eq!((names(&mut window), app(&mut window).asked()), (vec!["main.rs".to_owned(), "Untitled".to_owned()], None));
            assert!(app(&mut window).editor.pending_close_prompt().is_none());
            assert_eq!(text_of(&mut window, 1), "first");

            app(&mut window).dispatch(AppAction::CloseActiveTab);
            app(&mut window).answer("Save");
            assert_eq!(dialogs.finish(&mut window), ["Untitled"]);
            assert_eq!((names(&mut window), app(&mut window).asked()), (vec!["main.rs".to_owned()], None));
            assert!(read(&file).starts_with("first"));
            done(folder, window);
        }
    }

    #[test]
    fn hex_ends_after_each_new_text_has_its_file_and_stays_when_one_has_none() {
        for beside in [false, true] {
            let (mut window, folder) = with_new_texts("quit-new", &["first", "second"]);
            let [main, first, second] = ["main.rs", "first.txt", "second.txt"].map(|name| folder.join("project").join(name));
            let before = read(&main);
            let dialogs = Answers::new(beside, &[Some(&first), None, Some(&second)]);
            let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
            app(&mut window).dispatch(AppAction::Quit);
            app(&mut window).answer("Save All");
            assert_eq!(dialogs.finish(&mut window), ["Untitled", "Untitled 2"]);
            // The first is in its file by now, the second and the one with a file are as they were.
            assert_eq!((names(&mut window), app(&mut window).asked()), (["main.rs", "first.txt", "Untitled 2"].map(str::to_owned).to_vec(), None));
            assert!(read(&first).starts_with("first"));
            assert_eq!((read(&main), text_of(&mut window, 2)), (before.clone(), "second".to_owned()));
            assert!(app(&mut window).editor.pending_close_prompt().is_none());

            app(&mut window).dispatch(AppAction::Quit);
            let asked = app(&mut window).asked().expect("a question");
            assert!(asked.contains("main.rs") && asked.contains("Untitled 2") && !asked.contains("first.txt"), "{asked}");
            app(&mut window).answer("Save Both");
            assert_eq!(dialogs.finish(&mut window), ["Untitled 2"]);
            assert_eq!((names(&mut window), app(&mut window).asked()), (Vec::new(), None));
            assert!(read(&second).starts_with("second") && read(&main) != before);
            done(folder, window);
        }
    }

    #[test]
    fn auto_save_opens_no_dialog_before_somebody_wants_to_save() {
        let (mut window, folder) = with_new_texts("close-auto", &["first"]);
        let (main, file) = (folder.join("project/main.rs"), folder.join("project/first.txt"));
        app(&mut window).settings.borrow_mut().auto_save = true;
        app(&mut window).settings.borrow_mut().auto_save_delay = 60.0;
        let before = read(&main);
        let dialogs = Answers::new(false, &[Some(&file)]);
        let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
        app(&mut window).dispatch(AppAction::RunCommand("documents.close_all".to_owned()));
        assert!(app(&mut window).asked().is_some_and(|asked| asked.contains("main.rs") && asked.contains("Untitled")));
        assert_eq!((dialogs.finish(&mut window), read(&main)), (Vec::new(), before.clone()));
        app(&mut window).answer("Save Both");
        assert_eq!((dialogs.finish(&mut window), app(&mut window).asked()), (vec!["Untitled".to_owned()], None));
        assert_eq!(names(&mut window), Vec::<String>::new());
        assert!(read(&file).starts_with("first") && read(&main) != before);
        done(folder, window);
    }

    #[test]
    fn a_tab_that_cannot_be_saved_says_why_it_is_still_open() {
        let (mut window, folder) = with_a_file("close-conflict");
        let file = folder.join("project/main.rs");
        window.types("q");
        std::fs::write(&file, "another program\n").expect("the file");
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        app(&mut window).answer("Save");
        assert!(app(&mut window).asked().is_some_and(|asked| asked.contains("main.rs")), "somebody has to decide which text counts");
        assert!(app(&mut window).editor.pending_close_prompt().is_none());
        assert_eq!((names(&mut window), read(&file)), (vec!["main.rs".to_owned()], "another program\n".to_owned()));
        done(folder, window);
    }

    #[test]
    fn a_system_without_a_file_dialog_says_so() {
        let dialogs = Arc::new(Beside::default());
        let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
        let (mut window, folder) = with_a_file("pick-none");
        app(&mut window).dispatch(AppAction::OpenFolderDialog);
        dialogs.0.lock().expect("the dialogs")[0].resolve(PlatformDialogOutcome::Unavailable);
        frames(&mut window);
        assert_eq!(app(&mut window).status.message, "No file dialog is available. Install xdg-desktop-portal or zenity.");
        done(folder, window);
    }

    #[test]
    fn a_changed_file_is_saved_with_the_keyboard_alone_before_it_closes() {
        let (mut window, folder) = with_a_file("ask-keys");
        let file = folder.join("project/main.rs");
        let before = std::fs::read_to_string(&file).expect("the file");
        window.types("x");
        let open = app(&mut window).editor.tabs().len();
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        window.frame();
        window.frame();
        let asked = app(&mut window).asked().expect("a question");
        assert!(asked.starts_with("Save main.rs before it closes?"), "{asked}");
        assert!(asked.contains("1 line changed"), "{asked}");
        // What is typed now doesn't reach the text behind it, and Escape changes nothing.
        window.types("y");
        window.key(Key::Escape, None);
        window.frame();
        assert_eq!(app(&mut window).asked(), None);
        assert_eq!((app(&mut window).editor.tabs().len(), std::fs::read_to_string(&file).expect("the file")), (open, before.clone()));
        window.types("z");
        let changed = window.text();
        assert!(changed.contains("xz"), "the keyboard is back in the text: {changed}");

        app(&mut window).dispatch(AppAction::CloseActiveTab);
        window.frame();
        window.frame();
        window.key(Key::Enter, None);
        window.frame();
        assert_eq!(app(&mut window).editor.tabs().len(), open - 1);
        let after = std::fs::read_to_string(&file).expect("the file");
        assert!(after != before && after.contains("xz"), "{after}");
        done(folder, window);
    }

    #[test]
    fn one_question_at_a_time_and_none_twice() {
        let (mut window, folder) = with_a_file("ask-queue");
        let hex = app(&mut window);
        let answers = Rc::new(RefCell::new(Vec::new()));
        for key in ["one", "two", "one"] {
            let answers = answers.clone();
            hex.ask(Question::new(key, key, "", ["Yes", "No"]), move |_, answer| answers.borrow_mut().push((key, answer)));
        }
        assert!(hex.asked().is_some_and(|asked| asked.starts_with("one")));
        hex.answer("Yes");
        assert!(hex.asked().is_some_and(|asked| asked.starts_with("two")));
        hex.leave_question();
        assert_eq!(hex.asked(), None);
        assert_eq!(*answers.borrow(), [("one", Some(0)), ("two", None)]);
        done(folder, window);
    }

    /// Two questions on the way to one thing. The second begins from the start and keeps the answer to the first.
    #[test]
    fn a_step_goes_on_from_its_beginning_with_every_answer() {
        fn inner(app: &mut HexApp, log: &Rc<RefCell<Vec<String>>>) -> bool {
            let Some(answer) = app.answer_to(Question::save("inner", "inner", "", "Save")) else { return false };
            log.borrow_mut().push(format!("inner {answer}"));
            true
        }
        fn outer(app: &mut HexApp, log: &Rc<RefCell<Vec<String>>>) {
            let (from, again) = (log.clone(), log.clone());
            app.from_the_beginning(move |app| outer(app, &from), |app| {
                let question = Question::careful("outer", "outer", "", ["Do It", "Don't"]);
                if app.answer_to(question).is_some() && inner(app, &again) {
                    again.borrow_mut().push("done".to_owned());
                }
            });
        }
        let (mut window, folder) = with_a_file("ask-again");
        let hex = app(&mut window);
        let log = Rc::new(RefCell::new(Vec::new()));
        outer(hex, &log);
        hex.answer("Don't");
        assert_eq!(hex.asked(), None, "giving up ends it");
        outer(hex, &log);
        hex.answer("Do It");
        assert!(hex.asked().is_some_and(|asked| asked.starts_with("inner")));
        assert!(log.borrow().is_empty());
        hex.answer("Don't Save");
        assert_eq!(*log.borrow(), ["inner 1", "done"]);
        // Nothing is remembered for the next time.
        outer(hex, &log);
        assert!(hex.asked().is_some_and(|asked| asked.starts_with("outer")));
        done(folder, window);
    }
}
