//! The view Search of the side panel, after sheet 10 of the look: the two fields, one line that says what there is, and the
//! hits by their files, each in the font and the colors of the code, with what comes in its place.
//!
//! The host hands in the folders and the texts of the open files with [`Search::advance`] and takes what is to be done from
//! [`Search::drain_actions`].

use super::hits::{Colored, Hits, Row};
use super::{Excludes, OpenResult, OpenText, SearchState};
use crate::bridge::AppAction;
use horizon_input::{Key, Modifiers};
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineSource, Taken};
use horizon_ui::look::{Icon, Variant};
use horizon_ui::recalled::{self, Recalled};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

// The parts of the view.
const HEAD: &str = "head";
const QUERY: &str = "query";
const REPLACE: &str = "replace";
/// The field for what comes in place of the hits is at least this wide, however many hits its button names.
const REPLACE_LEAST: f32 = 140.0;
const INCLUDE: &str = "include";
const EXCLUDE: &str = "exclude";
const SAYS: &str = "says";
const LEFT_OUT: &str = "left out";
const ASKS: &str = "asks";
const RULE: &str = "rule";
const HITS: &str = "hits";

/// The switches beside the fields: what they are called, the letters on them, the key that does the same with Alt, and what
/// they do.
const CASE: Switch = Switch("case", "Aa", Key::C, "Match Case (Alt+C)");
const WORD: Switch = Switch("word", "ab", Key::W, "Match Whole Word (Alt+W)");
const REGEX: Switch = Switch("regex", ".*", Key::R, "Use Regular Expression (Alt+R)");
const KEEP_CASE: Switch = Switch("keep case", "AB", Key::P, "Preserve Case (Alt+P)");
const OPEN_FILES: Switch = Switch("open files", "", Key::O, "Search Open Files Only (Alt+O)");
const SWITCHES: [Switch; 5] = [CASE, WORD, REGEX, KEEP_CASE, OPEN_FILES];

// The buttons.
const SCOPE: &str = "scope";
const ONE_TEXT: &str = "one text";
const REPLACE_ALL: &str = "replace all";
const YES: &str = "yes";
const NO: &str = "no";
const LARGE: &str = "large";

#[derive(Clone, Copy)]
struct Switch(&'static str, &'static str, Key, &'static str);

impl Switch {
    fn tool(self, is_on: bool) -> Tool {
        let Self(id, letters, _, says) = self;
        Tool::letters(id, letters, is_on).with_tip(says)
    }
}

/// What the view shows and does.
#[derive(Default)]
pub struct Search {
    state: SearchState,
    asks: Asks,
    /// The rows as they were shown last.
    hits: RefCell<Option<Rc<Hits>>>,
    colored: Colored,
    /// The file whose row is chosen in the list, and not the selected hit.
    file: Option<PathBuf>,
    /// Enter was pressed, or something else that begins a search in the next tick.
    pending_search: bool,
    pending_confirm_exec: bool,
}

pub type SearchPanel = View<Search>;

impl Search {
    pub fn state(&self) -> &SearchState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut SearchState {
        &mut self.state
    }

    /// Applies other rules for files that are left out (see [`SearchState::set_excludes`]). The same rules keep the hits.
    pub fn set_excludes(&mut self, excludes: Excludes) {
        self.state.set_excludes(excludes);
    }

    pub fn drain_actions(&mut self) -> Vec<AppAction> {
        self.state.drain_actions()
    }

    /// Goes to the next hit or to the one before, wherever the keyboard is.
    pub fn step(&mut self, forward: bool) -> bool {
        self.file = None;
        self.asks.reveal(HITS);
        self.state.step(forward)
    }

    /// `true` once after "Replace" was pressed under the question. The host then calls `state_mut().begin_replace_all(...)`
    /// with the texts of the open files.
    pub fn take_confirmed_replace_all(&mut self) -> bool {
        std::mem::take(&mut self.pending_confirm_exec)
    }

    /// Asks whether everything is to be replaced and answers with yes, as a press on both buttons does.
    #[cfg(test)]
    pub(crate) fn answer_replace_all_with_yes(&mut self) {
        self.press(REPLACE_ALL);
        self.press(YES);
    }

    /// Whether [`Self::advance`] or one of the calls that take what the user asked for has anything to
    /// do: a search waiting to start or running, a confirmed Replace All, or actions for the host.
    #[must_use]
    pub fn is_at_work(&self) -> bool {
        self.pending_search
            || self.pending_confirm_exec
            || self.state.debounce_remaining.is_some()
            || self.state.runner.is_running()
            || self.state.has_actions()
    }

    /// How long until what was typed is searched for, if nobody types on.
    #[must_use]
    pub fn begins_in(&self) -> Option<std::time::Duration> {
        self.state.debounce_remaining.map(|left| std::time::Duration::from_secs_f32(left.max(0.0)))
    }

    /// Begins a search that was asked for or typed a moment ago, and takes over what the running one has found.
    pub fn advance(&mut self, dt: f32, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) -> bool {
        let began = self.state.scan_started_at();
        let mut changed = false;
        if std::mem::take(&mut self.pending_search) {
            self.state.search_now(roots, open_buffers);
            changed = true;
        }
        changed |= self.state.tick(dt, roots, open_buffers);
        if self.state.scan_started_at() != began {
            self.asks.top(HITS);
        }
        changed
    }

    /// Puts the text cursor into the upper field with what is in it selected. The host still has to give the view the keyboard.
    pub fn focus_query(&mut self) {
        self.asks.keyboard(QUERY);
    }

    /// The same for the field with what comes in place of a hit.
    pub fn focus_replace(&mut self) {
        self.asks.keyboard(REPLACE);
    }

    pub fn search_now(&mut self, roots: &[PathBuf], open_buffers: &HashMap<String, OpenText>) {
        self.asks.top(HITS);
        self.state.search_now(roots, open_buffers);
    }

    /// Notes what is in the fields, so that it can be searched for once more, here or in the find bar of a file.
    fn note(&self, replaced: bool) {
        recalled::searched(self.state.query(), self.state.options());
        if replaced {
            Recalled::Replacements.note(self.state.replace_text());
        }
    }

    /// The switches beside the fields. The find bar has the same ones.
    fn switch(&mut self, key: Key) {
        match key {
            Key::C => self.state.toggle_match_case(),
            Key::W => self.state.toggle_whole_word(),
            Key::R => self.state.toggle_regex(),
            Key::O => self.state.toggle_only_open(),
            Key::P => return self.state.toggle_keep_case(),
            _ => return,
        }
        self.pending_search = true;
    }

    fn press(&mut self, id: &str) {
        if let Some(Switch(_, _, key, _)) = SWITCHES.into_iter().find(|switch| switch.0 == id) {
            return self.switch(key);
        }
        match id {
            SCOPE => self.state.toggle_scope_expanded(),
            ONE_TEXT => self.state.request_multibuffer(),
            REPLACE_ALL if self.state.can_replace() => {
                self.state.request_replace_all();
            }
            YES => {
                self.pending_confirm_exec = true;
                self.note(true);
            }
            NO => self.state.cancel_replace_all(),
            LARGE => {
                self.state.toggle_reads_large();
                self.pending_search = true;
            }
            _ => {}
        }
    }

    // --- The list ---

    /// The rows, made anew only when something about them is another one.
    fn hits(&self) -> Rc<Hits> {
        let becomes = self.state.becomes();
        let mut shown = self.hits.borrow_mut();
        let (results, groups) = (&self.state.results, &self.state.groups);
        if let Some(hits) = shown.as_ref().filter(|hits| hits.is_of(results, groups, &becomes)) {
            return Rc::clone(hits);
        }
        Rc::clone(shown.insert(Rc::new(Hits::new(results, groups, becomes, &self.colored))))
    }

    /// The row that is chosen: a file that the arrow keys lead to, or the selected hit.
    fn chosen(&self, hits: &Hits) -> Option<usize> {
        let file = self.file.as_ref().and_then(|file| hits.row_of_file(file));
        file.or_else(|| hits.row_of_hit(self.state.selected_index?))
    }

    fn choose(&mut self, at: usize) {
        let hits = self.hits();
        match hits.row(at) {
            Some(Row::File(file)) => self.file = hits.file(file).map(|file| file.path.clone()),
            Some(Row::Hit { hit, .. }) => {
                self.file = None;
                self.state.select_index(hit);
            }
            None => {}
        }
    }

    /// Takes a row off the list, so that Replace leaves it as it is.
    fn dismiss(&mut self, at: usize) {
        let hits = self.hits();
        match hits.row(at) {
            Some(Row::File(file)) => {
                if let Some(path) = hits.file(file).map(|file| file.path.clone()) {
                    self.state.dismiss_file(&path);
                    self.file = None;
                }
            }
            Some(Row::Hit { hit, .. }) => {
                let hit = &self.state.results[hit];
                let (path, line, column) = (hit.path.clone(), hit.line, hit.column);
                self.state.dismiss_result(&path, line, column);
            }
            None => {}
        }
    }

    fn open(&mut self, how: Taken) {
        let how = match how {
            Taken::Pressed | Taken::Also | Taken::UpTo => OpenResult::Preview,
            Taken::Twice | Taken::Entered => OpenResult::Tab,
            Taken::Beside => OpenResult::Beside,
        };
        if self.state.activate_selected(how).is_some() {
            self.note(false);
        }
    }

    // --- What the parts say ---

    /// What the line under the fields says, with the time it took.
    fn says(&self) -> String {
        let mut says = self.state.summary_text();
        if let Some(took) = self.state.took.filter(|_| !self.state.is_scanning() && !self.state.results.is_empty()) {
            let took = took.as_secs_f32();
            says += &if took < 0.1 { format!(", {:.0} ms", (took * 1000.0).max(1.0)) } else { format!(", {took:.1} s") };
        }
        says
    }

    /// The button says how many it replaces.
    fn says_replace(&self) -> String {
        match self.state.results.len() {
            0 => "Replace".to_owned(),
            hits => format!("Replace {hits}"),
        }
    }

    /// The files that weren't searched because of their size, with a button that searches them too, or that they are.
    fn left_out(&self) -> (String, Option<Tool>) {
        let said = self.state.left_out_text();
        if self.state.reads_large() {
            let comma = if said.is_empty() { "" } else { ", " };
            let leave = Tool::new(LARGE, "Exclude Large Files").with_variant(Variant::Secondary);
            return (format!("Files over 4 MB included{comma}{said}"), Some(leave));
        }
        let says = match self.state.left_out().large {
            0 => return (said, None),
            1 => "Search This File",
            _ => "Search These Files",
        };
        let search = Tool::new(LARGE, says).with_variant(Variant::Secondary).with_tip("Slower. Files are searched one at a time.");
        (said, Some(search))
    }
}

impl ViewModel for Search {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        let state = &self.state;
        let mut tools = Vec::new();
        if state.can_open_multibuffer() {
            tools.push(Tool::new(ONE_TEXT, "").with_icon(Some(Icon::SPLIT)).with_tip("Open Results in Multibuffer"));
        }
        let scope = Tool::new(SCOPE, "").with_icon(Some(Icon::MORE)).with_tip("Files to Include and Exclude");
        tools.push(scope.chosen(state.scope_expanded()));
        parts.head(HEAD, "Search", tools);

        let options = state.options();
        parts.field(QUERY, Field {
            hint: "Search",
            is_code: true,
            is_wrong: state.error().is_some(),
            tools: vec![CASE.tool(options.match_case), WORD.tool(options.whole_word), REGEX.tool(options.regex)],
            recalls: Some(Recalled::Searches),
            ..Field::new(state.query())
        });

        let mut tools = Vec::new();
        if options.keep_case || !options.match_case && state.replace_text().chars().any(char::is_alphabetic) {
            tools.push(KEEP_CASE.tool(options.keep_case));
        }
        // It is the main thing here once somebody wants something else in place of the hits.
        let weight = if state.replace_text().is_empty() || !state.can_replace() { Variant::Secondary } else { Variant::Primary };
        tools.push(Tool::new(REPLACE_ALL, self.says_replace()).with_variant(weight).with_tip("Asks for confirmation").off_because(if state.can_replace() { "" } else { "No matches to replace" }));
        parts.field(REPLACE, Field {
            hint: "Replace with",
            is_code: true,
            tools,
            least: REPLACE_LEAST,
            recalls: Some(Recalled::Replacements),
            ..Field::new(state.replace_text())
        });

        if state.scope_expanded() {
            let Switch(id, _, _, says) = OPEN_FILES;
            let open_files = Tool::new(id, "").with_icon(Some(Icon::FILES)).with_tip(says).chosen(state.only_open());
            let tools = vec![open_files];
            parts.field(INCLUDE, Field { hint: "src/**, *.hor", label: "Include", is_code: true, tools, ..Field::new(state.include_glob()) });
            parts.field(EXCLUDE, Field { hint: "test/**, *.md", label: "Exclude", is_code: true, ..Field::new(state.exclude_glob()) });
        }

        parts.words(SAYS, self.says(), if state.error().is_some() { Tone::Danger } else { Tone::Neutral });
        let (left_out, tool) = self.left_out();
        if !left_out.is_empty() {
            parts.words_with(LEFT_OUT, left_out, Tone::Neutral, tool.into_iter().collect());
        }
        if let Some(confirm) = state.pending_confirmation() {
            // Files that aren't open are written at once, so neither answer stands out.
            let answers = [(YES, self.says_replace()), (NO, "Cancel".to_owned())];
            let answers = answers.map(|(id, says)| Tool::new(id, says).with_variant(Variant::Secondary));
            parts.card(ASKS, confirm.question(), answers.into());
        }
        let hits = self.hits();
        if hits.count() > 0 {
            let chosen = self.chosen(&hits);
            parts.rule(RULE);
            parts.list(HITS, Rows::new(hits).chosen(chosen));
        }
        parts.tab_goes_round_the_fields();
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (QUERY, Said::Typed(text)) => self.state.set_query(text),
            (REPLACE, Said::Typed(text)) => self.state.set_replace_text(text),
            (INCLUDE, Said::Typed(text)) => self.state.set_include_glob(text),
            (EXCLUDE, Said::Typed(text)) => self.state.set_exclude_glob(text),
            (_, Said::Entered) => {
                self.pending_search = true;
                self.note(false);
            }
            (_, Said::Pressed(id)) => self.press(&id),
            (HITS, Said::Chose(Some(at))) => self.choose(at),
            (HITS, Said::Took(at, how)) => {
                self.choose(at);
                self.open(how);
            }
            (HITS, Said::Switched(at)) => {
                self.choose(at);
                if let Some(path) = self.file.clone() {
                    self.state.toggle_group_collapsed(&path);
                }
            }
            (HITS, Said::Tool(at, _)) => self.dismiss(at),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        match key {
            _ if mods.alt && !mods.primary() && !mods.shift && SWITCHES.iter().any(|switch| switch.2 == key) => self.switch(key),
            Key::Escape if self.state.pending_confirmation().is_some() => self.state.cancel_replace_all(),
            Key::Escape if self.state.is_scanning() => self.state.cancel(),
            Key::Delete if spot == Spot::List(HITS) => {
                let hits = self.hits();
                let Some(at) = self.chosen(&hits) else { return false };
                self.dismiss(at);
                self.asks.reveal(HITS);
            }
            _ => return false,
        }
        true
    }

    /// The hits show what they become while the keyboard is in the field for that, also with nothing in it.
    fn reached(&mut self, spot: Spot) {
        self.state.is_replacing = spot == Spot::Field(REPLACE);
    }

    fn pasted(&mut self, field: &'static str, text: &str, takes_all: bool) -> Option<String> {
        // Several lines don't fit into a field, but a regular expression can say what they are.
        let lines = text.trim_end_matches(['\r', '\n']);
        let is_search = field == QUERY && lines.contains(['\r', '\n']);
        if is_search && takes_all {
            self.state.options.regex = true;
        }
        if is_search && self.state.options.regex {
            return Some(horizon_text::literal_pattern(lines));
        }
        text.contains(['\r', '\n']).then(|| text.replace(['\r', '\n'], ""))
    }

    fn tip(&self, _list: &'static str, line: usize) -> Option<String> {
        let hits = self.hits();
        match hits.row(line)? {
            Row::File(file) => Some(hits.file(file)?.relative.clone()),
            Row::Hit { .. } => None,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{FindOptions, LeftOut, SearchResult};
    use super::*;
    use horizon_core::Rect;
    use horizon_graphics::Canvas;
    use horizon_input::{InputEvent, InputState, MouseButton, Phase, Pointer};
    use horizon_ui::{Ui, WidgetId};

    const PANEL: Rect = Rect::new(0.0, 0.0, 372.0, 600.0);

    pub(in crate::search) fn hit(file: &str, line: usize) -> SearchResult {
        SearchResult {
            path: PathBuf::from(file),
            relative: file.to_owned(),
            line,
            column: 4,
            length: 3,
            over_lines: None,
            line_text: "let hit = 1;".to_owned(),
            match_start: 4,
            display_text: String::new(),
        }
    }

    struct Shown {
        ui: Ui,
        input: InputState,
        id: WidgetId,
    }

    impl Shown {
        fn new() -> Self {
            let mut ui = Ui::new();
            let id = ui.add(SearchPanel::new());
            let mut shown = Self { ui, input: InputState::default(), id };
            shown.frame();
            shown.ui.set_focus(Some(id));
            shown.panel().focus_query();
            shown.frame();
            shown
        }

        fn panel(&mut self) -> &mut SearchPanel {
            self.ui.get_mut(self.id).expect("the panel")
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, PANEL, 0.016);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn types(&mut self, typed: &str) {
            self.input.push(InputEvent::Text(typed.to_owned()));
            self.frame();
        }

        fn key(&mut self, key: Key) {
            self.input.push(InputEvent::key(key, true));
            self.input.push(InputEvent::key(key, false));
            self.frame();
        }

        fn alt(&mut self, key: Key) {
            for is_down in [true, false] {
                self.input.push(InputEvent::Modifiers(Modifiers { alt: is_down, ..Modifiers::default() }));
                if is_down {
                    self.input.push(InputEvent::key(key, true));
                    self.input.push(InputEvent::key(key, false));
                }
            }
            self.frame();
        }

        fn click(&mut self, part: &'static str, id: &str) {
            let view = self.panel();
            let at = view.buttons(part).iter().position(|tool| tool.id == id).expect("a button");
            let place = view.button_place(PANEL, part, at).expect("its place");
            for phase in [Phase::Down, Phase::Up] {
                self.input.push(InputEvent::Pointer(Pointer::mouse(phase, place.center(), MouseButton::Left)));
                self.frame();
            }
        }

        fn found(&mut self, hits: Vec<SearchResult>) {
            let panel = self.panel();
            panel.state.last_search = Some((panel.state.query.clone(), FindOptions::default()));
            panel.state.debounce_remaining = None;
            panel.state.show(hits);
            self.frame();
        }

        fn chosen(&mut self) -> Option<usize> {
            self.panel().list(HITS).and_then(|list| list.chosen())
        }
    }

    /// The fields are lines of text like any other, and Tab goes through those that are there.
    #[test]
    fn what_is_typed_goes_into_the_field_with_the_keyboard() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.key(Key::Tab);
        shown.types("hut");
        shown.key(Key::Tab);
        shown.types("hits");
        let state = shown.panel().state();
        assert_eq!((state.query(), state.replace_text()), ("hits", "hut"));
        shown.click(HEAD, SCOPE);
        shown.key(Key::Tab);
        shown.key(Key::Tab);
        shown.types("src/**");
        assert_eq!(shown.panel().state.include_glob(), "src/**");
        // What the host puts there is typed on.
        shown.panel().state_mut().set_query("other");
        shown.panel().focus_query();
        shown.frame();
        shown.key(Key::End);
        shown.types("s");
        assert_eq!(shown.panel().state.query(), "others");
    }

    /// Nothing is written before the question was answered, and Escape answers with no.
    #[test]
    fn replacing_everything_asks_first() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(vec![hit("a.rs", 1), hit("b.rs", 2)]);
        shown.click(REPLACE, REPLACE_ALL);
        assert!(shown.panel().state.pending_confirmation().is_some());
        assert!(!shown.panel().take_confirmed_replace_all());
        shown.key(Key::Escape);
        assert!(shown.panel().state.pending_confirmation().is_none());
        shown.click(REPLACE, REPLACE_ALL);
        shown.click(ASKS, YES);
        assert!(shown.panel().take_confirmed_replace_all());
    }

    /// A few letters were left of the field in a narrow side bar once there were many hits.
    #[test]
    fn what_comes_in_place_of_many_hits_can_be_read_while_it_is_typed() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found((0..20_000).map(|at| hit("a.rs", at + 1)).collect());
        shown.key(Key::Tab);
        shown.types("Paddel");
        let narrow = Rect::new(0.0, 0.0, 240.0, 600.0);
        let panel = shown.panel();
        let field = panel.place_of(narrow, Spot::Field(REPLACE)).expect("the field");
        let buttons: Vec<_> = (0..2).filter_map(|at| panel.button_place(narrow, REPLACE, at)).collect();
        assert!(field.width >= REPLACE_LEAST, "{field:?}");
        assert_eq!(buttons.len(), 2, "the switch for the case and the button");
        assert!(buttons.iter().all(|button| button.y >= field.bottom() && button.right() <= narrow.right()), "{buttons:?}");
    }

    /// Whoever replaces everything knows that a list which was cut isn't everything.
    #[test]
    fn the_question_says_when_there_are_more_hits_than_are_listed() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(vec![hit("a.rs", 1)]);
        let mut asked = |is_cut: bool| {
            let state = shown.panel().state_mut();
            state.truncated = is_cut;
            state.request_replace_all().expect("a question").question()
        };
        assert!(!asked(false).contains("limited to"));
        assert!(asked(true).ends_with("The search is limited to 20000 matches. Matches beyond that aren't replaced."));
    }

    /// A file that wasn't searched is said, with a button that searches it too.
    #[test]
    fn files_that_are_too_large_are_said_and_searched_when_asked_for() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(Vec::new());
        assert_eq!(shown.panel().says(LEFT_OUT), "");
        let button = |shown: &mut Shown| shown.panel().buttons(LEFT_OUT).first().map(|tool| tool.text.to_string());
        shown.panel().state_mut().left_out = LeftOut { large: 1, binary: 0, unreadable: 0 };
        shown.frame();
        assert_eq!(button(&mut shown).as_deref(), Some("Search This File"));
        shown.panel().state_mut().left_out = LeftOut { large: 2, binary: 1, unreadable: 0 };
        shown.frame();
        assert_eq!(shown.panel().says(LEFT_OUT), "2 files over 4 MB not searched, 1 file with binary content not searched");
        assert_eq!(button(&mut shown).as_deref(), Some("Search These Files"));
        shown.click(LEFT_OUT, LARGE);
        let panel = shown.panel();
        assert!(panel.is_at_work() && panel.state().reads_large());
        assert_eq!(panel.state().request(&[]).most_read(), super::super::MAX_READ_BYTES_LARGE);
        shown.frame();
        assert!(shown.panel().says(LEFT_OUT).starts_with("Files over 4 MB included"));
        shown.click(LEFT_OUT, LARGE);
        assert!(!shown.panel().state().reads_large());
    }

    /// The hits show what they become once there is something to put in their place, or somebody is about to type it.
    #[test]
    fn a_hit_shows_what_comes_in_its_place() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(vec![hit("a.rs", 1)]);
        let becomes = |shown: &mut Shown| shown.panel().list(HITS).expect("the list").line(1).becomes.clone();
        assert_eq!(becomes(&mut shown), None);
        shown.key(Key::Tab);
        assert_eq!(becomes(&mut shown).as_deref(), Some(""));
        shown.types("hut");
        shown.key(Key::Tab);
        assert_eq!(becomes(&mut shown).as_deref(), Some("hut"));
    }

    /// The arrow keys lead from the field through files and hits and back, and fold a file.
    #[test]
    fn the_list_is_used_with_the_keyboard_alone() {
        let mut shown = Shown::new();
        shown.types("hit");
        shown.found(vec![hit("a.rs", 1), hit("a.rs", 7), hit("b.rs", 2)]);
        shown.key(Key::Down);
        assert_eq!((shown.panel().spot(), shown.chosen()), (Some(Spot::List(HITS)), Some(1)), "the hit that is lit already");
        shown.key(Key::Down);
        shown.key(Key::Enter);
        let opened = shown.panel().drain_actions();
        assert!(matches!(&opened[..], [AppAction::OpenFileAt { line: 7, .. }]), "{opened:?}");
        shown.key(Key::Left);
        assert_eq!(shown.chosen(), Some(0), "the file of the hit");
        shown.key(Key::Left);
        assert_eq!(shown.panel().list(HITS).map(|list| list.count()), Some(3), "folded");
        shown.key(Key::Right);
        assert_eq!(shown.panel().list(HITS).map(|list| list.count()), Some(5));
        shown.key(Key::Down);
        shown.key(Key::Delete);
        assert_eq!(shown.panel().state().results().len(), 2);
        shown.key(Key::Home);
        shown.key(Key::Up);
        assert_eq!(shown.panel().spot(), Some(Spot::Field(QUERY)));
    }

    #[test]
    fn alt_and_a_letter_turn_the_switches() {
        let mut shown = Shown::new();
        shown.types("hit");
        for key in [Key::C, Key::W, Key::R] {
            shown.alt(key);
        }
        let options = shown.panel().state().options();
        assert!(options.match_case && options.whole_word && options.regex);
        assert_eq!(shown.panel().state().query(), "hit");
    }

    #[test]
    fn several_lines_that_are_pasted_become_a_pattern() {
        let mut shown = Shown::new();
        shown.types("old");
        shown.panel().focus_query();
        shown.frame();
        shown.input.push(InputEvent::Paste("one(1)\r\ntwo\n".to_owned()));
        shown.frame();
        let state = shown.panel().state();
        assert!(state.options().regex);
        assert_eq!(state.query(), horizon_text::literal_pattern("one(1)\r\ntwo"));
    }
}
