//! Source Control in the side panel, after sheet 8 of the look: the branch, the message and the button that commits, and below them
//! one list with the changed files, the commits that Hex suggests, the stashes and the history.
//!
//! [`SourceControl`] knows everything and does everything. The panel says what there is to show, asks before something is lost, and
//! says what was pressed. Placing and drawing it is up to [`View`].

mod column;
mod entries;
mod questions;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

use chrono::NaiveDateTime;
use horizon_input::{Key, Modifiers};
use horizon_ui::lists::Taken;
use horizon_ui::menus::MenuEntries;
use horizon_ui::notices::Pressed;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Area, Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use super::merge::GitOperation;
use super::status::{GitChange, path_key};
use super::stories::{StoryBoard, StoryFile};
use super::view::{ContextMenuItem, commit_menu, remote_menu};
use super::{SourceControl, SourceControlAction};
use crate::settings::keys_shown;
use column::{Column, Offer};
use entries::{Entry, Lines, Made, Part, Seen, Tool, active};
use questions::{Reason, Then, question_before};

/// The controller, which the app has too.
pub type SharedSourceControl = Rc<RefCell<SourceControl>>;

/// The view Source Control of the side panel.
pub type SourceControlView = View<SourceControlPanel>;

/// What the panel says when somebody commits without a message.
const NO_MESSAGE: &str = "Write what is new first";

/// The parts of the panel, from top to bottom.
const HEAD: &str = "head";
const BRANCH: &str = "branch";
/// What to know before a push or after a switch.
const NOTES: [&str; 2] = ["note", "second note"];
const MESSAGE: &str = "message";
const ABOUT_MESSAGE: &str = "about the message";
const COMMIT: &str = "commit";
const RULE: &str = "rule";
const SEARCH: &str = "search";
const LINES: &str = "lines";
const CARD: &str = "card";

/// What an entry of a menu does.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Do(SourceControlAction),
    /// A command of Hex, for what asks for a name or shows a list.
    Run(&'static str),
    Search,
}

/// What Source Control shows and does.
pub struct SourceControlPanel {
    controller: SharedSourceControl,
    column: Column,
    /// The repository whose message is shown.
    message_of: Option<PathBuf>,
    /// The line of the message that has the caret.
    caret: usize,
    /// Somebody wanted to commit without a message.
    wants_message: bool,
    /// The field to search in is there.
    is_searching: bool,
    /// The lines with what each is about.
    made: Rc<Lines>,
    chosen: Option<usize>,
    /// The parts that are folded.
    closed: HashSet<Part>,
    stories: StoryBoard,
    /// What waits for a yes.
    waits: Option<SourceControlAction>,
    /// Why there is a card, and which one it is.
    card: Option<(Reason, u64)>,
    cards: u64,
    /// What the column and the lines were made from.
    saw: Option<u64>,
    listed: Option<(u64, i64)>,
    asks: Asks,
}

impl Default for SourceControlPanel {
    fn default() -> Self {
        Self::new(Rc::new(RefCell::new(SourceControl::default())))
    }
}

fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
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

impl SourceControlPanel {
    /// The panel of a controller that somebody else has too.
    #[must_use]
    pub fn new(controller: SharedSourceControl) -> Self {
        let mut panel = Self {
            controller,
            column: Column::default(),
            message_of: None,
            caret: 0,
            wants_message: false,
            is_searching: false,
            made: Rc::default(),
            chosen: None,
            closed: HashSet::from([Part::Stashes]),
            stories: StoryBoard::default(),
            waits: None,
            card: None,
            cards: 0,
            saw: None,
            listed: None,
            asks: Asks::default(),
        };
        panel.look();
        panel
    }

    #[must_use]
    pub const fn controller(&self) -> &SharedSourceControl {
        &self.controller
    }

    /// The caret goes into the commit message.
    pub fn type_message(&mut self) {
        self.asks.keyboard(MESSAGE);
    }

    /// Opens the field to search in and goes there.
    pub fn search(&mut self) {
        self.is_searching = true;
        self.asks.keyboard(SEARCH);
    }

    /// The search is over, and all lines are back.
    fn end_search(&mut self) {
        self.is_searching = false;
        self.controller.borrow_mut().set_filter(String::new());
        self.look();
        self.asks.keyboard(LINES);
    }

    /// Takes over what git and the user changed since the last look. True when something else is to be shown.
    fn look(&mut self) -> bool {
        let vcs = Rc::clone(&self.controller);
        let vcs = vcs.borrow();
        let mut is_new = false;
        if self.saw != Some(vcs.changes()) {
            self.saw = Some(vcs.changes());
            self.column = Column::of(&vcs);
            let repo = vcs.active_repository();
            if self.message_of.as_deref() != repo {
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
        if self.card.as_ref().map(|(reason, _)| reason) != reason.as_ref() {
            self.cards += 1;
            self.card = reason.map(|reason| (reason, self.cards));
        }
    }

    /// Asks before `action`, or shows what there is to say when it isn't asked about any more.
    fn ask_before(&mut self, action: Option<SourceControlAction>) {
        self.waits = action;
        let reason = Reason::of(&self.controller.borrow(), self.waits.as_ref());
        self.take_card(reason);
    }

    fn make_lines(&mut self, vcs: &SourceControl, now: NaiveDateTime) {
        let made = entries::lines(&Seen { vcs, closed: &self.closed, stories: self.stories.stories(), now });
        // What was chosen stays chosen, wherever its line is now.
        let chosen = self.chosen.and_then(|at| self.made.0.get(at)).map(|made| made.entry.clone());
        self.chosen = chosen.and_then(|entry| made.iter().position(|made| made.entry == entry));
        self.made = Rc::new(Lines(made));
    }

    /// Makes the lines again after the panel itself changed what they show.
    fn list_again(&mut self) {
        let vcs = Rc::clone(&self.controller);
        self.make_lines(&vcs.borrow(), now());
    }

    fn made(&self, at: usize) -> Option<&Made> {
        self.made.0.get(at)
    }

    /// What there is to say about the message, below it.
    fn about_message(&self, vcs: &SourceControl, draft: &str) -> Option<String> {
        if self.wants_message {
            return Some(NO_MESSAGE.to_owned());
        }
        column::too_long(draft, self.caret, vcs.message_lengths())
    }

    // --- What was pressed ---

    fn answered(&mut self, pressed: Pressed, ctx: &mut EventCtx) {
        let Some((reason, _)) = &self.card else { return };
        let then = reason.answer(pressed);
        self.waits = None;
        match then {
            Then::Nothing => {}
            Then::Do(action) => self.controller.borrow_mut().dispatch(action),
            Then::Try(action) => self.trigger_action(action, ctx),
            Then::CloseNotice => self.controller.borrow_mut().close_notice(),
        }
        // The question may be gone without anything else having changed.
        self.ask_before(self.waits.clone());
    }

    fn tool_pressed(&mut self, id: &str) {
        match id {
            column::SYNC => self.controller.borrow_mut().sync_pressed(),
            column::REFRESH => self.controller.borrow_mut().request_refresh_all(),
            _ => {
                if let Some(at) = self.column.tools.iter().position(|tool| tool.id == id) {
                    self.asks.menu(HEAD, at);
                }
            }
        }
    }

    fn offered(&mut self, offer: Offer, ctx: &mut EventCtx) {
        match offer {
            Offer::Clone => self.trigger_action(SourceControlAction::Clone, ctx),
            Offer::Initialize => {
                let folder = self.controller.borrow().first_root().map(PathBuf::from);
                if let Some(folder) = folder {
                    self.trigger_action(SourceControlAction::InitRepository { folder }, ctx);
                }
            }
        }
    }

    /// One of the buttons below the message.
    fn button_pressed(&mut self, id: &str, ctx: &mut EventCtx) {
        match id {
            column::COMMIT => self.commit(ctx),
            column::WAYS => self.asks.menu(COMMIT, 1),
            _ => {
                let repo = active(&self.controller.borrow()).map(|repository| repository.root.clone());
                if let Some((repo, operation)) = repo.zip(self.column.aborts) {
                    self.trigger_action(SourceControlAction::AbortOperation { repo, operation }, ctx);
                }
            }
        }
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

    fn fold(&mut self, at: usize) {
        let Some(Made { entry: Entry::Head(part), .. }) = self.made(at) else { return };
        let part = *part;
        if !self.closed.remove(&part) {
            self.closed.insert(part);
        }
        self.list_again();
    }

    fn line_taken(&mut self, at: usize, how: Taken, ctx: &mut EventCtx) {
        let Some(entry) = self.made(at).map(|made| made.entry.clone()) else { return };
        if entry == Entry::Older {
            // The arrow keys go on from the last commit into those that come.
            self.chosen = at.checked_sub(1);
            self.controller.borrow_mut().load_older_commits();
            return;
        }
        let Some(action) = entries::opened(&self.controller.borrow(), &entry) else { return };
        let compares = matches!(action, SourceControlAction::OpenDiff { .. });
        let is_commit = matches!(action, SourceControlAction::ShowCommit { .. } | SourceControlAction::StashShow { .. });
        self.trigger_action(action, ctx);
        let mut vcs = self.controller.borrow_mut();
        match how {
            Taken::Twice if compares => vcs.keep_comparison(),
            Taken::Twice if is_commit => vcs.keep_commit(),
            _ => {}
        }
    }

    fn icon_pressed(&mut self, at: usize, which: usize, ctx: &mut EventCtx) {
        if let Some(&tool) = self.made(at).and_then(|made| made.tools.get(which)) {
            self.use_tool(at, tool, ctx);
        }
    }

    fn use_tool(&mut self, at: usize, tool: Tool, ctx: &mut EventCtx) {
        let Some(entry) = self.made(at).map(|made| made.entry.clone()) else { return };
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
        let Some(at) = self.chosen else { return false };
        let has = |tool: &&Tool| self.made(at).is_some_and(|made| made.tools.contains(tool));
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

    /// Does what was asked for, after a question where something can be lost.
    pub fn trigger_action(&mut self, action: SourceControlAction, ctx: &mut EventCtx) {
        ctx.redraw();
        let is_commit = matches!(
            action,
            SourceControlAction::Commit { .. } | SourceControlAction::CommitThen { .. } | SourceControlAction::Amend { .. }
        );
        if is_commit && self.has_no_message() {
            self.wants_message = true;
            self.type_message();
            return;
        }
        let action = self.controller.borrow().with_all_if_none_staged(action);
        let is_settled = matches!(action, SourceControlAction::CommitAll { .. }) && !self.controller.borrow().asks_before_all();
        if !is_settled && question_before(&action).is_some() {
            self.ask_before(Some(action));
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

    // --- What goes on by itself ---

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
        let is_hidden = self.closed.contains(&Part::History) && vcs.filter().trim().is_empty();
        let has_history = vcs.graph().loading || is_of_it(vcs.graph().repo.as_ref()) || is_hidden;
        if !has_stashes {
            vcs.request_stashes(root.clone());
        }
        if !has_history {
            vcs.request_graph(root, None, super::GRAPH_COMMITS);
        }
    }

    /// Moves the suggested commits on, which are read once the changed files stand still. True when there are others.
    fn tick_stories(&mut self, ctx: &mut EventCtx, dt: f32) -> bool {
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
        }
        if signature.is_some() && self.stories.busy() {
            ctx.request_smooth();
        }
        has_changed
    }
}

impl ViewModel for SourceControlPanel {
    type Pick = Pick;

    fn build(&self, parts: &mut Parts) {
        let (column, vcs) = (&self.column, self.controller.borrow());
        parts.head(HEAD, "Source Control", column.tools.clone());
        if !column.branch.is_empty() {
            parts.row(BRANCH, column.row());
        }
        for (name, note) in NOTES.into_iter().zip(&column.notes) {
            parts.words(name, note, Tone::Neutral);
        }
        for offer in &column.offers {
            parts.actions(offer.part(), vec![offer.button()]);
        }
        if let Some(hint) = &column.message {
            let repo = vcs.active_repository();
            let draft = repo.map_or("", |repo| vcs.commit_draft_for(repo));
            let of = repo.map(|repo| repo.to_string_lossy()).unwrap_or_default();
            // Code is written in it too, and how long a line is can be seen.
            parts.area(MESSAGE, Area { text: draft, of: &of, hint, is_code: true, is_read_only: repo.is_none(), recalls: true });
            if let Some(about) = self.about_message(&vcs, draft) {
                parts.words(ABOUT_MESSAGE, about, Tone::Warning);
            }
        }
        let buttons = column.buttons();
        if !buttons.is_empty() {
            parts.actions(COMMIT, buttons);
            parts.rule(RULE);
        }
        if self.is_searching {
            let hint = "Search files, commits and stashes";
            parts.field(SEARCH, Field { hint, is_search: true, ..Field::new(vcs.filter()) });
        }
        let empty = if vcs.filter().trim().is_empty() { "" } else { "Nothing was found" };
        let made = Rc::clone(&self.made);
        parts.list(LINES, Rows::new(made).chosen(self.chosen).empty(empty).heads_apart());
        if let Some((reason, serial)) = &self.card {
            parts.notice(CARD, *serial, reason.takes_keyboard(), || reason.card());
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match (part, said) {
            (HEAD, Said::Pressed(id)) => self.tool_pressed(&id),
            (BRANCH, Said::Pressed(_)) => self.picked(Pick::Run("vcs.switch_branch"), ctx),
            (MESSAGE, Said::Typed(text)) => {
                self.wants_message &= text.trim().is_empty();
                self.controller.borrow_mut().set_commit_message(text);
            }
            (MESSAGE, Said::Left { is_up }) => {
                let mut vcs = self.controller.borrow_mut();
                if let Some(repo) = vcs.active_repository().map(PathBuf::from) {
                    vcs.recall_message(&repo, is_up);
                }
            }
            (COMMIT, Said::Pressed(id)) => self.button_pressed(&id, ctx),
            (SEARCH, Said::Typed(text)) => {
                self.controller.borrow_mut().set_filter(text);
                // The lines are those of the letter that is typed, not of the one before.
                self.look();
            }
            (LINES, Said::Chose(at)) => self.chosen = at,
            (LINES, Said::Took(at, how)) => self.line_taken(at, how, ctx),
            (LINES, Said::Switched(at)) => self.fold(at),
            (LINES, Said::Tool(at, which)) => self.icon_pressed(at, which, ctx),
            (CARD, Said::Answered(pressed)) => self.answered(pressed, ctx),
            (part, Said::Pressed(_)) => {
                if let Some(offer) = Offer::of(part) {
                    self.offered(offer, ctx);
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn caret_went(&mut self, _area: &'static str, line: usize) {
        self.caret = line;
    }

    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        let is_enter = matches!(key, Key::Enter | Key::KeypadEnter);
        let is_plain = !mods.primary() && !mods.alt && !mods.shift;
        match (spot, key) {
            // Ctrl+Alt+Enter commits too, as it does in VS Code.
            _ if is_enter && mods.primary() => self.commit(ctx),
            (_, Key::F) if mods.primary() && !mods.shift && !mods.alt && !self.made.0.is_empty() => self.search(),
            (Spot::Field(SEARCH), _) if is_enter || key == Key::Down => {
                let first = self.made.0.iter().position(|made| !matches!(made.entry, Entry::Head(_)));
                self.chosen = first.or(self.chosen);
                self.asks.keyboard(LINES);
                self.asks.reveal(LINES);
            }
            // The first press empties the field, and the second one ends the search.
            (Spot::Field(SEARCH), Key::Escape) if self.controller.borrow().filter().is_empty() => self.end_search(),
            (Spot::List(_), Key::Escape) if self.is_searching => self.end_search(),
            (Spot::List(_), Key::Space) if is_plain => return self.use_first(&[Tool::Stage, Tool::Unstage], ctx),
            (Spot::List(_), Key::Delete) if is_plain => return self.use_first(&[Tool::Discard, Tool::Drop], ctx),
            _ => return false,
        }
        true
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Pick> {
        let mut menu = MenuEntries::new();
        let vcs = self.controller.borrow();
        match part {
            HEAD | BRANCH => return self.more(),
            COMMIT if self.column.has_ways() => {
                if let Some(repository) = active(&vcs) {
                    menu_of(commit_menu(&repository.root, repository.has_remote, vcs.is_amending()), &mut menu);
                }
            }
            LINES => {
                if let Some(made) = at.and_then(|at| self.made(at)) {
                    menu_of(entries::menu(&vcs, self.stories.stories(), made), &mut menu);
                }
            }
            _ => {}
        }
        menu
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
    }

    /// What there is to know about a line, beyond what fits on it.
    fn tip(&self, _list: &'static str, at: usize) -> Option<String> {
        let vcs = self.controller.borrow();
        match &self.made(at)?.entry {
            Entry::Head(_) | Entry::Older => None,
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

    fn passed(&mut self, ctx: &mut EventCtx, dt: f32) -> bool {
        self.controller.borrow_mut().pump();
        self.ask_for_the_rest();
        let has_looked = self.look();
        self.tick_stories(ctx, dt) || has_looked
    }
}
