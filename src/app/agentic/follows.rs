//! The image of the scene that an agent works on, above what it has changed. Hex makes a new one itself a moment after the
//! agent has changed something, so that the person sees what it does without asking for it.

use std::time::Instant;

use super::*;
use crate::agentic::model::{EntityChange, How};
use crate::agentic::steps::{LookFrom, Shot};
use crate::agentic::view::ViewPreview;
use crate::app::HexApp;
use crate::trust_record::{Kind, Record};

const NOT_FOLLOWED: Kind = Kind {
    word: "scenes_not_followed",
    about: "// The folders in which Hex makes no screenshots by itself of what agents change in a scene.\n",
};

/// How long nothing may change before Hex looks. Agents often change several things right after each other.
const SETTLES: Duration = Duration::from_millis(1500);

/// An image and from where it was made.
type Made = (Shot, LookFrom);

/// What a chat did to its scenes, to notice when it does more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Work {
    pub(super) changes: usize,
    pub(super) scene: String,
    /// The entity that was changed last.
    pub(super) entity: Option<String>,
}

/// A screenshot that is being made for a chat.
struct Taking {
    chat: u64,
    answer: Receiver<Option<Made>>,
}

#[derive(Default)]
pub(super) struct Follows {
    /// The projects in which the person has switched it off.
    not_here: Option<Record>,
    chat: Option<u64>,
    /// What is known of the chat: its work, and the newest screenshot that the agent made itself.
    known: (Option<Work>, Option<PathBuf>),
    /// Since when there is something new to see.
    waits: Option<Instant>,
    taking: Option<Taking>,
    /// The images that Hex made, by their chats. They go when the agent makes a newer one itself.
    made: HashMap<u64, Made>,
}

impl Follows {
    /// Hears what the selected chat has done until now. What it did before it was selected is old, and nobody has to
    /// start a game for that.
    fn notice(&mut self, chat: Option<u64>, work: Option<Work>, own: Option<PathBuf>, now: Instant) {
        let (is_other, is_shown) = (self.chat != chat, self.known.1 != own);
        if is_other {
            (self.chat, self.waits) = (chat, None);
        } else if is_shown {
            // The agent has just looked itself.
            self.waits = None;
            chat.and_then(|chat| self.made.remove(&chat));
        } else if self.known.0 != work {
            self.waits = work.as_ref().map(|_| now);
        }
        self.known = (work, own);
    }
}

impl HexApp {
    /// Makes an image when it's time, and takes the one that was made.
    pub(super) fn agentic_follow(&mut self, c: &mut SceneContext<'_>) {
        if let Some(Taking { chat, answer }) = &self.agentic_state.follows.taking {
            let (chat, made) = match answer.try_recv() {
                Ok(made) => (*chat, made),
                Err(TryRecvError::Disconnected) => (*chat, None),
                Err(TryRecvError::Empty) => return,
            };
            self.agentic_state.follows.taking = None;
            // A scene that can't be shown is told by the row of the tool that changed it. Here the image before stays.
            if let Some(made) = made {
                self.agentic_state.follows.made.insert(chat, made);
                self.agentic_state.dirty = true;
                c.request_redraw();
            }
        }
        if self.agentic_state.scenes.reading.is_going() {
            // What the chat has done to its scenes is known once they are read.
            return;
        }
        let own = self.agentic_state.fleet.selected_chat().and_then(newest_of).map(|(shot, _)| shot.file.clone());
        let (chat, work) = (self.agentic_state.fleet.selected, self.agentic_state.scenes.last.clone());
        self.agentic_state.follows.notice(chat, work.clone(), own, Instant::now());

        let (Some(since), Some(chat), Some(work)) = (self.agentic_state.follows.waits, chat, work) else { return };
        // To look at a scene its game is started, and that runs scripts.
        if self.agentic_state.side != Side::Changes || !self.tools.is_workspace_trusted() || !self.agentic_follows() {
            self.agentic_state.follows.waits = None;
            return;
        }
        if let Some(rest) = SETTLES.checked_sub(since.elapsed()).filter(|rest| !rest.is_zero()) {
            c.commands.request_redraw_after(rest);
            return;
        }
        self.agentic_state.follows.waits = None;
        let scene = self.agentic_file_path(&work.scene);
        self.agentic_state.follows.taking = self.agent_tools_look_at(chat, &scene, work.entity).map(|answer| Taking { chat, answer });
    }

    /// Whether Hex makes screenshots by itself in the project that is open.
    fn agentic_follows(&mut self) -> bool {
        let Some(root) = self.primary_root() else { return false };
        permits::kept(NOT_FOLLOWED, &mut self.agentic_state.follows.not_here).sum_of(&root.to_string_lossy()).is_none()
    }

    pub(super) fn agentic_switch_following(&mut self) {
        let Some(root) = self.primary_root() else { return };
        let follows = self.agentic_follows();
        let key = root.to_string_lossy().into_owned();
        let record = permits::kept(NOT_FOLLOWED, &mut self.agentic_state.follows.not_here);
        let kept = if follows { permits::give(record, key) } else { record.take_back(&key) };
        if let Err(why) = kept {
            self.set_status(format!("It holds until Hex is closed, because it couldn't be kept: {why}"), true);
        }
        // Whoever switches it on wants to see it now.
        self.agentic_state.follows.waits = Some(Instant::now()).filter(|_| !follows);
        self.agentic_state.dirty = true;
    }

    /// What stands above the changes of the selected chat, if it has anything to do with a scene.
    pub(super) fn agentic_preview(&mut self) -> Option<ViewPreview> {
        let follows = self.agentic_follows();
        let state = &self.agentic_state;
        let chat = state.fleet.selected_chat()?;
        let made = state.follows.made.get(&chat.id).map(|(shot, look)| (shot, look));
        let shot = made.or_else(|| newest_of(chat)).map(|(shot, look)| (shot.clone(), look.clone()));
        (shot.is_some() || state.scenes.last.is_some()).then_some(ViewPreview { shot, follows })
    }
}

/// The newest screenshot of a scene that the agent of a chat made itself.
fn newest_of(chat: &Chat) -> Option<(&Shot, &LookFrom)> {
    chat.messages.iter().rev().find_map(|message| message.step.as_ref()?.seen())
}

/// The path of the entity in which `text` was changed last, where what was put in ends. `found` are those that differ, in
/// their order in the file.
pub(super) fn changed_last(found: &[EntityChange], text: &str, put_in: &str) -> Option<String> {
    let end = text.find(put_in.trim_end()).map(|at| text[..at + put_in.trim_end().len()].matches('\n').count());
    let is_it = |entity: &EntityChange| matches!(entity.how, How::New | How::Changed) && entity.line.is_some_and(|line| end.is_none_or(|end| line <= end));
    let at = found.iter().rposition(is_it)?;
    // Several alike stand in one row, as from one to the last. The first of them is as good as any.
    let name = |entity: &EntityChange| entity.name.split(" to ").next().unwrap_or_default().to_owned();
    let mut path = vec![name(&found[at])];
    let mut depth = found[at].depth;
    for above in found[..at].iter().rev() {
        if above.depth < depth {
            depth = above.depth;
            path.push(name(above));
        }
    }
    path.reverse();
    Some(path.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(changes: usize) -> Option<Work> {
        Some(Work { changes, scene: "scenes/Yard.scene.hor".to_owned(), entity: Some("Gate".to_owned()) })
    }

    #[test]
    fn only_what_is_done_while_the_chat_is_on_show_is_looked_at() {
        let (mut follows, begin) = (Follows::default(), Instant::now());
        follows.notice(Some(1), work(3), None, begin);
        assert_eq!(follows.waits, None, "that was before");
        follows.notice(Some(1), work(4), None, begin);
        assert_eq!(follows.waits, Some(begin));
        let later = begin + Duration::from_secs(1);
        follows.notice(Some(1), work(4), None, later);
        assert_eq!(follows.waits, Some(begin), "nothing new has happened");
        follows.notice(Some(1), work(5), None, later);
        assert_eq!(follows.waits, Some(later), "it waits until the agent has done its changes");
        follows.notice(Some(2), work(1), None, later);
        assert_eq!(follows.waits, None);
    }

    #[test]
    fn an_agent_that_looks_itself_needs_no_second_image() {
        let (mut follows, now) = (Follows::default(), Instant::now());
        let shot = Shot { file: "a.png".into(), size: [960, 540] };
        let look = LookFrom { scene: "Yard".to_owned(), entity: None, from: None, at: None, view: None };
        follows.notice(Some(1), work(1), None, now);
        follows.made.insert(1, (shot, look));
        follows.notice(Some(1), work(2), Some("b.png".into()), now);
        assert!(follows.waits.is_none() && follows.made.is_empty());
        follows.notice(Some(1), work(3), Some("b.png".into()), now);
        assert!(follows.waits.is_some());
    }

    #[test]
    fn the_entity_is_the_one_where_the_change_ends() {
        let entity = |name: &str, depth: usize, how: How, line: usize| EntityChange { name: name.to_owned(), depth, how, says: String::new(), line: Some(line) };
        let text = "scene 3d\nentity Gate {\n    open: true,\n}\nentity Lamps {\n    entity Lamp {}\n    entity Lamp {}\n}\n";
        let found = [entity("Gate", 0, How::Changed, 1), entity("Lamps", 0, How::Same, 4), entity("Lamp to #1", 1, How::New, 5)];
        assert_eq!(changed_last(&found, text, "open: true").as_deref(), Some("Gate"));
        assert_eq!(changed_last(&found, text, "entity Lamp {}\n    entity Lamp {}\n").as_deref(), Some("Lamps/Lamp"));
        // Another change has taken that text out again.
        assert_eq!(changed_last(&found, text, "open: false").as_deref(), Some("Lamps/Lamp"));
        assert_eq!(changed_last(&[], text, "open: true"), None);
    }
}
