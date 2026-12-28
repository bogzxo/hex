//! The designer of layouts: a bar of commands, the Hierarchy at the left, the screen in the middle, the Inspector at the right,
//! and a line at the foot that says how it stands. Everything it shows is the code of the layout, and everything it does is an
//! edit of that code, made by the HIDL server.
//!
//! [`Designer`] names what there is to see and hears what somebody does, and the controls are those of Horizon UI. The host (the
//! app) keeps the editor and the file. It gives the designer the text of the editor with [`Designer::sync_text`], writes back what
//! was changed here when [`DesignerAction::TextChanged`] says so, and does the rest of what [`Designer::drain_actions`] gives it.
//!
//! A layout of a folder that nobody trusts is drawn from its text and no code of it runs. A trusted one is built by the engine
//! into a [`Ui`](horizon_ui::Ui) of its own, which is drawn and asked where things are and never given input.

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec2;
use horizon_input::{Key, Modifiers};
use horizon_text::TextDocument;
use horizon_ui::board::{Board, BoardLink};
use horizon_ui::controls::Tool;
use horizon_ui::menus::MenuEntries;
use horizon_ui::view::{Asks, Field, Parts, Said, Side, Spot, View, ViewModel};
use horizon_ui::{Action, EmptyState, EventCtx};
use serde_json::Value;

use super::service::{Change, ServiceModel, ServiceRequest};
use super::session::{DesignerSession, Notice, SyncOutcome, Trust};
use super::thumb::Thumbnails;
use super::values::Literal;
use super::wire::{WirePosition, WireValue};
use super::{arrange, catalog, inspector, placing, preview, values};

mod arranging;
mod bar;
mod canvas;
mod moving;
mod page;
#[cfg(test)]
mod served;
#[cfg(test)]
mod tests;
mod tree;
mod wiring;
mod writing;

use arranging::Backdrop;
pub use bar::{Command, Pick};
use canvas::Shown;
use page::{Group, Typing};

const BAR: &str = "bar";
const KEY: &str = "key";
const TREE_HEAD: &str = "hierarchy";
const FILTER: &str = "filter";
const TREE: &str = "tree";
const BOARD: &str = "board";
const EMPTY: &str = "empty";
const PAGE: &str = "inspector";
const OVER: &str = "over";
const FOOT: &str = "foot";

/// How wide the Hierarchy and the Inspector are.
const TREE_WIDE: f32 = 230.0;
const PAGE_WIDE: f32 = 300.0;
/// What the canvas has beside them at least. In a view that has no room for that they open over it.
const BOARD_LEAST: f32 = 420.0;
/// How long a line at the foot stays that only says what happened.
const STAYS: f32 = 6.0;
/// Steps of the same value that are closer than this belong together.
const TOGETHER: f32 = 0.8;

/// The designer as a widget.
pub type DesignerView = View<Designer>;

/// What the designer wants of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum DesignerAction {
    /// The code is another one now, see [`Designer::push_to`].
    TextChanged,
    /// Show this place of the code in the editor. Both are counted from 0, the column in bytes.
    ShowSource { line: usize, column: usize },
    /// Another part is chosen, and its code is at this place. The caret of the editor goes there without the keyboard. Only said
    /// while the designer [follows](Designer::set_follow_caret) the caret.
    SelectionAt { line: usize, column: usize },
    /// Somebody wants to see the layout as the program draws it, which needs a trusted folder.
    RequestTrust,
    /// Code for the clipboard.
    CopyText(String),
    /// Save the layout and run the program with the debugger.
    DebugLayout,
    /// Save the layout and run the program.
    RunLivePreview,
}

/// Changes that are one step of the history as long as they go on.
#[derive(Clone, Debug)]
struct Step {
    what: String,
    gesture: u64,
    at: Instant,
    /// It lasts until somebody is done with it, such as a field that is typed into, and not only for a moment.
    is_open: bool,
}

/// The designer of one layout. See the [module](self).
pub struct Designer {
    session: DesignerSession,
    actions: Vec<DesignerAction>,
    asks: Asks,
    shown: RefCell<Shown>,
    /// What was said last, and for how long it has been there.
    notice: Option<(Notice, f32)>,
    /// There is no room for the lists beside the canvas.
    is_narrow: bool,
    /// The list that is open over it then.
    open: Option<Side>,

    link: BoardLink,
    grid: Option<f32>,
    smart_guides: bool,
    backdrop: Backdrop,
    /// It is drawn from its text although its code may run.
    is_text_only: bool,
    /// Parts that the pointer goes through on the canvas, and parts that it doesn't show.
    locked: HashSet<String>,
    hidden: HashSet<String>,

    /// The words that the Hierarchy is searched for.
    filter: String,
    collapsed: HashSet<String>,
    /// What was chosen before the press that may become a drag.
    before: Option<Vec<String>>,
    /// The part that goes with the pointer.
    carried: Option<String>,
    /// What is wrong with the name that somebody types.
    wrong_name: Option<String>,

    /// The parts of the Inspector that are closed, and those that show all of their values.
    folded: HashSet<Group>,
    whole: HashSet<Group>,
    typing: Option<Typing>,
    /// The language key that is renamed, and its new name as far as it is typed.
    key: Option<(String, String)>,

    step: Option<Step>,
    gestures: u64,
    /// What was copied last, as code.
    clipboard: Option<String>,

    /// What the HIDL server said about the layout, and what waits to be asked of it.
    wire: ServiceModel,
    pending_since: Option<Instant>,
    revision_seen: (u64, Instant),
    /// The changes the server is asked for after the one it is making.
    waiting: VecDeque<Change>,
    /// The id of what was pasted, which is chosen when the tree with it is there.
    made: Option<String>,
    follow_caret: bool,
    last_caret: Option<WirePosition>,
    announced: Vec<String>,
    thumbs: RefCell<Thumbnails>,
    thumb_wanted: RefCell<Vec<String>>,
    thumb_roots: Vec<PathBuf>,
}

impl Designer {
    pub fn new(session: DesignerSession) -> Self {
        Self {
            session,
            actions: Vec::new(),
            asks: Asks::default(),
            shown: RefCell::default(),
            notice: None,
            is_narrow: false,
            open: None,
            link: BoardLink::default(),
            grid: None,
            smart_guides: true,
            backdrop: Backdrop::default(),
            is_text_only: false,
            locked: HashSet::new(),
            hidden: HashSet::new(),
            filter: String::new(),
            collapsed: HashSet::new(),
            before: None,
            carried: None,
            wrong_name: None,
            folded: HashSet::from([Group::When, Group::Motion]),
            whole: HashSet::new(),
            typing: None,
            key: None,
            step: None,
            gestures: 0,
            clipboard: None,
            wire: ServiceModel::default(),
            pending_since: None,
            revision_seen: (0, Instant::now()),
            waiting: VecDeque::new(),
            made: None,
            follow_caret: false,
            last_caret: None,
            announced: Vec::new(),
            thumbs: RefCell::default(),
            thumb_wanted: RefCell::default(),
            thumb_roots: Vec::new(),
        }
    }

    /// The designer of some code. `path` is the file it is in, if it is in one. Layouts that a trusted one includes are read from
    /// its folder.
    pub fn open(text: impl Into<String>, path: Option<PathBuf>, trust: Trust) -> Self {
        Self::new(DesignerSession::open(text, path, trust))
    }

    pub const fn session(&self) -> &DesignerSession {
        &self.session
    }

    /// For the host to change the session itself. What the methods of the designer do also tells the host what came of it.
    pub const fn session_mut(&mut self) -> &mut DesignerSession {
        &mut self.session
    }

    /// The parts as the language server answered them.
    #[cfg(test)]
    pub(crate) fn server_tree(&self) -> Option<&super::wire::LayoutTree> {
        self.wire.tree()
    }

    /// Whether [`Self::drain_actions`] has something.
    pub const fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    /// What it wants of the app since the last call, in order.
    pub fn drain_actions(&mut self) -> Vec<DesignerAction> {
        std::mem::take(&mut self.actions)
    }

    /// What the line at its foot says about what happened last.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref().map(|(notice, _)| notice)
    }

    /* The document of the editor */

    /// Takes the text of the editor if it is another one now. What somebody is in the middle of ends with that.
    pub fn pull_from(&mut self, document: &TextDocument) -> SyncOutcome {
        let outcome = self.session.pull_from(document);
        self.took(&outcome);
        outcome
    }

    /// The same for a host that has the document elsewhere.
    pub fn sync_text(&mut self, text: &str) -> SyncOutcome {
        let outcome = self.session.sync_text(text);
        self.took(&outcome);
        outcome
    }

    fn took(&mut self, outcome: &SyncOutcome) {
        if *outcome != SyncOutcome::Unchanged {
            (self.typing, self.step, self.key, self.notice) = (None, None, None, None);
        }
    }

    /// Writes the code into the document of the editor, as one change. Says whether that is another one now.
    pub fn push_to(&mut self, document: &mut TextDocument) -> bool {
        self.session.push_to(document)
    }

    /* Commands */

    /// Whether the code of the layout may run, which is so in a trusted folder.
    pub fn set_trust(&mut self, trust: Trust) {
        self.session.set_trust(trust);
    }

    pub const fn trust(&self) -> Trust {
        self.session.trust()
    }

    /// Whether the engine builds it: it may, and nobody chose to see the text alone.
    fn runs(&self) -> bool {
        self.trust() == Trust::Trusted && !self.is_text_only
    }

    pub fn undo(&mut self) -> bool {
        let label = self.session.undo_label().map(str::to_owned);
        self.goes_back(DesignerSession::undo, "Undo", label)
    }

    pub fn redo(&mut self) -> bool {
        let done = self.goes_back(DesignerSession::redo, "Redo", None);
        if done && let Some(label) = self.session.undo_label().map(str::to_owned) {
            self.say(&format!("Redo: {label}"), false);
        }
        done
    }

    fn goes_back(&mut self, go: impl FnOnce(&mut DesignerSession) -> bool, how: &str, label: Option<String>) -> bool {
        (self.typing, self.step) = (None, None);
        let before = self.session.revision();
        let done = go(&mut self.session);
        self.finish(before);
        if done && let Some(label) = label {
            self.say(&format!("{how}: {label}"), false);
        }
        done
    }

    /// Adds a component of a kind: into the chosen one if it holds others, beside it otherwise.
    pub fn add(&mut self, kind: &str) -> Option<String> {
        if !catalog::is_known_kind(kind) {
            self.say(&format!("Unknown component type {kind}"), true);
            return None;
        }
        let parent = self.takes_new_ones();
        let name = self.session.shape().unique_name(kind);
        let starts_with = catalog::starting_properties(kind).into_iter();
        let properties = starts_with.map(|(key, written)| {
            let value = inspector::local_to_wire(&written, &key, None);
            (key, value)
        });
        let properties = properties.collect();
        let change = Change::Add { kind: kind.to_owned(), name: name.clone(), parent, index: None, properties };
        self.change(change).then_some(name)
    }

    /// What a new part goes into: the chosen one, or what that is in.
    fn takes_new_ones(&self) -> Option<String> {
        let part = self.session.primary()?;
        let holds = catalog::takes_new_parts(&part.kind);
        if holds { Some(part.name.clone()) } else { part.parent().map(str::to_owned) }
    }

    pub fn delete_selection(&mut self) {
        let names = self.session.selection().to_vec();
        if !names.is_empty() {
            self.change(Change::Delete { names });
        }
    }

    /// Copies the selected component with what is in it, next to it.
    pub fn duplicate_selection(&mut self) {
        let Some(part) = self.session.primary() else {
            return;
        };
        let (name, parent) = (part.name.clone(), part.parent().map(str::to_owned));
        let Some(code) = self.code_of(&name) else {
            self.say(NOT_READ, false);
            return;
        };
        let siblings = self.session.shape().children_of(parent.as_deref());
        let index = siblings.take_while(|sibling| sibling.name != name).count() + 1;
        let label = format!("duplicate {name}");
        self.change(Change::Paste { code, parent, index: Some(index), label });
    }

    pub fn zoom_in(&mut self) {
        self.link.zoom_in();
    }

    pub fn zoom_out(&mut self) {
        self.link.zoom_out();
    }

    /// All of the screen in sight.
    pub fn zoom_fit(&mut self) {
        self.link.fit();
    }

    /// Shows where the selected component is written.
    pub fn show_source(&mut self) {
        let chosen = self.session.primary().map(|part| part.name.clone());
        let (line, column) = chosen.and_then(|name| self.place_of(&name)).unwrap_or_default();
        self.actions.push(DesignerAction::ShowSource { line, column });
    }

    /// Shows where the error is in code that has one.
    fn show_fault(&mut self) {
        let (line, column) = self.fault_at().unwrap_or_default();
        self.actions.push(DesignerAction::ShowSource { line, column });
    }

    /// Tells the app of a change that was made here, and says what the session has to say about it.
    fn finish(&mut self, before: u64) {
        // What an ordinary edit did can be seen.
        self.session.take_notice();
        if self.session.revision() != before && !self.actions.contains(&DesignerAction::TextChanged) {
            self.actions.push(DesignerAction::TextChanged);
        }
    }

    /// The gesture that a change belongs to: that of the last one if it was about the same and is still going on.
    fn gesture(&mut self, what: &str, is_open: bool) -> u64 {
        let now = Instant::now();
        if let Some(step) = &mut self.step
            && step.what == what
            && (step.is_open || now.duration_since(step.at).as_secs_f32() < TOGETHER)
        {
            step.at = now;
            return step.gesture;
        }
        self.gestures += 1;
        self.step = Some(Step { what: what.to_owned(), gesture: self.gestures, at: now, is_open });
        self.gestures
    }

    /// Says something at the foot. What only says that something is done goes away by itself.
    fn say(&mut self, text: &str, is_error: bool) {
        self.notice = Some((Notice { text: text.to_owned(), is_error }, 0.0));
    }

    /// Chooses these from now on.
    fn choose(&mut self, names: Vec<String>) {
        if names != self.session.selection() {
            self.typed_all();
            self.step = None;
            self.session.select_these(names);
        }
    }

    fn close_over(&mut self) -> bool {
        self.open.take().is_some()
    }

    /* Keys */

    /// The keys that do the same wherever the keyboard is in the designer.
    fn key_everywhere(&mut self, spot: Spot, key: Key, mods: Modifiers) -> bool {
        let (primary, shift) = (mods.primary(), mods.shift);
        let is_in_field = matches!(spot, Spot::Field(_));
        match key {
            Key::Z if primary && shift && !is_in_field => self.redo(),
            Key::Z if primary && !is_in_field => self.undo(),
            Key::Y if primary && !is_in_field => self.redo(),
            Key::F if primary => return self.search(),
            Key::F5 if primary => {
                self.actions.push(DesignerAction::RunLivePreview);
                true
            }
            Key::F5 => {
                self.actions.push(DesignerAction::DebugLayout);
                true
            }
            Key::Escape if spot == Spot::Field(KEY) || spot == Spot::Bar(KEY) => {
                self.key = None;
                self.asks.keyboard(BOARD);
                true
            }
            Key::Escape if spot == Spot::Field(FILTER) && !self.filter.is_empty() => {
                self.filter.clear();
                true
            }
            Key::Escape if self.open.is_some() => {
                self.asks.keyboard(BOARD);
                return self.close_over();
            }
            _ => return false,
        };
        true
    }

    /// Puts the caret in the field that searches the Hierarchy.
    fn search(&mut self) -> bool {
        if self.is_narrow {
            self.open = Some(Side::Left);
        }
        self.asks.keyboard(FILTER);
        true
    }

    /// The keys that do something with the selected components.
    fn key_of_parts(&mut self, key: Key, mods: Modifiers) -> bool {
        let (primary, shift) = (mods.primary(), mods.shift);
        match key {
            Key::RightBracket if primary => self.reorder_selection(true, shift),
            Key::LeftBracket if primary => self.reorder_selection(false, shift),
            Key::G if primary => self.group_selection(if shift { "panel" } else { "stack" }),
            Key::D if primary => self.duplicate_selection(),
            Key::L if primary => self.toggle_lock_selection(),
            Key::C if primary => self.copy_out(false),
            Key::X if primary => self.copy_out(true),
            Key::V if primary => self.paste(None),
            Key::Delete | Key::Backspace if !primary => self.delete_selection(),
            Key::F2 => return self.begin_rename(),
            _ => return false,
        }
        true
    }

    /* What is empty */

    /// What stands in place of the canvas when there is nothing to draw.
    fn nothing(&self) -> Option<EmptyState> {
        if !self.session.is_layout() {
            let says = "A layout file must start with the keyword \"layout\".";
            return Some(EmptyState::new(ICON, "Not a layout file", says).with_button("Show in Code"));
        }
        if !self.session.shape().parts.is_empty() || self.shown.borrow().live.is_some() {
            return None;
        }
        Some(if self.is_broken() {
            EmptyState::new(ICON, "Syntax error", self.fault_in_words()).with_button("Go to Line")
        } else if self.session.is_read() {
            EmptyState::new(ICON, "Empty layout", "Add a stack to arrange components in a row or column.")
                .with_button("Add Stack")
                .with_button("Add Component...")
        } else if self.session.path().is_none_or(is_in_project) {
            EmptyState::new(ICON, "Loading layout", "")
        } else {
            let says = "The designer requires a project. No project.hor in this folder or its parents.";
            EmptyState::new(ICON, "Not in a project", says).with_button("Show in Code")
        })
    }

    /// A button in place of the canvas was pressed.
    fn begin(&mut self, at: usize) {
        let is_empty = self.session.is_layout() && self.session.is_read() && !self.is_broken();
        match at {
            _ if self.is_broken() => self.show_fault(),
            _ if !is_empty => self.show_source(),
            0 => {
                let _ = self.add("stack");
            }
            _ => self.open_menu_of(bar::ADD),
        }
    }
}

const ICON: &str = "layout";

/// Said when something needs the tree of the server before there is one.
const NOT_READ: &str = "The layout is still loading";

/// Whether a file is in a folder with a `project.hor`, whose tools read it.
pub fn is_in_project(path: &std::path::Path) -> bool {
    path.ancestors().any(|folder| folder.join("project.hor").is_file())
}

impl ViewModel for Designer {
    type Pick = Pick;

    fn build(&self, parts: &mut Parts) {
        self.refresh();
        parts.tools(BAR, self.bar());
        if let Some((from, to)) = &self.key {
            let tools = vec![Tool::new(bar::RENAME, "Rename All"), Tool::new(bar::CANCEL, "Cancel")];
            let label = format!("New name of ${from}");
            parts.field(KEY, Field { label: &label, is_code: true, tools, ..Field::new(to) });
        }
        parts.below();
        if !self.is_narrow {
            self.hierarchy(parts);
            parts.beside(TREE_WIDE);
        }
        if let Some(says) = self.nothing() {
            parts.own(EMPTY, None, EmptyState::default, |shown| {
                if (&shown.title, &shown.description) != (&says.title, &says.description) {
                    *shown = says;
                }
            });
        } else {
            let page = self.board_page();
            parts.own(BOARD, None, || Board::new(self.link.clone()), |board| board.show(page));
        }
        if !self.is_narrow {
            parts.aside(PAGE_WIDE);
            parts.details(PAGE, self.page());
        }
        match self.open {
            Some(side @ Side::Left) => {
                parts.over(OVER, side, TREE_WIDE);
                self.hierarchy(parts);
            }
            Some(side @ Side::Right) => {
                parts.over(OVER, side, PAGE_WIDE);
                parts.details(PAGE, self.page());
            }
            None => {}
        }
        let (says, tone, tools) = self.foot();
        parts.status(FOOT, says, tone, tools);
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (BAR | FOOT, Said::Pressed(id)) => self.press(&id),
            (KEY, Said::Typed(text)) => {
                if let Some((_, to)) = &mut self.key {
                    *to = text;
                }
            }
            (KEY, Said::Pressed(id)) if id == bar::CANCEL => self.key = None,
            (KEY, Said::Pressed(_) | Said::Entered) => self.rename_key(),
            (FILTER, Said::Typed(text)) => {
                self.filter = text;
                self.asks.top(TREE);
            }
            (FILTER, Said::Entered) => self.asks.keyboard(TREE),
            (TREE, said) => self.tree_says(said),
            (BOARD, Said::Own(_)) => self.board_says(),
            (PAGE, Said::Details(event)) => self.page_says(event),
            (EMPTY, Said::Own(Action::Selected(at))) => self.begin(at),
            (OVER, Said::Beside) => {
                self.close_over();
            }
            _ => {}
        }
        self.announce_selection();
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        let is_among_parts = matches!(spot, Spot::List(_) | Spot::Own(BOARD | EMPTY));
        let is_done = self.key_everywhere(spot, key, mods) || is_among_parts && self.key_of_parts(key, mods);
        if is_done {
            self.announce_selection();
        }
        is_done
    }

    fn sized(&mut self, size: Vec2) -> bool {
        let is_narrow = size.x < TREE_WIDE + PAGE_WIDE + BOARD_LEAST;
        if is_narrow == self.is_narrow {
            return false;
        }
        (self.is_narrow, self.open) = (is_narrow, None);
        true
    }

    fn carries(&self, _list: &'static str, line: usize) -> Option<String> {
        self.name_in(line).filter(|_| self.filter.trim().is_empty())
    }

    fn lands_at(&self, _list: &'static str, over: Option<(usize, f32)>, _copies: bool) -> Option<horizon_ui::lists::Landing> {
        self.lands_in_tree(over)
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Pick> {
        match part {
            BAR => at.and_then(|at| self.bar().into_iter().nth(at)).map_or_else(MenuEntries::new, |tool| self.menu_of(&tool.id)),
            TREE | BOARD => self.menu_of_parts(),
            EMPTY => self.menu_of(bar::ADD),
            _ => MenuEntries::new(),
        }
    }

    fn picked(&mut self, pick: Pick, _ctx: &mut EventCtx) {
        self.does(pick);
        self.announce_selection();
    }

    fn tip(&self, _list: &'static str, line: usize) -> Option<String> {
        self.tip_of_line(line)
    }

    fn passed(&mut self, _ctx: &mut EventCtx, dt: f32) -> bool {
        let Some((notice, age)) = &mut self.notice else {
            return false;
        };
        *age += dt;
        let is_over = !notice.is_error && *age > STAYS;
        if is_over {
            self.notice = None;
        }
        is_over
    }
}
