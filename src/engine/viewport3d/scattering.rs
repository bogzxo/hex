//! The panel of a group that is scattered. It is there while the group is chosen. The first change begins a step that shows what comes
//! of it at once, and Apply, or whatever somebody does beside the panel, ends it. Model choices and painted strokes are steps of their own.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use horizon::components3d::{Scatter3D, ScatterCollision3D, ScatterShape3D, ScatterSide3D};
use horizon::scatter::{MOST, Shape, dab};
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::overlay::{Form, Shape as Drawn};
use horizon_ui::{EventCtx, Theme};

use super::super::document::{Document, SCATTER, recipe_fields, stem_of};
use super::super::{Category, Edit, EngineWorkspaceView, Hit, Popup, Tool, model_sets, path3d, pipeline};
use super::scatter::{Strewn, Surroundings, Things};
use super::tool_panel::{Line, Part, Tracks, grown, share_of, stepped};
use super::wayside;
use super::{Chip, Viewport3D};

const SHAPES: [&str; 3] = ["Area", "Along", "Around"];
const SIDES: [(ScatterSide3D, &str); 3] = [(ScatterSide3D::Both, "Both"), (ScatterSide3D::Left, "Left"), (ScatterSide3D::Right, "Right")];
/// Metres.
const BRUSH: (f32, f32) = (0.5, 50.0);
/// What the far end of the distance goes to. Its slider begins at the edge itself.
const FAR: f32 = 50.0;
/// How far into the water or onto the road it goes, and the part of the slider for that.
const INTO: (f32, f32) = (5.0, 0.25);
const DEEP: f32 = 3.0;
const APART: f32 = 10.0;
const SCALE: (f32, f32) = (0.1, 10.0);
const COUNT: (f32, f32) = (1.0, MOST as f32);

const SHAPE: u8 = 0;
const TARGET: u8 = 1;
const SIDE: u8 = 2;
const ADD: u8 = 3;
const AMOUNT: u8 = 4;
const NEAR: u8 = 5;
const REACH: u8 = 6;
const SMALL: u8 = 7;
const LARGE: u8 = 8;
const SPACING: u8 = 9;
const TILT: u8 = 10;
const SIZE: u8 = 11;
const LEFT_OUT: u8 = 12;
const SEED: u8 = 13;
const CANCEL: u8 = 14;
const APPLY: u8 = 15;
const COLLIDERS: u8 = 16;
const WATER: u8 = 17;
/// Which of them get a collider, with the words of the list and of the panel.
const COLLISIONS: [(ScatterCollision3D, &str, &str); 3] =
    [(ScatterCollision3D::Auto, "Auto, above 0.5 m", "Auto"), (ScatterCollision3D::None, "None", "None"), (ScatterCollision3D::All, "All", "All")];
/// From here on the models: a number for the slider of each, and one for its cross.
const THINGS: u8 = 100;
const CROSSES: u8 = 180;
/// More models than that are no longer to be told apart in a panel.
const MOST_THINGS: usize = 8;

/// What the list that is open for the panel is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Offers {
    Things,
    Targets,
    Colliders,
    /// The terrain layers that a road can be painted with.
    Layers,
    PathModels,
    AddPathModel,
    WayMaterials(u8),
    WayModels,
    WayTubes,
    /// The textures for the cracks of something that breaks.
    Interiors,
    /// Growth presets offered by the Ruin dialog.
    RuinKinds,
    Art,
    ShapeMaterials,
    Kit,
}

pub(super) struct Scattering {
    /// The names that lead to the group.
    of: Vec<String>,
    recipe: Scatter3D,
    /// The recipe last written in the document.
    written: Scatter3D,
    /// The text before the first change that isn't a step yet.
    before: Option<String>,
    /// Finished strokes and model choices wait here until their placement is ready.
    steps: VecDeque<Scatter3D>,
    /// The revision of the text that the recipe was read from or written to.
    seen: u64,
    /// Something changed since the things were placed.
    is_due: bool,
    /// Whether it was looked at if the recipe still gives what is there.
    is_checked: bool,
    is_old: bool,
    waits: bool,
    things: Things,
    around: Option<Surroundings>,
    strewn: Option<Strewn>,
    outline: Vec<Vec<Vec3>>,
    fault: Option<String>,
    shows_left_out: bool,
    /// Metres.
    brush: f32,
    draws: Option<AreaStroke>,
    pub tracks: Tracks,
}

struct AreaStroke {
    erases: bool,
    before: Scatter3D,
    changed: bool,
}

pub(super) struct Undone {
    of: Vec<String>,
    revision: u64,
    recipes: Vec<Scatter3D>,
}

/// Whether a prefab is one for 3D scenes, by the first line of its file.
fn is_solid(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    let first = text.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//"));
    first.is_some_and(|line| line.split_whitespace().take(2).eq(["prefab", "3d"]))
}

fn metres(value: f32) -> String {
    format!("{}", (value * 100.0).round() / 100.0)
}

/// A slider that is finer where the numbers are small, from 0.
fn squared(most: f32, share: f32) -> f32 {
    stepped(share * share * most)
}

/// The distance at a part of its slider, and back. From an edge it goes to both sides.
fn away_at(is_from_edge: bool, share: f32) -> f32 {
    const SNAPS: f32 = 0.01;
    let (into, from) = if is_from_edge { INTO } else { (0.0, 0.0) };
    if (share - from).abs() < SNAPS {
        0.0
    } else if share < from {
        -stepped((1.0 - share / from) * into)
    } else {
        squared(FAR, (share - from) / (1.0 - from))
    }
}
fn share_away(is_from_edge: bool, metres: f32) -> f32 {
    let (into, from) = if is_from_edge { INTO } else { (1.0, 0.0) };
    if metres < 0.0 { from * (1.0 + metres / into).max(0.0) } else { from + (1.0 - from) * (metres / FAR).sqrt() }
}

impl Scattering {
    fn new(of: Vec<String>, recipe: Scatter3D, seen: u64) -> Self {
        Self {
            of,
            written: recipe.clone(),
            recipe,
            before: None,
            steps: VecDeque::new(),
            seen,
            is_due: false,
            is_checked: false,
            is_old: false,
            waits: false,
            things: Things::default(),
            around: None,
            strewn: None,
            outline: vec![],
            fault: None,
            shows_left_out: false,
            brush: 4.0,
            draws: None,
            tracks: vec![],
        }
    }

    fn end_stroke(&mut self, keep: bool) -> bool {
        let Some(stroke) = self.draws.take() else { return false };
        self.around = None;
        if keep && stroke.changed {
            self.steps.push_back(self.recipe.clone());
        } else if !keep {
            self.recipe = stroke.before;
            self.outline.clear();
            self.is_checked = false;
        }
        true
    }

    fn take_step(&mut self) -> Option<Scatter3D> {
        let undone = self.steps.pop_back()?;
        self.recipe = self.steps.back().unwrap_or(&self.written).clone();
        self.recipe.placed.clone_from(&self.written.placed);
        self.outline.clear();
        self.is_checked = false;
        Some(undone)
    }

    /// The smallest and the largest scale.
    fn sizes(&self) -> [f32; 2] {
        let Scatter3D { scale, scale_spread, .. } = self.recipe;
        [scale * (1.0 - scale_spread), scale * (1.0 + scale_spread)]
    }

    pub fn lines(&self) -> Vec<Line> {
        let recipe = &self.recipe;
        let mut lines = vec![Line::Title("Scatter")];
        let shape = recipe.shape as usize;
        lines.push(Line::Pick(SHAPE, &SHAPES, shape, "In a painted area, along a path or river, or around an entity"));
        let target = if recipe.target.is_empty() { "None".to_owned() } else { recipe.target.clone() };
        match recipe.shape {
            ScatterShape3D::Area => {
                let said = format!("Brush Size  {} m", metres(self.brush));
                lines.push(Line::Slide(SIZE, said, share_of(BRUSH, self.brush), "Radius of the brush. Paint in the viewport, hold Ctrl to erase."));
            }
            ScatterShape3D::Along => {
                lines.push(Line::Menu(TARGET, "Along", target, "Path or river to follow"));
                const NAMES: [&str; 3] = [SIDES[0].1, SIDES[1].1, SIDES[2].1];
                let side = SIDES.iter().position(|(side, _)| *side == recipe.side).unwrap_or(0);
                lines.push(Line::Pick(SIDE, &NAMES, side, "Sides of the path, in the direction of its points"));
            }
            ScatterShape3D::Around => {
                let target = if recipe.target.is_empty() { "This Group".to_owned() } else { target };
                lines.push(Line::Menu(TARGET, "Around", target, "Entity in the center"));
            }
        }
        let whole: f32 = (0..recipe.models.len()).map(|number| recipe.weight(number).max(0.0)).sum();
        for (number, model) in recipe.models.iter().enumerate().take(MOST_THINGS) {
            let share = recipe.weight(number).max(0.0) / whole.max(1e-6);
            lines.push(Line::Thing {
                slide: THINGS + number as u8,
                remove: CROSSES + number as u8,
                file: PathBuf::from(model),
                name: stem_of(model).to_owned(),
                share,
                says: format!("{:.0} %", share * 100.0),
            });
        }
        if recipe.models.len() > MOST_THINGS {
            lines.push(Line::Said(ADD, format!("{} more in the Inspector", recipe.models.len() - MOST_THINGS), ""));
        } else {
            lines.push(Line::Add(ADD, "Add Model or Prefab", "Adds a model or prefab of the project"));
        }
        let count = share_of(COUNT, recipe.count.max(1) as f32);
        lines.push(Line::Slide(AMOUNT, format!("Count  {}", recipe.count), count, "Number of objects"));
        if recipe.shape != ScatterShape3D::Area {
            let [near, far] = recipe.distance();
            let share = |value: f32| share_away(recipe.from_edge, value);
            let said = format!("Distance  {} to {} m", metres(near), metres(far));
            let from = if recipe.from_edge { "Distance from the edge. Negative values are in the water or on the road." } else { "Distance from the center" };
            lines.push(Line::Range([NEAR, REACH], said, [share(near), share(far)], from));
            if near < 0.0 && recipe.from_edge {
                let deep = (recipe.max_water_depth / DEEP).clamp(0.0, 1.0);
                lines.push(Line::Slide(WATER, format!("Water Depth  up to {} m", metres(recipe.max_water_depth)), deep, "Deepest water in which objects are placed"));
            }
        }
        let [small, large] = self.sizes();
        let shares = [small, large].map(|size| share_of(SCALE, size.max(SCALE.0)));
        lines.push(Line::Range([SMALL, LARGE], format!("Scale  {} to {}", metres(small), metres(large)), shares, "Smallest and largest scale"));
        let gap = (recipe.spacing.max(0.0) / APART).sqrt();
        lines.push(Line::Slide(SPACING, format!("Spacing  {} m", metres(recipe.spacing)), gap, "Minimum free distance to other objects"));
        let tilt = recipe.random_tilt / 90.0;
        lines.push(Line::Slide(TILT, format!("Random Tilt  {:.0}\u{b0}", recipe.random_tilt), tilt, "Maximum random tilt"));
        let collides = COLLISIONS.iter().find(|(collision, ..)| *collision == recipe.collision).map_or("", |(.., name)| name);
        let collides = match &self.strewn {
            Some(strewn) if !strewn.answer.placed.is_empty() => format!("{collides}, {} of {}", strewn.solid(recipe), strewn.answer.placed.len()),
            _ => collides.to_owned(),
        };
        lines.push(Line::Menu(COLLIDERS, "Colliders", collides, "Which models get a Collider3D. Prefabs keep their own."));
        if let Some(fault) = &self.fault {
            lines.push(Line::Note(format!("{fault}.")));
        } else if self.waits {
            lines.push(Line::Said(LEFT_OUT, "Loading models\u{2026}".into(), ""));
        } else if self.is_old && self.before.is_none() {
            lines.push(Line::Note("Out of date. The ground or the objects around it have changed.".into()));
        } else if let Some(strewn) = &self.strewn {
            let hint = match (strewn.answer.left_out.is_empty(), self.shows_left_out) {
                (true, _) => "",
                (_, false) => "Click to show the positions that were left out",
                (_, true) => "Click to hide the positions that were left out",
            };
            lines.push(Line::Said(LEFT_OUT, strewn.line(), hint));
        }
        let mut buttons = vec![(SEED, "Reseed".to_owned(), "Other random positions")];
        if self.before.is_some() {
            buttons.push((CANCEL, "Cancel".into(), "Discards the changes (Esc)"));
            buttons.push((APPLY, "Apply".into(), "Keeps the changes as one step (Enter)"));
        } else {
            buttons.push((APPLY, "Update".into(), "Places the objects again. Objects that you have changed stay."));
        }
        lines.push(Line::Buttons(buttons));
        lines
    }

    /// Moves a slider, from 0 to 1. Whether the things have to be placed again.
    fn slide(&mut self, which: u8, share: f32) -> bool {
        let was = self.recipe.clone();
        let recipe = &mut self.recipe;
        let [near, far] = recipe.distance();
        let [small, large] = [recipe.scale * (1.0 - recipe.scale_spread), recipe.scale * (1.0 + recipe.scale_spread)];
        let size = |share| stepped(grown(SCALE, share)).max(SCALE.0);
        let mut sizes = |small: f32, large: f32| {
            let tidy = |value: f32| (value * 1000.0).round() / 1000.0;
            recipe.scale = tidy((small + large) * 0.5);
            recipe.scale_spread = tidy((large - small) / (large + small)).clamp(0.0, 1.0);
        };
        match which {
            SIZE => {
                self.brush = stepped(grown(BRUSH, share)).max(BRUSH.0);
                return false;
            }
            SMALL => sizes(size(share).min(large), large),
            LARGE => sizes(small, size(share).max(small)),
            AMOUNT => recipe.count = grown(COUNT, share).round() as u32,
            NEAR => {
                (recipe.min_distance, recipe.max_distance) = (away_at(recipe.from_edge, share).min(far), far);
                // Without any depth nothing would stand there.
                if recipe.min_distance < 0.0 && recipe.max_water_depth <= 0.0 {
                    recipe.max_water_depth = 0.5;
                }
            }
            REACH => (recipe.min_distance, recipe.max_distance) = (near, away_at(recipe.from_edge, share).max(near)),
            WATER => recipe.max_water_depth = stepped(share * DEEP),
            SPACING => recipe.spacing = squared(APART, share),
            TILT => recipe.random_tilt = (share * 90.0).round(),
            _ => {
                let Some(number) = which.checked_sub(THINGS).map(usize::from).filter(|number| *number < recipe.models.len()) else { return false };
                let mut weights: Vec<f32> = (0..recipe.models.len()).map(|number| recipe.weight(number).max(0.0)).collect();
                let others: f32 = weights.iter().sum::<f32>() - weights[number];
                if weights.len() < 2 {
                    return false;
                }
                // The others keep their shares beside each other. One alone never has everything, or they would have none to keep.
                let share = share.clamp(0.0, 0.95);
                let others = if others > 1e-6 { others } else { 1.0 };
                weights[number] = ((others * share / (1.0 - share)) * 100.0).round() / 100.0;
                recipe.weights = weights;
            }
        }
        self.recipe != was
    }

    /// The area that is drawn grows or shrinks, with as many things to a square metre as before.
    fn draw(&mut self, at: Vec2, erases: bool) -> bool {
        let size = |discs: &[Vec3]| Shape::Area { discs: discs.to_vec(), height: 0.0 }.size();
        let was = size(&self.recipe.area);
        if !dab(&mut self.recipe.area, at, self.brush, erases) {
            return false;
        }
        let now = size(&self.recipe.area);
        if was > 1.0 && now > 0.0 {
            self.recipe.count = ((self.recipe.count as f32 * now / was).round() as u32).clamp(1, MOST as u32);
        }
        true
    }

    /// What is drawn over the scene.
    pub fn shapes(&self, theme: &Theme) -> Vec<Drawn> {
        let lines = self.outline.iter().map(|places| {
            Drawn::new(Form::Line { places: places.clone(), is_closed: false }).lined(1.5, theme.accent)
        });
        let out = self.strewn.iter().filter(|_| self.shows_left_out).flat_map(|strewn| &strewn.answer.left_out);
        lines.chain(out.map(|(at, _)| Drawn::new(Form::Dot { at: *at, size: 8.0 }).filled(theme.danger))).collect()
    }
}

impl Viewport3D {
    /// The lines of the panel that is open, of copies, of a group that is scattered, of something that breaks or of a path.
    pub(super) fn tool_lines(&self) -> Option<Vec<Line>> {
        let scattered = || self.scattering.as_ref().map(Scattering::lines);
        let breaking = || self.breaking.as_ref().map(super::breaking::Breaking::lines);
        let ruining = || self.ruining.as_ref().map(super::ruining::Ruining::lines);
        self.growing.as_ref().map(super::growing::Growing::lines)
            .or_else(|| self.copies.as_ref().map(super::repeat::Copies::lines))
            .or_else(scattered).or_else(ruining).or_else(breaking).or_else(|| self.kit_lines()).or_else(|| self.art_lines()).or_else(|| self.shape_lines()).or_else(|| self.plan.as_ref().map(super::plan::PlanPanel::lines)).or_else(|| self.wayside.as_ref().map(|open| open.lines(self.scene.world.resources.get())))
    }

    /// Whether the group that is chosen has an area, which a brush draws.
    pub(super) fn has_area(&self) -> bool {
        self.scattering.as_ref().is_some_and(|open| open.recipe.shape == ScatterShape3D::Area)
    }

    pub(super) fn keep_tracks(&mut self, tracks: Tracks) {
        if let Some(growth) = &mut self.growing {
            growth.tracks = tracks;
        } else if let Some(copies) = &mut self.copies {
            copies.tracks = tracks;
        } else if let Some(scattering) = &mut self.scattering {
            scattering.tracks = tracks;
        } else if let Some(ruining) = &mut self.ruining {
            ruining.tracks = tracks;
        } else if let Some(breaking) = &mut self.breaking {
            breaking.tracks = tracks;
        } else if let Some(edit) = &mut self.shape_edit {
            edit.tracks = tracks;
        } else if let Some(plan) = &mut self.plan {
            plan.tracks = tracks;
        } else if let Some(wayside) = &mut self.wayside {
            wayside.tracks = tracks;
        }
    }
}

impl EngineWorkspaceView {
    /// The only chosen entity, if it is a group that is scattered.
    fn chosen_scatter(&self) -> Option<usize> {
        let (document, index) = (self.document.as_ref()?, self.selected()?);
        let node = document.entities.get(index)?;
        (self.chosen().len() == 1 && document.is_3d() && node.component(SCATTER).is_some() && !node.locked(&document.source)).then_some(index)
    }

    /// Whether the brush draws the area of a group.
    fn draws_scatter(&mut self) -> bool {
        let Some(chosen) = self.chosen_scatter().filter(|_| self.viewport.tool == Tool::Rect) else { return false };
        let Some(document) = &self.document else { return false };
        self.view3d.get_mut().as_ref().and_then(|view| view.scattering.as_ref()).is_some_and(|open| {
            open.recipe.shape == ScatterShape3D::Area && document.at_path(&open.of) == Some(chosen)
        })
    }

    /// Makes a new group for what is chosen: along a path, around anything else, or in an area that is to be drawn.
    pub(in super::super) fn begin_scatter(&mut self) {
        self.end_ruin(true);
        self.end_array(true);
        self.end_scatter(true);
        if self.chosen_scatter().is_some() {
            return;
        }
        let chosen = self.selected();
        let spot = self.new_spot(false).at;
        let Some(document) = &mut self.document else { return };
        let mut recipe = Scatter3D::default();
        let mut at = spot;
        if let Some(index) = chosen {
            let path = path3d::Path::of(document, index);
            let first = path.as_ref().and_then(|path| path.places().next());
            let place = Vec3::from(document.world3(index).translation);
            let (low, high) = self.view3d.get_mut().as_ref().map_or((place, place), |view| view.span(document, index));
            (recipe.shape, at) = match first {
                Some(first) => (ScatterShape3D::Along, first),
                None => (ScatterShape3D::Around, ((low + high) * 0.5).with_y(low.y)),
            };
            recipe.target = pipeline::path(document, index).join("/");
        }
        let name = match recipe.target.rsplit('/').next().filter(|name| !name.is_empty()) {
            Some(target) => format!("{target} Scatter"),
            None => "Scatter".to_owned(),
        };
        let name = document.free_name(document.place_for(None), &name);
        let fields = recipe_fields(&recipe).into_iter().map(|(name, value)| format!("{name}: {value}")).collect();
        let result = document.create_with(&name, (at * 100.0).round() / 100.0, None, &[(SCATTER, fields)]);
        let under = document.place_for(None);
        let added = document.entities.iter().position(|node| node.parent == under && node.name == name);
        self.result(result);
        if let Some(index) = added {
            self.select(Some(index));
            if recipe.shape == ScatterShape3D::Area {
                self.viewport.tool = Tool::Rect;
            }
            self.follow_scatter();
            self.offer(Offers::Things);
        }
    }

    /// Has the panel of the group that is chosen, with the recipe as the text has it now.
    fn follow_scatter(&mut self) {
        let finishes = self.document.as_ref().zip(self.view3d.get_mut().as_ref()).is_some_and(|(document, view)| {
            view.scattering.as_ref().is_some_and(|open| !open.steps.is_empty() && open.seen == document.revision())
        });
        if finishes {
            return;
        }
        let chosen = self.chosen_scatter().filter(|_| !self.running);
        let (Some(document), Some(index)) = (&self.document, chosen) else {
            self.end_scatter(true);
            if let Some(view) = self.view3d.get_mut() {
                view.scattering = None;
            }
            return;
        };
        let (of, revision) = (pipeline::path(document, index), document.revision());
        let Some(view) = self.view3d.get_mut() else { return };
        if view.scattering.as_ref().is_some_and(|open| open.of == of && open.seen == revision) {
            return;
        }
        if view.scattering.as_ref().is_some_and(|open| open.of != of) {
            self.end_scatter(true);
        }
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let recipe = view.scene.id_of(index).and_then(|id| view.scene.world.get::<Scatter3D>(id)).cloned();
        let Some(recipe) = recipe else { return view.scattering = None };
        let old = view.scattering.take().filter(|old| old.of == of);
        let mut open = Scattering::new(of, recipe, document.revision());
        if let Some(old) = old {
            // The text is another one, but what somebody sees of the panel stays.
            (open.things, open.brush, open.shows_left_out, open.tracks) = (old.things, old.brush, old.shows_left_out, old.tracks);
        }
        view.scattering = Some(open);
    }

    /// Goes on with the group that is chosen, once in a frame: places its things as the panel has them now. Whether there is more to do.
    pub(super) fn tend_scatter(&mut self) -> bool {
        self.follow_scatter();
        let is_loading = self.is_loading_3d();
        let chosen = self.chosen_scatter();
        let (writes, keeps_choice) = self.document.as_ref().zip(self.view3d.get_mut().as_ref())
            .and_then(|(document, view)| view.scattering.as_ref().map(|open| (document, open)))
            .map_or((false, false), |(document, open)| {
                let step = !open.steps.is_empty();
                (step || open.is_due, step && document.at_path(&open.of) != chosen)
            });
        let other = keeps_choice.then(|| self.chosen_paths());
        if writes {
            self.remember_choice();
        }
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let Some(mut open) = view.scattering.take() else {
            let mut models = view.library.models.borrow_mut();
            models.let_go(view.library.scattered.get());
            return false;
        };
        let revision = document.revision();
        let mut placed = None;
        let step = open.steps.front().cloned().filter(|_| open.draws.is_none());
        let latest = step.map(|mut recipe| {
            recipe.placed.clone_from(&open.recipe.placed);
            std::mem::replace(&mut open.recipe, recipe)
        });
        let is_step = latest.is_some();
        let has_to = (is_step || open.is_due) && open.draws.is_none();
        if has_to || (!open.is_checked && !is_loading) {
            match Self::strew_now(document, view, &mut open) {
                Ok(true) => {
                    (open.waits, open.fault) = (false, None);
                    placed = has_to.then(|| Self::write_strewn(document, &mut open));
                    open.is_due &= is_step;
                    open.is_checked = true;
                    if has_to {
                        open.is_old = false;
                    }
                }
                Ok(false) => open.waits = true,
                Err(fault) => {
                    (open.fault, open.strewn, open.waits) = (Some(fault), None, false);
                    // The change stays in the text, so that the next one goes on with it.
                    placed = has_to.then(|| Self::write_strewn(document, &mut open));
                    open.is_due &= is_step;
                    open.is_checked = true;
                }
            }
        }
        if let Some(mut latest) = latest {
            if let Some(result) = &placed {
                open.steps.pop_front();
                if let Some(before) = open.before.take() {
                    if result.is_ok() {
                        document.finish_edit(before);
                    } else {
                        document.cancel_edit(before);
                        open.seen = 0;
                    }
                }
                latest.placed.clone_from(&open.recipe.placed);
                if let Some(undone) = view.undone_scatter.as_mut().filter(|undone| undone.of == open.of && undone.revision == revision) {
                    undone.revision = document.revision();
                }
            }
            open.recipe = latest;
        }
        let goes_on = open.waits || open.is_due || !open.steps.is_empty();
        let of = open.of.clone();
        view.scattering = Some(open);
        if let Some(result) = placed {
            let group = document.at_path(&of);
            if result.is_ok() && let Some(other) = other {
                self.has_other_text(&other);
                return goes_on;
            }
            self.result(result);
            self.choose(group.into_iter().collect());
        }
        goes_on
    }

    /// Finds the places of the recipe. `false` while models are on their way.
    fn strew_now(document: &Document, view: &mut Viewport3D, open: &mut Scattering) -> Result<bool, String> {
        let library = std::rc::Rc::clone(&view.library);
        let group = document.at_path(&open.of).ok_or("Can't find the group")?;
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let at = Vec3::from(document.world3(group).translation);
        if open.recipe.models.is_empty() {
            return Err("Add a model or prefab".into());
        }
        if open.recipe.shape == ScatterShape3D::Area && open.recipe.area.is_empty() {
            return Err("Paint an area in the viewport".into());
        }
        let shape = view.shape(document, at, &open.recipe);
        let own: HashSet<_> = {
            let placed = document.placed_by(group, &open.recipe);
            view.families(&placed)
        };
        if let Ok(shape) = &shape {
            // What was placed changes with each step, and what stands around it doesn't.
            if open.around.as_ref().is_none_or(|around| !around.covers(shape)) {
                open.around = Some(view.surroundings(document, shape, &own));
            }
            open.outline = open.around.as_ref().map_or(vec![], |around| around.outline(shape));
        } else {
            open.outline.clear();
        }
        let shape = shape?;
        let waits = open.things.ask(&library, document, &open.recipe)?;
        let named = open.things.assets();
        library.models.borrow_mut().need(library.scattered.get(), named);
        if !waits.is_empty() {
            // Those that are there already are known in the next frame.
            return Ok(false);
        }
        let around = open.around.as_ref().ok_or("Can't read the scene")?;
        let strewn = view.strew(document, &shape, &open.recipe, &open.things, around)?;
        if !open.is_due {
            let is_same = |strewn: &Strewn| document.is_as_strewn(group, &open.recipe, &strewn.answer.placed, &strewn.heights);
            open.is_old = !open.recipe.placed.is_empty() && !is_same(&strewn) && {
                // What somebody has changed among them since stands in no way of the others.
                let around = view.surroundings(document, &shape, &view.families(&[group]));
                !view.strew(document, &shape, &open.recipe, &open.things, &around).is_ok_and(|strewn| is_same(&strewn))
            };
        }
        open.strewn = Some(strewn);
        Ok(true)
    }

    fn write_strewn(document: &mut Document, open: &mut Scattering) -> Result<(), String> {
        let group = document.at_path(&open.of).ok_or("Can't find the group")?;
        if open.before.is_none() {
            open.before = Some(document.source.clone());
        }
        let (placed, heights) = open.strewn.as_ref().map_or((&[][..], &[][..]), |strewn| (&strewn.answer.placed, &strewn.heights));
        let result = document.put_strewn(group, &mut open.recipe, placed, heights);
        open.seen = document.revision();
        if result.is_ok() {
            open.written.clone_from(&open.recipe);
        }
        result
    }

    /// Finishes a panel edit separately from the next stroke or model choice.
    fn seal_scatter_panel(&mut self) {
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut())
            && std::mem::take(&mut open.is_due)
        {
            open.steps.push_back(open.recipe.clone());
            return;
        }
        self.end_scatter(true);
    }

    /// Pending placements have their own Undo and Redo until they become authored steps.
    pub(in super::super) fn steps_with_scatter(&self, document: &Document) -> [bool; 2] {
        let [undo, redo] = document.steps();
        let view = self.view3d.borrow();
        let Some(view) = view.as_ref() else { return [undo, redo] };
        let Some(open) = view.scattering.as_ref().filter(|open| open.seen == document.revision()) else { return [undo, redo] };
        let busy = open.draws.is_some() || open.is_due || open.before.is_some();
        let waiting = !open.steps.is_empty();
        let can_undo = open.draws.is_none() && (waiting || open.is_due && open.before.is_none());
        let undone = view.undone_scatter.as_ref().is_some_and(|undone| {
            undone.revision == document.revision() && undone.of == open.of && !undone.recipes.is_empty()
        });
        [undo || can_undo, !busy && (undone || !waiting && redo)]
    }

    /// Moves through deferred Scatter steps before the document's history takes over.
    pub(in super::super) fn scatter_history(&mut self, redo: bool) -> bool {
        self.follow_scatter();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut().as_mut()) else { return false };
        if view.undone_scatter.as_ref().is_some_and(|undone| undone.revision != document.revision()) {
            view.undone_scatter = None;
        }
        let Some(open) = view.scattering.as_mut().filter(|open| open.seen == document.revision()) else { return false };
        if redo {
            if open.draws.is_some() || open.is_due || open.before.is_some() {
                return true;
            }
            if open.steps.is_empty() && document.steps()[1] {
                return false;
            }
            if let Some(undone) = view.undone_scatter.as_mut().filter(|undone| undone.of == open.of)
                && let Some(mut recipe) = undone.recipes.pop()
            {
                recipe.placed.clone_from(&open.written.placed);
                open.recipe = recipe.clone();
                open.steps.push_back(recipe);
                return true;
            }
            return !open.steps.is_empty();
        }
        if open.draws.is_some() || open.is_due && open.before.is_some() && open.steps.is_empty() {
            return false;
        }
        // A panel edit that still waits came after the waiting strokes and is a step of its own.
        if std::mem::take(&mut open.is_due) {
            open.steps.push_back(open.recipe.clone());
        }
        let Some(recipe) = open.take_step() else { return false };
        let undone = view.undone_scatter.get_or_insert_with(|| Undone { of: open.of.clone(), revision: open.seen, recipes: vec![] });
        if undone.of != open.of {
            *undone = Undone { of: open.of.clone(), revision: open.seen, recipes: vec![] };
        }
        undone.recipes.push(recipe);
        true
    }

    pub(in super::super) fn follow_scatter_history(&mut self) {
        if let Some((document, undone)) = self.document.as_ref().zip(self.view3d.get_mut().as_mut().and_then(|view| view.undone_scatter.as_mut())) {
            undone.revision = document.revision();
        }
    }

    /// Ends the step that is open. The group stays chosen, and its panel stays. `false` when there was none.
    pub(in super::super) fn end_scatter(&mut self, keep: bool) -> bool {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut()) else { return false };
        if open.end_stroke(keep) && !keep {
            return true;
        }
        if !keep && open.take_step().is_some() {
            return true;
        }
        let Some(before) = open.before.take() else { return false };
        let Some(document) = self.document.as_mut().filter(|document| document.revision() == open.seen) else { return false };
        if keep {
            document.finish_edit(before);
            open.is_due = false;
        } else {
            document.cancel_edit(before);
            // It is read again with the old recipe.
            open.seen = 0;
        }
        let of = open.of.clone();
        let group = document.at_path(&of);
        self.result(Ok(()));
        // Whoever has chosen something else meanwhile keeps that.
        if !keep {
            self.choose(group.into_iter().collect());
        }
        true
    }

    pub(super) fn press_scatter(&mut self, part: Part) {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut()) else { return };
        let recipe = &mut open.recipe;
        match part {
            Part::Press(CANCEL) => {
                self.end_scatter(false);
                return;
            }
            Part::Press(APPLY) if open.before.is_some() => {
                self.end_scatter(true);
                return;
            }
            Part::Press(APPLY) => open.around = None,
            Part::Press(LEFT_OUT) => return open.shows_left_out = !open.shows_left_out,
            Part::Press(ADD) => return self.offer(Offers::Things),
            Part::Press(TARGET) => return self.offer(Offers::Targets),
            Part::Press(COLLIDERS) => return self.offer(Offers::Colliders),
            Part::Press(SEED) => recipe.seed = recipe.seed % 9999 + 1,
            Part::Pick(SHAPE, at) => {
                recipe.shape = [ScatterShape3D::Area, ScatterShape3D::Along, ScatterShape3D::Around][usize::from(at).min(2)];
                // It would be along the group itself, or around the path that it went along.
                recipe.target.clear();
                open.around = None;
                self.viewport.tool = if at == 0 { Tool::Rect } else { Tool::Move };
            }
            Part::Pick(SIDE, at) => recipe.side = SIDES[usize::from(at).min(2)].0,
            Part::Press(which) if which >= CROSSES => {
                let number = usize::from(which - CROSSES);
                if number < recipe.models.len() {
                    recipe.weights = (0..recipe.models.len()).filter(|other| *other != number).map(|other| recipe.weight(other)).collect();
                    recipe.models.remove(number);
                }
            }
            _ => return,
        }
        self.strew_again();
    }

    /// The recipe is another one, and the next frame places its things.
    fn strew_again(&mut self) {
        if let Some(view) = self.view3d.get_mut().as_mut() && let Some(open) = view.scattering.as_mut() {
            view.undone_scatter = None;
            open.is_due = true;
        }
    }

    pub(super) fn slide_scatter(&mut self, which: u8, x: f32) {
        let Some(view) = self.view3d.get_mut().as_mut() else { return };
        let Some(open) = view.scattering.as_mut() else { return };
        let Some((_, track)) = open.tracks.iter().find(|(known, _)| *known == which) else { return };
        let track = *track;
        if open.slide(which, horizon_ui::look::parts::share_at(track, x)) {
            view.undone_scatter = None;
            open.is_due = true;
        }
    }

    /// Opens a list for the panel.
    pub(super) fn offer(&mut self, offers: Offers) {
        if matches!(&self.popup, Some(Popup::Scatter(open, _)) if *open == offers) {
            (self.popup, self.edit) = (None, None);
            return;
        }
        self.start_building_catalogue(offers);
        let all = self.to_offer(offers);
        self.popup = Some(Popup::Scatter(offers, all.into()));
        self.begin_edit(Edit::File, String::new());
    }

    /// What the button of a list is that is open for the panel.
    pub(in super::super) const fn opener(offers: Offers) -> Hit {
        Hit::View3D(Chip::Tool(Part::Press(match offers {
            Offers::Things => ADD,
            Offers::Targets => TARGET,
            Offers::Colliders => COLLIDERS,
            Offers::Layers => wayside::LAYER,
            Offers::PathModels => wayside::MODEL,
            Offers::AddPathModel => wayside::ADD_MODEL,
            Offers::WayMaterials(row) => row,
            Offers::WayModels => wayside::MODEL_LIST,
            Offers::WayTubes => wayside::TUBE_LIST,
            Offers::Interiors => super::breaking::INTERIOR,
            Offers::RuinKinds => super::ruining::KINDS,
            Offers::Art => super::art::ASSET,
            Offers::ShapeMaterials => super::shape_edit::MATERIAL,
            Offers::Kit => super::kit::PALETTE,
        })))
    }

    /// The models and prefabs of the project, or what a group can go along or around.
    pub(super) fn to_offer(&self, offers: Offers) -> Vec<(String, String)> {
        if matches!(offers, Offers::Layers | Offers::PathModels | Offers::AddPathModel | Offers::WayMaterials(_) | Offers::WayModels | Offers::WayTubes) {
            return self.offers_of_way(offers);
        }
        if offers == Offers::Interiors {
            return self.offers_of_break();
        }
        if offers == Offers::RuinKinds {
            return self.offers_of_ruin_kinds();
        }
        if offers == Offers::Art { return self.art_offers(); }
        if offers == Offers::ShapeMaterials { return self.shape_material_offers(); }
        if offers == Offers::Kit { return self.kit_offers(); }
        let view = self.view3d.borrow();
        let Some(open) = view.as_ref().and_then(|view| view.scattering.as_ref()) else { return vec![] };
        let entry = |name: String| (name.clone(), name);
        match offers {
            Offers::Things => {
                let is_in = |file: &String| open.recipe.models.iter().any(|model| model.split('#').next() == Some(file));
                self.models_and_prefabs().into_iter().filter(|file| !is_in(file)).map(entry).collect()
            }
            Offers::Colliders => COLLISIONS.iter().map(|(_, name, _)| entry((*name).to_owned())).collect(),
            Offers::Layers | Offers::PathModels | Offers::AddPathModel | Offers::WayMaterials(_) | Offers::WayModels | Offers::WayTubes | Offers::Interiors | Offers::RuinKinds | Offers::Art | Offers::Kit | Offers::ShapeMaterials => vec![],
            Offers::Targets => {
                let Some(document) = &self.document else { return vec![] };
                let is_along = open.recipe.shape == ScatterShape3D::Along;
                let group = document.at_path(&open.of);
                let is_one = |index: &usize| {
                    let node = &document.entities[*index];
                    let is_below = std::iter::successors(Some(*index), |index| document.entities[*index].parent).any(|index| Some(index) == group);
                    let is_whole = node.parent.is_none_or(|parent| document.root_of_prefab() == Some(parent));
                    !is_below && if is_along { node.component(path3d::PATH).is_some() } else { is_whole }
                };
                let all = (0..document.entities.len()).filter(is_one).map(|index| pipeline::path(document, index).join("/"));
                let none = (!is_along).then(|| ("This Group".to_owned(), String::new()));
                none.into_iter().chain(all.map(entry)).collect()
            }
        }
    }

    pub(super) fn models_and_prefabs(&self) -> Vec<String> {
        let dock = self.dock();
        let can_use = |path: &&PathBuf| match Category::path(path) {
            Some(Category::Models) => !dock.is_animation(path),
            Some(Category::Prefabs) => self.document.as_ref().is_some_and(|document| document.path != **path) && is_solid(path),
            _ => false,
        };
        dock.files.iter().filter(can_use).map(|path| self.reference(path)).collect()
    }

    /// An entry of these lists was chosen.
    pub(in super::super) fn take_offer(&mut self, offers: Offers, name: &str) {
        (self.popup, self.edit) = (None, None);
        if matches!(offers, Offers::Layers | Offers::PathModels | Offers::AddPathModel | Offers::WayMaterials(_) | Offers::WayModels | Offers::WayTubes) {
            return self.take_offer_of_way(offers, name);
        }
        if offers == Offers::Interiors {
            return self.take_offer_of_break(name);
        }
        if offers == Offers::RuinKinds {
            return self.take_offer_of_ruin_kinds(name);
        }
        if offers == Offers::Things {
            self.seal_scatter_panel();
            if let Some(view) = self.view3d.get_mut().as_mut() {
                view.undone_scatter = None;
            }
        }
        if offers == Offers::Art { return self.take_art(name); }
        if offers == Offers::ShapeMaterials { return self.take_shape_material(name); }
        if offers == Offers::Kit { return self.take_kit(name); }
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut()) else { return };
        match offers {
            Offers::Things => {
                let recipe = &mut open.recipe;
                let new = self.project.as_deref().map_or_else(|| vec![name.to_owned()], |root| model_sets::apart(root, name));
                if !recipe.weights.is_empty() || new.len() > 1 && !recipe.models.is_empty() {
                    // As often as the others are on average. A file with several models counts as one of them.
                    let all: Vec<f32> = (0..recipe.models.len()).map(|number| recipe.weight(number)).collect();
                    let usual = all.iter().sum::<f32>() / all.len().max(1) as f32 / new.len() as f32;
                    let own = std::iter::repeat_n((usual * 1000.0).round() / 1000.0, new.len());
                    recipe.weights = all.into_iter().chain(own).collect();
                }
                recipe.models.extend(new);
                open.steps.push_back(recipe.clone());
                return;
            }
            Offers::Colliders => {
                let chosen = COLLISIONS.iter().find(|(_, known, _)| *known == name);
                open.recipe.collision = chosen.map_or(open.recipe.collision, |(collision, ..)| *collision);
            }
            Offers::Targets => {
                open.recipe.target = name.to_owned();
                open.around = None;
            }
            Offers::Layers | Offers::PathModels | Offers::AddPathModel | Offers::WayMaterials(_) | Offers::WayModels | Offers::WayTubes | Offers::Interiors | Offers::RuinKinds | Offers::Art | Offers::Kit | Offers::ShapeMaterials => return,
        }
        self.strew_again();
    }

    /// Begins to draw the area of the group, or to take of it.
    pub(super) fn begin_area(&mut self, point: Vec2, area: Rect, erases: bool) -> bool {
        if !self.draws_scatter() {
            return false;
        }
        self.seal_scatter_panel();
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut()) {
            open.draws = Some(AreaStroke { erases, before: open.recipe.clone(), changed: false });
        }
        self.draw_area(point, area);
        true
    }

    pub(super) fn draw_area(&mut self, point: Vec2, area: Rect) {
        self.hover = Some(point);
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let Some(at) = view.brush_place(document, point, area) else { return };
        let Some(open) = &mut view.scattering else { return };
        let (Some(erases), Some(group)) = (open.draws.as_ref().map(|stroke| stroke.erases), document.at_path(&open.of)) else { return };
        let from = Vec3::from(document.world3(group).translation);
        let place = ((Vec2::new(at.x - from.x, at.z - from.z)) * 100.0).round() / 100.0;
        if !open.draw(place, erases) {
            return;
        }
        view.undone_scatter = None;
        if let Some(stroke) = &mut open.draws {
            stroke.changed = true;
        }
        let shape = view.shape(document, from, &view.scattering.as_ref().map(|open| open.recipe.clone()).unwrap_or_default());
        let own = view.families(&[group]);
        let Ok(shape) = shape else { return };
        let around = view.scattering.as_mut().and_then(|open| open.around.take()).filter(|around| around.covers(&shape));
        let around = around.unwrap_or_else(|| view.surroundings(document, &shape, &own));
        if let Some(open) = &mut view.scattering {
            open.outline = around.outline(&shape);
            open.around = Some(around);
        }
    }

    pub(super) fn end_area(&mut self, keep: bool) -> bool {
        self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut()).is_some_and(|open| open.end_stroke(keep))
    }

    /// What is done beside the panel comes after the step that is open, so that ends. `true` for a key that is for the panel alone.
    pub(in super::super) fn scatter_before(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let pends = |view: &Viewport3D| view.scattering.as_ref().is_some_and(|open| open.before.is_some() || open.draws.is_some() || !open.steps.is_empty());
        if !self.view3d.get_mut().as_ref().is_some_and(|view| pends(view)) {
            return false;
        }
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                let hit = self.hit(p.position);
                let is_own = matches!(hit, Some(Hit::View3D(Chip::Tool(_) | Chip::Panel) | Hit::Scatter(..) | Hit::Note)) || self.popup.is_some();
                let in_view = hit.is_none() && self.view_area.get().contains(p.position);
                let draws = in_view && self.draws_scatter();
                if !is_own && !draws && !(in_view && (event.modifiers.alt || self.space)) {
                    self.end_scatter(true);
                }
                false
            }
            InputEvent::Key { key, down: true, .. } if self.popup.is_none() && self.edit.is_none() => {
                let primary = event.modifiers.primary();
                match key {
                    Key::Escape => self.scatter_history(false) || self.end_scatter(false),
                    Key::Enter | Key::KeypadEnter => self.end_scatter(true),
                    Key::Z if primary => return false,
                    Key::Delete | Key::F2 => {
                        self.end_scatter(true);
                        return false;
                    }
                    _ if primary && !matches!(key, Key::ControlLeft | Key::ControlRight) => {
                        self.end_scatter(true);
                        return false;
                    }
                    _ => return false,
                };
                ctx.consume();
                ctx.redraw();
                true
            }
            _ => false,
        }
    }

    /// `[` and `]` for the brush that draws the area.
    pub(super) fn area_key(&mut self, event: &InputEvent) -> bool {
        let InputEvent::Key { key: key @ (Key::LeftBracket | Key::RightBracket), down: true, .. } = event else { return false };
        if !self.draws_scatter() {
            return false;
        }
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.scattering.as_mut()) else { return false };
        let by = if *key == Key::RightBracket { 1.2 } else { 1.0 / 1.2 };
        open.brush = (open.brush * by).clamp(BRUSH.0, BRUSH.1);
        true
    }
}

impl Viewport3D {
    /// The place on the ground that the brush is at, not on what the group has placed.
    fn brush_place(&self, document: &Document, point: Vec2, area: Rect) -> Option<Vec3> {
        let group = document.at_path(&self.scattering.as_ref()?.of)?;
        self.place_under(point, area, &self.families(&[group]))
    }

    /// The ring of the brush at a point of the window.
    pub(super) fn area_ring(&self, document: &Document, point: Vec2, area: Rect, theme: &Theme) -> Option<Drawn> {
        const STEPS: usize = 48;
        let middle = self.brush_place(document, point, area)?;
        let open = self.scattering.as_ref()?;
        let around = |step: usize| {
            let (sin, cos) = (step as f32 / STEPS as f32 * std::f32::consts::TAU).sin_cos();
            middle + Vec3::new(cos, 0.0, sin) * open.brush
        };
        let mut places: Vec<Vec3> = (0..STEPS).map(around).collect();
        for land in self.lands() {
            places = land.below(&self.scene.world, places.into_iter());
        }
        places.iter_mut().for_each(|place| place.y += 0.05);
        let ink = if open.draws.as_ref().is_some_and(|stroke| stroke.erases) { theme.danger } else { theme.accent };
        Some(Drawn::new(Form::Line { places, is_closed: true }).lined(2.0, ink))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::script_saved_tests::Shown;
    use super::*;

    const BANK: &str = "scene 3d\n\nentity Ground {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (80, 1, 80) },\n}\n\n\
        entity Way {\n    position: (0, 0, 20),\n    Path3D path {\n        points: [(0, 0, 0), (0, 0, -40)],\n    },\n}\n";
    const STONE: &str = "prefab 3d\nentity Stone {\n    PrototypeBlock3D block {\n        size: (0.6, 0.6, 0.6),\n    },\n}\n";
    const MODEL: &str = "prefabs/stone.prefab.hor";

    /// A scene with ground and a way, and the entity with this number chosen.
    fn bank(chosen: Option<usize>) -> (tempfile::TempDir, Shown) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("prefabs")).unwrap();
        std::fs::write(folder.path().join(MODEL), STONE).unwrap();
        let mut shown = Shown::new(BANK);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(chosen.into_iter().collect());
        shown.view_mut().begin_scatter();
        shown.frame();
        (folder, shown)
    }

    fn take(shown: &mut Shown) {
        shown.view_mut().take_offer(Offers::Things, MODEL);
        shown.frame();
        shown.frame();
    }

    fn stones(shown: &Shown) -> Vec<Vec3> {
        let document = shown.view().document.as_ref().unwrap();
        let group = document.entities.iter().position(|node| node.component(SCATTER).is_some()).expect("a group");
        document.children_of(group).map(|index| document.world3(index).translation.into()).collect()
    }

    fn open<T>(shown: &Shown, says: impl Fn(&Scattering) -> T) -> T {
        says(shown.view().view3d.borrow().as_ref().unwrap().scattering.as_ref().expect("its panel is open"))
    }

    fn press(shown: &mut Shown, part: Part) {
        let area = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(part)));
        shown.click(area.center());
        shown.frame();
    }

    #[test]
    fn stones_go_along_a_way_and_the_seed_is_its_own_step() {
        let (_folder, mut shown) = bank(Some(1));
        let empty = shown.source();
        assert!(empty.contains("Way Scatter"), "{empty}");
        assert!(matches!(shown.view().popup, Some(Popup::Scatter(Offers::Things, _))));
        take(&mut shown);
        let modeled = shown.source();
        let there = stones(&shown);
        assert!(there.len() > 10, "{:?}\n{}", open(&shown, |open| open.fault.clone()), shown.source());
        for at in &there {
            assert!((2.0..8.0).contains(&at.x.abs()) && at.y.abs() < 0.5, "{at}");
        }
        press(&mut shown, Part::Press(SEED));
        assert_ne!(stones(&shown), there, "another seed has other places");
        press(&mut shown, Part::Press(APPLY));
        assert!(open(&shown, |open| open.before.is_none() && !open.is_old));
        let document = shown.view_mut().document.as_mut().unwrap();
        document.undo();
        assert_eq!(document.source, modeled, "the seed is one step");
        document.undo();
        assert_eq!(document.source, empty, "the model is another step");
    }

    #[test]
    fn a_file_with_several_plants_adds_each_of_them() {
        let (folder, mut shown) = bank(Some(1));
        std::fs::create_dir(folder.path().join("models")).unwrap();
        std::fs::write(folder.path().join("models/reed.gltf"), model_sets::tests::row(&[0.0, 1.5])).unwrap();
        take(&mut shown);
        shown.view_mut().take_offer(Offers::Things, "models/reed.gltf");
        let recipe = open(&shown, |open| open.recipe.clone());
        assert_eq!(recipe.models, [MODEL, "models/reed.gltf#Reed1", "models/reed.gltf#Reed2"]);
        assert_eq!(recipe.weights, [1.0, 0.5, 0.5]);
    }

    /// The menu closes itself and not the list of what it has made.
    #[test]
    fn a_new_group_from_the_menu_asks_for_its_models() {
        let (_folder, mut shown) = bank(Some(1));
        shown.view_mut().end_scatter(true);
        shown.view_mut().select(None);
        shown.view_mut().toggle_create();
        shown.type_in("scatter");
        let entry = shown.area(|hit| *hit == Hit::Create(Some(SCATTER.into())));
        shown.click(entry.center());
        let view = shown.view();
        let Some(Popup::Scatter(Offers::Things, _)) = &view.popup else { panic!("the list is open") };
        assert!(view.edit.is_some());

        // Enter takes the first entry and does the same.
        shown.view_mut().end_scatter(true);
        shown.view_mut().select(None);
        shown.view_mut().toggle_create();
        shown.type_in("scatter");
        shown.view_mut().take_typed();
        let view = shown.view();
        assert!(matches!(&view.popup, Some(Popup::Scatter(Offers::Things, _))) && view.edit.is_some());
    }

    #[test]
    fn the_distance_goes_to_both_sides_of_an_edge() {
        for metres in [-5.0, -2.5, 0.0, 0.3, 5.0, 50.0] {
            let there = away_at(true, share_away(true, metres));
            assert!((there - metres).abs() <= 0.05, "{metres} became {there}");
        }
        assert_eq!((away_at(true, 0.0), away_at(true, 0.25), away_at(false, 0.0)), (-5.0, 0.0, 0.0));
        let recipe = Scatter3D { shape: ScatterShape3D::Around, target: "Lake".into(), ..Scatter3D::default() };
        let mut open = Scattering::new(vec![], recipe, 0);
        let has_depth = |open: &Scattering| open.lines().iter().any(|line| matches!(line, Line::Slide(WATER, ..)));
        assert!(!has_depth(&open) && open.slide(NEAR, 0.1) && has_depth(&open));
        assert!(open.recipe.min_distance < 0.0 && open.recipe.max_water_depth == 0.5);
    }

    #[test]
    fn a_road_stays_free_without_being_named() {
        let (_folder, mut shown) = bank(None);
        shown.view_mut().end_scatter(true);
        shown.view_mut().choose(vec![1]);
        shown.view_mut().document.as_mut().unwrap().bring_component(1, "Road3D", &[], true).unwrap();
        shown.frame();
        shown.view_mut().choose(vec![2]);
        shown.frame();
        take(&mut shown);
        let area = shown.view().view_area.get();
        shown.view_mut().begin_area(area.center(), area, false);
        shown.view_mut().end_area(true);
        shown.frame();
        shown.frame();
        let there = stones(&shown);
        assert!(!there.is_empty(), "{:?}", open(&shown, |open| open.fault.clone()));
        let is_on = |at: &Vec3| at.x.abs() < 2.0 && (-20.0..20.0).contains(&at.z);
        assert!(!there.iter().any(is_on), "{there:?}");
    }

    #[test]
    fn escape_takes_it_back_and_what_somebody_moved_stays() {
        let (_folder, mut shown) = bank(Some(1));
        take(&mut shown);
        let modeled = shown.source();
        press(&mut shown, Part::Press(SEED));
        assert_ne!(shown.source(), modeled);
        shown.send(InputEvent::key(Key::Escape, true));
        assert_eq!(shown.source(), modeled);

        shown.frame();
        shown.view_mut().end_scatter(true);
        let first = {
            let document = shown.view_mut().document.as_mut().unwrap();
            let group = document.entities.iter().position(|node| node.component(SCATTER).is_some()).unwrap();
            let first = document.children_of(group).next().unwrap();
            let mut place = document.entities[first].place(&document.source);
            place.position.y += 3.0;
            document.set_places(&[(first, place)], true).unwrap();
            document.entities[first].name.clone()
        };
        shown.frame();
        press(&mut shown, Part::Press(APPLY));
        shown.frame();
        let document = shown.view().document.as_ref().unwrap();
        let kept = document.entities.iter().position(|node| node.name == first).expect("it is still there");
        assert!(document.world3(kept).translation.y > 2.5, "{}", document.source);
    }

    #[test]
    fn an_area_is_painted_and_more_of_it_has_more_stones() {
        let (_folder, mut shown) = bank(None);
        assert!(shown.view().viewport.tool == Tool::Rect && open(&shown, |open| open.recipe.shape == ScatterShape3D::Area));
        take(&mut shown);
        assert!(open(&shown, |open| open.fault.as_deref() == Some("Paint an area in the viewport")));
        let area = shown.view().view_area.get();
        let mut paint = |by: Vec2| {
            shown.view_mut().begin_area(area.center() + by, area, false);
            shown.view_mut().end_area(true);
            shown.frame();
            shown.frame();
            (open(&shown, |open| open.recipe.count), stones(&shown).len())
        };
        let few = paint(Vec2::ZERO);
        let more = paint(Vec2::new(200.0, 40.0));
        assert!(few.1 > 0 && more.0 > few.0 && more.1 > few.1, "{few:?} {more:?}");
    }

    #[test]
    fn model_paint_and_erase_each_undo_and_redo_while_the_panel_is_open() {
        let (_folder, mut shown) = bank(None);
        let empty = shown.source();
        take(&mut shown);
        let model = shown.source();
        assert_ne!(empty, model);
        assert!(stones(&shown).is_empty());
        let area = shown.view().view_area.get();
        let center = area.center();
        let away = center + Vec2::new(200.0, 40.0);
        let stroke = |shown: &mut Shown, from, to, erase| {
            assert!(shown.view_mut().begin_area(from, area, erase));
            shown.view_mut().draw_area(to, area);
            assert!(shown.view_mut().end_area(true));
            shown.frame();
            shown.frame();
            shown.source()
        };
        let first = stroke(&mut shown, center, center + Vec2::new(20.0, 0.0), false);
        let first_count = stones(&shown).len();
        assert!(first_count > 0);
        let second = stroke(&mut shown, away, away + Vec2::new(20.0, 0.0), false);
        let second_count = stones(&shown).len();
        assert!(second_count > first_count);
        let erased = stroke(&mut shown, center, center + Vec2::new(20.0, 0.0), true);
        assert!(stones(&shown).len() < second_count);
        for expected in [&second, &first, &model, &empty] {
            shown.view_mut().history(false);
            shown.frame();
            assert_eq!(shown.source(), *expected);
            assert!(open(&shown, |open| open.draws.is_none()), "the erase brush is released");
        }
        for expected in [&model, &first, &second, &erased] {
            shown.view_mut().history(true);
            shown.frame();
            assert_eq!(shown.source(), *expected);
        }
    }

    fn prepare_waiting_stroke(shown: &mut Shown, by: Vec2) {
        let area = shown.view().view_area.get();
        assert!(shown.view_mut().begin_area(area.center() + by, area, false));
        assert!(shown.view_mut().end_area(true));
    }

    #[test]
    fn a_waiting_stroke_can_be_undone_and_redone() {
        for count in [1, 2] {
            let (_folder, mut shown) = bank(None);
            take(&mut shown);
            let model = shown.source();
            prepare_waiting_stroke(&mut shown, Vec2::ZERO);
            let first = open(&shown, |open| open.recipe.area.clone());
            if count == 2 {
                prepare_waiting_stroke(&mut shown, Vec2::new(200.0, 40.0));
            }
            let all = open(&shown, |open| open.recipe.area.clone());
            assert_eq!(open(&shown, |open| open.steps.len()), count);
            assert_eq!(shown.source(), model, "placement has not run yet");
            assert!(shown.view().steps().unwrap()[0]);
            assert!(!shown.view().steps().unwrap()[1]);

            shown.view_mut().history(true);
            assert_eq!(open(&shown, |open| open.steps.len()), count, "Redo alone leaves waiting strokes in place");
            shown.view_mut().history(false);
            assert_eq!(open(&shown, |open| open.steps.len()), count - 1);
            assert!(shown.view().steps().unwrap()[1], "Redo is enabled in the menu while the stroke waits");
            if count == 1 {
                shown.frame();
                assert_eq!(shown.source(), model);
            }
            shown.view_mut().history(true);
            assert!(!shown.view().steps().unwrap()[1]);
            assert_eq!(open(&shown, |open| open.recipe.area.clone()), all);
            assert_eq!(open(&shown, |open| open.steps.len()), count);

            shown.frame();
            shown.frame();
            assert!(!stones(&shown).is_empty());
            shown.view_mut().history(false);
            shown.frame();
            if count == 2 {
                assert_eq!(open(&shown, |open| open.recipe.area.clone()), first);
                shown.view_mut().history(false);
                shown.frame();
            }
            assert_eq!(shown.source(), model);
        }
    }

    #[test]
    fn a_waiting_count_change_keeps_its_own_step_before_painting() {
        let (_folder, mut shown) = bank(None);
        take(&mut shown);
        let model = shown.source();
        let count = {
            let view = shown.view_mut().view3d.get_mut().as_mut().unwrap();
            let open = view.scattering.as_mut().unwrap();
            assert!(open.slide(AMOUNT, 0.15));
            open.recipe.count
        };
        shown.view_mut().strew_again();
        prepare_waiting_stroke(&mut shown, Vec2::ZERO);
        assert_eq!(open(&shown, |open| open.steps.len()), 2, "the count and the stroke wait separately");
        shown.frame();
        shown.frame();
        assert!(open(&shown, |open| open.before.is_none() && open.steps.is_empty()));

        shown.view_mut().history(false);
        shown.frame();
        assert!(open(&shown, |open| open.recipe.area.is_empty() && open.recipe.count == count));
        shown.view_mut().history(false);
        shown.frame();
        assert_eq!(shown.source(), model);
    }

    #[test]
    fn a_waiting_count_change_after_a_stroke_is_undone_alone() {
        let (_folder, mut shown) = bank(None);
        take(&mut shown);
        prepare_waiting_stroke(&mut shown, Vec2::ZERO);
        let now = |shown: &Shown| open(shown, |open| (open.recipe.area.clone(), open.recipe.count, open.steps.len(), open.is_due));
        let stroke = now(&shown);
        let count = {
            let view = shown.view_mut().view3d.get_mut().as_mut().unwrap();
            let open = view.scattering.as_mut().unwrap();
            assert!(open.slide(AMOUNT, 0.15));
            open.recipe.count
        };
        shown.view_mut().strew_again();

        shown.view_mut().history(false);
        assert_eq!(now(&shown), stroke, "only the count is taken back");
        shown.view_mut().history(true);
        assert_eq!(now(&shown), (stroke.0, count, 2, false));
    }

    #[test]
    fn the_recipe_can_go_and_leaves_what_it_has_placed() {
        let (_folder, mut shown) = bank(Some(1));
        take(&mut shown);
        shown.view_mut().end_scatter(true);
        let many = shown.view().document.as_ref().unwrap().entities.len();
        shown.frame();
        let unpack = shown.area(|hit| *hit == Hit::RemoveComponent(0));
        shown.click(unpack.center());
        let document = shown.view().document.as_ref().unwrap();
        assert!(!document.source.contains(SCATTER) && document.entities.len() == many, "{}", document.source);
    }
}
