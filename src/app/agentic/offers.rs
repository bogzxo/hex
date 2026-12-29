//! The models of a program for the menu of a chat. A program says them itself, so it is asked as soon as the person has chosen it or
//! opens the menu, and not only when a message is sent. It is started as for a chat, in an empty folder of Hex, hears its first
//! request and nothing else, and is ended once it has answered.

use std::time::Instant;

use super::*;
use crate::agentic::picker::Trouble;
use crate::app::HexApp;

/// How long a program has to say its models.
const TO_ANSWER: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// A list that was said longer ago is asked for again.
const FRESH: Duration = Duration::from_secs(60 * 60);
/// Characters of a program's own words that fit into the menu.
const MOST_OF_WHY: usize = 80;

/// How far a program is with its models.
pub(super) enum Asked {
    Waits { program: Lasting, since: Instant },
    Said(Instant),
    /// Why there are none, in one sentence.
    Failed(String),
}

/// Why a program that has ended didn't say its models.
fn why_not(kind: ProviderKind, said: Option<DriverEvent>) -> String {
    let title = kind.title();
    match said {
        // It gives the same answer when it can't ask its service whether the sign-in still counts.
        Some(DriverEvent::SignedOut) if kind == ProviderKind::Antigravity => format!("{title}: not signed in, or no network"),
        Some(DriverEvent::SignedOut) => format!("Not signed in to {title}"),
        Some(DriverEvent::Failed(why)) => {
            let line = why.lines().next().unwrap_or_default();
            let short: String = line.chars().take(MOST_OF_WHY).collect();
            if short.len() < line.len() { format!("{short}\u{2026}") } else { short }
        }
        _ => format!("{title} ended without an answer"),
    }
}

impl HexApp {
    /// Asks a program for its models, unless it is being asked or has said them not long ago. After a failure only `again` asks it
    /// once more. Nobody is signed in by this, and nothing is sent that a model would answer.
    pub(super) fn agentic_ask_models(&mut self, kind: ProviderKind, again: bool) {
        let is_known = match self.agentic_state.asked.get(&kind) {
            Some(Asked::Waits { .. }) => true,
            Some(Asked::Said(when)) => when.elapsed() < FRESH,
            Some(Asked::Failed(_)) => !again,
            None => false,
        };
        if is_known || kind == ProviderKind::Local {
            return;
        }
        let info = self.agentic_state.providers.iter().find(|info| info.kind == kind && info.status.is_ready());
        let Some(program) = info.and_then(|info| info.program.clone()) else { return };
        // Not the folder of the project: it may not be trusted yet, and what is set there for the program isn't needed.
        let Some(folder) = crate::app::session::rust_hex_data_dir().map(|data| data.join("agents").join("models")) else { return };
        let asked = match std::fs::create_dir_all(&folder) {
            Ok(()) => {
                let request = TurnRequest {
                    provider: kind,
                    program: Some(program),
                    prompt: String::new(),
                    anew: String::new(),
                    folder,
                    model: String::new(),
                    mode: PermissionMode::Plan,
                    session: None,
                    tools: None,
                    history: Vec::new(),
                    local: LocalSetup::default(),
                    effort: String::new(),
                    before: None,
                    temp: None,
                };
                Asked::Waits { program: Lasting::for_models(&request, self.tools.debug.waker()), since: Instant::now() }
            }
            Err(why) => Asked::Failed(format!("Can't create the folder for {}: {why}", kind.title())),
        };
        self.agentic_state.asked.insert(kind, asked);
        self.agentic_state.dirty = true;
    }

    /// Once a frame: what the programs that were asked have said. Gives when to look again if one of them is still silent.
    pub(super) fn agentic_poll_models(&mut self) -> Option<Duration> {
        let mut rest: Option<Duration> = None;
        let mut heard = Vec::new();
        for (kind, asked) in &mut self.agentic_state.asked {
            let Asked::Waits { program, since } = asked else { continue };
            // Whether it is over is asked first, so that nothing it said before is missed.
            let is_over = program.is_over();
            let offers = program.offers();
            if offers.iter().any(|offer| matches!(offer, DriverEvent::Models(_))) {
                heard.push((*kind, offers, Asked::Said(Instant::now())));
            } else if is_over {
                heard.push((*kind, offers, Asked::Failed(why_not(*kind, program.why_over()))));
            } else if let Some(left) = TO_ANSWER.checked_sub(since.elapsed()).filter(|left| !left.is_zero()) {
                rest = Some(rest.map_or(left, |rest| rest.min(left)));
            } else {
                heard.push((*kind, offers, Asked::Failed(format!("{}: no answer within {} seconds", kind.title(), TO_ANSWER.as_secs()))));
            }
        }
        for (kind, offers, now) in heard {
            self.agentic_hears_offers(kind, offers);
            // The program ends with what was there before.
            self.agentic_state.asked.insert(kind, now);
            self.agentic_state.dirty = true;
        }
        rest
    }

    /// Ends the programs that are still being asked. Each gets a moment for that, and Hex waits for it if it is closed right after.
    pub(super) fn agentic_end_asked(&mut self) {
        for (_, asked) in self.agentic_state.asked.drain() {
            if matches!(asked, Asked::Waits { .. }) {
                self.farewell.run("hex-close-agent", move || drop(asked));
            }
        }
    }

    /// Keeps the models and the commands that a program named.
    pub(super) fn agentic_hears_offers(&mut self, kind: ProviderKind, offers: Vec<DriverEvent>) {
        for offer in offers {
            match offer {
                DriverEvent::Commands(commands) => drop(self.agentic_state.offered.insert(kind, commands)),
                DriverEvent::Models(models) => self.agentic_learn_models(kind, models),
                _ => {}
            }
            self.agentic_state.dirty = true;
        }
    }

    /// A program said its models, in a chat or because it was asked.
    pub(super) fn agentic_learn_models(&mut self, kind: ProviderKind, models: Vec<Model>) {
        let state = &mut self.agentic_state;
        state.dirty |= state.models.learn(kind, models, Self::agentic_models_file().as_deref());
        if !matches!(state.asked.get(&kind), Some(Asked::Waits { .. })) {
            state.asked.insert(kind, Asked::Said(Instant::now()));
        }
    }

    /// What the list says about the models of a program besides their names. Those that are there are renewed without a word.
    pub(super) fn agentic_models_trouble(&self, kind: ProviderKind) -> Option<Trouble> {
        match self.agentic_state.asked.get(&kind)? {
            Asked::Waits { .. } => (!self.agentic_state.models.has(kind)).then_some(Trouble::Loading),
            Asked::Said(_) => None,
            Asked::Failed(why) => Some(Trouble::Failed(why.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LaunchOptions;
    use crate::agentic::lasting::tests::StandIn;

    /// Hex with a stand-in for Claude Code, and a chat with it.
    fn hex(stand_in: &StandIn) -> HexApp {
        let mut app = HexApp::new(LaunchOptions::default());
        let kind = ProviderKind::ClaudeCode;
        app.agentic_state.looked = true;
        app.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, program: Some(stand_in.program.clone()), ..ProviderInfo::checking(kind) }];
        let chat = app.agentic_state.fleet.new_chat(kind, 1);
        app.agentic_state.fleet.selected = Some(chat);
        app
    }

    fn until_said(app: &mut HexApp) {
        let until = Instant::now() + Duration::from_secs(30);
        while app.agentic_poll_models().is_some() {
            assert!(Instant::now() < until, "the program neither answers nor fails");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens the list of models, as often as somebody likes.
    fn opens(app: &mut HexApp) {
        app.agentic_open_models(None);
    }

    fn names(app: &HexApp) -> Vec<String> {
        app.agentic_state.models.of(ProviderKind::ClaudeCode).iter().map(|model| model.name.clone()).collect()
    }

    #[test]
    fn a_program_says_its_models_before_anything_is_sent() {
        let stand_in = StandIn::new("models", "models", true);
        let mut app = hex(&stand_in);
        assert!(names(&app).is_empty());
        opens(&mut app);
        assert_eq!(app.agentic_models_trouble(ProviderKind::ClaudeCode), Some(Trouble::Loading));
        opens(&mut app);
        until_said(&mut app);
        assert_eq!((names(&app), app.agentic_models_trouble(ProviderKind::ClaudeCode)), (vec!["One".to_owned(), "Two".to_owned()], None));
        assert!(app.agentic_state.programs.is_empty() && app.agentic_state.turns.is_empty(), "no chat has a program for it");
        // It is asked once for all of this, and hears no message.
        opens(&mut app);
        app.agentic_handle_event(AgenticEvent::PickProvider(ProviderKind::ClaudeCode));
        let starts = stand_in.starts();
        assert!(starts.len() == 2 && starts[0].starts_with("[auth status]"), "{starts:?}");
        assert_eq!(stand_in.heard(), ["initialize"]);
    }

    #[test]
    fn why_there_are_no_models_is_said_and_it_is_only_tried_again_when_the_person_wants_it() {
        for (name, does, signed_in, says) in [
            ("models-nobody", "models", false, "Not signed in to Claude Code"),
            ("models-silent", "silent", true, "Claude Code: no answer within 3 seconds"),
            ("models-ends", "ends", true, "Claude Code ended with exit code 7: out of memory"),
        ] {
            let stand_in = StandIn::new(name, does, signed_in);
            let mut app = hex(&stand_in);
            opens(&mut app);
            until_said(&mut app);
            let failed = Some(Trouble::Failed(says.to_owned()));
            assert_eq!(app.agentic_models_trouble(ProviderKind::ClaudeCode), failed, "{name}");
            let starts = stand_in.starts().len();
            opens(&mut app);
            assert_eq!((stand_in.starts().len(), app.agentic_models_trouble(ProviderKind::ClaudeCode)), (starts, failed), "{name}");
            app.agentic_ask_models(ProviderKind::ClaudeCode, true);
            assert_eq!(app.agentic_models_trouble(ProviderKind::ClaudeCode), Some(Trouble::Loading), "{name}");
        }
    }

    #[test]
    fn a_kept_list_stays_while_it_is_renewed_and_when_that_fails() {
        let stand_in = StandIn::new("models-kept", "models", false);
        let mut app = hex(&stand_in);
        let kept = vec![Model { value: "old".into(), name: "Old".into(), ..Model::default() }];
        app.agentic_state.models.learn(ProviderKind::ClaudeCode, kept, None);
        opens(&mut app);
        assert_eq!((names(&app), app.agentic_models_trouble(ProviderKind::ClaudeCode)), (vec!["Old".to_owned()], None));
        until_said(&mut app);
        assert_eq!(names(&app), ["Old"]);
        assert_eq!(app.agentic_models_trouble(ProviderKind::ClaudeCode), Some(Trouble::Failed("Not signed in to Claude Code".to_owned())));
    }
}
