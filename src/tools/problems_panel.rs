//! The Problems panel: what is wrong in the code, by its file, with filters and with what repairs it, and whether the file on
//! screen was looked at in the first place.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use horizon_input::{Key, Modifiers};
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineSign, LineSource, LineTool, ListLine};
use horizon_ui::look::files::kind_of;
use horizon_ui::look::parts::Variant;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::EventCtx;
use horizon_ui::menus::MenuEntries;

use crate::app::convert_all::{CONVERT_ALL, CONVERT_ALL_SAYS, is_old_field};
use crate::bridge::{AppAction, DiagnosticItem, Severity};
use crate::tools::{Checked, Help};
use crate::tools::explain::Explanation;

// The parts of the view.
const FILTERS: &str = "filters";
const CHECKED: &str = "checked";
const LIST: &str = "list";

const BY_FILE: &str = "by-file";
const COPY: &str = "copy";
const COPY_ALL: &str = "copy-all";
const FORGET: &str = "forget";
const FIX: &str = "fix";
const CONVERT: &str = "convert";
const OTHER_WORDS: &str = "other-words";
const SET_UP: &str = "set-up";
const TRUST: &str = "trust";

/// What a problem counts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Error,
    Warning,
    /// What could be faster, information and hints.
    Note,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Error, Self::Warning, Self::Note];

    fn of(item: &DiagnosticItem) -> Self {
        match item.severity {
            Severity::Error => Self::Error,
            Severity::Warning if !item.is_perf() => Self::Warning,
            _ => Self::Note,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Error => "Errors",
            Self::Warning => "Warnings",
            Self::Note => "Notes",
        }
    }

    const fn sign(self) -> (Icon, Tone) {
        match self {
            Self::Error => (Icon::ERROR, Tone::Danger),
            Self::Warning => (Icon::WARNING, Tone::Warning),
            Self::Note => (Icon::INFO, Tone::Info),
        }
    }
}

/// The icon of one problem.
fn sign_of(item: &DiagnosticItem) -> (Icon, Tone) {
    match (Kind::of(item), item.severity) {
        (Kind::Note, Severity::Warning) => (Icon::HEAT, Tone::Warning),
        (Kind::Note, _) if item.is_perf() => (Icon::HEAT, Tone::Info),
        (Kind::Note, Severity::Hint) => (Icon::HINT, Tone::Neutral),
        (kind, _) => kind.sign(),
    }
}

/// `scripts/Gate.hor:12:4: error: ...`, as compilers write it.
fn written(item: &DiagnosticItem) -> String {
    let DiagnosticItem { path, line, column, severity, message, .. } = item;
    format!("{}:{}:{}: {}: {message}", path.display(), line + 1, column + 1, severity.label())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    File(PathBuf),
    /// The problem with this number.
    Problem(usize),
}

/// What there is to show.
#[derive(Clone, Default, PartialEq)]
pub struct Problems {
    pub items: Arc<[DiagnosticItem]>,
    /// What is known about the problem with the same number. Its row says that, and offers its repair and the words of the
    /// compiler.
    pub explanations: Vec<Option<Explanation>>,
    /// The words of the compiler are shown first.
    pub raw_first: bool,
    /// The folder of the project, so that a file doesn't say all the way to it.
    pub root: Option<PathBuf>,
}

impl Problems {
    fn explanation(&self, index: usize) -> Option<&Explanation> {
        self.explanations.get(index)?.as_ref()
    }
}

/// The rows, and what their lines are made from.
struct Listed {
    shown: Rc<Problems>,
    rows: Vec<Row>,
    /// The problems that say the other one of their two texts.
    flipped: HashSet<usize>,
    hidden: [bool; 3],
    is_by_file: bool,
    folded: HashSet<PathBuf>,
}

/// What the panel shows and does.
pub struct ProblemsModel {
    shown: Rc<Problems>,
    flipped: HashSet<usize>,
    counts: [usize; 3],
    /// Whether something can be converted in the whole project.
    has_old_fields: bool,
    hidden: [bool; 3],
    is_by_file: bool,
    folded: HashSet<PathBuf>,
    listed: Rc<Listed>,
    /// The row that is chosen.
    chosen: Option<usize>,
    /// The file on screen and what is known about it.
    file: Option<PathBuf>,
    checked: Checked,
    asks: Asks,
    app_actions: Vec<AppAction>,
    wants_to_forget: bool,
    wants_fix: Option<DiagnosticItem>,
}

pub type ProblemsPanel = View<ProblemsModel>;

impl Default for ProblemsModel {
    fn default() -> Self {
        let shown = Rc::<Problems>::default();
        let mut model = Self {
            listed: Rc::new(Listed {
                shown: Rc::clone(&shown),
                rows: Vec::new(),
                flipped: HashSet::new(),
                hidden: [false; 3],
                is_by_file: true,
                folded: HashSet::new(),
            }),
            shown,
            flipped: HashSet::new(),
            counts: [0; 3],
            has_old_fields: false,
            hidden: [false; 3],
            is_by_file: true,
            folded: HashSet::new(),
            chosen: None,
            file: None,
            checked: Checked::NoFile,
            asks: Asks::default(),
            app_actions: Vec::new(),
            wants_to_forget: false,
            wants_fix: None,
        };
        model.lay(&Arc::default());
        model
    }
}

impl Listed {
    fn shows(&self, item: &DiagnosticItem) -> bool {
        !self.hidden[Kind::of(item) as usize]
    }

    fn problem_at(&self, at: usize) -> Option<usize> {
        match self.rows.get(at)? {
            Row::Problem(index) => Some(*index),
            Row::File(_) => None,
        }
    }

    fn file_line(&self, path: &Path) -> ListLine {
        let of_it = self.shown.items.iter().filter(|item| item.path == path && self.shows(item));
        let mut counts = [0; 3];
        of_it.for_each(|item| counts[Kind::of(item) as usize] += 1);
        let says = Kind::ALL.into_iter().zip(counts).filter(|(_, count)| *count > 0);
        let folder = path.parent().unwrap_or(Path::new(""));
        let folder = self.shown.root.as_ref().and_then(|root| folder.strip_prefix(root).ok()).unwrap_or(folder);
        ListLine {
            sign: Some(LineSign::File(kind_of(path).0)),
            name: file_name(path),
            note: folder.to_string_lossy().replace('\\', "/"),
            says: says.map(|(kind, count)| (count.to_string(), kind.sign().1)).collect(),
            opens: Some(!self.folded.contains(path)),
            is_head: true,
            ..ListLine::default()
        }
    }

    fn problem_line(&self, index: usize) -> ListLine {
        let item = &self.shown.items[index];
        let (icon, tone) = sign_of(item);
        let line = item.line + 1;
        let place = if self.is_by_file { format!("line {line}") } else { format!("{} {line}", file_name(&item.path)) };
        let tools = self.offers(index).map(|(id, says)| LineTool::new(if id == OTHER_WORDS { Icon::HINT } else { Icon::EDIT }, says));
        ListLine {
            sign: Some(LineSign::Icon(icon, Ink::Tone(tone))),
            // The rest of a long message is in its tooltip and in the card at its place.
            name: self.said(index).lines().next().unwrap_or_default().to_owned(),
            note: item.source.clone(),
            says: vec![(place, Tone::Neutral)],
            depth: usize::from(self.is_by_file),
            tools: tools.collect(),
            ..ListLine::default()
        }
    }

    /// Whether the row of a problem says what it means in plain words.
    fn is_plain(&self, index: usize) -> bool {
        self.shown.explanation(index).is_some() && self.shown.raw_first == self.flipped.contains(&index)
    }

    fn said(&self, index: usize) -> &str {
        match self.shown.explanation(index) {
            Some(known) if self.is_plain(index) => &known.plain,
            _ => &self.shown.items[index].message,
        }
    }

    /// What can be done with a problem that something is known about, in the order of the icons.
    fn offers(&self, index: usize) -> impl Iterator<Item = (&'static str, String)> + use<> {
        let known = self.shown.explanation(index);
        let fix = known.and_then(|known| known.fix.as_ref()).map(|fix| (FIX, fix.label.clone()));
        let other = if self.is_plain(index) { "Show Compiler Messages" } else { "Show Explanations" };
        let convert = is_old_field(&self.shown.items[index]).then(|| (CONVERT, CONVERT_ALL_SAYS.to_owned()));
        fix.into_iter().chain(convert).chain(known.map(|_| (OTHER_WORDS, other.to_owned())))
    }
}

impl LineSource for Listed {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn line(&self, at: usize) -> ListLine {
        match self.rows.get(at) {
            Some(Row::File(path)) => self.file_line(path),
            Some(Row::Problem(index)) => self.problem_line(*index),
            None => ListLine::default(),
        }
    }

    fn is_head(&self, at: usize) -> bool {
        matches!(self.rows.get(at), Some(Row::File(_)))
    }

    fn parent(&self, at: usize) -> Option<usize> {
        self.problem_at(at)?;
        (0..at).rev().find(|&above| self.is_head(above))
    }
}

impl ProblemsModel {
    /// Shows other problems. What was chosen stays so while it is among them.
    pub fn show(&mut self, problems: Problems) {
        if *self.shown == problems {
            return;
        }
        let before = std::mem::replace(&mut self.shown, Rc::new(problems)).items.clone();
        self.counts = Kind::ALL.map(|kind| self.shown.items.iter().filter(|item| Kind::of(item) == kind).count());
        self.has_old_fields = self.shown.items.iter().any(is_old_field);
        if before != self.shown.items {
            self.flipped.clear();
        }
        self.lay(&before);
    }

    /// Says what is known about the file on screen.
    pub fn show_checked(&mut self, file: Option<PathBuf>, checked: Checked) {
        (self.file, self.checked) = (file, checked);
    }

    /// Whether something was pressed that [`Self::drain_app_actions`] and the two below it tell.
    pub const fn has_news(&self) -> bool {
        !self.app_actions.is_empty() || self.wants_to_forget || self.wants_fix.is_some()
    }

    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.app_actions)
    }

    /// The problem that somebody wants repaired.
    pub const fn take_fix_request(&mut self) -> Option<DiagnosticItem> {
        self.wants_fix.take()
    }

    /// Whether what the last build said is to go.
    pub const fn take_forget_request(&mut self) -> bool {
        std::mem::replace(&mut self.wants_to_forget, false)
    }

    fn shows(&self, item: &DiagnosticItem) -> bool {
        !self.hidden[Kind::of(item) as usize]
    }

    /// Works out the rows again. `before` are the problems the rows of now are about.
    fn lay(&mut self, before: &Arc<[DiagnosticItem]>) {
        let rows = self.rows_now();
        let items = &self.shown.items;
        let find = |is_it: &dyn Fn(&DiagnosticItem) -> bool| {
            rows.iter().position(|row| matches!(row, Row::Problem(index) if is_it(&items[*index])))
        };
        self.chosen = self.chosen.and_then(|at| match self.listed.rows.get(at)? {
            row @ Row::File(_) => rows.iter().position(|now| now == row),
            Row::Problem(index) => {
                let was = before.get(*index)?;
                // A line above it that came or went moves a problem.
                find(&|item| item == was).or_else(|| find(&|item| (&item.path, &item.message) == (&was.path, &was.message)))
            }
        });
        self.listed = Rc::new(Listed {
            shown: Rc::clone(&self.shown),
            rows,
            flipped: self.flipped.clone(),
            hidden: self.hidden,
            is_by_file: self.is_by_file,
            folded: self.folded.clone(),
        });
    }

    fn rows_now(&self) -> Vec<Row> {
        let items = &self.shown.items;
        let shown = (0..items.len()).filter(|&index| self.shows(&items[index]));
        if !self.is_by_file {
            return shown.map(Row::Problem).collect();
        }
        let mut files: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
        for index in shown {
            files.entry(items[index].path.as_path()).or_default().push(index);
        }
        let mut rows = Vec::with_capacity(items.len() + files.len());
        for (path, mut of_it) in files {
            rows.push(Row::File(path.to_path_buf()));
            if !self.folded.contains(path) {
                of_it.sort_by_key(|&index| (items[index].line, items[index].column));
                rows.extend(of_it.into_iter().map(Row::Problem));
            }
        }
        rows
    }

    fn tools(&self) -> Vec<Tool> {
        if self.shown.items.is_empty() {
            return Vec::new();
        }
        let filter = |(at, kind): (usize, Kind)| {
            let (icon, tone) = kind.sign();
            let (says, variant, tone) = if self.hidden[at] { ("Show", Variant::Faint, Tone::Neutral) } else { ("Hide", Variant::Lit, tone) };
            Tool::new(at.to_string(), format!("{} {}", kind.name(), self.counts[at]))
                .with_icon(Some(icon))
                .with_tone(tone)
                .with_variant(variant)
                .with_tip(format!("{says} {}", kind.name()))
        };
        let filters = Kind::ALL.into_iter().enumerate().filter(|(at, _)| self.counts[*at] > 0).map(filter);
        let by_file = Tool::new(BY_FILE, "").with_icon(Some(Icon::OUTLINE)).with_tip("Group by File").chosen(self.is_by_file).apart();
        let copy = Tool::new(COPY_ALL, "").with_icon(Icon::named("copy")).with_tip("Copy Visible Problems");
        let forget = Tool::new(FORGET, "").with_icon(Icon::named("clear-all")).with_tip("Clear Build Problems");
        let convert = Tool::new(CONVERT, CONVERT_ALL_SAYS).with_tip("Rewrite the Old Fields of All Materials").with_variant(Variant::Secondary);
        filters.chain(self.has_old_fields.then_some(convert)).chain([by_file, copy, forget]).collect()
    }

    /// Whether the file on screen was looked at and what helps, for where nobody could tell from the list.
    fn says(&self) -> (String, Option<Tool>) {
        let file = self.file.as_deref().map(file_name).unwrap_or_default();
        let helps = if let Checked::No { helps, .. } = self.checked { helps } else { None };
        let button = helps.map(|help| match help {
            Help::SetUp => Tool::new(SET_UP, "Set Up"),
            Help::Trust => Tool::new(TRUST, "Trust Folder..."),
        });
        let is_empty = self.shown.items.is_empty();
        let says = match &self.checked {
            // Among the problems of other files only what can be helped is worth a line.
            Checked::No { why, .. } if is_empty || helps.is_some() => format!("{file} isn't checked. {why}"),
            Checked::Soon(why) if is_empty => format!("Checking {file}. {why}"),
            Checked::Yes if is_empty => format!("No problems in {file}"),
            Checked::NoFile if is_empty => "No file open, no problems in the last build".to_owned(),
            _ if !is_empty && self.listed.count() == 0 => "All problems are hidden by the filter".to_owned(),
            _ => String::new(),
        };
        (says, button.map(|button| button.with_variant(Variant::Secondary)))
    }

    /// Does what a button, an icon of a line or an entry of the menu is for. `row` is the line it is about.
    fn does(&mut self, what: &str, row: Option<usize>, ctx: &mut EventCtx) -> bool {
        let problem = row.and_then(|row| self.listed.problem_at(row));
        let items = Arc::clone(&self.shown.items);
        match (what, problem) {
            (BY_FILE, _) => self.is_by_file = !self.is_by_file,
            (FORGET, _) => self.wants_to_forget = true,
            (CONVERT, _) => self.app_actions.push(AppAction::RunCommand(CONVERT_ALL.to_owned())),
            (SET_UP, _) => self.app_actions.push(AppAction::RunCommand("lsp.set_up".to_owned())),
            // It asks with a card, and after the yes the servers of all open files start.
            (TRUST, _) => self.app_actions.push(AppAction::RunCommand("tools.start_language_server".to_owned())),
            (COPY_ALL, _) => {
                let all: Vec<_> = items.iter().filter(|item| self.shows(item)).map(written).collect();
                ctx.copy_text(all.join("\n"));
            }
            (COPY, Some(index)) => ctx.copy_text(written(&items[index])),
            (FIX, Some(index)) => self.wants_fix = Some(items[index].clone()),
            (OTHER_WORDS, Some(index)) => {
                if !self.flipped.remove(&index) {
                    self.flipped.insert(index);
                }
            }
            (filter, _) => {
                let Some(hidden) = filter.parse().ok().and_then(|at: usize| self.hidden.get_mut(at)) else {
                    return false;
                };
                *hidden = !*hidden;
            }
        }
        self.lay(&items);
        true
    }

    fn fold(&mut self, at: usize) {
        if let Some(Row::File(path)) = self.listed.rows.get(at) {
            let path = path.clone();
            if !self.folded.remove(&path) {
                self.folded.insert(path);
            }
            self.lay(&Arc::clone(&self.shown.items));
        }
    }

    fn open(&mut self, at: usize) {
        if let Some(index) = self.listed.problem_at(at) {
            let DiagnosticItem { path, line, column, .. } = &self.shown.items[index];
            self.app_actions.push(AppAction::OpenFileAt { path: path.clone(), line: *line, column: *column });
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

impl ViewModel for ProblemsModel {
    /// What is to be done, and with which line.
    type Pick = (&'static str, usize);

    fn build(&self, parts: &mut Parts) {
        parts.without_ground();
        let filters = self.tools();
        if !filters.is_empty() {
            parts.tools(FILTERS, filters);
        }
        let (says, set_up) = self.says();
        if !says.is_empty() {
            parts.words_with(CHECKED, says, Tone::Neutral, set_up.into_iter().collect());
        }
        let rows: Rc<dyn LineSource> = Rc::<Listed>::clone(&self.listed);
        parts.list(LIST, Rows::new(rows).chosen(self.chosen).heads_apart());
    }

    fn heard(&mut self, _part: &'static str, said: Said, ctx: &mut EventCtx) {
        match said {
            Said::Pressed(id) => {
                self.does(&id, None, ctx);
            }
            Said::Chose(at) => self.chosen = at,
            Said::Took(at, _) => self.open(at),
            Said::Switched(at) => self.fold(at),
            Said::Tool(at, which) => {
                let offer = self.listed.problem_at(at).and_then(|index| self.listed.offers(index).nth(which));
                if let Some((what, _)) = offer {
                    self.does(what, Some(at), ctx);
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, _spot: Spot, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        if key != Key::C || !mods.primary() {
            return false;
        }
        let what = if self.chosen.and_then(|at| self.listed.problem_at(at)).is_some() { COPY } else { COPY_ALL };
        self.does(what, self.chosen, ctx)
    }

    fn menu(&self, _part: &'static str, line: Option<usize>) -> MenuEntries<Self::Pick> {
        let mut menu = MenuEntries::new();
        let Some((line, index)) = line.and_then(|line| Some((line, self.listed.problem_at(line)?))) else {
            return menu;
        };
        let copies = [(COPY, "Copy"), (COPY_ALL, "Copy Visible Problems")];
        let copies = copies.map(|(what, says)| (what, says.to_owned()));
        for (what, says) in self.listed.offers(index).chain(copies) {
            menu.add(says, (what, line));
        }
        menu
    }

    fn picked(&mut self, (what, line): Self::Pick, ctx: &mut EventCtx) {
        self.does(what, Some(line), ctx);
    }

    /// All of a message that has several lines.
    fn tip(&self, _list: &'static str, line: usize) -> Option<String> {
        let said = self.listed.said(self.listed.problem_at(line)?);
        said.lines().nth(1).is_some().then(|| said.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use horizon_core::Rect;
    use horizon_graphics::{Canvas, Font};
    use horizon_input::{InputEvent, InputState, MouseButton};
    use horizon_ui::{Ui, WidgetId};

    use super::*;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 700.0, 400.0);

    fn item(file: &str, line: usize, message: &str, severity: Severity) -> DiagnosticItem {
        let (path, source) = (PathBuf::from("yard").join(file), "hidl".to_owned());
        DiagnosticItem { length: 0, path, line, column: 3, message: message.to_owned(), severity, source }
    }

    fn problems() -> Problems {
        let items = vec![
            item("scripts/Gate.hor", 11, "unused (T021)", Severity::Warning),
            item("scripts/Gate.hor", 3, "unknown name (R001)", Severity::Error),
            item("Main.scene.hor", 7, "boxed access (P001)", Severity::Info),
        ];
        Problems { items: items.into(), root: Some("yard".into()), ..Problems::default() }
    }

    struct Shown {
        ui: Ui,
        id: WidgetId,
        input: InputState,
    }

    impl Shown {
        fn new(problems: Problems) -> Self {
            let mut ui = Ui::new();
            let id = ui.add(ProblemsPanel::new());
            let style = ui.style_mut(id).expect("the panel");
            style.fill = horizon_layout::Fill::Both;
            let mut shown = Self { ui, id, input: InputState::default() };
            shown.panel().show(problems);
            shown.send(InputEvent::moved(BOUNDS.max()));
            shown
        }

        fn panel(&mut self) -> &mut ProblemsPanel {
            self.ui.get_mut(self.id).expect("the panel")
        }

        fn send(&mut self, event: InputEvent) {
            self.input.push(event);
            self.ui.update(&self.input, BOUNDS, 0.1);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn click(&mut self, at: Vec2) {
            for down in [true, false] {
                self.send(InputEvent::mouse(MouseButton::Left, down, at));
            }
        }

        fn lines(&mut self) -> Vec<Rc<ListLine>> {
            let list = self.panel().list(LIST).expect("the list");
            (0..list.count()).map(|at| list.line(at)).collect()
        }

        /// Presses a line that begins with these words.
        fn press(&mut self, name: &str) {
            let at = self.lines().iter().position(|line| line.name.starts_with(name)).expect(name);
            let panel = self.panel();
            let area = panel.place_of(BOUNDS, Spot::List(LIST)).expect("its place");
            let place = panel.list(LIST).expect("the list").place(area, at);
            self.click(place.center());
        }

        fn press_button(&mut self, part: &'static str, id: &str) {
            let panel = self.panel();
            let at = panel.buttons(part).iter().position(|tool| tool.id == id).expect(id);
            let place = panel.button_place(BOUNDS, part, at).expect("its place");
            self.click(place.center());
        }

        fn says(&mut self) -> Vec<String> {
            let of = |line: &Rc<ListLine>| {
                let says: Vec<_> = line.says.iter().map(|(says, _)| says.as_str()).collect();
                format!("{}|{}|{}", line.name, line.note, says.join(" "))
            };
            self.lines().iter().map(of).collect()
        }

        fn tools(&mut self) -> Vec<String> {
            self.texts(FILTERS)
        }

        fn texts(&mut self, part: &str) -> Vec<String> {
            self.panel().buttons(part).iter().map(|tool| tool.text.clone()).filter(|text| !text.is_empty()).collect()
        }
    }

    #[test]
    fn problems_stand_below_their_files_in_the_order_of_their_lines() {
        let mut shown = Shown::new(problems());
        let all = [
            "Main.scene.hor||1",
            "boxed access (P001)|hidl|line 8",
            "Gate.hor|scripts|1 1",
            "unknown name (R001)|hidl|line 4",
            "unused (T021)|hidl|line 12",
        ];
        assert_eq!(shown.says(), all);
        assert_eq!(shown.tools(), ["Errors 1", "Warnings 1", "Notes 1"]);
        shown.press("Gate.hor");
        assert_eq!(shown.says(), all[..3]);
        shown.press("Gate.hor");
        assert_eq!(shown.says(), all);
        shown.press("unknown name");
        let went = shown.panel().drain_app_actions();
        let path = PathBuf::from("yard").join("scripts/Gate.hor");
        assert_eq!(went, [AppAction::OpenFileAt { path, line: 3, column: 3 }]);
    }

    #[test]
    fn a_kind_can_be_hidden_and_the_list_says_when_nothing_is_left() {
        let mut shown = Shown::new(problems());
        let press = |shown: &mut Shown, id: &str| shown.press_button(FILTERS, id);
        press(&mut shown, "2");
        assert_eq!(shown.says().len(), 3, "{:?}", shown.says());
        assert_eq!(shown.tools(), ["Errors 1", "Warnings 1", "Notes 1"], "a hidden kind can be shown again");
        press(&mut shown, BY_FILE);
        assert_eq!(shown.says(), ["unused (T021)|hidl|Gate.hor 12", "unknown name (R001)|hidl|Gate.hor 4"]);
        press(&mut shown, "0");
        press(&mut shown, "1");
        assert!(shown.says().is_empty());
        assert_eq!(shown.panel().says(CHECKED), "All problems are hidden by the filter");
        shown.panel().show(Problems::default());
        shown.send(InputEvent::moved(BOUNDS.max()));
        assert!(shown.tools().is_empty(), "without a problem there is nothing to filter");
    }

    #[test]
    fn the_keys_choose_open_and_copy_and_stay_at_a_problem_that_moves() {
        let mut shown = Shown::new(problems());
        shown.ui.set_focus(Some(shown.id));
        for key in [Key::Home, Key::Down, Key::Down, Key::Down] {
            shown.send(InputEvent::key(key, true));
        }
        let chosen = |shown: &mut Shown| {
            let list = shown.panel().list(LIST).expect("the list");
            list.chosen().map(|at| list.line(at).name.clone())
        };
        assert_eq!(chosen(&mut shown).as_deref(), Some("unknown name (R001)"));

        // Somebody typed two lines above it, and another file has a new fault.
        let mut moved = problems();
        let mut items = vec![item("Other.hor", 0, "new", Severity::Error)];
        items.extend(moved.items.iter().cloned().map(|item| DiagnosticItem { line: item.line + 2, ..item }));
        moved.items = items.into();
        shown.panel().show(moved);
        shown.send(InputEvent::moved(BOUNDS.max()));
        assert_eq!(chosen(&mut shown).as_deref(), Some("unknown name (R001)"));
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(matches!(&shown.panel().drain_app_actions()[..], [AppAction::OpenFileAt { line: 5, .. }]));

        shown.send(InputEvent::Modifiers(horizon_input::Modifiers {
            control: !horizon_ui::display::PRIMARY_IS_COMMAND,
            super_key: horizon_ui::display::PRIMARY_IS_COMMAND,
            ..Default::default()
        }));
        shown.send(InputEvent::key(Key::C, true));
        let copied = shown.ui.take_clipboard().expect("a copy");
        assert!(copied.ends_with("Gate.hor:6:4: error: unknown name (R001)"), "{copied}");
        assert_eq!(copied.lines().count(), 1);
    }

    #[test]
    fn what_is_known_about_a_problem_is_said_first_and_offers_its_repair() {
        let mut known = problems();
        let fix = crate::tools::explain::Fix { label: "Write x".into(), line: 3, start: 0, end: 1, insert: "x".into() };
        known.explanations = vec![None, Some(Explanation { plain: "Nothing here is called that.".into(), fix: Some(fix) }), None];
        let mut shown = Shown::new(known.clone());
        assert_eq!(shown.says()[3], "Nothing here is called that.|hidl|line 4");
        let tips = |shown: &mut Shown| shown.lines()[3].tools.iter().map(|tool| tool.tip.clone()).collect::<Vec<_>>();
        assert_eq!(tips(&mut shown), ["Write x", "Show Compiler Messages"]);
        let mut ctx = EventCtx::new(BOUNDS, BOUNDS, true, true, false, true, Font::ui());
        assert!(shown.panel().does(OTHER_WORDS, Some(3), &mut ctx));
        shown.send(InputEvent::moved(BOUNDS.max()));
        assert_eq!(shown.says()[3], "unknown name (R001)|hidl|line 4");
        assert!(shown.panel().does(FIX, Some(3), &mut ctx));
        assert!(shown.panel().has_news());
        assert_eq!(shown.panel().take_fix_request().map(|item| item.line), Some(3));
        known.raw_first = true;
        shown.panel().show(known);
        shown.send(InputEvent::moved(BOUNDS.max()));
        assert_eq!(tips(&mut shown), ["Write x", "Show Compiler Messages"], "what was turned over stays so");
    }

    /// A list without a line doesn't say that a file is clean which nothing has looked at.
    #[test]
    fn a_file_that_was_not_looked_at_is_said_with_what_helps() {
        let mut shown = Shown::new(Problems::default());
        let say = |shown: &mut Shown, checked: Checked| {
            shown.panel().show_checked(Some("yard/stats.py".into()), checked);
            shown.send(InputEvent::moved(BOUNDS.max()));
            (shown.panel().says(CHECKED).to_owned(), shown.texts(CHECKED).join(" "))
        };
        let why = "The Python language server is blocked until you trust this folder".to_owned();
        for (help, says, id, command) in [
            (Help::SetUp, "Set Up", SET_UP, "lsp.set_up"),
            (Help::Trust, "Trust Folder...", TRUST, "tools.start_language_server"),
        ] {
            let (said, button) = say(&mut shown, Checked::No { why: why.clone(), helps: Some(help) });
            assert_eq!((said, button.as_str()), (format!("stats.py isn't checked. {why}"), says));
            shown.press_button(CHECKED, id);
            assert_eq!(shown.panel().drain_app_actions(), [AppAction::RunCommand(command.to_owned())]);
        }
        let (said, button) = say(&mut shown, Checked::Soon("The Python language server is starting".to_owned()));
        assert_eq!((said.as_str(), button.as_str()), ("Checking stats.py. The Python language server is starting", ""));
        let (said, button) = say(&mut shown, Checked::Yes);
        assert_eq!((said.as_str(), button.as_str()), ("No problems in stats.py", ""));

        // What a build has found stands beside it.
        shown.panel().show(problems());
        assert_eq!(say(&mut shown, Checked::No { why, helps: Some(Help::SetUp) }).1, "Set Up");
        assert_eq!(say(&mut shown, Checked::No { why: "nothing".to_owned(), helps: None }).0, "");
        assert_eq!(shown.says().len(), 5);
    }
}
