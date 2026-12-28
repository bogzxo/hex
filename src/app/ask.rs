//! Questions in the window of Hex, one at a time. Nothing in Hex waits for an answer: [`HexApp::ask`] is given what goes on
//! after it.
//!
//! A step that can't go on without the answer, such as closing a tab, uses [`HexApp::answer_to`]. It asks and says that there
//! is no answer yet, so the step stops there. Once there is one, the step is done again and finds it.
//! [`HexApp::from_the_beginning`] says where that begins.

use std::collections::VecDeque;
use std::rc::Rc;

use horizon::ui::dialogs::{Dialog, DialogChoice};
use horizon::ui::{Action, WidgetId};

use super::HexApp;
use super::engine_mode::window::front_ui;

/// The answers of [`Question::save`]. What gives up is always the last one.
pub(super) const SAVE: usize = 0;
pub(super) const DONT_SAVE: usize = 1;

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
        if let Some((_, answer)) = self.ask_state.given.iter().find(|(key, _)| *key == question.key) {
            return Some(*answer);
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
        if let Some((widget, beside)) = self.ask_state.shown.as_ref().map(|shown| (shown.widget, shown.beside)) {
            // A window that was closed has taken its question along.
            if !self.ask_ui(beside).is_alive(widget) {
                self.ask_finish(None);
            }
            return;
        }
        let at_work = self.engine_state.windows.at_work;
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

    use horizon_input::Key;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;

    fn done(folder: std::path::PathBuf, window: Window) {
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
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
