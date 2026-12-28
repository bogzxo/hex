//! Source Control in the side panel, after sheet 8 of the look: the branch, the message and the button that commits, and below them
//! one list with the changed files, the commits that Hex suggests, the stashes and the history.
//!
//! [`SourceControl`] knows everything and does everything. The panel shows it, asks before something is lost, and says what was
//! pressed.

mod column;
mod draw;
mod entries;
mod lanes;
mod questions;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

use chrono::NaiveDateTime;
use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_ui::controls::{TextBox, Toolbar};
use horizon_ui::lists::LineList;
use horizon_ui::menus::{InnerMenu, MenuAnswer, MenuEntries};
use horizon_ui::notices::{NoticeCard, Pressed};
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use super::merge::GitOperation;
use super::message_box::MessageBox;
use super::status::{GitChange, path_key};
use super::stories::{StoryBoard, StoryFile};
use super::view::{ContextMenuItem, commit_menu, remote_menu};
use super::{SourceControl, SourceControlAction};
use crate::settings::keys_shown;
use column::{Column, Offer, Places, Room, WORDS};
use entries::{Entry, Made, Part, Seen, Tool, active};
use questions::{Reason, Then, question_before};

/// The controller, which the app has too.
pub type SharedSourceControl = Rc<RefCell<SourceControl>>;

/// As in the file tree.
const DOUBLE_CLICK_SECS: f64 = 0.5;
/// What the panel says when somebody commits without a message.
const NO_MESSAGE: &str = "Write what is new first";

/// The parts of the panel that take the keyboard or a press, in the order in which Tab goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Card,
    Tools,
    Branch,
    Offer(Offer),
    Message,
    Commit,
    Ways,
    Abort,
    Search,
    List,
}

/// What an entry of a menu does.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Do(SourceControlAction),
    /// A command of Hex, for what asks for a name or shows a list.
    Run(&'static str),
    Search,
}

/// The view Source Control of the side panel.
pub struct SourceControlView {
    controller: SharedSourceControl,
    column: Column,
    tools: Toolbar,
    message: MessageBox,
    /// The repository whose message is shown.
    message_of: Option<PathBuf>,
    /// Somebody wanted to commit without a message.
    wants_message: bool,
    /// The field to search in, while it is wanted.
    search: Option<TextBox>,
    list: LineList,
    /// What the lines are about.
    made: Vec<Made>,
    /// The parts that are folded.
    closed: HashSet<Part>,
    stories: StoryBoard,
    /// What waits for a yes.
    waits: Option<SourceControlAction>,
    card: Option<(Reason, NoticeCard)>,
    menu: Option<InnerMenu<Pick>>,
    /// The part that has the keyboard while the panel does.
    at: Spot,
    /// The part in which a button is held, and the one under the pointer.
    held: Option<Spot>,
    over: Option<Spot>,
    /// The line that was pressed last, and when, for a double click.
    last_press: Option<(Entry, f64)>,
    /// What the column and the lines were made from.
    saw: Option<u64>,
    listed: Option<(u64, i64)>,
}

impl Default for SourceControlView {
    fn default() -> Self {
        Self::new(Rc::new(RefCell::new(SourceControl::default())))
    }
}

fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

/// Runs a part of the panel as if it were a widget of its own, and answers with what it says and whether it took the event.
fn host<W: Widget>(part: &mut W, area: Rect, holds: bool, ctx: &mut EventCtx, run: impl FnOnce(&mut W, &mut EventCtx)) -> (Vec<Action>, bool) {
    let mut child = ctx.nested(area);
    child.focused = ctx.focused && holds;
    child.font = WORDS.clone();
    run(part, &mut child);
    let said = child.take_actions();
    (said, ctx.absorb(child))
}

fn menu_of(items: Vec<ContextMenuItem>, entries: &mut MenuEntries<Pick>) {
    for item in items {
        if item.separator_before {
            entries.add_separator();
        }
        let entry = entries.add(item.label, Pick::Do(item.action));
        entry.icon = item.icon.to_owned();
        entry.is_destructive = item.destructive;
        entry.checked = item.checked;
    }
}

impl SourceControlView {
    /// The panel of a controller that somebody else has too.
    #[must_use]
    pub fn new(controller: SharedSourceControl) -> Self {
        let mut view = Self {
            controller,
            column: Column::default(),
            tools: Toolbar::default(),
            message: MessageBox::new(),
            message_of: None,
            wants_message: false,
            search: None,
            list: LineList::new("").with_heads_apart(),
            made: Vec::new(),
            closed: HashSet::from([Part::Stashes]),
            stories: StoryBoard::default(),
            waits: None,
            card: None,
            menu: None,
            at: Spot::Message,
            held: None,
            over: None,
            last_press: None,
            saw: None,
            listed: None,
        };
        view.look();
        view
    }

    #[must_use]
    pub const fn controller(&self) -> &SharedSourceControl {
        &self.controller
    }

    /// The caret goes into the commit message.
    pub fn type_message(&mut self) {
        self.at = Spot::Message;
    }

    /// Opens the field to search in and goes there.
    pub fn search(&mut self) {
        if self.search.is_none() {
            self.search = Some(TextBox::search("Search files, commits and stashes"));
        }
        self.at = Spot::Search;
    }

    /// The font of the commit message, that of the code.
    pub fn set_code_font(&mut self, font: Font) {
        self.message.set_font(font);
    }

    /// Takes over what git and the user changed since the last look. True when something else is to be shown.
    fn look(&mut self) -> bool {
        let vcs = Rc::clone(&self.controller);
        let vcs = vcs.borrow();
        let mut is_new = false;
        if self.saw != Some(vcs.changes()) {
            self.saw = Some(vcs.changes());
            self.column = Column::of(&vcs);
            self.tools.set_tools(self.column.tools.clone());
            let repo = vcs.active_repository();
            let is_other = self.message_of.as_deref() != repo;
            self.message.show(repo.map_or("", |repo| vcs.commit_draft_for(repo)), is_other, repo.is_some());
            if is_other {
                self.message_of = repo.map(PathBuf::from);
                self.waits = None;
                self.wants_message = false;
            }
            self.take_card(Reason::of(&vcs, self.waits.as_ref()));
            is_new = true;
        }
        let now = now();
        let made_from = (vcs.rows_revision(), now.and_utc().timestamp() / 60);
        if self.listed != Some(made_from) {
            self.listed = Some(made_from);
            self.make_lines(&vcs, now);
            is_new = true;
        }
        is_new
    }

    /// Shows a card for what there is to say. One that is there already stays as it is.
    fn take_card(&mut self, reason: Option<Reason>) {
        if self.card.as_ref().map(|(reason, _)| reason) == reason.as_ref() {
            return;
        }
        let had_keyboard = self.at == Spot::Card;
        self.card = reason.map(|reason| {
            let card = reason.card();
            (reason, card)
        });
        match &self.card {
            Some((reason, _)) if reason.takes_keyboard() => self.at = Spot::Card,
            Some(_) => {}
            None if had_keyboard => self.at = Spot::List,
            None => {}
        }
    }

    fn make_lines(&mut self, vcs: &SourceControl, now: NaiveDateTime) {
        let made = entries::lines(&Seen { vcs, closed: &self.closed, stories: self.stories.stories(), now });
        let before = std::mem::replace(&mut self.made, made);
        self.list.set_empty(if vcs.filter().trim().is_empty() { "" } else { "Nothing was found" });
        let lines = self.made.iter().map(|made| made.line.clone()).collect();
        let made = &self.made;
        self.list.change_lines(lines, |at| before.get(at).and_then(|old| made.iter().position(|made| made.entry == old.entry)));
    }

    /// Makes the lines again after the panel itself changed what they show.
    fn list_again(&mut self) {
        let vcs = Rc::clone(&self.controller);
        self.make_lines(&vcs.borrow(), now());
    }

    fn places(&self, bounds: Rect) -> Places {
        let vcs = self.controller.borrow();
        let too_long = self.message.too_long(vcs.message_lengths());
        let card = self.card.as_ref().map(|(_, card)| move |wide: f32| card.height(&WORDS, wide, self.at == Spot::Card));
        self.column.places(&Room {
            bounds,
            message: &|wide, most| self.message.height(wide, most),
            has_note: self.wants_message || too_long.is_some(),
            has_search: self.search.is_some(),
            card: card.as_ref().map(|card| card as &dyn Fn(f32) -> f32),
            tools: self.tools.measure(&WORDS, Vec2::splat(f32::MAX)).x,
        })
    }

    /// The parts that are there, in the order of Tab, each with its place.
    fn spots(&self, places: &Places) -> Vec<(Spot, Rect)> {
        let mut spots = vec![(Spot::Card, places.card), (Spot::Tools, places.tools)];
        if self.column.can_switch {
            spots.push((Spot::Branch, places.branch));
        }
        spots.extend(places.offers.iter().map(|&(offer, area)| (Spot::Offer(offer), area)));
        spots.extend([(Spot::Message, places.message), (Spot::Commit, places.commit), (Spot::Ways, places.ways)]);
        spots.extend([(Spot::Abort, places.abort), (Spot::Search, places.search)]);
        if !self.made.is_empty() {
            spots.push((Spot::List, places.list));
        }
        spots.retain(|(_, area)| area.width > 0.0 && area.height > 0.0);
        spots
    }

    fn spot_at(&self, places: &Places, point: Vec2) -> Option<Spot> {
        self.spots(places).into_iter().find(|(_, area)| area.contains(point)).map(|(spot, _)| spot)
    }

    /// Whether a question waits that has to be answered before anything else has the keyboard.
    fn is_asked(&self) -> bool {
        self.card.as_ref().is_some_and(|(reason, _)| reason.takes_keyboard())
    }

    /// Has the keyboard at a part that is there, the first one if the one that had it is gone.
    fn settle(&mut self, bounds: Rect) {
        let spots = self.spots(&self.places(bounds));
        if !spots.iter().any(|(spot, _)| *spot == self.at) {
            // The icons of the head are the last thing somebody wants there.
            let wanted = spots.iter().find(|(spot, _)| *spot != Spot::Tools).or_else(|| spots.first());
            self.at = wanted.map_or(Spot::Message, |(spot, _)| *spot);
        }
    }

    /// Moves the keyboard to another part of the panel.
    fn go_to(&mut self, spot: Spot, ctx: &mut EventCtx, event: &Event) {
        if self.at == spot {
            return;
        }
        self.tell_focus(ctx, event, false);
        self.at = spot;
        self.tell_focus(ctx, event, true);
        ctx.redraw();
    }

    /// Tells the part that has the keyboard that it comes or goes.
    fn tell_focus(&mut self, ctx: &mut EventCtx, event: &Event, has_keyboard: bool) {
        if matches!(self.at, Spot::Message | Spot::Search) {
            let told = Event { event: InputEvent::Focus(has_keyboard), ..event.clone() };
            self.send(self.at, ctx, &told);
        }
    }

    /// Hands an event to a part and does what comes of it. True when the part took it.
    fn send(&mut self, spot: Spot, ctx: &mut EventCtx, event: &Event) -> bool {
        let places = self.places(ctx.bounds);
        let holds = self.at == spot;
        let (said, is_taken) = match spot {
            Spot::Tools => host(&mut self.tools, places.tools, holds, ctx, |tools, ctx| tools.event(ctx, event)),
            Spot::List => host(&mut self.list, places.list, holds, ctx, |list, ctx| list.event(ctx, event)),
            Spot::Card => {
                let Some((_, card)) = &mut self.card else { return false };
                host(card, places.card, holds, ctx, |card, ctx| card.event(ctx, event))
            }
            Spot::Message => {
                self.message.event(places.message, ctx, holds, event);
                (Vec::new(), true)
            }
            Spot::Search => {
                let Some(search) = &mut self.search else { return false };
                host(search, places.search, holds, ctx, |search, ctx| search.event(ctx, event))
            }
            _ => return false,
        };
        self.keep_texts(ctx);
        for action in said {
            self.heard(spot, &action, event, ctx);
        }
        is_taken
    }

    /// Gives the controller what was typed.
    fn keep_texts(&mut self, ctx: &mut EventCtx) {
        if let Some(message) = self.message.take_changed() {
            self.wants_message &= message.trim().is_empty();
            let message = message.to_owned();
            self.controller.borrow_mut().set_commit_message(message);
            ctx.redraw();
        }
        let wanted = self.search.as_ref().map_or("", |search| search.text());
        if self.controller.borrow().filter() != wanted {
            self.controller.borrow_mut().set_filter(wanted.to_owned());
            // The lines are those of the letter that is typed, not of the one before.
            self.look();
            ctx.redraw();
        }
    }

    /// What a part of the panel said.
    fn heard(&mut self, spot: Spot, action: &Action, event: &Event, ctx: &mut EventCtx) {
        match (spot, action) {
            (Spot::Tools, Action::Custom(id)) => self.tool_pressed(id, ctx),
            (Spot::Card, _) => {
                if let Some(pressed) = Pressed::of(action) {
                    self.answered(pressed, ctx);
                }
            }
            (Spot::List, Action::Selected(at)) => self.line_pressed(*at, event.time, ctx),
            (Spot::List, Action::Command(at)) => self.fold(*at as usize, ctx),
            (Spot::List, _) => {
                if let Some((at, which)) = LineList::tool(action) {
                    self.icon_pressed(at, which, ctx);
                }
            }
            _ => {}
        }
    }

    fn answered(&mut self, pressed: Pressed, ctx: &mut EventCtx) {
        let Some((reason, _)) = &self.card else { return };
        let then = reason.answer(pressed);
        self.waits = None;
        if self.at == Spot::Card {
            self.at = Spot::List;
        }
        match then {
            Then::Nothing => {}
            Then::Do(action) => self.controller.borrow_mut().dispatch(action),
            Then::Try(action) => self.trigger_action(action, ctx),
            Then::CloseNotice => self.controller.borrow_mut().close_notice(),
        }
        // The question may be gone without anything else having changed.
        let reason = Reason::of(&self.controller.borrow(), self.waits.as_ref());
        self.take_card(reason);
        ctx.redraw();
    }

    fn tool_pressed(&mut self, id: &str, ctx: &mut EventCtx) {
        match id {
            column::SYNC => self.controller.borrow_mut().sync_pressed(),
            column::REFRESH => self.controller.borrow_mut().request_refresh_all(),
            _ => {
                let tools = self.places(ctx.bounds).tools;
                self.menu = InnerMenu::open_at(self.more(), Vec2::new(tools.right(), tools.bottom()));
            }
        }
        ctx.redraw();
    }

    /// What the three dots offer: the remote, the branches, the stash and the search.
    fn more(&self) -> MenuEntries<Pick> {
        let mut menu = MenuEntries::new();
        let vcs = self.controller.borrow();
        let Some(repository) = active(&vcs) else { return menu };
        let repo = &repository.root;
        let is_at_it = repository.operation != GitOperation::None;
        if !is_at_it {
            menu_of(remote_menu(repo, repository.status.as_ref(), repository.has_remote), &mut menu);
            menu.add_separator();
            for (label, icon, command) in [
                ("Switch Branch...", "git-branch", "vcs.switch_branch"),
                ("New Branch...", "add", "vcs.new_branch"),
                ("Merge Branch...", "git-merge", "vcs.merge_branch"),
                ("Rebase Branch...", "git-pull-request", "vcs.rebase_branch"),
            ] {
                menu.add(label, Pick::Run(command)).icon = icon.to_owned();
            }
            menu.add_separator();
            let push = |include_untracked| {
                Pick::Do(SourceControlAction::StashPush { repo: repo.clone(), message: None, include_untracked })
            };
            menu.add("Stash the Changes", push(false)).icon = "git-stash".to_owned();
            menu.add("Stash the New Files Too", push(true)).icon = "git-stash".to_owned();
            let pop = Pick::Do(SourceControlAction::PopLatestStash { repo: repo.clone() });
            menu.add("Apply and Drop the Latest Stash", pop).icon = "git-stash-pop".to_owned();
            menu.add_separator();
        }
        let search = menu.add("Search", Pick::Search);
        search.icon = "search".to_owned();
        search.shortcut = keys_shown("Ctrl+F");
        menu
    }

    fn open_ways(&mut self, at: Vec2) {
        let mut menu = MenuEntries::new();
        {
            let vcs = self.controller.borrow();
            let Some(repository) = active(&vcs) else { return };
            menu_of(commit_menu(&repository.root, repository.has_remote, vcs.is_amending()), &mut menu);
        }
        self.menu = InnerMenu::open_at(menu, at);
    }

    /// Opens what can be done with a line, with the corner of the menu at `point`.
    fn open_menu_of(&mut self, at: usize, point: Vec2) {
        let mut menu = MenuEntries::new();
        if let Some(made) = self.made.get(at) {
            menu_of(entries::menu(&self.controller.borrow(), self.stories.stories(), made), &mut menu);
        }
        self.menu = InnerMenu::open_at(menu, point);
    }

    fn picked(&mut self, pick: Pick, ctx: &mut EventCtx) {
        match pick {
            Pick::Do(action) => self.trigger_action(action, ctx),
            Pick::Run(command) => ctx.emit(Action::Custom(format!("vcs:run:{command}"))),
            Pick::Search => {
                self.search();
                ctx.focus();
            }
        }
        ctx.redraw();
    }

    fn fold(&mut self, at: usize, ctx: &mut EventCtx) {
        let Some(Made { entry: Entry::Head(part), .. }) = self.made.get(at) else { return };
        let part = *part;
        if !self.closed.remove(&part) {
            self.closed.insert(part);
        }
        self.list_again();
        ctx.redraw();
    }

    fn line_pressed(&mut self, at: usize, time: f64, ctx: &mut EventCtx) {
        let Some(entry) = self.made.get(at).map(|made| made.entry.clone()) else { return };
        let Some(action) = entries::opened(&self.controller.borrow(), &entry) else { return };
        let last = self.last_press.replace((entry.clone(), time));
        let is_double = last.is_some_and(|(last, then)| last == entry && time - then < DOUBLE_CLICK_SECS);
        let compares = matches!(action, SourceControlAction::OpenDiff { .. });
        self.trigger_action(action, ctx);
        if is_double && compares {
            self.controller.borrow_mut().keep_comparison();
        }
    }

    fn icon_pressed(&mut self, at: usize, which: usize, ctx: &mut EventCtx) {
        if let Some(&tool) = self.made.get(at).and_then(|made| made.tools.get(which)) {
            self.use_tool(at, tool, ctx);
        }
    }

    fn use_tool(&mut self, at: usize, tool: Tool, ctx: &mut EventCtx) {
        let Some(entry) = self.made.get(at).map(|made| made.entry.clone()) else { return };
        let Some(action) = entries::done(&self.controller.borrow(), self.stories.stories(), &entry, tool) else { return };
        if let Entry::Story(story) = entry
            && let Some(story) = self.stories.stories().get(story)
        {
            // A suggestion has a title, which is a message as long as there is none.
            let vcs = &self.controller;
            let has_message = vcs.borrow().active_repository().is_some_and(|repo| !vcs.borrow().commit_draft_for(repo).trim().is_empty());
            if !has_message {
                vcs.borrow_mut().set_commit_message(story.title.clone());
            }
        }
        self.trigger_action(action, ctx);
    }

    /// Uses the first of these icons that the chosen line has. False if it has none of them.
    fn use_first(&mut self, tools: &[Tool], ctx: &mut EventCtx) -> bool {
        let Some(at) = self.list.chosen() else { return false };
        let has = |tool: &&Tool| self.made.get(at).is_some_and(|made| made.tools.contains(tool));
        let Some(&tool) = tools.iter().find(has) else { return false };
        self.use_tool(at, tool, ctx);
        true
    }

    /// The button that commits, or the one that goes on with a rebase.
    fn commit(&mut self, ctx: &mut EventCtx) {
        let Some(commit) = self.column.commit.clone().filter(|commit| !commit.is_off) else { return };
        let action = {
            let vcs = self.controller.borrow();
            let Some(repository) = active(&vcs) else { return };
            let repo = repository.root.clone();
            match commit.goes_on {
                Some(operation) => SourceControlAction::ContinueOperation { repo, operation },
                None => {
                    let commit = vcs.commit_box();
                    SourceControlAction::Commit { repo, no_verify: commit.no_verify, sign_off: commit.sign_off }
                }
            }
        };
        self.trigger_action(action, ctx);
    }

    /// Does what one of the buttons is for.
    fn press(&mut self, spot: Spot, ctx: &mut EventCtx) {
        match spot {
            Spot::Branch => self.picked(Pick::Run("vcs.switch_branch"), ctx),
            Spot::Offer(Offer::Clone) => self.trigger_action(SourceControlAction::Clone, ctx),
            Spot::Offer(Offer::Initialize) => {
                let folder = self.controller.borrow().first_root().map(PathBuf::from);
                if let Some(folder) = folder {
                    self.trigger_action(SourceControlAction::InitRepository { folder }, ctx);
                }
            }
            Spot::Commit => self.commit(ctx),
            Spot::Ways => {
                let ways = self.places(ctx.bounds).ways;
                self.open_ways(Vec2::new(ways.right(), ways.bottom()));
            }
            Spot::Abort => {
                let abort = {
                    let vcs = self.controller.borrow();
                    let repo = active(&vcs).map(|repository| repository.root.clone());
                    repo.zip(self.column.aborts).map(|(repo, operation)| SourceControlAction::AbortOperation { repo, operation })
                };
                if let Some(abort) = abort {
                    self.trigger_action(abort, ctx);
                }
            }
            _ => {}
        }
        ctx.redraw();
    }

    /// Does what was asked for, after a question where something can be lost.
    pub fn trigger_action(&mut self, action: SourceControlAction, ctx: &mut EventCtx) {
        ctx.redraw();
        let is_commit = matches!(
            action,
            SourceControlAction::Commit { .. } | SourceControlAction::CommitThen { .. } | SourceControlAction::Amend { .. }
        );
        if is_commit && self.has_no_message() {
            self.wants_message = true;
            self.at = Spot::Message;
            return;
        }
        let action = self.controller.borrow().with_all_if_none_staged(action);
        let is_settled = matches!(action, SourceControlAction::CommitAll { .. }) && !self.controller.borrow().asks_before_all();
        if !is_settled && question_before(&action).is_some() {
            self.waits = Some(action);
            let reason = Reason::of(&self.controller.borrow(), self.waits.as_ref());
            self.take_card(reason);
            return;
        }
        // The app opens what the controller got ready for it.
        let told = match &action {
            SourceControlAction::OpenFile { path } => Some(("open_file", path.to_string_lossy().into_owned())),
            SourceControlAction::OpenDiff { path, .. } => Some(("open_diff", path.to_string_lossy().into_owned())),
            SourceControlAction::OpenMerge { path, .. } => Some(("open_merge", path.to_string_lossy().into_owned())),
            SourceControlAction::ShowCommit { hash, .. } => Some(("show_commit", hash.clone())),
            _ => None,
        };
        self.controller.borrow_mut().dispatch(action);
        if let Some((what, which)) = told {
            ctx.emit(Action::Custom(format!("vcs:{what}:{which}")));
        }
    }

    fn has_no_message(&self) -> bool {
        let vcs = self.controller.borrow();
        self.column.message.is_some() && vcs.active_repository().is_some_and(|repo| vcs.commit_draft_for(repo).trim().is_empty())
    }

    /// Asks for the stashes and the history of the repository on show, each once.
    fn ask_for_the_rest(&mut self) {
        let mut vcs = self.controller.borrow_mut();
        let Some(repository) = active(&vcs) else { return };
        let has_commits = repository.status.as_ref().is_some_and(|status| status.commit.is_some());
        if repository.asks.is_some() || !has_commits {
            return;
        }
        let root = repository.root.clone();
        let is_of_it = |of: Option<&PathBuf>| of.is_some_and(|of| path_key(of) == path_key(&root));
        let has_stashes = vcs.stashes().loading || is_of_it(vcs.stashes().repo.as_ref());
        let has_history = vcs.graph().loading || is_of_it(vcs.graph().repo.as_ref()) || self.closed.contains(&Part::History);
        if !has_stashes {
            vcs.request_stashes(root.clone());
        }
        if !has_history {
            vcs.request_graph(root, None, super::GRAPH_COMMITS);
        }
    }

    /// Moves the suggested commits on, which are read once the changed files stand still.
    fn tick_stories(&mut self, ctx: &mut EventCtx, dt: f32) {
        let vcs = Rc::clone(&self.controller);
        let vcs = vcs.borrow();
        let repository = active(&vcs).filter(|repository| repository.status.is_some());
        let signature = repository.map(|repository| {
            let mut hasher = DefaultHasher::new();
            repository.root.hash(&mut hasher);
            repository.status_serial.hash(&mut hasher);
            hasher.finish()
        });
        let has_changed = self.stories.tick(signature, dt, || {
            let repository = repository?;
            let files = repository.status.as_ref()?.files.values();
            let taken = files.filter(|(_, state)| state.unstaged && !state.is_repository() && state.change != GitChange::Conflicted);
            let mut files: Vec<StoryFile> =
                taken.map(|(path, state)| StoryFile { path: path.clone(), untracked: state.change == GitChange::Untracked }).collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            Some((repository.root.clone(), files))
        });
        if has_changed {
            self.make_lines(&vcs, now());
            ctx.redraw();
        }
        if signature.is_some() && self.stories.busy() {
            ctx.request_smooth();
        }
    }

    /// Goes to the next part with Tab. False at the end, where the keyboard leaves the panel.
    fn walk(&mut self, back: bool, ctx: &mut EventCtx, event: &Event) -> bool {
        let mut spots = self.spots(&self.places(ctx.bounds));
        let is_off = self.column.commit.as_ref().is_some_and(|commit| commit.is_off);
        spots.retain(|(spot, _)| *spot != Spot::Commit || !is_off);
        let at = spots.iter().position(|(spot, _)| *spot == self.at);
        let next = match (at, back) {
            (Some(at), false) => Some(at + 1),
            (Some(at), true) => at.checked_sub(1),
            (None, _) => Some(0),
        };
        let Some(&(spot, _)) = next.and_then(|next| spots.get(next)) else { return false };
        self.go_to(spot, ctx, event);
        true
    }

    /// A key while the panel has the keyboard. True when the panel did something with it.
    fn key(&mut self, ctx: &mut EventCtx, event: &Event, key: Key, modifiers: Modifiers) -> bool {
        if self.is_asked() {
            self.at = Spot::Card;
            return self.send(Spot::Card, ctx, event);
        }
        self.settle(ctx.bounds);
        let is_enter = matches!(key, Key::Enter | Key::KeypadEnter);
        match key {
            Key::Tab if !modifiers.primary() && !modifiers.alt => return self.walk(modifiers.shift, ctx, event),
            // Ctrl+Alt+Enter commits too, as it does in VS Code.
            _ if is_enter && modifiers.primary() => {
                self.commit(ctx);
                return true;
            }
            Key::F if modifiers.primary() && !modifiers.shift && !modifiers.alt && !self.made.is_empty() => {
                self.search();
                return true;
            }
            _ => {}
        }
        match self.at {
            Spot::Message if self.message.leaves_with(key, modifiers) => {
                // Up at the beginning goes through the messages of before, and Down at the end comes back.
                let is_older = key == Key::Up;
                let mut vcs = self.controller.borrow_mut();
                if let Some(repo) = vcs.active_repository().map(PathBuf::from) {
                    vcs.recall_message(&repo, is_older);
                    self.message.show_recalled(vcs.commit_draft_for(&repo), is_older);
                }
                true
            }
            Spot::Message => MessageBox::takes(key, modifiers) && self.send(Spot::Message, ctx, event),
            Spot::Search if key == Key::Down || is_enter => {
                self.go_to(Spot::List, ctx, event);
                let first = self.made.iter().position(|made| !matches!(made.entry, Entry::Head(_)));
                self.list.choose(first);
                true
            }
            Spot::Search => {
                let is_taken = self.send(Spot::Search, ctx, event);
                if !is_taken && key == Key::Escape {
                    self.go_to(Spot::List, ctx, event);
                    self.search = None;
                    return true;
                }
                is_taken
            }
            Spot::List => self.key_of_list(ctx, event, key, modifiers),
            Spot::Card | Spot::Tools => self.send(self.at, ctx, event),
            spot if is_enter || key == Key::Space => {
                self.press(spot, ctx);
                true
            }
            _ => false,
        }
    }

    fn key_of_list(&mut self, ctx: &mut EventCtx, event: &Event, key: Key, modifiers: Modifiers) -> bool {
        let is_plain = !modifiers.primary() && !modifiers.alt && !modifiers.shift;
        let asks_for_menu = key == Key::Menu || (key == Key::F10 && modifiers.shift);
        match key {
            Key::Space if is_plain && self.use_first(&[Tool::Stage, Tool::Unstage], ctx) => true,
            Key::Delete if is_plain => self.use_first(&[Tool::Discard, Tool::Drop], ctx),
            _ if asks_for_menu => {
                let Some(at) = self.list.chosen() else { return false };
                let line = self.list.place(self.places(ctx.bounds).list, at);
                self.open_menu_of(at, Vec2::new(line.x + line.width * 0.3, line.bottom()));
                true
            }
            // A search that was left is over with Escape as well.
            Key::Escape if self.search.is_some() => {
                self.search = None;
                self.keep_texts(ctx);
                true
            }
            _ => self.send(Spot::List, ctx, event),
        }
    }

    fn pressed_at(&mut self, ctx: &mut EventCtx, event: &Event, point: Vec2, button: MouseButton) {
        ctx.focus();
        ctx.consume();
        ctx.redraw();
        let spot = self.spot_at(&self.places(ctx.bounds), point);
        if self.is_asked() && spot != Some(Spot::Card) {
            // Whoever goes on with something else doesn't want it.
            self.answered(Pressed::Closed, ctx);
        }
        let places = self.places(ctx.bounds);
        let Some(spot) = spot else {
            if button == MouseButton::Right && places.head.contains(point) {
                self.menu = InnerMenu::open_at(self.more(), point);
            }
            return;
        };
        match (spot, button) {
            (Spot::List, MouseButton::Right) => {
                self.go_to(spot, ctx, event);
                if let Some(at) = self.list.at(places.list, point) {
                    self.list.mark(Some(at));
                    self.open_menu_of(at, point);
                }
                return;
            }
            (Spot::Commit | Spot::Ways, MouseButton::Right) => return self.open_ways(point),
            (Spot::Branch, MouseButton::Right) => {
                self.menu = InnerMenu::open_at(self.more(), point);
                return;
            }
            _ => {}
        }
        // The icons of the head leave the keyboard where it is.
        if spot != Spot::Tools {
            self.go_to(spot, ctx, event);
        }
        self.send(spot, ctx, event);
        if button == MouseButton::Left {
            self.held = Some(spot);
            ctx.capture();
        }
    }

    fn moved(&mut self, ctx: &mut EventCtx, event: &Event, point: Vec2) {
        let over = self.spot_at(&self.places(ctx.bounds), point);
        if over != self.over {
            self.over = over;
            ctx.redraw();
        }
        if let Some(held) = self.held {
            self.send(held, ctx, event);
            return;
        }
        // Each of them looks whether the pointer is on it, and forgets what it lit when it isn't.
        for spot in [Spot::Tools, Spot::List, Spot::Card, Spot::Search] {
            self.send(spot, ctx, event);
        }
    }

    fn released(&mut self, ctx: &mut EventCtx, event: &Event, point: Vec2, phase: Phase) {
        let Some(held) = self.held.take() else { return };
        ctx.release();
        if matches!(held, Spot::Message | Spot::Search | Spot::Tools | Spot::List | Spot::Card) {
            self.send(held, ctx, event);
        } else if phase == Phase::Up && self.spot_at(&self.places(ctx.bounds), point) == Some(held) {
            self.press(held, ctx);
        }
        ctx.consume();
        ctx.redraw();
    }

    /// What there is to know about a line, beyond what fits on it.
    fn tip_of(&self, at: usize) -> Option<String> {
        let vcs = self.controller.borrow();
        match &self.made.get(at)?.entry {
            Entry::Head(_) => None,
            Entry::Repository(root) => Some(root.display().to_string()),
            Entry::File(_, path) => Some(path.display().to_string()),
            Entry::Story(at) => self.stories.stories().get(*at).map(|story| story.detail.clone()),
            Entry::Stash(index) => {
                let stash = vcs.stashes().entries.iter().find(|stash| stash.index == *index)?;
                Some(stash.message.clone())
            }
            Entry::Commit(hash) | Entry::Brought(hash) => {
                let commit = entries::commit(&vcs, hash)?;
                let short = commit.hash.get(..10).unwrap_or(&commit.hash);
                Some(format!("{}\n{}, {}\n{short}", commit.subject, commit.author, entries::date(commit.timestamp_secs)))
            }
        }
    }
}

impl Widget for SourceControlView {
    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        if self.menu.is_some() {
            return (false, false);
        }
        self.list.can_autoscroll_at(self.places(bounds).list, point)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let list = self.places(bounds).list;
        self.menu.is_none() && self.list.autoscroll_at(list, anchor, delta_px)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn wants_tab(&self) -> bool {
        true
    }

    fn focus_entered(&mut self, reverse: bool) {
        // The parts that are there don't depend on how large the panel is.
        let spots = self.spots(&self.places(Rect::new(0.0, 0.0, 400.0, 4000.0)));
        let entered = if reverse { spots.last() } else { spots.first() };
        if let Some(&(spot, _)) = entered {
            self.at = spot;
        }
    }

    fn accepts_text(&self) -> bool {
        match self.at {
            Spot::Message => self.column.message.is_some(),
            Spot::Search => self.search.is_some(),
            _ => false,
        }
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn theme_changed(&mut self, theme: &Theme) {
        self.message.theme_changed(theme);
        self.list.theme_changed(theme);
        if let Some(search) = &mut self.search {
            search.theme_changed(theme);
        }
    }

    fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        self.message.scale_changed(ui_scale, display_scale);
        if let Some(search) = &mut self.search {
            search.scale_changed(ui_scale, display_scale);
        }
    }

    fn prepare_measure(&mut self, _font: &Font) -> bool {
        self.message.prepare_measure()
    }

    fn interpolating(&self) -> bool {
        self.column.message.is_some() && self.message.interpolating()
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        let places = self.places(bounds);
        match (self.spot_at(&places, point), &self.search) {
            _ if self.menu.is_some() => Vec::new(),
            (Some(Spot::Message), _) => self.message.menu(places.message, point),
            (Some(Spot::Search), Some(search)) => search.context_menu_at(places.search, point),
            _ => Vec::new(),
        }
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let places = self.places(ctx.bounds);
        let is_done = match (self.at, &mut self.search) {
            (Spot::Message, _) => self.message.menu_action(places.message, ctx, id),
            (Spot::Search, Some(search)) => {
                let mut is_done = false;
                host(search, places.search, true, ctx, |search, ctx| is_done = search.on_context_menu_action(id, ctx));
                is_done
            }
            _ => false,
        };
        self.keep_texts(ctx);
        is_done
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.controller.borrow_mut().pump();
        self.ask_for_the_rest();
        if self.look() {
            ctx.redraw();
        }
        if let Some(menu) = &mut self.menu {
            menu.tick(ctx, dt);
        }
        self.tick_stories(ctx, dt);
        let places = self.places(ctx.bounds);
        if self.column.message.is_some() {
            self.message.tick(places.message, ctx, self.at == Spot::Message, dt);
        }
        if let Some(search) = &mut self.search {
            host(search, places.search, self.at == Spot::Search, ctx, |search, ctx| search.tick(ctx, dt));
        }
        host(&mut self.list, places.list, self.at == Spot::List, ctx, |list, ctx| list.tick(ctx, dt));
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.look();
        if let Some(menu) = &mut self.menu {
            let answer = menu.event(ctx, event);
            if answer == MenuAnswer::Open {
                return;
            }
            self.menu = None;
            ctx.redraw();
            match answer {
                MenuAnswer::Picked(pick) => return self.picked(pick, ctx),
                MenuAnswer::Passed => {}
                MenuAnswer::Open | MenuAnswer::Closed => return,
            }
        }
        match &event.event {
            InputEvent::Pointer(pointer) => match pointer.phase {
                Phase::Down if pointer.button != MouseButton::Middle => self.pressed_at(ctx, event, pointer.position, pointer.button),
                Phase::Down => {}
                Phase::Move => self.moved(ctx, event, pointer.position),
                Phase::Up | Phase::Cancel => self.released(ctx, event, pointer.position, pointer.phase),
            },
            InputEvent::MouseMotion(point) => self.moved(ctx, event, *point),
            InputEvent::Scroll(_) => {
                let message = self.places(ctx.bounds).message;
                // With Ctrl the wheel makes code larger, which this isn't.
                if message.contains(event.mouse) && self.message.scrolls(message) && !event.modifiers.primary() {
                    self.send(Spot::Message, ctx, event);
                    ctx.consume();
                } else {
                    self.send(Spot::List, ctx, event);
                }
            }
            InputEvent::Key { key, down: true, .. } if ctx.focused && self.key(ctx, event, *key, event.modifiers) => {
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Focus(has_keyboard) => {
                self.settle(ctx.bounds);
                self.tell_focus(ctx, event, *has_keyboard);
                ctx.redraw();
            }
            InputEvent::Text(_) | InputEvent::Paste(_) | InputEvent::Composition { .. }
                if matches!(self.at, Spot::Message | Spot::Search) =>
            {
                self.send(self.at, ctx, event);
            }
            _ => {}
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let places = self.places(bounds);
        match self.spot_at(&places, point)? {
            Spot::Message | Spot::Search => Some(Cursor::Text),
            Spot::List => self.list.cursor(places.list, point),
            Spot::Card => self.card.as_ref()?.1.cursor(places.card, point),
            Spot::Commit if self.column.commit.as_ref().is_some_and(|commit| commit.is_off) => None,
            _ => Some(Cursor::Pointer),
        }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let places = self.places(bounds);
        let said = |said: &str| (!said.is_empty()).then(|| said.to_owned());
        match self.spot_at(&places, point)? {
            Spot::Tools => self.tools.tooltip_at(places.tools, point),
            Spot::Branch => said("Switch Branch"),
            Spot::Commit => said(&self.column.commit.as_ref()?.tip),
            Spot::Ways => said("Other Ways to Commit"),
            Spot::Abort => said(self.column.aborts?.abort_label()),
            Spot::List => {
                let of_icon = self.list.tooltip_at(places.list, point);
                of_icon.or_else(|| self.tip_of(self.list.at(places.list, point)?))
            }
            _ => None,
        }
    }

    fn overlay_bounds(&self, _bounds: Rect, viewport: Rect) -> Option<Rect> {
        self.menu.as_ref()?.bounds(viewport)
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        if let Some(menu) = &self.menu {
            menu.paint(ctx);
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_between(ctx, 1.0);
    }

    fn paint_between(&self, ctx: &mut Paint<'_>, fraction: f32) {
        self.draw(ctx, fraction);
    }
}
