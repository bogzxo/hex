//! What somebody does in the Inspector, written into the layout. What is typed is there with each letter as long as it can be read,
//! and all of it is one step of the history. Pairs of numbers, code and names of files count when they are complete.

use horizon_ui::details::DetailsEvent;

use super::bar::{ALIGN, SPREAD};
use super::page::{APART, CLEAR, CODE, FOLD, Group, LINE_UP, MORE, Now, SCREEN, STYLE, Typing, color_value};
use super::{Change, Designer, Literal, WireValue, inspector, values};
use crate::designer::inspector::Editor;
use crate::designer::values::Field;

impl Designer {
    pub(super) fn page_says(&mut self, event: DetailsEvent) {
        if let DetailsEvent::Typed(row, text) = event {
            return self.type_into(row, text);
        }
        if let DetailsEvent::Entered(_) | DetailsEvent::Left(_) = event {
            return self.typed_is_done(matches!(event, DetailsEvent::Left(_)));
        }
        // A press somewhere else ends what was typed too.
        self.typed_all();
        let owner = self.session.primary().map(|part| part.name.clone());
        match (event, owner) {
            (DetailsEvent::Pressed(id), _) => self.press_in_page(&id),
            (DetailsEvent::Switched(key, is_on), Some(owner)) => {
                self.step = None;
                self.write(&owner, &key, WireValue::Bool(is_on), None);
            }
            (DetailsEvent::Number(key, number), Some(owner)) => {
                let existing = self.existing(&owner, &key);
                let gesture = self.gesture(&format!("number {key}"), false);
                self.write(&owner, &key, number_value(existing.as_ref(), number), Some(gesture));
            }
            (DetailsEvent::Chose(key, at), Some(owner)) => {
                self.step = None;
                self.choose_word(&owner, &key, at);
            }
            (DetailsEvent::Colored(key, color), Some(owner)) => {
                let gesture = self.gesture(&format!("color {key}"), true);
                let value = color_value(color, &self.offers());
                self.write(&owner, &key, value, Some(gesture));
            }
            (DetailsEvent::Picked(_), _) => self.step = None,
            _ => {}
        }
    }

    fn press_in_page(&mut self, id: &str) {
        let group = |id: &str| Group::ALL.into_iter().find(|group| group.title() == id);
        let turn = |of: &mut std::collections::HashSet<Group>, group: Group| {
            if !of.remove(&group) {
                of.insert(group);
            }
        };
        if id == CODE {
            self.show_source();
        } else if let Some(group) = id.strip_prefix(FOLD).and_then(group) {
            turn(&mut self.folded, group);
        } else if let Some(group) = id.strip_prefix(MORE).and_then(group) {
            turn(&mut self.whole, group);
        } else if let Some(key) = id.strip_prefix(CLEAR) {
            if let Some(owner) = self.session.primary().map(|part| part.name.clone()) {
                self.step = None;
                self.change(Change::Clear { owner, key: key.to_owned() });
            }
        } else if let Some(at) = id.strip_prefix(LINE_UP).and_then(|at| at.parse::<usize>().ok()) {
            self.align_selection(ALIGN[at]);
        } else if let Some(at) = id.strip_prefix(APART).and_then(|at| at.parse::<usize>().ok()) {
            self.distribute_selection(SPREAD[at]);
        }
    }

    /// Writes a value, unless it is there already.
    fn write(&mut self, owner: &str, key: &str, value: WireValue, gesture: Option<u64>) {
        let Some(part) = self.session.shape().find(owner) else {
            return;
        };
        if self.now(part, key).raw.as_deref().map(str::trim) != Some(value.source().as_str()) {
            self.change(Change::Set { owner: owner.to_owned(), key: key.to_owned(), value, gesture });
        }
    }

    /// What is there of a property, as a value with its type and its unit.
    fn existing(&self, owner: &str, key: &str) -> Option<WireValue> {
        let Now { raw, value } = self.now(self.session.shape().find(owner)?, key);
        value.or_else(|| inspector::wire_from_typed(&raw?, None, key).ok())
    }

    /// One of the words of a property was chosen. The first of them is that nothing is written.
    fn choose_word(&mut self, owner: &str, key: &str, at: usize) {
        if key == STYLE {
            let style = at.checked_sub(1).and_then(|at| self.styles_of().into_iter().nth(at));
            self.change(Change::SetStyle { owner: owner.to_owned(), style });
            return;
        }
        let Some(part) = self.session.shape().find(owner) else {
            return;
        };
        let now = self.now(part, key);
        let Editor::Choice(words) = self.editor_of(part, key, &now) else {
            return;
        };
        let (names, chosen) = self.names_of(part, key, &words, &now);
        if at == chosen {
            return;
        }
        if at == 0 {
            self.change(Change::Clear { owner: owner.to_owned(), key: key.to_owned() });
            return;
        }
        let Some(word) = names.get(at) else {
            return;
        };
        // With another anchor it stays where it is.
        let change = (key == "anchor").then(|| self.rebased_anchor(owner, word)).flatten();
        let value = match now.value {
            Some(WireValue::Text(_)) => WireValue::Text(word.clone()),
            _ => WireValue::Word(word.clone()),
        };
        let usual = || Change::Set { owner: owner.to_owned(), key: key.to_owned(), value, gesture: None };
        self.change(change.unwrap_or_else(usual));
    }

    /* Typing */

    fn type_into(&mut self, key: String, text: String) {
        let owner = self.session.primary().map(|part| part.name.clone()).unwrap_or_default();
        if !self.typing.as_ref().is_some_and(|typing| (&typing.owner, &typing.key) == (&owner, &key)) {
            self.typed_all();
            let editor = match self.session.shape().find(&owner) {
                Some(part) => self.editor_of(part, &key, &self.now(part, &key)),
                None => Editor::Vector(2),
            };
            let existing = self.existing(&owner, &key);
            self.typing = Some(Typing { owner, key, text: String::new(), why: None, editor, existing, is_written: false });
        }
        let Some(mut typing) = self.typing.take() else {
            return;
        };
        (typing.text, typing.why, typing.is_written) = (text, None, false);
        let is_live = matches!(typing.editor, Editor::Slider(_) | Editor::Number | Editor::Text);
        let written = typing.text.trim();
        // A language key is looked up when it is complete, and of a pair the first number alone would be both.
        if is_live && typing.key != SCREEN && !written.is_empty() && !written.starts_with('$') {
            match read(&typing) {
                Ok(value) => {
                    let gesture = self.gesture(&format!("type {}", typing.key), true);
                    self.write(&typing.owner, &typing.key, value, Some(gesture));
                    typing.is_written = true;
                }
                // The sign before a number is no mistake yet.
                Err(_) if written.ends_with(['-', '.']) => {}
                Err(why) => typing.why = Some(why),
            }
        }
        self.typing = Some(typing);
    }

    /// Whatever somebody has typed counts now, since they do something else.
    pub(super) fn typed_all(&mut self) {
        self.typed_is_done(true);
    }

    /// Enter was pressed, or with `is_over` the keyboard went elsewhere. Then nothing stays typed that can't be read.
    fn typed_is_done(&mut self, is_over: bool) {
        let Some(typing) = self.typing.take() else {
            return;
        };
        let refused = if typing.key == SCREEN {
            self.take_screen(&typing).err()
        } else if typing.text.trim().is_empty() {
            if self.session.shape().find(&typing.owner).is_some_and(|part| part.value(&typing.key).is_some()) {
                self.change(Change::Clear { owner: typing.owner.clone(), key: typing.key.clone() });
            }
            None
        } else if typing.is_written {
            None
        } else {
            match read(&typing) {
                Ok(value) => {
                    let gesture = self.gesture(&format!("type {}", typing.key), true);
                    self.write(&typing.owner, &typing.key, value, Some(gesture));
                    None
                }
                Err(why) => Some(why),
            }
        };
        match refused {
            Some(why) if is_over => self.say(&format!("Invalid value \"{}\". {why}", typing.text.trim()), true),
            Some(why) => {
                self.typing = Some(Typing { why: Some(why), ..typing });
                return;
            }
            None => {}
        }
        self.step = None;
    }

    fn take_screen(&mut self, typing: &Typing) -> Result<(), String> {
        let WireValue::Tuple(numbers) = pair(&typing.text, 2)? else {
            return Err(numbers_wanted(2));
        };
        let numbers: Vec<f32> = numbers.iter().filter_map(WireValue::as_number).map(|number| number as f32).collect();
        match *numbers.as_slice() {
            [width, height] if width >= 1.0 && height >= 1.0 => {
                self.session.set_screen(Some((width, height)));
                Ok(())
            }
            _ => Err("Width and height must be greater than 0".to_owned()),
        }
    }
}

/// A number as the property had its number before: with its unit, and with a point if it had one.
fn number_value(existing: Option<&WireValue>, number: f64) -> WireValue {
    match existing {
        Some(measure @ WireValue::Measure { .. }) => measure.with_number(number),
        Some(WireValue::Float(_)) => WireValue::Float(number),
        _ if number.fract() == 0.0 && number.abs() < 9e15 => WireValue::Int(number as i64),
        _ => WireValue::Float(number),
    }
}

fn numbers_wanted(count: usize) -> String {
    let example = ["8", "120, 24", "8, 4, 8", "8, 4, 8, 4"][count.clamp(1, 4) - 1];
    if count == 1 { format!("Expected a number, such as {example}") } else { format!("Expected {count} numbers, such as {example}") }
}

/// Some numbers, however somebody writes them: `120, 24`, `(120, 24)`, `120 24` or `120 × 24`.
fn pair(text: &str, count: usize) -> Result<WireValue, String> {
    let text = text.replace(['x', '\u{d7}'], " ");
    let written = values::from_field(Field::Vector(count), &text).map_err(|_| numbers_wanted(count))?;
    Ok(inspector::local_to_wire(&written, "", None))
}

/// What was typed, as a value of the kind that the property is.
fn read(typing: &Typing) -> Result<WireValue, String> {
    let (text, key, existing) = (typing.text.trim(), typing.key.as_str(), typing.existing.as_ref());
    let is_key = text.starts_with('$') && !text.starts_with("$\"");
    match &typing.editor {
        Editor::Slider(_) | Editor::Number => match inspector::wire_from_typed(text, existing, key) {
            Ok(value @ (WireValue::Int(_) | WireValue::Float(_) | WireValue::Measure { .. })) => Ok(value),
            _ => Err(numbers_wanted(1)),
        },
        Editor::Vector(count) => {
            // One number for all four sides, or two for a pair of sides, stay as they are.
            let given = text.split([',', ' ']).filter(|part| !part.trim_matches(['(', ')']).is_empty()).count();
            if key == "padding" && given == 1 {
                return match values::parse_literal(text.trim_matches(['(', ')'])) {
                    Literal::Number(number) => Ok(number_value(existing, number)),
                    _ => Err(numbers_wanted(*count)),
                };
            }
            let WireValue::Tuple(numbers) = pair(text, *count)? else {
                return Err(numbers_wanted(*count));
            };
            let is_size = |number: &WireValue| matches!(number, WireValue::Int(number) if *number >= 0);
            match numbers.as_slice() {
                [WireValue::Int(width), WireValue::Int(height)]
                    if numbers.iter().all(is_size)
                        && (matches!(existing, Some(WireValue::Size { .. }))
                            || existing.is_none() && matches!(key, "size" | "min_size" | "max_size")) =>
                {
                    Ok(WireValue::Size { width: width.unsigned_abs(), height: height.unsigned_abs() })
                }
                _ => Ok(WireValue::Tuple(numbers)),
            }
        }
        Editor::Text | Editor::Asset | Editor::Locale if !is_key => {
            let text = text.replace("\\n", "\n");
            Ok(match existing {
                Some(WireValue::Asset(_)) => WireValue::Asset(text),
                Some(WireValue::Path(_)) => WireValue::Path(text),
                Some(WireValue::Word(_)) if text.chars().all(|c| c.is_alphanumeric() || c == '_') => WireValue::Word(text),
                _ => WireValue::Text(text),
            })
        }
        _ => inspector::wire_from_typed(text, existing, key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(editor: Editor, key: &str, existing: Option<WireValue>, text: &str) -> Result<String, String> {
        let typing = Typing { owner: "a".into(), key: key.into(), text: text.into(), why: None, editor, existing, is_written: false };
        read(&typing).map(|value| value.source())
    }

    #[test]
    fn what_is_typed_becomes_what_the_property_was() {
        let int = Some(WireValue::Int(8));
        assert_eq!(typed(Editor::Number, "radius", int.clone(), "12").as_deref(), Ok("12"));
        assert_eq!(typed(Editor::Number, "radius", int.clone(), "2.5").as_deref(), Ok("2.5"));
        assert_eq!(typed(Editor::Number, "radius", int.clone(), "soft"), Err("It takes a number, such as 8.".to_owned()));
        assert_eq!(typed(Editor::Text, "text", None, "Play").as_deref(), Ok("\"Play\""));
        assert_eq!(typed(Editor::Text, "text", None, "$menu.play").as_deref(), Ok("$menu.play"));
        assert_eq!(typed(Editor::Asset, "file", Some(WireValue::Asset("a.png".into())), "b.png").as_deref(), Ok("asset(\"b.png\")"));
    }

    #[test]
    fn numbers_are_read_however_somebody_writes_them() {
        let size = Some(WireValue::Size { width: 1, height: 1 });
        for text in ["120, 24", "(120, 24)", "120 24", "120 \u{d7} 24", "120x24"] {
            assert_eq!(typed(Editor::Vector(2), "size", size.clone(), text).as_deref(), Ok("120x24"), "{text}");
            assert_eq!(typed(Editor::Vector(2), "pos", None, text).as_deref(), Ok("(120, 24)"), "{text}");
        }
        assert_eq!(typed(Editor::Vector(4), "padding", None, "8").as_deref(), Ok("8"));
        assert_eq!(typed(Editor::Vector(4), "padding", Some(WireValue::Int(8)), "8, 4, 8, 4").as_deref(), Ok("(8, 4, 8, 4)"));
        assert_eq!(typed(Editor::Vector(4), "padding", None, "8, 4"), Err("It takes 4 numbers, such as 8, 4, 8, 4.".to_owned()));
    }

    #[test]
    fn a_number_that_is_pulled_keeps_its_unit_and_its_point() {
        let half = WireValue::Measure { value: 0.5, integral: false, unit: "s".into() };
        assert_eq!(number_value(Some(&half), 0.75).source(), "0.75s");
        assert_eq!(number_value(Some(&WireValue::Int(3)), 4.0), WireValue::Int(4));
        assert_eq!(number_value(Some(&WireValue::Int(3)), 4.5), WireValue::Float(4.5));
        assert_eq!(number_value(Some(&WireValue::Float(0.5)), 1.0), WireValue::Float(1.0));
    }
}
