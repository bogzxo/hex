//! The page of the model on this computer: which program and which model it is, how much it may take, and what the server said
//! when it was started. It asks for changes, the rest is done in `app/agentic/local_page.rs`.

use std::rc::Rc;

use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::lists::ListLine;
use horizon_ui::look::parts::Variant;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Rows, Said, View, ViewModel};

/// The numbers of tokens that can be chosen, each twice the one before.
const CONTEXT: [u32; 8] = [2048, 4096, 8192, 16_384, 32_768, 65_536, 131_072, 262_144];
/// Where the parts of a model can be, in the words of the settings and as the page calls them.
pub const PLACES: [(&str, &str); 4] = [("auto", "What fits"), ("gpu", "GPU"), ("hybrid", "Both"), ("cpu", "CPU")];

const STATE: &str = "state";
const PROGRAM: &str = "program";
const MODEL: &str = "model";
const SIZES: &str = "context";
const WHERE: &str = "places";
const LOG: &str = "log";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LocalState {
    #[default]
    Off,
    Starts,
    /// `ours` when this Hex has started it, so it can end it too.
    Runs { ours: bool },
    /// It can't be started, and why.
    Broken(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAiEvent {
    ChooseProgram,
    ChooseModel,
    Start,
    Stop,
    Context(u32),
    /// One of [`PLACES`].
    Place(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalAiSnapshot {
    pub state: LocalState,
    /// Empty when it is looked for on the PATH.
    pub program: String,
    pub model: String,
    pub port: u16,
    pub context: u32,
    pub place: usize,
    pub log: Vec<String>,
}

/// The page in its window.
pub type LocalAiWindow = View<LocalAiPage>;

#[derive(Default)]
pub struct LocalAiPage {
    snap: LocalAiSnapshot,
    /// The log as lines of a list.
    log: Rc<Vec<ListLine>>,
    events: Vec<LocalAiEvent>,
    asks: Asks,
}

impl LocalAiPage {
    pub fn is_shown(&self, snap: &LocalAiSnapshot) -> bool {
        self.snap == *snap
    }

    pub fn show(&mut self, snap: LocalAiSnapshot) {
        if snap.log != self.snap.log {
            let line = |said: &String| ListLine { name: said.clone(), ..ListLine::default() };
            self.log = Rc::new(snap.log.iter().map(line).collect());
            // The newest line is the last one.
            self.asks.scroll(LOG, self.log.len() as f32);
        }
        self.snap = snap;
    }

    pub const fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    pub fn take_events(&mut self) -> Vec<LocalAiEvent> {
        std::mem::take(&mut self.events)
    }

    /// What it does, in a sentence, and what the button beside it says if there is something to do.
    fn says(&self) -> (String, Tone, Option<&'static str>) {
        let port = self.snap.port;
        match &self.snap.state {
            LocalState::Off => ("It isn't running. It starts by itself when a chat or AI Edit asks it something.".to_owned(), Tone::Neutral, Some("Start")),
            LocalState::Starts => ("It loads the model. That takes a while.".to_owned(), Tone::Info, Some("Stop")),
            LocalState::Runs { ours: true } => (format!("It runs, on port {port}. Changes below count when it is started again."), Tone::Success, Some("Stop")),
            LocalState::Runs { ours: false } => (format!("Another program has started it on port {port}, so Hex uses it as it is."), Tone::Success, None),
            LocalState::Broken(why) => (why.clone(), Tone::Danger, None),
        }
    }
}

impl ViewModel for LocalAiPage {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        // The window has the ground, with round corners.
        parts.without_ground();
        let (says, tone, does) = self.says();
        let variant = |does: &str| if does == "Start" { Variant::Primary } else { Variant::Secondary };
        parts.words_with(STATE, says, tone, does.into_iter().map(|does| Tool::new(does, does).with_variant(variant(does))).collect());
        parts.rule("rule");
        let program = if self.snap.program.is_empty() { "llama-server, wherever the PATH has it" } else { &self.snap.program };
        let model = if self.snap.model.is_empty() { "None is chosen, it is a file that ends in .gguf" } else { &self.snap.model };
        for (part, name, value) in [(PROGRAM, "Program", program), (MODEL, "Model", model)] {
            parts.words_with(part, format!("{name}: {value}"), Tone::Neutral, vec![Tool::new(name, "Choose\u{2026}").with_variant(Variant::Secondary)]);
        }
        let sizes = CONTEXT.iter().map(|size| Tool::choice(size.to_string(), format!("{}K", size / 1024), *size == self.snap.context).with_tip(format!("{size} tokens")));
        parts.tools(SIZES, std::iter::once(Tool::words("Context")).chain(sizes).collect());
        let places = PLACES.iter().enumerate().map(|(at, (word, name))| Tool::choice(*word, *name, at == self.snap.place));
        parts.tools(WHERE, std::iter::once(Tool::words("Runs on the")).chain(places).collect());
        parts.list(LOG, Rows::new(Rc::clone(&self.log) as _).empty("What happens to the server stands here."));
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        let Said::Pressed(id) = said else { return };
        self.events.extend(match part {
            STATE if id == "Start" => Some(LocalAiEvent::Start),
            STATE => Some(LocalAiEvent::Stop),
            PROGRAM => Some(LocalAiEvent::ChooseProgram),
            MODEL => Some(LocalAiEvent::ChooseModel),
            SIZES => id.parse().ok().map(LocalAiEvent::Context),
            WHERE => PLACES.iter().position(|(word, _)| *word == id).map(LocalAiEvent::Place),
            _ => None,
        });
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }
}

#[cfg(test)]
mod tests {
    use horizon_core::Rect;
    use horizon_graphics::Font;
    use horizon_ui::Widget as _;

    use super::*;

    fn ctx() -> EventCtx {
        let area = Rect::new(0.0, 0.0, 800.0, 560.0);
        EventCtx::new(area, area, true, true, false, true, Font::default())
    }

    fn window(state: LocalState) -> LocalAiWindow {
        let mut window = LocalAiWindow::new();
        window.show(LocalAiSnapshot { state, context: 8192, port: 8080, ..LocalAiSnapshot::default() });
        window
    }

    fn press(window: &mut LocalAiWindow, part: &'static str, id: &str) -> Vec<LocalAiEvent> {
        window.heard(part, Said::Pressed(id.to_owned()), &mut ctx());
        window.take_events()
    }

    #[test]
    fn the_button_does_what_it_says() {
        let does = |state: LocalState| {
            let mut window = window(state);
            let says = LocalAiPage::says(&window).2;
            says.map(|says| (says, press(&mut window, STATE, says).remove(0)))
        };
        assert_eq!(does(LocalState::Off), Some(("Start", LocalAiEvent::Start)));
        assert_eq!(does(LocalState::Starts), Some(("Stop", LocalAiEvent::Stop)));
        assert_eq!(does(LocalState::Runs { ours: true }), Some(("Stop", LocalAiEvent::Stop)));
        // What Hex didn't start it doesn't end.
        assert_eq!(does(LocalState::Runs { ours: false }), None);
        assert_eq!(does(LocalState::Broken("No model".into())), None);
    }

    #[test]
    fn every_size_and_every_place_can_be_chosen() {
        let mut window = window(LocalState::Off);
        assert!(CONTEXT.windows(2).all(|two| two[1] == two[0] * 2));
        assert_eq!(press(&mut window, SIZES, "32768"), [LocalAiEvent::Context(32_768)]);
        for (at, (word, _)) in PLACES.iter().enumerate() {
            assert_eq!(press(&mut window, WHERE, word), [LocalAiEvent::Place(at)]);
        }
        let chosen = |window: &LocalAiWindow, part: &str| window.buttons(part).iter().find(|tool| tool.is_chosen).map(|tool| tool.text.clone());
        window.show(LocalAiSnapshot { context: 4096, place: 3, ..LocalAiSnapshot::default() });
        window.tick(&mut ctx(), 0.0);
        assert_eq!([chosen(&window, SIZES), chosen(&window, WHERE)], [Some("4K".to_owned()), Some("CPU".to_owned())]);
    }
}
