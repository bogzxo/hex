//! What lies over the code while a program is looked into: the values beside the lines can be pressed, the card says which
//! statement gave a value what it holds, and the margin has the marks of the tests that ran.

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::Key;
use horizon_syntax::{Highlighter, Language, SyntaxSpan};
use horizon_ui::controls::Tool;
use horizon_ui::look::{Icon, Variant};
use horizon_ui::over_code::{CodeAnswer, CodeAsk, CodeLayer, CodeSign, CodeSpot, OverCode, Statement};
use horizon_ui::theme::Tone;

use crate::settings::keys_shown;
use crate::tools::debug::{DebugManager, WhyOutcome, shown_value};

// The buttons of the card.
const GO: &str = "go";
const EARLIER: &str = "earlier";
const PIN: &str = "pin";

/// Where a value is written beside the code, in the coordinates of the editor's area.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueZone {
    pub rect: Rect,
    pub name: String,
}

/// The mark of a test that ran, in the margin beside its header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestDot {
    /// The middle of the mark, in the coordinates of the editor's area.
    pub at: Vec2,
    pub passed: bool,
}

impl TestDot {
    /// The same as in the Test Explorer, a shape as well as a color for those who don't tell green from red.
    fn sign(self) -> Option<CodeSign> {
        let (name, tone) = if self.passed { ("pass", Tone::Success) } else { ("error", Tone::Danger) };
        Some(CodeSign { at: self.at, icon: Icon::named(name)?, tone })
    }
}

/// What the [`CausalLayer`] asks of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CausalAction {
    Ask(String),
    /// The write before the one shown.
    Earlier,
    /// Go back to the statement that is shown.
    Jump,
    Close,
    Pin(String),
}

/// What is known of the code, over the editor.
pub type CausalLayer = CodeLayer<Evidence>;

/// A layer with nothing in it yet.
pub fn causal_layer(code: Font) -> CausalLayer {
    CodeLayer::of(Evidence::default(), code)
}

/// What a program that is looked into and the tests say about the code on screen.
#[derive(Default)]
pub struct Evidence {
    /// The names of the values beside the code, in the order of their places.
    names: Vec<String>,
    spots: Vec<CodeSpot>,
    signs: Vec<CodeSign>,
    /// The value that the card is about.
    asked_for: String,
    card: Option<CodeAnswer>,
    anchor: Vec2,
    actions: Vec<CausalAction>,
}

impl Evidence {
    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn drain_actions(&mut self) -> Vec<CausalAction> {
        std::mem::take(&mut self.actions)
    }

    /// Takes over the places of the test marks in the margin.
    pub fn set_dots(&mut self, dots: Vec<TestDot>) {
        self.signs = dots.into_iter().filter_map(TestDot::sign).collect();
    }

    /// Takes over the places of the values beside the code.
    pub fn set_zones(&mut self, zones: Vec<ValueZone>) {
        let spot = |zone: ValueZone| {
            let tip = format!("Why does {} have this value?", zone.name);
            (zone.name, CodeSpot { area: zone.rect, tip })
        };
        (self.names, self.spots) = zones.into_iter().map(spot).unzip();
    }

    /// Copies the open question. Call when it changed.
    pub fn sync(&mut self, debug: &DebugManager) {
        self.asked_for = debug.why().map(|why| why.name.clone()).unwrap_or_default();
        self.card = answer_of(debug);
    }
}

/// The words of the card, made once when the answer changes.
fn answer_of(debug: &DebugManager) -> Option<CodeAnswer> {
    let why = debug.why()?;
    let name = &why.name;
    let card = match &why.outcome {
        WhyOutcome::Asking => {
            CodeAnswer { title: format!("Why does {name} have this value?"), reason: "Searching the recording...".to_owned(), ..CodeAnswer::default() }
        }
        WhyOutcome::NotFound(reason) => {
            CodeAnswer { title: format!("No write of {name} found"), reason: reason.clone(), ..CodeAnswer::default() }
        }
        WhyOutcome::Found(write) => {
            let value = shown_value(&write.new_value, None).to_owned();
            let is = if why.depth == 0 { "is" } else { "was" };
            let mut place = format!("line {}", write.line + 1);
            let here = debug.active_location();
            if here.is_none_or(|here| here.path.file_name() != write.path.file_name())
                && let Some(file) = write.path.file_name()
            {
                place = format!("{}, {place}", file.to_string_lossy());
            }
            if let Some(tick) = write.tick {
                place.push_str(&format!(", tick {tick}"));
            }
            let code = if write.statement.is_empty() { name.clone() } else { write.statement.clone() };
            let found = Highlighter::new(Language::Hidl).highlight(&code);
            let spans = found.line(0).map_or_else(Vec::new, <[SyntaxSpan]>::to_vec);
            // What the value was until then.
            let before = shown_value(&write.old_value, None);
            CodeAnswer {
                title: format!("Why {is} {name} {value}?"),
                place,
                statement: Some(Statement { code, spans, value, tip: GO_TIP.to_owned() }),
                foot: if before.is_empty() { String::new() } else { format!("previously {before}") },
                ..CodeAnswer::default()
            }
        }
    };
    Some(with_buttons(card))
}

const GO_TIP: &str = "Go to the time this statement ran";

/// Where nothing wrote the value there is nowhere to go, but its graph can still be drawn.
fn with_buttons(card: CodeAnswer) -> CodeAnswer {
    let why_not = if card.statement.is_none() { "No write in the recorded time" } else { "" };
    let button = |id: &str, text: &str, keys: &str, tip: &str| {
        Tool::new(id, text).with_variant(Variant::Secondary).with_keys(keys_shown(keys)).with_tip(tip)
    };
    let buttons = vec![
        (button(GO, "Go There", "Enter", GO_TIP).off_because(why_not), Some(Key::Enter)),
        (button(EARLIER, "Previous Write", "\u{2190}", "Go to the write before this one").off_because(why_not), Some(Key::Left)),
        (button(PIN, "Pin Graph", "", "Shows the value over time below the code"), None),
    ];
    CodeAnswer { buttons, ..card }
}

impl OverCode for Evidence {
    fn spots(&self) -> &[CodeSpot] {
        &self.spots
    }

    fn signs(&self) -> &[CodeSign] {
        &self.signs
    }

    fn answer(&self) -> Option<&CodeAnswer> {
        self.card.as_ref()
    }

    /// By the value that was pressed.
    fn anchor(&self) -> Vec2 {
        self.anchor
    }

    fn asked(&mut self, what: CodeAsk) {
        let action = match what {
            CodeAsk::Spot(at) => {
                let (Some(name), Some(spot)) = (self.names.get(at), self.spots.get(at)) else { return };
                let is_shown = self.asked_for == *name && self.card.as_ref().is_some_and(|card| card.statement.is_some());
                // Pressing the value that is shown goes one write further back.
                if is_shown {
                    CausalAction::Earlier
                } else {
                    self.anchor = Vec2::new(spot.area.x, spot.area.bottom());
                    CausalAction::Ask(name.clone())
                }
            }
            CodeAsk::Statement => CausalAction::Jump,
            CodeAsk::Close => CausalAction::Close,
            CodeAsk::Button(id) => match id.as_str() {
                GO => CausalAction::Jump,
                EARLIER => CausalAction::Earlier,
                PIN => CausalAction::Pin(self.asked_for.clone()),
                _ => return,
            },
        };
        self.actions.push(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_of_tests_are_icons_of_two_shapes() {
        let [passed, failed] = [true, false].map(|passed| TestDot { at: Vec2::ZERO, passed }.sign().map(|sign| sign.icon));
        assert!(passed.is_some() && failed.is_some() && passed != failed);
    }

    #[test]
    fn a_value_is_asked_for_and_then_goes_back_step_by_step() {
        let mut evidence = Evidence::default();
        let zone = |name: &str, x: f32| ValueZone { rect: Rect::new(x, 20.0, 60.0, 18.0), name: name.to_owned() };
        evidence.set_zones(vec![zone("vy", 100.0), zone("hp", 200.0)]);
        evidence.asked(CodeAsk::Spot(1));
        assert_eq!(evidence.drain_actions(), [CausalAction::Ask("hp".to_owned())]);
        assert_eq!(evidence.anchor(), Vec2::new(200.0, 38.0), "the card opens below it");

        let statement = Statement { code: "hp = 7;".to_owned(), ..Statement::default() };
        evidence.asked_for = "hp".to_owned();
        evidence.card = Some(with_buttons(CodeAnswer { statement: Some(statement), ..CodeAnswer::default() }));
        for what in [CodeAsk::Spot(1), CodeAsk::Spot(0), CodeAsk::Statement, CodeAsk::Close] {
            evidence.asked(what);
        }
        let ask = CausalAction::Ask("vy".to_owned());
        assert_eq!(evidence.drain_actions(), [CausalAction::Earlier, ask, CausalAction::Jump, CausalAction::Close]);
        for id in [GO, EARLIER, PIN] {
            evidence.asked(CodeAsk::Button(id.to_owned()));
        }
        let pin = CausalAction::Pin("hp".to_owned());
        assert_eq!(evidence.drain_actions(), [CausalAction::Jump, CausalAction::Earlier, pin]);
    }

    #[test]
    fn what_nobody_wrote_leads_nowhere_and_can_still_be_drawn() {
        let card = with_buttons(CodeAnswer { reason: "It never changed.".to_owned(), ..CodeAnswer::default() });
        let off: Vec<bool> = card.buttons.iter().map(|(button, _)| button.is_off).collect();
        assert_eq!(off, [true, true, false]);
    }
}
