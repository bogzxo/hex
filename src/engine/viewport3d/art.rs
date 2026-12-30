use std::path::PathBuf;

use horizon::components3d::{AssetPath, MeshShapes3D};

use super::super::building_art;
use super::super::document::{Art, Bounds, Fit, With, stem_of};
use super::super::{Category, EngineWorkspaceView, pipeline};
use super::scattering::Offers;
use super::tool_panel::{Line, Part};

pub(super) const ASSET: u8 = 120;
const FIT: u8 = 121;
const REPLACE: u8 = 122;
const RESTORE: u8 = 123;
const CLOSE: u8 = 124;

pub(super) struct ArtPanel {
    targets: Vec<Vec<String>>,
    asset: String,
    fit: Fit,
}

impl ArtPanel {
    pub fn lines(&self) -> Vec<Line> {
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
        vec![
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
            Line::Said(
                RESTORE,
                "Restore Blocks".into(),
                "Bring back the selected blocks",
            ),
        ]
    }
}

impl EngineWorkspaceView {
    pub(in super::super) fn begin_art(&mut self) {
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return;
        };
        if self.running || chosen.is_empty() {
            return;
        }
        let targets = chosen
            .iter()
            .map(|&id| pipeline::path(document, id))
            .collect();
        view.art = Some(ArtPanel {
            targets,
            asset: String::new(),
            fit: Fit::Uniform,
        });
    }

    pub(in super::super) fn restore_art(&mut self) {
        let chosen = self.chosen();
        let Some(document) = &mut self.document else {
            return;
        };
        let result = document.swap_all(&chosen, With::RestoreBlocks).map(|_| ());
        if result.is_ok() {
            if let Some(view) = self.view3d.get_mut() {
                view.art = None;
            }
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
        let (Some(root), Some(document), Some(view)) =
            (&self.project, &mut self.document, self.view3d.get_mut())
        else {
            return;
        };
        let Some(panel) = &mut view.art else { return };
        match action {
            Part::Pick(FIT, choice) => {
                panel.fit = [Fit::None, Fit::Uniform, Fit::Stretch][usize::from(choice)];
            }
            Part::Press(CLOSE) => view.art = None,
            Part::Press(REPLACE) => {
                if panel.asset.is_empty() {
                    self.result(Err("Choose a model or prefab first.".into()));
                    return;
                }
                if !view.scene.is_up_to_date(document) {
                    view.scene.read(document);
                }
                let world = &view.scene.world;
                let cached = world.resources.get::<MeshShapes3D>();
                let chosen = panel
                    .targets
                    .iter()
                    .map(|path| {
                        document
                            .at_path(path)
                            .ok_or("A selected block was removed.")
                    })
                    .collect::<Result<Vec<_>, _>>();
                let result = chosen.map_err(str::to_owned).and_then(|chosen| {
                    let targets = chosen
                        .iter()
                        .map(|&i| building_art::block_bounds(root, world, view.scene.id_of(i)?))
                        .collect::<Vec<_>>();
                    let bounds = if panel.fit == Fit::None {
                        cached.and_then(|cache| cache.bounds(&AssetPath::new(&panel.asset)))
                    } else {
                        Some(building_art::asset_bounds(root, &panel.asset, cached)?)
                    };
                    let art = Art {
                        file: &panel.asset,
                        prefab: panel.asset.ends_with(".prefab.hor"),
                        fit: panel.fit,
                        bounds,
                        targets: &targets,
                    };
                    document.swap_all(&chosen, With::Art(art))
                });
                if result.is_ok() {
                    view.art = None;
                }
                self.result(result.map(|_| ()));
            }
            _ => {}
        }
    }

    pub(super) fn art_offers(&self) -> Vec<(String, String)> {
        let (Some(root), Some(document)) = (&self.project, &self.document) else {
            return Vec::new();
        };
        let held = self.view3d.borrow();
        let Some(view) = held.as_ref() else {
            return Vec::new();
        };
        let Some(art) = &view.art else {
            return Vec::new();
        };
        let world = &view.scene.world;
        let wanted: Option<Bounds> = art
            .targets
            .first()
            .and_then(|path| document.at_path(path))
            .and_then(|i| view.scene.id_of(i))
            .and_then(|id| building_art::block_bounds(root, world, id));
        let known = world.resources.get::<MeshShapes3D>();
        let dock = self.dock();
        let good = |path: &&PathBuf| match Category::path(path) {
            Some(Category::Models) => !dock.is_animation(path),
            Some(Category::Prefabs) => path.as_path() != document.path.as_path(),
            _ => false,
        };
        let mut files = dock
            .files
            .iter()
            .filter(good)
            .map(|file| {
                let reference = self.reference(file);
                let bounds = known.and_then(|shapes| shapes.bounds(&AssetPath::new(&reference)));
                let distance = bounds
                    .zip(wanted)
                    .map_or(f32::INFINITY, |(actual, wanted)| {
                        building_art::size_error(wanted, actual)
                    });
                (distance, reference)
            })
            .collect::<Vec<_>>();
        files.sort_by(|(a, x), (b, y)| a.total_cmp(b).then(x.cmp(y)));
        files
            .into_iter()
            .map(|(_, file)| (file.clone(), file))
            .collect()
    }

    pub(super) fn take_art(&mut self, asset: &str) {
        if let Some(panel) = self
            .view3d
            .get_mut()
            .as_mut()
            .and_then(|view| view.art.as_mut())
        {
            panel.asset = asset.into();
        }
    }
}
