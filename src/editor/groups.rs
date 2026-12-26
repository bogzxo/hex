//! The two groups of the split editor. Each has tabs of its own, in the order of the one list of open files, and shows
//! one of them. A file can be in both, then each group has a tab for it, and closing one of the two closes nothing else.
//!
//! The first group is the left or the upper one. The active tab is the one that the group with the keyboard shows, and
//! `split_secondary` is the one that the other group shows.

use std::path::Path;

use horizon_ui::editor::CodeEditor;

use super::{Editor, EditorTab, TabId, Twin};

/// Where somebody lets go of a tab over the editors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabPlace {
    /// Among the tabs of a group, or on its text.
    Group(usize),
    /// Beside the one editor there is, or above or below it. The group is the one the tab goes into.
    NewGroup { group: usize, stacked: bool },
}

/// Where the next tab comes to the front.
#[derive(Clone, Copy, Debug)]
pub(super) enum Aim {
    Group(usize),
    /// In a second group, which begins with it. A file that was open before stays in the first group too.
    NewGroup { was_open: bool },
}

impl Editor {
    /// The group that has the keyboard, 0 or 1.
    #[must_use]
    pub fn group_in_use(&self) -> usize {
        usize::from(!self.active_pane_is_left())
    }

    /// The places in the list of open files that the tabs of a group have. Without a split all are in the first.
    #[must_use]
    pub fn tabs_of_group(&self, group: usize) -> Vec<usize> {
        let is_split = self.is_split();
        let is_in = |tab: &EditorTab| if is_split { tab.groups[group] } else { group == 0 };
        self.tabs.iter().enumerate().filter(|(_, tab)| is_in(tab)).map(|(place, _)| place).collect()
    }

    /// The tab that a group shows.
    #[must_use]
    pub fn shown_in_group(&self, group: usize) -> Option<TabId> {
        let (front, beside) = self.split_tabs();
        if group == self.group_in_use() { front } else { beside }
    }

    /// The next tab that comes to the front does so in this group.
    pub fn aim_at_group(&mut self, group: usize) {
        self.aim = Some(Aim::Group(group)).filter(|_| self.is_split());
    }

    /// `path`, which is opened next, comes to the front beside the file in use, in the other group or in a new one.
    pub fn aim_beside(&mut self, path: &Path) {
        self.aim = Some(if self.is_split() {
            Aim::Group(1 - self.group_in_use())
        } else {
            Aim::NewGroup { was_open: self.index_to_open(path).is_some() }
        });
    }

    /// Nothing was opened after all.
    pub fn forget_aim(&mut self) {
        self.aim = None;
    }

    /// The second group begins with `now`, on the right of the one that shows `before`.
    fn begin_second_group(&mut self, before: Option<TabId>, now: TabId, was_open: bool) {
        // Without another file there is nothing to be beside of.
        let Some(before) = before.filter(|id| self.tab_by_id(*id).is_some()) else { return };
        self.split_stacked = false;
        if before == now {
            self.split_with_itself();
            return;
        }
        self.begin_groups(0);
        if let Some(tab) = self.tab_by_id_mut(now) {
            tab.groups = [was_open, true];
        }
        self.split_enabled = true;
        self.split_active_left = false;
        self.split_focused_secondary = false;
        self.split_secondary = Some(before);
    }

    fn is_in(&self, id: TabId, group: usize) -> bool {
        self.tab_by_id(id).is_some_and(|(_, tab)| tab.groups[group])
    }

    fn put_into(&mut self, id: TabId, group: usize) {
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.groups[group] = true;
        }
    }

    /// The tab of a group that was in front last, or its last one.
    fn latest_in(&self, group: usize) -> Option<TabId> {
        let used = self.used.iter().copied().find(|id| self.is_in(*id, group));
        used.or_else(|| self.tabs.iter().rev().find(|tab| tab.groups[group]).map(|tab| tab.id))
    }

    /// Every open file goes into `group`, which is the only one yet.
    pub(super) fn begin_groups(&mut self, group: usize) {
        for tab in &mut self.tabs {
            tab.groups = [group == 0, group == 1];
        }
    }

    /// A tab without a group, such as one that was opened behind the others, goes into the one with the keyboard.
    pub(super) fn adopt_tabs(&mut self) {
        let group = self.group_in_use();
        for tab in self.tabs.iter_mut().filter(|tab| tab.groups == [false; 2]) {
            tab.groups[group] = true;
        }
    }

    pub(super) fn sync_split_after_select(&mut self, before: Option<TabId>, now: TabId) {
        let aim = match self.aim.take() {
            Some(Aim::NewGroup { was_open }) if !self.split_enabled => {
                self.begin_second_group(before, now, was_open);
                return;
            }
            Some(Aim::Group(group)) => Some(group),
            _ => None,
        };
        if !self.split_enabled {
            return;
        }
        self.adopt_tabs();
        let here = self.group_in_use();
        // A file that only the other group has is shown there.
        let group = aim.unwrap_or(if self.is_in(now, here) { here } else { 1 - here });
        self.put_into(now, group);
        if group != here {
            self.split_active_left = group == 0;
            self.split_secondary = before.filter(|id| self.is_in(*id, here)).or_else(|| self.latest_in(here));
        }
        self.pair_up();
    }

    /// Both groups show the same file now, or they no longer do.
    pub(super) fn pair_up(&mut self) {
        let front = self.active_tab().map(EditorTab::id);
        if self.split_secondary.is_none() {
            self.unsplit();
        } else if self.split_secondary != front {
            self.twin = None;
        } else if self.twin.is_none() {
            self.twin = self.active_tab().filter(|tab| tab.can_split()).map(Twin::of);
        }
    }

    /// After tabs were closed: each group shows one of its own, and one without any goes away.
    pub(super) fn sync_split_after_close(&mut self) {
        if !self.split_enabled {
            return;
        }
        let here = usize::from(!self.split_active_left);
        let front = self.active_tab().map(EditorTab::id).filter(|id| self.is_in(*id, here));
        let front = front.or_else(|| self.latest_in(here));
        let beside = self.split_secondary.filter(|id| self.is_in(*id, 1 - here)).or_else(|| self.latest_in(1 - here));
        if let Some(id) = front.or(beside) {
            self.active = self.tabs.iter().position(|tab| tab.id == id);
        }
        if front.is_none() || beside.is_none() {
            self.unsplit();
        } else {
            self.split_secondary = beside;
            self.pair_up();
        }
    }

    /// Takes a tab out of one group when the other has it too, which closes no file. Whether it was so.
    pub fn leave_group(&mut self, id: TabId, group: usize) -> bool {
        if !self.is_split() || !(self.is_in(id, 0) && self.is_in(id, 1)) {
            return false;
        }
        let is_shown = self.shown_in_group(group) == Some(id);
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.groups[group] = false;
        }
        if is_shown {
            // The editor with the text goes where the file still is.
            self.twin = None;
            if group == self.group_in_use() {
                self.active = self.latest_in(group).and_then(|id| self.tabs.iter().position(|tab| tab.id == id));
            } else {
                self.split_secondary = None;
            }
            self.sync_split_after_close();
            self.note_used();
        }
        true
    }

    /// Puts a tab into another group, where it comes to the front. The first tab that goes there makes the group.
    pub fn move_to_group(&mut self, id: TabId, place: TabPlace) -> bool {
        let Some((index, tab)) = self.tab_by_id(id) else { return false };
        let group = match place {
            TabPlace::Group(group) if self.is_split() => group,
            TabPlace::Group(_) => return false,
            // There is nothing else to stay in the first group, so the file is shown twice.
            TabPlace::NewGroup { group, stacked } if self.tabs.len() == 1 => {
                if !tab.can_split() || !self.split_with_itself() {
                    return false;
                }
                self.split_active_left = group == 0;
                self.split_stacked = stacked;
                return true;
            }
            TabPlace::NewGroup { group, stacked } => {
                if !self.is_split() {
                    self.begin_groups(1 - group);
                    self.split_enabled = true;
                    self.split_active_left = group != 0;
                    self.split_secondary = None;
                }
                self.split_stacked = stacked;
                group
            }
        };
        self.record_nav_point();
        self.note_used();
        let other = 1 - group;
        let beside = if self.split_active_left == (other == 0) {
            self.active_tab().map(EditorTab::id)
        } else {
            self.split_secondary
        };
        self.tabs[index].groups = [group == 0, group == 1];
        self.active = Some(index);
        self.note_used();
        self.split_active_left = group == 0;
        self.split_secondary = beside.filter(|beside| self.is_in(*beside, other)).or_else(|| self.latest_in(other));
        self.pair_up();
        true
    }

    /// Puts a tab before another one, or behind all of them.
    pub fn put_before(&mut self, id: TabId, other: Option<TabId>) {
        let Some((from, _)) = self.tab_by_id(id) else { return };
        let to = other.and_then(|other| self.tab_by_id(other)).map_or(self.tabs.len(), |(place, _)| place);
        self.move_tab(from, if from < to { to - 1 } else { to });
    }

    /// Which groups each open file was in, as it was in the last session.
    pub(crate) fn restore_groups(&mut self, groups: impl IntoIterator<Item = (TabId, [bool; 2])>) {
        for (id, groups) in groups {
            if let Some(tab) = self.tab_by_id_mut(id).filter(|_| groups != [false; 2]) {
                tab.groups = groups;
            }
        }
        // What is on show stays, whatever was written.
        for group in [0, 1] {
            if let Some(id) = self.shown_in_group(group).filter(|_| self.is_split()) {
                self.put_into(id, group);
            }
        }
    }
}

impl Twin {
    /// A second view of the file of a tab, where the first one is now.
    pub(super) fn of(tab: &EditorTab) -> Self {
        let mut widget = CodeEditor::new(tab.widget.document().text());
        // The other pane has the text. Whoever goes to this one gets the text there first.
        widget.read_only = true;
        widget.set_scroll_offset(tab.widget.scroll_offset());
        // Either of the two can be the one that is new, so both begin at the same carets.
        let text = tab.widget.document();
        widget.document_mut().set_selections(text.selection(), text.extra_carets().iter().copied());
        Self { widget, is_set_up: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files with these names, each in the first group, the last one in front.
    fn open(names: &[&str]) -> (Editor, Vec<TabId>, tempfile::TempDir) {
        let folder = tempfile::tempdir().expect("a folder");
        let mut editor = Editor::default();
        let mut open = |name: &&str| {
            let path = folder.path().join(name);
            std::fs::write(&path, *name).expect("a file");
            editor.open(&path).expect("it opens")
        };
        let ids = names.iter().map(&mut open).collect();
        (editor, ids, folder)
    }

    fn names(editor: &Editor, group: usize) -> String {
        let shown = editor.shown_in_group(group);
        let name = |place: usize| {
            let tab = &editor.tabs()[place];
            if Some(tab.id()) == shown { format!("[{}]", tab.name()) } else { tab.name().to_owned() }
        };
        editor.tabs_of_group(group).into_iter().map(name).collect::<Vec<_>>().join(" ")
    }

    fn both(editor: &Editor) -> [String; 2] {
        [names(editor, 0), names(editor, 1)]
    }

    #[test]
    fn each_group_has_the_tabs_that_were_opened_in_it() {
        let (mut editor, ids, folder) = open(&["a", "b"]);
        assert_eq!(both(&editor), ["a [b]", ""]);
        assert!(editor.toggle_split(false));
        assert!(editor.is_twin());
        assert_eq!(both(&editor), ["a [b]", "[b]"]);

        // A new file comes into the group with the keyboard, the other keeps what it shows.
        let path = folder.path().join("c");
        std::fs::write(&path, "c").expect("a file");
        editor.open(&path).expect("it opens");
        assert!(!editor.is_twin());
        assert_eq!(both(&editor), ["a [b]", "b [c]"]);

        // One that only the other group has is shown there, and one that this group has is shown here.
        editor.select_tab_id(ids[0]);
        assert_eq!((both(&editor), editor.group_in_use()), (["[a] b".to_owned(), "b [c]".to_owned()], 0));
        editor.select_tab_id(ids[1]);
        assert_eq!((both(&editor), editor.group_in_use()), (["a [b]".to_owned(), "b [c]".to_owned()], 0));
        editor.aim_at_group(1);
        editor.select_tab_id(ids[1]);
        assert_eq!((both(&editor), editor.group_in_use()), (["a [b]".to_owned(), "[b] c".to_owned()], 1));
        assert!(editor.is_twin());

        // Joined, every file is in the one row again.
        assert!(!editor.toggle_split(false));
        assert_eq!(both(&editor), ["a [b] c", ""]);
    }

    #[test]
    fn a_tab_in_both_groups_closes_one_after_the_other() {
        let (mut editor, ids, _folder) = open(&["a", "b"]);
        editor.toggle_split(false);
        editor.move_to_group(ids[0], TabPlace::Group(1));
        assert_eq!(both(&editor), ["[b]", "[a] b"]);
        assert!(editor.leave_group(ids[1], 1), "the first group has it too");
        assert_eq!(both(&editor), ["[b]", "[a]"]);
        assert_eq!(editor.tab_count(), 2);
        assert!(!editor.leave_group(ids[1], 0), "nobody else has it, so it is really closed");

        // The last tab of a group takes the group along, and the keyboard is where a file still is.
        let index = editor.tab_by_id(ids[0]).expect("open").0;
        editor.close_tab_force(index);
        assert!(!editor.is_split());
        assert_eq!(both(&editor), ["[b]", ""]);
    }

    #[test]
    fn a_closed_tab_gives_way_to_the_one_before_it_in_its_group() {
        let (mut editor, ids, _folder) = open(&["a", "b", "c", "d"]);
        editor.move_to_group(ids[3], TabPlace::NewGroup { group: 1, stacked: false });
        editor.move_to_group(ids[2], TabPlace::Group(1));
        assert_eq!(both(&editor), ["a [b]", "[c] d"]);
        // b was in front in between, but it is in the other group.
        editor.select_tab_id(ids[0]);
        editor.select_tab_id(ids[1]);
        editor.select_tab_id(ids[2]);
        let index = editor.tab_by_id(ids[2]).expect("open").0;
        editor.close_tab_force(index);
        assert_eq!((both(&editor), editor.group_in_use()), (["a [b]".to_owned(), "[d]".to_owned()], 1));
    }

    #[test]
    fn moving_the_last_tab_out_of_a_group_joins_the_editors() {
        let (mut editor, ids, _folder) = open(&["a", "b"]);
        assert!(!editor.move_to_group(ids[0], TabPlace::Group(1)), "there is one group only");
        editor.move_to_group(ids[0], TabPlace::NewGroup { group: 0, stacked: true });
        assert!(editor.is_split_stacked());
        assert_eq!((both(&editor), editor.group_in_use()), (["[a]".to_owned(), "[b]".to_owned()], 0));
        editor.move_to_group(ids[0], TabPlace::Group(1));
        assert!(!editor.is_split());
        assert_eq!(both(&editor), ["[a] b", ""]);

        // With one file there is nothing to leave behind, so it is shown twice.
        let (mut editor, ids, _folder) = open(&["a"]);
        assert!(editor.move_to_group(ids[0], TabPlace::NewGroup { group: 1, stacked: false }));
        assert!(editor.is_twin() && editor.group_in_use() == 1);
    }

    #[test]
    fn closing_the_others_stays_in_the_group() {
        let (mut editor, ids, _folder) = open(&["a", "b", "c", "d"]);
        editor.toggle_split(false);
        editor.move_to_group(ids[2], TabPlace::Group(1));
        assert_eq!(both(&editor), ["a b [d]", "[c] d"]);
        editor.close_others(true);
        assert_eq!(both(&editor), ["a b [d]", "[c]"]);
        editor.select_tab_id(ids[1]);
        editor.close_right(true);
        assert_eq!(both(&editor), ["a [b]", "[c]"]);
        assert_eq!(editor.tab_count(), 3);
        // Going on goes round in the group.
        editor.next_tab();
        assert_eq!(both(&editor), ["[a] b", "[c]"]);
        editor.next_tab();
        assert_eq!(both(&editor), ["a [b]", "[c]"]);
    }
}
