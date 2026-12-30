//! The Ruin dialog panel for turning a whole model into a seeded ruin with live preview and one-step Undo.

use std::any::TypeId;
use std::cell::OnceCell;
use std::sync::Arc;
use std::time::Instant;

use horizon::assets3d::{CutsOf, MadeMesh, Whole};
use horizon::components3d::{Cut3D, Mesh3D, PrototypeBlock3D, Ruin3D, base_cuts_of, block_tree, cuts_of};
use horizon::scene::{ComponentId, EntityId};

use super::super::document::Document;
use super::super::library3d::Library3D;
use super::super::ruining::{self, GROWTH_KINDS};
use super::super::scene_change::{SceneChange, SceneFiles};
use super::super::world3d::DocumentWorld3D;
use super::super::{Edit, EngineWorkspaceView, pipeline};
use super::breaking::REST;
use super::measure::Measurer;
use super::scattering::Offers;
use super::tool_panel::{Line, Part, Tracks};
use super::{LOADING, Viewport3D};

const PRESET: u8 = 120;
const AMOUNT: u8 = 121;
const MISSING: u8 = 122;
const CHIPS: u8 = 123;
const CRACKS: u8 = 124;
const LEAN: u8 = 125;
const RUBBLE: u8 = 126;
const GROWTH: u8 = 127;
pub(super) const KINDS: u8 = 128;
const SEED: u8 = 129;
const COMPARE: u8 = 130;
const CANCEL: u8 = 131;
const APPLY: u8 = 132;

const PRESET_NAMES: [&str; 4] = ["Worn", "Damaged", "Ruin", "Remains"];
const PRESETS: [(f32, f32, f32, f32, f32, f32, f32); 4] = [
    (0.25, 0.20, 0.45, 0.25, 0.00, 0.25, 0.30),
    (0.45, 0.40, 0.55, 0.35, 0.15, 0.45, 0.40),
    (0.65, 0.55, 0.70, 0.45, 0.30, 0.60, 0.50),
    (0.90, 0.85, 0.85, 0.65, 0.55, 0.85, 0.75),
];

struct DraftPreview {
    revision: u64,
    ruin: Ruin3D,
    changed: Instant,
    asked: bool,
}

pub(super) struct Ruining {
    pub(super) of: Vec<String>,
    seen: u64,
    preset: usize,
    pub(super) draft: Ruin3D,
    pub(super) kinds: String,
    /// When true, show the live ruined preview; when false, show the original model for comparison.
    pub(super) compare_preview: bool,
    preview: Option<DraftPreview>,
    pub(super) writing: bool,
    error: Option<String>,
    pub(super) tracks: Tracks,
}

impl Ruining {
    fn new(of: Vec<String>, existing: Option<Ruin3D>) -> Self {
        let (preset, draft) = match existing {
            Some(ruin) => (closest_preset(&ruin), ruin),
            None => {
                let mut ruin = Ruin3D::default();
                apply_preset(&mut ruin, 2);
                (2, ruin)
            }
        };
        Self {
            of,
            seen: 0,
            preset,
            draft,
            kinds: "Moss, Grass".to_owned(),
            compare_preview: true,
            preview: None,
            writing: false,
            error: None,
            tracks: Vec::new(),
        }
    }

    pub(super) fn lines(&self) -> Vec<Line> {
        let mut lines = vec![
            Line::Title("Ruin"),
            Line::Pick(PRESET, &PRESET_NAMES, self.preset, "Ruin preset"),
        ];
        if let Some(why) = &self.error {
            lines.push(Line::Note(why.clone()));
        }
        let pct = |id, name, value: f32, tip| Line::Number(id, name, format!("{:.0}%", value * 100.0), value.clamp(0.0, 1.0), tip);
        lines.push(pct(AMOUNT, "Amount", self.draft.amount, "Overall degree of damage"));
        lines.push(Line::Section(""));
        lines.push(pct(MISSING, "Missing Parts", self.draft.missing, "Large sections removed"));
        lines.push(pct(CHIPS, "Chipped Edges", self.draft.chips, "Small chips along edges"));
        lines.push(pct(CRACKS, "Cracks", self.draft.cracks, "Cracks carved across surfaces"));
        lines.push(pct(LEAN, "Leaning", self.draft.lean, "Tilt of broken upper sections"));
        lines.push(pct(RUBBLE, "Rubble", self.draft.rubble, "Settled debris around the base"));
        lines.push(pct(GROWTH, "Growth", self.draft.growth, "Moss and plants on the ruin"));
        lines.push(Line::Menu(KINDS, "Kinds", self.kinds.clone(), "Surface growth presets to apply"));
        lines.push(Line::NumberAction {
            which: SEED,
            name: "Seed",
            value: self.draft.seed.to_string(),
            action: SEED,
            label: "Reseed",
        });
        lines.push(Line::Switch(
            COMPARE,
            "Compare",
            self.compare_preview,
            "Switch between the ruined preview and the original model",
        ));
        let summary = self.draft.summary();
        let parts = if summary.missing == 1 { "part" } else { "parts" };
        let pieces = if summary.rubble == 1 { "piece" } else { "pieces" };
        lines.push(Line::Said(
            AMOUNT,
            format!(
                "{} {parts} missing, {} leaning, {} {pieces} of rubble.\nThe model file isn't changed, and the ruin can be edited later.",
                summary.missing, summary.leaning, summary.rubble
            ),
            "",
        ));
        if self.writing {
            lines.push(Line::Progress("Applying ruin\u{2026} Press Esc to stop."));
        }
        lines.push(Line::Footer(
            vec![
                (CANCEL, "Cancel".to_owned(), "Close without applying"),
                (APPLY, "Apply".to_owned(), "Bake the ruin and update the scene"),
            ],
            Some(APPLY),
        ));
        lines
    }

    fn number(&self, which: u8) -> Option<String> {
        let pct = |value: f32| format!("{:.0}", value * 100.0);
        Some(match which {
            AMOUNT => pct(self.draft.amount),
            MISSING => pct(self.draft.missing),
            CHIPS => pct(self.draft.chips),
            CRACKS => pct(self.draft.cracks),
            LEAN => pct(self.draft.lean),
            RUBBLE => pct(self.draft.rubble),
            GROWTH => pct(self.draft.growth),
            SEED => self.draft.seed.to_string(),
            _ => return None,
        })
    }

    fn set_number(&mut self, which: u8, text: &str) -> Result<(), &'static str> {
        let text = text.trim();
        if which == SEED {
            self.draft.seed = text.parse::<u32>().map_err(|_| "Enter a whole number.")?;
            return Ok(());
        }
        let value = text
            .trim_end_matches('%')
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or("Enter a number.")?;
        let share = (value * 0.01).clamp(0.0, 1.0);
        match which {
            AMOUNT => self.draft.amount = share,
            MISSING => self.draft.missing = share,
            CHIPS => self.draft.chips = share,
            CRACKS => self.draft.cracks = share,
            LEAN => self.draft.lean = share,
            RUBBLE => self.draft.rubble = share,
            GROWTH => self.draft.growth = share,
            _ => return Err("This field is no longer available."),
        }
        self.preset = closest_preset(&self.draft);
        Ok(())
    }

    fn slide(&mut self, which: u8, share: f32) {
        let value = (share.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        match which {
            AMOUNT => self.draft.amount = value,
            MISSING => self.draft.missing = value,
            CHIPS => self.draft.chips = value,
            CRACKS => self.draft.cracks = value,
            LEAN => self.draft.lean = value,
            RUBBLE => self.draft.rubble = value,
            GROWTH => self.draft.growth = value,
            _ => return,
        }
        self.preset = closest_preset(&self.draft);
    }

    fn follow_preview(&mut self, view: &mut Viewport3D, document: &Document, id: EntityId) -> Option<f32> {
        if !self.compare_preview || self.writing {
            self.preview = None;
            view.stage.extractor.set_cut_draft(None);
            return None;
        }
        let revision = document.revision();
        let changed = self.preview.as_ref().is_none_or(|old| old.revision != revision || old.ruin != self.draft);
        if changed {
            self.preview = Some(DraftPreview { revision, ruin: self.draft.clone(), changed: Instant::now(), asked: false });
            view.stage.extractor.set_cut_draft(None);
        }
        let preview = self.preview.as_mut()?;
        if preview.asked {
            return None;
        }
        if preview.changed.elapsed() < REST || view.hold.is_some() {
            return Some(LOADING);
        }
        preview.asked = true;
        let recipe = ruin_draft(view, id, &preview.ruin);
        view.stage.extractor.set_cut_draft(recipe);
        Some(0.0)
    }
}

fn apply_preset(ruin: &mut Ruin3D, preset: usize) {
    let (amount, missing, chips, cracks, lean, rubble, growth) = PRESETS[preset.min(PRESETS.len() - 1)];
    ruin.amount = amount;
    ruin.missing = missing;
    ruin.chips = chips;
    ruin.cracks = cracks;
    ruin.lean = lean;
    ruin.rubble = rubble;
    ruin.growth = growth;
}

fn closest_preset(ruin: &Ruin3D) -> usize {
    PRESETS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let dist = |p: &(f32, f32, f32, f32, f32, f32, f32)| {
                (ruin.amount - p.0).abs()
                    + (ruin.missing - p.1).abs()
                    + (ruin.chips - p.2).abs()
                    + (ruin.cracks - p.3).abs()
                    + (ruin.lean - p.4).abs()
                    + (ruin.rubble - p.5).abs()
                    + (ruin.growth - p.6).abs()
            };
            dist(a).total_cmp(&dist(b))
        })
        .map_or(2, |(index, _)| index)
}

fn ruin_draft(view: &Viewport3D, id: EntityId, ruin: &Ruin3D) -> Option<(ComponentId, Arc<MadeMesh>)> {
    let world = &view.scene.world;
    let entity = world.entity(id)?;
    let mesh = entity
        .component_infos()
        .find(|part| part.enabled && part.type_id == TypeId::of::<Mesh3D>())
        .and_then(|part| world.component::<Mesh3D>(part.id).filter(|mesh| !mesh.asset.is_empty()).map(|mesh| (part.id, &mesh.asset)));
    let component = mesh.map(|(part, _)| part).or_else(|| {
        entity
            .component_infos()
            .find(|part| part.enabled && part.type_id == TypeId::of::<PrototypeBlock3D>())
            .map(|part| part.id)
    })?;
    let cuts: Vec<&Cut3D> = entity.enabled_components::<Cut3D>().collect();
    let of = base_cuts_of(world, id, entity, &cuts).or_else(|| {
        cuts_of(world, id).or_else(|| {
            let of = match mesh {
                Some((_, asset)) => Whole::Model(asset.clone()),
                None => Whole::Block(block_tree(world, id)?),
            };
            let (scale, _, _) = world.world_matrix(id)?.to_scale_rotation_translation();
            Some(CutsOf { of, cuts: Vec::new(), repair: Some(0.2), scale: scale.abs(), support_up: glam::Vec3::Y })
        })
    })?;
    Some((component, Arc::new(MadeMesh::RuinDraft(Box::new((of, ruin.clone()))))))
}

impl Viewport3D {
    pub(super) fn ruin_is_writing(&self) -> bool {
        self.ruining.as_ref().is_some_and(|open| open.writing)
    }

    pub(super) fn ruin_hint(&self) -> Option<&'static str> {
        let open = self.ruining.as_ref()?;
        if open.writing {
            return None;
        }
        Some(if open.compare_preview {
            "Previewing ruin. Toggle Compare to inspect the original model."
        } else {
            "Showing original model. Toggle Compare to preview the ruin."
        })
    }

    pub(in crate::engine) fn ruin_write_finished(&mut self, of: &[String], result: &Result<(), String>) {
        if let Some(open) = self.ruining.as_mut().filter(|open| open.of.as_slice() == of) {
            open.writing = false;
            match result {
                Ok(()) => {
                    self.ruining = None;
                    self.stage.extractor.set_cut_draft(None);
                }
                Err(why) => open.error = Some(why.clone()),
            }
        }
    }

    pub(in crate::engine) fn ruin_write_discarded(&mut self, of: &[String]) {
        if let Some(open) = self.ruining.as_mut().filter(|open| open.of.as_slice() == of) {
            open.writing = false;
        }
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn begin_ruin(&mut self) {
        self.end_growth(true);
        self.end_array(true);
        self.end_scatter(true);
        self.end_break(true);
        let (Some(index), Some(document), Some(view)) = (self.selected(), &self.document, self.view3d.get_mut()) else {
            return;
        };
        if self.running || !document.is_3d() || document.entities[index].locked(&document.source) || !super::super::breaking::has_solid(document, index) {
            return;
        }
        view.leave_chunks();
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
            view.was_read = true;
        }
        let of = pipeline::path(document, index);
        let existing = view.scene.id_of(index).and_then(|id| view.scene.world.get::<Ruin3D>(id).cloned());
        let mut open = Ruining::new(of, existing);
        open.seen = document.revision();
        view.ruining = Some(open);
    }

    pub(super) fn follow_ruin(&mut self) -> Option<f32> {
        let writing = self.ruin_saving();
        let selected = self.selected();
        let single = self.chosen().len() == 1;
        let running = self.running;
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return None };
        let Some(mut open) = view.ruining.take() else { return None };
        let index = selected.filter(|index| {
            single
                && document.is_3d()
                && !running
                && document.at_path(&open.of) == Some(*index)
                && !document.entities[*index].locked(&document.source)
        });
        let Some(index) = index else {
            view.stage.extractor.set_cut_draft(None);
            return None;
        };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
            view.was_read = true;
        }
        let Some(id) = view.scene.id_of(index) else {
            view.stage.extractor.set_cut_draft(None);
            return None;
        };
        let revision = document.revision();
        if open.seen != revision {
            open.seen = revision;
            if let Some(existing) = view.scene.world.get::<Ruin3D>(id) {
                open.draft = existing.clone();
                open.preset = closest_preset(&open.draft);
            }
        }
        open.writing = writing;
        let preview = open.follow_preview(view, document, id);
        view.ruining = Some(open);
        [preview, writing.then_some(LOADING)].into_iter().flatten().reduce(f32::min)
    }

    pub(super) fn press_ruin(&mut self, part: Part) {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.ruining.as_mut()) else { return };
        if open.writing {
            return;
        }
        match part {
            Part::Pick(PRESET, at) => {
                let at = usize::from(at).min(PRESETS.len() - 1);
                open.preset = at;
                apply_preset(&mut open.draft, at);
            }
            Part::Press(KINDS) => self.offer(Offers::RuinKinds),
            Part::Press(SEED) => open.draft.seed = open.draft.seed.wrapping_add(1),
            Part::Press(COMPARE) => open.compare_preview = !open.compare_preview,
            Part::Number(which) => {
                if let Some(value) = open.number(which) {
                    self.begin_edit(Edit::ToolNumber(which), value);
                }
            }
            Part::Press(CANCEL) => {
                if let Some(view) = self.view3d.get_mut() {
                    view.ruining = None;
                    view.stage.extractor.set_cut_draft(None);
                }
            }
            Part::Press(APPLY) => self.apply_ruin(),
            _ => {}
        }
    }

    pub(super) fn slide_ruin(&mut self, which: u8, x: f32) {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.ruining.as_mut()) else { return };
        if open.writing {
            return;
        }
        let Some((_, track)) = open.tracks.iter().find(|(known, _)| *known == which) else { return };
        let share = horizon_ui::look::parts::share_at(*track, x);
        open.slide(which, share);
    }

    pub(in crate::engine) fn type_ruin_number(&mut self, which: u8, text: &str) -> Result<(), &'static str> {
        let open = self
            .view3d
            .get_mut()
            .as_mut()
            .and_then(|view| view.ruining.as_mut())
            .filter(|open| !open.writing)
            .ok_or("This field is no longer available.")?;
        open.set_number(which, text)
    }

    pub(super) fn offers_of_ruin_kinds(&self) -> Vec<(String, String)> {
        GROWTH_KINDS.iter().map(|kind| ((*kind).to_owned(), (*kind).to_owned())).collect()
    }

    pub(super) fn take_offer_of_ruin_kinds(&mut self, kind: &str) {
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.ruining.as_mut()) {
            open.kinds = kind.to_owned();
        }
    }

    pub(in crate::engine) fn cancel_ruin(&mut self) -> bool {
        if self.stop_ruin() {
            return true;
        }
        let Some(view) = self.view3d.get_mut() else { return false };
        if view.ruining.take().is_some() {
            view.stage.extractor.set_cut_draft(None);
            return true;
        }
        false
    }

    fn apply_ruin(&mut self) {
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let Some(open) = view.ruining.as_mut() else { return };
        let Some(index) = document.at_path(&open.of) else { return };
        let (of, draft, kinds) = (open.of.clone(), open.draft.clone(), open.kinds.clone());
        open.error = None;
        let started = self.start_scene_change(SceneChange::Ruin(of), move |root, document, cancel| {
            let fields = ruining::fields(&draft);
            let pairs: Vec<_> = fields.iter().map(|(key, value)| (*key, value.as_str())).collect();
            ruining::set(document, index, &pairs)?;
            let goes_on = || !cancel.is_stopped();
            let mut scene = DocumentWorld3D::new(root);
            scene.read(document);
            let ground = OnceCell::new();
            let height = |document: &Document, x, y, z| {
                ground.get_or_init(|| Measurer::new(Library3D::new(root), document, &goes_on)).cut_height(index, x, y, z)
            };
            let mut applied = ruining::apply(root, &scene, document, index, &kinds, height, &goes_on)?;
            let note = applied.note().to_owned();
            let changes = std::mem::take(&mut applied.changes);
            Ok(SceneFiles {
                note: Some(note),
                changes,
                keep: Some(Box::new(move || applied.keep())),
            })
        });
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.ruining.as_mut()) {
            open.writing = started;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::engine::script_saved_tests::Shown;

    #[test]
    fn ruin_dialog_applies_in_one_undo_step_without_changing_source_model() {
        let folder = tempfile::tempdir().unwrap();
        let mesh = horizon::blockout3d::BlockSpec {
            shape: horizon::blockout3d::BlockShape::Cylinder { sides: 24 },
            size: glam::Vec3::new(1.4, 1.8, 1.4),
        }
        .mesh();
        let materials = [horizon::render3d::nanite::mesh3d::import::ImportedMaterial {
            name: mesh.slots[0].name.clone(),
            ..Default::default()
        }];
        let export = horizon::render3d::nanite::mesh3d::export::Export {
            name: "fountain",
            mesh: &mesh,
            materials: &materials,
            images: &[],
            extras: None,
        };
        let bytes = horizon::render3d::nanite::mesh3d::export::glb_with(&export, &[]).unwrap();
        let models = folder.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let original = models.join("fountain.glb");
        std::fs::write(&original, &bytes).unwrap();

        let source = "\
scene 3d

entity Fountain {
    position: (0, 0.9, 0),
    Mesh3D mesh { asset: \"models/fountain.glb\" },
}
";
        let mut shown = Shown::new(source);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        shown.view_mut().begin_ruin();
        shown.frame();
        assert!(shown.view().view3d.borrow().as_ref().unwrap().ruining.is_some());

        shown.view_mut().press_ruin(Part::Pick(PRESET, 2));
        shown.view_mut().type_ruin_number(SEED, "12").unwrap();
        shown.view_mut().press_ruin(Part::Press(APPLY));

        let started = Instant::now();
        while shown.view().ruin_saving() {
            assert!(started.elapsed() < Duration::from_secs(30), "ruin apply timed out");
            std::thread::sleep(Duration::from_millis(20));
            shown.frame();
        }
        let after = shown.view().document.as_ref().unwrap().source.clone();
        assert!(after.contains(ruining::RUIN), "{after}");
        assert!(after.contains("ruins/"), "{after}");
        assert!(after.contains("Growth3D moss"), "{after}");
        assert!(after.contains("Growth3D grass"), "{after}");
        assert_eq!(std::fs::read(&original).unwrap(), bytes, "source model must never change");

        // Undo reverts the ruin, baked mesh path, and added growth in one step.
        shown.view_mut().document.as_mut().unwrap().undo();
        shown.frame();
        assert_eq!(shown.view().document.as_ref().unwrap().source, source);
    }
}
