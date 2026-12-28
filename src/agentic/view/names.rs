//! What is typed after `@` or `/` in a message, and the list of what it could be: files, declarations and entities of the
//! folder, and the commands of the agent's program.

use std::ops::Range;

use horizon_ui::look::{control, files, height, icon, parts, space, text};

use super::{AgenticEvent, AgenticView, Focus, Hit, Paint, Rect};

/// Something that can be put into a message by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    /// Where it is or what it does, quiet behind the name.
    pub says: String,
    /// A Codicon. A file has none, its icon comes from its name.
    pub icon: &'static str,
    /// What stands in the message for it.
    pub puts: String,
}

/// How many the list shows. More letters bring the others.
pub const MOST_NAMES: usize = 8;

#[derive(Debug, Default)]
pub(super) struct Names {
    /// The word that the caret is at the end of, with its sign.
    word: Option<Range<usize>>,
    found: Vec<Named>,
    chosen: usize,
    /// The person has closed the list. It stays closed until another word begins.
    is_closed: bool,
}

/// The word before the caret, if it names something. A command stands only at the beginning of a message.
fn word_at(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = &text[..caret];
    let from = before.char_indices().rev().find(|(_, letter)| letter.is_whitespace()).map_or(0, |(at, letter)| at + letter.len_utf8());
    let word = &before[from..];
    let is_command = from == 0 && word.strip_prefix('/').is_some_and(|name| !name.contains('/'));
    (word.starts_with('@') || is_command).then_some(from..caret)
}

impl AgenticView {
    /// Looks for the word at the caret after something was typed or the caret has moved.
    pub(super) fn follow_word(&mut self) {
        let is_typed = self.focus == Some(Focus::Composer) && self.composer.selection().is_empty();
        let word = if is_typed { word_at(&self.composer.text, self.composer.caret) } else { None };
        if word == self.names.word {
            return;
        }
        let is_same = matches!((&word, &self.names.word), (Some(new), Some(old)) if new.start == old.start);
        if !is_same {
            self.names = Names::default();
        }
        self.names.word = word;
        self.events.push(AgenticEvent::LookUp(self.named().to_owned()));
    }

    /// The word itself, or nothing.
    fn named(&self) -> &str {
        self.names.word.clone().and_then(|word| self.composer.text.get(word)).unwrap_or_default()
    }

    /// What was found for `asked`. It counts only as long as that is still the word.
    pub fn set_names(&mut self, asked: &str, found: Vec<Named>) {
        if !asked.is_empty() && self.named() == asked && self.names.found != found {
            self.names.chosen = 0;
            self.names.found = found;
        }
    }

    pub(super) fn has_names(&self) -> bool {
        self.focus == Some(Focus::Composer) && self.names.word.is_some() && !self.names.is_closed && !self.names.found.is_empty()
    }

    pub(super) fn close_names(&mut self) {
        self.names.is_closed = true;
    }

    pub(super) fn step_name(&mut self, is_up: bool) {
        let many = self.names.found.len();
        self.names.chosen = (self.names.chosen + if is_up { many - 1 } else { 1 }) % many.max(1);
    }

    /// Puts the chosen one, or the one at `at`, in the place of the word.
    pub(super) fn take_name(&mut self, at: Option<usize>) {
        let at = at.unwrap_or(self.names.chosen);
        if let (Some(word), Some(found)) = (self.names.word.clone(), self.names.found.get(at)) {
            let puts = format!("{} ", found.puts);
            self.composer.anchor = word.start;
            self.composer.caret = word.end;
            self.composer.insert(&puts, true);
            self.composer_height = None;
        }
        self.follow_word();
    }

    /// The list stands on the composer, because that is at the foot of the window.
    pub(super) fn paint_names(&self, ctx: &mut Paint<'_>, composer: Rect) {
        if !self.has_names() {
            return;
        }
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let row = t.rows().line;
        let high = self.names.found.len() as f32 * row + space::NEAR * 2.0;
        let area = Rect::new(composer.x, (composer.y - space::TIGHT - high).max(ctx.bounds.y), composer.width, high);
        parts::popup(ctx.canvas, &t, area);
        self.push_hit(area, Hit::MenuGround);
        for (at, found) in self.names.found.iter().enumerate() {
            let place = Rect::new(area.x + space::TIGHT, area.y + space::NEAR + at as f32 * row, area.width - space::INNER, row);
            let hit = Hit::Name(at);
            parts::row(ctx.canvas, &t, place, at == self.names.chosen, f32::from(self.hover == Some(hit)));
            self.push_hit(place, hit);
            let sign = Rect::new(place.x + space::NEAR, place.y, icon::USUAL, place.height);
            if found.icon.is_empty() {
                files::sign(ctx.canvas, &t, sign, &found.name, false);
            } else {
                parts::codicon(ctx.canvas, sign, found.icon, icon::USUAL, t.quiet());
            }
            let mut room = Rect::new(sign.right() + space::INNER, place.y, place.right() - sign.right() - space::INNER - space::GAP, place.height);
            let end = parts::word(ctx.canvas, &font, room, &found.name, text::NAME, t.ink()) + space::GAP + control::DOT;
            room = Rect::new(end, room.y, (room.right() - end).max(0.0), room.height);
            if room.width > height::CHIP {
                parts::word(ctx.canvas, &font, room, &found.says, text::SIDE, t.quiet());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(typed: &str) -> AgenticView {
        let mut view = AgenticView::new();
        view.paste_composer(typed);
        view
    }

    fn file(name: &str) -> Named {
        Named { name: name.into(), says: "scripts".into(), icon: "", puts: format!("@scripts/{name}") }
    }

    #[test]
    fn a_word_begins_with_its_sign() {
        let word = |text: &str| word_at(text, text.len()).map(|word| text[word].to_owned());
        assert_eq!(word("Look at @pla").as_deref(), Some("@pla"));
        assert_eq!(word("Zeile\u{a0}@ä").as_deref(), Some("@ä"));
        assert_eq!(word("/comp").as_deref(), Some("/comp"));
        // An address, a folder and a sum are none.
        for none in ["me@home", "a /comp", "/usr/bin", "", "@pla "] {
            assert_eq!(word(none), None, "{none}");
        }
    }

    #[test]
    fn a_name_takes_the_place_of_the_word() {
        let mut view = view("Look at @pla");
        assert!(view.take_events().contains(&AgenticEvent::LookUp("@pla".into())));
        view.set_names("@pl", vec![file("late.hor")]);
        assert!(!view.has_names(), "an answer to what was typed before");
        view.set_names("@pla", vec![file("player.hor"), file("plate.hor")]);
        view.step_name(false);
        view.take_name(None);
        assert_eq!(view.composer_text(), "Look at @scripts/plate.hor ");
        assert!(!view.has_names());
        assert!(view.take_events().contains(&AgenticEvent::LookUp(String::new())));
    }

    #[test]
    fn a_closed_list_stays_closed_for_its_word() {
        let mut view = view("@p");
        view.set_names("@p", vec![file("player.hor")]);
        view.close_names();
        view.paste_composer("l");
        view.set_names("@pl", vec![file("player.hor")]);
        assert!(!view.has_names());
        view.paste_composer(" @p");
        view.set_names("@p", vec![file("player.hor")]);
        assert!(view.has_names());
    }
}
