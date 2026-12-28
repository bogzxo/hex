//! The rows of the list for everything: what each of them says, what it leads to, and how those of several kinds stand together.

use std::path::{Path, PathBuf};

use horizon_ui::commands::rank_match;
use horizon_ui::lists::LineSign;
use horizon_ui::look::{Icon, Ink, files};
use horizon_ui::palette::PaletteRow;
use unicode_segmentation::UnicodeSegmentation;

use crate::app::outline::sign_of;
use crate::editor::TabId;
use crate::palette::{FoundCommand, PaletteCommand, chosen_match_spans};
use crate::search::{GO_TO_ALL_MOST, SymbolEntry, SymbolsLeftOut};
use crate::settings::SettingInShort;
use crate::words::counted;

/// How many rows the first group shows at most, and each of the others.
const FIRST: usize = 8;
const OTHERS: usize = 5;
/// A match worse than this has the letters only somewhere, in their order.
const LOOSE: i32 = 5;
/// The longest text of a line that is shown beside its number.
const LINE_LETTERS: usize = 90;

/// What a row does when it is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum NavTarget {
    /// Open a file, at a line and a column counted from 0 when there are any.
    File {
        path: PathBuf,
        line: Option<usize>,
        column: Option<usize>,
    },
    /// Move the caret of the document in front, counted from 0.
    Line { line: usize, column: usize },
    /// Bring an open tab to the front.
    Tab(TabId),
    /// Run the command with this id.
    Command(String),
    /// Open the settings at the one with this key.
    Setting(String),
    /// Look for this in the text of all files.
    Search(String),
    /// Go on with this sign in the line.
    Sign(&'static str),
    /// Show all of a group.
    More(Kind),
    /// Read the names of the large files too.
    LargeFiles,
}

impl NavTarget {
    pub(in crate::app::navigation) fn at(path: PathBuf, line: usize, column: usize) -> Self {
        Self::File { path, line: Some(line), column: Some(column) }
    }

    /// What its row is known by. It is the same for as long as the row leads to the same.
    fn id(&self) -> String {
        match self {
            Self::File { path, line, column } => format!("file:{}:{line:?}:{column:?}", path.display()),
            Self::Line { line, column } => format!("line:{line}:{column}"),
            Self::Tab(id) => format!("tab:{id:?}"),
            Self::Command(id) => format!("command:{id}"),
            Self::Setting(key) => format!("setting:{key}"),
            Self::Search(_) => "search".to_owned(),
            Self::Sign(sign) => format!("sign:{sign}"),
            Self::More(kind) => format!("more:{kind:?}"),
            Self::LargeFiles => "large".to_owned(),
        }
    }
}

/// A row, and what it leads to. The head of a group leads nowhere.
#[derive(Debug, Clone)]
pub(in crate::app) struct NavRow {
    pub(in crate::app) shown: PaletteRow,
    pub(in crate::app::navigation) target: Option<NavTarget>,
}

impl NavRow {
    pub(in crate::app::navigation) fn new(name: impl Into<String>, target: NavTarget) -> Self {
        Self { shown: PaletteRow::new(target.id(), name), target: Some(target) }
    }

    pub(in crate::app::navigation) fn head(name: impl Into<String>) -> Self {
        Self { shown: PaletteRow::head(name), target: None }
    }

    /// Changes what it shows.
    pub(in crate::app::navigation) fn with(mut self, change: impl FnOnce(PaletteRow) -> PaletteRow) -> Self {
        self.shown = change(self.shown);
        self
    }

    fn saying(self, says: impl Into<String>) -> Self {
        self.with(|row| row.saying(says))
    }
}

/// The parts that say something, one after the other.
fn joined(parts: &[&str]) -> String {
    parts.iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(", ")
}

/// A folder of the project as it is read.
fn folder_said(folder: &str) -> String {
    folder.replace('/', " / ")
}

/// Text shortened to `most` letters, with an ellipsis.
fn shorten(text: &str, most: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(most.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

/// The sign of a file by its name.
fn file_sign(name: &str) -> LineSign {
    LineSign::File(files::kind_of(Path::new(name)).0)
}

// ----- one of each kind -------------------------------------------------------------------------

pub(in crate::app::navigation) fn command_row(command: &PaletteCommand, found: &FoundCommand, typed: &str) -> NavRow {
    let why = match (found.is_on, command.when.requirement_label()) {
        (true, _) => "",
        (false, "") => "not now",
        (false, why) => why,
    };
    let also = found.other_name.map(|words| format!("also called {words}")).unwrap_or_default();
    let says = joined(&[&command.category, &command.detail, why, &also]);
    let row = NavRow::new(command.label.as_str(), NavTarget::Command(command.id.clone()));
    row.with(|mut row| {
        row.sign = Icon::named(&command.icon).map(|icon| LineSign::Icon(icon, Ink::default()));
        row.saying(says).with_keys(&command.shortcut).off(!found.is_on).marked(typed)
    })
}

pub(in crate::app::navigation) fn file_row(name: &str, folder: &str, target: NavTarget, typed: &str) -> NavRow {
    let marks = chosen_match_spans(name, typed);
    NavRow::new(name, target).with(|row| row.with_sign(file_sign(name)).saying(folder_said(folder)).with_marks(marks))
}

pub(in crate::app::navigation) fn tab_row(name: &str, folder: &str, notes: &[&str], id: TabId, typed: &str) -> NavRow {
    let mut parts = vec![folder];
    parts.extend(notes);
    let marks = chosen_match_spans(name, typed);
    let says = folder_said(&joined(&parts));
    NavRow::new(name, NavTarget::Tab(id)).with(|row| row.with_sign(file_sign(name)).saying(says).with_marks(marks))
}

/// A declaration of the document in front, or of any file of the project.
pub(in crate::app::navigation) fn symbol_row(entry: &SymbolEntry, typed: &str, is_of_the_project: bool) -> NavRow {
    let line = format!("line {}", entry.line + 1);
    let (file, target) = if is_of_the_project {
        (entry.relative.as_str(), NavTarget::at(entry.path.clone(), entry.line, entry.column))
    } else {
        ("", NavTarget::Line { line: entry.line, column: entry.column })
    };
    let typed = split_container_query(typed).map_or(typed, |(_, name)| name);
    let marks = chosen_match_spans(&entry.name, typed);
    let (sign, kind) = sign_of(entry.kind);
    // What is declared inside something stands in below it, while all of them stand in their order.
    let depth = usize::from(!is_of_the_project && typed.is_empty() && !entry.container.is_empty());
    NavRow::new(entry.name.as_str(), target).with(|mut row| {
        row.sign = Icon::named(sign).map(|sign| LineSign::Icon(sign, Ink::Code(kind)));
        row.saying(joined(&[&entry.container, file, &line])).inset(depth).with_marks(marks)
    })
}

pub(in crate::app::navigation) fn setting_row(setting: &SettingInShort, typed: &str) -> NavRow {
    let says = joined(&[&setting.section, &setting.value]);
    let row = NavRow::new(setting.name.as_str(), NavTarget::Setting(setting.key.clone()));
    row.with(|row| row.with_icon(Icon::GEAR).saying(says).marked(typed))
}

/// The settings that fit to what is typed: those with it in their name first, then those where every word is in the name or its
/// part of the settings, or begins one of the words it is known by. A guess is no use here.
pub(in crate::app::navigation) fn settings_found(settings: &[SettingInShort], typed: &str) -> Vec<NavRow> {
    let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
    let fits = |setting: &SettingInShort| {
        let said = format!("{} {}", setting.name, setting.section).to_lowercase();
        let known_by = setting.words.to_lowercase();
        words.iter().all(|word| said.contains(word) || known_by.split_whitespace().any(|known| known.starts_with(word)))
    };
    let rank = |setting: &SettingInShort| match rank_match(&setting.name, typed) {
        Some(rank) if rank < LOOSE => Some(rank),
        _ => fits(setting).then_some(LOOSE),
    };
    let mut found: Vec<_> = settings.iter().filter_map(|setting| Some((rank(setting)?, setting))).collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, setting)| setting_row(setting, typed)).collect()
}

/// All commands: those used last, then each below the head of its category, and at the end those that can't run now.
pub(in crate::app::navigation) fn commands_by_category(commands: &[PaletteCommand], found: &[FoundCommand]) -> Vec<NavRow> {
    let row = |found: &FoundCommand| {
        // The head says it already.
        let command = PaletteCommand { category: String::new(), ..commands[found.at].clone() };
        command_row(&command, found, "")
    };
    let mut parts: Vec<(&str, Vec<NavRow>)> = Vec::new();
    for found in found {
        let command = &commands[found.at];
        let (head, row) = match (found.is_on, found.is_recent) {
            (false, _) => ("Not now", command_row(command, found, "")),
            (true, true) => (LAST_USED, command_row(command, found, "")),
            (true, false) if command.category.is_empty() => ("Others", row(found)),
            (true, false) => (command.category.as_str(), row(found)),
        };
        match parts.iter_mut().find(|(known, _)| *known == head) {
            Some((_, rows)) => rows.push(row),
            None => parts.push((head, vec![row])),
        }
    }
    parts.into_iter().flat_map(|(head, rows)| std::iter::once(NavRow::head(head)).chain(rows)).collect()
}

/// The head of what was used last.
pub(in crate::app::navigation) const LAST_USED: &str = "Last used";

/// What each sign in front of the words narrows the list to.
const SIGNS: [(&str, &str, Icon); 5] = [
    (">", "Commands", Icon::LIST),
    ("@", "Names in this file", Icon::SEARCH),
    ("#", "Names in the project", Icon::SEARCH),
    (":", "A line of this file", Icon::SEARCH),
    ("=", "Calculate", Icon::SEARCH),
];

pub(in crate::app::navigation) fn sign_row(name: &str, sign: &'static str, icon: Icon) -> NavRow {
    NavRow::new(name, NavTarget::Sign(sign)).with(|row| row.with_icon(icon).with_keys(sign))
}

pub(in crate::app::navigation) fn sign_rows() -> Vec<NavRow> {
    SIGNS.iter().map(|&(sign, name, icon)| sign_row(name, sign, icon)).collect()
}

/// The search in the text of all files, and what it would find once that is known: how many hits in how many files.
pub(in crate::app::navigation) fn text_rows(typed: &str, found: Option<&TextFound>, keys: &str) -> [NavRow; 2] {
    let quoted = format!("\u{201c}{typed}\u{201d}");
    let (head, name) = match found {
        None => ("In the text".to_owned(), quoted),
        Some(TextFound { hits: 0, .. }) => ("In the text".to_owned(), format!("{quoted}, no hits")),
        Some(found) => {
            let hits = if found.is_cut { format!("more than {}", counted(found.hits, "hit")) } else { counted(found.hits, "hit") };
            (format!("In the text of {}", counted(found.files, "file")), format!("{quoted}, {hits}"))
        }
    };
    let row = NavRow::new(name, NavTarget::Search(typed.to_owned())).saying("Search in all files");
    [NavRow::head(head), row.with(|row| row.with_icon(Icon::SEARCH).with_keys(keys).spare())]
}

/// What was left out when the names of the project were read, and the row that reads the large files too.
pub(in crate::app::navigation) fn left_out_rows(left_out: &SymbolsLeftOut, reads_large: bool) -> Vec<NavRow> {
    let says = left_out.says(reads_large);
    if says.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![NavRow::head(says)];
    if left_out.has_large(reads_large) {
        let row = NavRow::new("Search them too", NavTarget::LargeFiles).saying("Takes longer, one file after the other");
        rows.push(row.with(|row| row.with_icon(Icon::SEARCH).spare()));
    }
    rows
}

/// How often something stands in the text of the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app::navigation) struct TextFound {
    pub hits: usize,
    pub files: usize,
    /// There are more than those that were counted.
    pub is_cut: bool,
}

// ----- the lines of the document in front -------------------------------------------------------

/// Splits `Container.Name`, which narrows a search for declarations.
pub(in crate::app::navigation) fn split_container_query(query: &str) -> Option<(&str, &str)> {
    let (container, name) = query.rsplit_once('.')?;
    let (container, name) = (container.trim(), name.trim());
    (!container.is_empty()).then_some((container, name))
}

/// The line that is typed first, then the lines whose numbers start with it. Letters look in the text of the lines.
pub(in crate::app::navigation) fn line_rows(lines: &[String], rest: &str) -> Vec<NavRow> {
    let count = lines.len();
    let row_for = |line: usize, column: usize, name: String| {
        let says = shorten(lines.get(line).map_or("", String::as_str), LINE_LETTERS);
        NavRow::new(name, NavTarget::Line { line, column }).saying(says)
    };
    let asked = rest.trim();
    if asked.is_empty() || count == 0 {
        // No list of every line.
        return Vec::new();
    }

    let mut parts = asked.splitn(2, ':');
    let first = parts.next().unwrap_or("").trim();
    let column = parts.next().and_then(|column| column.trim().parse::<usize>().ok());
    if let Ok(number) = first.parse::<usize>() {
        let line = number.clamp(1, count) - 1;
        let said = match (column, number > count) {
            (_, true) => format!("Go to line {} (the last, {number} is past the end)", line + 1),
            (Some(column), false) => format!("Go to line {}, column {column}", line + 1),
            (None, false) => format!("Go to line {}", line + 1),
        };
        // The same count as in the status bar.
        let at = column.map_or(0, |column| {
            let mut letters = lines[line].grapheme_indices(true);
            letters.nth(column.saturating_sub(1)).map_or(lines[line].len(), |(at, _)| at)
        });
        let mut rows = vec![row_for(line, at, said)];
        if column.is_none() && number >= 1 {
            // Numbers that start with what was typed, shortest first: 13, then 130 to 139, then 1300 and on.
            let (mut width, mut low) = (1_usize, number);
            while low <= count && rows.len() < GO_TO_ALL_MOST {
                let high = low.saturating_add(width - 1).min(count);
                let from = if width == 1 { low + 1 } else { low };
                let room = GO_TO_ALL_MOST - rows.len();
                rows.extend((from..=high).take(room).map(|line| row_for(line - 1, 0, line.to_string())));
                let Some(next) = low.checked_mul(10) else { break };
                (low, width) = (next, width.saturating_mul(10));
            }
        }
        return rows;
    }

    let needle = asked.to_lowercase();
    let holds = |text: &&String| {
        if needle.is_ascii() && text.is_ascii() {
            let (text, needle) = (text.as_bytes(), needle.as_bytes());
            text.windows(needle.len()).any(|part| part.eq_ignore_ascii_case(needle))
        } else {
            text.to_lowercase().contains(&needle)
        }
    };
    let found = lines.iter().enumerate().filter(|(_, text)| holds(text)).take(GO_TO_ALL_MOST);
    found.map(|(line, _)| row_for(line, 0, (line + 1).to_string())).collect()
}

/// Where the caret is, while no number is typed yet.
pub(in crate::app::navigation) fn line_now(lines: &[String], line: usize, column: usize) -> Option<NavRow> {
    let text = shorten(lines.get(line)?, LINE_LETTERS);
    let name = format!("Line {} of {}", line + 1, lines.len());
    Some(NavRow::new(name, NavTarget::Line { line, column }).saying(text))
}

// ----- several kinds in one list ----------------------------------------------------------------

/// What the rows of a group are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    Commands,
    Names,
    Files,
    Settings,
}

impl Kind {
    const fn head(self) -> &'static str {
        match self {
            Self::Commands => "Commands",
            Self::Names => "Names",
            Self::Files => "Files",
            Self::Settings => "Settings",
        }
    }

    fn more(self, many: usize) -> String {
        counted(
            many,
            match self {
                Self::Commands => "more command",
                Self::Names => "more name",
                Self::Files => "more file",
                Self::Settings => "more setting",
            },
        )
    }
}

/// All of one kind that fit to what is typed, the best ones first.
#[derive(Debug, Clone)]
pub(in crate::app::navigation) struct Group {
    pub kind: Kind,
    pub rows: Vec<NavRow>,
    /// None of them has what is typed as it is typed, the letters are only somewhere.
    pub is_a_guess: bool,
}

impl Group {
    /// A group of names, where only the names say how well they fit.
    pub fn of_names<'a>(kind: Kind, rows: Vec<NavRow>, names: impl Iterator<Item = &'a str>, typed: &str) -> Self {
        let is_a_guess = !names.take(FIRST).any(|name| fits_well(name, typed));
        Self { kind, rows, is_a_guess }
    }
}

/// Whether every word that is typed is in `text` as it is typed, or begins its parts.
fn fits_well(text: &str, typed: &str) -> bool {
    typed.split_whitespace().all(|word| rank_match(text, word).is_some_and(|rank| rank < LOOSE))
}

/// The groups that are listed. What is only a guess gives way to what fits, but files that somebody looks for stay.
fn listed(groups: &[Group]) -> Vec<&Group> {
    let fits = groups.iter().any(|group| !group.rows.is_empty() && !group.is_a_guess);
    let is_listed = |at: usize, group: &Group| {
        !group.rows.is_empty() && (!group.is_a_guess || !fits || (at == 0 && group.kind == Kind::Files))
    };
    groups.iter().enumerate().filter(|&(at, group)| is_listed(at, group)).map(|(_, group)| group).collect()
}

/// How many there are in all listed groups, also those that aren't shown yet.
pub(in crate::app::navigation) fn how_many(groups: &[Group]) -> usize {
    listed(groups).iter().map(|group| group.rows.len()).sum()
}

/// The groups below each other, each with its best rows and, where there are more, a row that shows the others. Those in `whole` show
/// all of their rows, and so does a group that is alone.
pub(in crate::app::navigation) fn one_list(groups: &[Group], whole: &[Kind], spare: &[NavRow]) -> Vec<NavRow> {
    let shown = listed(groups);
    let mut list = Vec::new();
    for (at, group) in shown.iter().enumerate() {
        let most = if at == 0 { FIRST } else { OTHERS };
        let all = group.rows.len();
        // A single one takes no more room than the row that says that it is there.
        let is_whole = whole.contains(&group.kind) || shown.len() == 1 || all <= most + 1;
        let many = if is_whole { all } else { most };
        list.push(NavRow::head(group.kind.head()));
        list.extend(group.rows[..many].iter().cloned());
        if many < all {
            let more = NavRow::new(group.kind.more(all - many), NavTarget::More(group.kind));
            list.push(more.with(|row| row.with_icon(Icon::MORE).spare()));
        }
    }
    list.extend(spare.iter().cloned());
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(kind: Kind, many: usize, is_a_guess: bool) -> Group {
        let row = |at: usize| NavRow::new(format!("{kind:?} {at}"), NavTarget::Command(format!("{kind:?}{at}")));
        Group { kind, rows: (0..many).map(row).collect(), is_a_guess }
    }

    fn names(list: &[NavRow]) -> Vec<&str> {
        list.iter().map(|row| row.shown.name.as_str()).collect()
    }

    #[test]
    fn each_kind_shows_its_best_and_a_row_for_the_others() {
        let groups = [group(Kind::Commands, 43, false), group(Kind::Names, 6, false), group(Kind::Files, 7, false)];
        let list = one_list(&groups, &[], &[]);
        let names = names(&list);
        assert_eq!(names[..2], ["Commands", "Commands 0"]);
        assert_eq!(names[8..11], ["Commands 7", "35 more commands", "Names"]);
        assert_eq!(names[11..17], ["Names 0", "Names 1", "Names 2", "Names 3", "Names 4", "Names 5"], "no row for a single one");
        assert_eq!(names[names.len() - 2..], ["Files 4", "2 more files"]);
        let whole = one_list(&groups, &[Kind::Files], &[]);
        assert_eq!(whole.last().map(|row| row.shown.name.as_str()), Some("Files 6"));
        assert_eq!(one_list(&groups[..1], &[], &[]).len(), 44, "one that is alone shows all");
    }

    #[test]
    fn a_guess_gives_way_to_what_fits() {
        let guess = [group(Kind::Commands, 3, true), group(Kind::Files, 1, false), group(Kind::Settings, 0, false)];
        assert_eq!(names(&one_list(&guess, &[], &[])), ["Files", "Files 0"]);
        let files = [group(Kind::Files, 1, true), group(Kind::Commands, 1, false)];
        assert_eq!(names(&one_list(&files, &[], &[])), ["Files", "Files 0", "Commands", "Commands 0"], "somebody looks for files");
        let only = [group(Kind::Commands, 1, true)];
        assert_eq!(names(&one_list(&only, &[], &[])).len(), 2);
    }

    #[test]
    fn a_number_goes_to_a_line_and_letters_to_what_is_in_it() {
        let lines: Vec<String> = (1..=140).map(|line| format!("  text {line}")).collect();
        let list = line_rows(&lines, "13");
        assert_eq!(names(&list)[..3], ["Go to line 13", "130", "131"]);
        assert_eq!(list[0].shown.says, "text 13");
        assert_eq!(names(&line_rows(&lines, "900"))[0], "Go to line 140 (the last, 900 is past the end)");
        assert_eq!(line_rows(&lines, "2:4")[0].target, Some(NavTarget::Line { line: 1, column: 3 }));
        assert_eq!(names(&line_rows(&lines, "TEXT 77")), ["77"]);
        assert!(line_rows(&lines, " ").is_empty() && line_rows(&[], "1").is_empty());
    }
    #[test]
    fn a_setting_is_found_by_its_name_its_part_and_the_words_for_it() {
        let setting = |key: &str, name: &str, section: &str, words: &str| SettingInShort {
            key: key.to_owned(),
            name: name.to_owned(),
            section: section.to_owned(),
            words: words.to_owned(),
            value: "on".to_owned(),
        };
        let all = [
            setting("smooth", "Smooth jumps of the view", "Editor, Cursor", "animation glide"),
            setting("blink", "Blinking caret", "Editor, Cursor", "cursor flash"),
            setting("size", "Text size", "Editor, Font", "zoom"),
        ];
        assert_eq!(names(&settings_found(&all, "jumps")), ["Smooth jumps of the view"]);
        assert_eq!(names(&settings_found(&all, "cursor blinking")), ["Blinking caret"]);
        assert_eq!(names(&settings_found(&all, "gli")), ["Smooth jumps of the view"], "a word it is known by");
        assert!(settings_found(&all, "othump").is_empty(), "letters that are only somewhere say nothing");
        assert_eq!(settings_found(&all, "text")[0].shown.says, "Editor, Font, on");
    }

    #[test]
    fn all_commands_stand_below_their_heads_and_those_that_cannot_run_last() {
        let command = |id: &str, category: &str| {
            let action = crate::bridge::AppAction::RunCommand(id.to_owned());
            PaletteCommand::new(id, id, action).with_category(category)
        };
        let commands = [command("one", "File"), command("two", "Edit"), command("three", "File"), command("off", "Edit")];
        let not_now = std::collections::HashSet::from(["off".to_owned()]);
        let found = crate::palette::find_commands(&commands, &not_now, &[], "", &["three".to_owned()]);
        let list = commands_by_category(&commands, &found);
        assert_eq!(names(&list), ["Last used", "three", "File", "one", "Edit", "two", "Not now", "off"]);
        assert!(list.last().is_some_and(|row| row.shown.is_off && row.shown.says.starts_with("Edit, ")), "{list:?}");
    }

    #[test]
    fn the_search_in_the_text_says_what_it_would_find() {
        let said = |found: Option<TextFound>| text_rows("jump", found.as_ref(), "Ctrl+Shift+F").map(|row| row.shown.name);
        assert_eq!(said(None), ["In the text", "\u{201c}jump\u{201d}"]);
        let found = |hits, files, is_cut| Some(TextFound { hits, files, is_cut });
        assert_eq!(said(found(0, 0, false)), ["In the text", "\u{201c}jump\u{201d}, no hits"]);
        assert_eq!(said(found(23, 4, false)), ["In the text of 4 files", "\u{201c}jump\u{201d}, 23 hits"]);
        assert_eq!(said(found(5000, 1, true)), ["In the text of 1 file", "\u{201c}jump\u{201d}, more than 5000 hits"]);
    }
}
