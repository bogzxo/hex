//! The card over the code: what is wrong at a place, the one fix that is surely right, what the name is, and the keys that work
//! for the name.

use std::path::{Path, PathBuf};

use horizon::ui::editor_services::{HoverInfo, Problem};
use horizon_text::TextPosition;
use horizon_tooling::{Answer, DiagnosticSeverity, LspPosition, LspRange};

use super::HexApp;
use super::commands::shortcut_for_command_id;
use super::tools::{CodeActionsSession, RequestMark};
use crate::bridge::{DiagnosticItem, Severity};
use crate::settings::keys_shown;
use crate::tools::LspCodeAction;
use crate::tools::explain::Explanation;
use crate::tools::lsp::{LspCompleted, RequestId};

/// The button on a card says no more than this of a fix.
const LONGEST_LABEL: usize = 56;

/// What a server offers for the problem a card is about.
#[derive(Default)]
pub(super) struct CardFix {
    /// The file, its version and the place it was asked about. It isn't asked twice.
    about: Option<(PathBuf, u64, TextPosition)>,
    pending: Option<(RequestId, RequestMark)>,
    offered: Option<CodeActionsSession>,
}

impl CardFix {
    pub(super) fn waits_for(&self, id: RequestId) -> bool {
        self.pending.as_ref().is_some_and(|(asked, _)| *asked == id)
    }

    /// The fix to put on the button: the one the server prefers, or the only one there is.
    fn sure(&self) -> Option<(usize, &LspCodeAction)> {
        let fixes = || self.offered.iter().flat_map(|session| session.actions.iter().enumerate()).filter(|(_, action)| action.fixes());
        fixes().find(|(_, action)| action.preferred).or_else(|| fixes().next().filter(|_| fixes().count() == 1))
    }

    fn count(&self) -> usize {
        self.offered.iter().flat_map(|session| &session.actions).filter(|action| action.fixes()).count()
    }
}

/// A message without the code at its end, and the code.
fn without_code(message: &str) -> (&str, &str) {
    let message = message.trim_end();
    let split = message.strip_suffix(')').and_then(|inner| inner.rsplit_once(" ("));
    split
        .filter(|(_, code)| !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric() || "_-:/.".contains(c)))
        .unwrap_or((message, ""))
}

/// How a card says a problem. The plain words come first, or what the compiler says does when somebody set that.
fn problem_in_words(item: &DiagnosticItem, explanation: Option<&Explanation>, raw_first: bool) -> Problem {
    let severity = match item.severity {
        Severity::Error => DiagnosticSeverity::Error,
        Severity::Warning => DiagnosticSeverity::Warning,
        Severity::Info => DiagnosticSeverity::Information,
        Severity::Hint => DiagnosticSeverity::Hint,
    };
    let (message, code) = without_code(&item.message);
    match explanation {
        Some(known) if raw_first => {
            let mut problem = Problem::new(severity, message, code);
            problem.says = format!("{}\n{}", problem.says, known.plain).trim_start().to_owned();
            problem
        }
        Some(known) => Problem::new(severity, &format!("{}\n{message}", known.plain), code),
        None => Problem::new(severity, message, code),
    }
}

impl HexApp {
    /// The problem over the byte columns `start` to `end` of a line, with what is known about it. The gravest comes first, and of
    /// two the one that is about less.
    fn card_problem(&self, path: &Path, (line, start, end): (usize, usize, usize)) -> Option<(&DiagnosticItem, Option<&Explanation>)> {
        let (problems, explanations) = self.guidance_known();
        let here = |item: &&DiagnosticItem| {
            item.line == line
                && item.column <= end
                && item.column + item.length.max(1) >= start
                && crate::tools::debug::same_debug_source(&item.path, path)
        };
        let found = problems.iter().enumerate().filter(|(_, item)| here(item));
        let (index, item) = found.min_by_key(|(_, item)| (item.severity, item.length))?;
        Some((item, explanations.get(index).and_then(Option::as_ref)))
    }

    pub(super) fn card_is_wrong_at(&self, path: &Path, span: (usize, usize, usize)) -> bool {
        self.card_problem(path, span).is_some()
    }

    /// Puts what is wrong at `span` over what a card says about the name there, and the keys and the button under it. `action` is
    /// the button for characters that aren't what they seem, which come first.
    pub(super) fn card_of(&mut self, path: &Path, span: (usize, usize, usize), contents: String, action: String, is_name: bool) -> HoverInfo {
        let mut card = HoverInfo { contents, action, ..HoverInfo::default() };
        let Some((item, known)) = self.card_problem(path, span) else {
            if is_name {
                card.keys = self.card_keys(&[
                    ("lsp.go_to_definition", "definition"),
                    ("lsp.find_references", "references"),
                    ("lsp.rename", "rename"),
                ]);
            }
            return card;
        };
        card.problem = Some(problem_in_words(item, known, self.guidance_raw_first()));
        card.source = item.source.clone();
        let fix = known.and_then(|known| known.fix.as_ref()).map(|fix| fix.label.clone());
        let item = item.clone();
        self.card_ask_for_fixes(&item);
        let offers = &self.intelligence_state.card_fix;
        let mut more = offers.count();
        if card.action.is_empty() {
            if let Some(label) = fix {
                card.action = label;
                self.intelligence_state.hover_fix = Some(item);
            } else if let Some((_, action)) = offers.sure() {
                card.action = label_of(&action.title);
                more -= 1;
            }
        }
        if more > 0 {
            let says = if card.action.is_empty() { "fixes" } else { "more fixes" };
            card.keys = self.card_keys(&[("lsp.code_actions", says)]);
        }
        card
    }

    fn card_keys(&self, commands: &[(&str, &str)]) -> Vec<(String, String)> {
        let keys = self.keybindings.borrow();
        let shown = |&(command, does): &(&str, &str)| Some((keys_shown(shortcut_for_command_id(command, &keys)?), does.to_owned()));
        commands.iter().filter_map(shown).collect()
    }

    /// Asks the server once what it offers for a problem.
    fn card_ask_for_fixes(&mut self, item: &DiagnosticItem) {
        let Some((version, lines, line)) = self.with_mounted_editor(|ed| {
            let document = ed.document();
            (document.version(), document.line_count(), document.line_at(item.line).to_owned())
        }) else {
            return;
        };
        let at = TextPosition::new(item.line, item.column.min(line.len()));
        let about = Some((item.path.clone(), version, at));
        if self.intelligence_state.card_fix.about == about {
            return;
        }
        self.intelligence_state.card_fix = CardFix::default();
        if self.tools.lsp.change_pending(&item.path) || !self.intelligence_server_ready(&item.path) {
            return;
        }
        let place = |column: usize| LspPosition::new(item.line as u32, column as u32);
        let range = LspRange::new(place(item.column), place(item.column + item.length));
        let id = self.tools.request_code_actions(&item.path, range, None);
        let mark = RequestMark {
            path: item.path.clone(),
            doc_version: version,
            line_count: lines,
            at,
            lsp: range.start,
            word_start: at.column,
            word_start_lsp: range.start.character,
            line_text: line,
        };
        let offers = &mut self.intelligence_state.card_fix;
        (offers.about, offers.pending) = (about, id.map(|id| (id, mark)));
    }

    pub(super) fn card_take_fixes(&mut self, done: &LspCompleted) {
        let offers = &mut self.intelligence_state.card_fix;
        if let (Some((_, mark)), Answer::Actions(actions)) = (offers.pending.take(), &done.answer) {
            offers.offered = Some(CodeActionsSession { mark, actions: actions.clone() });
        }
    }

    /// Carries out the fix of the server that was on the button of the card.
    pub(super) fn card_run_fix(&mut self) -> bool {
        let Some((index, _)) = self.intelligence_state.card_fix.sure() else {
            return false;
        };
        self.tools_state.intelligence.code_actions = std::mem::take(&mut self.intelligence_state.card_fix).offered;
        self.intelligence_run_action(index);
        self.mount_active_editor();
        true
    }

    /// The keys on a card work for the name it is about, so the caret goes there first. It stays where it is once somebody moved it
    /// while the card was up.
    pub(super) fn card_place_caret(&mut self) {
        let Some((at, caret)) = self.intelligence_state.dwell.shown_at() else {
            return;
        };
        self.with_mounted_editor(|ed| {
            if ed.document().caret() == caret && ed.hover_anchor().is_some() {
                ed.document_mut().move_to(at, false);
                ed.clear_hover();
            }
        });
    }
}

/// The title of a fix as a button says it.
fn label_of(title: &str) -> String {
    let title = title.replace('`', "");
    if title.chars().count() <= LONGEST_LABEL {
        return title;
    }
    let cut: String = title.chars().take(LONGEST_LABEL - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use glam::Vec2;
    use horizon::ui::editor_services::TextRange;
    use horizon_input::{MouseButton, Phase};

    use super::*;
    use crate::app::caret_tests::action;
    use crate::app::pointer_tests::pointer;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    fn wrong(message: &str) -> DiagnosticItem {
        DiagnosticItem {
            path: PathBuf::from("a.rs"),
            line: 1,
            column: 4,
            length: 1,
            message: message.to_owned(),
            severity: Severity::Error,
            source: "rustc".to_owned(),
        }
    }

    #[test]
    fn a_problem_is_said_in_plain_words_first_and_with_its_code() {
        let item = wrong("mismatched types\nexpected `f32`, found integer (E0308)");
        let bare = problem_in_words(&item, None, false);
        assert_eq!((bare.title.as_str(), bare.says.as_str()), ("mismatched types", "expected `f32`, found integer · E0308"));
        let known = Explanation { plain: "A number with a point is expected here".to_owned(), fix: None };
        let plain = problem_in_words(&item, Some(&known), false);
        assert_eq!(plain.title, known.plain);
        assert_eq!(plain.says, "mismatched types\nexpected `f32`, found integer · E0308");
        let raw = problem_in_words(&item, Some(&known), true);
        assert_eq!(raw.title, "mismatched types");
        assert_eq!(raw.says, "expected `f32`, found integer · E0308\nA number with a point is expected here");
    }

    #[test]
    fn only_a_code_is_taken_off_a_message() {
        assert_eq!(without_code("unused variable: `x` (unused_variables)"), ("unused variable: `x`", "unused_variables"));
        assert_eq!(without_code("call it with (a, b)"), ("call it with (a, b)", ""));
        assert_eq!(without_code("nothing here"), ("nothing here", ""));
        assert_eq!(without_code("()"), ("()", ""));
    }

    #[test]
    fn the_button_has_the_fix_that_is_preferred_or_the_only_one() {
        let action = |title: &str, kind: &str, preferred| LspCodeAction {
            title: title.to_owned(),
            kind: kind.to_owned(),
            preferred,
            edit: Default::default(),
            command: None,
            resolve_item: None,
        };
        let mark = RequestMark {
            path: PathBuf::from("a.rs"),
            doc_version: 1,
            line_count: 1,
            at: TextPosition::new(0, 0),
            lsp: LspPosition::new(0, 0),
            word_start: 0,
            word_start_lsp: 0,
            line_text: String::new(),
        };
        let offers = |actions| CardFix { offered: Some(CodeActionsSession { mark: mark.clone(), actions }), ..CardFix::default() };
        let title = |offers: &CardFix| offers.sure().map(|(index, action)| (index, action.title.clone()));
        let one = offers(vec![action("Extract", "refactor.extract", false), action("Write `1.0`", "quickfix", false)]);
        assert_eq!(title(&one), Some((1, "Write `1.0`".to_owned())));
        assert_eq!(label_of("Write `1.0`"), "Write 1.0");
        let two = offers(vec![action("One", "quickfix", false), action("Two", "quickfix", false)]);
        assert_eq!((title(&two), two.count()), (None, 2));
        let best = offers(vec![action("One", "quickfix", false), action("Two", "quickfix", true)]);
        assert_eq!(title(&best), Some((1, "Two".to_owned())));
        assert_eq!(title(&CardFix::default()), None);
    }

    /// The key for the next problem goes there and says on the spot what is wrong.
    #[test]
    fn the_next_problem_comes_with_its_card() {
        let (mut window, folder) = with_a_file("next-problem");
        let mut item = wrong("mismatched types (E0308)");
        (item.path, item.column) = (folder.join("project/main.rs"), 4);
        app(&mut window).terminal_problems = vec![item.clone()];
        app(&mut window).guidance_set_problems(vec![item].into());
        app(&mut window).dispatch(crate::bridge::AppAction::RunCommand("dawn.next_problem".to_owned()));
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            window.frame();
            let shown = app(&mut window).with_mounted_editor(|ed| (ed.document().caret(), ed.services().hover().cloned()));
            let (caret, card) = shown.expect("the editor");
            if let Some(problem) = card.and_then(|card| card.problem) {
                // In plain words first, and what the compiler says below.
                assert_eq!((problem.title.as_str(), caret), ("The value here is not of the type that is expected.", TextPosition::new(1, 4)));
                assert_eq!(problem.says, "mismatched types · E0308");
                break;
            }
            assert!(Instant::now() < end, "no card");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Over the number in `one(1);` of the second line.
    #[test]
    fn the_card_of_a_problem_mends_it_and_its_keys_are_for_the_name_there() {
        let (mut window, folder) = with_a_file("card");
        let file = folder.join("project/main.rs");
        let mut item = wrong("mismatched types\nexpected `f32`, found integer (E0308)");
        (item.path, item.column) = (file.clone(), 4);
        let place = TextRange::new(TextPosition::new(1, 4), TextPosition::new(1, 7));
        app(&mut window).guidance_set_problems(vec![item].into());
        let end = Instant::now() + Duration::from_secs(20);
        // Rests over the name until a card is there that says so.
        let rest = |window: &mut Window, what: &str, says: fn(&HoverInfo) -> bool| {
            let mut over = Vec2::ZERO;
            // A card that was used is gone, and only comes again once the pointer has been elsewhere.
            pointer(window, Phase::Move, over, MouseButton::Left);
            window.frame();
            loop {
                let word = app(window).with_mounted_editor(|ed| ed.word_bounds(place)).flatten().expect("on screen").center();
                if word != over {
                    pointer(window, Phase::Move, word, MouseButton::Left);
                    over = word;
                }
                window.frame();
                let services = app(window).with_mounted_editor(|ed| (ed.services().hover().cloned(), ed.services().hover_button()));
                let (card, button) = services.expect("the editor");
                if let Some(card) = card.clone().filter(says) {
                    return (card, button);
                }
                let app = app(window);
                let known = app.guidance_known().0.len();
                assert!(Instant::now() < end, "no card with {what}, {known} problems are known, fixes asked at {:?}, {card:?}", app.intelligence_state.card_fix.about);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let (card, _) = rest(&mut window, "the problem", |card| card.problem.is_some());
        let problem = card.problem.expect("the problem");
        // What Hex knows about it in plain words stands first, and what the compiler says below.
        assert_eq!((problem.title.as_str(), card.source.as_str(), card.action.as_str()), ("The value here is not of the type that is expected.", "rustc", ""));
        assert!(problem.says.starts_with("mismatched types"), "{}", problem.says);

        // The answer of a server that has a fix for it.
        let app_ = app(&mut window);
        let version = app_.with_mounted_editor(|ed| ed.document().version()).expect("the editor");
        let mark = app_.tools_request_origin(None).expect("a caret");
        app_.mount_active_editor();
        let actions = vec![action("Extract", "refactor.extract", &file, "ten"), action("Write `two`", "quickfix", &file, "two")];
        app_.intelligence_state.card_fix = CardFix {
            about: Some((file.clone(), version, place.start)),
            pending: None,
            offered: Some(CodeActionsSession { mark, actions }),
        };
        let (card, _) = rest(&mut window, "its fix", |card| !card.action.is_empty());
        assert_eq!((card.action.as_str(), card.keys.len()), ("Write two", 0));

        // The caret goes to the name once a key of the card is used.
        let caret = |window: &mut Window| app(window).with_mounted_editor(|ed| ed.document().caret()).expect("the editor");
        assert_ne!(caret(&mut window), place.start);
        app(&mut window).card_place_caret();
        assert_eq!(caret(&mut window), place.start);

        let (_, button) = rest(&mut window, "its fix", |card| !card.action.is_empty());
        let button = button.expect("the button").center();
        window.frame();
        for phase in [Phase::Move, Phase::Down, Phase::Up] {
            pointer(&mut window, phase, button, MouseButton::Left);
        }
        window.frame();
        assert!(window.text().contains("two(1);"), "{}", window.text());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
