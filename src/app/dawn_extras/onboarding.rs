//! The first minutes in Hex: a first file in one of four languages, a first program that runs, and the
//! guided lesson (`app/lessons.rs`) with the small card that shows how far the learner is.
//!
//! Commands arrive as `welcome.*` host commands through [`HexApp::dawn_observe_action`], so
//! `bridge.rs` keeps its enums.

use std::fs;
use std::path::PathBuf;

use horizon::prelude::*;
use horizon_layout::Style;
use horizon_ui::editor::InlineLineValue;
use horizon_ui::look::{Icon, Variant};
use horizon_ui::{Action, Step, StepsCard, Widget, WidgetId};

use super::super::HexApp;
use super::data_folder;
use super::lessons::{
    self, JumpLesson, LESSON_FIELD, LESSON_SAMPLE, LESSON_SCRIPT, LessonObservation, LessonStep,
};
use crate::bridge::AppAction;
use crate::editor::TabId;
use crate::settings::keys_shown;

// The ids that the start screen (`app/start.rs`) sends.
const WRITE_COMMAND: &str = "welcome.write";
const WRITE_COMMAND_PREFIX: &str = "welcome.write.";
const LESSON_COMMAND: &str = "welcome.lesson.jump";
const RUN_FIRST_COMMAND: &str = "welcome.run_first";

const CARD_W: f32 = 330.0;
const CARD_Z: i32 = 71;
const CARD_GAP: f32 = 16.0;
/// The command ids that run the program at hand.
const RUN_COMMANDS: [&str; 4] = [
    "run.start",
    "debug.start",
    "debug.continue",
    "run.without_debugging",
];

/// What a scratch program of each language starts with.
fn starter(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "py" => {
            "name = \"world\"\nprint(f\"Hello, {name}!\")\nprint(\"Change the name, then press Run again.\")\n"
        }
        "c" => {
            "#include <stdio.h>\n\nint main(void) {\n    printf(\"Hello, world!\\n\");\n    return 0;\n}\n"
        }
        "cs" => "var name = \"world\";\nConsole.WriteLine($\"Hello, {name}!\");\n",
        "hor" => {
            "namespace Hello;\n\nfunc main(args: list<text>): int {\n    print(\"Hello, world!\");\n    0\n}\n"
        }
        _ => return None,
    })
}

/// `Documents/Hex`, or the Hex data folder on a computer without a home folder.
pub(in crate::app) fn starter_folder() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join("Documents").join("Hex"))
        .or_else(|| data_folder("first_programs"))
}

fn ran_marker() -> Option<PathBuf> {
    Some(data_folder("onboarding")?.join("ran_program"))
}

/// What the lesson looked like last time, so it is read again only when something changed.
#[derive(Clone, Copy, PartialEq)]
struct Seen {
    tab: Option<TabId>,
    version: u64,
    /// The saved text's address and length: both change when the file is saved.
    saved: (usize, usize),
    running: bool,
}

#[derive(Default)]
pub(super) struct OnboardingState {
    lesson: Option<JumpLesson>,
    card: Option<WidgetId>,
    seen: Option<Seen>,
    /// The tab that carries the "change this number" note.
    marked: Option<TabId>,
    ran_program: bool,
}

impl HexApp {
    /// Loads whether a program was ever run. Once, from the first tick.
    pub(super) fn dawn_onboarding_load(&mut self) {
        self.dawn_state.onboarding.ran_program = ran_marker().is_some_and(|f| f.is_file());
    }

    /// Looks at every dispatched action. `true` when it was one of this module's commands.
    pub(super) fn dawn_onboarding_action(&mut self, action: &AppAction) -> bool {
        let AppAction::RunCommand(command) = action else {
            return false;
        };
        if let Some(extension) = command.strip_prefix(WRITE_COMMAND_PREFIX) {
            self.dawn_write_starter(extension);
            return true;
        }
        match command.as_str() {
            RUN_FIRST_COMMAND => {
                if self.dawn_write_starter("py") {
                    self.queue
                        .push(AppAction::RunCommand("run.start".to_owned()));
                }
                true
            }
            WRITE_COMMAND => {
                self.start_pick_language();
                true
            }
            LESSON_COMMAND => {
                self.dawn_lesson_start();
                true
            }
            other => {
                if RUN_COMMANDS.contains(&other) {
                    self.dawn_note_program_run();
                }
                false
            }
        }
    }

    /// Whether a program was ever run with Hex.
    pub(in crate::app) fn dawn_ran_program(&self) -> bool {
        self.dawn_state.onboarding.ran_program
    }

    fn dawn_note_program_run(&mut self) {
        // Only a file or a folder can be run; a press with nothing open teaches nothing.
        if self.dawn_state.onboarding.ran_program || self.editor.active_path().is_none() {
            return;
        }
        self.dawn_state.onboarding.ran_program = true;
        if let Some(marker) = ran_marker()
            && let Some(parent) = marker.parent()
            && fs::create_dir_all(parent).is_ok()
        {
            let _ = fs::write(marker, b"1");
        }
    }

    /// Opens `Documents/Hex/hello.<extension>`, writing it first when it isn't there. A file the
    /// learner already changed is opened as it is.
    fn dawn_write_starter(&mut self, extension: &str) -> bool {
        let Some(text) = starter(extension) else {
            return false;
        };
        let Some(folder) = starter_folder() else {
            self.set_status("No folder available for the program", true);
            return false;
        };
        let path = folder.join(format!("hello.{extension}"));
        if !path.exists() {
            let written = fs::create_dir_all(&folder).and_then(|()| fs::write(&path, text));
            if let Err(err) = written {
                self.set_status(format!("Can't create {}: {err}", path.display()), true);
                return false;
            }
        }
        self.open_file_at(path, Some(0), Some(0));
        self.set_status(self.with_keys("The program is ready. Press Run ({keys}).", "debug.continue"), false);
        true
    }

    /// Opens the Super Solstice sample, its hero script and the game, and shows the lesson card.
    fn dawn_lesson_start(&mut self) {
        if !self.module_enabled(crate::modules::ModuleId::Engine) {
            self.set_status("Enable the module Engine to start this tutorial", true);
            return;
        }
        self.engine_open_sample(LESSON_SAMPLE);
        self.engine_leave();
        // The sample is the workspace now; if it is not, the status bar already says why.
        let script = self
            .workspace_folders()
            .into_iter()
            .map(|root| root.join(LESSON_SCRIPT))
            .find(|p| p.is_file());
        let Some(script) = script else {
            return;
        };
        let line = fs::read_to_string(&script)
            .ok()
            .and_then(|text| lessons::find_field(text.lines(), LESSON_FIELD))
            .map_or(0, |field| field.line);
        self.queue.push(AppAction::OpenFileAt {
            path: script,
            line,
            column: 0,
        });
        if !self.engine_has_child() {
            self.engine_run();
        }
        self.dawn_lesson_unmark();
        self.dawn_state.onboarding.lesson = Some(JumpLesson::new());
        self.dawn_state.onboarding.seen = None;
        self.dawn_lesson_show_card();
    }

    /// Every frame: moves the lesson on. Does nothing
    /// without a lesson.
    pub(super) fn dawn_onboarding_tick(&mut self) {
        if self.dawn_state.onboarding.lesson.is_none() {
            return;
        }
        self.dawn_lesson_place_card();
        let running = self.engine_has_child();
        let tab = self.editor.active_tab().map(|t| t.id());
        let saved = self.editor.active_tab().map_or((0, 0), |t| {
            (t.saved_text().as_ptr() as usize, t.saved_text().len())
        });
        let version = self
            .read_active_editor(|_, code| code.document().version())
            .unwrap_or(0);
        let now = Seen {
            tab,
            version,
            saved,
            running,
        };
        if self.dawn_state.onboarding.seen == Some(now) {
            return;
        }
        self.dawn_state.onboarding.seen = Some(now);

        let observation = self.read_active_editor(|tab, code| {
            let active = tab
                .path()
                .is_some_and(|p| p.ends_with(LESSON_SCRIPT) && !tab.is_diff());
            if !active {
                return (LessonObservation::default(), None);
            }
            let buffer = lessons::find_field(
                code.document().lines().iter().map(String::as_str),
                LESSON_FIELD,
            );
            let saved = lessons::find_field(tab.saved_text().lines(), LESSON_FIELD);
            (
                LessonObservation {
                    script_active: true,
                    buffer_value: buffer.map(|f| f.value),
                    saved_value: saved.map(|f| f.value),
                    game_running: false,
                },
                buffer,
            )
        });
        let (mut observation, field) = observation.unwrap_or_default();
        observation.game_running = running;

        let Some(lesson) = self.dawn_state.onboarding.lesson.as_mut() else {
            return;
        };
        let moved = lesson.observe(observation);
        let step = lesson.step();
        if moved {
            self.dawn_lesson_refresh_card();
        }

        // The number to change carries a note and glows once when the learner gets to it.
        if step == LessonStep::ChangeJump
            && let (Some(tab), Some(field)) = (tab, field)
        {
            if self.dawn_state.onboarding.marked != Some(tab) {
                self.dawn_state.onboarding.marked = Some(tab);
                self.dawn_with_code_mut(tab, |code| {
                    code.set_line_values(vec![InlineLineValue {
                        line: field.line,
                        text: "\u{2190} make this bigger".to_owned(),
                        changed: true,
                    }]);
                    code.trigger_match_pulse(field.line, field.start, field.end);
                });
                self.ui.request_redraw();
            }
        } else if step > LessonStep::ChangeJump {
            self.dawn_lesson_unmark();
        }
    }

    fn dawn_lesson_unmark(&mut self) {
        if let Some(tab) = self.dawn_state.onboarding.marked.take() {
            self.dawn_with_code_mut(tab, |code| code.set_line_values(Vec::new()));
            self.ui.request_redraw();
        }
    }

    fn dawn_lesson_show_card(&mut self) {
        if self.dawn_state.onboarding.card.is_none() {
            let step = |step: LessonStep| Step::new(keys_shown(step.title()), keys_shown(step.hint()));
            let card = self.ui.add(StepsCard::new("Make the hero jump higher", LessonStep::ORDER.map(step).to_vec()));
            self.ui.set_style(
                card,
                Style {
                    anchor: Origin::BottomRight,
                    pivot: Some(Origin::BottomRight),
                    size: vec2(CARD_W, 0.0),
                    ..Style::default()
                },
            );
            self.ui.set_z(card, CARD_Z);
            self.dawn_state.onboarding.card = Some(card);
        }
        self.dawn_lesson_refresh_card();
        self.dawn_lesson_place_card();
    }

    /// Keeps the card above the bottom panel's strip, which comes and goes with the panel, and as tall as what it says.
    fn dawn_lesson_place_card(&mut self) {
        let Some(card) = self.dawn_state.onboarding.card else {
            return;
        };
        let tall = self.ui.get::<StepsCard>(card).map_or(0.0, |steps| steps.measure(&self.ui.font, vec2(CARD_W, 0.0)).y);
        let position = vec2(-CARD_GAP, -(self.chrome_float_floor() + CARD_GAP));
        let size = vec2(CARD_W, tall.ceil());
        if self.ui.style(card).is_some_and(|style| style.position != position || style.size != size)
            && let Some(style) = self.ui.style_mut(card)
        {
            (style.position, style.size) = (position, size);
        }
    }

    fn dawn_lesson_refresh_card(&mut self) {
        let onboarding = &self.dawn_state.onboarding;
        let (Some(lesson), Some(id)) = (onboarding.lesson.as_ref(), onboarding.card) else {
            return;
        };
        let (done, is_done) = (lesson.done(), lesson.is_done());
        if let Some(card) = self.ui.get_mut::<StepsCard>(id) {
            card.at = done;
            if is_done {
                LessonStep::Done.title().clone_into(&mut card.title);
                LessonStep::Done.hint().clone_into(&mut card.done);
                "Your First 3D Game".clone_into(&mut card.button);
                (card.sign, card.variant) = (None, Variant::Secondary);
            } else {
                "Play".clone_into(&mut card.button);
                (card.sign, card.variant) = (Some(Icon::PLAY), Variant::Go);
            }
        }
        self.ui.request_redraw();
    }

    /// What the card of the lesson reports. `true` when `widget` is that card.
    pub(super) fn dawn_onboarding_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.dawn_state.onboarding.card != Some(widget) {
            return false;
        }
        match action {
            Action::Custom(name) if name == StepsCard::CLOSED => self.dawn_lesson_close(),
            Action::Pressed if self.dawn_state.onboarding.lesson.as_ref().is_some_and(JumpLesson::is_done) => {
                self.dawn_lesson_close();
                self.new_project_open(Some(("hidl", "game_3d")));
            }
            Action::Pressed if !self.engine_has_child() => self.engine_run(),
            _ => {}
        }
        true
    }

    fn dawn_lesson_close(&mut self) {
        self.dawn_lesson_unmark();
        self.dawn_state.onboarding.lesson = None;
        self.dawn_state.onboarding.seen = None;
        if let Some(card) = self.dawn_state.onboarding.card.take() {
            self.ui.remove(card);
        }
        self.ui.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use horizon_ui::{Action, StepsCard};

    use super::super::lessons::{JumpLesson, LessonObservation};
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::hidl_project::model::play_tests::{is_in_order, run, said};

    #[test]
    fn the_lesson_leads_on_to_a_game_of_ones_own() {
        let mut app = HexApp::new(LaunchOptions::default());
        app.build_ui();
        app.dawn_state.onboarding.lesson = Some(JumpLesson::new());
        app.dawn_lesson_show_card();
        let id = app.dawn_state.onboarding.card.expect("the card");
        let says = |app: &HexApp| {
            let card = app.ui.get::<StepsCard>(id).expect("the card");
            (card.at, card.title.clone(), card.button.clone())
        };
        assert_eq!(says(&app), (0, "Make the hero jump higher".to_owned(), "Play".to_owned()));

        let mut seen = LessonObservation { script_active: true, buffer_value: Some(420.0), saved_value: Some(420.0), game_running: false };
        let look = |app: &mut HexApp, seen: LessonObservation| {
            app.dawn_state.onboarding.lesson.as_mut().expect("the lesson").observe(seen);
            app.dawn_lesson_refresh_card();
        };
        look(&mut app, seen);
        assert_eq!(says(&app).0, 1);
        (seen.buffer_value, seen.saved_value, seen.game_running) = (Some(560.0), Some(560.0), true);
        look(&mut app, seen);
        assert_eq!(says(&app), (4, "The character jumps higher".to_owned(), "Your First 3D Game".to_owned()));

        assert!(app.dawn_onboarding_ui_action(id, &Action::Pressed));
        assert!(app.dawn_state.onboarding.card.is_none(), "the lesson is over");
        assert!(app.new_project_form().is_some(), "and the window for new projects is open");
    }

    #[test]
    fn the_first_program_in_hidl_runs() {
        let folder = std::env::temp_dir().join(format!("hex-first-program-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let file = folder.join("hello.hor");
        std::fs::write(&file, super::starter("hor").expect("a starter")).expect("a file");
        is_in_order(&file);
        let program = run("hidl", &["run", &file.display().to_string()]);
        assert!(program.status.success() && said(&program).contains("Hello, world!"), "{}", said(&program));
        std::fs::remove_dir_all(&folder).expect("own folder");
    }
}
