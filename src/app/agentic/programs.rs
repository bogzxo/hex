//! The programs that stay with their chats: starting and ending them, what the person says while they work, their
//! questions, and the way to sign in where nobody is.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::agentic::lasting::{About, Question, Reply, TMP_IS_SHARED};
use crate::agentic::looks;
use crate::app::HexApp;
use crate::app::terminal::ProgramRun;
use crate::tools::launch::ProgramCall;

/// The command that opens a program as it is in the terminal, with the name of its kind behind it.
pub(super) const SIGN_IN: &str = "agentic.sign_in.";
/// How long a program stays without work. The next message starts it again and carries its session on.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// How many programs stay without work.
const MOST_IDLE: usize = 4;

/// Why a command goes back to the agent without a question for the person. On Windows `/tmp` leads out of the chat's own folder.
fn sent_back(command: &str, is_windows: bool) -> Option<&'static str> {
    (is_windows && looks::writes_to_tmp(command)).then_some(TMP_IS_SHARED)
}

impl HexApp {
    /// Starts a turn of `chat`, with the program that stayed or with a new one.
    pub(super) fn agentic_start_turn(&mut self, chat: u64, mut request: TurnRequest) {
        let mut program = self.agentic_state.programs.remove(&chat);
        if program.as_ref().is_none_or(|program| !program.fits(&request)) {
            self.agent_tools_program_ended(chat);
            request.tools = self.agent_tools_access(chat, request.mode);
            request.temp = self.agentic_temp_of(chat);
        }
        let turn = driver::start_turn(request, &mut program, self.tools.debug.waker());
        self.agentic_state.turns.insert(chat, turn);
        if let Some(program) = program {
            self.agentic_state.programs.insert(chat, program);
        }
    }

    /// The person writes to an agent. Its program needs a few seconds until it can listen, most of them for the servers that it
    /// connects to, so it is started now and hears the message as soon as it is sent. Nothing is asked and nothing is said about
    /// it. What stands in the way is said when the message is sent.
    pub(super) fn agentic_start_ahead(&mut self) {
        let view = self.agentic_state.widget.and_then(|id| self.ui.get::<AgenticView>(id));
        if !view.is_some_and(|view| self.agentic_state.shown.take_written(view)) {
            return;
        }
        if self.agentic_state.fleet.selected_chat().is_none() {
            self.agentic_new_chat();
        }
        let Some(chat) = self.agentic_state.fleet.selected_chat() else { return };
        let (id, provider) = (chat.id, chat.provider);
        // An agent in the program of its chat has none that could be started.
        if chat.is_inside() || provider == ProviderKind::Local || self.agentic_state.turns.contains_key(&id) || self.agentic_state.ahead.contains(&id) {
            return;
        }
        let info = self.agentic_state.providers.iter().find(|info| info.kind == provider && info.status.is_ready());
        let Some(program) = info.and_then(|info| info.program.clone()) else { return };
        let Some(folder) = self.primary_root().filter(|folder| self.tools.untrusted_folder_of(folder).is_none()) else { return };
        let next = chat.next_turn("");
        let mut request = TurnRequest {
            provider,
            program: Some(program),
            prompt: String::new(),
            anew: String::new(),
            folder,
            model: chat.model.clone(),
            mode: chat.mode,
            session: next.session,
            tools: None,
            history: Vec::new(),
            local: LocalSetup::default(),
            effort: self.agentic_effort(provider, &chat.model),
            before: None,
            temp: None,
        };
        if self.agentic_state.programs.get(&id).is_some_and(|program| program.fits(&request)) {
            return;
        }
        self.agentic_end_program(id);
        self.agentic_state.ahead.insert(id);
        request.tools = self.agent_tools_access(id, request.mode);
        request.temp = self.agentic_temp_of(id);
        let program = Lasting::ahead(&request, self.tools.debug.waker());
        self.agentic_state.programs.insert(id, program);
    }

    /// Ends the program of a chat, if it has one, and its way to the tools.
    pub(super) fn agentic_end_program(&mut self, chat: u64) {
        self.agentic_state.ahead.remove(&chat);
        if self.agentic_state.programs.remove(&chat).is_some() {
            self.agent_tools_program_ended(chat);
        }
    }

    /// Says something to an agent that is still at work.
    pub(super) fn agentic_say_meanwhile(&mut self, id: u64, text: String) {
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id).filter(|chat| chat.state == ChatState::Stopped) {
            // It goes there as soon as the program has stopped, which takes a moment.
            let many = self.agentic_state.after_stop.entry(id).or_default();
            chat.queued.insert((*many).min(chat.queued.len()), text);
            *many += 1;
            self.agentic_state.dirty = true;
            return;
        }
        let folder = self.primary_root().unwrap_or_else(|| PathBuf::from("."));
        let now = clock_ms();
        let heard = self.agentic_state.fleet.chat(id).is_some_and(|chat| {
            let effort = self.agentic_effort(chat.provider, &chat.model);
            let request = TurnRequest {
                provider: chat.provider,
                program: None,
                prompt: text.clone(),
                anew: text.clone(),
                folder,
                model: chat.model.clone(),
                mode: chat.mode,
                session: None,
                tools: None,
                history: Vec::new(),
                local: LocalSetup::default(),
                effort,
                before: None,
                temp: None,
            };
            self.agentic_state.turns.get(&id).is_some_and(|turn| turn.say(&request))
        });
        if !heard {
            self.agentic_say_in_composer(&text);
            self.set_status("The agent can't receive messages now. Send it after the answer, or stop the agent first.", true);
        } else if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            chat.messages.push(Message::new(Role::User, text, now));
            self.agentic_state.dirty = true;
        }
    }

    /// Once a frame: turns that programs began by themselves, what the chats may do now, and programs that had nothing
    /// to do for long.
    pub(super) fn agentic_look_after_programs(&mut self) {
        let state = &mut self.agentic_state;
        if state.programs.is_empty() {
            return;
        }
        let begun: Vec<(u64, Turn)> = state.programs.iter().filter(|(id, _)| !state.turns.contains_key(id)).filter_map(|(id, program)| Some((*id, driver::began_by_itself(program)?))).collect();
        for (id, turn) in &state.turns {
            if let Some(chat) = state.fleet.chat(*id) {
                turn.mode(chat.mode);
            }
        }
        let offers = state.ahead.iter().filter_map(|id| Some((state.fleet.chat(*id)?.provider, state.programs.get(id)?.offers())));
        let offers: Vec<_> = offers.filter(|(_, offers)| !offers.is_empty()).collect();
        let mut over: Vec<u64> = Vec::new();
        let mut idle: Vec<(Duration, u64)> = Vec::new();
        for (id, program) in &mut state.programs {
            if state.turns.contains_key(id) || begun.iter().any(|(of, _)| of == id) {
                continue;
            }
            let rests = program.rests_for();
            if program.is_over() || rests > IDLE {
                over.push(*id);
            } else {
                idle.push((rests, *id));
            }
        }
        idle.sort_unstable();
        over.extend(idle.into_iter().skip(MOST_IDLE).map(|(_, id)| id));
        for id in over {
            // One that can't begin waits for the message, and isn't tried again with the next letter.
            let is_tried = self.agentic_state.programs.get(&id).is_some_and(Lasting::is_over) && self.agentic_state.ahead.contains(&id);
            self.agentic_end_program(id);
            if is_tried {
                self.agentic_state.ahead.insert(id);
            }
        }
        for (provider, offers) in offers {
            for offer in offers {
                match offer {
                    DriverEvent::Commands(commands) => drop(self.agentic_state.offered.insert(provider, commands)),
                    DriverEvent::Models(models) => drop(self.agentic_state.models.learn(provider, models, Self::agentic_models_file().as_deref())),
                    _ => {}
                }
            }
            self.agentic_state.dirty = true;
        }
        let folder = self.primary_root().unwrap_or_else(|| PathBuf::from("."));
        for (id, turn) in begun {
            let Some(chat) = self.agentic_state.fleet.chat_mut(id) else { continue };
            chat.state = ChatState::Working;
            chat.turn_began_ms = Some(clock_ms());
            self.agentic_follow_turn(id, &folder, "The agent continued on its own");
            self.agentic_state.turns.insert(id, turn);
            self.agentic_state.dirty = true;
        }
    }

    // -- questions -----------------------------------------------------------------------

    /// The program of `chat` waits for the person, for itself or for `by`, one of its agents. What the chat may do anyway, and what
    /// was allowed in it or to that agent before, needs no card.
    pub(super) fn agentic_program_asks(&mut self, chat: u64, by: u64, question: Question) {
        let Some(mode) = self.agentic_state.fleet.chat(chat).map(|chat| chat.mode) else { return };
        if let About::Command(command) = &question.about
            && let Some(why) = sent_back(command, cfg!(windows))
        {
            return self.agentic_answer_program(chat, by, &question, &Reply::Because(why.to_owned()), false);
        }
        let in_chat = question.about == About::Files && self.agentic_state.fleet.line_of(by).iter().any(|above| self.agentic_state.allowed.get(above).is_some_and(|allowed| allowed.contains(&question.about)));
        // One that only reads in a trusted project is no question, also for a chat that only plans.
        let looks = |command: &str| self.tools.is_workspace_trusted() && self.primary_root().is_some_and(|folder| looks::only_looks(command, &folder));
        let known = in_chat || matches!(&question.about, About::Command(command) if looks(command));
        // A chat that only plans runs nothing else, whatever holds for the others.
        let known = known || mode != PermissionMode::Plan && matches!(&question.about, About::Command(command) if self.agentic_may_run(command));
        let free = mode == PermissionMode::Bypass && !matches!(question.about, About::Choice(_) | About::Begin);
        if known || free {
            self.agentic_answer_program(chat, by, &question, &Reply::Yes, false);
        } else {
            self.agent_tools_ask_for(chat, by, question);
        }
    }

    /// Hands the person's answer on. With `keeps` it also holds for everything of that kind that `by` wants, a chat with its agents
    /// or only one of them.
    pub(crate) fn agentic_answer_program(&mut self, chat: u64, by: u64, question: &Question, reply: &Reply, keeps: bool) {
        if keeps {
            self.agentic_state.allowed.entry(by).or_default().push(question.about.clone());
        }
        if question.about == About::Begin && *reply == Reply::Yes
            && let Some(chat) = self.agentic_state.fleet.chat_mut(chat)
        {
            chat.mode = PermissionMode::Auto;
            self.agentic_state.dirty = true;
        }
        if let Some(turn) = self.agentic_state.turns.get(&chat) {
            turn.answer(question.number, reply);
        }
    }

    // -- signing in ----------------------------------------------------------------------

    /// Says that nobody is signed in there, with a button that opens the program itself.
    pub(super) fn agentic_offer_sign_in(&mut self, kind: ProviderKind) {
        let open = AppAction::RunCommand(format!("{SIGN_IN}{}", kind.id()));
        self.shell_ask(NoticeSeverity::Warning, kind.not_signed_in(), vec![NoticeAction::new("Open in Terminal", open)], None);
    }

    /// Opens the program as it is, without a word from Hex. It asks its own first questions and shows its own terms, and
    /// the person answers them there.
    pub(super) fn agentic_open_program(&mut self, kind: ProviderKind) {
        let program = self.agentic_state.providers.iter().find(|info| info.kind == kind).and_then(|info| info.program.clone());
        let Some(program) = program else {
            self.set_status(kind.not_installed(), true);
            return;
        };
        let folder = self.primary_root().unwrap_or_else(|| PathBuf::from("."));
        let run = program_as_it_is(&program);
        self.terminal_run_program(kind.title().to_owned(), run, folder, &format!("agent-{}", kind.id()), true);
        self.terminal_reveal();
    }
}

/// The program with no arguments and no environment of Hex.
pub(super) fn program_as_it_is(program: &Path) -> ProgramRun {
    ProgramRun { call: ProgramCall { program: program.to_string_lossy().into_owned(), arguments: Vec::new() }, environment: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_windows_a_command_that_writes_to_tmp_goes_back_with_the_place_to_take_instead() {
        let why = sent_back("mkdir /tmp/build && cd /tmp/build", true).expect("it goes back");
        assert!(why.contains("use $TEMP") && !why.contains("person"), "{why}");
        assert_eq!(sent_back("mkdir $TEMP/build", true), None);
    }

    #[test]
    fn reading_in_tmp_follows_the_rule_for_all_places_outside_of_the_project() {
        assert_eq!(sent_back("cat /tmp/log.txt", true), None);
        assert!(!looks::only_looks("cat /tmp/log.txt", Path::new("/work/game")), "the person is asked");
    }

    #[test]
    fn elsewhere_tmp_is_a_place_as_any_other() {
        assert_eq!(sent_back("mkdir /tmp/build", false), None);
        assert!(!looks::only_looks("mkdir /tmp/build", Path::new("/work/game")), "the person is asked");
    }
}
