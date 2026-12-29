//! Presses buttons by their labels at certain seconds, for films and for trials without somebody at the mouse. Only in a build for tests.
//! `HEXRS_SETUP_PLAY` is such as `1.5 Install; 3 Start Hex`, where the seconds count from the moment that the page has such a button.

use std::collections::VecDeque;

use crate::act::Act;
use crate::page::Shown;
use crate::window::View;

#[derive(Default)]
pub struct Play {
    rest: VecDeque<(f32, String)>,
    waited: f32,
}

impl Play {
    pub fn read() -> Self {
        let line = std::env::var("HEXRS_SETUP_PLAY").unwrap_or_default();
        let rest = line.split(';').filter_map(|part| part.trim().split_once(' ')).map(|(seconds, name)| (seconds.parse().expect("seconds before the name of a button"), name.trim().to_owned()));
        Self { rest: rest.collect(), waited: 0.0 }
    }

    pub fn goes_on(&self) -> bool {
        !self.rest.is_empty()
    }

    pub fn next(&mut self, dt: f32, shown: &Shown, view: &View) -> Option<Act> {
        let (after, name) = self.rest.front()?;
        // A tab has no button of its own.
        let tab = name.strip_prefix("tab ").and_then(|name| crate::act::Tab::ALL.into_iter().find(|tab| tab.label() == name)).filter(|_| matches!(view, View::Manage(_)));
        let act = tab.map(Act::Tab).or_else(|| shown.named(name))?;
        self.waited += dt;
        if self.waited < *after {
            return None;
        }
        self.waited = 0.0;
        self.rest.pop_front();
        Some(act)
    }
}
