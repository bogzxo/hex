//! What Hex knows about two versions of a file that a tab compares. The comparison itself is a control of Horizon UI.

use std::path::{Path, PathBuf};

use horizon_core::Color;
use horizon_ui::compare::{ChangeButton, CompareLook, CompareModel, CompareSide, CompareView, ValueChange};

use super::{EditorViewConfig, apply_view_config};
use crate::vcs::hidl_structural::{SemanticChange, color_of, is_meaning_path, semantic_changes};

/// Two versions of a file, beside each other or as one text.
pub type SideBySideDiff = CompareView<Versions>;

/// What two texts a diff tab compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiffKind {
    /// Working copy vs staged index (editable right pane).
    #[default]
    Changes,
    /// Staged index vs `HEAD` (read-only).
    Staged,
    /// In-memory buffer vs file on disk (editable right pane).
    Saved,
    /// Arbitrary comparison between two texts (read-only).
    Compare,
}

/// What can be done with a single change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeAction {
    Stage,
    Unstage,
    Revert,
}

impl ChangeAction {
    const fn button(self) -> ChangeButton {
        let (label, tip) = match self {
            Self::Stage => ("Stage", "Take this change into the next commit"),
            Self::Unstage => ("Unstage", "Leave this change out of the next commit"),
            Self::Revert => ("Revert", "Put back what was there before. Undo brings the change again"),
        };
        ChangeButton { label, tip }
    }
}

impl DiffKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Staged => "staged",
            Self::Saved => "saved",
            Self::Compare => "compare",
        }
    }

    pub const fn is_editable(self) -> bool {
        matches!(self, Self::Changes | Self::Saved)
    }

    /// The word behind the name of the file in its tab.
    pub const fn note(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Staged => "staged",
            Self::Saved => "not saved",
            Self::Compare => "",
        }
    }

    /// What the sides are as long as nobody knows more about them.
    fn sides(self, title: &str) -> [CompareSide; 2] {
        let says = match self {
            Self::Changes => ["as it was staged or committed last", "in the folder"],
            Self::Staged => ["the last commit", "staged"],
            Self::Saved => ["saved in the folder", "not saved yet"],
            Self::Compare => {
                let (one, other) = title.split_once(" \u{2194} ").unwrap_or(("Before", "Now"));
                return [CompareSide::new(one, ""), CompareSide::new(other, "")];
            }
        };
        [CompareSide::new("Before", says[0]), CompareSide::new("Now", says[1])]
    }

    const fn actions(self) -> &'static [ChangeAction] {
        match self {
            Self::Changes => &[ChangeAction::Stage, ChangeAction::Revert],
            Self::Staged => &[ChangeAction::Unstage],
            Self::Saved => &[ChangeAction::Revert],
            Self::Compare => &[],
        }
    }
}

/// What a comparison wants from its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffViewAction {
    /// The user wants to see it, and every other one, like this.
    Look(CompareLook),
    /// A change was staged or unstaged: `text` is what the staged version is to be instead of `was`. `whole` when nothing is left of
    /// the file's changes on this side, so that a new file or a deleted one can be staged as such.
    Stage { was: String, text: String, whole: bool },
}

/// Which versions of which file are compared.
pub struct Versions {
    path: PathBuf,
    pub title: String,
    pub kind: DiffKind,
    wants: Vec<DiffViewAction>,
}

impl Versions {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn wants_something(&self) -> bool {
        !self.wants.is_empty()
    }

    pub fn take_actions(&mut self) -> Vec<DiffViewAction> {
        std::mem::take(&mut self.wants)
    }
}

impl CompareModel for Versions {
    type Does = ChangeAction;

    fn buttons(&self, is_editable: bool) -> Vec<(ChangeAction, ChangeButton)> {
        let can = self.kind.actions().iter().filter(|action| is_editable || **action != ChangeAction::Revert);
        can.map(|action| (*action, action.button())).collect()
    }

    fn acts(view: &mut SideBySideDiff, action: ChangeAction, change: usize) {
        let (was, (text, whole)) = match action {
            ChangeAction::Stage => (view.before_text(), view.before_with(change)),
            ChangeAction::Unstage => (view.after_text(), view.after_without(change)),
            ChangeAction::Revert => return view.put_back(change),
        };
        let was = was.to_owned();
        view.wants.push(DiffViewAction::Stage { was, text, whole });
    }

    /// The properties that differ, for `.prefab.hor`, `.scene.hor` and `.layout.hor` files.
    fn values(&self, before: &str, now: &str) -> Vec<ValueChange> {
        if !is_meaning_path(&self.path) {
            return Vec::new();
        }
        semantic_changes(before, now).into_iter().map(value_change).collect()
    }

    fn looks(&mut self, look: CompareLook) {
        self.wants.push(DiffViewAction::Look(look));
    }
}

fn value_change(change: SemanticChange) -> ValueChange {
    let property = change.property.trim_end_matches('.');
    let color = |value: &Option<String>| {
        let [r, g, b, a] = color_of(property, value.as_deref()?)?;
        Some(Color::rgba8(r, g, b, a))
    };
    let or = |text: &str, other: &str| if text.is_empty() { other.to_owned() } else { text.to_owned() };
    ValueChange {
        of: or(&change.entity, "File"),
        name: or(property, "line"),
        colors: [color(&change.before), color(&change.after)],
        tip: change.sprite_path().map(|path| format!("Sprite: {path}")),
        before: change.before.unwrap_or_else(|| "added".to_owned()),
        now: change.after.unwrap_or_else(|| "removed".to_owned()),
    }
}

/// A comparison of `before` and `after`, which are texts of the file at `path`.
pub(super) fn compare(path: &Path, title: &str, kind: DiffKind, before: &str, after: &str) -> SideBySideDiff {
    let versions = Versions { path: path.to_path_buf(), title: title.to_owned(), kind, wants: Vec::new() };
    let mut view = CompareView::of(versions, &path.to_string_lossy(), before, after).with_sides(kind.sides(title));
    view.set_editable(kind.is_editable());
    view
}

/// Empty stand-in a host leaves in its `Ui` while the real diff of a tab is swapped out.
pub(crate) fn no_comparison() -> SideBySideDiff {
    compare(Path::new(""), "", DiffKind::Compare, "", "")
}

/// The look of the editors, and how comparisons are shown.
pub(super) fn dress(view: &mut SideBySideDiff, config: &EditorViewConfig, zoom: f32) {
    view.dress(|editor| apply_view_config(editor, config, zoom));
    view.set_look(config.diff);
}

/// Points it, and the languages of its editors, at a renamed file. No I/O.
pub(super) fn retarget(view: &mut SideBySideDiff, new: &Path) {
    view.path = new.to_path_buf();
    view.set_file_path(&new.to_string_lossy());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(view: &SideBySideDiff) -> Vec<&'static str> {
        view.buttons().into_iter().map(|(_, button)| button.label).collect()
    }

    #[test]
    fn a_change_is_staged_unstaged_and_put_back_where_that_means_something() {
        let (before, after) = ("one\ntwo\nthree\n", "1\ntwo\n3\n");
        let of = |kind| compare(Path::new("notes.txt"), "notes", kind, before, after);
        let mut view = of(DiffKind::Changes);
        assert_eq!(labels(&view), ["Stage", "Revert"]);
        assert!(view.act(ChangeAction::Stage, 1) && !view.act(ChangeAction::Unstage, 1));
        let staged = |was: &str, text: &str, whole| DiffViewAction::Stage { was: was.to_owned(), text: text.to_owned(), whole };
        assert_eq!(view.take_actions(), [staged(before, "one\ntwo\n3\n", false)]);
        assert!(view.act(ChangeAction::Revert, 0));
        assert_eq!(view.right_editor().document().text(), "one\ntwo\n3\n");
        // A file that isn't text can still be staged, but nothing is written into it.
        view.set_editable(false);
        assert_eq!(labels(&view), ["Stage"]);

        let mut view = of(DiffKind::Staged);
        assert_eq!(labels(&view), ["Unstage"]);
        assert!(view.act(ChangeAction::Unstage, 0));
        assert_eq!(view.take_actions(), [staged(after, "one\ntwo\n3\n", false)]);
        assert_eq!(labels(&of(DiffKind::Saved)), ["Revert"]);
        assert!(labels(&of(DiffKind::Compare)).is_empty());
    }

    #[test]
    fn the_sides_have_names() {
        let names = |kind, title| {
            let view = compare(Path::new("a.txt"), title, kind, "a", "b");
            view.sides().clone().map(|side| if side.says.is_empty() { side.name } else { format!("{}, {}", side.name, side.says) })
        };
        assert_eq!(names(DiffKind::Staged, "a.txt"), ["Before, the last commit", "Now, staged"]);
        assert_eq!(names(DiffKind::Compare, "one.txt \u{2194} two.txt"), ["one.txt", "two.txt"]);
        assert_eq!(names(DiffKind::Compare, "a.txt"), ["Before", "Now"]);
    }

    #[test]
    fn a_scene_shows_the_values_that_changed() {
        let before = "prefab 2d\nentity Car {\n  Sprite2D sprite {\n    tint: 0xff0000,\n    asset: \"a.png\",\n  },\n}\n";
        let after = before.replace("0xff0000", "0x00ff00").replace("    asset: \"a.png\",\n", "");
        let view = compare(Path::new("car.prefab.hor"), "car", DiffKind::Changes, before, &after);
        assert!(view.shows_values());
        let read: Vec<_> = view.value_changes().iter().map(|change| [&*change.name, &*change.before, &*change.now]).collect();
        assert_eq!(read, [["sprite.tint", "0xff0000", "0x00ff00"], ["sprite.asset", "\"a.png\"", "removed"]]);
        let [tint, asset] = view.value_changes() else { unreachable!() };
        assert_eq!((tint.of.as_str(), asset.tip.as_deref()), ("Car", Some("Sprite: a.png")));
        assert_eq!(tint.colors, [Some(Color::rgba8(255, 0, 0, 255)), Some(Color::rgba8(0, 255, 0, 255))]);
        assert!(!compare(Path::new("car.txt"), "car", DiffKind::Changes, before, &after).shows_values());
    }
}
