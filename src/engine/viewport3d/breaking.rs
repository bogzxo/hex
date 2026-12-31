//! The panel of something that breaks. It cuts the chosen entity as the game does, lays its chunks apart, hits or drops a copy in a
//! physics world of its own and writes the chunks or the rubble to files. It is there while the entity is chosen. Each press is a step of
//! undo, and so is a slider from the press to the release.

pub(in crate::engine) mod region;
mod unused;
pub(in crate::engine) use unused::Trashed as CutTrashResult;

use std::sync::PoisonError;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::{Affine3A, Vec2, Vec3};
use horizon::assets3d::{AssetPath, BakeState, bake_state};
use horizon::blockout3d::pieces::Spread;
use horizon::components3d::{Breakable3D, Cause3D, Look3D, Pieces3D, Trial3D, cut_pieces_of};
use horizon_core::Rect;
use horizon_ui::Theme;
use horizon_ui::look::parts;
use horizon_ui::overlay::{Form, Shape};

use super::super::breaking::{self, BLAST, FALL, HIT, REACH, outcome, part_of, sizes, trouble};
use super::super::document::{Document, quoted, stem_of, triple};
use super::super::{Category, EngineWorkspaceView, pipeline};
use super::scattering::Offers;
use super::tool_panel::{Line, Part, Tracks, grown, share_of};
use super::{LOADING, Viewport3D};
use region::Regions;

const TABS: [&str; 3] = ["Cut", "Simulate", "Bake"];
const PATTERNS: [(Spread, &str); 5] =
    [(Spread::Auto, "Auto"), (Spread::Even, "Even"), (Spread::Point, "Point"), (Spread::Grain, "Grain"), (Spread::Slabs, "Slabs")];
const CAUSES: [&str; 3] = ["Hit", "Drop", "Blast"];
const PATTERN_NAMES: [&str; 5] = ["Auto", "Even", "Point", "Grain", "Slabs"];
const COUNT: (f32, f32) = (2.0, 256.0);
const STRENGTH: (f32, f32) = (0.1, 10.0);
/// Metres.
const THICK: (f32, f32) = (0.005, 1.0);
/// Newton seconds, metres and newton seconds, in the order of the causes.
const FORCES: [(f32, f32); 3] = [(10.0, 100_000.0), (0.5, 50.0), (100.0, 100_000.0)];
/// Nothing is cut while a number is still being changed.
pub(super) const REST: Duration = Duration::from_millis(300);
/// How long the chunks wait for geometry before they are drawn without a part of it.
const PATIENCE: Duration = Duration::from_secs(1);
/// Seconds that the chunks need to get apart. Whoever sees them go knows where each one belongs.
const GOING: f32 = 0.35;
/// One step of physics, and the most of them for one frame.
const STEP: f32 = 1.0 / 60.0;
const MOST_STEPS: u32 = 4;

const TAB: u8 = 60;
const CHUNKS: u8 = 61;
const PATTERN: u8 = 62;
const CENTER: u8 = 63;
const TOUGH: u8 = 64;
const SEED: u8 = 65;
const EXPLODE: u8 = 66;
const REPAIR: u8 = 67;
const SHEET: u8 = 68;
const ANCHOR: u8 = 69;
const FREE: u8 = 70;
const CAUSE: u8 = 71;
const FORCE: u8 = 72;
const POINT: u8 = 73;
const RUN: u8 = 74;
const RESET: u8 = 75;
const BAKE: u8 = 76;
const RUBBLE: u8 = 77;
pub(super) const INTERIOR: u8 = 78;
const NOTHING: &str = "None";

/// What the next click on the thing says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picks {
    /// The place where the chunks are the smallest.
    Center,
    /// A chunk that never comes loose, or one that does again.
    Anchor,
    /// Where it is hit.
    Point,
}

/// What a thread beside the window works on.
pub(super) struct Baking {
    of: Vec<String>,
    file: String,
    /// The texture of the cracks, for an entity with rubble. `None` for chunks.
    rubble: Option<AssetPath>,
    done: Receiver<Result<usize, String>>,
}

pub(super) struct Breaking {
    /// The names that lead to the entity.
    of: Vec<String>,
    /// The revision of the text that all of this was read from, and since when there is another one.
    seen: u64,
    changed: Option<Instant>,
    breaks: Breakable3D,
    tab: usize,
    cause: usize,
    forces: [f32; 3],
    /// Where somebody wants it to be hit, and from where they looked at that place.
    blow: Option<(Vec3, Vec3)>,
    picks: Option<Picks>,
    /// How far apart the chunks are to be, and how far they are.
    explode: f32,
    apart: f32,
    /// Since when they wait for the last of their geometry.
    waits: Option<Instant>,
    /// What it breaks into as far as that is known, and whether that is from the text as it is.
    look: Option<Result<Look3D, String>>,
    is_known: bool,
    trial: Option<Trial3D>,
    /// Whether the simulation goes on, and seconds that it is behind.
    runs: bool,
    behind: f32,
    /// Why the last simulation didn't start.
    wrong: Option<String>,
    /// Whether the baked chunks are those of the settings, for which revision, and who is looking.
    state: Option<BakeState>,
    asked: Option<u64>,
    checking: Option<Receiver<BakeState>>,
    /// A file is being written.
    is_baking: bool,
    /// The text before a slider was taken.
    before: Option<String>,
    pub tracks: Tracks,
    region: Regions,
}

fn number(value: f32) -> String {
    format!("{}", (value * 1000.0).round() / 1000.0)
}

/// Two digits that count, so that the numbers in the text stay short.
fn rounded(value: f32) -> f32 {
    let step = 10.0_f32.powf(value.abs().max(1e-6).log10().floor() - 1.0);
    (value / step).round() * step
}

impl Breaking {
    fn new(of: Vec<String>, breaks: Breakable3D) -> Self {
        Self {
            of,
            seen: 0,
            changed: None,
            breaks,
            tab: 0,
            cause: 0,
            forces: [HIT, FALL, BLAST],
            blow: None,
            picks: None,
            explode: 0.0,
            apart: 0.0,
            waits: None,
            look: None,
            is_known: false,
            trial: None,
            runs: false,
            behind: 0.0,
            wrong: None,
            state: None,
            asked: None,
            checking: None,
            is_baking: false,
            before: None,
            tracks: vec![],
            region: Regions::default(),
        }
    }

    pub fn lines(&self) -> Vec<Line> {
        if self.region.active {
            return self.region.lines();
        }
        let mut lines = vec![Line::Title("Break"), Line::Pick(TAB, &TABS, self.tab, "Step")];
        match self.tab {
            0 => {
                lines.push(region::area(false));
                self.lines_of_cutting(&mut lines);
            }
            1 => self.lines_of_simulating(&mut lines),
            _ => self.lines_of_baking(&mut lines),
        }
        lines
    }

    /// Whether there is something to simulate and to bake.
    fn is_cut(&self) -> bool {
        matches!(self.look, Some(Ok(_)))
    }

    fn say_look(&self, lines: &mut Vec<Line>) {
        match &self.look {
            Some(Err(why)) => {
                lines.push(Line::Note(trouble(why)));
                if !self.breaks.repair && why.contains("`repair`") {
                    let says = "Welds vertices, closes holes and gives flat parts a thickness. The model file isn't changed.";
                    lines.push(Line::Buttons(vec![(REPAIR, "Repair".to_owned(), says)]));
                }
            }
            Some(Ok(look)) if self.is_known => lines.push(Line::Said(TAB, sizes(look), "")),
            _ => lines.push(Line::Said(TAB, "Cutting\u{2026}".to_owned(), "")),
        }
    }

    fn lines_of_cutting(&self, lines: &mut Vec<Line>) {
        let breaks = &self.breaks;
        let said = format!("Chunks  {}", breaks.chunks);
        lines.push(Line::Slide(CHUNKS, said, share_of(COUNT, breaks.chunks as f32), "Approximate number of chunks"));
        let at = PATTERNS.iter().position(|(pattern, _)| *pattern == breaks.pattern).unwrap_or(0);
        lines.push(Line::Pick(PATTERN, &PATTERN_NAMES, at, "Fracture pattern. Auto follows the surface type."));
        if breaks.pattern == Spread::Point {
            let picks = self.picks == Some(Picks::Center);
            lines.push(Line::Switch(CENTER, "Pick Center", picks, "Click the model where the chunks are to be smallest"));
        }
        let said = format!("Strength  {}\u{d7}", number(breaks.strength));
        lines.push(Line::Slide(TOUGH, said, share_of(STRENGTH, breaks.strength), "Strength relative to the default of the surface type"));
        let interior = if breaks.interior.is_empty() { NOTHING } else { stem_of(breaks.interior.as_str()) };
        lines.push(Line::Menu(INTERIOR, "Interior", interior.to_owned(), "Texture of the fracture surfaces"));
        if breaks.repair {
            lines.push(Line::Switch(REPAIR, "Repair", true, "Welds vertices, closes holes and gives flat parts a thickness. The model file isn't changed."));
            let said = format!("Thickness  {} m", number(breaks.thickness));
            lines.push(Line::Slide(SHEET, said, share_of(THICK, breaks.thickness), "Thickness of flat parts after the repair"));
        }
        let anchors = self.picks == Some(Picks::Anchor);
        lines.push(Line::Switch(ANCHOR, "Anchor Chunks", anchors, "Click chunks that never come loose. Click an anchored chunk to release it."));
        if !breaks.anchored.is_empty() {
            let said = format!("{} anchored. Release all", breaks.anchored.len());
            lines.push(Line::Said(FREE, said, "Release all anchored chunks"));
        }
        let said = format!("Explode  {:.0}%", self.explode * 100.0);
        lines.push(Line::Slide(EXPLODE, said, self.explode, "Moves the chunks apart in the viewport. The game isn't affected."));
        self.say_look(lines);
        if self.state == Some(BakeState::Outdated) {
            lines.push(Line::Note("The baked chunks are outdated. Bake them again.".to_owned()));
        }
        lines.push(Line::Buttons(vec![(SEED, "New Seed".to_owned(), "Other chunks with the same settings")]));
    }

    fn lines_of_simulating(&self, lines: &mut Vec<Line>) {
        lines.push(Line::Pick(CAUSE, &CAUSES, self.cause, "What happens to the copy"));
        let force = self.forces[self.cause];
        let (said, says) = match self.cause {
            1 => (format!("Height  {} m", number(force)), "Height above the floor"),
            2 => (format!("Impulse  {force:.0} N\u{b7}s"), "Impulse at the center, for each square meter"),
            _ => (format!("Impulse  {force:.0} N\u{b7}s"), "Impulse of the hit"),
        };
        lines.push(Line::Slide(FORCE, said, share_of(FORCES[self.cause], force), says));
        if self.cause != 1 {
            let picks = self.picks == Some(Picks::Point);
            lines.push(Line::Switch(POINT, "Pick Point", picks, "Click the model where it is hit. The direction is that of the view."));
        }
        match (&self.wrong, &self.trial) {
            (Some(why), _) => lines.push(Line::Note(trouble(why))),
            (None, Some(trial)) if trial.chunks() > 0 => lines.push(Line::Said(TAB, outcome(trial), "")),
            (None, Some(_)) => lines.push(Line::Said(TAB, "Preparing\u{2026}".to_owned(), "")),
            (None, None) if self.is_cut() => lines.push(Line::Said(TAB, "The simulation uses a copy on a flat floor. The scene isn't changed.".to_owned(), "")),
            _ => return self.say_look(lines),
        }
        let run = match &self.trial {
            Some(trial) if self.runs && !trial.is_over() => ("Pause", "Pause the simulation"),
            Some(trial) if !trial.is_over() => ("Continue", "Continue the simulation"),
            _ => ("Run", "Simulate a copy in its own physics world"),
        };
        let mut buttons = vec![(RUN, run.0.to_owned(), run.1)];
        if self.trial.is_some() {
            buttons.insert(0, (RESET, "Reset".to_owned(), "Show the entity as it is in the scene"));
        }
        lines.push(Line::Buttons(buttons));
    }

    fn lines_of_baking(&self, lines: &mut Vec<Line>) {
        let baked = self.breaks.baked.as_str();
        let state = match self.state {
            _ if baked.is_empty() => "Not baked. The game cuts the model when it is cooked.",
            None => "Checking\u{2026}",
            Some(BakeState::UpToDate) => "Up to date",
            Some(BakeState::Outdated) => "Outdated. The model or the settings have changed.",
            Some(BakeState::Missing) => "The file is missing or can't be read.",
        };
        if matches!(self.state, Some(BakeState::Outdated | BakeState::Missing)) && !baked.is_empty() {
            lines.push(Line::Note(format!("Chunks: {state}")));
        } else {
            lines.push(Line::Said(TAB, format!("Chunks: {state}"), ""));
        }
        if !baked.is_empty() {
            lines.push(Line::Said(TAB, baked.to_owned(), ""));
        }
        let has_rubble = self.trial.as_ref().is_some_and(|trial| trial.broken() > 0.0);
        let rubble = if has_rubble { "Rubble: the simulation as it is now" } else { "Rubble: run a simulation first" };
        lines.push(Line::Said(TAB, rubble.to_owned(), ""));
        if self.is_baking {
            return lines.push(Line::Said(TAB, "Baking\u{2026}".to_owned(), ""));
        }
        if !self.is_cut() {
            return self.say_look(lines);
        }
        let mut buttons = vec![(BAKE, "Bake Chunks".to_owned(), "Writes the chunks to a .chunks.glb file. The game then cuts nothing.")];
        if has_rubble {
            buttons.insert(0, (RUBBLE, "Bake Rubble".to_owned(), "Writes the chunks where they lie to a .rubble.glb file and adds it to the scene as one static mesh"));
        }
        lines.push(Line::Buttons(buttons));
    }

    fn stop(&mut self) {
        (self.trial, self.runs, self.behind, self.wrong) = (None, false, 0.0, None);
    }

    fn cause(&self) -> Cause3D {
        let force = self.forces[self.cause];
        let (at, direction) = self.blow.unzip();
        match self.cause {
            1 => Cause3D::Drop { height: force },
            2 => Cause3D::Blast { at, radius: REACH, impulse: force },
            _ => Cause3D::Hit { at, direction, impulse: force },
        }
    }

    pub(super) fn region_is_writing(&self) -> bool {
        self.region.active && self.region.writing
    }

    pub(super) fn places_region(&self) -> bool {
        self.region.wants_placement()
    }

    pub(super) fn region_is_open(&self) -> bool {
        self.region.active
    }

    pub(super) fn lay_region_handles(&self, over: &mut super::OverScene, place: Affine3A, sight: &super::CameraSight, theme: &Theme) {
        self.region.lay_size_knobs(over, place, sight, theme);
    }

    pub(super) fn region_hint(&self) -> Option<&'static str> {
        self.region.placement_hint()
    }

    /// What is anchored, the center of the cuts and where it is hit, for an entity that stands at `place`.
    pub fn shapes(&self, place: Affine3A, theme: &Theme) -> Vec<Shape> {
        if self.region.active {
            return self.region.shapes(place, theme);
        }
        let dot = |at: Vec3, size, color| Shape::new(Form::Dot { at, size }).filled(color);
        let mut shapes = vec![];
        if self.tab == 0 {
            shapes.extend(self.breaks.anchored.iter().map(|at| dot(place.transform_point3(*at), 5.0, theme.warning())));
            if self.breaks.pattern == Spread::Point {
                shapes.push(dot(place.transform_point3(self.breaks.center), 6.0, theme.accent));
            }
        }
        let blow = self.trial.as_ref().map_or(self.blow, Trial3D::blow);
        if let Some((at, _)) = blow.filter(|_| self.tab == 1 && self.cause != 1) {
            shapes.push(dot(at, 6.0, theme.danger));
        }
        shapes
    }
}

impl Viewport3D {
    /// Goes on with the preview and the simulation, and says how soon it has to be asked again.
    fn show_chunks(&mut self, dt: f32) -> Option<f32> {
        let is_held = self.drags();
        let is_loaded = !self.stage.extractor.is_loading();
        let has_all = self.stage.extractor.has_pieces_ready();
        let open = self.breaking.as_mut()?;
        let world = &mut self.scene.world;
        let settles = open.changed.is_some_and(|since| since.elapsed() < REST) || open.before.is_some() || is_held;
        if !open.is_known && !settles {
            self.library.provide(world);
            if let Some(look) = Pieces3D::looks(world) {
                (open.look, open.is_known) = (Some(look.map_err(str::to_owned)), true);
            }
        }
        let mut wake = (!open.is_known).then_some(LOADING);
        if let Some(trial) = &mut open.trial {
            let provided = trial.provide(&mut self.library.cooks().lock().unwrap_or_else(PoisonError::into_inner));
            match provided {
                Err(why) => {
                    open.stop();
                    open.wrong = Some(why);
                }
                Ok(false) => return Some(LOADING),
                Ok(true) => {
                    if open.runs && !trial.is_over() {
                        open.behind += dt;
                        let mut steps = 0;
                        while open.behind >= STEP && steps < MOST_STEPS {
                            trial.step();
                            (open.behind, steps) = (open.behind - STEP, steps + 1);
                        }
                        // A slow PC shows it slower, and doesn't get ever further behind.
                        open.behind = open.behind.min(STEP);
                        wake = Some(0.0);
                    }
                    Pieces3D::lay(world, trial.places());
                    return wake;
                }
            }
        }
        let goal = if open.is_known && open.is_cut() && open.picks.is_none() && !settles { open.explode } else { 0.0 };
        // They set off once they can be drawn without holes, or one would only see where they end. The memory for geometry may be too full
        // for all of it, so nobody waits long.
        if open.apart == goal || open.apart > 0.0 || !is_loaded || has_all {
            open.waits = None;
        }
        let waits = is_loaded && !has_all && open.apart == 0.0 && open.apart != goal;
        let is_ready = is_loaded && !(waits && open.waits.get_or_insert_with(Instant::now).elapsed() < PATIENCE);
        if open.apart > 0.0 || is_ready {
            let step = dt.min(0.05) / GOING;
            open.apart += (goal - open.apart).clamp(-step, step);
        }
        if open.apart != goal {
            wake = Some(if is_ready { 0.0 } else { LOADING });
        }
        Pieces3D::lay_apart(world, open.apart);
        wake
    }

    /// Nobody looks at the chunks of anything any more.
    pub(super) fn leave_chunks(&mut self) {
        if self.breaking.take().is_some() {
            Pieces3D::look_at(&mut self.scene.world, None);
        }
    }
}

impl EngineWorkspaceView {
    /// The only chosen entity, if it can break.
    fn chosen_breakable(&self) -> Option<usize> {
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = &document.entities[index];
        let panel = self.view3d.borrow();
        let region_open = panel.as_ref().and_then(|view| view.breaking.as_ref()).is_some_and(|open| {
            open.region.active && document.at_path(&open.of) == Some(index)
        });
        if !region_open && part_of(document, index).is_none() && node.component(super::super::cutting::CUT).is_none() {
            return None;
        }
        (self.chosen().len() == 1 && document.is_3d() && !self.running && !node.locked(&document.source)).then_some(index)
    }

    /// Lets the chosen entity break and opens the panel for it.
    pub(in super::super) fn begin_break(&mut self) {
        self.end_ruin(true);
        self.end_array(true);
        self.end_scatter(true);
        let (Some(index), Some(document)) = (self.selected(), &mut self.document) else { return };
        let before = document.source.clone();
        let result = breaking::set_fields(document, index, &[]);
        document.finish_edit(before);
        let is_there = result.is_ok();
        self.result(result);
        if is_there {
            self.select(Some(index));
            if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) {
                open.region.active = false;
            }
        }
    }

    /// Has the panel of what is chosen, with what the text says now, and goes on with what it shows. How soon it has to go on.
    pub(super) fn follow_break(&mut self, dt: f32) -> Option<f32> {
        let cut_saving = self.cut_saving();
        let waits = self.end_baking();
        let chosen = self.chosen_breakable();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return waits };
        let Some(index) = chosen else {
            view.leave_chunks();
            if view.ruining.is_none() {
                view.set_cut_draft(None);
            }
            return waits;
        };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
            view.was_read = true;
        }
        let id = view.scene.id_of(index);
        let Some(id) = id else {
            view.leave_chunks();
            if view.ruining.is_none() {
                view.set_cut_draft(None);
            }
            return waits;
        };
        let (of, revision) = (pipeline::path(document, index), document.revision());
        let breaks = view.scene.world.get::<Breakable3D>(id);
        let mut open = view.breaking.take().filter(|old| old.of == of).unwrap_or_else(|| {
            let mut open = Breaking::new(of, breaks.cloned().unwrap_or_default());
            open.region.active = breaks.is_none();
            open
        });
        if open.seen != revision {
            // It is cut at once for whoever chooses something, and after a moment for whoever changes it.
            open.changed = (open.seen != 0).then(Instant::now);
            (open.seen, open.is_known) = (revision, false);
            open.breaks = breaks.cloned().unwrap_or_default();
            open.stop();
            open.region.read(document, index, &view.scene);
        }
        open.region.active |= breaks.is_none();
        open.region.writing = cut_saving;
        if open.region.active {
            let check = open.region.follow_bake(&view.library.root, &view.scene, id);
            let preview = open.region.follow_preview(view, document, index, id);
            view.breaking = Some(open);
            Pieces3D::look_at(&mut view.scene.world, None);
            return [waits, check, preview, cut_saving.then_some(LOADING)].into_iter().flatten().reduce(f32::min);
        }
        if view.ruining.is_none() {
            view.set_cut_draft(None);
        }
        open.is_baking = view.baking.is_some();
        let baked = open.breaks.baked.clone();
        if baked.is_empty() {
            open.state = None;
        } else if open.is_known && open.asked != Some(revision) && open.checking.is_none() && !open.is_baking {
            open.asked = Some(revision);
            if let Some(pieces) = cut_pieces_of(&view.scene.world, id) {
                let (tell, told) = channel();
                let root = view.library.root.clone();
                let work = move || _ = tell.send(bake_state(&root, &pieces, &baked));
                open.checking = std::thread::Builder::new().name("hex-bake-check".into()).spawn(work).ok().map(|_| told);
            }
        }
        match open.checking.as_ref().map(Receiver::try_recv) {
            Some(Ok(state)) => (open.state, open.checking) = (Some(state), None),
            Some(Err(TryRecvError::Disconnected)) => open.checking = None,
            _ => {}
        }
        let checks = open.checking.is_some().then_some(LOADING);
        view.breaking = Some(open);
        Pieces3D::look_at(&mut view.scene.world, Some(id));
        let shows = view.show_chunks(dt);
        [waits, checks, shows].into_iter().flatten().reduce(f32::min)
    }

    fn break_now(&mut self) -> Option<usize> {
        let of = &self.view3d.get_mut().as_ref()?.breaking.as_ref()?.of;
        self.document.as_ref()?.at_path(of)
    }

    /// Does an edit of the thing as one step, or none of it.
    fn change_break(&mut self, at: Option<usize>, edits: impl FnOnce(&mut Document, usize) -> Result<(), String>) {
        self.end_break(true);
        let (Some(index), Some(document)) = (at.or_else(|| self.break_now()), &mut self.document) else { return };
        let before = document.source.clone();
        let result = edits(document, index);
        match &result {
            Ok(()) => document.finish_edit(before),
            Err(_) => document.cancel_edit(before),
        }
        self.result(result);
    }

    fn write_break(&mut self, fields: &[(&str, String)]) {
        self.change_break(None, |document, index| breaking::set_fields(document, index, fields));
    }

    pub(super) fn press_break(&mut self, part: Part) {
        if self.press_region(part) {
            return;
        }
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) else { return };
        let turn = |picks: &mut Option<Picks>, to: Picks| *picks = if *picks == Some(to) { None } else { Some(to) };
        match part {
            Part::Pick(TAB, at) => {
                (open.tab, open.picks) = (usize::from(at).min(TABS.len() - 1), None);
                if at == 0 {
                    open.stop();
                }
            }
            Part::Pick(CAUSE, at) => {
                (open.cause, open.picks) = (usize::from(at).min(CAUSES.len() - 1), None);
                open.stop();
            }
            Part::Pick(PATTERN, at) => {
                let (pattern, name) = PATTERNS[usize::from(at).min(PATTERNS.len() - 1)];
                if open.breaks.pattern != pattern {
                    open.picks = (pattern == Spread::Point).then_some(Picks::Center);
                    self.write_break(&[("pattern", name.to_lowercase())]);
                }
            }
            Part::Press(CENTER) => turn(&mut open.picks, Picks::Center),
            Part::Press(ANCHOR) => turn(&mut open.picks, Picks::Anchor),
            Part::Press(POINT) => {
                open.stop();
                turn(&mut open.picks, Picks::Point);
            }
            Part::Press(FREE) => self.write_break(&[("anchored", "[]".to_owned())]),
            Part::Press(SEED) => {
                let seed = open.breaks.seed % 9999 + 1;
                self.write_break(&[("seed", seed.to_string())]);
            }
            Part::Press(REPAIR) => {
                let repair = !open.breaks.repair;
                self.write_break(&[("repair", repair.to_string())]);
            }
            Part::Press(INTERIOR) => self.offer(Offers::Interiors),
            Part::Press(RESET) => open.stop(),
            Part::Press(RUN) => self.run_trial(),
            Part::Press(BAKE) => self.begin_baking(false),
            Part::Press(RUBBLE) => self.begin_baking(true),
            _ => {}
        }
    }

    fn run_trial(&mut self) {
        let Some(index) = self.break_now() else { return };
        let Some(view) = self.view3d.get_mut() else { return };
        let (id, Some(open)) = (view.scene.id_of(index), &mut view.breaking) else { return };
        if open.trial.as_ref().is_some_and(|trial| !trial.is_over()) {
            open.runs = !open.runs;
            return;
        }
        let cause = open.cause();
        open.stop();
        open.picks = None;
        open.trial = id.and_then(|id| Trial3D::new(&view.scene.world, id, cause));
        open.runs = open.trial.is_some();
    }

    /// Writes the chunks, or the rubble of the simulation as it is now, on a thread of its own.
    fn begin_baking(&mut self, rubble: bool) {
        let Some(index) = self.break_now() else { return };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let Some(open) = view.breaking.as_mut().filter(|_| view.baking.is_none()) else { return };
        let Some(pieces) = view.scene.id_of(index).and_then(|id| cut_pieces_of(&view.scene.world, id)) else { return };
        open.runs = false;
        let places = match &open.trial {
            Some(trial) if rubble => Some(trial.rubble()),
            _ if rubble => return,
            _ => None,
        };
        let (root, name) = (view.library.root.clone(), &document.entities[index].name);
        let file = if rubble { breaking::rubble_file(&root, &pieces, name) } else { breaking::chunks_file(&root, &pieces, name, &open.breaks.baked) };
        let (tell, done) = channel();
        let to = file.clone();
        let work = move || _ = tell.send(breaking::bake(&root, &to, &pieces, places.as_deref()).map(|made| made.chunks));
        let started = std::thread::Builder::new().name("hex-bake".into()).spawn(work);
        if let Err(why) = started {
            return self.result(Err(format!("Can't bake: {why}")));
        }
        let rubble = rubble.then(|| open.breaks.interior.clone());
        view.baking = Some(Baking { of: open.of.clone(), file, rubble, done });
    }

    /// Takes what the thread has written into the scene, as one step. How soon to look again while it works.
    fn end_baking(&mut self) -> Option<f32> {
        let view = self.view3d.get_mut().as_mut()?;
        let result = match view.baking.as_ref()?.done.try_recv() {
            Err(TryRecvError::Empty) => return Some(LOADING),
            Err(TryRecvError::Disconnected) => Err("Baking ended unexpectedly".to_owned()),
            Ok(result) => result,
        };
        let baking = view.baking.take()?;
        let Baking { of, file, rubble, .. } = baking;
        // The same place may hold other chunks than before.
        if let Some(open) = &mut view.breaking {
            open.asked = None;
        }
        match result {
            Err(why) => self.result(Err(why)),
            Ok(chunks) => {
                let index = self.document.as_ref().and_then(|document| document.at_path(&of));
                if index.is_none() {
                    self.push_console(format!("Baked {file}. Its entity isn't in the open scene."), false);
                    return Some(0.0);
                }
                let what = if rubble.is_some() { "rubble" } else { "chunks" };
                let to = file.clone();
                self.change_break(index, move |document, index| match rubble {
                    None => breaking::set_fields(document, index, &[("baked", quoted(&to))]),
                    Some(interior) => breaking::add_rubble(document, index, &to, &interior).map(drop),
                });
                self.push_console(format!("Baked {what}: {file}, {chunks} chunks"), false);
            }
        }
        Some(0.0)
    }

    pub(super) fn slide_break(&mut self, which: u8, x: f32) {
        let Some(index) = self.break_now() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(open) = &mut view.breaking else { return };
        let Some((_, track)) = open.tracks.iter().find(|(known, _)| *known == which) else { return };
        let share = parts::share_at(*track, x);
        if open.region.active {
            return open.region.slide(which, share);
        }
        let field = match which {
            EXPLODE => return open.explode = (share * 50.0).round() / 50.0,
            FORCE => {
                open.forces[open.cause] = rounded(grown(FORCES[open.cause], share));
                return open.stop();
            }
            CHUNKS => ("chunks", grown(COUNT, share).round().to_string()),
            TOUGH => ("strength", number(rounded(grown(STRENGTH, share)))),
            SHEET => ("thickness", number(rounded(grown(THICK, share)))),
            _ => return,
        };
        let was = open.before.get_or_insert_with(|| document.source.clone()).clone();
        let result = breaking::set_fields(document, index, &[field]);
        if result.is_err() {
            open.before = None;
            document.cancel_edit(was);
        }
        self.result(result);
    }

    /// A slider is let go.
    pub(super) fn end_break(&mut self, keep: bool) {
        let before = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()).and_then(|open| open.before.take());
        let (Some(before), Some(document)) = (before, &mut self.document) else { return };
        if keep {
            document.finish_edit(before);
        } else {
            document.cancel_edit(before);
        }
        self.result(Ok(()));
    }

    /// A click on the thing while the panel waits for one. `false` if it doesn't.
    pub(super) fn picks_of_break(&mut self, point: Vec2, area: Rect) -> bool {
        if self.pick_region(point, area) {
            return true;
        }
        let index = self.break_now();
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some((picks, index)) = view.breaking.as_ref().and_then(|open| open.picks).zip(index) else { return false };
        let ray = view.stage.ray(point, area);
        // A click beside it says nothing, and doesn't choose something else either.
        let Some(hit) = Pieces3D::hit(&view.scene.world, ray.0, ray.1) else { return true };
        let place = view.scene.id_of(index).and_then(|id| view.scene.world.world_matrix(id));
        let (Some(open), Some(place)) = (&mut view.breaking, place) else { return true };
        let whole = |at: Vec3| (at * 1000.0).round() / 1000.0;
        match picks {
            Picks::Point => (open.blow, open.picks) = (Some((hit.at, ray.1)), None),
            Picks::Center => {
                open.picks = None;
                let at = whole(place.inverse().transform_point3(hit.at));
                self.write_break(&[("center", triple(at))]);
            }
            Picks::Anchor => {
                let at = whole(hit.middle);
                let mut anchored = open.breaks.anchored.clone();
                let before = anchored.len();
                anchored.retain(|other| other.distance(at) > 0.002);
                if anchored.len() == before {
                    anchored.push(at);
                }
                let list: Vec<String> = anchored.into_iter().map(triple).collect();
                self.write_break(&[("anchored", format!("[{}]", list.join(", ")))]);
            }
        }
        true
    }

    /// The textures of the project, for the cracks.
    pub(super) fn offers_of_break(&self) -> Vec<(String, String)> {
        let entry = |name: String| (name.clone(), name);
        let is_one = |path: &&std::path::PathBuf| Category::path(path) == Some(Category::Sprites);
        let files = self.dock().files.iter().filter(is_one).map(|path| entry(self.reference(path))).collect::<Vec<_>>();
        [(NOTHING.to_owned(), String::new())].into_iter().chain(files).collect()
    }

    pub(super) fn take_offer_of_break(&mut self, name: &str) {
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()).filter(|open| open.region.active) {
            open.region.set_interior(name);
            return;
        }
        self.write_break(&[("interior", quoted(name))]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Hit;
    use super::super::super::script_saved_tests::Shown;
    use super::super::Chip;
    use super::*;

    const WALL: &str = "scene 3d\n\nentity Wall {\n    PrototypeBlock3D block { size: (3, 2, 0.3), surface: brick },\n}\n\nentity Lamp {\n    OmniLight3D light {},\n}\n";
    /// A crate without one of its sides.
    const OPEN: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 4 3 2 1\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\n";

    fn shown(source: &str) -> (tempfile::TempDir, Shown) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("open.obj"), OPEN).unwrap();
        let mut shown = Shown::new(source);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        (folder, shown)
    }

    fn open(shown: &mut Shown) -> &mut Breaking {
        shown.view_mut().view3d.get_mut().as_mut().unwrap().breaking.as_mut().expect("the panel is open")
    }

    /// Goes on until this is so.
    fn until(shown: &mut Shown, what: &str, is_so: impl Fn(&mut Breaking) -> bool) {
        let started = Instant::now();
        loop {
            shown.view_mut().follow_break(STEP);
            shown.frame();
            if is_so(open(shown)) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(40), "it takes too long: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn press(shown: &mut Shown, part: Part) {
        let area = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(part)));
        shown.click(area.center());
        shown.frame();
    }

    #[test]
    fn a_wall_is_cut_simulated_and_baked() {
        let (folder, mut shown) = shown(WALL);
        shown.view_mut().begin_break();
        shown.frame();
        assert!(shown.source().contains("Breakable3D "), "{}", shown.source());
        until(&mut shown, "cut", |open| open.is_known);
        assert!(open(&mut shown).is_cut(), "{:?}", open(&mut shown).look);

        press(&mut shown, Part::Pick(TAB, 1));
        press(&mut shown, Part::Press(RUN));
        until(&mut shown, "simulated", |open| open.trial.as_ref().is_some_and(Trial3D::is_over));
        let (broken, moving) = open(&mut shown).trial.as_ref().map(|trial| (trial.broken(), trial.moving())).unwrap();
        assert!(broken > 0.0 && moving == 0, "{broken} broken, {moving} moving");
        let before = shown.source();

        press(&mut shown, Part::Pick(TAB, 2));
        press(&mut shown, Part::Press(RUBBLE));
        until(&mut shown, "rubble", |open| !open.is_baking);
        assert!(folder.path().join("assets/breakables/wall.rubble.glb").is_file());
        assert!(shown.source().contains("entity \"Wall Rubble\""), "{}", shown.source());
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), before, "one step for all of it");

        until(&mut shown, "cut again", |open| open.is_known);
        press(&mut shown, Part::Press(BAKE));
        until(&mut shown, "chunks", |open| !open.is_baking && open.state.is_some());
        assert_eq!(open(&mut shown).state, Some(BakeState::UpToDate));
        assert!(shown.source().contains("baked: \"assets/breakables/wall.chunks.glb\""), "{}", shown.source());
        shown.view_mut().write_break(&[("seed", "7".to_owned())]);
        until(&mut shown, "checked", |open| open.state == Some(BakeState::Outdated));
    }

    #[test]
    fn a_region_is_baked_with_one_undo_and_redo_per_change() {
        use horizon_input::{InputEvent, Key};

        let (folder, mut shown) = shown(WALL);
        let before = shown.source();
        shown.view_mut().begin_region();
        shown.frame();
        region::test_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        until(&mut shown, "region baked", |open| !region::is_pending(open));
        let cut = shown.source();
        assert!(cut.contains("Cut3D "), "{cut}");
        assert!(cut.contains("Collider3D cut_collider"), "{cut}");
        assert!(cut.contains("PrototypeBlock3D block"), "{cut}");
        assert_eq!(std::fs::read_dir(folder.path().join("ruins")).unwrap().count(), 1);
        let document = shown.view_mut().document.as_mut().unwrap();
        document.undo();
        assert_eq!(document.source, before);
        document.redo();
        assert_eq!(document.source, cut);
        shown.frame();

        press(&mut shown, Part::Row(region::SAVED_FIRST, 0));
        shown.send(InputEvent::key(Key::Delete, true));
        shown.send(InputEvent::key(Key::Delete, false));
        until(&mut shown, "region removed", |open| !region::is_pending(open));
        assert_eq!(shown.source(), before);
        shown.send(InputEvent::key(Key::Delete, true));
        shown.send(InputEvent::key(Key::Delete, false));
        assert_eq!(shown.source(), before, "Delete with no cut selected leaves the wall alone");
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), cut);
        shown.frame();
        press(&mut shown, Part::Fold);
        shown.send(InputEvent::key(Key::Delete, true));
        assert!(!shown.source().contains("entity Wall"), "Delete returns to the scene selection outside the list");
    }

    #[test]
    fn a_pointer_stroke_survives_a_press_beside_the_wall() {
        let (_folder, mut shown) = shown(WALL);
        let view = shown.view_mut().view3d.get_mut().as_mut().unwrap();
        view.stage.camera = horizon::scene_view::ViewCamera::towards(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO);
        let area = Shown::BOUNDS;
        let at = |point: Vec3| area.min() + view.stage.camera.on_screen(point, area.size()).unwrap();
        let (start, end, beside) = (
            at(Vec3::new(-0.5, 0.5, 0.15)),
            at(Vec3::new(0.5, 0.5, 0.15)),
            at(Vec3::new(0.0, 2.0, 0.15)),
        );

        shown.view_mut().begin_region();
        shown.frame();
        region::test_stroke(open(&mut shown));
        shown.view_mut().begin_region_drag();
        assert!(shown.view_mut().pick_region(start, area));
        assert!(shown.view_mut().pick_region(end, area));
        let points = region::points(open(&mut shown)).to_vec();
        assert_eq!(points.len(), 2);
        shown.view_mut().end_region_drag();

        region::test_stroke(open(&mut shown));
        shown.view_mut().begin_region_drag();
        assert!(!shown.view_mut().pick_region(beside, area));
        assert_eq!(region::points(open(&mut shown)), points.as_slice());
    }

    #[test]
    #[ignore = "wall pointer timing on the reference PC with HEX_CUT_TIMING_WALL"]
    fn a_large_wall_stroke_keeps_each_pointer_move_under_sixteen_milliseconds() {
        use horizon::assets3d::CookState;

        const LIMIT: Duration = Duration::from_millis(16);
        const LOADING: Duration = Duration::from_secs(25);
        let wall = std::env::var_os("HEX_CUT_TIMING_WALL").expect("the 93,600-triangle wall OBJ");
        let folder = tempfile::tempdir().unwrap();
        std::fs::copy(wall, folder.path().join("wall.obj")).unwrap();
        let mut shown = Shown::new("scene 3d\nentity Wall { Mesh3D mesh { asset: \"wall.obj\" } }\n");
        shown.view_mut().project = Some(folder.path().to_path_buf());
        let loaded = Instant::now();
        shown.look();
        loop {
            let state = shown.view().view3d.borrow().as_ref()
                .and_then(|view| view.library.models.borrow().cook_state("wall.obj"))
                .expect("drawing the imported wall must request its model");
            match state {
                CookState::Ready(cooked) => {
                    assert_eq!(cooked.collision.indices.len(), 93_600);
                    break;
                }
                CookState::Failed(why) => panic!("the imported wall could not be cooked: {why}"),
                CookState::Waiting | CookState::Cooking { .. } => {}
            }
            assert!(loaded.elapsed() < LOADING, "the imported wall was requested but did not finish cooking within {LOADING:?}");
            std::thread::sleep(Duration::from_millis(4));
        }
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.view_mut().begin_region();
        shown.frame();
        let area = Shown::BOUNDS;
        let view = shown.view_mut().view3d.get_mut().as_mut().unwrap();
        view.stage.camera = horizon::scene_view::ViewCamera::towards(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO);
        let points: Vec<_> = (0..=24).map(|index| {
            let at = Vec3::new(-1.2 + index as f32 * 0.1, 0.8, 0.15);
            area.min() + view.stage.camera.on_screen(at, area.size()).unwrap()
        }).collect();
        region::test_stroke(open(&mut shown));
        shown.view_mut().begin_region_drag();
        let mut longest = Duration::ZERO;
        for (index, point) in points.into_iter().enumerate() {
            let began = Instant::now();
            let hit = shown.view_mut().pick_region(point, area);
            let elapsed = began.elapsed();
            assert!(hit, "stroke step {index} must hit the wall");
            if index == 0 {
                println!("93,600-triangle wall, first pointer step: {:.3} ms", elapsed.as_secs_f64() * 1000.0);
            }
            longest = longest.max(elapsed);
        }
        println!("93,600-triangle wall, longest pointer step: {:.3} ms", longest.as_secs_f64() * 1000.0);
        assert!(longest < LIMIT, "the longest pointer step took {longest:?}");
        shown.view_mut().end_region_drag();

        shown.view_mut().press_break(Part::Press(region::ADD));
        assert!(shown.view().cut_saving());
        std::thread::sleep(Duration::from_millis(100));
        let escape = Instant::now();
        assert!(shown.view_mut().cancel_region());
        while shown.view().saves.shape_save.is_some() {
            shown.view_mut().saves_tick();
            assert!(escape.elapsed() < Duration::from_secs(45), "the cutter did not release the save slot");
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("Escape to another cut: {:.3} ms", escape.elapsed().as_secs_f64() * 1000.0);
        shown.view_mut().press_break(Part::Press(region::ADD));
        assert!(shown.view().cut_saving());
        shown.view_mut().cancel_region();
        shown.view_mut().finish_saves().unwrap();
    }

    #[test]
    fn removing_the_last_cut_restores_the_import_without_editing_it() {
        let source = "scene 3d\nentity Crate { Mesh3D mesh { asset: \"crate.obj\" } }\n";
        let (folder, mut shown) = shown(source);
        let model = format!("{OPEN}f 8 7 3 4\n");
        let file = folder.path().join("crate.obj");
        std::fs::write(&file, &model).unwrap();
        shown.view_mut().begin_region();
        shown.frame();
        region::test_imported_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        shown.view_mut().finish_saves().unwrap();
        assert!(shown.source().contains("asset: \"ruins/"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), model);

        shown.frame();
        let menu = shown.view().cut_row_menu(0);
        assert!(shown.view_mut().act_on_cut_row(&menu[2].id));
        shown.view_mut().finish_saves().unwrap();
        assert!(shown.source().contains("asset: \"crate.obj\""));
        assert!(!shown.source().contains("Cut3D "));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), model);
    }

    #[test]
    fn a_cut_can_finish_on_its_scene_while_a_2d_tab_is_open() {
        for close in [false, true] {
            let (folder, mut shown) = shown(WALL);
            let path = folder.path().join("Wall.scene.hor");
            let other = folder.path().join("Hud.scene.hor");
            std::fs::write(folder.path().join("project.hor"), "project { name: \"Cut Test\", namespace: CutTest }").unwrap();
            std::fs::write(&path, WALL).unwrap();
            std::fs::write(&other, "scene 2d\nentity Hud {}\n").unwrap();
            shown.view_mut().load(path.clone());
            shown.look();
            shown.view_mut().choose(vec![0]);
            shown.view_mut().begin_region();
            shown.frame();
            region::test_cut(open(&mut shown));
            shown.view_mut().press_break(Part::Press(region::ADD));
            shown.view_mut().load(other.clone());
            if close {
                shown.view_mut().close_now(&path, false);
            }

            shown.view_mut().finish_saves().unwrap();
            assert_eq!(shown.view().document.as_ref().unwrap().path, other);
            if close {
                let ruins = folder.path().join("ruins");
                assert!(!ruins.is_dir() || std::fs::read_dir(ruins).unwrap().next().is_none());
                assert!(!shown.view().open_documents.contains_key(&path));
            } else {
                assert!(shown.view().open_documents.get(&path).unwrap().source.contains("Cut3D "));
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), WALL);
        }
    }

    #[test]
    fn cancelling_a_region_keeps_the_original_and_leaves_no_file() {
        let (folder, mut shown) = shown(WALL);
        let before = shown.source();
        shown.view_mut().begin_region();
        shown.frame();
        region::test_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        assert!(shown.view().cut_saving());
        assert_eq!(shown.source(), before);
        assert!(shown.view_mut().cancel_region());
        assert!(!region::is_pending(open(&mut shown)));
        shown.view_mut().finish_saves().unwrap();
        assert_eq!(shown.source(), before);
        let ruins = folder.path().join("ruins");
        assert!(!ruins.is_dir() || std::fs::read_dir(ruins).unwrap().next().is_none());
    }

    #[test]
    fn escape_keeps_a_queued_save_after_cancelling_the_cut() {
        for save_all in [false, true] {
            let (folder, mut shown) = shown(WALL);
            let path = folder.path().join("Wall.scene.hor");
            std::fs::write(&path, WALL).unwrap();
            shown.view_mut().document = Some(Document::parse(path.clone(), WALL.to_owned()).unwrap());
            shown.look();
            shown.view_mut().choose(vec![0]);
            shown.view_mut().document.as_mut().unwrap().write_field(1, None, "position", "(1, 0, 0)".into()).unwrap();
            let changed = shown.source();

            shown.view_mut().begin_region();
            shown.frame();
            region::test_cut(open(&mut shown));
            let hold = shown.view_mut().hold_next_scene_change();
            shown.view_mut().press_break(Part::Press(region::ADD));
            if save_all {
                assert_eq!(shown.view_mut().save_all_aside(), Some((0, 1)));
            } else {
                assert!(shown.view_mut().save_aside());
            }
            assert!(shown.view_mut().cancel_region());
            hold.release();
            shown.view_mut().finish_saves().unwrap();
            let on_disk = std::fs::read_to_string(&path).unwrap();
            assert!(on_disk.lines().eq(changed.lines()));
            assert_eq!(shown.source(), changed);
        }
    }

    #[test]
    fn save_all_applies_and_saves_a_cut_that_finishes_first() {
        let (folder, mut shown) = shown(WALL);
        let path = folder.path().join("Wall.scene.hor");
        std::fs::write(&path, WALL).unwrap();
        shown.view_mut().document = Some(Document::parse(path.clone(), WALL.to_owned()).unwrap());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.view_mut().document.as_mut().unwrap().write_field(1, None, "position", "(1, 0, 0)".into()).unwrap();

        shown.view_mut().begin_region();
        shown.frame();
        region::test_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        shown.view().wait_scene_change_ready();
        // The cut is taken in at once. A busy disk may still be writing the scene then.
        let (saved, writing) = shown.view_mut().save_all_aside().unwrap();
        assert_eq!(saved + writing, 1);
        assert!(!shown.view().cut_saving());
        assert!(shown.source().contains("Cut3D "));
        assert!(!shown.view_mut().cancel_region());
        shown.view_mut().finish_saves().unwrap();
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(shown.source().contains("Cut3D "));
        assert!(shown.source().contains("position: (1, 0, 0)"));
        assert!(on_disk.lines().eq(shown.source().lines()));
    }

    #[test]
    fn a_selected_region_follows_inspector_edits_and_undo() {
        let (_folder, mut shown) = shown(WALL);
        shown.view_mut().begin_region();
        shown.frame();
        region::test_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        shown.view_mut().finish_saves().unwrap();
        until(&mut shown, "cut is up to date", |open| region::bake_state(open) == Some(BakeState::UpToDate));
        shown.view_mut().press_break(Part::Row(region::SAVED_FIRST, 0));
        let original = region::selected_seed(open(&mut shown));
        let changed = original.wrapping_add(7);
        let write_seed = |shown: &mut Shown| {
            let document = shown.view_mut().document.as_mut().unwrap();
            let cut = document.entities[0].components.iter().position(|component| component.kind == "Cut3D").unwrap();
            document.write_field(0, Some(cut), "seed", changed.to_string()).unwrap();
        };
        write_seed(&mut shown);
        until(&mut shown, "cut is outdated", |open| region::bake_state(open) == Some(BakeState::Outdated));
        assert_eq!(region::selected_seed(open(&mut shown)), changed);

        shown.view_mut().document.as_mut().unwrap().undo();
        shown.frame();
        assert_eq!(region::selected_seed(open(&mut shown)), original);
        write_seed(&mut shown);
        shown.view_mut().press_break(Part::Press(region::ADD));
        shown.view_mut().finish_saves().unwrap();
        assert!(shown.source().contains(&format!("seed: {changed}")));
        until(&mut shown, "cut is up to date again", |open| region::bake_state(open) == Some(BakeState::UpToDate));

        write_seed(&mut shown);
        let document = shown.view_mut().document.as_mut().unwrap();
        let cut = document.entities[0].components.iter().position(|component| component.kind == "Cut3D").unwrap();
        document.write_field(0, Some(cut), "enabled", "false".to_owned()).unwrap();
        until(&mut shown, "a disabled cut is outdated", |open| region::bake_state(open) == Some(BakeState::Outdated));
        shown.view_mut().press_break(Part::Press(region::APPLY_ALL));
        shown.view_mut().finish_saves().unwrap();
        assert!(!shown.source().contains("Mesh3D cut_mesh"));
        assert!(shown.source().contains("Cut3D "));
    }

    #[test]
    fn a_changed_scene_keeps_its_newer_text_and_discards_the_cut_file() {
        let (folder, mut shown) = shown(WALL);
        shown.view_mut().begin_region();
        shown.frame();
        region::test_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        shown.view_mut().document.as_mut().unwrap().write_field(1, None, "position", "(1, 0, 0)".into()).unwrap();
        let changed = shown.source();
        let why = shown.view_mut().finish_saves().unwrap_err();
        assert!(why.contains("The scene changed"), "{why}");
        assert_eq!(shown.source(), changed);
        assert_eq!(std::fs::read_dir(folder.path().join("ruins")).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_region_write_keeps_the_original_and_can_be_retried() {
        let (folder, mut shown) = shown(WALL);
        let before = shown.source();
        let ruins = folder.path().join("ruins");
        std::fs::write(&ruins, b"occupied").unwrap();
        shown.view_mut().begin_region();
        shown.frame();
        region::test_cut(open(&mut shown));
        shown.view_mut().press_break(Part::Press(region::ADD));
        let error = shown.view_mut().finish_saves().unwrap_err();
        assert!(error.contains("Can't create the ruins folder"), "{error}");
        assert_eq!(shown.source(), before);
        assert_eq!(std::fs::read(&ruins).unwrap(), b"occupied");

        std::fs::remove_file(ruins).unwrap();
        shown.view_mut().press_break(Part::Press(region::ADD));
        shown.view_mut().finish_saves().unwrap();
        assert!(shown.source().contains("Cut3D "));
    }

    #[test]
    fn an_open_model_offers_to_be_repaired() {
        let (_folder, mut shown) = shown("scene 3d\n\nentity Crate {\n    Mesh3D mesh { asset: \"open.obj\" },\n    Breakable3D breaks {},\n}\n");
        until(&mut shown, "cut", |open| open.is_known);
        let why = open(&mut shown).look.clone().unwrap().unwrap_err();
        assert_eq!(trouble(&why), "Can't cut: 4 open edges.");
        press(&mut shown, Part::Press(REPAIR));
        assert!(shown.source().contains("repair: true"), "{}", shown.source());
        until(&mut shown, "repaired", |open| open.is_known);
        assert!(open(&mut shown).is_cut(), "{:?}", open(&mut shown).look);
        shown.view_mut().document.as_mut().unwrap().undo();
        assert!(!shown.source().contains("repair"), "{}", shown.source());
    }

    #[test]
    fn a_slider_is_one_step_and_the_panel_goes_with_the_choice() {
        let (_folder, mut shown) = shown(&WALL.replace("surface: brick },", "surface: brick },\n    Breakable3D breaks {},"));
        let before = shown.source();
        until(&mut shown, "cut", |open| open.is_known);
        let area = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(Part::Slide(CHUNKS))));
        for share in [0.3, 0.6, 0.8] {
            shown.view_mut().slide_break(CHUNKS, area.x + area.width * share);
            shown.frame();
        }
        shown.view_mut().end_break(true);
        assert!(shown.source().contains("chunks: "), "{}", shown.source());
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), before);
        shown.view_mut().choose(vec![1]);
        shown.view_mut().follow_break(STEP);
        assert!(shown.view_mut().view3d.get_mut().as_ref().unwrap().breaking.is_none());
    }
}
