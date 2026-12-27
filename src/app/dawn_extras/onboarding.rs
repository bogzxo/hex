//! The first minutes in Hex: the welcome page's "Write code" buttons, "Run First Program", and the
//! guided lesson (`app/lessons.rs`) with the small card that shows how far the learner is.
//!
//! Commands arrive as `welcome.*` host commands through [`HexApp::dawn_observe_action`], so
//! `bridge.rs` keeps its enums.

use std::fs;
use std::path::PathBuf;

use horizon::prelude::*;
use horizon_layout::Style;
use horizon_ui::controls::{Button, Label};
use horizon_ui::editor::InlineLineValue;
use horizon_ui::panels::Panel;
use horizon_ui::{Action, WidgetId};

use super::super::HexApp;
use super::data_folder;
use super::lessons::{
    self, JumpLesson, LESSON_FIELD, LESSON_SCRIPT, LessonObservation, LessonStep, STEPS,
};
use crate::bridge::AppAction;
use crate::editor::TabId;

// The ids the welcome page (`theme/welcome.rs`) sends.
const WRITE_COMMAND_PREFIX: &str = "welcome.write.";
const LESSON_COMMAND: &str = "welcome.lesson.jump";
const RUN_FIRST_COMMAND: &str = "welcome.run_first";

const CARD_W: f32 = 320.0;
const CARD_H: f32 = 236.0;
const CARD_Z: i32 = 71;
const CARD_GAP: f32 = 16.0;
const ROW_H: f32 = 26.0;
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
        .map(|home| PathBuf::from(home).join("Documents").join("HexRS"))
        .or_else(|| data_folder("first_programs"))
}

fn ran_marker() -> Option<PathBuf> {
    Some(data_folder("onboarding")?.join("ran_program"))
}

struct Card {
    panel: WidgetId,
    steps: [WidgetId; STEPS],
    hint: WidgetId,
    run: WidgetId,
    close: WidgetId,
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
    card: Option<Card>,
    seen: Option<Seen>,
    /// The tab that carries the "change this number" note.
    marked: Option<TabId>,
    ran_program: bool,
    /// The welcome page was told about `ran_program`.
    welcome_told: bool,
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

    fn dawn_note_program_run(&mut self) {
        // Only a file or a folder can be run; a press with nothing open teaches nothing.
        if self.dawn_state.onboarding.ran_program || self.editor.active_path().is_none() {
            return;
        }
        self.dawn_state.onboarding.ran_program = true;
        self.dawn_state.onboarding.welcome_told = false;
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
            self.set_status("No folder to keep a first program in", true);
            return false;
        };
        let path = folder.join(format!("hello.{extension}"));
        if !path.exists() {
            let written = fs::create_dir_all(&folder).and_then(|()| fs::write(&path, text));
            if let Err(err) = written {
                self.set_status(format!("Could not make {}: {err}", path.display()), true);
                return false;
            }
        }
        self.open_file_at(path, Some(0), Some(0));
        self.set_status("Your program is ready. Press Run (F5).", false);
        true
    }

    /// Opens the Super Solstice sample, its hero script and the game, and shows the lesson card.
    fn dawn_lesson_start(&mut self) {
        if !self.module_enabled(crate::modules::ModuleId::Engine) {
            self.set_status("Turn the Engine module on to take this lesson", true);
            return;
        }
        self.engine_open_sample("super_solstice");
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

    /// Every frame: tells the welcome page about a first run and moves the lesson on. Does nothing
    /// without a lesson.
    pub(super) fn dawn_onboarding_tick(&mut self) {
        if !self.dawn_state.onboarding.welcome_told && self.welcome.root().is_some() {
            self.dawn_state.onboarding.welcome_told = true;
            let ran = self.dawn_state.onboarding.ran_program;
            self.welcome.set_ran_program(&mut self.ui, ran, &self.theme);
        }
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
            let colors = self.theme.colors();
            let panel = self.ui.add(
                Panel::new()
                    .with_color(colors.popup_bg)
                    .with_radius(12.0)
                    .with_outline(colors.border),
            );
            let bottom = self.chrome_float_floor() + CARD_GAP;
            self.ui.set_style(
                panel,
                Style {
                    anchor: Origin::BottomRight,
                    pivot: Some(Origin::BottomRight),
                    position: vec2(-16.0, -bottom),
                    size: vec2(CARD_W, CARD_H),
                    ..Style::default()
                },
            );
            self.ui.set_z(panel, CARD_Z);
            let at = |x: f32, y: f32, w: f32, h: f32| Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: vec2(x, y),
                size: vec2(w, h),
                ..Style::default()
            };
            let title = self
                .ui
                .add_child(panel, Label::new("Make the hero jump higher"));
            self.ui
                .set_style(title, at(14.0, 12.0, CARD_W - 60.0, 20.0));
            let mut close = Button::new("\u{00D7}");
            close.set_variant(horizon_ui::look::Variant::Ghost);
            let close = self.ui.add_child(panel, close);
            self.ui.set_style(close, at(CARD_W - 36.0, 8.0, 26.0, 24.0));
            let steps = std::array::from_fn(|i| {
                let mut row = Button::new("");
                row.set_variant(horizon_ui::look::Variant::Ghost);
                row.set_align_origin(Origin::Left);
                let id = self.ui.add_child(panel, row);
                self.ui
                    .set_style(id, at(8.0, 40.0 + i as f32 * ROW_H, CARD_W - 16.0, ROW_H));
                id
            });
            let mut hint_label = Label::new("");
            hint_label.wrap = true;
            hint_label.color = Some(colors.dim_text);
            let hint = self.ui.add_child(panel, hint_label);
            self.ui
                .set_style(hint, at(14.0, 148.0, CARD_W - 28.0, 40.0));
            let mut run = Button::new("Run Game");
            run.set_variant(horizon_ui::look::Variant::Go);
            let run = self.ui.add_child(panel, run);
            self.ui.set_style(run, at(14.0, CARD_H - 40.0, 108.0, 28.0));
            self.dawn_state.onboarding.card = Some(Card {
                panel,
                steps,
                hint,
                run,
                close,
            });
        }
        self.dawn_lesson_refresh_card();
    }

    /// Keeps the card above the bottom panel's strip, which comes and goes with the panel.
    fn dawn_lesson_place_card(&mut self) {
        let Some(panel) = self.dawn_state.onboarding.card.as_ref().map(|c| c.panel) else {
            return;
        };
        let lift = -(self.chrome_float_floor() + CARD_GAP);
        if let Some(mut style) = self.ui.style(panel).cloned()
            && style.position.y != lift
        {
            style.position.y = lift;
            self.ui.set_style(panel, style);
        }
    }

    fn dawn_lesson_refresh_card(&mut self) {
        let (Some(lesson), Some(card)) = (
            self.dawn_state.onboarding.lesson.as_ref(),
            self.dawn_state.onboarding.card.as_ref(),
        ) else {
            return;
        };
        let colors = self.theme.colors();
        for (row, (step, done)) in card.steps.iter().zip(lesson.steps()) {
            if let Some(button) = self.ui.get_mut::<Button>(*row) {
                button.label = crate::settings::keys_shown(step.title());
                let _ = button.set_icon(if done { "check" } else { "circle_outline" });
                button.set_icon_color(Some(if done {
                    colors.success
                } else {
                    colors.dim_text
                }));
            }
        }
        if let Some(hint) = self.ui.get_mut::<Label>(card.hint) {
            hint.set_text(crate::settings::keys_shown(lesson.step().hint()));
        }
        self.ui.set_visible(card.run, !lesson.is_done());
        self.ui.set_visible(card.panel, true);
        self.ui.request_redraw();
    }

    /// The lesson card's buttons. `true` when `widget` is one of them.
    pub(super) fn dawn_onboarding_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(card) = self.dawn_state.onboarding.card.as_ref() else {
            return false;
        };
        let (run, close) = (card.run, card.close);
        let is_step = card.steps.contains(&widget);
        if widget != run && widget != close && !is_step {
            return false;
        }
        if matches!(action, Action::Pressed) {
            if widget == run {
                if !self.engine_has_child() {
                    self.engine_run();
                }
            } else if widget == close {
                self.dawn_lesson_close();
            }
        }
        true
    }

    fn dawn_lesson_close(&mut self) {
        self.dawn_lesson_unmark();
        self.dawn_state.onboarding.lesson = None;
        self.dawn_state.onboarding.seen = None;
        if let Some(card) = self.dawn_state.onboarding.card.take() {
            self.ui.remove(card.panel);
        }
        self.ui.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use crate::hidl_project::model::play_tests::{is_in_order, run, said};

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
