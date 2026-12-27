//! The Problems panel: what is wrong in the code, by its file, with filters and with what repairs it. It is a bar and a list of
//! Horizon UI.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key};
use horizon_ui::controls::{Tool, Toolbar};
use horizon_ui::lists::{LineList, LineSign, LineTool, ListLine};
use horizon_ui::look::files::kind_of;
use horizon_ui::look::parts::Variant;
use horizon_ui::look::{Icon, Ink, space};
use horizon_ui::theme::Tone;
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use crate::bridge::{AppAction, DiagnosticItem, Severity};
use crate::tools::explain::Explanation;

static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

const BY_FILE: &str = "by-file";
const COPY: &str = "copy";
const COPY_ALL: &str = "copy-all";
const FORGET: &str = "forget";
const FIX: &str = "fix";
const OTHER_WORDS: &str = "other-words";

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

pub struct ProblemsPanel {
    shown: Problems,
    /// The problems that say the other one of their two texts.
    flipped: HashSet<usize>,
    counts: [usize; 3],
    hidden: [bool; 3],
    is_by_file: bool,
    folded: HashSet<PathBuf>,
    rows: Vec<Row>,
    bar: Toolbar,
    list: LineList,
    /// The row the menu was opened for.
    asked: Cell<Option<usize>>,
    app_actions: Vec<AppAction>,
    wants_to_forget: bool,
    wants_fix: Option<DiagnosticItem>,
}

impl Default for ProblemsPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ProblemsPanel {
    pub fn new() -> Self {
        let mut panel = Self {
            shown: Problems::default(),
            flipped: HashSet::new(),
            counts: [0; 3],
            hidden: [false; 3],
            is_by_file: true,
            folded: HashSet::new(),
            rows: Vec::new(),
            bar: Toolbar::default(),
            list: LineList::new("").with_heads_apart(),
            asked: Cell::new(None),
            app_actions: Vec::new(),
            wants_to_forget: false,
            wants_fix: None,
        };
        panel.lay(&Arc::default());
        panel
    }

    /// Shows other problems. What was chosen stays so while it is among them.
    pub fn show(&mut self, problems: Problems) {
        if self.shown == problems {
            return;
        }
        let before = std::mem::replace(&mut self.shown, problems).items;
        self.counts = Kind::ALL.map(|kind| self.shown.items.iter().filter(|item| Kind::of(item) == kind).count());
        if before != self.shown.items {
            self.flipped.clear();
        }
        self.lay(&before);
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
        let now = self.rows_now();
        let old = std::mem::replace(&mut self.rows, now);
        let lines = self.rows.iter().map(|row| self.line(row)).collect();
        let (rows, items) = (&self.rows, &self.shown.items);
        let find = |is_it: &dyn Fn(&DiagnosticItem) -> bool| {
            rows.iter().position(|row| matches!(row, Row::Problem(index) if is_it(&items[*index])))
        };
        self.list.change_lines(lines, |at| match old.get(at)? {
            row @ Row::File(_) => rows.iter().position(|now| now == row),
            Row::Problem(index) => {
                let was = before.get(*index)?;
                // A line above it that came or went moves a problem.
                find(&|item| item == was).or_else(|| find(&|item| (&item.path, &item.message) == (&was.path, &was.message)))
            }
        });
        let is_filtered = !self.shown.items.is_empty();
        self.list.set_empty(if is_filtered { "What there is isn't shown, see above" } else { "No problems were found" });
        self.bar.set_tools(self.tools());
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

    fn line(&self, row: &Row) -> ListLine {
        match row {
            Row::File(path) => self.file_line(path),
            Row::Problem(index) => self.problem_line(*index),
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
        let tools = self.offers(index).map(|(id, says)| LineTool::new(if id == FIX { Icon::EDIT } else { Icon::HINT }, says));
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
        let other = if self.is_plain(index) { "Show the Compiler's Words" } else { "Say It in Plain Words" };
        fix.into_iter().chain(known.map(|_| (OTHER_WORDS, other.to_owned())))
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
        let by_file = Tool::new(BY_FILE, "").with_icon(Some(Icon::OUTLINE)).with_tip("By File").chosen(self.is_by_file).apart();
        let copy = Tool::new(COPY_ALL, "").with_icon(Icon::named("copy")).with_tip("Copy All That Is Shown");
        let forget = Tool::new(FORGET, "").with_icon(Icon::named("clear-all")).with_tip("Forget What the Last Build Said");
        filters.chain([by_file, copy, forget]).collect()
    }

    /// Where the bar and the list are.
    fn places(&self, bounds: Rect) -> [Rect; 2] {
        if self.bar.tools().is_empty() {
            return [Rect::ZERO, bounds];
        }
        let wide = (bounds.width - space::NEAR * 2.0).max(0.0);
        let high = self.bar.measure(&WORDS, Vec2::new(wide, bounds.height)).y;
        let bar = Rect::new(bounds.x + space::NEAR, bounds.y + space::HAIR, wide, high);
        let top = high + space::HAIR * 2.0;
        [bar, Rect::new(bounds.x, bounds.y + top, bounds.width, (bounds.height - top).max(0.0))]
    }

    fn problem_at(&self, at: usize) -> Option<usize> {
        match self.rows.get(at)? {
            Row::Problem(index) => Some(*index),
            Row::File(_) => None,
        }
    }

    /// Does what a button, an icon of a line or an entry of the menu is for. `row` is the line it is about.
    fn does(&mut self, what: &str, row: Option<usize>, ctx: &mut EventCtx) -> bool {
        let problem = row.and_then(|row| self.problem_at(row));
        let items = Arc::clone(&self.shown.items);
        match (what, problem) {
            (BY_FILE, _) => self.is_by_file = !self.is_by_file,
            (FORGET, _) => self.wants_to_forget = true,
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
        ctx.redraw();
        true
    }

    fn fold(&mut self, at: usize) {
        if let Some(Row::File(path)) = self.rows.get(at) {
            let path = path.clone();
            if !self.folded.remove(&path) {
                self.folded.insert(path);
            }
            self.lay(&Arc::clone(&self.shown.items));
        }
    }

    fn open(&mut self, at: usize) {
        if let Some(index) = self.problem_at(at) {
            let DiagnosticItem { path, line, column, .. } = &self.shown.items[index];
            self.app_actions.push(AppAction::OpenFileAt { path: path.clone(), line: *line, column: *column });
        }
    }

    /// Runs the bar and the list, each with a context of its own, and does what they say.
    fn run(&mut self, ctx: &mut EventCtx, mut each: impl FnMut(&mut dyn Widget, &mut EventCtx)) {
        let [bar, list] = self.places(ctx.bounds);
        for (place, is_bar) in [(bar, true), (list, false)] {
            let mut child = ctx.nested(place);
            // The keys are for the list.
            child.focused &= !is_bar;
            child.font = WORDS.clone();
            let widget: &mut dyn Widget = if is_bar { &mut self.bar } else { &mut self.list };
            each(widget, &mut child);
            let actions = child.take_actions();
            ctx.absorb(child);
            for action in actions {
                match (&action, LineList::tool(&action)) {
                    (Action::Custom(id), _) if is_bar => {
                        self.does(id, None, ctx);
                    }
                    (_, Some((at, which))) => {
                        let offer = self.problem_at(at).and_then(|index| self.offers(index).nth(which));
                        if let Some((what, _)) = offer {
                            self.does(what, Some(at), ctx);
                        }
                    }
                    (Action::Selected(at), _) => self.open(*at),
                    (Action::Command(at), _) => self.fold(*at as usize),
                    _ => {}
                }
            }
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

impl Widget for ProblemsPanel {
    fn theme_changed(&mut self, theme: &Theme) {
        self.list.theme_changed(theme);
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        self.list.can_autoscroll_at(self.places(bounds)[1], point)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let list = self.places(bounds)[1];
        self.list.autoscroll_at(list, anchor, delta_px)
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let [bar, list] = self.places(bounds);
        if bar.contains(point) { self.bar.cursor(bar, point) } else { self.list.cursor(list, point) }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let [bar, list] = self.places(bounds);
        if bar.contains(point) {
            return self.bar.tooltip_at(bar, point);
        }
        let problem = self.list.at(list, point).and_then(|at| self.problem_at(at));
        let long = problem.map(|index| self.said(index)).filter(|said| said.lines().nth(1).is_some());
        let of_line = self.list.tooltip_at(list, point);
        if of_line.is_some() && long.is_none() { of_line } else { long.map(str::to_owned) }
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        let at = self.list.at(self.places(bounds)[1], point);
        self.asked.set(at);
        let Some(index) = at.and_then(|at| self.problem_at(at)) else {
            return Vec::new();
        };
        let copies = [(COPY, "Copy"), (COPY_ALL, "Copy All That Is Shown")];
        let copies = copies.map(|(id, says)| (id, says.to_owned()));
        self.offers(index).chain(copies).map(|(id, says)| ContextMenuEntry::new(id, says)).collect()
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let asked = self.asked.take();
        self.does(id, asked, ctx)
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.run(ctx, |widget, child| widget.tick(child, dt));
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let [bar, list] = self.places(ctx.bounds);
        self.bar.paint(&mut Paint { canvas: &mut *ctx.canvas, font: &WORDS, bounds: bar, focused: false, ..*ctx });
        self.list.paint(&mut Paint { canvas: &mut *ctx.canvas, font: &WORDS, bounds: list, ..*ctx });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let copies = matches!(event.event, InputEvent::Key { key: Key::C, down: true, .. });
        if copies && ctx.focused && event.modifiers.primary() {
            let what = if self.list.chosen().and_then(|at| self.problem_at(at)).is_some() { COPY } else { COPY_ALL };
            self.does(what, self.list.chosen(), ctx);
            ctx.consume();
            return;
        }
        self.run(ctx, |widget, child| widget.event(child, event));
    }
}

#[cfg(test)]
mod tests {
    use horizon_graphics::Canvas;
    use horizon_input::{InputState, MouseButton};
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

        /// Presses a line that begins with these words.
        fn press(&mut self, name: &str) {
            let panel = self.panel();
            let list = panel.places(BOUNDS)[1];
            let at = panel.list.lines().iter().position(|line| line.name.starts_with(name)).expect(name);
            let place = panel.list.place(list, at);
            self.click(place.center());
        }

        fn says(&mut self) -> Vec<String> {
            let of = |line: &ListLine| {
                let says: Vec<_> = line.says.iter().map(|(says, _)| says.as_str()).collect();
                format!("{}|{}|{}", line.name, line.note, says.join(" "))
            };
            self.panel().list.lines().iter().map(of).collect()
        }

        fn tools(&mut self) -> Vec<String> {
            self.panel().bar.tools().iter().map(|tool| tool.text.clone()).filter(|text| !text.is_empty()).collect()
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
        let press = |shown: &mut Shown, id: &str| {
            let place = shown.panel().places(BOUNDS)[0];
            let at = shown.panel().bar.tools().iter().position(|tool| tool.id == id).expect(id);
            let wide = |tools: &[Tool]| Toolbar::new(tools.to_vec()).measure(&WORDS, BOUNDS.size()).x;
            let x = wide(&shown.panel().bar.tools()[..=at]) - 4.0;
            shown.click(Vec2::new(place.x + x, place.center().y));
        };
        press(&mut shown, "2");
        assert_eq!(shown.says().len(), 3, "{:?}", shown.says());
        assert_eq!(shown.tools(), ["Errors 1", "Warnings 1", "Notes 1"], "a hidden kind can be shown again");
        press(&mut shown, BY_FILE);
        assert_eq!(shown.says(), ["unused (T021)|hidl|Gate.hor 12", "unknown name (R001)|hidl|Gate.hor 4"]);
        press(&mut shown, "0");
        press(&mut shown, "1");
        assert!(shown.says().is_empty());
        shown.panel().show(Problems::default());
        assert!(shown.tools().is_empty(), "without a problem there is nothing to filter");
    }

    #[test]
    fn the_keys_choose_open_and_copy_and_stay_at_a_problem_that_moves() {
        let mut shown = Shown::new(problems());
        shown.ui.set_focus(Some(shown.id));
        for key in [Key::Home, Key::Down, Key::Down, Key::Down] {
            shown.send(InputEvent::key(key, true));
        }
        let chosen = |shown: &mut Shown| shown.panel().list.chosen().map(|at| shown.panel().list.lines()[at].name.clone());
        assert_eq!(chosen(&mut shown).as_deref(), Some("unknown name (R001)"));

        // Somebody typed two lines above it, and another file has a new fault.
        let mut moved = problems();
        let mut items = vec![item("Other.hor", 0, "new", Severity::Error)];
        items.extend(moved.items.iter().cloned().map(|item| DiagnosticItem { line: item.line + 2, ..item }));
        moved.items = items.into();
        shown.panel().show(moved);
        assert_eq!(chosen(&mut shown).as_deref(), Some("unknown name (R001)"));
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(matches!(&shown.panel().drain_app_actions()[..], [AppAction::OpenFileAt { line: 5, .. }]));

        shown.send(InputEvent::Modifiers(horizon_input::Modifiers { control: true, ..Default::default() }));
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
        let tips = |shown: &mut Shown| shown.panel().list.lines()[3].tools.iter().map(|tool| tool.tip.clone()).collect::<Vec<_>>();
        assert_eq!(tips(&mut shown), ["Write x", "Show the Compiler's Words"]);
        let mut ctx = EventCtx::new(BOUNDS, BOUNDS, true, true, false, true, Font::ui());
        assert!(shown.panel().does(OTHER_WORDS, Some(3), &mut ctx));
        assert_eq!(shown.says()[3], "unknown name (R001)|hidl|line 4");
        assert!(shown.panel().does(FIX, Some(3), &mut ctx));
        assert!(shown.panel().has_news());
        assert_eq!(shown.panel().take_fix_request().map(|item| item.line), Some(3));
        known.raw_first = true;
        shown.panel().show(known);
        assert_eq!(tips(&mut shown), ["Write x", "Show the Compiler's Words"], "what was turned over stays so");
    }
}
