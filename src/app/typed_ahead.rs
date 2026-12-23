//! Keys that come faster than what they lead to.
//!
//! A frame can bring several keys at once, after one that took long. `Ctrl+P`, a name, `Enter`
//! and the first letters of the new text then belong to three places: the editor, the box and the
//! file that was chosen. So a key that may lead somewhere else ends what a frame gets, and what
//! was typed after it comes with the next one. A key that chooses from a list waits, and all after
//! it, until the list answers what was typed before: from any other list it would take the wrong
//! file. `Escape` or closing the box ends the wait, and what waited is dropped with the choice.

use std::time::{Duration, Instant};

use horizon_input::{Event, InputEvent, InputState, Key, Modifiers};

/// After this long the box says that it still searches.
const SAY_SO: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(super) struct TypedAhead {
    /// What waits, oldest first.
    waiting: Vec<Event>,
    /// The modifier keys as they were when the first of it was typed.
    modifiers: Modifiers,
    /// Since when a list is waited for.
    since: Option<Instant>,
}

impl TypedAhead {
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Whether a choice has waited for its list so long that somebody wonders.
    pub(super) fn waits_long(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() >= SAY_SO)
    }

    /// What this frame gets instead of `input`, `None` when that is all of it. `box_open` says that
    /// there is a list to choose from, `list_due` that it does not answer what was typed yet.
    pub(super) fn frame(
        &mut self,
        input: &InputState,
        box_open: bool,
        list_due: bool,
    ) -> Option<InputState> {
        if self.since.is_some() && !box_open {
            self.waiting.clear();
        }
        let mut own = None;
        if !self.waiting.is_empty() {
            let (mut whole, now) = input.without_typing_from(0);
            whole.modifiers = self.modifiers;
            for event in self.waiting.drain(..).chain(now) {
                whole.push_at(event.time, event.event);
            }
            own = Some(whole);
        }
        let whole = own.as_ref().unwrap_or(input);
        let Some(end) = end_of_a_step(whole, box_open, list_due) else {
            self.since = None;
            return own;
        };
        let (first, mut rest) = whole.without_typing_from(end);
        let chooses_next = box_open && rest.first().is_some_and(|event| presses(event, chooses));
        if list_due && chooses_next {
            if !whole.focused {
                rest.clear();
            }
            let escape = |event: &Event| presses(event, |key| key == Key::Escape);
            if let Some(escape) = rest.iter().position(escape) {
                rest.drain(..escape);
                self.since = None;
            } else {
                self.since.get_or_insert_with(Instant::now);
            }
        } else {
            self.since = None;
            // Another window has the keyboard: nothing is kept for later.
            if !whole.focused {
                return own;
            }
        }
        self.modifiers = first.modifiers;
        self.waiting = rest;
        Some(first)
    }
}

/// Where the keys of this frame have to stop, `None` when all of them can go on.
fn end_of_a_step(input: &InputState, box_open: bool, list_due: bool) -> Option<usize> {
    let events = input.events();
    let mut typed = false;
    for (at, event) in events.iter().enumerate() {
        let (key, held) = match event.event {
            InputEvent::Key {
                key, down: true, ..
            } => (key, event.modifiers),
            InputEvent::Text(_) | InputEvent::Paste(_) => {
                typed = true;
                continue;
            }
            _ => continue,
        };
        if is_modifier(key) {
            continue;
        }
        if box_open && chooses(key) && (list_due || typed) {
            return Some(at);
        }
        typed |= matches!(key, Key::Backspace | Key::Delete);
        let shortcut = held.control || held.alt || held.super_key;
        let leads = shortcut
            || is_function_key(key)
            || box_open && matches!(key, Key::Enter | Key::KeypadEnter | Key::Escape);
        if !leads {
            continue;
        }
        // What the key itself types stays with it, and so does the key held down.
        let end = events[at + 1..]
            .iter()
            .take_while(|event| match event.event {
                InputEvent::Text(_) => true,
                InputEvent::Key {
                    key: next, repeat, ..
                } => next == key && repeat,
                _ => false,
            })
            .count()
            + at
            + 1;
        // A shortcut is looked up with the keys held at the end of a frame.
        let let_go = shortcut && input.modifiers != held;
        let more = events[end..]
            .iter()
            .any(|event| matches!(event.event, InputEvent::Key { down: true, .. }));
        return (let_go || more).then_some(end);
    }
    None
}

fn presses(event: &Event, wanted: impl Fn(Key) -> bool) -> bool {
    matches!(event.event, InputEvent::Key { key, down: true, .. } if wanted(key))
}

/// Whether what it does in a box depends on the list.
const fn chooses(key: Key) -> bool {
    matches!(
        key,
        Key::Enter
            | Key::KeypadEnter
            | Key::Tab
            | Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
    )
}

const fn is_modifier(key: Key) -> bool {
    matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

const fn is_function_key(key: Key) -> bool {
    matches!(
        key,
        Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(input: &mut InputState, key: Key, text: &str) {
        input.push(InputEvent::key(key, true));
        if !text.is_empty() {
            input.push(InputEvent::Text(text.to_owned()));
        }
        input.push(InputEvent::key(key, false));
    }

    fn frame(ahead: &mut TypedAhead, input: &mut InputState, open: bool, due: bool) -> InputState {
        let given = ahead.frame(input, open, due);
        let given = given.unwrap_or_else(|| input.clone());
        input.end_frame();
        given
    }

    #[test]
    fn a_shortcut_and_the_enter_of_a_box_each_end_a_frame() {
        let (mut ahead, mut input) = (TypedAhead::default(), InputState::default());
        input.push(InputEvent::key(Key::ControlLeft, true));
        tap(&mut input, Key::P, "");
        input.push(InputEvent::key(Key::ControlLeft, false));
        tap(&mut input, Key::A, "a");
        tap(&mut input, Key::Enter, "");
        tap(&mut input, Key::B, "b");

        let first = frame(&mut ahead, &mut input, false, false);
        assert!(first.pressed(Key::P) && first.modifiers.control);
        assert!(!first.pressed(Key::A) && !first.pressed(Key::Enter) && first.text.is_empty());

        // Now the box is open. What was typed changes its list, so Enter comes after that.
        let second = frame(&mut ahead, &mut input, true, false);
        assert_eq!(second.text, "a");
        assert!(!second.pressed(Key::Enter) && !second.pressed(Key::P));
        assert!(!second.modifiers.control);
        let third = frame(&mut ahead, &mut input, true, false);
        assert!(third.pressed(Key::Enter) && third.text.is_empty() && !third.pressed(Key::B));

        let fourth = frame(&mut ahead, &mut input, false, false);
        assert_eq!(fourth.text, "b");
        assert!(fourth.pressed(Key::B) && !fourth.pressed(Key::Enter));
        assert!(ahead.is_empty());
        assert!(ahead.frame(&input, false, false).is_none());
    }

    #[test]
    fn what_chooses_waits_for_the_list_but_the_mouse_does_not() {
        let (mut ahead, mut input) = (TypedAhead::default(), InputState::default());
        tap(&mut input, Key::A, "a");
        tap(&mut input, Key::Down, "");
        input.push(InputEvent::moved(glam::Vec2::new(5.0, 6.0)));
        let held = frame(&mut ahead, &mut input, true, true);
        assert!(held.text == "a" && !held.pressed(Key::Down));
        assert_eq!(held.mouse.x, 5.0);
        tap(&mut input, Key::Enter, "");
        let held = frame(&mut ahead, &mut input, true, true);
        assert!(!held.pressed(Key::Down) && !held.pressed(Key::Enter));
        let given = frame(&mut ahead, &mut input, true, false);
        assert!(given.pressed(Key::Down) && given.pressed(Key::Enter));

        // Whoever goes to another window meanwhile, gives up or closes the box finds nothing
        // chosen and nothing typed later.
        for how in 0..3 {
            tap(&mut input, Key::Enter, "");
            tap(&mut input, Key::B, "b");
            let held = frame(&mut ahead, &mut input, true, true);
            assert!(!held.pressed(Key::Enter) && !ahead.is_empty());
            match how {
                0 => input.push(InputEvent::Focus(false)),
                1 => tap(&mut input, Key::Escape, ""),
                _ => {}
            }
            let mut after = frame(&mut ahead, &mut input, how != 2, true);
            assert!(!after.pressed(Key::Enter) && after.text.is_empty(), "{how}");
            if how == 1 {
                after = frame(&mut ahead, &mut input, true, true);
            }
            assert_eq!(after.pressed(Key::Escape), how == 1);
            assert!(ahead.is_empty(), "{how}");
            input.push(InputEvent::Focus(true));
            input.end_frame();
        }
    }

    #[test]
    fn ordinary_typing_and_a_held_shortcut_are_not_touched() {
        let (mut ahead, mut input) = (TypedAhead::default(), InputState::default());
        for key in [Key::A, Key::Enter, Key::B] {
            tap(&mut input, key, "x");
        }
        assert!(ahead.frame(&input, false, false).is_none());
        input.end_frame();
        input.push(InputEvent::key(Key::ControlLeft, true));
        for repeat in [false, true, true] {
            input.push(InputEvent::Key {
                key: Key::Z,
                down: true,
                repeat,
            });
        }
        assert!(ahead.frame(&input, false, false).is_none());
        assert!(ahead.is_empty());
    }
}
