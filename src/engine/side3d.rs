//! A 3D scene or prefab in the preview beside its text, drawn as the Engine workspace draws it. Nothing of it runs: it stands there as
//! its text says, and its scripts aren't even read.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use horizon::components3d::{AssetPath, EnvironmentPresets3D};
use horizon::graphics::{Card, GpuLayer};
use horizon::render3d::{PickAnswer, PickTicket};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{EventCtx, Paint};

use super::document::{Document, field_value, unquote};
use super::library3d::Library3D;
use super::presets3d::Presets;
use super::stage3d::{CLICK, CameraInput, Stage3D};
use super::world3d::DocumentWorld3D;

/// The other viewports have 1 to 3.
const LAYER: GpuLayer = GpuLayer(4);

pub(super) struct Side3D {
    library: Rc<Library3D>,
    path: PathBuf,
    scene: DocumentWorld3D,
    stage: Stage3D,
    /// Where the left button went down. It turns the scene, and one that stays where it is chooses.
    pressed: Option<Vec2>,
    pick: Option<PickTicket>,
    /// What has a line round it, and in which text that is.
    marked: Option<(Option<usize>, u64)>,
}

/// The files of the presets that a scene names, as paths from the folder of its project.
fn named_presets(document: &Document) -> Vec<String> {
    let parts = document.entities.iter().flat_map(|entity| &entity.components);
    let named = parts.filter_map(|part| field_value(&part.fields, &document.source, &["preset"])).map(unquote);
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
            stage: Stage3D::new(&library.meshes, LAYER),
            library,
            pressed: None,
            pick: None,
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
        }
        self.library.provide(&mut self.scene.world);
        let marked = Some((chosen, document.revision()));
        if self.marked != marked {
            self.marked = marked;
            self.stage.extractor.mark(chosen.into_iter().flat_map(|index| self.scene.family(index)));
        }
        self.stage.draw(&self.scene.world, area, &[], card, frame);
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect) {
        self.stage.paint(ctx, area);
    }

    /// Why the text can't be shown as it is now, although it can be read.
    pub fn unreadable(&self) -> Option<&str> {
        self.scene.unreadable.as_deref()
    }

    /// Goes on with a movement of the camera, and returns the entity that a click has found, `Some(None)` beside all of them.
    pub fn tick(&mut self, ctx: &mut EventCtx, dt: f32) -> Option<Option<usize>> {
        if self.stage.step(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        let answer = self.stage.extractor.picked(self.pick?);
        let found = match answer {
            // It comes a few frames after the question.
            PickAnswer::Pending => {
                ctx.redraw();
                return None;
            }
            PickAnswer::Nothing => None,
            PickAnswer::Hit(hit) => self.stage.extractor.entity_at(&hit).and_then(|id| self.scene.index_of(id)),
        };
        self.pick = None;
        Some(found)
    }

    pub const fn is_held(&self) -> bool {
        self.stage.is_held()
    }

    pub fn event(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) {
        let mut event = event.clone();
        if let InputEvent::Pointer(pointer) = &event.event {
            match pointer.phase {
                // In the Engine workspace the left button chooses and drags, and Alt with it turns the scene. Here nothing is dragged.
                Phase::Down if pointer.button == MouseButton::Left && area.contains(pointer.position) => {
                    self.pressed = Some(pointer.position);
                    event.modifiers.alt = true;
                }
                Phase::Move if self.pressed.is_some_and(|from| from.distance(pointer.position) >= CLICK) => self.pressed = None,
                Phase::Up => {
                    if let Some(at) = self.pressed.take() {
                        self.pick = Some(self.stage.pick(at, area));
                    }
                }
                Phase::Cancel => self.pressed = None,
                _ => {}
            }
        }
        if !matches!(self.stage.camera_event(ctx, &event, area, |_| None), CameraInput::Nothing) {
            ctx.redraw();
        }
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
