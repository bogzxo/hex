//! The window Languages and Tools: the languages at the left, and at the right what the chosen one is run, checked, debugged and
//! formatted with. What is missing says what it is good for and which command puts it there.

use std::collections::BTreeSet;
use std::rc::Rc;

use horizon_input::{Key, Modifiers};
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page, PageRow};
use horizon_ui::lists::ListLine;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{EventCtx, Variant};

use super::installs::{How, Install};
use super::{Changes, Known, Language, Part, Slot, State, all, says};
use crate::tools::catalog::ServerCatalog;
use crate::tools::setup_flow::{Found, Step};

const SEARCH: &str = "search";
const LIST: &str = "list";
const PAGE: &str = "page";
const FOOT: &str = "foot";

/// How wide the list is.
const LEFT: f32 = 290.0;
/// So many of the last lines of a program stand below its row.
const LINES: usize = 10;

const AGAIN: &str = "again";
const INSTALL: &str = "install:";
const STOP: &str = "stop:";
const COPY: &str = "copy:";
const PAGE_OF: &str = "page:";
const CHANGE: &str = "change:";
const USUAL: &str = "usual:";
const TRUST: &str = "trust:";
const TURN_ON: &str = "turn on:";

/// What somebody wants, for the program to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wants {
    CheckAgain,
    Install { part: String, steps: Vec<Step> },
    /// Ends an installation, or takes one that waits out of the line.
    Stop(String),
    Copy(String),
    OpenPage(String),
    /// Asks for another program, for the settings.
    Change(Changes),
    /// Takes the one of the settings away again.
    TakeUsual(Changes),
    /// Asks whether the folder is trusted, for this server.
    Trust(String),
    TurnOn(String),
}

/// What the window shows. The program fills it anew when something of it is another.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub catalog: Option<ServerCatalog>,
    pub found: Option<Rc<Found>>,
    pub is_looking: bool,
    pub installs: Vec<Install>,
    /// The servers that are turned off.
    pub off: BTreeSet<String>,
    /// The programs that the settings name.
    pub chosen_by_hand: Vec<Changes>,
}

#[derive(Default)]
pub struct Languages {
    shown: Shown,
    all: Vec<(Language, Vec<Part>)>,
    query: String,
    lines: Rc<Vec<ListLine>>,
    /// The language of each line, `None` for the names of the groups.
    stand_for: Vec<Option<String>>,
    chosen: Option<String>,
    /// Somebody chose it, so that what is found later doesn't choose another one.
    is_by_hand: bool,
    wants: Vec<Wants>,
    asks: Asks,
}

pub type LanguagesView = View<Languages>;

impl Languages {
    pub fn show(&mut self, shown: Shown) {
        self.shown = shown;
        self.all = self.shown.catalog.as_ref().map(all).unwrap_or_default().into_iter().map(|language| (language, Vec::new())).collect();
        let Shown { catalog, found, off, .. } = &self.shown;
        if let Some(catalog) = catalog {
            let is_off = |server: &str| off.contains(server);
            let known = Known { catalog, found: found.as_deref(), is_off: &is_off };
            for (language, parts) in &mut self.all {
                *parts = language.parts(known);
            }
        }
        self.list();
    }

    /// Shows the language that has this server.
    pub fn choose_server(&mut self, server: &str) {
        let id = self.all.iter().find(|(language, _)| language.has_server(server)).map(|(language, _)| language.id.clone());
        if id.is_some() {
            (self.chosen, self.is_by_hand) = (id, true);
            self.query.clear();
            self.list();
            self.asks.reveal(LIST);
        }
    }

    /// Lets the window choose the language again.
    pub fn choose_none(&mut self) {
        (self.chosen, self.is_by_hand) = (None, false);
        self.query.clear();
        self.list();
    }

    pub const fn has_wants(&self) -> bool {
        !self.wants.is_empty()
    }

    pub fn take_wants(&mut self) -> Vec<Wants> {
        std::mem::take(&mut self.wants)
    }

    fn files_in_folder(&self, language: &Language) -> usize {
        self.shown.catalog.as_ref().zip(self.shown.found.as_deref()).map_or(0, |(catalog, found)| language.files_in(catalog, found))
    }

    fn install_of(&self, part: &str) -> Option<&Install> {
        self.shown.installs.iter().find(|install| install.part == part)
    }

    /// What its line says at the right.
    fn mark(&self, language: &Language, parts: &[Part], is_in_folder: bool) -> Option<(String, Tone)> {
        let installs = || parts.iter().filter_map(|part| self.install_of(&part.id));
        if installs().any(|install| install.how == How::AtWork) {
            return Some(("installing".to_owned(), Tone::Neutral));
        }
        if installs().any(|install| matches!(install.how, How::Failed(_))) {
            return Some(("failed".to_owned(), Tone::Danger));
        }
        let missing = parts.iter().filter(|part| part.state.is_missing()).count();
        // Nobody misses a program for the odd JSON file, so that isn't said in amber.
        if is_in_folder && language.is_run() {
            if missing > 0 {
                return Some((format!("{missing} missing"), Tone::Warning));
            }
            let waits = parts.iter().any(|part| part.state == State::WaitsForTrust);
            return waits.then(|| ("not trusted".to_owned(), Tone::Warning));
        }
        let first = parts.first()?;
        first.state.is_missing().then(|| ("not installed".to_owned(), Tone::Neutral))
    }

    /// The lines again. What is chosen stays, or is what somebody would look for first.
    fn list(&mut self) {
        let Some(catalog) = &self.shown.catalog else { return };
        let query = self.query.trim();
        let fits = self.all.iter().filter(|(language, _)| query.is_empty() || language.goes_with(query, catalog));
        let (mut here, mut others): (Vec<_>, Vec<_>) = fits.map(|(language, parts)| (self.files_in_folder(language), language, parts)).partition(|(files, ..)| *files > 0);
        // What the folder is written in comes before what lies beside it.
        here.sort_by_key(|(files, language, _)| (!language.is_run(), std::cmp::Reverse(*files)));
        others.sort_by_key(|(_, language, _)| language.name.to_lowercase());
        let mut lines = Vec::new();
        let mut stand_for = Vec::new();
        for (name, group) in [("In this folder", &here), ("Others", &others)] {
            if group.is_empty() {
                continue;
            }
            // Without a folder there is only one group, which needs no name.
            if !here.is_empty() {
                lines.push(ListLine { name: name.to_owned(), is_label: true, ..ListLine::default() });
                stand_for.push(None);
            }
            for (files, language, parts) in group {
                let says = self.mark(language, parts, *files > 0).into_iter().collect();
                lines.push(ListLine { name: language.name.clone(), says, ..ListLine::default() });
                stand_for.push(Some(language.id.clone()));
            }
        }
        let is_there = self.chosen.is_some() && stand_for.contains(&self.chosen);
        if !is_there || !self.is_by_hand {
            let needs_something = here.iter().find(|(_, language, parts)| language.is_run() && parts.iter().any(|part| part.state.is_missing()));
            let first = needs_something.or(here.first()).or(others.first());
            self.chosen = first.map(|(_, language, _)| language.id.clone());
        }
        (self.lines, self.stand_for) = (Rc::new(lines), stand_for);
    }

    fn page(&self) -> Page {
        let Some((language, parts)) = self.all.iter().find(|(language, _)| Some(&language.id) == self.chosen.as_ref()) else { return Page::default() };
        let mut page = Page::new(&*language.id, &*language.name, says(parts));
        let again = Tool::new(AGAIN, if self.shown.is_looking { "Checking..." } else { "Check Again" }).with_variant(Variant::Secondary);
        page.tools.push(Tool { is_off: self.shown.is_looking, ..again });
        let is_of_folder = |part: &&Part| matches!(part.slot, Slot::Folder(_));
        page.blocks.extend(parts.iter().filter(|part| !is_of_folder(part)).map(|part| Block::Row(self.row(part))));
        if parts.iter().any(|part| is_of_folder(&part)) {
            page.blocks.push(Block::section("For this folder"));
            page.blocks.extend(parts.iter().filter(is_of_folder).map(|part| Block::Row(self.row(part))));
        }
        page
    }

    fn row(&self, part: &Part) -> PageRow {
        let id = &part.id;
        let value = |says: &str, tone: Option<Tone>, place: &str| {
            PageRow::new(&**id, &*part.label, Holds::Value { says: says.to_owned(), tone, place: place.to_owned() })
        };
        if let Some(install) = self.install_of(id) {
            return self.install_row(install, &value);
        }
        let mut row = match &part.state {
            State::Looking => value("looking...", Some(Tone::Neutral), ""),
            State::OfHex => value(&part.name, None, "a part of Hex"),
            State::Here { place } => value(&part.name, None, place),
            State::NotYet => value(&part.name, Some(Tone::Neutral), ""),
            State::ComesWith => value(&format!("comes with {}", part.name), Some(Tone::Neutral), ""),
            State::Off => {
                let row = value("off", Some(Tone::Neutral), "");
                let Some(Changes::Server(server)) = &part.can_change else { return row };
                return row.with_tool(Tool::new(format!("{TURN_ON}{server}"), "Turn On"));
            }
            State::WaitsForTrust => {
                let row = value("waits, this folder isn't trusted", Some(Tone::Warning), "").with_below(vec![Block::words(&*part.good_for)]);
                return row.with_tool(Tool::new(format!("{TRUST}{id}"), "Trust the Folder...").with_variant(Variant::Secondary));
            }
            State::TooOld { at_least } => value(&format!("{} is too old, it takes {at_least} or later", part.name), Some(Tone::Warning), ""),
            State::DoesNotRun => value(&format!("{} is there and doesn't run", part.name), Some(Tone::Warning), ""),
            State::Missing if matches!(part.slot, Slot::Folder(_)) => value(&part.name, Some(Tone::Warning), ""),
            State::Missing => value("missing", Some(Tone::Warning), ""),
            State::CouldBeHere => value(&part.name, Some(Tone::Neutral), ""),
        };
        if part.state.is_missing() || part.state == State::CouldBeHere {
            row = row.with_below(Self::help(part, part.button));
        }
        if let Some(changes) = &part.can_change {
            let is_by_hand = self.shown.chosen_by_hand.contains(changes);
            row = row.changed(is_by_hand).with_tool(Tool::new(format!("{CHANGE}{id}"), "Change..."));
            if is_by_hand {
                row = row.with_tool(Tool::new(format!("{USUAL}{id}"), "Use the Usual One"));
            }
        }
        row
    }

    /// What a missing part is good for, the commands that put it there and the button that runs them.
    fn help(part: &Part, button: &str) -> Vec<Block> {
        let mut blocks = vec![Block::words(&*part.good_for)];
        let mut install = (!part.steps.is_empty()).then(|| Tool::new(format!("{INSTALL}{}", part.id), button).with_variant(Variant::Primary));
        let last = part.steps.len().saturating_sub(1);
        for (at, step) in part.steps.iter().enumerate() {
            let Some(line) = step.line() else { continue };
            let mut tools = vec![copies(&part.id, line)];
            if at == last {
                tools.extend(install.take());
            }
            blocks.push(Block::Command { text: line.to_owned(), tools });
        }
        blocks.extend(install.map(|install| Block::Tools(vec![install])));
        if let Some(page) = &part.page {
            blocks.push(Block::quiet("Hex can't install it on this computer. Its page says how."));
            blocks.push(Block::Tools(vec![Tool::link(format!("{PAGE_OF}{page}"), &**page)]));
        }
        blocks
    }

    fn install_row(&self, install: &Install, value: &dyn Fn(&str, Option<Tone>, &str) -> PageRow) -> PageRow {
        let id = &install.part;
        let output = |lines: usize| {
            let from = install.said.len().saturating_sub(lines);
            (!install.said.is_empty()).then(|| Block::Output(install.said[from..].join("\n")))
        };
        let cancel = || Tool::new(format!("{STOP}{id}"), "Cancel").with_variant(Variant::Secondary);
        match &install.how {
            How::Waits => {
                let first = self.shown.installs.iter().find(|install| install.how == How::AtWork).map(Install::at_work);
                value("waits until the other installation is done", Some(Tone::Neutral), &first.unwrap_or_default()).with_tool(cancel())
            }
            How::AtWork => {
                let (says, share) = install.progress().map_or_else(|| (String::new(), None), |(says, share)| (says, Some(share)));
                let mut below = vec![Block::Progress { says, share }];
                below.extend(output(LINES));
                let row = value(&install.at_work(), None, "").with_below(below);
                // A download from GitHub is over soon and can't be ended.
                if install.progress().is_some() { row } else { row.with_tool(cancel()) }
            }
            How::Failed(_) => {
                let mut below = vec![Block::words(install.why())];
                below.extend(output(LINES * 2));
                let again = Tool::new(format!("{INSTALL}{id}"), "Try Again").with_variant(Variant::Secondary);
                let close = Tool::new(format!("{STOP}{id}"), "Leave It");
                let line = install.steps.get(install.at).and_then(Step::line);
                match line {
                    Some(line) => below.push(Block::Command { text: line.to_owned(), tools: vec![copies(id, line), close, again] }),
                    None => below.push(Block::Tools(vec![again, close])),
                }
                value("could not be installed", Some(Tone::Danger), "").with_below(below)
            }
        }
    }

    fn part(&self, id: &str) -> Option<&Part> {
        self.all.iter().flat_map(|(_, parts)| parts).find(|part| part.id == id)
    }

    fn pressed(&mut self, button: &str) {
        let wants = if button == AGAIN {
            Some(Wants::CheckAgain)
        } else {
            button.split_once(':').and_then(|(what, id)| self.wanted(&button[..=what.len()], id))
        };
        self.wants.extend(wants);
    }

    fn wanted(&self, what: &str, id: &str) -> Option<Wants> {
        Some(match what {
            INSTALL => {
                // Once more what failed, or what the row offers.
                let steps = self.install_of(id).map(|install| install.steps[install.at..].to_vec());
                Wants::Install { part: id.to_owned(), steps: steps.or_else(|| Some(self.part(id)?.steps.clone()))? }
            }
            STOP => Wants::Stop(id.to_owned()),
            COPY => Wants::Copy(id.split_once('\n')?.1.to_owned()),
            PAGE_OF => Wants::OpenPage(id.to_owned()),
            CHANGE => Wants::Change(self.part(id)?.can_change.clone()?),
            USUAL => Wants::TakeUsual(self.part(id)?.can_change.clone()?),
            TRUST => {
                let language = self.all.iter().find(|(_, parts)| parts.iter().any(|part| part.id == id));
                Wants::Trust(language?.0.servers.first()?.clone())
            }
            TURN_ON => Wants::TurnOn(id.to_owned()),
            _ => return None,
        })
    }

    fn set_query(&mut self, query: String) {
        self.query = query;
        self.list();
        self.asks.top(LIST);
    }
}

/// Copies a command. Several parts can need the same one, so the part is in the name of the button too.
fn copies(part: &str, line: &str) -> Tool {
    Tool::new(format!("{COPY}{part}\n{line}"), "Copy")
}

impl ViewModel for Languages {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        // The window has the ground, with round corners.
        parts.without_ground();
        parts.field(SEARCH, Field { hint: "Search the languages", is_search: true, ..Field::new(&self.query) });
        let at = self.stand_for.iter().position(|one| one.is_some() && *one == self.chosen);
        parts.list(LIST, Rows::new(Rc::clone(&self.lines) as _).chosen(at).empty("No language goes with that"));
        parts.beside(LEFT);
        parts.details(PAGE, self.page());
        parts.foot(FOOT, "Nothing is installed without your click", Vec::new());
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (SEARCH, Said::Typed(text)) => self.set_query(text),
            (LIST, Said::Chose(Some(at)) | Said::Took(at, _)) => {
                if let Some(Some(id)) = self.stand_for.get(at) {
                    (self.chosen, self.is_by_hand) = (Some(id.clone()), true);
                }
            }
            (PAGE, Said::Details(DetailsEvent::Pressed(button))) => self.pressed(&button),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    /// Escape empties the search before it closes the window.
    fn key(&mut self, _spot: Spot, key: Key, _mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        let does = key == Key::Escape && !self.query.is_empty();
        if does {
            self.set_query(String::new());
        }
        does
    }
}
