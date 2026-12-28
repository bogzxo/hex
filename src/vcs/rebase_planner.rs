//! What becomes of the commits that aren't pushed yet, one line for each, before git rebases them.

use std::rc::Rc;

use horizon_input::{Key, Modifiers};
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineSource, LineTool, ListLine, Taken};
use horizon_ui::look::{Icon, Ink, Variant};
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use super::rebase::{RebaseAction, RebaseCommit, RebasePlan};
use crate::words::counted;

/// The planner, which stands over the window.
pub type RebaseView = View<RebasePlanner>;

/// What the planner says when it is over.
pub const RUN: &str = "rebase:run";
pub const CANCEL: &str = "rebase:cancel";

const HEAD: &str = "head";
const ABOUT: &str = "about";
const COMMITS: &str = "commits";
const MESSAGE: &str = "message";
const WRONG: &str = "wrong";
const BUTTONS: &str = "buttons";

/// The icons at the end of a line, in their order.
const TOOLS: [(Icon, &str); 3] = [(Icon::MORE, "What Becomes of It"), (Icon::ARROW_UP, "Move Up"), (Icon::ARROW_DOWN, "Move Down")];

/// The commits as they are applied, the oldest first.
struct Lines(Vec<RebaseCommit>);

impl LineSource for Lines {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn line(&self, at: usize) -> ListLine {
        let Some(commit) = self.0.get(at) else { return ListLine::default() };
        ListLine {
            labels: vec![(commit.action.keyword().to_owned(), Ink::Tone(tone_of(commit.action)))],
            name: commit.message.clone().unwrap_or_else(|| commit.subject.clone()),
            says: vec![(commit.short_oid.clone(), Tone::Neutral)],
            is_quiet: commit.action == RebaseAction::Drop,
            tools: TOOLS.into_iter().map(|(icon, tip)| LineTool::new(icon, tip)).collect(),
            ..ListLine::default()
        }
    }
}

const fn tone_of(action: RebaseAction) -> Tone {
    match action {
        RebaseAction::Pick => Tone::Success,
        RebaseAction::Reword => Tone::Info,
        RebaseAction::Squash => Tone::Accent,
        RebaseAction::Fixup => Tone::Warning,
        RebaseAction::Drop => Tone::Danger,
    }
}

/// What an entry of the menu says. The letters in front are the keys, which are those of git's own list.
const fn entry_of(action: RebaseAction) -> (&'static str, &'static str) {
    match action {
        RebaseAction::Pick => ("P", "Pick, It Stays as It Is"),
        RebaseAction::Reword => ("R", "Reword, With Another Message"),
        RebaseAction::Squash => ("S", "Squash, Into the One Above"),
        RebaseAction::Fixup => ("F", "Fixup, the Same Without Its Message"),
        RebaseAction::Drop => ("D", "Drop, Its Changes Are Lost"),
    }
}

/// The plan and the line that is chosen in it.
#[derive(Default)]
pub struct RebasePlanner {
    plan: RebasePlan,
    chosen: Option<usize>,
    asks: Asks,
}

impl RebasePlanner {
    #[must_use]
    pub fn new(plan: RebasePlan) -> Self {
        let mut planner = Self::default();
        planner.set_plan(plan);
        planner
    }

    pub fn set_plan(&mut self, plan: RebasePlan) {
        self.chosen = (!plan.commits.is_empty()).then_some(0);
        self.plan = plan;
        self.asks.keyboard(COMMITS);
        self.asks.top(COMMITS);
    }

    #[must_use]
    pub const fn plan(&self) -> &RebasePlan {
        &self.plan
    }

    fn set_action(&mut self, at: usize, action: RebaseAction) {
        let Some(commit) = self.plan.commits.get_mut(at) else { return };
        commit.action = action;
        // It begins with the message that it has.
        commit.message = (action == RebaseAction::Reword).then(|| commit.subject.clone());
        self.chosen = Some(at);
        if action == RebaseAction::Reword {
            self.asks.keyboard(MESSAGE);
        }
    }

    /// Moves a commit by one line, which stays chosen.
    fn shift(&mut self, at: usize, is_up: bool) {
        let to = if is_up { at.checked_sub(1) } else { Some(at + 1).filter(|to| *to < self.plan.commits.len()) };
        if let Some(to) = to {
            self.plan.commits.swap(at, to);
            self.chosen = Some(to);
            self.asks.reveal(COMMITS);
        }
    }

    fn run(&self, ctx: &mut EventCtx) {
        if self.plan.why_not().is_none() {
            ctx.emit(Action::Custom(RUN.to_owned()));
        }
    }
}

impl ViewModel for RebasePlanner {
    type Pick = (usize, RebaseAction);

    fn build(&self, parts: &mut Parts) {
        parts.stands_over_the_rest();
        let close = Tool::new(CANCEL, "").with_icon(Some(Icon::CLOSE)).with_tip("Cancel");
        parts.head(HEAD, "Interactive Rebase", vec![close]);
        let commits = &self.plan.commits;
        let base = self.plan.base.as_ref().map_or_else(|| "from the first one of all".to_owned(), |base| format!("after {base}"));
        let about = format!("{} {base}, the oldest first", counted(commits.len(), "commit"));
        parts.words(ABOUT, about, Tone::Neutral);
        parts.list(COMMITS, Rows::new(Rc::new(Lines(commits.clone()))).chosen(self.chosen));
        if let Some(message) = self.chosen.and_then(|at| commits.get(at)?.message.as_deref()) {
            parts.field(MESSAGE, Field { label: "Message", is_wrong: message.trim().is_empty(), ..Field::new(message) });
        }
        let why_not = self.plan.why_not();
        if let Some(why) = why_not {
            parts.words(WRONG, why, Tone::Warning);
        }
        let run = Tool::new(RUN, "Rebase").with_variant(Variant::Primary).off_because(why_not.unwrap_or_default());
        parts.actions(BUTTONS, vec![run, Tool::new(CANCEL, "Cancel").with_variant(Variant::Secondary)]);
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match (part, said) {
            (HEAD | BUTTONS, Said::Pressed(id)) if id == RUN => self.run(ctx),
            (HEAD | BUTTONS, Said::Pressed(_)) => ctx.emit(Action::Custom(CANCEL.to_owned())),
            (COMMITS, Said::Chose(at)) => self.chosen = at,
            (COMMITS, Said::Took(at, Taken::Twice | Taken::Entered)) => self.asks.menu(COMMITS, at),
            (COMMITS, Said::Took(at, _)) => self.chosen = Some(at),
            (COMMITS, Said::Tool(at, 0)) => {
                self.chosen = Some(at);
                self.asks.menu(COMMITS, at);
            }
            (COMMITS, Said::Tool(at, which)) => self.shift(at, which == 1),
            (MESSAGE, Said::Typed(text)) => {
                if let Some(commit) = self.chosen.and_then(|at| self.plan.commits.get_mut(at)) {
                    commit.message = Some(text);
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        let is_plain = !mods.primary() && !mods.alt && !mods.shift;
        let is_enter = matches!(key, Key::Enter | Key::KeypadEnter);
        match (spot, key) {
            (_, Key::Escape) if is_plain => ctx.emit(Action::Custom(CANCEL.to_owned())),
            _ if is_enter && mods.primary() => self.run(ctx),
            (Spot::Field(MESSAGE), _) if is_enter => self.asks.keyboard(COMMITS),
            (Spot::List(_), Key::Up | Key::Down) if mods.alt => {
                if let Some(at) = self.chosen {
                    self.shift(at, key == Key::Up);
                }
            }
            (Spot::List(_), _) if is_plain => {
                let action = match key {
                    Key::P => RebaseAction::Pick,
                    Key::R => RebaseAction::Reword,
                    Key::S => RebaseAction::Squash,
                    Key::F => RebaseAction::Fixup,
                    Key::D | Key::Delete => RebaseAction::Drop,
                    _ => return false,
                };
                if let Some(at) = self.chosen {
                    self.set_action(at, action);
                }
            }
            _ => return false,
        }
        true
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Self::Pick> {
        let mut menu = MenuEntries::new();
        let Some((at, commit)) = at.filter(|_| part == COMMITS).and_then(|at| Some((at, self.plan.commits.get(at)?))) else { return menu };
        for action in RebaseAction::ALL {
            let (key, says) = entry_of(action);
            let entry = menu.add(says, (at, action));
            entry.shortcut = key.to_owned();
            entry.checked = commit.action == action;
            entry.is_destructive = action == RebaseAction::Drop;
        }
        menu
    }

    fn picked(&mut self, (at, action): Self::Pick, _ctx: &mut EventCtx) {
        self.set_action(at, action);
    }

    fn tip(&self, _list: &'static str, at: usize) -> Option<String> {
        self.plan.commits.get(at).map(|commit| format!("{}\n{}", commit.subject, commit.oid))
    }
}

#[cfg(test)]
mod tests {
    use horizon_core::Rect;
    use horizon_graphics::Canvas;
    use horizon_input::{InputEvent, InputState};
    use horizon_ui::{Ui, WidgetId};

    use super::*;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 680.0, 460.0);

    fn plan() -> RebasePlan {
        let commit = |oid: &str, subject: &str| RebaseCommit::new(oid, &oid[..4], subject);
        let commits = vec![commit("aaaaaaa", "first"), commit("bbbbbbb", "second"), commit("ccccccc", "third")];
        RebasePlan { base: Some("origin/main".to_owned()), commits, ..RebasePlan::default() }
    }

    struct Shown {
        ui: Ui,
        id: WidgetId,
        input: InputState,
    }

    impl Shown {
        fn new() -> Self {
            let mut ui = Ui::new();
            let id = ui.add(RebaseView::of(RebasePlanner::new(plan())));
            ui.style_mut(id).expect("the planner").size = BOUNDS.size();
            ui.set_focus(Some(id));
            let mut shown = Self { ui, id, input: InputState::default() };
            shown.frame();
            shown
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, BOUNDS, 0.016);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn send(&mut self, event: InputEvent) {
            self.input.push(event);
            self.frame();
        }

        fn key(&mut self, key: Key) {
            self.send(InputEvent::key(key, true));
            self.send(InputEvent::key(key, false));
        }

        fn with(&mut self, mods: Modifiers, key: Key) {
            self.send(InputEvent::Modifiers(mods));
            self.key(key);
            self.send(InputEvent::Modifiers(Modifiers::default()));
        }

        fn todo(&self) -> Vec<String> {
            let commits = &self.ui.get::<RebaseView>(self.id).expect("the planner").plan().commits;
            commits.iter().map(|commit| format!("{} {}", commit.action.keyword(), commit.message.as_ref().unwrap_or(&commit.subject))).collect()
        }

        fn heard(&mut self) -> Vec<String> {
            let actions = self.ui.drain_actions();
            actions.filter_map(|(_, action)| if let Action::Custom(said) = action { Some(said) } else { None }).collect()
        }
    }

    #[test]
    fn a_plan_is_made_with_the_keyboard_alone() {
        let mut shown = Shown::new();
        shown.key(Key::Down);
        shown.key(Key::F);
        shown.with(Modifiers { alt: true, ..Modifiers::default() }, Key::Down);
        assert_eq!(shown.todo(), ["pick first", "pick third", "fixup second"]);
        shown.key(Key::Up);
        shown.key(Key::R);
        // The field has the message that there is, and the keyboard.
        shown.key(Key::End);
        shown.send(InputEvent::Text(" one".to_owned()));
        assert_eq!(shown.todo(), ["pick first", "reword third one", "fixup second"]);
        shown.key(Key::Enter);
        shown.key(Key::P);
        assert_eq!(shown.todo(), ["pick first", "pick third", "fixup second"], "the keyboard is in the list again, and the message goes");
        let mac = cfg!(target_os = "macos");
        shown.with(Modifiers { control: !mac, super_key: mac, ..Modifiers::default() }, Key::Enter);
        assert_eq!(shown.heard(), [RUN]);
        shown.key(Key::Escape);
        assert_eq!(shown.heard(), [CANCEL]);
    }

    #[test]
    fn the_menu_of_a_line_opens_with_enter_and_says_what_each_does() {
        let mut shown = Shown::new();
        shown.key(Key::Enter);
        // The one that it has is there already.
        for _ in 0..RebaseAction::ALL.len() {
            shown.key(Key::Down);
        }
        shown.key(Key::Enter);
        let todo = shown.todo();
        assert_ne!(todo[0], "pick first", "{todo:?}");
        assert_eq!(todo[1..], ["pick second", "pick third"]);
    }

    #[test]
    fn a_plan_that_git_would_refuse_does_not_run() {
        let mut shown = Shown::new();
        shown.key(Key::S);
        let view = shown.ui.get::<RebaseView>(shown.id).expect("the planner");
        assert!(view.plan().why_not().is_some());
        assert!(view.buttons(BUTTONS)[0].is_off);
        let mac = cfg!(target_os = "macos");
        shown.with(Modifiers { control: !mac, super_key: mac, ..Modifiers::default() }, Key::Enter);
        assert_eq!(shown.heard(), Vec::<String>::new());
    }
}
