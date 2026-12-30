//! Fits project models and prefabs to the currently selected blocks.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use horizon_ui::EventCtx;

use super::super::building_art;
use super::super::document::{Art, Bounds, Document, Fit, With, stem_of};
use super::super::world3d::DocumentWorld3D;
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
        let selection = self.chosen();
        let Some(document) = &mut self.document else { return };
        let view = self.view3d.get_mut();
        let chosen = if let Some(panel) = view.as_ref().and_then(|view| view.art.as_ref()) {
            if panel.revision != document.revision() {
                self.result(Err("The scene changed. Open Replace with Art again.".into()));
                return;
            }
            &panel.chosen
        } else {
            &selection
        };
        let result = document.swap_all(chosen, With::RestoreBlocks).map(|_| ());
        if result.is_ok() && let Some(view) = view {
            view.art = None;
        }
        self.result(result);
    }

    pub(super) fn press_art(&mut self, action: Part) {
        if action == Part::Press(ASSET) {
            return self.offer(Offers::Art);
        }
        if action == Part::Press(RESTORE) {
            return self.restore_art();
        }
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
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
                    let named = view.art_catalogue.entries().get(&panel.asset)
                        .ok_or("The asset isn't ready. Choose it from the list again.")?;
                    let bounds = if panel.fit == Fit::None {
                        named.as_ref().ok().copied()
                    } else {
                        if panel.reading.is_some() {
                            return Err("The blocks are still being measured.".into());
                        }
                        if let Some(fault) = &panel.fault {
                            return Err(fault.clone());
                        }
                        Some(named.as_ref().copied().map_err(Clone::clone)?)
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
        let mut files: Vec<_> = view.art_catalogue.entries().iter().map(|(file, actual)| {
            let distance = actual.as_ref().ok().copied().zip(wanted)
                .map_or(f32::INFINITY, |(actual, wanted)| building_art::size_error(wanted, actual));
            (distance, file)
        }).collect();
        files.sort_by(|(a, x), (b, y)| a.total_cmp(b).then(x.cmp(y)));
        files.into_iter().map(|(_, file)| (file.clone(), file.clone())).collect()
    }

    pub(super) fn take_art(&mut self, asset: &str) {
        if let Some(panel) = self.view3d.get_mut().as_mut().and_then(|view| view.art.as_mut()) {
            panel.asset = asset.into();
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
            view.art_catalogue.start(files, move |files| files.into_iter().map(|file| {
                let bounds = building_art::asset_bounds(&root, &file, None);
                (file, bounds)
            }).collect())
        } else {
            view.kit_catalogue.start(files, move |files| files.into_iter().filter_map(|file| {
                let piece = super::kit::piece(&root, &file).ok()?;
                Some((file, piece))
            }).collect())
        };
        if let Err(why) = result {
            self.result(Err(why));
        }
    }

    pub(super) fn tick_building_assets(&mut self, ctx: &mut EventCtx) {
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
