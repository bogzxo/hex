//! The menu bar of the window: which menus are on it, what they say now, and what a row that was picked does.

use horizon_ui::commands::MenuModel;
use horizon_ui::menus::{MenuBar, MenuEntries};
use horizon_ui::{Action, Ui, WidgetId};

use super::row::{KeysOf, Row, entries_of, run};
use super::state::{MenuState, Workspace};
use super::{IN_CODE, NO_FILE, agents, documents, edit, file, git, go, run as running, view};
use crate::bridge::AppAction;
use crate::palette::{CommandSource, PaletteCommand};

/// What decides which titles there are. It changes seldom, and only then the bar is filled while it is closed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Titles {
    pub has_layout: bool,
    pub has_notebook: bool,
}

/// The bar at the top of the window. What its rows say depends on a lot, so they are filled again when a menu opens, in the frame
/// in which it does.
#[derive(Debug, Default)]
pub struct MainMenu {
    bar: Option<WidgetId>,
    /// What each row does, by its number less one.
    does: Vec<AppAction>,
    titles: Titles,
    was_open: bool,
}

impl MainMenu {
    #[must_use]
    pub const fn widget_id(&self) -> Option<WidgetId> {
        self.bar
    }

    /// Puts the bar into `ui`, with nothing on it yet.
    pub fn mount(&mut self, ui: &mut Ui) -> WidgetId {
        *self.bar.get_or_insert_with(|| ui.add(MenuBar::new().with_transparent_background(true)))
    }

    /// Whether the bar wants to be [filled](Self::fill): a menu has just opened, or it has other titles now.
    pub fn wants_rows(&mut self, ui: &Ui, titles: Titles) -> bool {
        let is_open = self.is_open(ui);
        let was_open = std::mem::replace(&mut self.was_open, is_open);
        let had = std::mem::replace(&mut self.titles, titles);
        (is_open && !was_open) || had != titles || self.does.is_empty()
    }

    /// Writes the rows anew.
    pub fn fill(&mut self, ui: &mut Ui, state: &MenuState, keys_of: KeysOf<'_, AppAction>) {
        let menus = menus_of(state);
        let mut all = MenuEntries::new();
        let titles: Vec<_> = menus.iter().map(|(title, _)| *title).collect();
        for (title, rows) in menus {
            all.add_menu(title, entries_of(rows, keys_of));
        }
        let (model, does) = all.into_parts();
        self.does = does;
        let menu = |(title, item): (&str, horizon_ui::commands::MenuItemModel)| MenuModel {
            title: title.to_owned(),
            ..item.submenu.unwrap_or_default()
        };
        if let Some(bar) = self.bar.and_then(|id| ui.get_mut::<MenuBar>(id)) {
            bar.set_menus(titles.into_iter().zip(model.items).map(menu).collect());
        }
    }

    #[must_use]
    pub fn is_open(&self, ui: &Ui) -> bool {
        self.bar.and_then(|id| ui.get::<MenuBar>(id)).is_some_and(MenuBar::is_open)
    }

    /// Puts away the menu that is open.
    pub fn close(&self, ui: &mut Ui) {
        if self.is_open(ui)
            && let Some(bar) = self.bar.and_then(|id| ui.get_mut::<MenuBar>(id))
        {
            bar.close();
        }
    }

    /// What was picked, if `action` is one of the bar.
    #[must_use]
    pub fn picked(&self, widget: WidgetId, action: &Action) -> Option<AppAction> {
        match action {
            Action::Command(number) if self.bar == Some(widget) => self.does.get(usize::try_from(*number).ok()?.checked_sub(1)?).cloned(),
            _ => None,
        }
    }
}

/// The menus of the window from the left. They are the same in every workspace, so nobody has to look for one. What a row is about
/// may not be there, and then it says so.
pub(super) fn menus_of(state: &MenuState) -> Vec<(&'static str, Vec<Row>)> {
    let mut menus = vec![("File", file::rows(state)), ("Edit", edit::rows(state))];
    if state.has_layout {
        menus.push(("Layout", documents::layout()));
    }
    if state.has_notebook {
        menus.push(("Notebook", documents::notebook()));
    }
    menus.extend([
        ("View", view::rows(state)),
        ("Go", go::rows(state)),
        ("Run", running::rows(state)),
        ("Test", running::tests(state)),
        ("Terminal", running::terminal(state)),
        ("Git", git::rows(state)),
        ("Agents", agents::rows(state)),
        ("Help", agents::help()),
    ]);
    if state.scene.is_some() || state.workspace == Workspace::Terminal {
        menus.iter_mut().flat_map(|(_, rows)| rows).for_each(|row| row.say_instead(NO_FILE, IN_CODE));
    }
    menus
}

/// What stands on the bar.
#[must_use]
pub fn titles_of(state: &MenuState) -> Vec<&'static str> {
    menus_of(state).into_iter().map(|(title, _)| title).collect()
}

/// What has no row in a menu but stays a command. The palette is where it is.
pub(super) fn aside() -> Vec<(&'static str, Vec<Row>)> {
    let samples = crate::hidl_project::samples::BUNDLED_SAMPLES;
    let mut file = vec![super::row::does("Refresh Explorer", AppAction::RefreshWorkspace)];
    file.extend(samples.iter().map(|sample| run(format!("Open Sample Project {}", sample.title), sample.command_id)));
    vec![
        ("File", file),
        ("View", vec![run("Toggle Compact Title Bar", "view.toggle_compact_title_bar")]),
        ("Run", vec![run("Copy Call Stack", "debug.copy_call_stack"), run("HIDL Build Center...", "hidl.build_center")]),
        ("Git", vec![super::row::does("Refresh Source Control", AppAction::RefreshVcs)]),
    ]
}

/// What the menus offer, for the command palette, in their order. The palette is where people look first for something that they
/// have seen in a menu, so it also has the rows that aren't there at the moment.
#[must_use]
pub fn palette_commands(state: &MenuState, keys_of: KeysOf<'_, AppAction>) -> Vec<PaletteCommand> {
    let mut found = Vec::new();
    for (menu, rows) in menus_of(state).into_iter().chain(aside()) {
        for row in &rows {
            row.each(true, &mut |row, action, is_on| {
                if row.is_only_here {
                    return;
                }
                let label = row.name.unwrap_or(&row.label);
                let id = match action {
                    AppAction::RunCommand(id) => id.clone(),
                    _ => format!("menu:{menu}:{label}"),
                };
                let keys = keys_of(action).unwrap_or_default();
                let mut command = PaletteCommand::new(id, label, action.clone()).with_category(menu).with_shortcut(keys);
                (command.source, command.enabled) = (CommandSource::Menu, is_on);
                found.push(command);
            });
        }
    }
    found
}
