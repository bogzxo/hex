//! A 3D scene or prefab in the preview beside its text, drawn as the Engine workspace draws it. Nothing of it runs: it stands there as
//! its text says, and its scripts aren't even read.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon::components3d::{AssetPath, EnvironmentPresets3D, Garments3D, Materials3D};
use horizon::graphics::Card;
use horizon::scene_view::{SceneView, Steering};
use horizon_core::Rect;
use horizon_input::Event;
use horizon_ui::{EventCtx, Paint};

use super::document::{Document, field_value, unquote};
use super::library3d::{Library3D, show_growth};
use super::presets3d::Presets;
use super::world3d::DocumentWorld3D;

pub(super) struct Side3D {
    library: Rc<Library3D>,
    path: PathBuf,
    scene: DocumentWorld3D,
    stage: SceneView,
    /// What has a line round it, and in which text that is.
    marked: Option<(Option<usize>, u64)>,
}

/// The files of the presets that a scene names, as paths from the folder of its project.
fn named_presets(document: &Document) -> Vec<String> {
    named_files(document, &["preset"])
}

/// The files that this field names anywhere in a document.
fn named_files(document: &Document, field: &[&str]) -> Vec<String> {
    let parts = document.entities.iter().flat_map(|entity| &entity.components);
    let named = parts.filter_map(|part| field_value(&part.fields, &document.source, field)).map(unquote);
    let mut named: Vec<_> = named.filter(|path| path.ends_with(".hor")).collect();
    named.sort_unstable();
    named.dedup();
    named
}

impl Side3D {
    pub fn new(library: Rc<Library3D>, path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            scene: DocumentWorld3D::new(&library.root),
            stage: SceneView::new(&library.meshes).with_steering(Steering::EXPLORE),
            library,
            marked: None,
        }
    }

    /// Whether it shows this file with these models. Another file gets one of its own, since it is looked at from another place.
    pub fn is_of(&self, library: &Rc<Library3D>, path: &Path) -> bool {
        Rc::ptr_eq(&self.library, library) && self.path == path
    }

    fn give_presets(&mut self, document: &Document) {
        let root = &self.library.root;
        let read = |path: String| Some((PathBuf::from(&path), std::fs::read_to_string(root.join(path)).ok()?));
        let presets = Presets::of_files(named_presets(document).into_iter().filter_map(read).collect());
        let own = presets.iter().filter(|preset| preset.wrong.is_none());
        let own = own.filter_map(|preset| {
            let path = preset.path.as_deref()?.to_string_lossy().replace('\\', "/");
            Some((AssetPath::new(&path), preset.values.clone()))
        });
        self.scene.world.resources.insert(EnvironmentPresets3D::new(own));
        self.scene.world.note_given();
    }

    /// The garments and the material files that the document names. The latter come with all that lie beside them, since one can build on
    /// another or have it as a layer.
    fn give_looks(&mut self, document: &Document) {
        let root = &self.library.root;
        let read = |path: &str| std::fs::read_to_string(root.join(path)).map_err(|why| why.to_string());
        let (garments, _) = Garments3D::load(&named_files(document, &["garment"]), read);
        let fabrics: Vec<_> = garments.all().map(|(_, garment)| garment.fabric.as_str().to_owned()).filter(|path| !path.is_empty()).collect();
        let named = [&["material"][..], &["layer", "material"]].into_iter().flat_map(|field| named_files(document, field)).chain(fabrics);
        let folders: BTreeSet<_> = named.map(|path| path.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/"))).collect();
        let files = folders.iter().flat_map(|folder| {
            let entries = std::fs::read_dir(root.join(folder)).into_iter().flatten().flatten();
            entries.filter_map(move |entry| Some(format!("{folder}{}", entry.file_name().to_str()?)))
        });
        let files: Vec<_> = files.filter(|path| path.ends_with(".material.hor")).collect();
        let (materials, _) = Materials3D::load(&files, read);
        materials.provide(&mut self.scene.world);
        garments.provide(&mut self.scene.world);
    }

    /// These files are others now. Prefabs are read again, and the layers of the project with its own file.
    pub fn files_changed(&mut self, files: &[PathBuf]) {
        let ends = |path: &&PathBuf, end: &str| path.to_string_lossy().to_lowercase().ends_with(end);
        let prefabs: Vec<_> = files.iter().filter(|path| ends(path, ".prefab.hor")).cloned().collect();
        let layers = files.iter().any(|path| ends(&path, "project.hor"));
        if !prefabs.is_empty() || layers {
            self.scene.files_changed(&prefabs, layers);
        }
    }

    pub fn draw(&mut self, document: &Document, chosen: Option<usize>, area: Rect, card: Option<&Card>, frame: &mut horizon::Frame) {
        if self.scene.read(document) {
            self.give_presets(document);
            self.give_looks(document);
        }
        self.library.provide(&mut self.scene.world);
        show_growth(&mut self.scene.world, frame);
        let waits_for_growth = self.scene.world.resources.get::<horizon::components3d::Growths3D>()
            .is_some_and(horizon::components3d::Growths3D::awaits_models);
        let marked = Some((chosen, document.revision()));
        if self.marked != marked {
            self.marked = marked;
            self.stage.extractor.mark(chosen.into_iter().flat_map(|index| self.scene.family(index)));
        }
        self.stage.draw(&self.scene.world, area, &[], card, frame);
        if waits_for_growth {
            self.library.provide(&mut self.scene.world);
            show_growth(&mut self.scene.world, frame);
            if !self.scene.world.resources.get::<horizon::components3d::Growths3D>()
                .is_some_and(horizon::components3d::Growths3D::awaits_models)
            {
                horizon::scene_view::wake(frame, 0.0);
            }
        }
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect) {
        self.stage.paint_in(ctx, area);
    }

    /// Why the text can't be shown as it is now, although it can be read.
    pub fn unreadable(&self) -> Option<&str> {
        self.scene.unreadable.as_deref()
    }

    /// Goes on with a movement of the camera, and returns the entity that a click has found, `Some(None)` beside all of them.
    pub fn tick(&mut self, ctx: &mut EventCtx, dt: f32) -> Option<Option<usize>> {
        self.stage.advance(ctx, dt);
        let found = self.stage.take_click()?;
        Some(found.and_then(|id| self.scene.index_of(id)))
    }

    pub const fn is_held(&self) -> bool {
        self.stage.is_held()
    }

    /// In the Engine workspace the left button chooses and drags. Here it turns the scene, and one that stays where it is chooses.
    pub fn event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) {
        self.stage.event_in(ctx, event, area, |_| None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_only_the_presets_that_the_scene_names() {
        let text = "scene 3d\nentity Hall {\n    EnvironmentVolume3D volume {\n        preset: \"weather/fog.environment.hor\",\n    },\n}\nentity Yard {\n    EnvironmentVolume3D volume {\n        preset: \"weather/fog.environment.hor\",\n    },\n}\n";
        let document = Document::parse("a.scene.hor".into(), text.into()).expect("a scene");
        assert_eq!(named_presets(&document), ["weather/fog.environment.hor"]);
    }
}
