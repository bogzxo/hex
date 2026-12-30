//! What HIDL has, for looking it up: the names a script can use, and the chapters that explain the language.
//!
//! The pages are the ones of HIDL itself. Its tests write the tables in them from what the checker and the completions use, so
//! nothing here says something different.

use std::sync::OnceLock;

pub mod view;

/// The pages in the order in which they are read: where each is in the documents of HIDL, and its text.
pub const PAGES: &[(&str, &str)] = &[
    ("guide/README.md", include_str!("../../hidl/docs/guide/README.md")),
    ("guide/1-first-script.md", include_str!("../../hidl/docs/guide/1-first-script.md")),
    ("guide/2-types.md", include_str!("../../hidl/docs/guide/2-types.md")),
    ("guide/3-time-and-files.md", include_str!("../../hidl/docs/guide/3-time-and-files.md")),
    ("guide/4-game-2d.md", include_str!("../../hidl/docs/guide/4-game-2d.md")),
    ("guide/5-game-3d.md", include_str!("../../hidl/docs/guide/5-game-3d.md")),
    ("guide/6-debug-and-publish.md", include_str!("../../hidl/docs/guide/6-debug-and-publish.md")),
    ("guide/7-program.md", include_str!("../../hidl/docs/guide/7-program.md")),
    (ENGINE, include_str!("../../hidl/docs/guide/reference.md")),
    (LIBRARY, include_str!("../../hidl/docs/spec/v1/library.md")),
    (EXTENSIONS, include_str!("../../hidl/docs/spec/v1/extensions.md")),
    ("spec/v1/syntax.md", include_str!("../../hidl/docs/spec/v1/syntax.md")),
    ("spec/v1/types.md", include_str!("../../hidl/docs/spec/v1/types.md")),
    ("spec/v1/evaluation.md", include_str!("../../hidl/docs/spec/v1/evaluation.md")),
    ("spec/v1/games.md", include_str!("../../hidl/docs/spec/v1/games.md")),
    ("spec/v1/build.md", include_str!("../../hidl/docs/spec/v1/build.md")),
];
// The pages with tables of names.
const ENGINE: &str = "guide/reference.md";
const LIBRARY: &str = "spec/v1/library.md";
const EXTENSIONS: &str = "spec/v1/extensions.md";

/// An example has at least and at most so many lines, unless it is a single one.
const EXAMPLE: std::ops::RangeInclusive<usize> = 3..=12;
/// So many names stand under "Goes with".
const MOST_BESIDE: usize = 8;

/// A name that a script can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// As it is written, `world.query`.
    pub name: String,
    /// How it is declared, `query(tag: tag): list<Entity>`. Empty for one that only has others in it.
    pub declared: String,
    /// What it is, with the names of code between backticks.
    pub says: String,
    /// What it is when nobody says anything, in a document.
    pub usual: String,
    /// `2D`, `3D`, both or none.
    pub worlds: Vec<&'static str>,
    /// What it belongs to, `components`.
    pub group: String,
    /// The name of the entry it is a part of.
    pub owner: Option<String>,
}

impl Entry {
    /// `2D and 3D, names in a script`.
    pub fn place(&self) -> String {
        match (self.worlds.join(" and "), &*self.group) {
            (worlds, group) if worlds.is_empty() => group.to_owned(),
            (worlds, group) => format!("{worlds}, {group}"),
        }
    }

    /// The name without what it is a part of.
    pub fn last(&self) -> &str {
        self.name.rsplit_once('.').map_or(&self.name, |(_, last)| last)
    }
}

/// What stands under a heading of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    /// Which of [`PAGES`] it is in.
    pub page: usize,
    /// As it is written, without the rows that are entries.
    pub text: String,
    /// The same in small letters and without signs, for the search.
    plain: String,
}

/// What a search found, the best first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hits {
    pub names: Vec<usize>,
    pub in_text: Vec<usize>,
    pub sections: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Reference {
    pub entries: Vec<Entry>,
    pub sections: Vec<Section>,
    /// The title of each of [`PAGES`].
    pub titles: Vec<String>,
    /// The examples of the guide, each the lines of one.
    fences: Vec<Vec<&'static str>>,
}

impl Reference {
    /// Read when somebody looks something up for the first time.
    pub fn get() -> &'static Self {
        static READ: OnceLock<Reference> = OnceLock::new();
        READ.get_or_init(|| {
            let mut all = Self::default();
            for (page, (path, text)) in PAGES.iter().enumerate() {
                all.read(page, path, text);
            }
            all
        })
    }

    fn read(&mut self, page: usize, path: &str, text: &'static str) {
        let mut reads = Reads::new(self, page, path);
        for line in text.lines() {
            reads.line(line);
        }
        reads.end_of_section();
        reads.fill_alike();
        let title = reads.title;
        self.titles.push(title);
    }

    /// Two games may have the same thing, which then is one entry for both.
    fn add(&mut self, entry: Entry) {
        let same = |there: &&mut Entry| {
            there.name == entry.name && there.declared == entry.declared && there.says == entry.says && there.group == entry.group
        };
        match self.entries.iter_mut().rev().find(same) {
            Some(there) => there.worlds.extend(entry.worlds.iter().filter(|world| !there.worlds.contains(world)).copied().collect::<Vec<_>>()),
            None => self.entries.push(entry),
        }
    }

    /// The entry with this name. The one of a 3D game comes first if `is_3d` says so.
    pub fn find(&self, name: &str, is_3d: bool) -> Option<usize> {
        let wanted = if is_3d { "3D" } else { "2D" };
        let named = |name: &str| {
            let there = self.entries.iter().enumerate().filter(|(_, entry)| entry.name == name);
            there.min_by_key(|(_, entry)| !entry.worlds.is_empty() && !entry.worlds.contains(&wanted)).map(|(at, _)| at)
        };
        named(name).or_else(|| named(&format!("core.{name}"))).or_else(|| named(name.strip_prefix("std.")?))
    }

    /// The parts of an entry, in the order of their page.
    pub fn parts_of<'a>(&'a self, of: &'a Entry) -> impl Iterator<Item = (usize, &'a Entry)> {
        let is_part = |entry: &Entry| {
            entry.owner.as_deref() == Some(&*of.name)
                && (of.worlds.is_empty() || entry.worlds.is_empty() || entry.worlds.iter().any(|world| of.worlds.contains(world)))
        };
        self.entries.iter().enumerate().filter(move |(_, entry)| is_part(entry))
    }

    pub fn search(&self, query: &str) -> Hits {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Hits::default();
        }
        let mut names = Vec::new();
        let mut in_text = Vec::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let (name, last) = (entry.name.to_lowercase(), entry.last().to_lowercase());
            // The whole name first, then the start of its last word, then the start, then somewhere in it.
            let rank = [name == query, last == query, last.starts_with(&query), name.starts_with(&query), name.contains(&query)];
            match rank.iter().position(|is_so| *is_so) {
                Some(rank) => names.push((rank, entry.owner.is_some(), at)),
                None if plain(&entry.says).to_lowercase().contains(&query) => in_text.push(at),
                None => {}
            }
        }
        names.sort_unstable();
        let sections = self.sections.iter().enumerate().filter(|(_, section)| section.plain.contains(&query));
        // One whose title has it says the most about it.
        let mut sections: Vec<_> = sections.map(|(at, section)| (!section.title.to_lowercase().contains(&query), at)).collect();
        sections.sort_unstable();
        Hits {
            names: names.into_iter().map(|(.., at)| at).collect(),
            in_text,
            sections: sections.into_iter().map(|(_, at)| at).collect(),
        }
    }

    /// Something of the guide that uses the name. Tests of HIDL run each of its examples.
    pub fn example_of(&self, entry: &Entry) -> Option<Vec<String>> {
        let component = entry.owner.as_deref().filter(|_| entry.group == COMPONENTS);
        // A script names an action by its text.
        let action = entry.name.strip_prefix("actions.").map(|action| format!("\"{action}\""));
        let (needle, inside) = match component {
            Some(owner) => (owner.split('.').next().unwrap_or(owner), Some(format!("{}:", entry.last()))),
            None => (action.as_deref().unwrap_or_else(|| entry.name.strip_prefix("core.").unwrap_or(&entry.name)), None),
        };
        let mut best: Option<Vec<&str>> = None;
        for lines in &self.fences {
            for (at, _) in lines.iter().enumerate().filter(|(_, line)| has_word(line, needle)) {
                let block = block_around(lines, at);
                let goes = |block: &[&str]| inside.as_deref().is_none_or(|word| block.iter().any(|line| has_word(line, word)));
                let block = if EXAMPLE.contains(&block.len()) && goes(block) {
                    block
                } else if inside.is_none() && !opens(lines[at]) {
                    &lines[at..=at]
                } else {
                    continue;
                };
                // A whole one goes before a line, and a short one before a long one.
                let worth = |block: &[&str]| (block.len() == 1, block.len());
                if best.as_deref().is_none_or(|best| worth(block) < worth(best)) {
                    best = Some(block.to_vec());
                }
            }
        }
        let best = best?;
        let indent = best.iter().filter(|line| !line.trim().is_empty()).map(|line| indent_of(line)).min().unwrap_or_default();
        Some(best.iter().map(|line| line.get(indent..).unwrap_or_default().trim_end().to_owned()).collect())
    }

    /// What is named in its text, and what names it, without its own parts.
    pub fn goes_with(&self, of: &Entry) -> Vec<usize> {
        let is_3d = !of.worlds.contains(&"2D");
        let mut found: Vec<usize> = named_in(&of.says).filter_map(|name| self.find(name, is_3d)).collect();
        found.extend(of.owner.as_deref().and_then(|owner| self.find(owner, is_3d)));
        let names_it = |entry: &Entry| named_in(&entry.says).any(|name| name == of.name);
        found.extend(self.entries.iter().enumerate().filter(|(_, entry)| names_it(entry)).map(|(at, _)| at));
        let mut names: Vec<&str> = Vec::new();
        found.retain(|at| {
            let entry = &self.entries[*at];
            let is_new = entry.name != of.name && entry.owner.as_deref() != Some(&*of.name) && !names.contains(&&*entry.name);
            if is_new {
                names.push(&entry.name);
            }
            is_new
        });
        found.truncate(MOST_BESIDE);
        found
    }

    /// What stands at a place of a script: an entry, or a word that several have. `line` and `column` count from 0, the column in
    /// letters.
    pub fn at(&self, text: &str, line: usize, column: usize) -> Option<Found> {
        let is_3d = ["3D", "3d"].iter().any(|word| text.contains(word));
        let lines: Vec<&str> = text.lines().collect();
        let written = lines.get(line)?;
        let letters: Vec<char> = written.chars().collect();
        let is_word = |at: usize| letters.get(at).is_some_and(|letter| letter.is_alphanumeric() || *letter == '_');
        let column = if is_word(column) || column == 0 { column } else { column - 1 };
        if !is_word(column) {
            return None;
        }
        let end = (column..).find(|at| !is_word(*at)).unwrap_or(column);
        let start = (0..=column).rev().take_while(|at| is_word(*at) || letters[*at] == '.').last().unwrap_or(column);
        let path: String = letters[start..end].iter().collect();
        let path = path.trim_start_matches('.');
        let before: String = letters[..start].iter().collect();
        if before.split_whitespace().next_back() == Some("on") && let Some(at) = self.find(&format!("on {path}"), is_3d) {
            return Some(Found::Entry(at));
        }
        let last = path.rsplit('.').next().unwrap_or(path);
        let is_layout = lines.iter().any(|line| line.trim() == LAYOUT);
        // A key of a document belongs to what is around it.
        if letters[end..].iter().find(|letter| !letter.is_whitespace()) == Some(&':') {
            let indent = indent_of(written);
            let around = lines[..line].iter().rev().filter(|line| !line.trim().is_empty() && indent_of(line) < indent);
            let around = around.map(|line| line.trim_start().split(|letter: char| !(letter.is_alphanumeric() || letter == '_')).next().unwrap_or_default());
            let of = |owner: &str| if is_layout { format!("{LAYOUT}.{owner}.{last}") } else { format!("{owner}.{last}") };
            if let Some(at) = around.take(2).find_map(|owner| self.find(&of(owner), is_3d)) {
                return Some(Found::Entry(at));
            }
        }
        if let Some(at) = is_layout.then(|| self.find(&format!("{LAYOUT}.{last}"), is_3d)).flatten() {
            return Some(Found::Entry(at));
        }
        let known = self.find(path, is_3d).or_else(|| self.find(&format!("me.{}", path.strip_prefix("this.")?), is_3d));
        if let Some(at) = known.or_else(|| self.find(last, is_3d)) {
            return Some(Found::Entry(at));
        }
        self.entries.iter().any(|entry| entry.last() == last).then(|| Found::Word(last.to_owned()))
    }
}

/// What a place in a script is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Entry(usize),
    Word(String),
}

const COMPONENTS: &str = "components";
/// The heading over the types of the library, which are names although they don't look like code.
const LIBRARY_TYPES: &str = "Types of the library";

/// What the parts of a layout stand under, and the heading over what all of them have.
const LAYOUT: &str = "layout";
const EVERY_PART: &str = "Properties of every element";

/// Which cell of a table is what.
#[derive(Clone, Copy)]
struct Cells {
    ty: Option<usize>,
    usual: Option<usize>,
    is_keys: bool,
}

/// Goes over a page from the top to its end.
struct Reads<'a> {
    all: &'a mut Reference,
    page: usize,
    path: &'a str,
    title: String,
    worlds: Vec<&'static str>,
    /// What the names under the last large heading are, and under the last one of any size.
    chapter: String,
    group: String,
    owner: Option<String>,
    /// A name whose text still goes on.
    described: Option<Entry>,
    /// Groups and lists whose fields are in another section, and the link to that section.
    alike: Vec<(Entry, String)>,
    cells: Option<Cells>,
    section: Section,
    /// The lines of an example, and whether it is HIDL.
    fence: Option<(bool, Vec<&'static str>)>,
}

impl<'a> Reads<'a> {
    fn new(all: &'a mut Reference, page: usize, path: &'a str) -> Self {
        let section = Section { title: String::new(), page, text: String::new(), plain: String::new() };
        Self {
            all,
            page,
            path,
            title: String::new(),
            worlds: Vec::new(),
            chapter: String::new(),
            group: String::new(),
            owner: None,
            described: None,
            alike: Vec::new(),
            cells: None,
            section,
            fence: None,
        }
    }

    fn line(&mut self, line: &'static str) {
        if let Some((is_hidl, mut lines)) = self.fence.take() {
            self.keep(line);
            if !line.starts_with("```") {
                lines.push(line);
                self.fence = Some((is_hidl, lines));
            } else if is_hidl {
                self.all.fences.push(lines);
            }
        } else if let Some(language) = line.strip_prefix("```") {
            self.keep(line);
            self.fence = Some((language.starts_with("hor"), Vec::new()));
        } else if line.starts_with("<!--") {
            // For whoever writes the guide.
            self.end_of_text();
        } else if line.starts_with('#') {
            let level = line.bytes().take_while(|byte| *byte == b'#').count();
            self.heading(level, line[level..].trim());
        } else if line.starts_with('|') && self.has_names() {
            self.end_of_text();
            self.row(line);
        } else {
            self.cells = None;
            match &mut self.described {
                Some(entry) if !line.trim().is_empty() => {
                    if !entry.says.is_empty() {
                        entry.says.push(' ');
                    }
                    entry.says.push_str(line.trim());
                }
                Some(_) => {}
                None => self.keep(line),
            }
        }
    }

    fn keep(&mut self, line: &str) {
        self.section.text.push_str(line);
        self.section.text.push('\n');
    }

    /// Whether the tables that come now have names in them.
    fn has_names(&self) -> bool {
        match self.path {
            ENGINE | LIBRARY => true,
            EXTENSIONS => self.chapter.contains("hex."),
            _ => false,
        }
    }

    fn end_of_text(&mut self) {
        if let Some(entry) = self.described.take() {
            self.all.add(entry);
        }
    }

    fn end_of_section(&mut self) {
        self.end_of_text();
        self.cells = None;
        let empty = Section { title: String::new(), page: self.page, text: String::new(), plain: String::new() };
        let mut section = std::mem::replace(&mut self.section, empty);
        if !section.text.trim().is_empty() {
            section.plain = plain(&format!("{}\n{}", section.title, section.text)).to_lowercase();
            self.all.sections.push(section);
        }
    }

    fn heading(&mut self, level: usize, title: &str) {
        self.end_of_section();
        self.section.title = plain(title);
        if level == 1 {
            self.title = plain(title);
        }
        if !self.has_tables() || level == 1 {
            return;
        }
        // A heading that is nothing but a name in code.
        let mut name = title.strip_prefix('`').and_then(|title| title.strip_suffix('`')).filter(|name| !name.contains('`'));
        if level == 2 {
            self.owner = None;
            let (worlds, group) = match title.split_once(": ") {
                Some(("2D", group)) => (vec!["2D"], group),
                Some(("3D", group)) => (vec!["3D"], group),
                _ => (Vec::new(), title),
            };
            self.worlds = worlds;
            self.chapter = match self.path {
                LIBRARY if title == LIBRARY_TYPES => "library types".to_owned(),
                LIBRARY => "library".to_owned(),
                EXTENSIONS if title.contains("hex.") => "extension API (hex.)".to_owned(),
                _ => small(&plain(group)),
            };
            if self.path == LIBRARY && !title.contains(' ') {
                name = Some(title);
            } else if title == "Actions" {
                self.owner = Some("actions".to_owned());
            }
        } else if self.chapter == "library types" {
            name = Some(title);
        }
        // What a layout is made of belongs to it, or hundreds of names would stand beside those of scripts.
        let of_layout = (self.path == ENGINE).then(|| match title.strip_suffix("` in a layout").and_then(|title| title.strip_prefix('`')) {
            Some(part) => Some(format!("{LAYOUT}.{part}")),
            None => (title == EVERY_PART).then(|| LAYOUT.to_owned()),
        });
        let of_layout = of_layout.flatten();
        let name = of_layout.as_deref().or(name);
        self.group = if name.is_some() || level == 2 { self.chapter.clone() } else { small(&plain(title)) };
        if let Some(name) = name {
            // A group of a component belongs to it.
            let owner = name.rsplit_once('.').map(|(owner, _)| owner.to_owned());
            self.described = Some(Entry {
                name: name.to_owned(),
                declared: String::new(),
                says: String::new(),
                usual: String::new(),
                worlds: self.worlds.clone(),
                group: self.group.clone(),
                owner,
            });
            self.owner = Some(name.to_owned());
        } else if level > 2 {
            self.owner = None;
        }
    }

    /// Gives groups and lists the fields of the sections that describe their contents.
    fn fill_alike(&mut self) {
        for (alias, link) in std::mem::take(&mut self.alike) {
            let is_shared = |entry: &&Entry| entry.owner.as_deref().is_some_and(|owner| link_to(owner) == link)
                && (alias.worlds.is_empty() || entry.worlds.is_empty() || entry.worlds.iter().any(|world| alias.worlds.contains(world)));
            let fields: Vec<_> = self.all.entries.iter().filter(is_shared).cloned().collect();
            let (name, worlds, group) = (alias.name.clone(), alias.worlds.clone(), alias.group.clone());
            self.all.add(alias);
            for mut field in fields {
                if !worlds.is_empty() {
                    field.worlds.clone_from(&worlds);
                }
                field.group.clone_from(&group);
                self.all.add(Entry { name: format!("{name}.{}", field.last()), owner: Some(name.clone()), ..field });
            }
        }
    }

    fn has_tables(&self) -> bool {
        [ENGINE, LIBRARY, EXTENSIONS].contains(&self.path)
    }

    fn row(&mut self, line: &str) {
        let written = cells_of(line);
        if written.is_empty() {
            return;
        }
        let Some(cells) = self.cells else {
            let named = |names: &[&str]| written.iter().position(|cell| names.contains(&&**cell));
            self.cells = Some(Cells { ty: named(&["Type", "Returns"]), usual: named(&["Without it"]), is_keys: named(&["Keys"]).is_some() });
            return;
        };
        let cell = |at: Option<usize>| at.and_then(|at| written.get(at)).map(String::as_str).unwrap_or_default();
        let ty = plain(cell(cells.ty));
        let last = cell(written.len().checked_sub(1));
        if ty == "a group" {
            // It has a heading of its own, which says what is in it, or shares the one of a group with the same fields.
            let name = self.whole_name(name_of(between_backticks(cell(Some(0))).next().unwrap_or_default()));
            let link = cell(cells.ty).split_once("(#").and_then(|(_, link)| link.strip_suffix(')'));
            if let Some(link) = link.filter(|link| *link != link_to(&name)) {
                let (worlds, group, owner) = (self.worlds.clone(), self.group.clone(), self.owner.clone());
                let entry = Entry { name, declared: String::new(), says: last.to_owned(), usual: String::new(), worlds, group, owner };
                self.alike.push((entry, link.to_owned()));
            }
            return;
        }
        let says = if cells.is_keys { format!("Keys: {last}") } else { last.to_owned() };
        for code in between_backticks(cell(Some(0))) {
            let (name, shown) = match self.path {
                EXTENSIONS => match code.strip_prefix("struct ").or_else(|| code.strip_prefix("enum ")) {
                    Some(made) => (format!("hex.{}", name_of(made)), code.to_owned()),
                    None => (format!("hex.{}", name_of(code)), format!("hex.{code}")),
                },
                _ => (self.whole_name(name_of(code)), code.to_owned()),
            };
            let declared = if ty.is_empty() { shown } else { format!("{shown}: {ty}") };
            let entry = Entry {
                name,
                declared,
                says: says.clone(),
                usual: plain(cell(cells.usual)),
                worlds: self.worlds.clone(),
                group: self.group.clone(),
                owner: self.owner.clone(),
            };
            if self.path == ENGINE && self.chapter == COMPONENTS && entry.owner.is_some()
                && let Some(item) = ty.strip_prefix("list<").and_then(|item| item.strip_suffix('>'))
            {
                self.alike.push((entry.clone(), link_to(item)));
            }
            self.all.add(entry);
        }
    }

    /// The name with what it is a part of, `me.position`. One of the library has it already.
    fn whole_name(&self, name: &str) -> String {
        match &self.owner {
            Some(owner) if !name.contains('.') && !name.starts_with("on ") => format!("{owner}.{name}"),
            _ => name.to_owned(),
        }
    }
}

/// The name in something that is declared: `query(tag: tag)` is `query`, and `on change health(old)` is `on change`.
fn name_of(code: &str) -> &str {
    let name = code.split(['(', '{', ':']).next().unwrap_or(code).trim();
    match name.strip_prefix("on ").and_then(|rest| rest.find(' ')) {
        Some(end) => &name[.."on ".len() + end],
        None => name,
    }
}

fn cells_of(line: &str) -> Vec<String> {
    const BAR: &str = "\u{0}";
    let line = line.trim().replace("\\|", BAR);
    let inner = line.strip_prefix('|').unwrap_or(&line);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let cells: Vec<String> = inner.split('|').map(|cell| cell.trim().replace(BAR, "|")).collect();
    // The line below the names of the columns.
    if cells.iter().all(|cell| !cell.is_empty() && cell.bytes().all(|byte| byte == b'-')) { Vec::new() } else { cells }
}

/// How a page links to the heading with this name.
fn link_to(name: &str) -> String {
    name.replace('.', "").to_lowercase()
}

fn between_backticks(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

/// The names in a text that stand between backticks.
fn named_in(text: &str) -> impl Iterator<Item = &str> {
    between_backticks(text).map(name_of).filter(|name| !name.is_empty())
}

/// The text without the signs of Markdown.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['`', '[', '*']) {
        out.push_str(&rest[..at]);
        let sign = rest.as_bytes()[at];
        rest = &rest[at + 1..];
        let link = (sign == b'[').then(|| rest.split_once("](")).flatten();
        let link = link.and_then(|(shown, behind)| Some((shown, behind.split_once(')')?.1)));
        match (sign, link) {
            // A list in code is none, and neither is a link over several lines.
            (b'[', Some((shown, behind))) if !shown.contains([']', '\n']) => {
                out.push_str(&plain(shown));
                rest = behind;
            }
            (b'[', _) => out.push('['),
            (b'*', _) if !rest.starts_with('*') && !out.ends_with('*') => out.push('*'),
            (b'*', _) => rest = rest.strip_prefix('*').unwrap_or(rest),
            _ => {}
        }
    }
    out.push_str(rest);
    out
}

/// The text with a small first letter, unless a name begins it.
fn small(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_lowercase().chain(letters).collect())
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_letter(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// Whether the word stands in the line for itself and not in a comment.
fn has_word(line: &str, word: &str) -> bool {
    let code = line.split("//").next().unwrap_or(line);
    code.match_indices(word).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + word.len()..].chars().next();
        !before.is_some_and(|letter| is_letter(letter) || letter == '.') && !(word.ends_with(is_letter) && after.is_some_and(is_letter))
    })
}

/// How many more brackets the line opens than it closes.
fn depth_of(line: &str) -> i32 {
    line.bytes().map(|byte| i32::from(byte == b'{') - i32::from(byte == b'}')).sum()
}

fn opens(line: &str) -> bool {
    depth_of(line) > 0
}

/// What the line opens, or else what is around it, to its closing bracket.
fn block_around<'a, 'b>(lines: &'b [&'a str], at: usize) -> &'b [&'a str] {
    let start = if opens(lines[at]) {
        Some(at)
    } else {
        let indent = indent_of(lines[at]);
        (0..at).rev().find(|above| !lines[*above].trim().is_empty() && indent_of(lines[*above]) < indent && opens(lines[*above]))
    };
    let Some(start) = start else { return &lines[at..=at] };
    let mut depth = 0;
    for (end, line) in lines.iter().enumerate().skip(start) {
        depth += depth_of(line);
        if depth <= 0 {
            return &lines[start..=end];
        }
    }
    &lines[at..=at]
}

#[cfg(test)]
mod tests;
