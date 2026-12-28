//! The tab Markers of the dock: the kinds and tags of the project on the left, and on the right the table of the places that have one.
//! The workspace has the scene and the names, and tells the panel what is new in them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon::scene::EntityId;
use horizon_input::Key;
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineCell, LinePart, LineSign, LineSource, LineTool, ListLine, Taken};
use horizon_ui::look::parts::Variant;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said};

use super::super::assets_dock::Pick as Entry;
use super::super::marker_checks::Fault;
use super::super::markers3d::{Keeps, icon_of};
use super::super::project_names::{Index, KindOf, Renaming, why_no_name};
use super::{Listing, Press, Row, Show};
use crate::words::counted;

pub(in crate::engine) const SIDE: &str = "marker types";
pub(in crate::engine) const PLACES: &str = "places";
const SEARCH: &str = "marker search";
const TOOLS: &str = "marker tools";
const ASKED: &str = "new name";
const CHANGES: &str = "changed files";

const OF_SCENE: &str = "scene";
const OF_PROJECT: &str = "project";
const SELECT: &str = "select";
const FIX: &str = "fix";
const PLACE: &str = "place";
const RENAME: &str = "rename";
const CANCEL: &str = "cancel";

/// How wide the kinds and tags are, and the least and the most of the search.
const LEFT: f32 = 252.0;
const SEARCHES: [f32; 2] = [100.0, 260.0];
/// How much of the table each column after the names has.
const COLUMNS: [f32; 4] = [0.2, 0.15, 0.17, 0.24];

/// What the workspace knows of the markers at the moment.
pub(in crate::engine) struct Now<'a> {
    pub listing: Rc<Listing>,
    pub picked: Rc<[usize]>,
    pub show: &'a Show,
    pub of_project: bool,
    pub search: &'a str,
    pub index: &'a Index,
    pub keeps: &'a Keeps,
    pub faults: Rc<HashMap<EntityId, Vec<Fault>>>,
    /// Whether the scene was looked through for them.
    pub is_checked: bool,
    pub asked: Option<&'a Renaming>,
    pub is_looking: bool,
    /// The entities that are chosen.
    pub chosen: &'a [usize],
    pub is_3d: bool,
    pub is_placing: bool,
    /// Changes with the names.
    pub names: u64,
    pub root: Option<&'a Path>,
}

/// What a line at the left stands for.
#[derive(Clone, Debug, PartialEq)]
enum Of {
    Show(Show),
    Kinds,
    Tags,
    /// The one that a new tag is typed into.
    NewTag,
}

/// What of it changes what is on show, as it was told last.
#[derive(Default)]
struct Known {
    listing: Rc<Listing>,
    picked: Rc<[usize]>,
    faults: Rc<HashMap<EntityId, Vec<Fault>>>,
    keeps: Keeps,
    asked: Option<Renaming>,
    show: Show,
    /// Of the project, checked, being renamed, in 3D, putting markers down.
    is: [bool; 5],
    names: u64,
}

#[derive(Default)]
pub(in crate::engine) struct MarkerPanel {
    known: Option<Known>,
    chosen: Rc<HashSet<usize>>,
    root: Option<PathBuf>,
    search: String,
    /// The lines at the left: the first two, the kinds and the tags. Some of them may be folded away.
    groups: [Vec<(Of, ListLine)>; 3],
    side: Vec<Of>,
    side_lines: Rc<Vec<ListLine>>,
    /// The sign of each kind.
    signs: Rc<HashMap<String, LineSign>>,
    /// The kinds for the menu of the button that places them, each with its icon and its color.
    kinds: Vec<(String, &'static str, [u8; 3])>,
    places: Option<Rc<Places>>,
    /// Whether the kinds and whether the tags are folded.
    folded: [bool; 2],
    has_new_tag: bool,
    /// What is wrong with what is typed over a line.
    wrong: Option<String>,
    /// The row that the keyboard is at, among all of the listing.
    at: Option<usize>,
}

/// The rows of the table, each made when it comes into sight.
struct Places {
    listing: Rc<Listing>,
    picked: Rc<[usize]>,
    faults: Rc<HashMap<EntityId, Vec<Fault>>>,
    chosen: Rc<HashSet<usize>>,
    signs: Rc<HashMap<String, LineSign>>,
    root: Option<PathBuf>,
}

fn short(root: Option<&Path>, path: &Path) -> String {
    root.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

impl Places {
    fn faults(&self, row: &Row) -> &[Fault] {
        row.id.and_then(|id| self.faults.get(&id)).map_or(&[], Vec::as_slice)
    }

    /// The file of a place in the whole project, or what is wrong with one of the scene.
    fn second(&self, row: &Row) -> LineCell {
        if let Some((path, _)) = &row.place {
            return LineCell::new(short(self.root.as_deref(), path));
        }
        let faults = self.faults(row);
        let Some(first) = faults.first() else { return LineCell::default() };
        let more = if faults.len() > 1 { format!(", {} more", faults.len() - 1) } else { String::new() };
        let tip: Vec<_> = faults.iter().map(Fault::says).collect();
        LineCell::new(first.short() + &more).in_tone(Tone::Warning).with_tip(tip.join("\n"))
    }
}

impl LineSource for Places {
    fn count(&self) -> usize {
        self.picked.len()
    }

    fn line(&self, at: usize) -> ListLine {
        let row = &self.listing.rows[self.picked[at]];
        let fix = self.faults(row).iter().find_map(Fault::fix);
        let tags = row.tags.iter().map(|tag| (tag.clone(), Ink::default())).collect();
        let values: Vec<_> = row.fields.iter().map(|(name, value)| format!("{name} {value}")).collect();
        ListLine {
            sign: row.kind.as_ref().and_then(|kind| self.signs.get(kind)).copied(),
            name: row.name.clone(),
            is_selected: row.index.is_some_and(|index| self.chosen.contains(&index)),
            tools: fix.map(|fix| LineTool::new(Icon::CHECK, format!("Fix: {fix}"))).into_iter().collect(),
            cells: vec![
                self.second(row),
                LineCell::new(row.kind.as_deref().unwrap_or_default()),
                LineCell::default().with_labels(tags),
                LineCell::new(values.join(", ")),
            ],
            ..ListLine::default()
        }
    }

    fn id(&self, at: usize) -> Option<u64> {
        Some(*self.picked.get(at)? as u64)
    }
}

impl Now<'_> {
    const fn is(&self) -> [bool; 5] {
        [self.of_project, self.is_checked, self.is_looking, self.is_3d, self.is_placing]
    }

    /// The first two lines: everything, and what is wrong.
    fn first(&self) -> Vec<(Of, ListLine)> {
        let line = |icon, tone, name: &str, count: usize| ListLine {
            sign: Some(LineSign::Icon(icon, Ink::Tone(tone))),
            name: name.to_owned(),
            note: count.to_string(),
            ..ListLine::default()
        };
        let wrong = if self.of_project { 0 } else { self.faults.len() };
        let tone = if wrong > 0 { Tone::Warning } else { Tone::Neutral };
        let mut problems = line(Icon::WARNING, tone, "Problems", wrong);
        (problems.tone, problems.is_quiet) = ((wrong > 0).then_some(tone), wrong == 0);
        if wrong == 0 {
            problems.note = String::new();
        }
        let all = line(Icon::LIST, Tone::Neutral, "All Markers", self.listing.rows.len());
        vec![(Of::Show(Show::All), all), (Of::Show(Show::Wrong), problems)]
    }

    fn kinds(&self) -> impl Iterator<Item = (Of, ListLine)> {
        self.index.kinds.iter().map(|kind| {
            let name = &kind.kind.name;
            let lacks = self.listing.lacks.contains_key(name);
            let (is_hidden, is_locked) = (self.keeps.hidden.contains(name), self.keeps.locked.contains(name));
            let eye = if is_hidden { (Icon::EYE_OFF, "Show in the viewport") } else { (Icon::EYE, "Hide in the viewport") };
            let lock = if is_locked { "Unlock selection in the viewport" } else { "Lock selection in the viewport" };
            let line = ListLine {
                sign: Some(sign_of(kind.kind.marker.icon, kind.kind.marker.color)),
                name: name.clone(),
                note: count(self.listing.of_kind.get(name)),
                tone: lacks.then_some(Tone::Warning),
                is_quiet: is_hidden || !self.index.asks_kind(name),
                tools: vec![
                    LineTool::new(Icon::EDIT, "Edit"),
                    LineTool::new(eye.0, eye.1).on(is_hidden),
                    LineTool::new(Icon::LOCK, lock).on(is_locked),
                ],
                ..ListLine::default()
            };
            (Of::Show(Show::Kind(name.clone())), line)
        })
    }

    fn tags(&self) -> impl Iterator<Item = (Of, ListLine)> {
        self.index.tags.iter().map(|tag| {
            let mut tools = vec![LineTool::new(Icon::EDIT, "Rename in all files")];
            if self.is_unused(tag) {
                tools.push(LineTool::new(Icon::TRASH, "Delete"));
            }
            let note = count(self.listing.of_tag.get(tag));
            let line = ListLine { name: tag.clone(), note, is_quiet: !self.index.asks_tag(tag), tools, ..ListLine::default() };
            (Of::Show(Show::Tag(tag.clone())), line)
        })
    }

    fn is_unused(&self, tag: &str) -> bool {
        self.index.uses(tag) == (0, 0) && !self.listing.of_tag.contains_key(tag)
    }
}

fn does(press: Press) -> Entry {
    Entry::Mark(Pick::Do(press))
}

fn count(of: Option<&usize>) -> String {
    of.map(usize::to_string).unwrap_or_default()
}

fn color_of(color: u32) -> [u8; 3] {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue]
}

fn sign_of(icon: &str, color: u32) -> LineSign {
    LineSign::Disc(Icon::named(icon_of(icon)).unwrap_or(Icon::MARKER), color_of(color))
}

fn head(name: &str, is_folded: bool, tip: &str) -> ListLine {
    ListLine {
        name: name.to_owned(),
        is_head: true,
        opens: Some(!is_folded),
        tools: vec![LineTool::new(Icon::ADD, tip).kept()],
        ..ListLine::default()
    }
}

impl MarkerPanel {
    /// Whether the workspace knows something that isn't on show.
    pub fn is_behind(&self, now: &Now<'_>) -> bool {
        let Some(known) = &self.known else { return true };
        let is_same = Rc::ptr_eq(&known.listing, &now.listing)
            && Rc::ptr_eq(&known.picked, &now.picked)
            && Rc::ptr_eq(&known.faults, &now.faults)
            && (known.is, known.names, &known.show, known.asked.as_ref()) == (now.is(), now.names, now.show, now.asked)
            && known.keeps == *now.keeps
            && self.search == now.search
            && self.root.as_deref() == now.root;
        !is_same || self.chosen.len() != now.chosen.len() || !now.chosen.iter().all(|index| self.chosen.contains(index))
    }

    pub fn learn(&mut self, now: &Now<'_>) {
        now.search.clone_into(&mut self.search);
        self.root = now.root.map(Path::to_owned);
        self.chosen = Rc::new(now.chosen.iter().copied().collect());
        let sign = |kind: &KindOf| (kind.kind.name.clone(), sign_of(kind.kind.marker.icon, kind.kind.marker.color));
        self.signs = Rc::new(now.index.kinds.iter().map(sign).collect());
        let kinds = now.index.kinds.iter().map(|kind| &kind.kind);
        self.kinds = kinds.map(|kind| (kind.name.clone(), icon_of(kind.marker.icon), color_of(kind.marker.color))).collect();
        self.groups = [now.first(), now.kinds().collect(), now.tags().collect()];
        self.fill_side();
        self.places = Some(Rc::new(Places {
            listing: Rc::clone(&now.listing),
            picked: Rc::clone(&now.picked),
            faults: Rc::clone(&now.faults),
            chosen: Rc::clone(&self.chosen),
            signs: Rc::clone(&self.signs),
            root: self.root.clone(),
        }));
        self.known = Some(Known {
            listing: Rc::clone(&now.listing),
            picked: Rc::clone(&now.picked),
            faults: Rc::clone(&now.faults),
            keeps: now.keeps.clone(),
            asked: now.asked.cloned(),
            show: now.show.clone(),
            is: now.is(),
            names: now.names,
        });
    }

    fn fill_side(&mut self) {
        let [first, kinds, tags] = &self.groups;
        let mut side = first.clone();
        side.push((Of::Kinds, head("Marker Types", self.folded[0], "New Marker Type")));
        if !self.folded[0] {
            side.extend_from_slice(kinds);
        }
        side.push((Of::Tags, head("Tags", self.folded[1], "New Tag")));
        if !self.folded[1] {
            side.extend_from_slice(tags);
        }
        if self.has_new_tag {
            side.push((Of::NewTag, ListLine::default()));
        }
        for (of, line) in &mut side {
            line.keeps_room = !matches!(of, Of::Kinds | Of::Tags);
        }
        let (side, lines) = side.into_iter().unzip();
        (self.side, self.side_lines) = (side, Rc::new(lines));
    }

    pub fn build(&self, parts: &mut Parts<'_>) {
        let Some(known) = &self.known else { return parts.below() };
        let is_asking = known.asked.is_some() || known.is[2];
        if !is_asking {
            parts.along_in(SEARCHES[0], SEARCHES[1]);
            parts.field(SEARCH, Field { hint: "Search markers", is_search: true, ..Field::new(&self.search) });
            parts.along();
            parts.tools(TOOLS, self.tools(known));
        }
        parts.below();
        let chosen = self.side.iter().position(|of| *of == Of::Show(known.show.clone()));
        let lines: Rc<dyn LineSource> = Rc::<Vec<ListLine>>::clone(&self.side_lines);
        parts.list(SIDE, Rows::new(lines).chosen(chosen).wrong(self.wrong.clone()));
        parts.beside(LEFT);
        match &known.asked {
            Some(asked) => self.asks_about(asked, parts),
            None if is_asking => parts.words(ASKED, "Searching project files\u{2026}", Tone::Neutral),
            None => self.table(known, parts),
        }
    }

    fn tools(&self, known: &Known) -> Vec<Tool> {
        let [of_project, _, _, is_3d, is_placing] = known.is;
        let mut tools = vec![
            Tool::choice(OF_SCENE, "Scene", !of_project).with_tip("Markers of the open scene, including those of its prefabs"),
            Tool::choice(OF_PROJECT, "Project", of_project).with_tip("Markers of all scenes and prefabs"),
        ];
        if !of_project && !known.picked.is_empty() {
            let select = Tool::new(SELECT, format!("Select {}", known.picked.len()));
            tools.push(select.with_tip("Select all listed markers").apart());
        }
        let is_fixable = |at: &&usize| {
            let faults = known.listing.rows[**at].id.and_then(|id| known.faults.get(&id));
            faults.is_some_and(|faults| faults.iter().any(|fault| fault.fix().is_some()))
        };
        let wrong = if known.faults.is_empty() { 0 } else { known.picked.iter().filter(is_fixable).count() };
        if wrong > 0 {
            tools.push(Tool::new(FIX, format!("Fix {wrong}")).with_tip("Move the listed markers to valid positions"));
        }
        if is_3d {
            let place = Tool::new(PLACE, "Place").with_icon(Some(Icon::MARKER)).with_keys("M");
            let place = place.with_variant(Variant::Secondary).with_tip("Place markers in the viewport");
            tools.push(place.chosen(is_placing));
        }
        tools
    }

    fn table(&self, known: &Known, parts: &mut Parts<'_>) {
        let Some(places) = &self.places else { return };
        let empty = match &known.show {
            _ if !self.search.is_empty() => "No matching markers",
            Show::Wrong if known.is[0] => "Only the open scene is checked",
            Show::Wrong if !known.is[1] => "Checking the scene\u{2026}",
            Show::Wrong => "No problems",
            _ if self.signs.is_empty() => "No marker types. Create one with + next to Types.",
            _ => "No markers. Press M in the viewport to place one.",
        };
        let titles = [if known.is[0] { "File" } else { "Problem" }, "Type", "Tags", "Values"];
        let columns: Vec<_> = titles.into_iter().zip(COLUMNS).collect();
        let at = self.at.and_then(|at| places.picked.binary_search(&at).ok());
        let lines: Rc<dyn LineSource> = Rc::<Places>::clone(places);
        parts.list(PLACES, Rows::new(lines).chosen(at).several().empty(empty).columns("Name", &columns));
    }

    /// What a new name would change, before anything is written.
    fn asks_about(&self, asked: &Renaming, parts: &mut Parts<'_>) {
        let says = format!("{}\n{}. Undo restores all files.", asked.title(), asked.says());
        // It writes many files, so neither of the two is the one to press without reading.
        let tool = |id, says| Tool::new(id, says).with_variant(Variant::Secondary);
        parts.words_with(ASKED, says, Tone::Neutral, vec![tool(RENAME, "Rename"), tool(CANCEL, "Cancel")]);
        let line = |path: &PathBuf, note: String| ListLine { name: short(self.root.as_deref(), path), note, ..ListLine::default() };
        let left = asked.left.iter().map(|path| ListLine {
            tone: Some(Tone::Warning),
            ..line(path, "Not changed: the name may have another meaning here".to_owned())
        });
        let changed = asked.places.iter().map(|(path, count)| line(path, counted(*count, "place")));
        parts.list(CHANGES, Rows::new(Rc::new(left.chain(changed).collect::<Vec<_>>())));
    }

    /// The row of the listing that a line of the table shows.
    fn row_at(&self, line: usize) -> Option<usize> {
        self.places.as_ref()?.picked.get(line).copied()
    }

    /// Lets somebody type over the name of a tag.
    fn begin_rename(&self, line: usize, asks: &mut Asks) {
        if let Some(Of::Show(Show::Tag(tag))) = self.side.get(line) {
            asks.write(SIDE, line, LinePart::Name, tag, "Tag name");
        }
    }

    fn begin_tag(&mut self, asks: &mut Asks) {
        (self.has_new_tag, self.folded[1]) = (true, false);
        self.fill_side();
        // Its line comes after the last tag.
        asks.write(SIDE, self.side.len() - 1, LinePart::Name, "", "Tag name");
    }

    fn fold(&mut self, line: usize) {
        match self.side.get(line) {
            Some(Of::Kinds) => self.folded[0] = !self.folded[0],
            Some(Of::Tags) => self.folded[1] = !self.folded[1],
            _ => return,
        }
        self.fill_side();
    }

    fn end_typing(&mut self) {
        self.wrong = None;
        if std::mem::take(&mut self.has_new_tag) {
            self.fill_side();
        }
    }

    /// What an icon of a line at the left does, counted from the left.
    fn press_tool(&mut self, line: usize, which: usize, asks: &mut Asks) -> Option<Press> {
        match (self.side.get(line)?.clone(), which) {
            (Of::Kinds, _) => Some(Press::NewKind),
            (Of::Tags, _) => {
                self.begin_tag(asks);
                None
            }
            (Of::Show(Show::Kind(kind)), 0) => Some(Press::EditKind(kind)),
            (Of::Show(Show::Kind(kind)), 1) => Some(Press::Hide(kind)),
            (Of::Show(Show::Kind(kind)), _) => Some(Press::Lock(kind)),
            (Of::Show(Show::Tag(_)), 0) => {
                self.begin_rename(line, asks);
                None
            }
            (Of::Show(Show::Tag(tag)), _) => Some(Press::DropTag(tag)),
            _ => None,
        }
    }

    fn take_side(&mut self, line: usize, how: Taken, asks: &mut Asks) -> Option<Press> {
        let Of::Show(show) = self.side.get(line)?.clone() else {
            self.fold(line);
            return None;
        };
        match show {
            Show::Kind(kind) if how != Taken::Pressed => Some(Press::EditKind(kind)),
            Show::Tag(_) if how != Taken::Pressed => {
                self.begin_rename(line, asks);
                None
            }
            show => Some(Press::Show(show)),
        }
    }

    /// Places the kind that was placed last. Without one, and while one is placed, it opens the menu of all kinds.
    fn place(&self, asks: &mut Asks) -> Option<Press> {
        let known = self.known.as_ref()?;
        let [.., is_placing] = known.is;
        if !is_placing && known.keeps.last.as_ref().is_some_and(|last| self.signs.contains_key(last)) {
            return Some(Press::Place);
        }
        // It is the last button.
        asks.menu(TOOLS, self.tools(known).len() - 1);
        None
    }

    fn wrote(&mut self, line: usize, name: String) -> Option<Press> {
        let of = self.side.get(line).cloned();
        self.end_typing();
        let name = name.trim().to_owned();
        match of? {
            Of::NewTag => Some(Press::DeclareTag(name)),
            Of::Show(Show::Tag(tag)) => Some(Press::RenameTag(tag, name)),
            _ => None,
        }
    }

    /// Does what somebody did in the tab, and gives back what the workspace has to do for it.
    pub fn heard(&mut self, part: &'static str, said: Said, asks: &mut Asks) -> Option<Press> {
        match (part, said) {
            (SEARCH, Said::Typed(text)) => {
                self.search.clone_from(&text);
                asks.top(PLACES);
                Some(Press::Search(text))
            }
            (SEARCH, Said::Entered) => {
                asks.keyboard(PLACES);
                None
            }
            (TOOLS, Said::Pressed(id)) => match &*id {
                OF_SCENE | OF_PROJECT => {
                    asks.top(PLACES);
                    Some(Press::OfProject(id == OF_PROJECT))
                }
                SELECT => Some(Press::ChooseAll),
                FIX => Some(Press::MendAll),
                PLACE => self.place(asks),
                _ => None,
            },
            (SIDE, Said::Chose(Some(line))) => match self.side.get(line) {
                Some(Of::Show(show)) => {
                    asks.top(PLACES);
                    Some(Press::Show(show.clone()))
                }
                _ => None,
            },
            (SIDE, Said::Took(line, how)) => self.take_side(line, how, asks),
            (SIDE, Said::Switched(line)) => {
                self.fold(line);
                None
            }
            (SIDE, Said::Tool(line, which)) => self.press_tool(line, which, asks),
            (SIDE, Said::Writing(name)) => {
                self.wrong = why_no_name(name.trim());
                None
            }
            (SIDE, Said::Wrote(line, name)) => self.wrote(line, name),
            (SIDE, Said::GaveUp) => {
                self.end_typing();
                None
            }
            (PLACES, Said::Chose(line)) => {
                self.at = line.and_then(|line| self.row_at(line));
                self.at.map(Press::Row)
            }
            (PLACES, Said::Took(line, how)) => {
                let row = self.row_at(line)?;
                self.at = Some(row);
                Some(match how {
                    Taken::Pressed => Press::Row(row),
                    Taken::Also => Press::RowAlso(row),
                    Taken::UpTo => Press::RowsUpTo(row),
                    Taken::Twice | Taken::Entered | Taken::Beside => Press::GoTo(row),
                })
            }
            (PLACES, Said::Tool(line, _)) => self.row_at(line).map(Press::Mend),
            (ASKED, Said::Pressed(id)) => Some(if id == RENAME { Press::Rename } else { Press::Dismiss }),
            _ => None,
        }
    }

    pub fn key(&mut self, list: &'static str, key: Key, asks: &mut Asks) -> Option<Press> {
        let known = self.known.as_ref()?;
        if list != SIDE {
            return None;
        }
        let line = self.side.iter().position(|of| *of == Of::Show(known.show.clone()))?;
        match (key, &known.show) {
            (Key::F2, Show::Kind(kind)) => Some(Press::EditKind(kind.clone())),
            (Key::F2, Show::Tag(_)) => {
                self.begin_rename(line, asks);
                None
            }
            (Key::Delete, Show::Tag(tag)) => Some(Press::DropTag(tag.clone())),
            _ => None,
        }
    }

    pub fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        let known = self.known.as_ref()?;
        if list == PLACES {
            return self.row_at(line).map(|_| "Double-click to go to the marker".to_owned());
        }
        Some(match self.side.get(line).filter(|_| list == SIDE)? {
            Of::Show(Show::All) => "All entities with a marker or a tag".to_owned(),
            Of::Show(Show::Wrong) if known.is[0] => "Only the open scene is checked".to_owned(),
            Of::Show(Show::Wrong) if !known.is[1] => "Checking the scene\u{2026}".to_owned(),
            Of::Show(Show::Wrong) => "Markers in walls, below the ground, in the air or duplicated".to_owned(),
            Of::Show(Show::Kind(kind)) => {
                let is_quiet = self.side_lines[line].is_quiet && !known.keeps.hidden.contains(kind);
                match known.listing.lacks.get(kind) {
                    Some(lacks) => lacks.clone(),
                    None if is_quiet => format!("{kind}: not used by any script"),
                    None => kind.clone(),
                }
            }
            Of::Show(Show::Tag(tag)) if self.side_lines[line].is_quiet => format!("{tag}: not used by any script"),
            Of::Show(Show::Tag(tag)) => tag.clone(),
            Of::Kinds | Of::Tags | Of::NewTag => return None,
        })
    }

    /// What a right click offers. Each does what an icon or a press does as well.
    pub fn menu(&self, list: &'static str, line: Option<usize>) -> MenuEntries<Entry> {
        let mut menu = MenuEntries::new();
        let (Some(known), Some(line)) = (&self.known, line) else { return menu };
        if list == TOOLS {
            for (kind, icon, color) in &self.kinds {
                let entry = menu.add(kind, does(Press::PlaceKind(kind.clone())));
                (entry.icon, entry.dot) = ((*icon).to_owned(), Some(*color));
            }
            menu.add_separator();
            menu.add("New Kind\u{2026}", does(Press::NewKind));
            return menu;
        }
        if list == PLACES {
            if let Some(row) = self.row_at(line) {
                menu.add("Go to Marker", does(Press::GoTo(row)));
                let faults = known.listing.rows[row].id.and_then(|id| known.faults.get(&id));
                if faults.is_some_and(|faults| faults.iter().any(|fault| fault.fix().is_some())) {
                    menu.add("Fix Problem", does(Press::Mend(row)));
                }
            }
            return menu;
        }
        match self.side.get(line).filter(|_| list == SIDE) {
            Some(Of::Show(Show::Kind(kind))) => {
                menu.add("Edit Marker Type\u{2026}", does(Press::EditKind(kind.clone()))).shortcut = "F2".to_owned();
                let (is_hidden, is_locked) = (known.keeps.hidden.contains(kind), known.keeps.locked.contains(kind));
                menu.add("Hidden in Viewport", does(Press::Hide(kind.clone()))).checked = is_hidden;
                menu.add("Selection Locked", does(Press::Lock(kind.clone()))).checked = is_locked;
            }
            Some(Of::Show(Show::Tag(tag))) => {
                menu.add("Rename\u{2026}", Entry::Mark(Pick::Rename(line))).shortcut = "F2".to_owned();
                // One that is in use has no icon for it either.
                if self.side_lines[line].tools.len() > 1 {
                    menu.add("Delete", does(Press::DropTag(tag.clone())));
                }
            }
            Some(Of::Kinds) => {
                menu.add("New Kind\u{2026}", does(Press::NewKind));
            }
            Some(Of::Tags) => {
                menu.add("New Tag", Entry::Mark(Pick::NewTag));
            }
            _ => {}
        }
        menu
    }

    pub fn picked(&mut self, pick: Pick, asks: &mut Asks) -> Option<Press> {
        match pick {
            Pick::Do(press) => return Some(press),
            Pick::Rename(line) => self.begin_rename(line, asks),
            Pick::NewTag => self.begin_tag(asks),
        }
        None
    }
}

/// An entry of the menu of a line.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::engine) enum Pick {
    Do(Press),
    Rename(usize),
    NewTag,
}
