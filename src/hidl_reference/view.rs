//! The window of the HIDL Reference: names and chapters at the left, and at the right what the chosen one is, how it is used and what
//! goes with it.

use std::rc::Rc;

use horizon_input::{Key, Modifiers};
use horizon_syntax::Highlighter;
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, CodeLine, DetailsEvent, Page, PageRow};
use horizon_ui::lists::{ListLine, Taken};
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};

use super::{Entry, Found, Reference, Section, plain};
use crate::words::counted;

const SEARCH: &str = "search";
const LIST: &str = "list";
/// The way back from a search.
const BACK: &str = "back";
const PAGE: &str = "page";
const FOOT: &str = "foot";

/// How wide the list is.
const LEFT: f32 = 330.0;
/// So many lines a search shows of one kind.
const MOST: usize = 80;

const INSERT: &str = "insert";
const COPY: &str = "copy";
const READ: &str = "read";
const CHAPTERS: &str = "chapters";
/// Before the number of an entry and of a section.
const ENTRY: &str = "entry:";
const SECTION: &str = "section:";

/// What a line stands for, and what is at the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shows {
    Label,
    Chapter(usize),
    Section(usize),
    Entry(usize),
}

/// What somebody did in the window, for the program to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wants {
    /// Into the script, where the cursor is.
    Insert(String),
    Copy(String),
    /// A page opens to be read, at one of its headings.
    Read { page: usize, heading: Option<String> },
}

/// What the window shows and does.
pub struct HidlReference {
    all: &'static Reference,
    query: String,
    lines: Rc<Vec<ListLine>>,
    stand_for: Vec<Shows>,
    shown: Shows,
    wants: Vec<Wants>,
    asks: Asks,
}

pub type HidlReferenceView = View<HidlReference>;

impl Default for HidlReference {
    fn default() -> Self {
        let mut model = Self {
            all: Reference::get(),
            query: String::new(),
            lines: Rc::default(),
            stand_for: Vec::new(),
            shown: Shows::Chapter(0),
            wants: Vec::new(),
            asks: Asks::default(),
        };
        model.list();
        model
    }
}

impl HidlReference {
    pub const fn has_wants(&self) -> bool {
        !self.wants.is_empty()
    }

    pub fn take_wants(&mut self) -> Vec<Wants> {
        std::mem::take(&mut self.wants)
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Looks for something. The first one that is found is shown.
    pub fn look_for(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.list();
        if !self.stand_for.contains(&self.shown) || !self.query.trim().is_empty() {
            let is_one = |shows: &&Shows| !matches!(shows, Shows::Label);
            self.shown = self.stand_for.iter().find(is_one).copied().unwrap_or(self.shown);
        }
        self.asks.top(LIST);
    }

    /// Shows what a place in a script is about.
    pub fn show(&mut self, found: Found) {
        match found {
            Found::Entry(at) => {
                self.look_for("");
                self.go_to(Shows::Entry(at));
            }
            Found::Word(word) => self.look_for(word),
        }
    }

    fn go_to(&mut self, shows: Shows) {
        self.shown = shows;
        self.asks.reveal(LIST);
    }

    fn list(&mut self) {
        let mut lines: Vec<(ListLine, Shows)> = Vec::new();
        if self.query.trim().is_empty() {
            lines.push((label("Chapters"), Shows::Label));
            lines.extend(self.all.titles.iter().enumerate().map(|(at, title)| (named(title.clone()), Shows::Chapter(at))));
            let mut group = "";
            for (at, entry) in self.all.entries.iter().enumerate().filter(|(_, entry)| entry.owner.is_none()) {
                if entry.group != group {
                    group = &entry.group;
                    lines.push((label(&large(group)), Shows::Label));
                }
                lines.push((self.line_of(entry), Shows::Entry(at)));
            }
        } else {
            let hits = self.all.search(&self.query);
            let entries = |found: &[usize]| {
                let lines = found.iter().take(MOST).map(|at| (self.line_of(&self.all.entries[*at]), Shows::Entry(*at)));
                lines.collect::<Vec<_>>()
            };
            let sections = hits.sections.iter().take(MOST).map(|at| {
                let section = &self.all.sections[*at];
                (ListLine { note: self.all.titles[section.page].clone(), ..named(section.title.clone()) }, Shows::Section(*at))
            });
            for (name, found) in [("Names", entries(&hits.names)), ("In the text", entries(&hits.in_text)), ("In the chapters", sections.collect())] {
                if !found.is_empty() {
                    lines.push((label(name), Shows::Label));
                    lines.extend(found);
                }
            }
        }
        let (lines, stand_for): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
        (self.lines, self.stand_for) = (Rc::new(lines), stand_for);
    }

    fn line_of(&self, entry: &Entry) -> ListLine {
        let says = plain(&entry.says);
        let first = says.split_once(". ").map_or(&*says, |(first, _)| first).trim_end_matches('.');
        // Two of one name are in different worlds.
        let is_twice = self.all.entries.iter().filter(|other| other.name == entry.name && other.group == entry.group).nth(1).is_some();
        let world = is_twice.then(|| entry.worlds.join(" and ")).filter(|worlds| !worlds.is_empty());
        ListLine {
            name: entry.name.clone(),
            is_code: true,
            note: first.to_owned(),
            says: world.map(|world| (world, Tone::Neutral)).into_iter().collect(),
            ..ListLine::default()
        }
    }

    fn page(&self) -> Page {
        match self.shown {
            Shows::Entry(at) => self.page_of(&self.all.entries[at]),
            Shows::Section(at) => self.page_of_section(&self.all.sections[at]),
            Shows::Chapter(at) => self.page_of_chapter(at),
            Shows::Label => Page::default(),
        }
    }

    /// What Insert and Copy take: the example, or the name if the guide has none.
    fn text_of(&self, entry: &Entry) -> String {
        self.all.example_of(entry).map_or_else(|| entry.name.clone(), |lines| lines.join("\n"))
    }

    fn page_of(&self, entry: &Entry) -> Page {
        let example = self.all.example_of(entry);
        let mut page = Page::new(&*entry.name, &*entry.name, large(&entry.place()));
        page.is_code = true;
        let insert = if example.is_some() { "Insert the Example" } else { "Insert the Name" };
        page.tools = vec![
            Tool::new(INSERT, insert).with_tip("Writes it where the cursor is in your script").with_variant(horizon_ui::Variant::Secondary),
            Tool::new(COPY, "Copy"),
        ];
        let blocks = &mut page.blocks;
        if !entry.declared.is_empty() {
            blocks.push(Block::Code { lines: colored(std::slice::from_ref(&entry.declared)), is_framed: true });
        }
        if !entry.says.is_empty() {
            blocks.push(Block::words(plain(&entry.says)));
        }
        if !entry.usual.is_empty() {
            blocks.push(Block::quiet(format!("Without it, it is {}.", entry.usual)));
        }
        if let Some(example) = &example {
            blocks.push(Block::section("Example"));
            blocks.push(Block::Code { lines: colored(example), is_framed: false });
        }
        let parts: Vec<_> = self.all.parts_of(entry).collect();
        if !parts.is_empty() {
            blocks.push(Block::noted("What it has", counted(parts.len(), "name")));
            blocks.extend(parts.into_iter().map(|(at, part)| {
                let ty = part.declared.strip_prefix(part.last()).unwrap_or(&part.declared).trim_start_matches(": ");
                let ty = if part.declared.is_empty() { "a group" } else { ty };
                let says = match &*part.usual {
                    "" => plain(&part.says),
                    usual => format!("{} Without it: {usual}.", plain(&part.says)),
                };
                Block::Row(PageRow::value(part.last(), ty).helped(says).with_tool(Tool::link(format!("{ENTRY}{at}"), "More")))
            }));
        }
        let beside = self.all.goes_with(entry);
        if !beside.is_empty() {
            blocks.push(Block::section("Goes with"));
            blocks.push(Block::Tools(beside.iter().map(|at| Tool::link(format!("{ENTRY}{at}"), &*self.all.entries[*at].name)).collect()));
        }
        page
    }

    fn page_of_section(&self, section: &Section) -> Page {
        let mut page = Page::new(format!("{SECTION}{}", section.title), &*section.title, &*self.all.titles[section.page]);
        page.tools = vec![Tool::new(READ, "Read the Chapter").with_variant(horizon_ui::Variant::Secondary)];
        page.blocks = blocks_of(&section.text);
        page
    }

    fn page_of_chapter(&self, at: usize) -> Page {
        let mut page = Page::new(format!("chapter:{at}"), &*self.all.titles[at], "A chapter about HIDL");
        page.tools = vec![Tool::new(READ, "Read the Chapter").with_variant(horizon_ui::Variant::Secondary)];
        let mut of_it = self.all.sections.iter().enumerate().filter(|(_, section)| section.page == at);
        // What stands under the title of the page says what it is about.
        if let Some((_, first)) = of_it.clone().next().filter(|(_, first)| first.title == self.all.titles[at]) {
            page.blocks = blocks_of(&first.text);
            of_it.next();
        }
        let links: Vec<_> = of_it.map(|(at, section)| Tool::link(format!("{SECTION}{at}"), &*section.title)).collect();
        if !links.is_empty() {
            page.blocks.push(Block::section("What is in it"));
            page.blocks.extend(links.into_iter().map(|link| Block::Tools(vec![link])));
        }
        page
    }

    fn does(&mut self, button: &str) {
        let want = match (button, self.shown) {
            (INSERT, Shows::Entry(at)) => Wants::Insert(self.text_of(&self.all.entries[at])),
            (COPY, Shows::Entry(at)) => Wants::Copy(self.text_of(&self.all.entries[at])),
            (READ, Shows::Chapter(page)) => Wants::Read { page, heading: None },
            (READ, Shows::Section(at)) => {
                let section = &self.all.sections[at];
                Wants::Read { page: section.page, heading: Some(section.title.clone()) }
            },
            _ => {
                let number = |kind: &str| button.strip_prefix(kind).and_then(|at| at.parse().ok());
                if let Some(at) = number(ENTRY).filter(|at| *at < self.all.entries.len()) {
                    self.go_to(Shows::Entry(at));
                } else if let Some(at) = number(SECTION).filter(|at| *at < self.all.sections.len()) {
                    self.go_to(Shows::Section(at));
                }
                return;
            }
        };
        self.wants.push(want);
    }

    /// What Enter does with what is shown.
    fn take(&mut self) {
        match self.shown {
            Shows::Entry(_) => self.does(INSERT),
            Shows::Chapter(_) | Shows::Section(_) => self.does(READ),
            Shows::Label => {}
        }
    }
}

fn label(name: &str) -> ListLine {
    ListLine { is_label: true, ..named(name.to_owned()) }
}

fn named(name: String) -> ListLine {
    ListLine { name, ..ListLine::default() }
}

/// The text with a large first letter.
fn large(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// Lines of HIDL in the colors that the editor gives them.
pub(crate) fn colored(lines: &[String]) -> Vec<CodeLine> {
    let spans = Highlighter::for_extension("hor").map(|reader| reader.highlight_lines(lines).lines).unwrap_or_default();
    let mut spans = spans.into_iter();
    lines.iter().map(|line| CodeLine::new(line.clone(), spans.next().unwrap_or_default())).collect()
}

/// The text of a chapter: its paragraphs, its lists, its tables and its examples.
fn blocks_of(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut words = String::new();
    let mut code: Option<Vec<String>> = None;
    let mut is_first_row = true;
    let end = |words: &mut String, blocks: &mut Vec<Block>| {
        let said = plain(&std::mem::take(words));
        if !said.trim().is_empty() {
            blocks.push(Block::words(said.trim()));
        }
    };
    for line in text.lines() {
        if line.starts_with("```") {
            end(&mut words, &mut blocks);
            code = match code.take() {
                Some(lines) => {
                    blocks.push(Block::Code { lines: colored(&lines), is_framed: false });
                    None
                }
                None => Some(Vec::new()),
            };
        } else if let Some(lines) = &mut code {
            lines.push(line.to_owned());
        } else if line.starts_with('|') {
            end(&mut words, &mut blocks);
            let cells = super::cells_of(line);
            // The first row has the names of the columns.
            if let Some((first, rest)) = cells.split_first().filter(|_| !std::mem::replace(&mut is_first_row, false)) {
                let rest: Vec<_> = rest.iter().map(|cell| plain(cell)).filter(|cell| !cell.is_empty()).collect();
                blocks.push(Block::Row(PageRow::value(plain(first), rest.join(", "))));
            }
            continue;
        } else if line.trim().is_empty() {
            end(&mut words, &mut blocks);
        } else {
            let line = match line.strip_prefix("- ") {
                Some(point) => {
                    end(&mut words, &mut blocks);
                    format!("\u{2022} {point}")
                }
                None => line.trim().to_owned(),
            };
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(&line);
        }
        is_first_row = true;
    }
    end(&mut words, &mut blocks);
    blocks
}

impl ViewModel for HidlReference {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        // The window has the ground, with round corners.
        parts.without_ground();
        parts.field(SEARCH, Field { hint: "Search names and chapters", is_search: true, ..Field::new(&self.query) });
        let at = self.stand_for.iter().position(|one| *one == self.shown);
        parts.list(LIST, Rows::new(Rc::clone(&self.lines) as _).chosen(at).empty("HIDL has nothing with this name"));
        if !self.query.trim().is_empty() {
            parts.tools(BACK, vec![Tool::new(CHAPTERS, "All Chapters").with_icon(Icon::named("arrow-left"))]);
        }
        parts.beside(LEFT);
        parts.details(PAGE, self.page());
        let enter = match self.shown {
            Shows::Entry(_) => "Enter writes it into your script",
            _ => "Enter opens the chapter",
        };
        parts.foot(FOOT, format!("{enter}. F1 on a name in a script opens it here."), Vec::new());
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (SEARCH, Said::Typed(text)) => self.look_for(text),
            (SEARCH, Said::Entered) => self.take(),
            (LIST, Said::Chose(Some(at))) => match self.stand_for.get(at) {
                Some(Shows::Label) | None => {}
                Some(shows) => self.shown = *shows,
            },
            (LIST, Said::Took(at, taken)) => match self.stand_for.get(at).copied() {
                Some(Shows::Label) | None => {}
                Some(shows) => {
                    self.shown = shows;
                    if taken != Taken::Pressed {
                        self.take();
                    }
                }
            },
            (BACK, Said::Pressed(_)) => {
                self.shown = Shows::Chapter(0);
                self.look_for("");
            }
            (PAGE, Said::Details(DetailsEvent::Pressed(button))) => self.does(&button),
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
            self.look_for("");
        }
        does
    }
}

#[cfg(test)]
mod tests;
