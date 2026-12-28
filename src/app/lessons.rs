//! The guided "make a character jump higher" lesson (`N5`): a small state machine that ticks each
//! step when Hex sees it happen, never because the learner pressed Next.
//!
//! It owns no widgets and does no I/O. The host feeds it a [`LessonObservation`] whenever something
//! may have changed and reads [`JumpLesson::done`] back when [`JumpLesson::observe`] says so.
//! It is declared from `app/dawn_extras.rs`, which also draws the lesson card.

/// The sample game that the lesson opens.
pub const LESSON_SAMPLE: &str = "super_solstice";
/// Its script that holds the number to change.
pub const LESSON_SCRIPT: &str = "scripts/HeroController.hor";
/// The exported field the lesson asks the learner to raise.
pub const LESSON_FIELD: &str = "jump_velocity";
/// The range of the sample's field ends a little above this; a value already near it may be changed either way.
const NEAR_TOP: f32 = 600.0;

/// Where the learner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum LessonStep {
    #[default]
    OpenScript,
    ChangeJump,
    Save,
    Play,
    Done,
}

impl LessonStep {
    pub const ORDER: [Self; 4] = [Self::OpenScript, Self::ChangeJump, Self::Save, Self::Play];

    /// The line shown for the step in the lesson card, and the title of the card once all are done.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::OpenScript => "Open the script of the hero",
            Self::ChangeJump => "Make jump_velocity bigger",
            Self::Save => "Save it with Ctrl+S",
            Self::Play => "Play, and jump with Space",
            Self::Done => "The hero jumps higher",
        }
    }

    /// How it is done, and what was done at the end.
    #[must_use]
    pub const fn hint(self) -> &'static str {
        match self {
            Self::OpenScript => "It is scripts/HeroController.hor in the Explorer.",
            Self::ChangeJump => "Change 420 to 560 or so, in the line that is marked.",
            Self::Save => "A game that runs takes the change over by itself.",
            Self::Play => "The button below starts the game.",
            Self::Done => "You changed how a game behaves while it ran. The numbers at the top of a behaviour all work like that, and they stand in the Inspector too.",
        }
    }
}

/// What the host can see at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LessonObservation {
    /// The lesson's script is the active document.
    pub script_active: bool,
    /// [`LESSON_FIELD`]'s value in the open buffer.
    pub buffer_value: Option<f32>,
    /// [`LESSON_FIELD`]'s value in the file as last saved.
    pub saved_value: Option<f32>,
    /// A game preview process is running.
    pub game_running: bool,
}

/// Progress through the lesson. Steps only move forward.
#[derive(Debug, Clone, Default)]
pub struct JumpLesson {
    step: LessonStep,
    /// The value the field had when the script was first seen.
    original: Option<f32>,
    /// A game that was already running when the file was saved counts for the last step only after
    /// the save, which reloads it.
    changed_to: Option<f32>,
}

impl JumpLesson {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn step(&self) -> LessonStep {
        self.step
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        self.step == LessonStep::Done
    }

    /// How many steps are done.
    #[must_use]
    pub fn done(&self) -> usize {
        LessonStep::ORDER.iter().filter(|step| **step < self.step).count()
    }

    /// Takes in what the host sees. `true` when the step moved, so the card needs new text.
    pub fn observe(&mut self, seen: LessonObservation) -> bool {
        let before = self.step;
        if self.original.is_none() {
            self.original = seen.saved_value.or(seen.buffer_value);
        }
        if self.step == LessonStep::OpenScript && seen.script_active {
            self.step = LessonStep::ChangeJump;
        }
        if self.step == LessonStep::ChangeJump
            && let (Some(original), Some(now)) = (self.original, seen.buffer_value)
            && is_higher(original, now)
        {
            self.changed_to = Some(now);
            self.step = LessonStep::Save;
        }
        if self.step == LessonStep::Save
            && let (Some(original), Some(saved)) = (self.original, seen.saved_value)
            && is_higher(original, saved)
        {
            self.changed_to = Some(saved);
            self.step = LessonStep::Play;
        }
        if self.step == LessonStep::Play && seen.game_running {
            self.step = LessonStep::Done;
        }
        self.step != before
    }
}

fn is_higher(original: f32, now: f32) -> bool {
    now > original || (original >= NEAR_TOP && now != original)
}

/// Where a numeric field's value is written: 0-based line, UTF-8 byte range and the number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldValue {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub value: f32,
}

/// Finds `name: type = number` or `name = number` in `lines`. Allocation free.
#[must_use]
pub fn find_field<'a>(lines: impl IntoIterator<Item = &'a str>, name: &str) -> Option<FieldValue> {
    lines.into_iter().enumerate().find_map(|(line, text)| {
        let (start, end, value) = field_in_line(text, name)?;
        Some(FieldValue {
            line,
            start,
            end,
            value,
        })
    })
}

fn field_in_line(text: &str, name: &str) -> Option<(usize, usize, f32)> {
    if text.trim_start().starts_with("//") {
        return None;
    }
    let at = text.find(name)?;
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if text[..at].chars().next_back().is_some_and(is_word) {
        return None;
    }
    let after = &text[at + name.len()..];
    if after.chars().next().is_some_and(is_word) {
        return None;
    }
    // Only a declaration or an assignment counts, not a use such as `vy = this.jump_velocity`.
    let rest = after.trim_start();
    if !(rest.starts_with(':') || rest.starts_with('=')) || rest.starts_with("==") {
        return None;
    }
    let equals = at + name.len() + after.find('=')?;
    let value_text = &text[equals + 1..];
    let start = equals + 1 + (value_text.len() - value_text.trim_start().len());
    let digits = text[start..]
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '_'))
        .unwrap_or(text.len() - start);
    let end = start + digits;
    let value = text[start..end].parse::<f32>().ok()?;
    Some((start, end, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_declared_value_and_not_a_use() {
        let lines = [
            "    vy = this.jump_velocity;",
            "    jump_velocity: f32 in 240 to 620 = 420,",
        ];
        let found = find_field(lines, LESSON_FIELD).expect("declared");
        assert_eq!((found.line, found.value), (1, 420.0));
        assert_eq!(&lines[1][found.start..found.end], "420");
    }

    /// A prefab or a scene with a value of its own would win over the number in the script, and the lesson had no effect.
    #[test]
    fn only_the_script_of_the_sample_says_how_high_the_hero_jumps() {
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(LESSON_SAMPLE);
        let mut folders = vec![sample.clone()];
        let mut says = vec![];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|kind| kind == "hor")
                    && std::fs::read_to_string(&path).unwrap().contains(&format!("{LESSON_FIELD}:"))
                {
                    says.push(path.strip_prefix(&sample).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        assert_eq!(says, [LESSON_SCRIPT]);
    }

    /// What the card says to type is about the number that stands in the game, and the game takes it.
    #[test]
    fn the_card_names_what_is_in_the_script() {
        let script = crate::hidl_project::samples::text_of(LESSON_SAMPLE, LESSON_SCRIPT).expect("the script");
        let field = find_field(script.lines(), LESSON_FIELD).expect("the number");
        let line = script.lines().nth(field.line).expect("its line");
        let hint = LessonStep::ChangeJump.hint();
        let numbers: Vec<f32> = hint.split_whitespace().filter_map(|word| word.parse().ok()).collect();
        let [now, higher] = numbers[..] else { panic!("{hint}") };
        assert_eq!(now, field.value);
        let range = line.split_once(" in ").and_then(|(_, rest)| rest.split_once(" = ")).expect("a range").0;
        let most: f32 = range.split_once(" to ").and_then(|(_, most)| most.parse().ok()).expect("its end");
        assert!(is_higher(now, higher) && higher <= most, "{higher} of {range}");
        assert!(LessonStep::ChangeJump.title().contains(LESSON_FIELD));
        assert!(LessonStep::OpenScript.hint().contains(LESSON_SCRIPT));
        assert!(script.contains("input.pressed(jump)"), "what the last step says to press");
    }

    #[test]
    fn steps_tick_from_what_is_seen() {
        let mut lesson = JumpLesson::new();
        let mut seen = LessonObservation {
            script_active: true,
            buffer_value: Some(420.0),
            saved_value: Some(420.0),
            game_running: false,
        };
        assert!(lesson.observe(seen));
        assert_eq!(lesson.step(), LessonStep::ChangeJump);
        seen.buffer_value = Some(560.0);
        assert!(lesson.observe(seen));
        assert_eq!(lesson.step(), LessonStep::Save);
        seen.saved_value = Some(560.0);
        seen.game_running = true;
        assert!(lesson.observe(seen));
        assert!(lesson.is_done());
    }
}
