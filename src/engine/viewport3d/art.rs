//! Fits project models and prefabs to the currently selected blocks.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use horizon_ui::EventCtx;

use super::super::building_art;
use super::super::document::{Art, Bounds, Document, Fit, With, stem_of};
use super::super::world3d::DocumentWorld3D;
use super::super::file_editor::project_file;
use super::super::{Category, EngineWorkspaceView, Popup};
use super::scattering::Offers;
use super::tool_panel::{Line, Part};
use super::{LOADING, Viewport3D};

pub(super) const ASSET: u8 = 120;
const FIT: u8 = 121;
const REPLACE: u8 = 122;
const RESTORE: u8 = 123;
const CLOSE: u8 = 124;

pub(super) struct ArtPanel {
    asset: String,
    fit: Fit,
    chosen: Vec<usize>,
    revision: u64,
    can_restore: bool,
    reading: Option<Receiver<Result<Vec<Option<Bounds>>, String>>>,
    bounds: Vec<Option<Bounds>>,
    fault: Option<String>,
}

impl ArtPanel {
    fn lines(&self, loading: bool) -> Vec<Line> {
        let name = if self.asset.is_empty() {
            "Choose a model or prefab"
        } else {
            stem_of(&self.asset)
        };
        let fit = match self.fit {
            Fit::None => 0,
            Fit::Uniform => 1,
            Fit::Stretch => 2,
        };
        let mut lines = vec![
            Line::Title("Replace with Art"),
            Line::Menu(
                ASSET,
                "Asset",
                name.into(),
                "Models and prefabs in the project",
            ),
            Line::Pick(
                FIT,
                &["None", "Uniform", "Stretch"],
                fit,
                "How the art is fitted to the block",
            ),
            Line::Buttons(vec![
                (CLOSE, "Cancel".into(), "Close this panel"),
                (REPLACE, "Replace".into(), "Replace the selected blocks"),
            ]),
        ];
        if self.can_restore {
            lines.push(Line::Said(RESTORE, "Restore Blocks".into(), "Bring back the selected blocks"));
        }
        if loading || self.reading.is_some() {
            lines.push(Line::Note("Measuring blocks and project assets…".into()));
        } else if let Some(fault) = &self.fault {
            lines.push(Line::Note(fault.clone()));
        }
        lines
    }
}

impl EngineWorkspaceView {
    pub(in super::super) fn begin_art(&mut self) {
        let chosen = self.chosen();
        let (Some(root), Some(document), Some(view)) =
            (&self.project, &self.document, self.view3d.get_mut())
        else {
            return;
        };
        if self.running || chosen.is_empty() {
            return;
        }
        let (send, receive) = channel();
        let (root, path, text, targets) = (root.clone(), document.path.clone(), document.source.clone(), chosen.clone());
        let work = move || {
            let result = Document::parse(path, text).map(|scene_doc| {
                let mut scene = DocumentWorld3D::new(&root);
                scene.read(&scene_doc);
                targets.into_iter().map(|index| {
                    building_art::block_bounds(&root, &scene.world, scene.id_of(index)?)
                }).collect()
            });
            let _ = send.send(result);
        };
        let started = std::thread::Builder::new().name("hex-art-targets".into()).spawn(work);
        view.clear_kit();
        view.clear_shape_tools();
        view.art = Some(ArtPanel {
            asset: String::new(),
            fit: Fit::Uniform,
            revision: document.revision(),
            can_restore: chosen.iter().all(|&id| document.art_replacement(id).is_some()),
            chosen,
            reading: started.as_ref().ok().map(|_| receive),
            bounds: Vec::new(),
            fault: started.err().map(|why| format!("Can't start measuring the blocks. {why}")),
        });
        self.start_building_catalogue(Offers::Art);
    }

    pub(in super::super) fn restore_art(&mut self) {
        let chosen = self.chosen();
        self.restore_art_targets(&chosen);
    }

    fn restore_art_targets(&mut self, chosen: &[usize]) {
        if self.running {
            return;
        }
        let Some(document) = &mut self.document else { return };
        let result = document.swap_all(chosen, With::RestoreBlocks).map(|_| ());
        if result.is_ok() && let Some(view) = self.view3d.get_mut() {
            view.art = None;
        }
        self.result(result);
    }

    fn restore_art_panel(&mut self) {
        let Some(document) = &self.document else { return };
        let Some(panel) = self.view3d.get_mut().as_ref().and_then(|view| view.art.as_ref()) else { return };
        if document.revision() != panel.revision {
            self.result(Err("The scene changed. Open Replace with Art again.".into()));
            return;
        }
        let chosen = panel.chosen.clone();
        self.restore_art_targets(&chosen);
    }

    pub(super) fn press_art(&mut self, action: Part) {
        if action == Part::Press(ASSET) {
            return self.offer(Offers::Art);
        }
        if action == Part::Press(RESTORE) {
            return self.restore_art_panel();
        }
        let (Some(root), Some(document), Some(view)) = (&self.project, &mut self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(panel) = &mut view.art else { return };
        match action {
            Part::Pick(FIT, choice) => {
                panel.fit = [Fit::None, Fit::Uniform, Fit::Stretch][usize::from(choice)];
            }
            Part::Press(CLOSE) => view.art = None,
            Part::Press(REPLACE) => {
                let result = (|| {
                    if self.running || panel.revision != document.revision() {
                        return Err("The scene changed. Open Replace with Art again.".into());
                    }
                    if panel.asset.is_empty() {
                        return Err("Choose a model or prefab first.".into());
                    }
                    if view.art_catalogue.files().binary_search(&panel.asset).is_err() {
                        return Err("Choose a model or prefab in this project.".into());
                    }
                    let model = horizon::components3d::AssetPath::new(&panel.asset);
                    if !project_file(root, std::path::Path::new(model.file()))?.is_file() {
                        return Err("The asset was moved or removed.".into());
                    }
                    let named = view.art_catalogue.get(&panel.asset);
                    let bounds = if panel.fit == Fit::None {
                        named.and_then(|asset| asset.bounds.as_ref().ok().copied())
                    } else {
                        if panel.reading.is_some() {
                            return Err("The blocks are still being measured.".into());
                        }
                        if let Some(fault) = &panel.fault {
                            return Err(fault.clone());
                        }
                        let asset = named.ok_or_else(|| {
                            if view.art_catalogue.entries().contains_key(&panel.asset) {
                                "Measuring the asset stopped before finishing."
                            } else {
                                "The asset is still being measured."
                            }
                        })?;
                        Some(asset.bounds.as_ref().copied().map_err(Clone::clone)?)
                    };
                    let art = Art {
                        file: &panel.asset,
                        prefab: panel.asset.ends_with(".prefab.hor"),
                        fit: panel.fit,
                        bounds,
                        targets: &panel.bounds,
                    };
                    document.swap_all(&panel.chosen, With::Art(art))
                })();
                if result.is_ok() {
                    view.art = None;
                }
                self.result(result.map(|_| ()));
            }
            _ => {}
        }
    }

    pub(super) fn art_offers(&self) -> Vec<(String, String)> {
        let held = self.view3d.borrow();
        let Some(view) = held.as_ref() else { return Vec::new() };
        let Some(art) = &view.art else { return Vec::new() };
        let wanted = art.bounds.first().copied().flatten();
        let mut files: Vec<_> = view.art_catalogue.files().iter().map(|file| {
            let actual = view.art_catalogue.get(file).and_then(|asset| asset.bounds.as_ref().ok().copied());
            let distance = actual.zip(wanted)
                .map_or(f32::INFINITY, |(actual, wanted)| building_art::size_error(wanted, actual));
            (distance, file)
        }).collect();
        files.sort_by(|(a, x), (b, y)| a.total_cmp(b).then(x.cmp(y)));
        files.into_iter().map(|(_, file)| (file.clone(), file.clone())).collect()
    }

    pub(super) fn take_art(&mut self, asset: &str) {
        if let Some(view) = self.view3d.get_mut()
            && let Some(panel) = &mut view.art
        {
            panel.asset = asset.into();
            view.art_catalogue.prioritise(asset);
        }
    }

    pub(super) fn start_building_catalogue(&mut self, offers: Offers) {
        if !matches!(offers, Offers::Art | Offers::Kit) {
            return;
        }
        let Some(root) = self.project.clone() else { return };
        let files = {
            let dock = self.dock();
            let this = self.document.as_ref().map(|document| &document.path);
            dock.files.iter().filter(|path| {
                match (offers, Category::path(path)) {
                    (Offers::Art, Some(Category::Models)) => !dock.is_animation(path),
                    (_, Some(Category::Prefabs)) => Some(*path) != this,
                    _ => false,
                }
            }).map(|file| self.reference(file)).collect::<Vec<String>>()
        };
        let Some(view) = self.view3d.get_mut() else { return };
        let result = if offers == Offers::Art {
            let result = view.art_catalogue.start(files, move |file| Some(building_art::MeasuredArt::read(&root, file)));
            if let Some(art) = &view.art {
                view.art_catalogue.prioritise(&art.asset);
            }
            result
        } else {
            view.kit_catalogue.start(files, move |file| super::kit::piece(&root, file).ok())
        };
        if let Err(why) = result {
            self.result(Err(why));
        }
    }

    pub(super) fn tick_building_assets(&mut self, ctx: &mut EventCtx) {
        let (kit, art) = self.view3d.get_mut().as_ref().map_or((false, false), |view| (
            view.kit.is_some() && view.kit_catalogue.needs_refresh(),
            view.art.is_some() && view.art_catalogue.needs_refresh(),
        ));
        if kit {
            self.start_building_catalogue(Offers::Kit);
        }
        if art {
            self.start_building_catalogue(Offers::Art);
        }
        let Some(view) = self.view3d.get_mut() else { return };
        let kit_ready = view.kit_catalogue.poll();
        let mut art_ready = view.art_catalogue.poll();
        if let Some(art) = &mut view.art
            && let Some(reading) = &art.reading
        {
            let result = match reading.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("Measuring the blocks stopped before finishing.".into())),
            };
            if let Some(result) = result {
                art.reading = None;
                match result {
                    Ok(bounds) => art.bounds = bounds,
                    Err(why) => art.fault = Some(why),
                }
                art_ready = true;
            }
        }
        if view.kit_catalogue.busy() || view.art_catalogue.busy()
            || view.art.as_ref().is_some_and(|art| art.reading.is_some())
        {
            ctx.redraw_after(LOADING);
        }
        if kit_ready || art_ready {
            let refresh = match &self.popup {
                Some(Popup::Scatter(Offers::Kit, _)) if kit_ready => Some(Offers::Kit),
                Some(Popup::Scatter(Offers::Art, _)) if art_ready => Some(Offers::Art),
                _ => None,
            };
            if let Some(offers) = refresh {
                self.popup = Some(Popup::Scatter(offers, self.to_offer(offers).into()));
            }
            ctx.redraw();
        }
    }
}

impl Viewport3D {
    pub(super) fn art_lines(&self) -> Option<Vec<Line>> {
        self.art.as_ref().map(|art| art.lines(self.art_catalogue.busy()))
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::script_saved_tests::Shown;
    use glam::Vec3;

    #[test]
    fn the_panel_restores_its_targets_and_the_context_menu_restores_the_current_selection() {
        let root = tempfile::tempdir().unwrap();
        let scene = "scene 3d\nentity First { PrototypeBlock3D block {} }\nentity Second { PrototypeBlock3D block {} }\n";
        for panel in [false, true] {
            let mut doc = Document::parse(root.path().join("Art.scene.hor"), scene.into()).unwrap();
            let bounds = [Some([Vec3::ZERO, Vec3::ONE]); 2];
            let art = Art { file: "model.glb", prefab: false, fit: Fit::None, bounds: None, targets: &bounds };
            let swapped = doc.swap_all(&[0, 1], With::Art(art)).unwrap();
            let [first, second] = [swapped.entities[0], swapped.entities[1]];
            let mut shown = Shown::new(&doc.source);
            shown.view_mut().document = Some(doc);
            shown.view_mut().project = Some(root.path().to_path_buf());
            shown.look();
            let view = shown.view_mut();
            view.choose(vec![first]);
            view.begin_art();
            view.choose(vec![second]);
            if panel {
                view.press_art(Part::Press(RESTORE));
            } else {
                view.restore_art();
            }
            let doc = view.document.as_ref().unwrap();
            let which = |name| doc.entities.iter().position(|node| node.name == name).unwrap();
            assert_eq!(doc.art_replacement(which("First")).is_some(), !panel);
            assert_eq!(doc.art_replacement(which("Second")).is_some(), panel);
        }
    }


    #[test]
    fn the_open_art_panel_remeasures_a_parent_when_a_nested_prefab_changes() {
        let root = tempfile::tempdir().unwrap();
        let prefabs = root.path().join("prefabs");
        std::fs::create_dir(&prefabs).unwrap();
        let parent = prefabs.join("outer.prefab.hor");
        let child = prefabs.join("inner.prefab.hor");
        std::fs::write(&parent, "prefab 3d\nentity Outer: prefabs.inner {}\n").unwrap();
        let inner = |width| format!("prefab 3d\nentity Inner {{ PrototypeBlock3D block {{ size: ({width}, 2, 2) }} }}\n");
        std::fs::write(&child, inner(2)).unwrap();
        let source = "scene 3d\nentity Block { PrototypeBlock3D block {} }\n";
        let mut shown = Shown::new(source);
        let view = shown.view_mut();
        view.document = Some(Document::parse(root.path().join("Blocks.scene.hor"), source.into()).unwrap());
        view.project = Some(root.path().to_path_buf());
        shown.look();
        let view = shown.view_mut();
        view.choose(vec![0]);
        view.dock_mut().set_files(Some(root.path()), vec![parent, child.clone()]);
        view.begin_art();
        let asset = "prefabs/outer.prefab.hor";
        view.take_art(asset);
        let measured_width = |view: &mut EngineWorkspaceView| {
            let area = horizon::core::Rect::new(0.0, 0.0, 1440.0, 900.0);
            let mut ctx = EventCtx::new(area, area, true, true, false, true, horizon_graphics::Font::default());
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                view.tick_building_assets(&mut ctx);
                let viewport = view.view3d.get_mut().as_ref().unwrap();
                assert_eq!(viewport.art.as_ref().unwrap().asset, asset);
                if let Some(entry) = viewport.art_catalogue.get(asset) {
                    let [a, b] = entry.bounds.as_ref().unwrap();
                    break b.x - a.x;
                }
                assert!(std::time::Instant::now() < until);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        assert_eq!(measured_width(view), 2.0);
        std::fs::write(&child, inner(5)).unwrap();
        view.scene_files_changed_3d(&[child], false);
        assert_eq!(measured_width(view), 5.0);
    }

    #[test]
    fn the_art_panel_measures_applies_and_undoes_a_fit_but_refuses_a_changed_scene() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Blocks.scene.hor");
        let source = "scene 3d\nentity Block { PrototypeBlock3D block { size: (2, 2, 2) } }\n";
        let model = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
        let art = root.path().join("Art.obj");
        std::fs::write(&art, model).unwrap();
        let mut shown = Shown::new(source);
        let view = shown.view_mut();
        view.document = Some(Document::parse(path, source.into()).unwrap());
        view.project = Some(root.path().to_path_buf());
        shown.look();
        let view = shown.view_mut();
        view.choose(vec![0]);
        view.dock_mut().set_files(Some(root.path()), vec![art]);
        view.begin_art();
        assert_eq!(view.art_offers().first().unwrap().0, "Art.obj", "the name is present while the bounds load");
        view.take_art("Art.obj");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        {
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            while viewport.art_catalogue.busy() {
                viewport.art_catalogue.poll();
                assert!(std::time::Instant::now() < until, "model bounds did not arrive");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let art = viewport.art.as_mut().unwrap();
            let measured = art.reading.take().unwrap().recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            art.bounds = measured.unwrap();
        }
        view.press_art(Part::Press(REPLACE));
        let doc = view.document.as_mut().unwrap();
        assert!(doc.art_replacement(0).is_some());
        assert!(doc.source.contains("scale: (2, 2, 2)"));
        doc.undo();
        assert_eq!(doc.source, source);

        view.begin_art();
        view.take_art("Art.obj");
        let doc = view.document.as_mut().unwrap();
        let changed = format!("{source}\nentity Other {{}}\n");
        doc.change_text(changed.clone()).unwrap();
        view.press_art(Part::Press(REPLACE));
        assert_eq!(view.document.as_ref().unwrap().source, changed);
    }
}
