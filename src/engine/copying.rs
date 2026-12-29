//! Entities on the clipboard. They are the text that a scene has for them, so they go into another scene, another window and a file.

use std::collections::HashSet;

use glam::{Vec2, Vec3};
use horizon_ui::{Action, EventCtx};

use super::selection;
use super::viewport3d::shifted;
use super::EngineWorkspaceView;

/// Asks the desktop for the text of the clipboard, which comes back to [`EngineWorkspaceView::paste_asked`].
pub(crate) const ASK: &str = "engine:paste";

/// What was copied last here, to know it again.
#[derive(Default)]
pub(super) struct Copied {
    text: String,
    from: std::path::PathBuf,
    /// Where the menu was opened that "Paste" was chosen in.
    pub at: std::cell::Cell<Option<Vec2>>,
}

impl EngineWorkspaceView {
    /// The text of what is chosen, for the clipboard.
    pub(super) fn copy_chosen(&mut self) -> Option<String> {
        let chosen = self.chosen();
        let document = self.document.as_ref().filter(|_| !chosen.is_empty())?;
        match document.copied_text(&chosen) {
            Ok(text) => {
                self.copied.text.clone_from(&text);
                self.copied.from.clone_from(&document.path);
                Some(text)
            }
            Err(why) => {
                self.result(Err(why));
                None
            }
        }
    }

    /// Copies what is chosen, and takes it away with `cut`. `false` when nothing is chosen.
    pub(super) fn copy_to_clipboard(&mut self, ctx: &mut EventCtx, cut: bool) -> bool {
        let Some(text) = self.copy_chosen() else { return false };
        ctx.copy_text(text);
        if cut {
            self.delete_chosen();
        }
        true
    }

    pub(super) fn ask_to_paste(&self, ctx: &mut EventCtx) {
        ctx.emit(Action::Custom(ASK.into()));
    }

    /// The text of the clipboard that a menu has asked for. It goes where that menu was opened.
    pub(crate) fn paste_asked(&mut self, text: &str) {
        let at = self.copied.at.take().and_then(|point| self.place_under(point));
        self.paste_entities(text, at);
    }

    /// Adds the entities of a text beside what is chosen. What was copied from this scene stands where it stood. From another one
    /// it stands on what is in the middle of the viewport, or at `at`.
    pub(super) fn paste_entities(&mut self, text: &str, at: Option<Vec3>) {
        let selected = self.selected();
        let is_from_here = self.document.as_ref().is_some_and(|document| self.copied.from == document.path && self.copied.text == text);
        let at = if self.is_3d() { at.or_else(|| (!is_from_here).then(|| self.new_spot(false).at)) } else { None };
        let Some(document) = &mut self.document else { return };
        let before = document.source.clone();
        let parent = selected.and_then(|id| document.entities.get(id)?.parent);
        let mut made = document.paste(text, parent);
        if let (Ok(new), Some(at), Some(view)) = (&made, at, self.view3d.get_mut()) {
            view.scene.read(document);
            let new = selection::tops(document, new);
            if let Some((low, high)) = horizon::scene_view::join(new.iter().map(|index| view.span(document, *index))) {
                let by = at - Vec3::new((low.x + high.x) * 0.5, low.y, (low.z + high.z) * 0.5);
                let places: Vec<_> = new.iter().filter_map(|index| shifted(document, *index, by)).collect();
                if let Err(why) = document.set_places(&places, false) {
                    made = Err(why);
                }
            }
        }
        match made {
            Ok(new) => {
                document.finish_edit(before);
                self.result(Ok(()));
                self.choose(new);
            }
            Err(why) => {
                document.cancel_edit(before);
                self.result(Err(why));
            }
        }
    }

    /// What is under a point of the 3D view.
    fn place_under(&mut self, point: Vec2) -> Option<Vec3> {
        let area = self.view_area.get();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return None };
        if !area.contains(point) {
            return None;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        view.place_under(point, area, &HashSet::new())
    }

    /// Makes a prefab of an entity, which is a copy of it from then on. Both are one step of undo.
    pub(super) fn save_as_prefab(&mut self, id: usize) -> Result<(), String> {
        let document = self.document.as_ref().ok_or("No scene")?;
        let root = self.root.clone().ok_or("No workspace")?;
        let is_part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ');
        let name: String = document.entities[id].name.chars().map(|c| if is_part(c) { c } else { '_' }).collect();
        let name = name.trim();
        let path = super::document::Document::folder(&root, true).join(format!("{name}.prefab.hor"));
        if path.exists() {
            return Err(format!("Prefab {name} already exists. Rename the entity first."));
        }
        let after = document.as_prefab(id, path.clone())?;
        let shown = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let change = super::document::FileChange { path, before: String::new(), after };
        self.write_with_files(vec![change], |document| document.link(id, &shown))?;
        self.push_console(format!("Saved as {shown}. {name} is an instance of it now."), false);
        self.refresh_files();
        self.select(Some(id));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::{InputEvent, Key};

    use super::super::document::Document;
    use super::super::script_saved_tests::{COMMAND, Shown};
    use super::*;

    const YARD: &str = "scene 3d\n\nentity Crate {\n    position: (3, 0.5, 0),\n    PrototypeBlock3D block {},\n}\n\n\
        entity Lamp {\n    position: (3, 4, 0),\n    OmniLight3D light {},\n}\n";

    fn names(shown: &Shown) -> Vec<String> {
        shown.view().document.as_ref().unwrap().entities.iter().map(|node| node.name.clone()).collect()
    }

    fn at(shown: &Shown, id: usize) -> Vec3 {
        shown.view().document.as_ref().unwrap().world3(id).translation.into()
    }

    #[test]
    fn what_is_copied_comes_back_where_it_stood_and_goes_into_another_scene() {
        let mut shown = Shown::new(YARD);
        shown.view_mut().choose(vec![0, 1]);
        let text = shown.view_mut().copy_chosen().unwrap();
        assert!(text.starts_with("entity Crate {") && text.contains("entity Lamp {"), "{text}");
        shown.send(InputEvent::Paste(text.clone()));
        assert_eq!(names(&shown), ["Crate", "Lamp", "Crate2", "Lamp2"]);
        assert_eq!((at(&shown, 2), at(&shown, 3)), (Vec3::new(3.0, 0.5, 0.0), Vec3::new(3.0, 4.0, 0.0)));
        assert_eq!(shown.view().chosen(), [2, 3]);
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), YARD, "one step takes both back");

        // Another scene has something else there, so they stand where one looks, together as they were.
        let mut other = Shown::new("scene 3d\n\nentity Floor {\n    position: (0, 1, 0),\n    PrototypeBlock3D block { size: (40, 2, 40) },\n}\n");
        other.look();
        other.send(InputEvent::Paste(text));
        assert_eq!(names(&other), ["Floor", "Crate", "Lamp"]);
        assert!((at(&other, 1).y - 2.5).abs() < 1e-3, "{}", other.source());
        assert!((at(&other, 2) - at(&other, 1)).distance(Vec3::Y * 3.5) < 1e-3);
    }

    #[test]
    fn cut_takes_away_and_any_other_text_changes_nothing() {
        let mut shown = Shown::new(YARD);
        shown.view_mut().choose(vec![0]);
        shown.send(InputEvent::key(COMMAND, true));
        shown.send(InputEvent::key(Key::X, true));
        shown.send(InputEvent::key(COMMAND, false));
        assert_eq!(names(&shown), ["Lamp"]);
        let before = shown.source();
        shown.send(InputEvent::Paste("a shopping list".into()));
        assert_eq!(shown.source(), before);
        assert!(shown.view().copied.text.contains("Crate"));
    }

    #[test]
    fn a_prefab_takes_the_place_of_what_it_was_made_from() {
        let root = std::env::temp_dir().join(format!("hex-prefab-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        std::fs::write(root.join("project.hor"), "project {\n  name: \"Mine\",\n  namespace: Mine.Game,\n  layers: [world],\n}\n").unwrap();
        let path = root.join("Yard.scene.hor");
        std::fs::write(&path, YARD).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.load(path);
        view.save_as_prefab(0).unwrap();
        let file = root.join("prefabs/Crate.prefab.hor");
        let prefab = std::fs::read_to_string(&file).unwrap();
        assert_eq!(prefab, "prefab 3d\nentity Crate {\n    PrototypeBlock3D block {},\n}\n");
        let source = |view: &EngineWorkspaceView| view.document.as_ref().unwrap().source.clone();
        assert!(source(&view).contains("entity Crate: prefabs.Crate {\n    position: (3, 0.5, 0),\n}\n"), "{}", source(&view));
        assert!(Document::load(&file).is_ok());
        // One step takes back both, and then it can be made again.
        view.history(false);
        assert_eq!(source(&view), YARD);
        assert!(!file.exists());
        view.save_as_prefab(0).unwrap();
        assert!(view.save_as_prefab(0).unwrap_err().contains("already exists"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
