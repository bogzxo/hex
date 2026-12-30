//! Camera views kept with the project so that a scene can be seen from the same places again.

use std::collections::{BTreeMap, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use glam::{Vec2, Vec3};
use horizon::scene_view::ViewCamera;
use horizon_input::Key;
use serde::{Deserialize, Serialize};

use super::{Chip, Viewport3D};
use crate::answers;
use crate::engine::{Edit, EngineWorkspaceView, Hit, Popup, heading, pipeline};

const KEYS: [Key; 9] = [
    Key::Number1, Key::Number2, Key::Number3, Key::Number4, Key::Number5,
    Key::Number6, Key::Number7, Key::Number8, Key::Number9,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::engine) enum ViewMenu {
    List,
    Slot(usize),
    ConfirmDelete(usize),
}

#[derive(Clone)]
pub(in crate::engine) enum SetMenu {
    Actions(String),
    ConfirmDelete(String),
}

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
pub(in crate::engine) struct SelectionSet {
    pub name: String,
    pub paths: Vec<Vec<String>>,
}

impl SavedViews {
    fn file(root: &Path) -> PathBuf {
        root.join(".hex/viewport.json")
    }

    pub(super) fn read(root: &Path) -> Result<Self, String> {
        let path = Self::file(root);
        let failed = |why| format!("Can't read {}. {why}", path.display());
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|why| failed(why.to_string())),
            Err(why) if why.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(why) => Err(failed(why.to_string())),
        }
    }

    fn write(&self, root: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        crate::editor::write_atomic(&Self::file(root), &bytes).map_err(|error| error.to_string())
    }
}

type Saved = Result<(SavedViews, String), String>;
type EditSaved = Box<dyn FnOnce(&mut SavedViews) -> Result<String, String> + Send>;

struct Write {
    root: PathBuf,
    edit: EditSaved,
    reply: answers::Teller<Saved>,
}

/// A single writer makes each operation read the previous one's result, even if another viewport queued it.
fn writer() -> Result<&'static Sender<Write>, String> {
    static WRITER: OnceLock<Result<Sender<Write>, String>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (send, queue) = channel::<Write>();
        std::thread::Builder::new().name("hex-viewport-save".into()).spawn(move || {
            for Write { root, edit, reply } in queue {
                let saved = SavedViews::read(&root).and_then(|mut state| {
                    let notice = edit(&mut state)?;
                    state.write(&root)?;
                    Ok((state, notice))
                });
                let _ = reply.send(saved);
            }
        }).map_err(|why| why.to_string())?;
        Ok(send)
    }).as_ref().map_err(Clone::clone)
}

#[derive(Default)]
pub(super) struct ViewSaves(VecDeque<Receiver<Saved>>);

impl ViewSaves {
    fn push(&mut self, root: &Path, edit: impl FnOnce(&mut SavedViews) -> Result<String, String> + Send + 'static) -> Result<(), String> {
        let (reply, answer) = answers::channel();
        writer()?.send(Write { root: root.to_owned(), edit: Box::new(edit), reply })
            .map_err(|_| "The viewport save worker stopped.".to_owned())?;
        self.0.push_back(answer);
        Ok(())
    }

    pub(super) fn poll(&mut self) -> Option<Saved> {
        let answer = match self.0.front()?.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("The viewport save ended unexpectedly.".to_owned()),
        };
        self.0.pop_front();
        Some(answer)
    }
}

impl Drop for ViewSaves {
    fn drop(&mut self) {
        for answer in self.0.drain(..) {
            match answer.recv() {
                Ok(Ok(_)) => {}
                Ok(Err(why)) => horizon::core::log_warning!("Viewport save failed: {why}"),
                Err(why) => horizon::core::log_warning!("Viewport save did not finish: {why}"),
            }
        }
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
        if menu.iter().any(|(_, hit)| matches!(hit, Hit::View3D(Chip::SavedView(_)))) {
            menu.push(("Manage Saved Views\u{2026}".to_owned(), Hit::View3D(Chip::ManageViews(ViewMenu::List))));
        }
        menu
    }

    pub(super) fn recall_saved_view(&mut self, slot: usize) {
        if let Some(camera) = self.saved_view(slot).map(|view| view.camera(self.stage.camera.speed)) {
            self.stage.camera = camera;
        }
    }

    pub(super) fn save_view(&mut self, slot: usize, name: Option<&str>) -> Result<(), String> {
        if slot >= KEYS.len() {
            return Err("Choose a saved view from 1 to 9.".to_owned());
        }
        let key = self.view_key();
        let name = name.map_or_else(|| format!("View {}", slot + 1), str::to_owned);
        let mut view = SavedView::at(&self.stage.camera, name);
        self.view_saves.push(&self.library.root, move |saved| {
            let place = &mut saved.scenes.entry(key).or_default()[slot];
            if let Some(before) = place {
                view.name.clone_from(&before.name);
            }
            let notice = format!("Saved view {}", view.name);
            *place = Some(view);
            Ok(notice)
        })
    }

    fn edit_view(&mut self, slot: usize, name: Option<String>) -> Result<(), String> {
        let key = self.view_key();
        self.view_saves.push(&self.library.root, move |saved| {
            let place = saved.scenes.get_mut(&key).and_then(|slots| slots.get_mut(slot)).ok_or("That saved view is missing.")?;
            let before = place.as_mut().ok_or("That saved view is missing.")?;
            if let Some(name) = name {
                before.name = name;
                Ok(format!("Renamed saved view to {}", before.name))
            } else {
                let notice = format!("Deleted saved view {}", before.name);
                *place = None;
                Ok(notice)
            }
        })
    }

    pub(in crate::engine) fn selection_sets(&self) -> &[SelectionSet] {
        self.saved_views.selections.get(&self.view_key()).map_or(&[], Vec::as_slice)
    }

    fn save_set(&mut self, name: &str, paths: Vec<Vec<String>>) -> Result<(), String> {
        let key = self.view_key();
        let saved = SelectionSet { name: name.to_owned(), paths };
        self.view_saves.push(&self.library.root, move |views| {
            let notice = format!("Saved selection {}", saved.name);
            let sets = views.selections.entry(key).or_default();
            if let Some(before) = sets.iter_mut().find(|set| set.name.eq_ignore_ascii_case(&saved.name)) {
                *before = saved;
            } else {
                sets.push(saved);
            }
            Ok(notice)
        })
    }

    fn edit_set(&mut self, existing: String, name: Option<String>) -> Result<(), String> {
        let key = self.view_key();
        self.view_saves.push(&self.library.root, move |views| {
            let sets = views.selections.get_mut(&key).ok_or("That selection set is missing.")?;
            let index = sets.iter().position(|set| set.name == existing).ok_or("That selection set is missing.")?;
            if let Some(name) = name {
                if sets.iter().enumerate().any(|(other, set)| other != index && set.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("A selection set named {name} already exists."));
                }
                sets[index].name = name;
                Ok(format!("Renamed selection set to {}", sets[index].name))
            } else {
                sets.remove(index);
                Ok(format!("Deleted selection set {existing}"))
            }
        })
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn manage_views_menu(&self, menu: ViewMenu) -> Vec<(String, Hit)> {
        let view = self.view3d.borrow();
        let Some(view) = view.as_ref() else { return vec![] };
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        match menu {
            ViewMenu::List => {
                let list = (0..KEYS.len()).filter_map(|slot| {
                    let saved = view.saved_view(slot)?;
                    Some(entry(&saved.name, Chip::ManageViews(ViewMenu::Slot(slot))))
                });
                std::iter::once(heading("Manage Saved Views")).chain(list).collect()
            }
            ViewMenu::Slot(slot) => {
                let Some(saved) = view.saved_view(slot) else { return vec![] };
                vec![
                    heading(&saved.name),
                    entry("Save Current View Here", Chip::SaveView(slot)),
                    entry("Rename\u{2026}", Chip::RenameView(slot)),
                    entry("Delete\u{2026}", Chip::ManageViews(ViewMenu::ConfirmDelete(slot))),
                ]
            }
            ViewMenu::ConfirmDelete(slot) => {
                let Some(saved) = view.saved_view(slot) else { return vec![] };
                vec![heading(&saved.name), entry("Delete Saved View", Chip::DeleteView(slot)), entry("Cancel", Chip::ManageViews(ViewMenu::Slot(slot)))]
            }
        }
    }

    pub(super) fn begin_rename_view(&mut self, slot: usize) {
        if !self.running
            && let Some(name) = self.view3d.get_mut().as_ref().and_then(|view| view.saved_view(slot)).map(|view| view.name.clone())
        {
            self.begin_edit(Edit::SavedView(slot), name);
        }
    }

    pub(in crate::engine) fn rename_view(&mut self, slot: usize, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the saved view a name.".into());
        }
        let view = self.view3d.get_mut().as_mut().ok_or("No 3D viewport is open.")?;
        view.edit_view(slot, Some(name.to_owned()))
    }

    pub(super) fn delete_view(&mut self, slot: usize) {
        if !self.running && let Some(view) = self.view3d.get_mut().as_mut() {
            let result = view.edit_view(slot, None);
            self.result(result);
        }
    }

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

    pub(in crate::engine) fn manage_sets_menu(&self, menu: &SetMenu) -> Vec<(String, Hit)> {
        match menu {
            SetMenu::Actions(name) => vec![
                heading(name),
                ("Rename\u{2026}".into(), Hit::RenameSet(name.clone())),
                ("Delete\u{2026}".into(), Hit::ConfirmDeleteSet(name.clone())),
            ],
            SetMenu::ConfirmDelete(name) => vec![heading(name), ("Delete Selection Set".into(), Hit::DeleteSet(name.clone())), ("Cancel".into(), Hit::ManageSet(name.clone()))],
        }
    }

    pub(in crate::engine) fn manage_set(&mut self, index: usize) {
        if !self.running
            && let Some(name) = self.view3d.get_mut().as_ref().and_then(|view| view.selection_sets().get(index)).map(|set| set.name.clone())
        {
            self.popup = Some(Popup::ManageSets(SetMenu::Actions(name)));
        }
    }

    pub(in crate::engine) fn begin_rename_set(&mut self, name: String) {
        self.popup = None;
        self.begin_edit(Edit::RenameSet(name.clone()), name);
    }

    pub(in crate::engine) fn rename_set(&mut self, existing: String, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the selection set a name.".into());
        }
        let view = self.view3d.get_mut().as_mut().ok_or("No 3D viewport is open.")?;
        view.edit_set(existing, Some(name.to_owned()))
    }

    pub(in crate::engine) fn delete_set(&mut self, name: String) {
        self.popup = None;
        if !self.running && let Some(view) = self.view3d.get_mut().as_mut() {
            let result = view.edit_set(name, None);
            self.result(result);
        }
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
        let (chosen, missing) = {
            let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut().as_ref()) else { return };
            let Some(set) = view.selection_sets().get(at) else { return };
            let numbered = pipeline::numbered_paths(document);
            let by_path: std::collections::HashMap<_, _> = numbered.iter().enumerate().map(|(id, path)| (path, id)).collect();
            let found = set.paths.iter().filter_map(|path| by_path.get(path).copied()).collect::<Vec<_>>();
            let missing = set.paths.len() - found.len();
            (found, missing)
        };
        if chosen.is_empty() {
            self.result(Err("Nothing in that selection set is still in this scene.".to_owned()));
        } else {
            self.choose(chosen);
            if missing > 0 {
                self.push_console(format!("Entities missing from the selection set ({missing})"), false);
            }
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
    use crate::engine::script_saved_tests::Shown;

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
        drop(editor);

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
        drop(first);
        drop(second);
        let reopened = Viewport3D::new(library, &path);
        assert!(reopened.has_saved_view(0));
        assert_eq!(reopened.selection_sets()[0].paths, lights);
    }

    #[test]
    fn a_malformed_file_is_left_as_it_is_when_a_save_is_requested() {
        let folder = tempfile::tempdir().unwrap();
        let path = SavedViews::file(folder.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{unfinished").unwrap();
        let library = Library3D::new(folder.path());
        let mut view = Viewport3D::new(library, &folder.path().join("Yard.scene.hor"));
        view.save_view(0, Some("Roof")).unwrap();
        let error = view.view_saves.0.pop_front().unwrap().recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap_err();
        assert!(error.starts_with("Can't read"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{unfinished");
    }

    #[test]
    fn saving_an_occupied_slot_keeps_its_name() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Yard.scene.hor");
        let mut view = Viewport3D::new(Library3D::new(folder.path()), &path);
        view.save_view(0, Some("Roof")).unwrap();
        view.stage.camera.position.x += 8.0;
        view.save_view(0, Some("Wall")).unwrap();
        let position = view.stage.camera.position.to_array();
        drop(view);
        let saved = SavedViews::read(folder.path()).unwrap();
        let saved = saved.scenes["Yard.scene.hor"][0].as_ref().unwrap();
        assert_eq!(saved.name, "Roof");
        assert_eq!(saved.position, position);
    }

    #[test]
    fn naming_and_deleting_slots_preserves_the_other_queued_views() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Yard.scene.hor");
        let mut view = Viewport3D::new(Library3D::new(folder.path()), &path);
        view.save_view(0, Some("Roof")).unwrap();
        view.save_view(1, Some("Wall")).unwrap();
        view.edit_view(1, Some("Boundary".to_owned())).unwrap();
        view.edit_view(0, None).unwrap();
        drop(view);
        let saved = SavedViews::read(folder.path()).unwrap();
        let slots = &saved.scenes["Yard.scene.hor"];
        assert!(slots[0].is_none());
        assert_eq!(slots[1].as_ref().unwrap().name, "Boundary");
    }

    #[test]
    fn a_set_cannot_be_renamed_over_another_set() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Yard.scene.hor");
        let mut view = Viewport3D::new(Library3D::new(folder.path()), &path);
        view.save_set("Lamp", vec![vec!["Lamp".into()]]).unwrap();
        view.save_set("Bench", vec![vec!["Bench".into()]]).unwrap();
        view.edit_set("Lamp".into(), Some("bench".into())).unwrap();
        let reply = view.view_saves.0.pop_back().unwrap().recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(reply.unwrap_err().contains("already exists"));
        drop(view);
        let saved = SavedViews::read(folder.path()).unwrap();
        let names = saved.selections["Yard.scene.hor"].iter().map(|set| set.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names, ["Lamp", "Bench"]);
    }

    #[test]
    fn an_incomplete_selection_set_recalls_what_is_left_and_says_how_many_are_missing() {
        let mut shown = Shown::new("scene 3d\nentity Lamp {}\nentity Bench {}\n");
        shown.look();
        let view = shown.view_mut().view3d.get_mut().as_mut().unwrap();
        view.saved_views.selections.insert(view.view_key(), vec![SelectionSet {
            name: "Fixtures".into(), paths: vec![vec!["Bench".into()], vec!["Removed".into()], vec!["Gone".into()]],
        }]);
        shown.view_mut().recall_selection_set(0);
        assert_eq!(shown.view().chosen(), [1]);
        assert!(shown.view().said().iter().any(|line| line.contains("Entities missing from the selection set (2)")));
    }
}
