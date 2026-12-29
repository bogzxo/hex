//! The bar over the designer, its menus, and the line at its foot.

use horizon_ui::controls::Tool;
use horizon_ui::look::Icon;
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;
use horizon_ui::view::Side;

use super::arranging::Backdrop;
use super::{BAR, Designer, DesignerAction, catalog, values};
use crate::designer::arrange::{Align, SCREEN_PRESETS, Spread};
use crate::designer::session::Trust;

pub(super) const ADD: &str = "add";
pub(super) const RENAME: &str = "rename";
pub(super) const CANCEL: &str = "cancel";
const TREE_SIDE: &str = "hierarchy";
const PAGE_SIDE: &str = "inspector";
const UNDO: &str = "undo";
const REDO: &str = "redo";
const COPY: &str = "duplicate";
const DELETE: &str = "delete";
const SCREEN: &str = "screen";
const GROUND: &str = "ground";
const GRID: &str = "grid";
const SNAP: &str = "snap";
const MORE: &str = "more";
const FAULT: &str = "fault";
const TRUST: &str = "trust";

pub(super) const ALIGN: [Align; 6] = [Align::Left, Align::CenterAcross, Align::Right, Align::Top, Align::CenterDown, Align::Bottom];
pub(super) const SPREAD: [Spread; 2] = [Spread::Across, Spread::Down];

/// Kinds that are added most, before all the others.
const USUAL: [&str; 6] = ["stack", "panel", "label", "button", "image", "progress_bar"];

/// What an entry of a menu does.
#[derive(Clone, Copy, Debug)]
pub enum Pick {
    Add(&'static str),
    /// Preview screen size, or the one it is made for.
    Screen(Option<(f32, f32)>),
    Ground(Backdrop),
    Do(Command),
    Align(Align),
    Spread(Spread),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    Rename,
    Forward,
    Backward,
    Front,
    Back,
    GroupStack,
    GroupPanel,
    Lock,
    Hide,
    ShowSource,
    Grid,
    Snap,
    ZoomIn,
    ZoomOut,
    Fit,
    Contrast,
    Bindings,
    ScreenCheck,
    RenameKey,
    Trust,
    TextOnly,
    NextGround,
    SelectAll,
    SelectNone,
    ShowAll,
    UnlockAll,
}

/// A size as it is written everywhere in the designer, `1600 × 900`.
pub(super) fn size_text((width, height): (f32, f32)) -> String {
    format!("{} \u{d7} {}", values::write_number(width.into()), values::write_number(height.into()))
}

fn put(entries: &mut MenuEntries<Pick>, label: &str, keys: &str, command: Command) {
    entries.add(label, Pick::Do(command)).shortcut = keys.to_owned();
}

fn button(id: &str, icon: &str, tip: &str) -> Tool {
    Tool::new(id, "").with_icon(Icon::named(icon)).with_tip(tip)
}

impl Designer {
    pub(super) fn bar(&self) -> Vec<Tool> {
        let (chosen, can_undo) = (self.session.selection(), self.session.can_undo());
        let undo = self.session.undo_label().map_or_else(|| "Undo, Ctrl+Z".to_owned(), |label| format!("Undo {label}, Ctrl+Z"));
        let mut tools = Vec::new();
        if self.is_narrow {
            let tip = "Show Hierarchy";
            tools.push(button(TREE_SIDE, "layout_sidebar_left", tip).chosen(self.open == Some(Side::Left)));
        }
        let add = Tool::opens(ADD, "Add").with_icon(Some(Icon::ADD));
        let add = if self.is_narrow { add.apart() } else { add };
        tools.push(if self.is_broken() { add.off_because("Unavailable until the syntax error is fixed") } else { add });
        tools.push(button(UNDO, "discard", &undo).apart().off(!can_undo));
        tools.push(button(REDO, "redo", "Redo, Ctrl+Y").off(!self.session.can_redo()));
        if !self.is_narrow {
            let name = match chosen {
                [] => "the selected component".to_owned(),
                [one] => one.clone(),
                many => format!("{} components", many.len()),
            };
            tools.push(button(COPY, "copy", &format!("Duplicate {name}, Ctrl+D")).apart().off(chosen.is_empty()));
            tools.push(button(DELETE, "trash", &format!("Delete {name}, Delete")).off(chosen.is_empty()));
        }
        let made_for = self.shown.borrow().made_for;
        let screen = size_text(self.screen_of(made_for));
        tools.push(Tool::opens(SCREEN, screen).with_tip("Preview screen size").at_end());
        if !self.is_narrow {
            tools.push(Tool::opens(GROUND, self.backdrop.title()).with_tip("Canvas background"));
            tools.push(button(GRID, "table", "Snap to grid (8 px)").apart().chosen(self.grid.is_some()));
            tools.push(button(SNAP, "snap", "Smart guides").chosen(self.smart_guides));
        }
        tools.push(button(MORE, "ellipsis", "More actions"));
        if self.is_narrow {
            let tip = "Show Inspector";
            tools.push(button(PAGE_SIDE, "layout_sidebar_right", tip).apart().chosen(self.open == Some(Side::Right)));
        }
        tools
    }

    /// A button of the bar or of the foot was pressed.
    pub(super) fn press(&mut self, id: &str) {
        match id {
            ADD | SCREEN | GROUND | MORE => self.open_menu_of(id),
            TREE_SIDE => self.open = if self.open == Some(Side::Left) { None } else { Some(Side::Left) },
            PAGE_SIDE => self.open = if self.open == Some(Side::Right) { None } else { Some(Side::Right) },
            UNDO => {
                self.undo();
            }
            REDO => {
                self.redo();
            }
            COPY => self.duplicate_selection(),
            DELETE => self.delete_selection(),
            GRID => self.toggle_grid(),
            SNAP => self.toggle_smart_guides(),
            FAULT => self.show_fault(),
            TRUST => self.draw_as_the_program(),
            _ => {}
        }
    }

    pub(super) fn open_menu_of(&mut self, id: &str) {
        if let Some(at) = self.bar().iter().position(|tool| tool.id == id) {
            self.asks.menu(BAR, at);
        }
    }

    pub(super) fn menu_of(&self, id: &str) -> MenuEntries<Pick> {
        match id {
            ADD => Self::menu_of_kinds(),
            SCREEN => self.menu_of_screens(),
            GROUND => self.menu_of_grounds(),
            MORE => self.menu_of_the_rest(),
            _ => MenuEntries::new(),
        }
    }

    fn menu_of_kinds() -> MenuEntries<Pick> {
        let kinds = |kinds: &[&'static str]| {
            let mut entries = MenuEntries::new();
            for kind in kinds {
                entries.add(*kind, Pick::Add(kind));
            }
            entries
        };
        let mut entries = kinds(&USUAL);
        entries.add_separator();
        for (title, of) in catalog::PALETTE_GROUPS {
            entries.add_menu(*title, kinds(of));
        }
        entries
    }

    fn menu_of_screens(&self) -> MenuEntries<Pick> {
        let mut entries = MenuEntries::new();
        let made_for = self.shown.borrow().made_for;
        let chosen = self.session.screen();
        let own = made_for.map_or_else(|| "Default".to_owned(), |design| format!("Target: {}", size_text(design.size.into())));
        entries.add(own, Pick::Screen(None)).checked = chosen.is_none();
        entries.add_separator();
        for (name, size) in SCREEN_PRESETS {
            entries.add(*name, Pick::Screen(Some(*size))).checked = chosen == Some(*size);
        }
        entries
    }

    fn menu_of_grounds(&self) -> MenuEntries<Pick> {
        let mut entries = MenuEntries::new();
        for ground in Backdrop::ALL {
            entries.add(ground.title(), Pick::Ground(ground)).checked = ground == self.backdrop;
        }
        entries
    }

    /// What the bar has no button for, and in a narrow view what it has no room for.
    fn menu_of_the_rest(&self) -> MenuEntries<Pick> {
        let mut entries = MenuEntries::new();
        if self.is_narrow {
            let has_one = !self.session.selection().is_empty();
            for (label, keys, command) in [("Duplicate", "Ctrl+D", Command::Duplicate), ("Delete", "Delete", Command::Delete)] {
                let entry = entries.add(label, Pick::Do(command));
                (entry.shortcut, entry.enabled) = (keys.to_owned(), has_one);
            }
            entries.add_separator();
            entries.add_menu("Background", self.menu_of_grounds());
            entries.add("Snap to Grid", Pick::Do(Command::Grid)).checked = self.grid.is_some();
            entries.add("Smart Guides", Pick::Do(Command::Snap)).checked = self.smart_guides;
            entries.add_separator();
        }
        put(&mut entries, "Zoom In", "", Command::ZoomIn);
        put(&mut entries, "Zoom Out", "", Command::ZoomOut);
        put(&mut entries, "Zoom to Fit", "", Command::Fit);
        entries.add_separator();
        entries.add_menu("Align", self.menu_of_lines());
        entries.add_separator();
        put(&mut entries, "Check All Screen Sizes", "", Command::ScreenCheck);
        put(&mut entries, "Check Text Contrast", "", Command::Contrast);
        put(&mut entries, "Check Bindings", "", Command::Bindings);
        put(&mut entries, "Rename Language Key...", "", Command::RenameKey);
        entries.add_separator();
        if self.runs() {
            put(&mut entries, "Static Preview", "", Command::TextOnly);
        } else {
            put(&mut entries, "Live Preview...", "", Command::Trust);
        }
        entries
    }

    fn menu_of_lines(&self) -> MenuEntries<Pick> {
        let count = self.session.selection().len();
        let mut entries = MenuEntries::new();
        for how in ALIGN {
            let entry = entries.add(how.title(), Pick::Align(how));
            if count < 2 {
                entry.off_because("select 2 or more");
            }
        }
        entries.add_separator();
        for how in SPREAD {
            let entry = entries.add(how.title(), Pick::Spread(how));
            if count < 3 {
                entry.off_because("select 3 or more");
            }
        }
        entries
    }

    /// What can be done with the selected components, on the canvas and in the Hierarchy.
    pub(super) fn menu_of_parts(&self) -> MenuEntries<Pick> {
        let mut entries = MenuEntries::new();
        let chosen = self.session.selection();
        if chosen.is_empty() {
            entries.add("Paste", Pick::Do(Command::Paste)).shortcut = "Ctrl+V".to_owned();
            entries.add_menu("Add", Self::menu_of_kinds());
            return entries;
        }
        put(&mut entries, "Cut", "Ctrl+X", Command::Cut);
        put(&mut entries, "Copy", "Ctrl+C", Command::Copy);
        put(&mut entries, "Paste", "Ctrl+V", Command::Paste);
        put(&mut entries, "Duplicate", "Ctrl+D", Command::Duplicate);
        entries.add_separator();
        if chosen.len() == 1 {
            put(&mut entries, "Rename", "F2", Command::Rename);
            put(&mut entries, "Show in Code", "", Command::ShowSource);
            entries.add_separator();
        }
        let mut order = MenuEntries::new();
        put(&mut order, "Bring Forward", "Ctrl+]", Command::Forward);
        put(&mut order, "Send Backward", "Ctrl+[", Command::Backward);
        put(&mut order, "Bring to Front", "Ctrl+Shift+]", Command::Front);
        put(&mut order, "Send to Back", "Ctrl+Shift+[", Command::Back);
        entries.add_menu("Order", order);
        if chosen.len() > 1 {
            entries.add_menu("Align", self.menu_of_lines());
        }
        put(&mut entries, "Group in Stack", "Ctrl+G", Command::GroupStack);
        put(&mut entries, "Group in Panel", "Ctrl+Shift+G", Command::GroupPanel);
        entries.add_separator();
        let all = |of: &std::collections::HashSet<String>| chosen.iter().all(|name| of.contains(name));
        put(&mut entries, if all(&self.hidden) { "Show on Canvas" } else { "Hide on Canvas" }, "", Command::Hide);
        put(&mut entries, if all(&self.locked) { "Unlock on Canvas" } else { "Lock on Canvas" }, "Ctrl+L", Command::Lock);
        entries.add_separator();
        let delete = entries.add("Delete", Pick::Do(Command::Delete));
        (delete.shortcut, delete.is_destructive) = ("Delete".to_owned(), true);
        entries
    }

    /// Does what an entry of a menu says, also for a command of the app.
    pub fn does(&mut self, pick: Pick) {
        match pick {
            Pick::Add(kind) => {
                let _ = self.add(kind);
            }
            Pick::Screen(size) => self.session.set_screen(size),
            Pick::Ground(ground) => self.backdrop = ground,
            Pick::Align(how) => self.align_selection(how),
            Pick::Spread(how) => self.distribute_selection(how),
            Pick::Do(command) => self.run(command),
        }
    }

    /// Has the engine draw the layout, once its folder is trusted.
    fn draw_as_the_program(&mut self) {
        if self.trust() == Trust::Trusted {
            self.is_text_only = false;
        } else {
            self.actions.push(DesignerAction::RequestTrust);
        }
    }

    fn run(&mut self, command: Command) {
        match command {
            Command::Cut => self.copy_out(true),
            Command::Copy => self.copy_out(false),
            Command::Paste => self.paste(None),
            Command::Duplicate => self.duplicate_selection(),
            Command::Delete => self.delete_selection(),
            Command::Rename => {
                self.begin_rename();
            }
            Command::Forward => self.reorder_selection(true, false),
            Command::Backward => self.reorder_selection(false, false),
            Command::Front => self.reorder_selection(true, true),
            Command::Back => self.reorder_selection(false, true),
            Command::GroupStack => self.group_selection("stack"),
            Command::GroupPanel => self.group_selection("panel"),
            Command::Lock => self.toggle_lock_selection(),
            Command::Hide => self.toggle_hide_selection(),
            Command::ShowSource => self.show_source(),
            Command::Grid => self.toggle_grid(),
            Command::Snap => self.toggle_smart_guides(),
            Command::ZoomIn => self.zoom_in(),
            Command::ZoomOut => self.zoom_out(),
            Command::Fit => self.zoom_fit(),
            Command::Contrast => self.check_contrast(),
            Command::Bindings => self.check_bindings(),
            Command::ScreenCheck => self.screen_check(),
            Command::RenameKey => self.begin_locale_rename(),
            Command::Trust => self.draw_as_the_program(),
            Command::TextOnly => self.is_text_only = true,
            Command::NextGround => self.cycle_backdrop(),
            Command::SelectAll => {
                let all = self.session.shape().parts.iter().map(|part| part.name.clone()).collect();
                self.choose(all);
            }
            Command::SelectNone => self.choose(Vec::new()),
            Command::ShowAll => self.hidden.clear(),
            Command::UnlockAll => self.locked.clear(),
        }
    }

    /// What the line at the foot says: an error first, then what happened last, and else what the canvas shows.
    pub(super) fn foot(&self) -> (String, Tone, Vec<Tool>) {
        if self.is_broken() && self.session.is_layout() {
            let says = format!("{} Editing is disabled until it is fixed.", self.fault_in_words());
            return (says, Tone::Danger, vec![Tool::new(FAULT, "Go to Line")]);
        }
        if let Some(notice) = self.notice() {
            let tone = if notice.is_error { Tone::Warning } else { Tone::Neutral };
            return (notice.text.clone(), tone, Vec::new());
        }
        let shown = self.shown.borrow();
        if !self.session.is_layout() {
            (String::new(), Tone::Neutral, Vec::new())
        } else if !self.runs() {
            let says = "Static preview. No code runs and images aren't loaded.";
            let button = if self.trust() == Trust::Trusted { "Live Preview" } else { "Trust Folder..." };
            (says.to_owned(), Tone::Neutral, vec![Tool::new(TRUST, button)])
        } else if let Some(why) = &shown.live_error {
            (format!("Static preview: the live preview failed to build. {why}"), Tone::Warning, Vec::new())
        } else if shown.has_samples {
            ("Live preview with @preview values".to_owned(), Tone::Neutral, Vec::new())
        } else {
            ("Live preview".to_owned(), Tone::Neutral, Vec::new())
        }
    }
}
