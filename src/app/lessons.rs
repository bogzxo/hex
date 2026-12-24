//! The guided "make a character jump higher" lesson (`N5`): a small state machine that ticks each
//! step when Hex sees it happen, never because the learner pressed Next.
//!
//! It owns no widgets and does no I/O. The host feeds it a [`LessonObservation`] whenever something
//! may have changed and reads [`JumpLesson::steps`] back when [`JumpLesson::observe`] says so.
//! It is declared from `app/dawn_extras.rs`, which also draws the lesson card.

/// The script of the Super Solstice sample that holds the number to change.
pub const LESSON_SCRIPT: &str = "scripts/MarioController.hor";
/// The exported field the lesson asks the learner to raise.
pub const LESSON_FIELD: &str = "jump_velocity";
/// The sample's `@range` ends here; a value already near it may be changed either way.
const NEAR_TOP: f32 = 600.0;

/// How many steps the lesson has.
pub const STEPS: usize = 4;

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
    const ORDER: [Self; STEPS] = [Self::OpenScript, Self::ChangeJump, Self::Save, Self::Play];

    /// The line shown for the step in the lesson card.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::OpenScript => "Open the hero's script",
            Self::ChangeJump => "Make jump_velocity bigger",
            Self::Save => "Save the file (Ctrl+S)",
            Self::Play => "Run the game and jump",
            Self::Done => "Done",
        }
    }

    /// One sentence on what to do now.
    #[must_use]
    pub const fn hint(self) -> &'static str {
        match self {
            Self::OpenScript => "Open scripts/MarioController.hor from the Explorer.",
            Self::ChangeJump => "Change 420 to a bigger number such as 560.",
            Self::Save => "Press Ctrl+S. A running game picks the change up by itself.",
            Self::Play => "Press F5 in the Engine workspace, then press Space to jump.",
            Self::Done => "You changed how a game behaves. That is game programming.",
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

    /// The new value the learner chose, once they have chosen one.
    #[must_use]
    pub const fn changed_to(&self) -> Option<f32> {
        self.changed_to
    }

    /// Every step with whether it is done.
    pub fn steps(&self) -> impl Iterator<Item = (LessonStep, bool)> {
        let at = self.step;
        LessonStep::ORDER.into_iter().map(move |s| (s, s < at))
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
            "    @range(240, 620) jump_velocity: f32 = 420,",
        ];
        let found = find_field(lines, LESSON_FIELD).expect("declared");
        assert_eq!((found.line, found.value), (1, 420.0));
        assert_eq!(&lines[1][found.start..found.end], "420");
    }

    /// A prefab or a scene with a value of its own would win over the number in the script, and the lesson had no effect.
    #[test]
    fn only_the_script_of_the_sample_says_how_high_the_hero_jumps() {
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/super_solstice");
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
