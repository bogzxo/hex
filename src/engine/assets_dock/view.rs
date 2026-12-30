//! The dock as a view: its tabs with the tools of each in one line, and below them what the tab shows.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_input::{Key, Modifiers};
use horizon_ui::controls::{Breadcrumbs, Tool};
use horizon_ui::details::DetailsEvent;
use horizon_ui::log_view::{LogView, TerminalLink};
use horizon_ui::look::height;
use horizon_ui::look::parts::Variant;
use horizon_ui::menus::MenuEntries;
use horizon_ui::view::{Asks, Cards, Field, Parts, Said, Spot, ViewModel};
use horizon_ui::{Action, EventCtx};

use super::super::anim_editor;
use super::super::marker_list::{Press, panel};
use super::super::thumbs::Performer;
use super::{AssetsDock, Category, Entry, Tab, Wish, console, map};

const TABS: &str = "tabs";
pub(in crate::engine) const CARDS: &str = "cards";
const WAY: &str = "way";
const SEARCH: &str = "search";
pub(super) const KIND: &str = "kind";
const SIZE: &str = "size";

/// The tabs with their names, which are their ids as well.
const NAMES: [(Tab, &str); 6] = [
    (Tab::Assets, "Assets"),
    (Tab::Markers, "Markers"),
    (Tab::Animation, "Sprite & Anim"),
    (Tab::Console, "Console"),
    (Tab::Profiler, "Profiler"),
    (Tab::Map, "Map"),
];

/// How wide the slider is, and the least and the most that the search and the names of the folders have.
const SLIDER: f32 = 84.0;
const SEARCHES: [f32; 2] = [120.0, 300.0];
const FOLDERS: f32 = 90.0;
/// With less than this there is no slider. The tabs take about half of it.
const NARROW: f32 = 860.0;
/// How soon to look again for what is being read, and how often for images that were written meanwhile, in seconds.
const LOADING: f32 = 0.05;
const LOOKS_AGAIN: f32 = 1.0;

/// An entry of a menu of the dock.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::engine) enum Pick {
    Kind(Category),
    /// Whether the files of the folders below stand among the others.
    Deep,
    OpenMaterialSource(PathBuf),
    Mark(panel::Pick),
}

/// The names of the folders on the way to one, each with its path, from the folder of the project on.
fn way_to<'a>(project: &'a str, folder: &'a str) -> Vec<(&'a str, &'a str)> {
    let ends = folder.match_indices('/').map(|(at, _)| at).chain((!folder.is_empty()).then_some(folder.len()));
    let mut way = vec![("", project)];
    way.extend(ends.map(|end| (&folder[..end], folder[..end].rsplit('/').next().unwrap_or_default())));
    way
}

impl AssetsDock {
    fn assets(&self, parts: &mut Parts<'_>) {
        parts.along_in(FOLDERS, f32::MAX);
        let way = way_to(&self.project, &self.folder);
        parts.own(WAY, Some(height::BUTTON), Breadcrumbs::new, |crumbs| crumbs.set(way.iter().map(|(_, name)| *name)));
        parts.along_in(SEARCHES[0], SEARCHES[1]);
        let folder = self.folder.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("assets");
        let hint = format!("Search {folder}");
        parts.field(SEARCH, Field { hint: &hint, is_search: true, ..Field::new(&self.search) });
        parts.along();
        let kind = Tool::opens(KIND, self.category.title()).with_variant(Variant::Ghost).with_tip("Filter by type");
        parts.tools(KIND, vec![kind.chosen(self.category != Category::All)]);
        if !self.is_narrow {
            parts.along_in(SLIDER, SLIDER);
            parts.slider(SIZE, self.size, "Card size\nThe minimum shows a list");
        }
        parts.below();
        let empty = if self.files.is_empty() { "No assets in this project" } else { "No matching assets" };
        parts.cards(CARDS, Cards::new(self.shelf()).chosen(self.chosen()).sized(self.size).empty(empty));
    }

    /// The sprite that is chosen among the assets.
    fn sprite(&self) -> Option<&Path> {
        let path = self.files.get(self.selected?)?;
        (Category::path(path) == Some(Category::Sprites)).then_some(path)
    }

    fn choose(&mut self, at: Option<usize>) {
        let entry = at.and_then(|at| self.shown().get(at).cloned());
        (self.selected, self.chosen_folder) = match entry {
            Some(Entry::File { file, .. }) => (Some(file), None),
            Some(Entry::Folder { path, .. }) => (None, Some(path)),
            None => (None, None),
        };
    }

    fn file_at(&self, at: usize) -> Option<usize> {
        match self.shown().get(at)? {
            Entry::File { file, .. } => Some(*file),
            Entry::Folder { .. } => None,
        }
    }

    fn open(&mut self, at: usize) {
        match self.shown().get(at).cloned() {
            Some(Entry::Folder { path, .. }) => self.go_to(&path),
            Some(Entry::File { file, .. }) => {
                let path = &self.files[file];
                if Category::path(path) == Some(Category::Sprites) {
                    self.tab = Tab::Animation;
                } else {
                    let path = path.clone();
                    self.wish(Wish::Open(path));
                }
            }
            None => {}
        }
    }

    fn follow(&mut self, link: TerminalLink) {
        // An address on the web isn't opened from what a game writes.
        if let Some(file) = link.file {
            // A text counts lines and columns from one, the editor from zero.
            let at = (link.line > 0).then(|| (link.line - 1, link.column.saturating_sub(1)));
            self.wish(Wish::OpenAt(file.into(), at));
        }
    }

    fn press_tool(&mut self, id: &str, ctx: &mut EventCtx) {
        match id {
            anim_editor::PLAY => self.anim.toggle_play(),
            anim_editor::LOOP => self.anim.toggle_loop(),
            anim_editor::COPY => {
                if let Some(source) = self.anim.snippet() {
                    ctx.copy_text(source);
                    self.push("Copied the sprite sheet", false);
                }
            }
            anim_editor::SAVE => self.wish(Wish::SaveClip),
            anim_editor::APPLY => self.wish(Wish::ApplyClip),
            _ => {}
        }
    }

    fn wish_marks(&mut self, press: Option<Press>) {
        if let Some(press) = press {
            self.wish(Wish::Mark(press));
        }
    }

    /// Goes on with the images on the cards. Whether one looks different now.
    fn cards_passed(&mut self, ctx: &mut EventCtx, dt: f32) -> bool {
        self.since += dt;
        if self.since > LOOKS_AGAIN {
            self.since = 0.0;
            self.look_again();
        }
        let turn = self.thumbs.turn();
        let is_other = std::mem::replace(&mut self.turn, turn) != turn;
        let performer = self.performer.borrow();
        let frame = performer.as_ref().map(Performer::at);
        // Frames are asked for only while a card acts.
        if let Some(acting) = performer.as_ref() {
            ctx.redraw_after(acting.wait());
        }
        drop(performer);
        std::mem::replace(&mut self.frame, frame) != frame || is_other
    }
}

impl ViewModel for AssetsDock {
    type Pick = Pick;

    fn build(&self, parts: &mut Parts<'_>) {
        parts.tools(TABS, NAMES.map(|(tab, name)| Tool::tab(name, name, tab == self.tab)).to_vec());
        match self.tab {
            Tab::Assets => self.assets(parts),
            Tab::Animation => self.anim.build(parts),
            Tab::Console => self.console(parts),
            Tab::Profiler => self.profiler(parts),
            Tab::Map => self.map(parts),
            Tab::Markers => self.marks.build(parts),
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        if self.tab == Tab::Markers && part != TABS {
            let press = self.marks.heard(part, said, &mut self.asks);
            return self.wish_marks(press);
        }
        match (part, said) {
            (TABS, Said::Pressed(name)) => {
                self.tab = NAMES.iter().find(|(_, own)| *own == name).map_or(self.tab, |(tab, _)| *tab);
                self.hover_card(None);
            }
            (WAY, Said::Own(Action::Selected(at))) => {
                let folder = way_to(&self.project, &self.folder).get(at).map(|(path, _)| (*path).to_owned());
                if let Some(folder) = folder {
                    self.go_to(&folder);
                }
            }
            (SEARCH, Said::Typed(text)) => {
                self.search = text;
                self.asks.top(CARDS);
            }
            (SEARCH, Said::Entered) => self.asks.keyboard(CARDS),
            (KIND, Said::Pressed(_)) => self.asks.menu(KIND, 0),
            (SIZE, Said::Slid(size)) => self.size = size,
            (CARDS, Said::Chose(at)) => self.choose(at),
            (CARDS, Said::Took(at, _)) => self.open(at),
            (CARDS, Said::Tool(at, _)) => {
                if let Some(model) = self.file_at(at) {
                    self.fold(model);
                }
            }
            (CARDS, Said::Pointed(at)) => self.hover_card(at.and_then(|at| self.file_at(at))),
            (CARDS, Said::Lifted(at)) => self.lifted = self.file_at(at),
            (CARDS, Said::DroppedOutside(at, keys)) => {
                if let Some(file) = self.lifted.take() {
                    self.wish(Wish::Drop { file, at, keys });
                }
            }
            (console::TOOLS, Said::Pressed(id)) if id == console::CLEAR => self.log.get_mut().clear(),
            (console::TOOLS, Said::Pressed(id)) => {
                if let Some((tone, _)) = console::KINDS.iter().find(|(_, name)| *name == id) {
                    self.log.get_mut().show_only(*tone);
                }
            }
            (console::LOG, Said::Own(Action::Custom(what))) if what == LogView::CLEAR => self.log.get_mut().clear(),
            (console::LOG, Said::Leads(link)) => self.follow(link),
            (map::TOOLS | map::MAP, said) => {
                if let Some(part) = map::wish(&said) {
                    self.wish(Wish::Load(part));
                }
            }
            (anim_editor::TOOLS, Said::Pressed(id)) => self.press_tool(&id, ctx),
            (anim_editor::GRID | anim_editor::RUN, Said::Details(DetailsEvent::Number(name, value))) => self.anim.set(&name, value),
            (anim_editor::SHEET, Said::Own(Action::Selected(cell))) => self.anim.begin_at(cell),
            (anim_editor::SHEET, Said::Own(Action::Command(cell))) => self.anim.end_at(cell as usize),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn sized(&mut self, size: Vec2) -> bool {
        let is_narrow = size.x < NARROW;
        std::mem::replace(&mut self.is_narrow, is_narrow) != is_narrow
    }

    fn carries(&self, _list: &'static str, line: usize) -> Option<String> {
        Some(self.rows[self.file_at(line)?].short.to_string())
    }

    fn key(&mut self, spot: Spot, key: Key, _mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        let Spot::List(list) = spot else { return false };
        if self.tab != Tab::Markers || !matches!(key, Key::F2 | Key::Delete) {
            return false;
        }
        let press = self.marks.key(list, key, &mut self.asks);
        self.wish_marks(press);
        true
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        if self.tab == Tab::Markers { self.marks.tip(list, line) } else { None }
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Pick> {
        if self.tab == Tab::Markers {
            return self.marks.menu(part, at);
        }
        let mut menu = MenuEntries::new();
        if part == KIND {
            for (category, name) in Category::ALL {
                let count = self.count_of(category);
                if count > 0 || category == Category::All || category == self.category {
                    let entry = menu.add(name, Pick::Kind(category));
                    (entry.checked, entry.end) = (category == self.category, count.to_string());
                }
            }
            menu.add_separator();
            menu.add("Include Subfolders", Pick::Deep).checked = self.is_deep;
        } else if self.tab == Tab::Assets && part == CARDS
            && let Some(path) = at.and_then(|at| self.file_at(at)).and_then(|file| self.files.get(file))
            && Category::path(path) == Some(Category::Materials)
        {
            menu.add("Open as Text", Pick::OpenMaterialSource(path.clone()));
        }
        menu
    }

    fn picked(&mut self, pick: Pick, _ctx: &mut EventCtx) {
        match pick {
            Pick::Kind(category) => self.category = category,
            Pick::Deep => self.is_deep = !self.is_deep,
            Pick::OpenMaterialSource(path) => return self.wish(Wish::OpenAt(path, None)),
            Pick::Mark(pick) => {
                let press = self.marks.picked(pick, &mut self.asks);
                return self.wish_marks(press);
            }
        }
        self.asks.top(CARDS);
    }

    fn passed(&mut self, ctx: &mut EventCtx, dt: f32) -> bool {
        let (is_sorted, more_clips) = self.poll_clips();
        let (is_drawn, more_models) = self.poll_models();
        if more_clips || more_models {
            ctx.redraw_after(LOADING);
        }
        match self.tab {
            Tab::Assets => self.cards_passed(ctx, dt) | is_sorted | is_drawn,
            Tab::Animation => {
                let sprite = self.sprite().map(Path::to_owned);
                self.anim.follow(sprite.as_deref(), ctx)
            }
            Tab::Console | Tab::Map => self.is_told.take(),
            Tab::Profiler => self.is_told.take() | self.times.get_mut().is_other(dt),
            Tab::Markers => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_core::Rect;
    use horizon_graphics::Font;
    use horizon_ui::lists::Taken;

    use super::*;

    /// A dock with these files, which hears what somebody did.
    fn with_files(files: &[&str]) -> impl FnMut(&'static str, Said) -> AssetsDock {
        let files: Vec<_> = files.iter().map(|file| Path::new("game").join(file)).collect();
        move |part, said| {
            let mut dock = AssetsDock::default();
            dock.set_files(Some(Path::new("game")), files.clone());
            let area = Rect::new(0.0, 0.0, 800.0, 200.0);
            dock.heard(part, said, &mut EventCtx::new(area, area, true, true, false, true, Font::default()));
            dock
        }
    }

    #[test]
    fn a_double_click_opens_a_folder_an_image_or_whatever_the_workspace_knows() {
        let mut hears = with_files(&["art/cat.png", "dog.png", "Main.scene.hor"]);
        assert_eq!(hears(CARDS, Said::Took(0, Taken::Twice)).folder, "art");
        let image = hears(CARDS, Said::Took(1, Taken::Twice));
        assert!(image.tab == Tab::Animation && image.wishes.is_empty());
        let scene = hears(CARDS, Said::Took(2, Taken::Twice));
        assert_eq!(scene.wishes, [Wish::Open(Path::new("game").join("Main.scene.hor"))]);
    }

    #[test]
    fn a_link_of_the_console_counts_lines_as_the_editor_does() {
        let link = |file: Option<&str>, line, column| {
            Said::Leads(TerminalLink { target: String::new(), from: 0, to: 1, file: file.map(str::to_owned), line, column })
        };
        let mut hears = with_files(&[]);
        assert_eq!(hears(console::LOG, link(Some("a.hor"), 12, 5)).wishes, [Wish::OpenAt("a.hor".into(), Some((11, 4)))]);
        assert_eq!(hears(console::LOG, link(Some("a.hor"), 12, 0)).wishes, [Wish::OpenAt("a.hor".into(), Some((11, 0)))]);
        assert_eq!(hears(console::LOG, link(Some("a.hor"), 0, 0)).wishes, [Wish::OpenAt("a.hor".into(), None)]);
        assert!(hears(console::LOG, link(None, 0, 0)).wishes.is_empty(), "nothing on the web is opened from there");
    }

    #[test]
    fn the_way_to_a_folder_begins_at_the_project() {
        assert_eq!(way_to("places", ""), [("", "places")]);
        let way = [("", "places"), ("models", "models"), ("models/fern", "fern")];
        assert_eq!(way_to("places", "models/fern"), way);
    }
}
