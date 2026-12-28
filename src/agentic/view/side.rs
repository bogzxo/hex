//! The column beside a chat: what it has changed, its plan, and what Hex saw itself, as pieces for the view.

use std::rc::Rc;

use horizon_ui::chat::{ChatButton, ChatFile, ChatFilePart, ChatPiece, ChatPlanned, ChatPreview, ChatShot, ChatSide, ChatSideEvent};
use horizon_ui::theme::Tone;

use super::{AgenticEvent, ViewSnapshot};
use crate::agentic::changed;
use crate::agentic::mentions::Mention;
use crate::agentic::model::{EntityChange, FileChange, How, PlanState, Side};
use crate::agentic::steps::{LookFrom, Shot};
use crate::words::counted;

/// One thing that Hex saw itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSaw {
    pub good: Option<bool>,
    /// Hex is still looking.
    pub runs: bool,
    pub says: String,
    pub when: String,
}

/// How long a frame takes, before and now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFrames {
    /// What it is, and when each of the two was measured. Below that the passes, and at the end the whole frame.
    pub rows: Vec<(String, [String; 2])>,
    /// The whole frame takes longer than before.
    pub is_slower: bool,
}

/// What the scene looks like that the agent works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewPreview {
    /// The newest image, and from where it was made. Before the first one there is only the switch.
    pub shot: Option<(Shot, LookFrom)>,
    /// Hex makes one itself when the agent has changed the scene.
    pub follows: bool,
}

/// What the column shows. The files are kept, so that a change is compared line by line only once.
#[derive(Default)]
pub(super) struct Beside {
    chat: Option<u64>,
    tab: Side,
    changes: Vec<FileChange>,
    files: Vec<Rc<ChatFile>>,
}

/// Whether two changes put the same into a file. Who made them and in which turn doesn't matter here.
fn is_same(one: &FileChange, other: &FileChange) -> bool {
    one.path == other.path && one.line == other.line && one.old == other.old && one.new == other.new
}

impl Beside {
    pub(super) fn fill(&mut self, view: &mut ChatSide, snap: &ViewSnapshot, changes: &[&FileChange]) {
        self.follow(snap, changes);
        if self.tab != snap.side {
            self.tab = snap.side;
            view.go_to_top();
        }
        let pieces = match snap.side {
            Side::Changes => self.pieces_of_changes(snap),
            Side::Plan => pieces_of_plan(snap),
            // The cards of the agents are in the place of the pieces.
            Side::Agents => Vec::new(),
        };
        view.set(snap.selected_chat, pieces);
    }

    pub(super) const fn files(&self) -> usize {
        self.files.len()
    }

    /// Takes the changes over that are new.
    fn follow(&mut self, snap: &ViewSnapshot, changes: &[&FileChange]) {
        let goes_on = self.chat == snap.selected_chat && self.changes.len() <= changes.len() && self.changes.iter().zip(changes).all(|(kept, now)| is_same(kept, now));
        if !goes_on {
            self.chat = snap.selected_chat;
            self.changes.clear();
            self.files.clear();
        }
        let new = &changes[self.changes.len()..];
        changed::add(&mut self.files, new.iter().copied());
        self.changes.extend(new.iter().map(|change| (*change).clone()));
        for file in &mut self.files {
            let warning = snap.unsure.iter().find(|(path, _)| *path == file.path).map_or("", |(_, says)| says);
            if file.warning != warning {
                warning.clone_into(&mut Rc::make_mut(file).warning);
            }
            let parts: Vec<ChatFilePart> = entities_of(snap, &file.path).iter().map(part_of).collect();
            if file.parts != parts {
                Rc::make_mut(file).parts = parts;
            }
        }
    }

    fn pieces_of_changes(&self, snap: &ViewSnapshot) -> Vec<ChatPiece> {
        let mut pieces = Vec::new();
        pieces.extend(snap.preview.as_ref().map(|preview| ChatPiece::Preview(preview_of(preview, snap.selected_chat))));
        if self.files.is_empty() {
            pieces.push(ChatPiece::Words("Nothing has changed. Files that the agent changes stand here, with what was taken out and what was put in.".to_owned()));
        } else {
            pieces.push(ChatPiece::Answers {
                says: "Your files have them already".to_owned(),
                accept: button("Accept All", "All changes stay, and the list is empty"),
                reject: button("Reject All", "Every file is as it was before the agent"),
            });
            pieces.extend(self.files.iter().cloned().map(ChatPiece::File));
        }
        let times = snap.frames.as_ref().map_or(0, |frames| frames.rows.len());
        if !snap.saw.is_empty() || times > 0 {
            pieces.push(ChatPiece::Head("What Hex saw itself".to_owned()));
        }
        pieces.extend(snap.saw.iter().map(|saw| ChatPiece::Seen { good: saw.good, runs: saw.runs, says: saw.says.clone(), when: saw.when.clone() }));
        for (at, (name, values)) in snap.frames.iter().flat_map(|frames| frames.rows.iter().enumerate()) {
            let is_slower = at + 1 == times && snap.frames.as_ref().is_some_and(|frames| frames.is_slower);
            let tone = if is_slower { Tone::Warning } else { Tone::Neutral };
            pieces.push(ChatPiece::Values { name: name.clone(), values: values.clone(), is_head: at == 0, tone });
        }
        if let Some(is_on) = snap.repairs {
            pieces.push(ChatPiece::Head("When the game stops".to_owned()));
            pieces.push(ChatPiece::Switch { says: "Repair it by itself".to_owned(), is_on });
            pieces.push(ChatPiece::Words("In this project, at most three tries for each crash. Off means that Hex asks first.".to_owned()));
        }
        pieces
    }
}

fn button(name: &str, tip: &str) -> ChatButton {
    ChatButton { name: name.to_owned(), tip: tip.to_owned() }
}

/// The entities that differ in a scene or prefab. Other files have none.
fn entities_of<'a>(snap: &'a ViewSnapshot, path: &str) -> &'a [EntityChange] {
    snap.scenes.iter().find(|(scene, _)| scene == path).map(|(_, entities)| entities.as_slice()).unwrap_or_default()
}

fn part_of(entity: &EntityChange) -> ChatFilePart {
    let how = match entity.how {
        How::Same => Tone::Neutral,
        How::New => Tone::Success,
        How::Changed => Tone::Accent,
        How::Gone => Tone::Danger,
    };
    ChatFilePart { name: entity.name.clone(), says: entity.says.clone(), depth: entity.depth, how, is_there: entity.line.is_some() }
}

fn preview_of(preview: &ViewPreview, chat: Option<u64>) -> ChatPreview {
    ChatPreview {
        shot: preview.shot.as_ref().map(|(shot, _)| ChatShot { file: shot.file.clone(), size: shot.size }),
        of: chat.unwrap_or_default(),
        switch: button("Follow the agent", "When the agent has changed a scene, Hex makes a screenshot of it"),
        is_on: preview.follows,
        button: button("Open in Engine", "Look at the scene from here"),
        about: preview.shot.as_ref().and_then(|(_, look)| look.entity.clone()).unwrap_or_default(),
    }
}

fn pieces_of_plan(snap: &ViewSnapshot) -> Vec<ChatPiece> {
    if snap.plan.is_empty() {
        return vec![ChatPiece::Words("No plan yet. When the agent makes one, its steps stand here and are ticked off as it goes.".to_owned())];
    }
    let steps = snap.plan.iter().map(|item| {
        let how = match item.state {
            PlanState::Pending => ChatPlanned::Later,
            PlanState::Active => ChatPlanned::Now,
            PlanState::Done => ChatPlanned::Done,
        };
        ChatPiece::Planned { says: item.text.clone(), how }
    });
    steps.collect()
}

/// The tabs above the column, each with how much is in it.
pub(super) fn tabs(snap: &ViewSnapshot, files: usize) -> Vec<ChatButton> {
    let done = snap.plan.iter().filter(|item| item.state == PlanState::Done).count();
    let unless = |is_empty: bool, says: String| if is_empty { String::new() } else { says };
    let count = |tab: Side| match tab {
        Side::Changes => unless(files == 0, counted(files, "file")),
        Side::Plan => unless(snap.plan.is_empty(), format!("{done} of {}", snap.plan.len())),
        Side::Agents => unless(snap.work.many == 0, snap.work.many.to_string()),
    };
    Side::ALL.map(|tab| button(tab.name(), &count(tab))).to_vec()
}

/// What the person wants with a piece.
pub(super) fn wants(pieces: &[ChatPiece], snap: &ViewSnapshot, event: ChatSideEvent) -> Option<AgenticEvent> {
    let path = |at: usize| match pieces.get(at) {
        Some(ChatPiece::File(file)) => Some(file.path.clone()),
        _ => None,
    };
    match event {
        ChatSideEvent::AcceptAll => Some(AgenticEvent::AcceptAll),
        ChatSideEvent::RejectAll => Some(AgenticEvent::RejectAll),
        ChatSideEvent::OpenFile(at) => path(at).map(AgenticEvent::OpenFile),
        ChatSideEvent::Accept(at) => path(at).map(AgenticEvent::AcceptChange),
        ChatSideEvent::Reject(at) => path(at).map(AgenticEvent::RejectChange),
        ChatSideEvent::OpenPart(at, part) => {
            let path = path(at)?;
            let entity = entities_of(snap, &path).get(part)?;
            Some(AgenticEvent::OpenNamed(Mention { name: entity.name.clone(), line: Some(entity.line?), path, is_entity: true }))
        }
        ChatSideEvent::Switch(at) => Some(if matches!(pieces.get(at)?, ChatPiece::Preview(_)) { AgenticEvent::Follow } else { AgenticEvent::Repairs }),
        ChatSideEvent::Button(_) => snap.preview.as_ref()?.shot.as_ref().map(|(_, look)| AgenticEvent::LookFrom(look.clone())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::model::PlanItem;

    fn change(path: &str, old: &str, new: &str) -> FileChange {
        FileChange { path: path.into(), old: old.into(), new: new.into(), ..FileChange::default() }
    }

    fn fill(beside: &mut Beside, view: &mut ChatSide, snap: &ViewSnapshot, changes: &[FileChange]) {
        beside.fill(view, snap, &changes.iter().collect::<Vec<_>>());
    }

    fn file(view: &ChatSide, at: usize) -> Rc<ChatFile> {
        let mut files = view.pieces().iter().filter_map(|piece| if let ChatPiece::File(file) = piece { Some(file.clone()) } else { None });
        files.nth(at).expect("a file")
    }

    #[test]
    fn a_new_change_leaves_the_other_files_as_they_are() {
        let mut changes = vec![change("a.hor", "one\n", "two\n"), change("b.hor", "", "new\n")];
        let snap = ViewSnapshot { selected_chat: Some(1), ..ViewSnapshot::default() };
        let (mut beside, mut view) = (Beside::default(), ChatSide::new());
        fill(&mut beside, &mut view, &snap, &changes);
        let before = [file(&view, 0), file(&view, 1)];
        changes.push(change("b.hor", "", "more\n"));
        // The turn is over, which every change learns.
        changes.iter_mut().for_each(|change| change.turn = Some(3));
        fill(&mut beside, &mut view, &snap, &changes);
        assert!(Rc::ptr_eq(&before[0], &file(&view, 0)));
        assert_eq!((file(&view, 1).added, before[1].added, beside.files()), (2, 1, 2));
        // One that was taken back isn't there any more.
        fill(&mut beside, &mut view, &snap, &changes[1..]);
        assert_eq!((beside.files(), file(&view, 0).path.as_str()), (1, "b.hor"));
        fill(&mut beside, &mut view, &snap, &[]);
        assert!(matches!(view.pieces(), [ChatPiece::Words(_)]));
    }

    #[test]
    fn a_scene_has_its_entities_and_each_opens_where_it_stands() {
        let entity = |name: &str, how, line| EntityChange { name: name.into(), depth: 0, how, says: String::new(), line };
        let scenes = vec![("yard.scene.hor".to_owned(), vec![entity("Gate", How::Changed, Some(4)), entity("Wall", How::Gone, None)])];
        let unsure = vec![("yard.scene.hor".to_owned(), "Somebody else wrote here too".to_owned())];
        let snap = ViewSnapshot { scenes, unsure, repairs: Some(false), ..ViewSnapshot::default() };
        let (mut beside, mut view) = (Beside::default(), ChatSide::new());
        fill(&mut beside, &mut view, &snap, &[change("yard.scene.hor", "a\n", "b\n")]);
        let scene = file(&view, 0);
        assert_eq!((scene.warning.as_str(), scene.parts.iter().map(|part| (part.how, part.is_there)).collect::<Vec<_>>()), ("Somebody else wrote here too", vec![(Tone::Accent, true), (Tone::Danger, false)]));
        let wants = |event| wants(view.pieces(), &snap, event);
        assert_eq!(wants(ChatSideEvent::OpenPart(1, 0)), Some(AgenticEvent::OpenNamed(Mention { name: "Gate".into(), path: "yard.scene.hor".into(), line: Some(4), is_entity: true })));
        assert_eq!(wants(ChatSideEvent::OpenPart(1, 1)), None);
        assert_eq!(wants(ChatSideEvent::Reject(1)), Some(AgenticEvent::RejectChange("yard.scene.hor".into())));
        let switch = view.pieces().iter().position(|piece| matches!(piece, ChatPiece::Switch { .. })).expect("the switch");
        assert_eq!(wants(ChatSideEvent::Switch(switch)), Some(AgenticEvent::Repairs));
    }

    #[test]
    fn the_tabs_say_how_much_is_in_them() {
        let step = |state| PlanItem { text: "Step".into(), state };
        let mut snap = ViewSnapshot { side: Side::Plan, plan: vec![step(PlanState::Done), step(PlanState::Active)], ..ViewSnapshot::default() };
        snap.work.many = 3;
        let says: Vec<String> = tabs(&snap, 1).into_iter().map(|tab| format!("{} {}", tab.name, tab.tip)).collect();
        assert_eq!(says, ["Changes 1 file", "Plan 1 of 2", "Agents 3"]);
        let (mut beside, mut view) = (Beside::default(), ChatSide::new());
        fill(&mut beside, &mut view, &snap, &[]);
        assert!(matches!(view.pieces(), [ChatPiece::Planned { how: ChatPlanned::Done, .. }, ChatPiece::Planned { how: ChatPlanned::Now, .. }]));
    }
}
