//! The one list for everything that can be done or found: commands, files, names and settings, and how often what is typed stands in
//! the text of the files. A sign in front of the words narrows it (`NavPicker::begins_with`), nothing else does.
//!
//! What it shows is found on a thread of its own for every letter. The rows of before stay until the new ones are there, and Enter
//! waits for them (`nav_list_due`). The commands, the settings and the names are read once while it is open.

mod rows;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::palette::{CommandPalette, PaletteRow};
use horizon::ui::{Action, WidgetId};
use horizon_input::{InputEvent, InputState, Key, Modifiers};
use horizon_text::TextPosition;
use horizon_ui::look::{Icon, space};
use web_time::Instant;

use self::rows::{
    Group, Kind, LAST_USED, NavRow, NavTarget, TextFound, command_row, commands_by_category, file_row, how_many, left_out_rows, line_now,
    line_rows, one_list, settings_found, sign_row, sign_rows, split_container_query, symbol_row, tab_row, text_rows,
};
use super::{Landing, PendingLanding, by_name, folder_of, is_ascii_fuzzy_match, is_under, run_in_background, where_label};
#[cfg(test)]
use super::{NamesRead, NavigationState, SymbolIndex};
use crate::app::HexApp;
use crate::app::engine_mode::window::picker_ui;
use crate::bridge::AppAction;
use crate::editor::TabId;
use crate::palette::{PaletteCommand, find_commands, is_previewable};
use crate::search::{
    Excludes, FileArena, GO_TO_ALL_MOST, QuickOpenMode, QuickOpenSymbol, SearchRequest, SymbolEntry, compare_go_to_all,
    filter_indexed_files, filter_symbols_cancellable, fuzzy_score, go_to_all, normalize_path_key, parse_quick_open_query,
    recency_weights, relative_to, search_workspace,
};
use crate::settings::{SettingInShort, settings_in_short};
use crate::words::counted;

/// Where lists to choose from sit: in front of every window and bar.
pub(in crate::app) const PICKER_Z: i32 = 50_000;

/// How many rows the names of a document have at most while nothing is typed.
const OUTLINE_MOST: usize = 3000;
/// How many files used last are looked through while the files are still being read.
const RECENT_MOST: usize = 15;
/// How many rows the parts of the empty list have at most.
const USED_LAST: usize = 5;
const OPEN_BESIDE_COMMANDS: usize = 4;
const OPEN_BESIDE_FILES: usize = 6;
const FILES_USED_LAST: usize = 8;

/// From how many letters on the names of the project are looked through, and in how large a project that happens unasked.
const NAME_LETTERS: usize = 2;
const NAME_FILES: usize = 20_000;
/// The same for how often something stands in the text of the files, which is counted once somebody has stopped typing.
const TEXT_LETTERS: usize = 3;
const TEXT_FILES: usize = 5_000;
const TEXT_WAITS: Duration = Duration::from_millis(350);

/// Most rows are found sooner than this, so the frame with a letter waits for them and shows both.
const SOON: Duration = Duration::from_millis(4);
/// How long the keys are held before the list of the open tabs comes. A short press goes back and forth between two files, and a list
/// that flashes up each time would only be in the way.
const TAB_LIST_AFTER_MS: u64 = 140;

const STILL_SEARCHING: &str = "Still searching, opens as soon as it is found";

/// The commands that go through the open tabs in the order of use.
pub(in crate::app) const RECENT_TAB: &str = "go.recent_tab";
pub(in crate::app) const RECENT_TAB_BACK: &str = "go.recent_tab_back";

/// Commands that are about the name at the caret. They come before others that fit as well, so "rename" there means the name and not a
/// branch.
const ABOUT_A_NAME: [&str; 3] = ["lsp.rename", "lsp.go_to_definition", "lsp.find_references"];
/// Commands that fit the file in front.
const FOR_THIS_FILE: [&str; 5] = ["test.run_here", "debug.continue", "go.symbol", "lsp.format_document", "preview.toggle"];

/// What the list is opened for. It is the same list each time and begins with something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum NavPicker {
    /// Everything, commands first.
    Commands,
    /// Everything, files first.
    Files,
    GoToLine,
    DocumentSymbols,
    GoToAll,
    /// The open tabs in the order they were used.
    OpenTabs,
}

impl NavPicker {
    /// The words of the empty line.
    const fn hint(self) -> &'static str {
        match self {
            Self::OpenTabs => "Open tab",
            _ => "A command, a file, or @ # : ?",
        }
    }

    const fn begins_with(self) -> &'static str {
        match self {
            Self::Commands | Self::Files | Self::OpenTabs => "",
            Self::GoToLine => ":",
            Self::DocumentSymbols => "@",
            Self::GoToAll => "#",
        }
    }

    /// The kinds of rows in the order they are listed.
    const fn order(self) -> [Kind; 4] {
        match self {
            Self::Commands => [Kind::Commands, Kind::Names, Kind::Files, Kind::Settings],
            _ => [Kind::Files, Kind::Names, Kind::Commands, Kind::Settings],
        }
    }
}

/// What a thread found for the letter with this number.
struct Batch {
    generation: u64,
    found: Found,
}

enum Found {
    /// What fits of each kind, and how long that took.
    Groups(Vec<Group>, Duration),
    /// The names of the project that fit.
    Names(Vec<NavRow>, Duration),
    /// How often it stands in the text of the files.
    Text(TextFound),
}

/// What a thread needs to give an answer to the last letter.
struct Job {
    generation: u64,
    cancel: Arc<AtomicBool>,
    began: Instant,
    tx: Sender<Batch>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Job {
    /// Looks for something on a thread of its own. What is found too late isn't told.
    fn run(self, look: impl FnOnce(&AtomicBool, Instant) -> Option<Found> + Send + 'static) {
        run_in_background(move || {
            let found = look(&self.cancel, self.began);
            if let Some(found) = found.filter(|_| !self.cancel.load(Ordering::Relaxed)) {
                let _ = self.tx.send(Batch { generation: self.generation, found });
                if let Some(wake) = self.wake {
                    wake();
                }
            }
        });
    }
}

/// The commands and settings as they are while the list is open.
struct Sources {
    commands: Vec<PaletteCommand>,
    not_now: HashSet<String>,
    /// The commands that are about the name at the caret, if it is at one.
    near: &'static [&'static str],
    settings: Vec<SettingInShort>,
}

/// The names of the project, those of open files as they are in their tabs.
struct Names {
    live: Vec<Arc<Vec<SymbolEntry>>>,
    read: Vec<Arc<Vec<SymbolEntry>>>,
    /// The open files. What was read of them on the disk may be old.
    open: HashSet<String>,
}

impl Names {
    fn find(&self, typed: &str, cancel: &AtomicBool) -> Vec<QuickOpenSymbol> {
        let mut found: Vec<_> = self.live.iter().flat_map(|names| go_to_all(names, typed, GO_TO_ALL_MOST, Some(cancel))).collect();
        let most = GO_TO_ALL_MOST + self.open.len().min(64);
        for names in &self.read {
            let of_others = go_to_all(names, typed, most, Some(cancel)).into_iter();
            found.extend(of_others.filter(|hit| !self.open.contains(&normalize_path_key(&hit.entry.path))));
        }
        found.sort_by(compare_go_to_all);
        found.truncate(GO_TO_ALL_MOST);
        found
    }
}

/// Everything that is looked through for what is typed.
struct Everything {
    typed: String,
    /// The part of it that is the name of a file, and the place in it.
    file: String,
    at: (Option<usize>, Option<usize>),
    order: [Kind; 4],
    files: Option<Arc<FileArena>>,
    /// The files that are known while the others are being read, each with its path in the project.
    seeds: Vec<(NavRow, String)>,
    recency: HashMap<String, i32>,
    names: Option<Arc<Names>>,
    /// Without them only files are looked for.
    sources: Option<Arc<Sources>>,
    used_last: Vec<String>,
}

impl Everything {
    fn find(&self, cancel: &AtomicBool) -> Vec<Group> {
        self.order.iter().filter_map(|kind| self.group(*kind, cancel)).collect()
    }

    fn group(&self, kind: Kind, cancel: &AtomicBool) -> Option<Group> {
        let typed = self.typed.as_str();
        match kind {
            Kind::Files => Some(self.files(cancel)),
            Kind::Names => {
                let found = self.names.as_ref()?.find(typed, cancel);
                let rows = found.iter().map(|hit| symbol_row(&hit.entry, typed, true)).collect();
                let name = split_container_query(typed).map_or(typed, |(_, name)| name);
                Some(Group::of_names(kind, rows, found.iter().map(|hit| hit.entry.name.as_str()), name))
            }
            Kind::Commands => {
                let sources = self.sources.as_ref()?;
                let found = find_commands(&sources.commands, &sources.not_now, sources.near, typed, &self.used_last);
                let is_a_guess = found.first().is_some_and(|best| best.is_a_guess());
                let rows = found.iter().map(|found| command_row(&sources.commands[found.at], found, typed)).collect();
                Some(Group { kind, rows, is_a_guess })
            }
            Kind::Settings => {
                let rows = settings_found(&self.sources.as_ref()?.settings, typed);
                Some(Group { kind, rows, is_a_guess: false })
            }
        }
    }

    fn files(&self, cancel: &AtomicBool) -> Group {
        let Some(files) = &self.files else {
            let rows = self.seeds.iter().map(|(row, _)| row.clone()).collect();
            return Group::of_names(Kind::Files, rows, self.seeds.iter().map(|(_, path)| path.as_str()), &self.file);
        };
        let found = filter_indexed_files(files, &self.file, &self.recency, GO_TO_ALL_MOST, Some(cancel));
        let (line, column) = self.at;
        let row = |file: &crate::search::QuickOpenFile| {
            let target = NavTarget::File { path: file.path.clone(), line, column: line.and(column) };
            file_row(&file.file_name, folder_of(&file.relative), target, &self.file)
        };
        let rows = found.iter().map(row).collect();
        Group::of_names(Kind::Files, rows, found.iter().map(|file| file.relative.as_str()), &self.file)
    }
}

/// The list while it is open.
pub(super) struct PickerState {
    pub(super) widget: WidgetId,
    previous_focus: Option<WidgetId>,
    opened: NavPicker,
    /// How many times something else was typed or the same looked for again.
    generation: u64,
    cancel: Arc<AtomicBool>,
    began: Instant,
    tx: Sender<Batch>,
    rx: Receiver<Batch>,
    /// What the row with an id leads to.
    targets: HashMap<String, NavTarget>,
    /// What was found of each kind, and the kinds of which somebody wants to see all.
    groups: Vec<Group>,
    whole: Vec<Kind>,
    /// Read when they are first needed, and again when they are old.
    sources: Option<Arc<Sources>>,
    names: Option<Arc<Names>>,
    /// How often something stands in the text of the files, and when that is counted for what is typed now.
    text: Option<(String, TextFound)>,
    count_at: Option<Instant>,
    /// What stands at the end of the last line.
    says: String,
    /// Where the caret was and how far the text was scrolled before anything was looked at.
    origin: Option<TextPosition>,
    origin_scroll: Vec2,
    /// The caret stands at a row that somebody only went over.
    previewed: bool,
    /// The row that was chosen at the last look.
    last_selected: Option<String>,
}

impl PickerState {
    /// Forgets what is still being looked for. What is found from now on is for what is typed now.
    fn begin(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.generation += 1;
        self.began = Instant::now();
        self.count_at = None;
    }
}

/// Going through the open tabs in the order of use while the keys of the shortcut are held.
pub(super) struct TabWalk {
    key: Key,
    order: Vec<TabId>,
    at: usize,
    since_ms: u64,
    /// The list is on screen, and what is chosen there counts.
    listed: bool,
}

/// Whether a key is down that a shortcut is held with. Shift only says the direction.
const fn holds(modifiers: Modifiers) -> bool {
    modifiers.control || modifiers.alt || modifiers.super_key
}

/// Where a list to choose from stands in a window whose bars take `top`.
pub(in crate::app) fn list_place(top: f32, window: Rect) -> Style {
    let top = (top + space::STEP).max(CommandPalette::TOP);
    Style {
        anchor: Origin::Top,
        pivot: Some(Origin::Top),
        position: vec2(0.0, top),
        max: vec2(window.width - space::STEP * 2.0, window.height - top - space::STEP).max(vec2(1.0, 1.0)),
        ..Style::default()
    }
}

/// Adds the rows below their head, if there are any.
fn add_part(list: &mut Vec<NavRow>, head: &str, rows: impl IntoIterator<Item = NavRow>) {
    let mut rows = rows.into_iter().peekable();
    if rows.peek().is_some() {
        list.push(NavRow::head(head));
        list.extend(rows);
    }
}

fn time_said(took: Duration) -> String {
    match took.as_millis() {
        0 => "under 1 ms".to_owned(),
        ms => format!("{ms} ms"),
    }
}

/// The names of one document that fit, also as `Container.Name`.
fn names_in_file(names: &[SymbolEntry], typed: &str) -> Vec<QuickOpenSymbol> {
    let Some((container, name)) = split_container_query(typed) else {
        return filter_symbols_cancellable(names, typed, GO_TO_ALL_MOST, None);
    };
    let is_in_it = |entry: &&SymbolEntry| !entry.container.is_empty() && fuzzy_score(&entry.container, container).is_some();
    let names: Vec<_> = names.iter().filter(is_in_it).cloned().collect();
    filter_symbols_cancellable(&names, name, GO_TO_ALL_MOST, None)
}

impl HexApp {
    // ----- open and closed --------------------------------------------------------------------

    /// Whether the list is on screen. It is modal, so shortcuts leave it alone.
    pub(in crate::app) fn nav_picker_open(&self) -> bool {
        self.navigation_state.picker.is_some() && self.list_is_here()
    }

    /// The window that has the list is gone, and the list with it.
    pub(in crate::app) fn nav_forget_picker(&mut self) {
        if let Some(picker) = self.navigation_state.picker.take() {
            picker.cancel.store(true, Ordering::Relaxed);
            self.preferences_preview_end();
        }
        self.navigation_state.walk = None;
    }

    pub(in crate::app) fn nav_open_picker(&mut self, opened: NavPicker) {
        self.nav_open_with(opened, opened.begins_with());
    }

    /// Opens the list of commands, or closes it.
    pub(in crate::app) fn nav_toggle_commands(&mut self) {
        let opened = self.navigation_state.picker.as_ref().map(|picker| picker.opened);
        if self.nav_picker_open() && opened == Some(NavPicker::Commands) {
            self.nav_close_picker();
        } else {
            self.nav_open_picker(NavPicker::Commands);
        }
    }

    /// The next list opens in the window at work.
    pub(in crate::app) fn list_opens_here(&mut self) {
        if !self.list_is_here() {
            self.engine_list_is_here();
        }
    }

    /// Opens the list with something typed in it.
    pub(in crate::app) fn nav_open_with(&mut self, opened: NavPicker, typed: &str) {
        self.nav_close_picker();
        self.dawn_close_picker(true);
        self.list_opens_here();
        self.shell_close_menus();
        if opened != NavPicker::OpenTabs {
            let roots = self.nav_roots();
            self.nav_ensure_file_index(&roots);
        }
        // What can run depends on what has the keyboard, which the list takes.
        let sources = (opened == NavPicker::Commands).then(|| self.nav_read_sources());

        let previous_focus = picker_ui!(self).focused();
        let (origin, origin_scroll) = self.with_editor(|ed| {
            let origin = ed.active_tab().filter(|tab| !tab.is_diff()).map(|tab| tab.caret());
            let scroll = ed.active_widget_mut().map(|code| code.scroll_offset());
            (origin, scroll.unwrap_or_default())
        });
        self.mount_active_editor();

        let mut card = CommandPalette::of_a_host(opened.hint());
        if matches!(opened, NavPicker::Commands | NavPicker::Files) {
            card = card.that_keeps_its_height();
        }
        card.set_answers(opened != NavPicker::OpenTabs);
        card.set_query(typed);
        let place = self.nav_list_place();
        let ui = picker_ui!(self);
        let widget = ui.add(card);
        ui.set_z(widget, PICKER_Z);
        ui.set_style(widget, place);
        ui.set_modal(widget, true);
        ui.set_keyboard_focus(Some(widget));

        let (tx, rx) = mpsc::channel();
        self.navigation_state.picker = Some(PickerState {
            widget,
            previous_focus,
            opened,
            generation: 0,
            cancel: Arc::default(),
            began: Instant::now(),
            tx,
            rx,
            targets: HashMap::new(),
            groups: Vec::new(),
            whole: Vec::new(),
            sources,
            names: None,
            text: None,
            count_at: None,
            says: String::new(),
            origin,
            origin_scroll,
            previewed: false,
            last_selected: None,
        });
        self.navigation_state.answered = 0;
        self.nav_refresh_picker();
    }

    fn nav_list_place(&self) -> Style {
        list_place(self.shell_frame_insets().top, picker_ui!(ref self).viewport())
    }

    /// Closes the list and gives the keyboard back to what had it. What was only looked at is as it was before.
    pub(in crate::app) fn nav_close_picker(&mut self) {
        let Some(picker) = self.navigation_state.picker.take() else { return };
        if picker.opened == NavPicker::OpenTabs {
            self.navigation_state.walk = None;
        }
        picker.cancel.store(true, Ordering::Relaxed);
        picker_ui!(self).dismiss(picker.widget);
        if let Some(origin) = picker.origin.filter(|_| picker.previewed) {
            self.nav_put_back(origin, picker.origin_scroll);
        }
        self.preferences_preview_end();
        picker_ui!(self).set_keyboard_focus(picker.previous_focus);
    }

    // ----- what somebody does ------------------------------------------------------------------

    /// What the list says that somebody did. Returns `true` when `widget` is the list.
    pub(in crate::app) fn nav_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if !self.list_is_here() || self.navigation_state.picker.as_ref().is_none_or(|picker| picker.widget != widget) {
            return false;
        }
        match action {
            Action::Changed => {
                if let Some(picker) = &mut self.navigation_state.picker {
                    picker.whole.clear();
                }
                self.preferences_preview_end();
                self.nav_refresh_picker();
            }
            Action::Selected(_) => self.nav_try_out(),
            Action::Submitted(id) => self.nav_take(id),
            Action::Custom(name) if name == "dismiss" => self.nav_close_picker(),
            _ => {}
        }
        true
    }

    /// Shows what the command does that somebody went to, if that can be taken back.
    fn nav_try_out(&mut self) {
        match self.nav_chosen_target() {
            Some(NavTarget::Command(id)) if is_previewable(&id) => self.preferences_preview(id),
            _ => self.preferences_preview_end(),
        }
    }

    /// The card of the list.
    fn nav_card(&self) -> Option<&CommandPalette> {
        picker_ui!(ref self).get(self.navigation_state.picker.as_ref()?.widget)
    }

    fn nav_card_mut(&mut self) -> Option<&mut CommandPalette> {
        let widget = self.navigation_state.picker.as_ref()?.widget;
        picker_ui!(self).get_mut(widget)
    }

    /// What is typed, without spaces in front of it.
    fn nav_typed(&self) -> &str {
        self.nav_card().map_or("", |card| card.query().trim_start())
    }

    fn nav_chosen_target(&self) -> Option<NavTarget> {
        let row = self.nav_card()?.chosen()?;
        self.navigation_state.picker.as_ref()?.targets.get(&row.id).cloned()
    }

    /// Somebody took a row.
    fn nav_take(&mut self, id: &str) {
        let Some(card) = self.nav_card() else { return };
        let (at, beside, was_pressed) = (card.chosen_at(), card.goes_beside(), card.was_pressed());
        if id == CommandPalette::ANSWER {
            let copied = card.answer().map(|answer| answer.copied.clone()).unwrap_or_default();
            self.nav_close_picker();
            self.set_status(format!("Copied {copied}"), false);
            return;
        }
        let target = self.navigation_state.picker.as_ref().and_then(|picker| picker.targets.get(id)).cloned();
        match target {
            Some(NavTarget::Sign(sign)) => {
                if let Some(card) = self.nav_card_mut() {
                    card.set_query(sign);
                }
                self.nav_refresh_picker();
            }
            Some(NavTarget::LargeFiles) => {
                let names = &mut self.navigation_state.symbols;
                (names.reads_large, names.files_epoch) = (true, None);
                self.nav_refresh_picker();
            }
            Some(NavTarget::More(kind)) => {
                if let Some(picker) = &mut self.navigation_state.picker {
                    picker.whole.push(kind);
                }
                self.nav_list_groups();
                // The first of those that weren't shown takes the place of the row that said so.
                if let (Some(card), Some(at)) = (self.nav_card_mut(), at) {
                    card.choose(at);
                }
            }
            Some(target) => {
                // The caret goes back to where it was first, so the place left is the one remembered for going back and not the row
                // that somebody went over.
                self.nav_close_picker();
                if !(beside && self.nav_go_beside(&target)) {
                    self.nav_go(target, was_pressed);
                }
            }
            None => {}
        }
    }

    /// Opens what was chosen beside the file in use. `false` when that can't be, as for a text without a file.
    fn nav_go_beside(&mut self, target: &NavTarget) -> bool {
        let (path, at) = match target {
            NavTarget::File { path, line, column } => (Some(path.clone()), line.map(|line| (line, column.unwrap_or(0)))),
            NavTarget::Tab(id) => (self.editor.tab_by_id(*id).and_then(|(_, tab)| Some(tab.path()?.to_owned())), None),
            NavTarget::Line { line, column } => (self.editor.active_path().map(Path::to_owned), Some((*line, *column))),
            _ => return false,
        };
        let Some(path) = path.filter(|_| !self.mode_covers_workbench()) else { return false };
        self.queue.push(AppAction::OpenBeside { path, at });
        true
    }

    fn nav_go(&mut self, target: NavTarget, was_pressed: bool) {
        match target {
            NavTarget::File { path, line, column } => self.nav_choose_file(path, line.map(|line| (line, column.unwrap_or(0)))),
            NavTarget::Tab(id) => {
                let Some((index, tab)) = self.editor.tab_by_id(id) else { return };
                let path = tab.path().map(Path::to_path_buf);
                if path.is_some_and(|path| self.engine_show_chosen(&path, None)) {
                    return;
                }
                self.select_tab(index);
                self.engine_code_to_front();
            }
            NavTarget::Line { line, column } => {
                self.navigation_state.landing = Some(PendingLanding { landing: Landing::Now, ticks: 0 });
                self.with_editor(|ed| ed.go_to_position(line, column));
                self.mount_active_editor();
                self.focus_editor_slot();
                self.engine_code_to_front();
            }
            NavTarget::Command(id) => {
                let palette = &mut self.shell_state.palette;
                palette.remember(&id);
                let tip = if was_pressed { palette.was_clicked(&id) } else { None };
                self.queue.push(palette.action_of(&id));
                if let Some(command) = tip {
                    self.nav_shortcut_tip(command.id, &command.label, &command.shortcut);
                }
            }
            NavTarget::Setting(key) => {
                self.subwindows_open_setting(&key);
                self.engine_code_to_front();
            }
            NavTarget::Search(text) => {
                self.nav_search_for(text);
                self.engine_code_to_front();
            }
            NavTarget::Sign(_) | NavTarget::More(_) | NavTarget::LargeFiles => {}
        }
    }

    // ----- what fits to what is typed -----------------------------------------------------------

    /// Looks for the rows of what is typed so far.
    pub(super) fn nav_refresh_picker(&mut self) {
        let Some(picker) = &mut self.navigation_state.picker else { return };
        picker.begin();
        let opened = picker.opened;
        let typed = self.nav_typed().to_owned();
        if opened == NavPicker::OpenTabs {
            let rows = self.nav_tab_rows(typed.trim(), &self.nav_roots());
            self.mount_active_editor();
            let says = counted(rows.len(), "open tab");
            self.nav_show(rows, None, says, "No open tab has that name");
            return;
        }
        let roots = self.nav_roots();
        self.nav_ensure_file_index(&roots);
        let rest = |sign: char| typed.trim_start_matches(sign).trim();
        match typed.chars().next() {
            Some(':') => {
                let (rows, says) = self.nav_line_rows(rest(':'));
                let empty = if says.is_empty() { "Open a file to go to a line in it" } else { "No line has that" };
                self.nav_show(rows, None, says, empty);
            }
            Some('@') => {
                let (rows, says) = self.nav_outline_rows(rest('@'), &roots);
                let around = rest('@').is_empty().then(|| self.nav_row_around(&rows));
                let empty = if says.is_empty() { "Open a file to go to a name in it" } else { "No name in this file fits" };
                self.nav_show(rows, None, says, empty);
                if let Some(row) = around {
                    self.nav_light_quietly(row);
                }
            }
            Some('#') => self.nav_look_for_names(rest('#').to_owned(), &roots),
            Some('?') => self.nav_show(sign_rows(), None, String::new(), ""),
            Some('>') => self.nav_list_commands(rest('>')),
            // The card gives the answer by itself.
            Some('=') => self.nav_show(Vec::new(), None, String::new(), "Type something to calculate"),
            _ => self.nav_look_everywhere(typed.trim(), &roots),
        }
    }

    fn nav_job(&self) -> Option<Job> {
        let picker = self.navigation_state.picker.as_ref()?;
        Some(Job {
            generation: picker.generation,
            cancel: picker.cancel.clone(),
            began: picker.began,
            tx: picker.tx.clone(),
            wake: self.tools.debug.waker(),
        })
    }

    /// The commands and settings, read once while the list is open.
    fn nav_sources(&mut self) -> Arc<Sources> {
        let known = self.navigation_state.picker.as_ref().and_then(|picker| picker.sources.clone());
        known.unwrap_or_else(|| {
            let sources = self.nav_read_sources();
            if let Some(picker) = &mut self.navigation_state.picker {
                picker.sources = Some(sources.clone());
            }
            sources
        })
    }

    fn nav_read_sources(&mut self) -> Arc<Sources> {
        let (commands, not_now) = self.shell_all_commands();
        let at_a_name = self.read_active_editor(|_, code| {
            let (document, at) = (code.document(), code.document().caret());
            !by_name::name_at(document.line_at(at.line), at.column).is_empty()
        });
        let near: &[&str] = if at_a_name == Some(true) { &ABOUT_A_NAME } else { &[] };
        let settings = settings_in_short(&self.settings.borrow());
        Arc::new(Sources { commands, not_now, near, settings })
    }

    /// The commands may be others now, or have other keys.
    pub(in crate::app) fn nav_commands_changed(&mut self) {
        let Some(picker) = &mut self.navigation_state.picker else { return };
        if picker.sources.take().is_some() {
            self.nav_refresh_picker();
        }
    }

    /// `>` lists only commands, all of them as long as nothing is typed behind it.
    fn nav_list_commands(&mut self, typed: &str) {
        let sources = self.nav_sources();
        let used_last = self.shell_state.palette.recent();
        let found = find_commands(&sources.commands, &sources.not_now, sources.near, typed, used_last);
        if typed.is_empty() {
            let rows = commands_by_category(&sources.commands, &found);
            self.nav_show(rows, None, counted(found.len(), "command"), "");
            return;
        }
        let rows: Vec<_> = found.iter().map(|found| command_row(&sources.commands[found.at], found, typed)).collect();
        self.nav_show(rows, Some(found.len()), String::new(), "No command fits");
    }

    /// The names of the project, those of the open documents as they are now.
    fn nav_names(&mut self, roots: &[PathBuf]) -> Arc<Names> {
        if let Some(names) = self.navigation_state.picker.as_ref().and_then(|picker| picker.names.clone()) {
            return names;
        }
        let live = self.nav_outlines(roots).into_iter().filter(|outline| outline.on_disk).map(|outline| outline.symbols).collect();
        let open = self.editor.open_paths().iter().map(|path| normalize_path_key(path)).collect();
        let names = Arc::new(Names { live, read: self.navigation_state.symbols.known().to_vec(), open });
        if let Some(picker) = &mut self.navigation_state.picker {
            picker.names = Some(names.clone());
        }
        names
    }

    fn nav_look_for_names(&mut self, typed: String, roots: &[PathBuf]) {
        self.nav_ensure_symbol_index(false);
        if typed.is_empty() {
            let says = self.nav_reading(roots).unwrap_or_default();
            self.nav_show(Vec::new(), None, says, "Type a name, its initials or Container.Name");
            return;
        }
        let names = self.nav_names(roots);
        let Some(job) = self.nav_job() else { return };
        job.run(move |cancel, began| {
            let rows = names.find(&typed, cancel).iter().map(|hit| symbol_row(&hit.entry, &typed, true)).collect();
            Some(Found::Names(rows, began.elapsed()))
        });
    }

    /// What is still being read of the project.
    fn nav_reading(&self, roots: &[PathBuf]) -> Option<String> {
        let state = &self.navigation_state;
        let what = if state.files.files.is_none() && state.files.building.is_some() {
            "files"
        } else if self.nav_typed().starts_with('#') && state.symbols.building.is_some() {
            "names"
        } else {
            return None;
        };
        Some(format!("Reading the {what} of {}", where_label(roots)))
    }

    fn nav_look_everywhere(&mut self, typed: &str, roots: &[PathBuf]) {
        if typed.is_empty() {
            let (rows, says) = self.nav_first_rows(roots);
            if !rows.is_empty() {
                self.nav_show(rows, None, says, "");
                return;
            }
        }
        let QuickOpenMode::Files { query: file, line, column } = parse_quick_open_query(typed) else { return };
        let only_files = typed.is_empty() || line.is_some() || typed.contains(['/', '\\']);
        let sources = (!only_files).then(|| self.nav_sources());
        let state = &self.navigation_state;
        let files = state.files.files.clone().filter(|files| !files.is_empty());
        let has_names = !only_files
            && typed.chars().count() >= NAME_LETTERS
            && files.as_ref().is_some_and(|files| state.symbols.wanted || files.len() <= NAME_FILES);
        if has_names {
            self.nav_ensure_symbol_index(true);
        }
        let names = has_names.then(|| self.nav_names(roots));
        let recent = self.nav_recent_paths();
        let seeds = if files.is_none() { self.nav_seed_rows(roots, &recent, &file, (line, column)) } else { Vec::new() };
        let Some(order) = self.navigation_state.picker.as_ref().map(|picker| picker.opened.order()) else { return };
        let everything = Everything {
            typed: typed.to_owned(),
            file,
            at: (line, column),
            order,
            files,
            seeds,
            recency: recency_weights(&recent),
            names,
            sources,
            used_last: self.shell_state.palette.recent().to_vec(),
        };
        let Some(job) = self.nav_job() else { return };
        job.run(move |cancel, began| Some(Found::Groups(everything.find(cancel), began.elapsed())));
    }

    // ----- the first rows, before anything is typed ----------------------------------------------

    fn nav_first_rows(&mut self, roots: &[PathBuf]) -> (Vec<NavRow>, String) {
        let is_commands = self.navigation_state.picker.as_ref().is_some_and(|picker| picker.opened == NavPicker::Commands);
        let in_front = self.editor.active_tab().map(|tab| NavTarget::Tab(tab.id()));
        let mut tabs = self.nav_tab_rows("", roots);
        self.mount_active_editor();
        tabs.retain(|row| row.target != in_front);
        let mut list = Vec::new();
        if is_commands {
            let many = self.nav_first_commands(&mut list, tabs);
            return (list, many);
        }
        add_part(&mut list, "Open files", tabs.into_iter().take(OPEN_BESIDE_FILES));
        let open: HashSet<String> = self.editor.open_paths().iter().map(|path| normalize_path_key(path)).collect();
        let recent = self.nav_recent_paths().into_iter();
        let recent = recent.filter(|path| !open.contains(&normalize_path_key(path)) && path.is_file()).take(FILES_USED_LAST);
        let rows: Vec<_> = recent.map(|path| known_file_row(roots, path, (None, None), "").0).collect();
        add_part(&mut list, LAST_USED, rows);
        if !list.is_empty() {
            let more = [sign_row("Commands", ">", Icon::LIST), sign_row("What the Signs Do", "?", Icon::HINT)];
            add_part(&mut list, "More", more);
        }
        (list, self.nav_reading(roots).unwrap_or_default())
    }

    /// What was used last, what is open and what fits the file in front. Returns how many commands there are.
    fn nav_first_commands(&mut self, list: &mut Vec<NavRow>, tabs: Vec<NavRow>) -> String {
        let sources = self.nav_sources();
        let all = find_commands(&sources.commands, &sources.not_now, &[], "", self.shell_state.palette.recent());
        let row = |found: &crate::palette::FoundCommand| command_row(&sources.commands[found.at], found, "");
        let last: Vec<_> = all.iter().filter(|found| found.is_recent && found.is_on).take(USED_LAST).collect();
        add_part(list, LAST_USED, last.iter().map(|found| row(found)));
        add_part(list, "Open files", tabs.into_iter().take(OPEN_BESIDE_COMMANDS));
        if self.editor.active_tab().is_some() && !self.engine_state.windows.at_work && !self.mode_covers_workbench() {
            let named = |id: &&str| all.iter().find(|found| found.is_on && sources.commands[found.at].id == **id);
            let fits = FOR_THIS_FILE.iter().filter_map(named).filter(|found| last.iter().all(|last| last.at != found.at));
            add_part(list, "For this file", fits.map(row));
        }
        let more = [sign_row("All Commands", ">", Icon::LIST), sign_row("What the Signs Do", "?", Icon::HINT)];
        add_part(list, "More", more);
        counted(all.len(), "command")
    }

    /// The open tabs whose name or folder has the letters of `query`, in the order of use.
    pub(in crate::app) fn nav_tab_rows(&mut self, query: &str, roots: &[PathBuf]) -> Vec<NavRow> {
        // The file in front has its text on screen, and without it would count as changed.
        self.unmount_active_editor();
        let ed = &self.editor;
        let order = ed.tabs_by_use();
        let tabs = order.iter().filter_map(|id| ed.tab_by_id(*id));
        let row = |tab: &crate::editor::EditorTab| {
            let name = tab.name();
            let relative = tab.path().map(|path| relative_to(roots, path));
            let folder = relative.as_deref().map(folder_of).unwrap_or_default();
            let fits = query.is_empty() || is_ascii_fuzzy_match(&name, query) || is_ascii_fuzzy_match(folder, query);
            let unsaved = if tab.is_dirty() { "not saved" } else { "" };
            let errors = match tab.diagnostic_counts().0 {
                0 => String::new(),
                many => counted(many, "error"),
            };
            fits.then(|| tab_row(&name, folder, &[tab.note(), unsaved, &errors], tab.id(), query))
        };
        tabs.filter_map(|(_, tab)| row(tab)).collect()
    }

    /// The open files and those used last that fit, each with its path in the project.
    fn nav_seed_rows(
        &self,
        roots: &[PathBuf],
        recent: &[PathBuf],
        query: &str,
        at: (Option<usize>, Option<usize>),
    ) -> Vec<(NavRow, String)> {
        let open = self.editor.open_paths();
        let recent = recent.iter().filter(|path| is_under(path, roots)).take(RECENT_MOST + open.len());
        let mut seen = HashSet::new();
        let paths = open.iter().chain(recent).filter(|path| seen.insert(normalize_path_key(path)));
        let rows = paths.map(|path| known_file_row(roots, path.clone(), at, query));
        rows.filter(|(_, relative)| query.is_empty() || is_ascii_fuzzy_match(relative, query)).collect()
    }

    // ----- the document in front -----------------------------------------------------------------

    /// The rows of `:`, and how many lines the document has.
    fn nav_line_rows(&mut self, typed: &str) -> (Vec<NavRow>, String) {
        let found = self.with_editor(|ed| {
            let tab = ed.active_tab()?;
            let (lines, caret) = (tab.document().lines(), tab.caret());
            let rows = if typed.is_empty() {
                line_now(lines, caret.line, caret.column).into_iter().collect()
            } else {
                line_rows(lines, typed)
            };
            Some((rows, format!("{} has {}", tab.name(), counted(lines.len(), "line"))))
        });
        self.mount_active_editor();
        found.unwrap_or_default()
    }

    /// The rows of `@`, and how many names the document has.
    pub(in crate::app) fn nav_outline_rows(&mut self, typed: &str, roots: &[PathBuf]) -> (Vec<NavRow>, String) {
        let Some(outline) = self.nav_outlines(roots).into_iter().find(|outline| outline.active) else {
            return Default::default();
        };
        let names = outline.symbols;
        let rows = if typed.is_empty() {
            names.iter().take(OUTLINE_MOST).map(|entry| symbol_row(entry, "", false)).collect()
        } else {
            names_in_file(&names, typed).iter().map(|found| symbol_row(&found.entry, typed, false)).collect()
        };
        (rows, format!("{} in this file", counted(names.len(), "symbol")))
    }

    /// The row of the declaration that the caret was in when the list opened.
    fn nav_row_around(&self, rows: &[NavRow]) -> usize {
        let origin = self.navigation_state.picker.as_ref().and_then(|picker| picker.origin);
        let caret = origin.map_or(0, |at| at.line);
        let is_before = |row: &NavRow| matches!(row.target, Some(NavTarget::Line { line, .. }) if line <= caret);
        rows.iter().rposition(is_before).unwrap_or(0)
    }

    /// Chooses a row without going there. Nobody has chosen anything yet, and the text stays where it was read.
    fn nav_light_quietly(&mut self, row: usize) {
        let Some(card) = self.nav_card_mut() else { return };
        card.choose(row);
        let chosen = card.chosen().map(|row| row.id.clone());
        let Some(picker) = &mut self.navigation_state.picker else { return };
        picker.last_selected = chosen;
        // The rows looked at before the text was taken out again are left as well.
        if std::mem::take(&mut picker.previewed)
            && let Some(origin) = picker.origin
        {
            let scroll = picker.origin_scroll;
            self.nav_put_back(origin, scroll);
        }
    }

    // ----- what is on the card ----------------------------------------------------------------

    /// Shows these rows for what is typed now.
    fn nav_show(&mut self, rows: Vec<NavRow>, found: Option<usize>, says: String, empty: &str) {
        let place = self.nav_list_place();
        let Some(picker) = &mut self.navigation_state.picker else { return };
        let mut shown: Vec<PaletteRow> = Vec::with_capacity(rows.len());
        picker.targets.clear();
        for row in rows {
            if let Some(target) = row.target {
                picker.targets.insert(row.shown.id.clone(), target);
            }
            shown.push(row.shown);
        }
        picker.says = says;
        let (widget, generation) = (picker.widget, picker.generation);
        let ui = picker_ui!(self);
        if let Some(card) = ui.get_mut::<CommandPalette>(widget) {
            card.set_empty(empty);
            card.set_found(found);
            card.set_rows(shown);
        }
        ui.set_style(widget, place);
        self.navigation_state.answered = generation;
        self.nav_set_foot();
    }

    /// Shows what was found of each kind, and below it how often it stands in the text of the files.
    fn nav_list_groups(&mut self) {
        let roots = self.nav_roots();
        let typed = self.nav_typed().trim().to_owned();
        let text = self.nav_text_rows(&typed, &roots);
        let reading = self.nav_reading(&roots);
        let Some(picker) = &self.navigation_state.picker else { return };
        let rows = one_list(&picker.groups, &picker.whole, &text);
        let many = how_many(&picker.groups);
        let says = reading.unwrap_or_else(|| picker.says.clone());
        let empty = if roots.is_empty() { "Nothing fits. Open a folder to look through its files as well" } else { "Nothing fits" };
        self.nav_show(rows, Some(many), says, empty);
    }

    /// The search in the text of the files, if what is typed can be that.
    fn nav_text_rows(&self, typed: &str, roots: &[PathBuf]) -> Vec<NavRow> {
        if roots.is_empty() || typed.chars().count() < NAME_LETTERS || typed.contains(['/', '\\']) {
            return Vec::new();
        }
        let picker = self.navigation_state.picker.as_ref();
        let found = picker.and_then(|picker| picker.text.as_ref()).filter(|(text, _)| text == typed);
        let bindings = self.keybindings.borrow();
        let keys = crate::app::commands::shortcut_for_command_id("edit.find_in_files", &bindings).unwrap_or_default();
        text_rows(typed, found.map(|(_, found)| found), keys).into()
    }

    /// The last line of the card: what the keys do with the chosen row.
    fn nav_set_foot(&mut self) {
        let target = self.nav_chosen_target();
        let does = match &target {
            None => "take",
            Some(NavTarget::File { .. } | NavTarget::Tab(_)) => "open",
            Some(NavTarget::Line { .. }) => "go there",
            Some(NavTarget::Command(_)) => "run",
            Some(NavTarget::Setting(_)) => "change",
            Some(NavTarget::Search(_) | NavTarget::LargeFiles) => "search",
            Some(NavTarget::Sign(_)) => "choose",
            Some(NavTarget::More(_)) => "show them",
        };
        let mut keys = vec![("\u{2191}\u{2193}", "move"), ("Enter", does)];
        let can_be_beside = matches!(target, Some(NavTarget::File { .. } | NavTarget::Tab(_) | NavTarget::Line { .. }));
        if can_be_beside && !self.mode_covers_workbench() {
            keys.push(("Ctrl+Enter", "open beside"));
        }
        let says = self.navigation_state.picker.as_ref().map(|picker| picker.says.clone()).unwrap_or_default();
        if let Some(card) = self.nav_card_mut() {
            card.set_foot(keys, says);
        }
    }

    /// Says beneath the list that the choice is known and what it is chosen from is not.
    pub(in crate::app) fn nav_say_it_searches(&mut self) {
        if self.nav_card().is_none_or(|card| card.foot_says() == STILL_SEARCHING) {
            return;
        }
        if let Some(card) = self.nav_card_mut() {
            card.set_foot([("Escape", "cancel")], STILL_SEARCHING);
        }
    }

    /// Whether the list doesn't show yet what was typed: it is still being looked for, or it isn't among what was read so far.
    pub(in crate::app) fn nav_list_due(&self) -> bool {
        let state = &self.navigation_state;
        let Some(picker) = &state.picker else { return false };
        if picker.generation != state.answered {
            return true;
        }
        let typed = self.nav_typed();
        let sign = typed.chars().next();
        if picker.opened == NavPicker::OpenTabs || matches!(sign, Some(':' | '@' | '?' | '=' | '>')) {
            return false;
        }
        let names = sign == Some('#');
        let files_come = state.files.building.is_some();
        let has = |wanted: fn(&NavTarget) -> bool| picker.targets.values().any(wanted);
        if names {
            // The one that is meant may be among those that still come.
            let has_names = has(|target| !matches!(target, NavTarget::LargeFiles));
            state.symbols.first_ones_come() || (files_come || state.symbols.building.is_some()) && !has_names
        } else if picker.opened == NavPicker::Files && !typed.is_empty() {
            files_come && !has(|target| matches!(target, NavTarget::File { .. }))
        } else {
            files_come && !has(|target| !matches!(target, NavTarget::Search(_)))
        }
    }

    // ----- per frame ----------------------------------------------------------------------------

    /// Takes what was found, and follows the row that is chosen.
    pub(super) fn nav_tick_list(&mut self) {
        self.nav_poll_picker();
        self.nav_count_in_text();
        self.nav_follow_choice();
    }

    fn nav_poll_picker(&mut self) {
        let Some(picker) = &self.navigation_state.picker else { return };
        let is_due = picker.generation != self.navigation_state.answered;
        let mut batches = Vec::new();
        if is_due
            && cfg!(not(target_arch = "wasm32"))
            && let Some(left) = SOON.checked_sub(picker.began.elapsed())
        {
            batches.extend(picker.rx.recv_timeout(left));
        }
        batches.extend(picker.rx.try_iter());
        for batch in batches {
            if self.navigation_state.picker.as_ref().is_some_and(|picker| picker.generation == batch.generation) {
                self.nav_show_found(batch.found);
            }
        }
    }

    fn nav_show_found(&mut self, found: Found) {
        let roots = self.nav_roots();
        match found {
            Found::Names(mut rows, took) => {
                let says = self.nav_reading(&roots).unwrap_or_else(|| time_said(took));
                let empty = if roots.is_empty() { "Open a folder to look for the names in its files" } else { "No name fits" };
                let many = rows.len();
                let names = &self.navigation_state.symbols;
                let left_out = left_out_rows(&names.left_out, names.reads_large);
                if many == 0 && !left_out.is_empty() {
                    rows.push(NavRow::head(empty));
                }
                rows.extend(left_out);
                self.nav_show(rows, Some(many), says, empty);
            }
            Found::Groups(groups, took) => {
                let can_be_counted = self.nav_can_count_in_text(&groups);
                let Some(picker) = &mut self.navigation_state.picker else { return };
                picker.groups = groups;
                picker.says = time_said(took);
                picker.count_at = can_be_counted.then(|| Instant::now() + TEXT_WAITS);
                self.nav_list_groups();
            }
            Found::Text(found) => {
                let typed = self.nav_typed().trim().to_owned();
                if let Some(picker) = &mut self.navigation_state.picker {
                    picker.text = Some((typed, found));
                }
                self.nav_list_groups();
            }
        }
    }

    /// Whether it is worth counting how often what is typed stands in the text of the files.
    fn nav_can_count_in_text(&self, groups: &[Group]) -> bool {
        let typed = self.nav_typed().trim();
        let only_files = groups.iter().all(|group| group.kind == Kind::Files);
        let few_files = self.navigation_state.files.files.as_ref().is_some_and(|files| files.len() <= TEXT_FILES);
        let picker = self.navigation_state.picker.as_ref();
        let is_known = picker.and_then(|picker| picker.text.as_ref()).is_some_and(|(text, _)| text == typed);
        !only_files && few_files && !is_known && typed.chars().count() >= TEXT_LETTERS && cfg!(not(target_arch = "wasm32"))
    }

    fn nav_count_in_text(&mut self) {
        let Some(at) = self.navigation_state.picker.as_ref().and_then(|picker| picker.count_at) else { return };
        if Instant::now() < at {
            picker_ui!(self).request_redraw();
            return;
        }
        self.nav_refresh_buffers();
        let Some(job) = self.nav_job() else { return };
        if let Some(picker) = &mut self.navigation_state.picker {
            picker.count_at = None;
        }
        let (typed, roots) = (self.nav_typed().trim().to_owned(), self.nav_roots());
        let (hidden, skipped, use_ignore_files) = self.nav_exclude_rules();
        let open = self.navigation_state.buffers.texts.clone();
        job.run(move |cancel, _| {
            let excludes = Excludes::new(&hidden, &skipped, use_ignore_files);
            let request = SearchRequest { roots, query: typed, excludes, ..SearchRequest::default() };
            let found = search_workspace(&request, &open, Some(cancel));
            let is_whole = !found.cancelled && found.error.is_none();
            let text = TextFound { hits: found.results.len(), files: found.files_matched, is_cut: found.truncated };
            is_whole.then_some(Found::Text(text))
        });
    }

    /// While somebody goes through the lines (`:`) or the names of the document (`@`) the caret follows. Closing the list puts it back.
    fn nav_follow_choice(&mut self) {
        let chosen = self.nav_card().and_then(CommandPalette::chosen).map(|row| &row.id);
        let Some(picker) = &self.navigation_state.picker else { return };
        if chosen == picker.last_selected.as_ref() {
            return;
        }
        let chosen = chosen.cloned();
        let target = chosen.as_ref().and_then(|id| picker.targets.get(id)).cloned();
        if let Some(picker) = &mut self.navigation_state.picker {
            picker.last_selected = chosen;
            picker.previewed |= matches!(target, Some(NavTarget::Line { .. }));
        }
        if self.nav_card().is_some_and(|card| card.foot_says() != STILL_SEARCHING) {
            self.nav_set_foot();
        }
        if let Some(NavTarget::Line { line, column }) = target {
            self.nav_move_caret(line, column);
        }
    }

    /// The files or the names were read, or a part of the names.
    pub(super) fn nav_index_changed(&mut self, is_whole: bool) {
        let typed = self.nav_typed();
        let (is_names, is_of_one_kind) = (typed.starts_with('#'), typed.starts_with([':', '@', '?', '>', '=']));
        let Some(picker) = &mut self.navigation_state.picker else { return };
        picker.names = None;
        // A row that is chosen among the lines or the open tabs stays chosen.
        if picker.opened != NavPicker::OpenTabs && !is_of_one_kind && (is_names || is_whole) {
            self.nav_refresh_picker();
        }
    }

    // ----- the open tabs in the order of use ----------------------------------------------------

    /// The next tab in the order of use, or with `forward` off the one used longest ago. While the keys of the shortcut are held the
    /// walk goes on and nothing is opened. Without held keys the list opens and waits for a choice.
    pub(super) fn nav_walk_tabs(&mut self, forward: bool) {
        let key = self.navigation_state.walk_key.take();
        let order = self.with_editor(|ed| ed.tabs_by_use());
        self.mount_active_editor();
        if order.len() < 2 {
            self.set_status("No other file is open.", false);
            return;
        }
        let at = if forward { 1 } else { order.len() - 1 };
        if let Some(key) = key {
            self.navigation_state.walk = Some(TabWalk { key, order, at, since_ms: self.now_ms(), listed: false });
            self.ui.request_redraw();
        } else {
            self.nav_list_tabs(at);
        }
    }

    /// Opens the list of the open tabs with the row `at` chosen.
    fn nav_list_tabs(&mut self, at: usize) {
        // Opening a list ends a walk, and this one belongs to it.
        let walk = self.navigation_state.walk.take();
        self.nav_open_picker(NavPicker::OpenTabs);
        self.navigation_state.walk = walk;
        if let Some(card) = self.nav_card_mut() {
            card.choose(at);
        }
    }

    /// A shortcut started `action` with `key`: a walk through the tabs goes on while the other keys of the shortcut are down.
    pub(in crate::app) fn nav_walk_tabs_began(&mut self, action: &AppAction, key: Key, held: Modifiers) {
        let walks = matches!(action, AppAction::RunCommand(id) if id == RECENT_TAB || id == RECENT_TAB_BACK);
        self.navigation_state.walk_key = (walks && holds(held)).then_some(key);
    }

    /// The keys of a walk through the tabs, read before anything else gets them. `true` while there is one, so that nothing else
    /// answers them.
    pub(in crate::app) fn nav_walk_tabs_keys(&mut self, input: &InputState) -> bool {
        let Some(key) = self.navigation_state.walk.as_ref().map(|walk| walk.key) else { return false };
        for event in input.events() {
            match &event.event {
                InputEvent::Key { key: pressed, down: true, .. } if *pressed == key => {
                    self.ui.take_key(key);
                    if holds(event.modifiers) {
                        self.nav_walk_step(!event.modifiers.shift);
                    }
                }
                InputEvent::Key { key: Key::Escape, down: true, .. } => {
                    self.ui.take_key(Key::Escape);
                    if self.navigation_state.walk.take().is_some_and(|walk| walk.listed) {
                        self.nav_close_picker();
                    }
                    return true;
                }
                _ => {}
            }
        }
        if !holds(input.modifiers) {
            self.nav_walk_ends();
        }
        true
    }

    fn nav_walk_step(&mut self, forward: bool) {
        let Some(walk) = &mut self.navigation_state.walk else { return };
        let many = walk.order.len();
        walk.at = (walk.at + if forward { 1 } else { many - 1 }) % many;
        if walk.listed
            && let Some(card) = self.nav_card_mut()
        {
            card.step(if forward { 1 } else { -1 });
        }
    }

    /// The keys were let go: the tab that is chosen comes to the front.
    fn nav_walk_ends(&mut self) {
        let Some(walk) = self.navigation_state.walk.take() else { return };
        let mut chosen = walk.order.get(walk.at).map(|id| NavTarget::Tab(*id));
        if walk.listed {
            // The arrow keys and the mouse choose as well.
            chosen = self.nav_chosen_target();
            self.nav_close_picker();
        }
        if let Some(target @ NavTarget::Tab(_)) = chosen {
            self.nav_go(target, false);
        }
    }

    /// Shows the list once the keys are held long enough.
    pub(super) fn nav_walk_tick(&mut self) {
        let now = self.now_ms();
        let Some(walk) = self.navigation_state.walk.as_mut().filter(|walk| !walk.listed) else { return };
        if now.saturating_sub(walk.since_ms) < TAB_LIST_AFTER_MS {
            self.ui.request_redraw();
            return;
        }
        walk.listed = true;
        let at = walk.at;
        self.nav_list_tabs(at);
    }

    // ----- for `measure.rs` ------------------------------------------------------------------------

    /// How many files are known, and how many rows the open list has.
    pub(in crate::app) fn nav_measure(&self) -> (Option<usize>, Option<usize>) {
        let state = &self.navigation_state;
        let rows = state.picker.as_ref().map(|picker| picker.targets.len());
        (state.files.files.as_ref().map(|files| files.len()), rows)
    }

    /// Whether the rows of the last letter are still being looked for.
    pub(in crate::app) fn nav_measure_waits(&self) -> bool {
        let state = &self.navigation_state;
        state.picker.as_ref().is_some_and(|picker| picker.generation != state.answered)
    }
}

/// The row of a file whose path is known, and its path in the project.
fn known_file_row(roots: &[PathBuf], path: PathBuf, at: (Option<usize>, Option<usize>), typed: &str) -> (NavRow, String) {
    let relative = relative_to(roots, &path);
    let name = path.file_name().map_or_else(|| relative.clone(), |name| name.to_string_lossy().into_owned());
    let (line, column) = at;
    let target = NavTarget::File { path, line, column: line.and(column) };
    (file_row(&name, folder_of(&relative), target, typed), relative)
}

// ----- for tests ------------------------------------------------------------------------------------

#[cfg(test)]
impl HexApp {
    /// Where the card of the list is.
    pub(in crate::app) fn nav_picker_bounds(&self) -> Option<Rect> {
        picker_ui!(ref self).bounds(self.navigation_state.picker.as_ref()?.widget)
    }

    /// What the last line says at its end.
    pub(in crate::app) fn nav_picker_hint(&self) -> Option<String> {
        Some(self.nav_card()?.foot_says().to_owned())
    }

    pub(in crate::app) fn nav_picker_query(&self) -> Option<String> {
        Some(self.nav_card()?.query().to_owned())
    }

    /// The names of the rows, with the heads.
    pub(in crate::app) fn nav_picker_rows(&self) -> Vec<String> {
        self.nav_card().into_iter().flat_map(CommandPalette::rows).map(|row| row.name.clone()).collect()
    }

    pub(in crate::app) fn nav_picker_chosen(&self) -> Option<PaletteRow> {
        self.nav_card()?.chosen().cloned()
    }

    pub(in crate::app) fn nav_picker_type(&mut self, query: &str) {
        self.nav_card_mut().expect("a list").set_query(query);
        self.nav_refresh_picker();
    }

    /// Lets what is looked for come from nowhere, like from a disk that does not answer.
    pub(in crate::app) fn nav_hold_the_list_back(&mut self, hold: bool) {
        let state = &mut self.navigation_state;
        let Some(picker) = &mut state.picker else { return };
        if hold {
            picker.begin();
            // Files that are read to their end meanwhile would look for the rows again.
            state.files.building = None;
            state.symbols.building = None;
        } else {
            self.nav_refresh_picker();
        }
    }

    /// Lets the files stay unread for as long as what this gives is kept.
    pub(in crate::app) fn nav_read_files_slowly(&mut self) -> impl Sized + use<> {
        let (kept, rx) = mpsc::channel();
        let (roots, rules) = (self.nav_roots(), self.nav_exclude_rules());
        let index = &mut self.navigation_state.files;
        (index.roots, index.rules, index.dirty) = (roots, rules, false);
        index.files = None;
        index.building = Some(rx);
        kept
    }

    /// Lets the files be read in the next frame, with no file among them.
    pub(in crate::app) fn nav_files_are_ready(&mut self) {
        let index = &mut self.navigation_state.files;
        let (tx, rx) = mpsc::channel();
        tx.send((index.generation, FileArena::default())).expect("files that are waited for");
        index.building = Some(rx);
    }

    /// Whether the files are read, and with them what the names are read from.
    pub(in crate::app) fn nav_files_read(&self) -> bool {
        self.navigation_state.files.files.is_some()
    }

    /// The files the rows lead to.
    pub(in crate::app) fn nav_listed(&self) -> Vec<&Path> {
        let NavigationState { picker: Some(picker), .. } = &self.navigation_state else { return Vec::new() };
        let rows = self.nav_card().into_iter().flat_map(CommandPalette::rows);
        let path = |row: &PaletteRow| match picker.targets.get(&row.id)? {
            NavTarget::File { path, .. } => Some(path.as_path()),
            _ => None,
        };
        rows.filter_map(path).collect()
    }

    /// Lets the names come as this is given them, for the first time.
    pub(in crate::app) fn nav_give_symbols(&mut self) -> impl FnMut(Option<Vec<SymbolEntry>>) + use<> {
        let (tx, rx) = mpsc::channel();
        self.navigation_state.symbols = SymbolIndex {
            building: Some(rx),
            files_epoch: Some(self.navigation_state.files.epoch),
            wanted: true,
            ..SymbolIndex::default()
        };
        move |part| tx.send(part.map_or_else(|| NamesRead::All(Default::default()), NamesRead::Part)).expect("a list that waits")
    }
}
