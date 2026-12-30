//! Camera views kept with the project so that a scene can be seen from the same places again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use horizon::scene_view::ViewCamera;
use horizon_input::Key;
use serde::{Deserialize, Serialize};

use super::{Chip, Viewport3D};
use crate::engine::{Edit, EngineWorkspaceView, Hit, Popup, heading, pipeline};

const KEYS: [Key; 9] = [
    Key::Number1, Key::Number2, Key::Number3, Key::Number4, Key::Number5,
    Key::Number6, Key::Number7, Key::Number8, Key::Number9,
];
pub(super) const NUMBERS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
pub(super) const SAVE_KEYS: [&str; 9] = ["Shift+1", "Shift+2", "Shift+3", "Shift+4", "Shift+5", "Shift+6", "Shift+7", "Shift+8", "Shift+9"];

pub(super) fn slot(key: Key) -> Option<usize> {
    KEYS.iter().position(|&known| known == key)
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct SavedView {
    name: String,
    position: [f32; 3],
    angles: [f32; 2],
    distance: f32,
    fov: f32,
    orthographic: bool,
}

impl SavedView {
    fn at(camera: &ViewCamera, name: String) -> Self {
        Self {
            name, position: camera.position.to_array(), angles: camera.angles.to_array(),
            distance: camera.distance, fov: camera.fov, orthographic: camera.is_orthographic,
        }
    }

    fn camera(&self, speed: f32) -> ViewCamera {
        let mut camera = ViewCamera::default();
        camera.position = Vec3::from(self.position);
        camera.angles = Vec2::from(self.angles);
        camera.distance = self.distance.clamp(0.05, 20_000.0);
        camera.fov = self.fov.clamp(1.0, 175.0);
        camera.is_orthographic = self.orthographic;
        camera.speed = speed;
        camera
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct SavedViews {
    scenes: BTreeMap<String, [Option<SavedView>; 9]>,
    selections: BTreeMap<String, Vec<SelectionSet>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct SelectionSet {
    name: String,
    paths: Vec<Vec<String>>,
}

impl SavedViews {
    fn file(root: &Path) -> PathBuf {
        root.join(".hex/viewport.json")
    }

    pub(super) fn read(root: &Path) -> Self {
        std::fs::read_to_string(Self::file(root)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    fn write(&self, root: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        crate::editor::write_atomic(&Self::file(root), &bytes).map_err(|error| error.to_string())
    }
}

impl Viewport3D {
    fn view_key(&self) -> String {
        self.path.strip_prefix(&self.library.root).unwrap_or(&self.path).to_string_lossy().replace('\\', "/")
    }

    fn saved_view(&self, slot: usize) -> Option<&SavedView> {
        self.saved_views.scenes.get(&self.view_key())?.get(slot)?.as_ref()
    }

    pub(super) fn has_saved_view(&self, slot: usize) -> bool {
        self.saved_view(slot).is_some()
    }

    pub(super) fn saved_view_menu(&self) -> Vec<(String, Hit)> {
        let mut menu = vec![heading("Saved Views")];
        menu.extend((0..KEYS.len()).filter_map(|slot| {
            let name = self.saved_view(slot)?.name.clone();
            Some((name, Hit::View3D(Chip::SavedView(slot))))
        }));
        if let Some(slot) = (0..KEYS.len()).find(|&slot| !self.has_saved_view(slot)) {
            menu.push(("Save View".to_owned(), Hit::View3D(Chip::SaveView(slot))));
        }
        menu
    }

    pub(super) fn recall_saved_view(&mut self, slot: usize) {
        if let Some(camera) = self.saved_view(slot).map(|view| view.camera(self.stage.camera.speed)) {
            self.stage.camera = camera;
        }
    }

    pub(super) fn save_view(&mut self, slot: usize, name: Option<&str>) -> Result<(), String> {
        let key = self.view_key();
        let mut views = SavedViews::read(&self.library.root);
        let places = views.scenes.entry(key).or_default();
        let place = places.get_mut(slot).ok_or("Choose a saved view from 1 to 9.")?;
        let name = name.map(str::to_owned).or_else(|| place.as_ref().map(|view| view.name.clone())).unwrap_or_else(|| format!("View {}", slot + 1));
        *place = Some(SavedView::at(&self.stage.camera, name));
        views.write(&self.library.root)?;
        self.saved_views = views;
        Ok(())
    }

    fn selection_sets(&self) -> &[SelectionSet] {
        self.saved_views.selections.get(&self.view_key()).map_or(&[], Vec::as_slice)
    }

    fn save_set(&mut self, name: &str, paths: Vec<Vec<String>>) -> Result<(), String> {
        let mut views = SavedViews::read(&self.library.root);
        let sets = views.selections.entry(self.view_key()).or_default();
        let saved = SelectionSet { name: name.to_owned(), paths };
        if let Some(before) = sets.iter_mut().find(|set| set.name.eq_ignore_ascii_case(name)) {
            *before = saved;
        } else {
            sets.push(saved);
        }
        views.write(&self.library.root)?;
        self.saved_views = views;
        Ok(())
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn selection_sets_menu(&self) -> Vec<(String, Hit)> {
        let view = self.view3d.borrow();
        let Some(view) = view.as_ref() else { return vec![] };
        let mut menu = Vec::new();
        if self.selected().is_some() {
            menu.push(("Save Selection\u{2026}".to_owned(), Hit::Arrange(super::Arrange::SaveSelection)));
        }
        if !view.selection_sets().is_empty() {
            menu.push(heading("Selection Sets"));
            menu.extend(view.selection_sets().iter().enumerate().map(|(at, set)| {
                (format!("{} ({})", set.name, set.paths.len()), Hit::SelectionSet(at))
            }));
        }
        menu
    }

    pub(in crate::engine) fn begin_save_selection(&mut self) {
        if !self.running && self.selected().is_some() {
            self.popup = None;
            self.begin_edit(Edit::SelectionSet, String::new());
        }
    }

    pub(in crate::engine) fn save_selection_set(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the selection set a name.".to_owned());
        }
        let chosen = self.chosen();
        let document = self.document.as_ref().ok_or("No scene is open.")?;
        let view = self.view3d.get_mut().as_mut().ok_or("No 3D viewport is open.")?;
        let numbered = pipeline::numbered_paths(document);
        let paths: Vec<_> = chosen.into_iter().filter_map(|index| numbered.get(index).cloned()).collect();
        if paths.is_empty() {
            return Err("Choose something to save.".to_owned());
        }
        view.save_set(name, paths)
    }

    pub(in crate::engine) fn recall_selection_set(&mut self, at: usize) {
        self.popup = None;
        let chosen = {
            let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut().as_ref()) else { return };
            let Some(set) = view.selection_sets().get(at) else { return };
            let numbered = pipeline::numbered_paths(document);
            let by_path: std::collections::HashMap<_, _> = numbered.iter().enumerate().map(|(id, path)| (path, id)).collect();
            set.paths.iter().filter_map(|path| by_path.get(path).copied()).collect::<Vec<_>>()
        };
        if chosen.is_empty() {
            self.result(Err("Nothing in that selection set is still in this scene.".to_owned()));
        } else {
            self.choose(chosen);
        }
    }

    pub(in crate::engine) fn show_selection_sets(&mut self) {
        if !self.running {
            self.turn_menu(Popup::SelectionSets);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::library3d::Library3D;

    #[test]
    fn saved_views_are_read_again_for_their_scene() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Yard.scene.hor");
        let library = Library3D::new(folder.path());
        let mut editor = Viewport3D::new(library.clone(), &path);
        editor.stage.camera.position = Vec3::new(1800.0, 24.0, -290.0);
        editor.stage.camera.is_orthographic = true;
        let before = editor.stage.camera.clone();
        editor.save_view(1, Some("Overlook")).unwrap();

        let mut opened = Viewport3D::new(library.clone(), &path);
        assert!(opened.saved_view_menu().iter().any(|(name, _)| name == "Overlook"));
        opened.recall_saved_view(slot(Key::Number2).unwrap());
        assert_eq!(opened.stage.camera, before);
        let other = Viewport3D::new(library, &folder.path().join("Forest.scene.hor"));
        assert!(!other.has_saved_view(1));
    }

    #[test]
    fn selection_sets_survive_reopening_without_replacing_saved_views() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Yard.scene.hor");
        let library = Library3D::new(folder.path());
        let mut first = Viewport3D::new(library.clone(), &path);
        let mut second = Viewport3D::new(library.clone(), &path);
        let lights = vec![vec!["Court".to_owned(), "Lamp".to_owned()]];
        first.save_view(0, Some("Roof")).unwrap();
        second.save_set("Street Lamps", lights.clone()).unwrap();
        let reopened = Viewport3D::new(library, &path);
        assert!(reopened.has_saved_view(0));
        assert_eq!(reopened.selection_sets()[0].paths, lights);
    }
}
