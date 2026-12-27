//! The tags of an entity: chips in the inspector, and the list that gives them, takes them and makes new ones.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::Theme;

use super::document::{Document, Entity, FileChange, Write, field_value, quoted};
use super::inspector::{self, Property};
use super::project_names::{why_no_name, with_tag};
use super::together::{self, Bases, Other};
use super::{Edit, EngineWorkspaceView, Hit, Popup};
use crate::look::{Icon, Look, height, icon, line, parts, space, text};

/// The field of an entity that lists them.
pub(super) const TAGS: &str = "tags";
/// Stands before a tag that only some of the chosen have, in what the inspector shows for all of them.
const SOME: char = '~';

/// The tags that an entity itself writes.
pub(super) fn of<'a>(entity: &'a Entity, source: &'a str) -> impl Iterator<Item = &'a str> {
    words(field_value(&entity.fields, source, &[TAGS]).unwrap_or_default())
}

/// The names in `[a, b]`.
pub(super) fn words(raw: &str) -> impl Iterator<Item = &str> {
    inspector::parts(raw).map(|word| word.trim_matches('"')).filter(|word| !word.is_empty())
}

/// The list as a scene has it. A name that isn't a single word stands in quotes.
fn written(tags: &[String]) -> String {
    let is_word = |tag: &str| tag.chars().all(|c| c.is_alphanumeric() || c == '_' || c == SOME);
    let tags: Vec<_> = tags.iter().map(|tag| if is_word(tag) { tag.clone() } else { quoted(tag) }).collect();
    format!("[{}]", tags.join(", "))
}

/// How many of the chosen have a tag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Has {
    None,
    Some,
    All,
}

pub(super) fn has(raw: &str, tag: &str) -> Has {
    words(raw)
        .find_map(|word| match word.strip_prefix(SOME) {
            Some(word) => (word == tag).then_some(Has::Some),
            None => (word == tag).then_some(Has::All),
        })
        .unwrap_or(Has::None)
}

/// The tags of all that are chosen, where `raw` is what the last one has.
pub(super) fn of_all(
    (doc, root): (&Document, Option<&Path>),
    property: &Property,
    raw: &str,
    others: &[Other],
    bases: &mut Bases,
) -> String {
    let mut lists: Vec<Vec<String>> = vec![words(raw).map(str::to_owned).collect()];
    for other in others {
        let base = bases.of(doc, other.id, root);
        lists.push(words(&together::shown(doc, other.id, property, base)).map(str::to_owned).collect());
    }
    let mut all: Vec<String> = vec![];
    for tag in lists.iter().flatten() {
        let marked = if lists.iter().all(|list| list.contains(tag)) { tag.clone() } else { format!("{SOME}{tag}") };
        if !all.contains(&marked) {
            all.push(marked);
        }
    }
    written(&all)
}

/// Draws the chips into the field, and gives where another is added and where each is taken away. One without room is counted.
pub(super) fn paint(
    canvas: &mut Canvas,
    font: &Font,
    t: &Theme,
    field: Rect,
    raw: &str,
    pointer: Option<Vec2>,
) -> (Rect, Vec<(Rect, String)>) {
    let all: Vec<_> = words(raw).collect();
    let width_of = |name: &str| font.measure(name, text::SIDE).x + space::GAP * 2.0;
    let round = field.height * 0.5;
    let add = "+ Tag";
    let end = field.right() - width_of(add) - space::TIGHT;
    let mut out = vec![];
    let mut x = field.x;
    for (at, tag) in all.iter().enumerate() {
        let name = tag.trim_start_matches(SOME);
        let wide = width_of(name);
        let left = all.len() - at;
        let count = format!("+{left}");
        // Behind all but the last one stays room for the count of the rest.
        let rest = if left > 1 { font.measure(&count, text::SIDE).x + space::NEAR } else { 0.0 };
        if x + wide + rest > end && at > 0 {
            let room = Rect::new(x, field.y, (end - x).max(0.0), field.height);
            x = parts::word(canvas, font, room, &count, text::SIDE, t.quiet()) + space::NEAR;
            break;
        }
        let chip = Rect::new(x, field.y, wide.min((end - x).max(0.0)), field.height);
        let is_whole = !tag.starts_with(SOME);
        if is_whole {
            canvas.rounded_rect(chip, round, t.filled());
        } else {
            canvas.stroke_rect(chip, round, line::THIN, t.line());
        }
        let ink = if is_whole { t.ink() } else { t.quiet() };
        parts::word_in_middle(canvas, font, chip, name, text::SIDE, ink);
        // The cross comes with the pointer, over the end of the name.
        let cross = Rect::new(chip.right() - field.height, chip.y, field.height, field.height);
        if pointer.is_some_and(|point| chip.contains(point)) {
            canvas.rounded_rect(cross, round, t.filled_over());
            let ink = if pointer.is_some_and(|point| cross.contains(point)) { t.ink() } else { t.quiet() };
            parts::sign(canvas, cross, Icon::Close, icon::ARROW, ink);
        }
        out.push((cross, name.to_owned()));
        x = chip.right() + space::TIGHT;
    }
    let add_chip = Rect::new(x, field.y, width_of(add), field.height);
    canvas.stroke_rect(add_chip, round, line::THIN, t.line());
    let ink = if pointer.is_some_and(|point| add_chip.contains(point)) { t.ink() } else { t.quiet() };
    parts::word_in_middle(canvas, font, add_chip, add, text::SIDE, ink);
    (add_chip, out)
}

impl EngineWorkspaceView {
    fn tags_property() -> Property {
        Property::new(None, TAGS, "[]")
    }

    /// The tags of all that are chosen, those that only some have marked as such.
    fn tags_of_chosen(&self) -> String {
        let (Some(doc), Some(id)) = (&self.document, self.selected()) else { return "[]".into() };
        let (property, mut bases) = (Self::tags_property(), Bases::default());
        let root = self.project.as_deref();
        let own = together::shown(doc, id, &property, bases.of(doc, id, root));
        of_all((doc, root), &property, &own, &together::others(doc, id, &self.also()), &mut bases)
    }

    /// Opens the list of all tags of the project at the field.
    pub(super) fn open_tags(&mut self) {
        let mut names = self.project_manifest().map(|(_, text)| horizon::assets2d::project_tags(&text)).unwrap_or_default();
        // One that the project doesn't declare is a mistake, which is easier to take away when it is there.
        for tag in words(&self.tags_of_chosen()) {
            let tag = tag.trim_start_matches(SOME);
            if !names.iter().any(|name| name == tag) {
                names.push(tag.to_owned());
            }
        }
        self.popup = Some(Popup::Tags(Self::tags_property(), names));
        self.begin_edit(Edit::Tag, String::new());
    }

    pub(super) fn project_manifest(&self) -> Option<(PathBuf, String)> {
        let path = self.project.as_ref().or(self.root.as_ref())?.join("project.hor");
        let text = std::fs::read_to_string(&path).ok()?;
        Some((path, text))
    }

    /// The lines of the list, as far as they have what was typed.
    pub(super) fn tag_menu(&self, names: &[String]) -> Vec<(String, Hit)> {
        let typed = match &self.edit {
            Some(edit) if matches!(edit.kind, Edit::Tag) => edit.text().trim(),
            _ => "",
        };
        let filter = typed.to_lowercase();
        let raw = self.tags_of_chosen();
        let mut out: Vec<_> = (names.iter())
            .filter(|name| name.to_lowercase().contains(&filter))
            .map(|name| (name.clone(), Hit::Tag(name.clone(), has(&raw, name))))
            .collect();
        // What is typed as a whole comes first, since Enter takes the first line.
        out.sort_by_key(|(name, _)| *name != typed);
        if !typed.is_empty() && !names.iter().any(|name| name == typed) {
            out.push((format!("New tag {typed}"), Hit::NewTag(typed.to_owned())));
        }
        out.push(("Manage tags\u{2026}".into(), Hit::ManageTags));
        out
    }

    /// A line of the list was pressed: it is taken from all when all have it, and else given to those that lack it.
    pub(super) fn press_tag(&mut self, tag: &str, now: Has) {
        let result = self.set_tag(tag, now != Has::All, false);
        self.result(result);
        if matches!(self.popup, Some(Popup::Tags(..))) {
            self.begin_edit(Edit::Tag, String::new());
        }
    }

    /// The same for one that the project doesn't have yet. It is declared in the same step.
    pub(super) fn make_tag(&mut self, tag: &str) {
        if let Some(why) = why_no_name(tag) {
            if let Some(edit) = &mut self.edit {
                edit.fault = Some(why);
            } else {
                self.result(Err(why));
            }
            return;
        }
        let result = self.set_tag(tag, true, true);
        let is_made = result.is_ok();
        self.result(result);
        if let Some(Popup::Tags(_, names)) = self.popup.as_mut().filter(|_| is_made) {
            names.push(tag.to_owned());
            self.begin_edit(Edit::Tag, String::new());
        }
    }

    /// What gives or takes a tag of these entities. Each keeps the others it has, and one without any has no list.
    pub(super) fn tag_writes(&self, ids: &[usize], tag: &str, give: bool) -> Vec<(usize, Write)> {
        let Some(doc) = &self.document else { return vec![] };
        let (property, mut bases) = (Self::tags_property(), Bases::default());
        let mut writes = vec![];
        for &id in ids {
            let base = bases.of(doc, id, self.project.as_deref());
            let given: Vec<_> = base.map(|base| of(&base.entities[0], &base.source).map(str::to_owned).collect()).unwrap_or_default();
            let mut list: Vec<_> = words(&together::shown(doc, id, &property, base)).map(str::to_owned).collect();
            if give == list.iter().any(|one| one == tag) {
                continue;
            }
            if give {
                list.push(tag.to_owned());
            } else {
                list.retain(|one| one != tag);
            }
            // As its prefab has it, nothing has to be said.
            writes.push((id, match list == given {
                true => Write::NoField(TAGS.into()),
                false => Write::Fields(None, vec![(TAGS.into(), written(&list))]),
            }));
        }
        writes
    }

    fn set_tag(&mut self, tag: &str, give: bool, is_new: bool) -> Result<(), String> {
        let writes = self.tag_writes(&self.chosen(), tag, give);
        let mut changes = vec![];
        if is_new && let Some((path, before)) = self.project_manifest() {
            let after = with_tag(&before, tag)?;
            if after != before {
                changes.push(FileChange { path, before, after });
            }
        }
        self.write_with_files(changes, |doc| doc.write_all(writes, true))
    }

    /// Changes the shown document and other files as one step back, or nothing if one of them can't be changed.
    pub(super) fn write_with_files(
        &mut self,
        changes: Vec<FileChange>,
        edit: impl FnOnce(&mut Document) -> Result<(), String>,
    ) -> Result<(), String> {
        if changes.is_empty() {
            return self.document.as_mut().map_or(Ok(()), edit);
        }
        if self.is_preview() {
            return Err("Keep Changes or stop the preview first.".into());
        }
        self.write_files(&changes, true)?;
        self.names.forget();
        let Some(doc) = &mut self.document else { return Ok(()) };
        let before = doc.source.clone();
        if let Err(why) = edit(doc) {
            self.write_files(&changes, false)?;
            return Err(why);
        }
        doc.add_file_changes(&before, changes);
        Ok(())
    }
}

/// The name of a tag that is painted alone, as in the list of markers.
pub(super) fn chip(canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, name: &str) -> f32 {
    let wide = (font.measure(name, text::SMALL).x + space::INNER * 2.0).min(area.width);
    let chip = Rect::new(area.x, area.center().y - height::BADGE * 0.5, wide, height::BADGE);
    canvas.rounded_rect(chip, height::BADGE * 0.5, t.filled());
    parts::word_in_middle(canvas, font, chip, name, text::SMALL, t.ink());
    wide
}

#[cfg(test)]
mod tests {
    use horizon_input::{InputEvent, Key};

    use super::super::script_saved_tests::Shown;
    use super::*;

    const TWO: &str = "scene 3d\n\nentity A {\n    position: (0, 0, 0), // here\n    tags: [player, night],\n}\n\nentity B {\n    position: (1, 0, 0),\n    tags: [night],\n}\n";

    fn press(shown: &mut Shown, hit: impl Fn(&Hit) -> bool) {
        let area = shown.area(hit);
        shown.click(area.center());
        shown.frame();
    }

    #[test]
    fn a_chip_goes_with_one_press_and_comes_back_with_undo() {
        let mut shown = Shown::new(TWO);
        press(&mut shown, |hit| *hit == Hit::TakeTag("player".into()));
        assert_eq!(shown.source(), TWO.replace("[player, night]", "[night]"));
        press(&mut shown, |hit| *hit == Hit::TakeTag("night".into()));
        assert_eq!(shown.source(), TWO.replace("    tags: [player, night],\n", ""), "an empty list isn't written");
        shown.view_mut().history(false);
        shown.view_mut().history(false);
        assert_eq!(shown.source(), TWO);
    }

    #[test]
    fn a_tag_that_some_have_is_given_to_the_others_and_nobody_loses_one() {
        let mut shown = Shown::new(TWO);
        shown.view_mut().choose(vec![1, 0]);
        shown.frame();
        assert_eq!(shown.view().tags_of_chosen(), "[~player, night]");
        shown.click(shown.field(TAGS).center());
        shown.frame();
        press(&mut shown, |hit| *hit == Hit::Tag("player".into(), Has::Some));
        assert_eq!(shown.source(), TWO.replace("tags: [night]", "tags: [night, player]"));
        assert!(matches!(shown.view().popup, Some(Popup::Tags(..))), "the list stays for the next one");
        press(&mut shown, |hit| *hit == Hit::Tag("player".into(), Has::All));
        assert_eq!(shown.source(), TWO.replace("[player, night]", "[night]"));
        shown.send(InputEvent::key(Key::Escape, true));
        assert!(shown.view().popup.is_none());
        // Whoever goes on somewhere else is through with it too, and what was pressed there counts.
        shown.click(shown.field(TAGS).center());
        shown.frame();
        assert!(matches!(shown.view().popup, Some(Popup::Tags(..))));
        let tab = shown.area(|hit| *hit == Hit::DockTab(super::super::Tab::Markers)).center();
        shown.click(tab);
        assert!(shown.view().popup.is_none() && shown.view().edit.is_none());
        assert!(shown.view().dock.tab == super::super::Tab::Markers);
    }

    #[test]
    fn a_new_tag_is_declared_in_the_same_step() {
        let root = std::env::temp_dir().join(format!("hex-new-tag-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = "project {\n    name: \"A\",\n    tags: [player, night],\n}\n";
        std::fs::write(root.join("project.hor"), manifest).unwrap();
        let mut shown = Shown::new(TWO);
        (shown.view_mut().root, shown.view_mut().project) = (Some(root.clone()), Some(root.clone()));
        shown.click(shown.field(TAGS).center());
        shown.type_in("wet");
        shown.send(InputEvent::key(Key::Enter, true));
        let of_project = || std::fs::read_to_string(root.join("project.hor")).unwrap();
        assert_eq!(shown.source(), TWO.replace("[player, night]", "[player, night, wet]"));
        assert_eq!(of_project(), manifest.replace("night]", "night, wet]"));
        shown.view_mut().history(false);
        assert_eq!((shown.source().as_str(), of_project().as_str()), (TWO, manifest));
        shown.view_mut().history(true);
        assert!(shown.source().contains("wet") && of_project().contains("wet"));

        // A file that somebody changed in the meantime is left alone, and then nothing goes back.
        std::fs::write(root.join("project.hor"), manifest.replace("\"A\"", "\"B\"")).unwrap();
        shown.view_mut().history(false);
        assert!(shown.source().contains("wet") && of_project().contains("\"B\""));
        let _ = std::fs::remove_dir_all(&root);
    }
}
