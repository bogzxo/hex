//! The tab Console: what the game and the editor say, with how serious each line is.

use horizon_ui::controls::Tool;
use horizon_ui::log_view::LogView;
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;
use horizon_ui::view::Parts;

use super::AssetsDock;

pub(super) const TOOLS: &str = "console tools";
pub(super) const LOG: &str = "console";
pub(super) const CLEAR: &str = "clear";

/// Which lines are shown, and what the choice is called.
pub(super) const KINDS: [(Option<Tone>, &str); 4] =
    [(None, "All"), (Some(Tone::Neutral), "Info"), (Some(Tone::Warning), "Warnings"), (Some(Tone::Danger), "Errors")];

/// What a line means by its words, and by where it was written to.
fn tone_of(line: &str, is_error: bool) -> Tone {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error") || lower.starts_with("panic") || is_error && lower.contains("failed") {
        Tone::Danger
    } else if is_error || lower.contains("warn") {
        Tone::Warning
    } else {
        Tone::Neutral
    }
}

/// A line as the console shows it.
fn clean(line: &str) -> String {
    line.replace('\t', "    ").chars().filter(|letter| !letter.is_control()).collect()
}

impl AssetsDock {
    pub fn push(&self, text: &str, is_error: bool) {
        let tone = tone_of(text, is_error);
        let mut log = self.log.borrow_mut();
        for line in text.split(['\n', '\r']).filter(|line| !line.is_empty()) {
            log.push(clean(line), tone);
        }
        self.is_told.set(true);
    }

    /// Adds to the line that the game writes just now, which begins with its first letter and ends with `ends`.
    pub fn grow(&self, text: &str, is_error: bool, ends: bool) {
        let mut log = self.log.borrow_mut();
        let stream = usize::from(is_error);
        for (at, part) in text.split(['\n', '\r']).enumerate() {
            if at > 0 {
                log.end(stream);
            }
            if !part.is_empty() {
                log.grow(stream, &clean(part), false, |line| tone_of(line, is_error));
            }
        }
        if ends {
            log.end(stream);
        }
        self.is_told.set(true);
    }

    pub(super) fn console(&self, parts: &mut Parts<'_>) {
        let log = self.log.borrow();
        let kind = |(tone, name): (Option<Tone>, &str)| {
            let count = tone.filter(|tone| *tone != Tone::Neutral).map_or(0, |tone| log.count_of(tone));
            let says = if count > 0 { format!("{name} {count}") } else { name.to_owned() };
            Tool::choice(name, says, log.only() == tone)
        };
        let mut tools = KINDS.map(kind).to_vec();
        let clear = Tool::new(CLEAR, "Clear").with_icon(Some(Icon::TRASH)).with_tip("Clear the console");
        tools.push(clear.off(log.is_empty()).apart());
        parts.along();
        parts.tools(TOOLS, tools);
        parts.below();
        let folder = self.root.as_ref().map(|root| root.to_string_lossy().into_owned());
        parts.own(LOG, None, || LogView::new("No output").with_signs().that_clears(), |view| {
            view.set_folders(folder.into_iter().collect());
            view.show(&log);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(dock: &AssetsDock) -> Vec<String> {
        dock.log().lines().map(|line| line.says.clone()).collect()
    }

    #[test]
    fn what_a_game_prints_without_an_end_grows_in_one_line() {
        let dock = AssetsDock::default();
        dock.grow("hp ", false, false);
        dock.grow("a warning", true, true);
        dock.grow("7", false, false);
        dock.push("Saved", false);
        dock.grow("", false, true);
        dock.grow("next", false, true);
        assert_eq!(lines(&dock), ["hp 7", "a warning", "Saved", "next"]);
        assert_eq!(dock.log().lines().nth(1).unwrap().tone, Tone::Warning);

        // A line that has left the console begins again.
        dock.grow("old", false, false);
        for number in 0..500 {
            dock.push(&number.to_string(), false);
        }
        dock.grow("er", false, true);
        assert_eq!((dock.log().len(), lines(&dock).last().unwrap().as_str()), (500, "er"));
    }

    #[test]
    fn a_console_that_was_cleared_goes_on_with_a_new_line() {
        let dock = AssetsDock::default();
        dock.push("one", false);
        dock.grow("half of ", false, false);
        dock.log.borrow_mut().clear();
        dock.grow("a line", false, false);
        dock.grow(" and its end", false, true);
        assert_eq!(lines(&dock), ["a line and its end"]);
    }
}
