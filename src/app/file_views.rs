//! The ways to look at one file: Markdown as its text or as the page it becomes, a file of values as its text or as a table, a layout
//! as its code or as a design.
//!
//! They are one choice at the right end of the tabs, in the same place for every kind of file. What each view is belongs to
//! `previews.rs`, `table_tab.rs` and `designer.rs`.

use horizon_ui::choices::{SegmentedControl, SegmentedItem};

use super::HexApp;
use super::designer::Mode;
use crate::preview::PreviewMode;

/// The kinds of files that have more than their text to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileViews {
    Markdown,
    Table,
    Layout,
}

/// The name of a view, the icon that stands for it in a narrow row, and its tooltip.
type View = (&'static str, &'static str, &'static str);

const MARKDOWN: &[(View, PreviewMode)] = &[
    (("Text", "code", "Edit as text ({keys})"), PreviewMode::Source),
    (("Both", "split_horizontal", "Text and preview side by side, scrolling in sync"), PreviewMode::SideBySide),
    (("Preview", "preview", "Open the preview ({keys})"), PreviewMode::Preview),
];
const LAYOUT: &[(View, Mode)] = &[
    (("Code", "code", "Edit the code (F7)"), Mode::Code),
    (("Both", "split_horizontal", "Code and design side by side (F7)"), Mode::Both),
    (("Design", "layout", "Edit it on the canvas (F7)"), Mode::Design),
];
const TABLE: &[View] = &[
    ("Text", "code", "Edit as text ({keys})"),
    ("Table", "table", "Edit as a table ({keys})"),
];

impl FileViews {
    fn views(self) -> Vec<View> {
        match self {
            Self::Markdown => MARKDOWN.iter().map(|&(view, _)| view).collect(),
            Self::Table => TABLE.to_vec(),
            Self::Layout => LAYOUT.iter().map(|&(view, _)| view).collect(),
        }
    }

    /// The segments for them, in a narrow row with icons. `say` puts the keys into a tooltip.
    fn items(self, is_narrow: bool, say: impl Fn(&str) -> String) -> Vec<SegmentedItem> {
        let item = |(name, icon, tip): View| {
            let item = SegmentedItem::label(name).with_tooltip(say(tip));
            if is_narrow { item.with_icon(icon) } else { item }
        };
        self.views().into_iter().map(item).collect()
    }
}

/// Gives `control` these views, of which `chosen` is shown. In a narrow row they are only icons.
pub(super) fn show_views(control: &mut SegmentedControl, items: Vec<SegmentedItem>, chosen: usize, is_narrow: bool) {
    control.set_compact(is_narrow);
    if control.items() == items {
        control.set_selected(chosen);
    } else {
        control.set_items(items, chosen);
    }
}

impl HexApp {
    pub(super) fn file_view_items(&self, kind: FileViews, is_narrow: bool) -> Vec<SegmentedItem> {
        kind.items(is_narrow, |tip| self.with_keys(tip, "preview.toggle"))
    }

    /// The views of the file in the active tab and which one is shown. Nothing for a file that is only text.
    pub(super) fn file_views(&self) -> Option<(FileViews, usize)> {
        if self.extensions_overlay_active() || self.editor.active_tab()?.is_diff() {
            return None;
        }
        if self.table_is_possible() {
            return Some((FileViews::Table, usize::from(self.table_covers_editor())));
        }
        if let Some(mode) = self.designer_mode() {
            let at = LAYOUT.iter().position(|&(_, view)| view == mode)?;
            return Some((FileViews::Layout, at));
        }
        let mode = self.previews_mode()?;
        let at = MARKDOWN.iter().position(|&(_, view)| view == mode)?;
        Some((FileViews::Markdown, at))
    }

    /// Shows the file as the view that was chosen at the tabs.
    pub(super) fn file_views_choose(&mut self, chosen: usize) {
        match self.file_views() {
            Some((FileViews::Table, shown)) if shown != chosen => self.table_toggle(),
            Some((FileViews::Markdown, _)) => {
                if let Some(&(_, mode)) = MARKDOWN.get(chosen) {
                    // Whoever goes through the views with the arrow keys isn't done yet.
                    self.previews_show(mode, !self.ui.focus_visible());
                }
            }
            Some((FileViews::Layout, shown)) if shown != chosen => {
                if let Some(&(_, mode)) = LAYOUT.get(chosen) {
                    self.designer_show(mode);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use horizon_ui::look::Icon;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;

    #[test]
    fn every_view_has_an_icon_for_a_narrow_row_and_says_what_it_does() {
        for (name, icon, tip) in [FileViews::Markdown, FileViews::Table, FileViews::Layout].into_iter().flat_map(FileViews::views) {
            assert!(Icon::named(icon).is_some() && tip.len() > name.len(), "{name}");
        }
        let mut control = SegmentedControl::new(Vec::new());
        show_views(&mut control, FileViews::Markdown.items(true, str::to_owned), 2, true);
        assert!(control.is_compact() && control.selected() == 2 && !control.items()[0].icon.is_empty());
        show_views(&mut control, FileViews::Table.items(false, str::to_owned), 0, false);
        assert_eq!((control.items().len(), control.selected(), control.items()[1].icon.as_str()), (2, 0, ""));
    }

    fn open(window: &mut Window, file: &PathBuf, text: &str) {
        std::fs::write(file, text).expect("a file");
        app(window).dispatch(AppAction::OpenFile(file.clone()));
        window.comes_to_rest();
    }

    #[test]
    fn a_file_is_shown_as_what_is_chosen_at_the_tabs() {
        let (mut window, folder) = with_a_file("file-views");
        let (notes, points) = (folder.join("project/notes.md"), folder.join("project/points.csv"));
        assert_eq!(app(&mut window).file_views(), None, "a file that is only text has no choice");

        open(&mut window, &notes, "# A page\n\nwords\n");
        assert_eq!(app(&mut window).file_views(), Some((FileViews::Markdown, 2)), "it opens as its page");
        app(&mut window).file_views_choose(0);
        window.comes_to_rest();
        assert!(!app(&mut window).previews_covers_editor());
        app(&mut window).file_views_choose(1);
        window.comes_to_rest();
        assert_eq!(app(&mut window).previews_mode(), Some(PreviewMode::SideBySide));

        open(&mut window, &points, "name,points\nAda,3\n");
        assert_eq!(app(&mut window).file_views(), Some((FileViews::Table, 0)));
        app(&mut window).file_views_choose(1);
        window.comes_to_rest();
        assert!(app(&mut window).table_covers_editor());
        // The same key goes back that goes back from a page.
        app(&mut window).dispatch(AppAction::RunCommand("dawn.switch_view".to_owned()));
        window.comes_to_rest();
        assert_eq!(app(&mut window).file_views(), Some((FileViews::Table, 0)));
    }

    #[test]
    fn one_key_goes_through_the_views_of_a_layout() {
        let (mut window, folder) = with_a_file("layout-views");
        open(&mut window, &folder.join("project/hud.layout.hor"), "layout\nstack hud {\n    label coins { text: \"COINS\" },\n}\n");
        assert_eq!(app(&mut window).file_views(), Some((FileViews::Layout, 0)), "it opens as its code");
        for shown in [1, 2, 0] {
            app(&mut window).dispatch(AppAction::RunCommand("dawn.switch_view".to_owned()));
            window.comes_to_rest();
            assert_eq!(app(&mut window).file_views(), Some((FileViews::Layout, shown)));
            assert_eq!(app(&mut window).designer_active(), shown > 0);
            assert_eq!(app(&mut window).designer_covers_editor(), shown == 2);
        }
        app(&mut window).file_views_choose(2);
        window.comes_to_rest();
        assert!(app(&mut window).designer_covers_editor());
        // The row with the views stays, or nobody would find the way back.
        let place = app(&mut window).chrome_views_place().expect("the switch between the views");
        window.click(place.x + place.width / 6.0, place.center().y);
        window.comes_to_rest();
        assert_eq!(app(&mut window).file_views(), Some((FileViews::Layout, 0)));
        assert!(!app(&mut window).designer_active());
        // F7 is that way too, and no heatmap.
        assert_eq!(app(&mut window).tools_f7_command(), Some("dawn.switch_view"));
    }
}
