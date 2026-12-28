//! The merge of a file is a tab like any other: where it stands, its tools at the end of the row of tabs, and their menu.
//!
//! There is one merge editor and one tab for it. Another conflict takes its place, and what was decided about the one before is
//! kept as a draft.

use glam::vec2;
use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::WidgetId;
use horizon::ui::controls::Tool;
use horizon::ui::look::{Icon, Variant, height, space};
use horizon::ui::merge::MergeStanding;

use crate::app::HexApp;
use crate::editor::TabId;
use crate::menus::{MergeOptions, of_merge_options};
use crate::vcs::MergeConflictView;
use crate::words::counted;

/// What stands in the tab beside the name of the file.
const NOTE: &str = "merge";
/// The tool that opens the menu.
const OPTIONS: &str = "vcs.merge.options";

/// What stands at the end of the row of tabs during a merge. A narrow row has only room for the most important ones.
fn tools(standing: MergeStanding, shows_base: bool, is_narrow: bool) -> Vec<Tool> {
    let MergeStanding { at, needed, all, open } = standing;
    let step = |id: &str, icon, tip: &str| Tool::new(id, "").with_icon(Some(icon)).with_tip(tip).off_because(if all == 0 { "There are no conflicts" } else { "" });
    let mut tools = vec![
        step("vcs.merge.prev", Icon::ARROW_UP, "Previous conflict (Shift+Alt+F5)"),
        step("vcs.merge.next", Icon::ARROW_DOWN, "Next conflict (Alt+F5)"),
    ];
    if !is_narrow {
        let said = match at {
            Some(at) => format!("conflict {at} of {needed}"),
            None if all == 0 => "no conflicts".to_owned(),
            None => "merged by itself".to_owned(),
        };
        tools.insert(0, Tool::words(said));
        let base = Tool::new("vcs.merge.base", "Show Base").with_variant(Variant::Secondary).chosen(shows_base);
        tools.push(base.with_tip("What both sides began with, in their place"));
    }
    let why_not = if open == 0 { String::new() } else { format!("{} left to decide", counted(open, "conflict")) };
    let save = Tool::new("vcs.merge.save", "Complete Merge").with_variant(Variant::Primary);
    tools.push(save.with_tip("Save the result and stage it (Ctrl+S)").off_because(why_not));
    tools.push(Tool::new(OPTIONS, "").with_icon(Some(Icon::MORE)).with_tip("More about this merge"));
    tools
}

impl HexApp {
    /// Whether the tab in front is the one with the merge.
    pub(in crate::app) fn vcs_merge_visible(&self) -> bool {
        self.extensions_state.active_view_widget.is_none()
            && self.editor.active_tab().is_some_and(|tab| self.vcs_merge_is_of(tab.id()))
    }

    /// Whether `tab` is the one with the merge.
    pub(in crate::app) fn vcs_merge_is_of(&self, tab: TabId) -> bool {
        self.vcs_state.merge_tab == Some(tab)
    }

    /// The merge editor, when `tab` is its tab.
    pub(in crate::app) fn vcs_merge_widget(&self, tab: TabId) -> Option<WidgetId> {
        self.vcs_state.merge_widget.filter(|_| self.vcs_merge_is_of(tab))
    }

    /// The merge editor for the keyboard, once it stands in its place.
    pub(in crate::app) fn vcs_merge_focus_target(&mut self) -> Option<WidgetId> {
        self.vcs_merge_tick();
        self.vcs_state.merge_widget.filter(|_| self.vcs_merge_visible())
    }

    /// Looks at the merge editor without waking the window.
    pub(in crate::app) fn vcs_look_at_merge<R>(&self, look: impl FnOnce(&MergeConflictView) -> R) -> Option<R> {
        let id = self.vcs_state.merge_widget?;
        self.read_center_ui(|ui| ui.get::<MergeConflictView>(id).map(look)).flatten()
    }

    /// Opens a tab for the merge of the file `name`, in place of that of another merge.
    pub(super) fn vcs_open_merge_tab(&mut self, name: String) {
        self.vcs_drop_merge_tab();
        let tab = self.with_editor(|ed| ed.open_stand_in(name, NOTE));
        self.vcs_state.merge_tab = Some(tab);
        self.vcs_merge_tab_changed();
    }

    /// Brings the tab of the merge to the front, where it is.
    pub(super) fn vcs_select_merge_tab(&mut self) {
        if let Some(tab) = self.vcs_state.merge_tab {
            self.with_editor(|ed| ed.select_tab_id(tab));
            self.vcs_merge_tab_changed();
        }
    }

    /// Closes the tab, if it is there.
    pub(super) fn vcs_drop_merge_tab(&mut self) {
        let Some(tab) = self.vcs_state.merge_tab.take() else { return };
        if let Some((index, _)) = self.editor.tab_by_id(tab) {
            self.with_editor(|ed| ed.close_tab_force(index));
            self.vcs_merge_tab_changed();
        }
        if let Some(id) = self.vcs_state.merge_widget {
            self.with_center_ui(|ui| ui.set_visible(id, false));
        }
    }

    fn vcs_merge_tab_changed(&mut self) {
        if self.extensions_state.active_view_widget.is_some() {
            self.close_extension_view();
        }
        self.sync_editor_visibility();
        self.mount_active_editor();
        if !self.editor.is_empty() {
            self.focus_editor_slot();
        }
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }

    /// Per frame: puts the merge editor where the text of its tab would be, and closes it with the tab.
    pub(in crate::app) fn vcs_merge_tick(&mut self) {
        let Some((tab, widget)) = self.vcs_state.merge_tab.zip(self.vcs_state.merge_widget) else { return };
        if self.editor.tab_by_id(tab).is_none() {
            self.vcs_state.merge_tab = None;
            self.vcs_close_merge();
            return;
        }
        let is_covered = self.extensions_state.active_view_widget.is_some();
        let group = [0, 1].into_iter().find(|group| !is_covered && self.editor.shown_in_group(*group) == Some(tab));
        let place = group.map(|group| self.documents_text_place(group)).filter(|place| place.width > 1.0 && place.height > 1.0);
        let is_seen = self.read_center_ui(|ui| ui.is_visible(widget));
        let was = self.vcs_state.merge_place;
        if is_seen == Some(place.is_some()) && (place.is_none() || place == was) {
            return;
        }
        self.with_center_ui(|ui| {
            ui.set_visible(widget, place.is_some());
            if let Some(place) = place {
                ui.set_style(widget, Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    position: place.min(),
                    size: place.size(),
                    fill: Fill::None,
                    ..Style::default()
                });
            }
        });
        self.vcs_state.merge_place = place.or(was);
    }

    /// Tells Source Control how far the merge in the tab is, for the file in its list.
    pub(super) fn vcs_tell_merge_standing(&mut self) {
        let standing = self.vcs_look_at_merge(|view| view.has_texts().then(|| view.standing())).flatten();
        let open = self.vcs_state.merge_path.clone().zip(standing).map(|(path, standing)| (path, standing.open, standing.all));
        self.vcs.borrow_mut().set_open_merge(open);
    }

    /// The tools for the row of tabs while the merge is in front, none for a file without lines.
    pub(in crate::app) fn vcs_merge_tools(&self, is_narrow: bool) -> Vec<Tool> {
        let shown = self.vcs_look_at_merge(|view| view.has_texts().then(|| (view.standing(), view.shows_base())));
        shown.flatten().map(|(standing, base)| tools(standing, base, is_narrow)).unwrap_or_default()
    }

    /// Opens the menu, if `id` is its tool.
    pub(in crate::app) fn vcs_use_merge_tool(&mut self, id: &str) -> bool {
        if id != OPTIONS {
            return false;
        }
        let is_narrow = self.chrome_compare_is_narrow();
        let options = self.vcs_look_at_merge(|view| {
            let [mine, theirs, _] = view.sides();
            Some(MergeOptions {
                sides: [mine.name.clone(), theirs.name.clone()],
                open: view.standing().open,
                shows_base: view.shows_base(),
                is_narrow,
                has_changes: view.has_unsaved_changes(),
                file: view.session()?.path.clone(),
            })
        });
        if let Some(options) = options.flatten() {
            let menu = of_merge_options(&options, &self.shell_menu_keys());
            let place = self.chrome_compare_tools_place();
            self.shell_open_menu_at(vec2(place.right() - height::BUTTON, place.bottom() + space::TIGHT), menu);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_say_how_far_the_merge_is() {
        let said = |standing: MergeStanding, is_narrow: bool| {
            let tools = tools(standing, false, is_narrow);
            tools.iter().map(|tool| tool.text.clone()).filter(|text| !text.is_empty()).collect::<Vec<_>>()
        };
        let standing = |at, needed, all, open| MergeStanding { at, needed, all, open };
        assert_eq!(said(standing(Some(2), 3, 4, 1), false), ["conflict 2 of 3", "Show Base", "Complete Merge"]);
        assert_eq!(said(standing(None, 3, 4, 1), false)[0], "merged by itself");
        assert_eq!(said(standing(None, 0, 0, 0), false)[0], "no conflicts");
        assert_eq!(said(standing(Some(2), 3, 4, 1), true), ["Complete Merge"]);
        // It can only be completed once everything is decided.
        let is_off = |open: usize| tools(standing(Some(1), 1, 1, open), false, false).iter().any(|tool| tool.id == "vcs.merge.save" && tool.is_off);
        assert_eq!((is_off(1), is_off(0)), (true, false));
    }
}
