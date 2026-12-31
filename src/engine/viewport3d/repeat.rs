//! Copies in a row, around a point or at the other side of a mirror. The viewport shows them while the sliders of the panel move, and
//! all of them become one step of undo when the panel closes.

use std::collections::HashSet;

use glam::{Affine3A, Vec3};
use horizon::scatter::{Repeat, mirrored};
use horizon_ui::EventCtx;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};

use super::super::document::Place3;
use super::super::{EngineWorkspaceView, Hit, pipeline, selection};
use super::ground::On;
use super::tool_panel::{Line, Part, grown, share_of, stepped};
use super::{Chip, Span, join};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Line,
    Ring,
    Mirror,
}

const WAYS: [(Way, &str); 3] = [(Way::Line, "Line"), (Way::Ring, "Circle"), (Way::Mirror, "Mirror")];
const AROUND: [Vec3; 6] = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z, Vec3::Y, Vec3::NEG_Y];
const NAMES: [&str; 6] = ["X", "-X", "Z", "-Z", "Y", "-Y"];
/// A center lies beside what goes around it.
const FLAT_NAMES: [&str; 4] = ["X", "-X", "Z", "-Z"];
/// Metres.
const GAP: (f32, f32) = (0.1, 100.0);
const RADIUS: (f32, f32) = (0.5, 100.0);
const MOST: usize = 100;

const WAY: u8 = 0;
const COUNT: u8 = 1;
const DISTANCE: u8 = 2;
const DIRECTION: u8 = 3;
const SWEEP: u8 = 4;
const CENTER: u8 = 5;
const GROUND: u8 = 6;
const CANCEL: u8 = 7;
const APPLY: u8 = 8;

pub(super) struct Copies {
    /// The text without the copies, and the revision of the one with them. Another one is a change by somebody else.
    before: String,
    shown: u64,
    /// What is copied, by the names that lead there, and the last one chosen, around which the others can go.
    of: Vec<Vec<String>>,
    span: Span,
    last: Option<Vec3>,
    way: Way,
    count: usize,
    gap: f32,
    radius: f32,
    /// How far the mirror is from the middle of what is chosen.
    away: f32,
    /// In degrees.
    sweep: f32,
    direction: usize,
    around_last: bool,
    on_ground: bool,
    /// Whether there is ground to follow.
    has_ground: bool,
    pub tracks: super::tool_panel::Tracks,
}

impl Copies {
    fn middle(&self) -> Vec3 {
        (self.span.0 + self.span.1) * 0.5
    }

    /// How far what is chosen reaches along the direction.
    fn deep(&self) -> f32 {
        (self.span.1 - self.span.0).dot(AROUND[self.direction].abs())
    }

    fn goes_around_last(&self) -> bool {
        self.way == Way::Ring && self.around_last && self.last.is_some()
    }

    /// How each copy is moved from what it is a copy of.
    fn by(&self) -> Vec<Affine3A> {
        let ahead = AROUND[self.direction];
        match self.way {
            Way::Line => Repeat::Line { step: ahead * self.gap }.copies(self.count),
            Way::Ring => {
                let beside = self.middle() + ahead * self.radius;
                let center = self.last.filter(|_| self.around_last).unwrap_or(beside);
                Repeat::Ring { center, axis: Vec3::Y, sweep: self.sweep.to_radians() }.copies(self.count)
            }
            Way::Mirror => vec![mirrored(self.middle() + ahead * self.away, ahead)],
        }
    }

    pub fn lines(&self) -> Vec<Line> {
        let mut lines = vec![Line::Title("Array")];
        let way = WAYS.iter().position(|(way, _)| *way == self.way).unwrap_or(0);
        const WAY_NAMES: [&str; 3] = [WAYS[0].1, WAYS[1].1, WAYS[2].1];
        lines.push(Line::Pick(WAY, &WAY_NAMES, way, "Copies in a line, around a center, or one mirrored copy"));
        if self.way != Way::Mirror {
            let share = (self.count - 2) as f32 / (MOST - 2) as f32;
            lines.push(Line::Slide(COUNT, format!("Count  {}", self.count), share.sqrt(), "Number of objects including the original"));
        }
        match self.way {
            Way::Line => {
                let said = format!("Distance  {} m", tidy(self.gap));
                lines.push(Line::Slide(DISTANCE, said, share_of(GAP, self.gap), "Distance from one object to the next"));
            }
            Way::Ring => {
                if self.last.is_some() {
                    let hint = "The center: at a distance, or the object selected last";
                    lines.push(Line::Pick(CENTER, &["Radius", "Last Selected"], usize::from(self.around_last), hint));
                }
                if !self.goes_around_last() {
                    let said = format!("Radius  {} m", tidy(self.radius));
                    lines.push(Line::Slide(DISTANCE, said, share_of(RADIUS, self.radius), "Distance to the center"));
                }
                lines.push(Line::Slide(SWEEP, format!("Angle  {:.0}\u{b0}", self.sweep), self.sweep / 360.0, "Angle that the copies cover"));
            }
            Way::Mirror => {
                let said = format!("Distance  {} m", tidy(self.away));
                lines.push(Line::Slide(DISTANCE, said, self.away / (self.away + 10.0), "Distance to the mirror plane"));
            }
        }
        if self.way == Way::Ring {
            if !self.goes_around_last() {
                lines.push(Line::Pick(DIRECTION, &FLAT_NAMES, self.direction.min(3), "Direction to the center"));
            }
        } else {
            lines.push(Line::Pick(DIRECTION, &NAMES, self.direction, "Direction of the copies"));
        }
        if self.has_ground {
            lines.push(Line::Switch(GROUND, "Follow Ground", self.on_ground, "Keeps the height of the original above the ground"));
        }
        lines.push(Line::Buttons(vec![
            (CANCEL, "Cancel".into(), "Removes the copies (Esc)"),
            (APPLY, "Apply".into(), "Keeps the copies as one step (Enter)"),
        ]));
        lines
    }

    /// Moves a slider, from 0 to 1.
    fn slide(&mut self, which: u8, share: f32) {
        match which {
            COUNT => self.count = 2 + (share * share * (MOST - 2) as f32).round() as usize,
            SWEEP => self.sweep = ((share * 24.0).round() * 15.0).max(15.0),
            DISTANCE => match self.way {
                Way::Line => self.gap = stepped(grown(GAP, share)).max(GAP.0),
                Way::Ring => self.radius = stepped(grown(RADIUS, share)).max(RADIUS.0),
                Way::Mirror => self.away = stepped((10.0 * share / (1.0 - share.min(0.95))).min(100.0)),
            },
            _ => {}
        }
    }

    /// Something other than a slider. A new direction or way begins where the copies touch.
    fn press(&mut self, part: Part) {
        match part {
            Part::Pick(WAY, at) => {
                self.way = WAYS[usize::from(at).min(2)].0;
                self.direction = if self.way == Way::Ring { self.direction.min(3) } else { self.direction };
                self.touch();
            }
            Part::Pick(DIRECTION, at) => {
                let was = self.deep();
                self.direction = usize::from(at).min(AROUND.len() - 1);
                if (self.deep() - was).abs() > 1e-3 {
                    self.touch();
                }
            }
            Part::Pick(CENTER, at) => self.around_last = at == 1,
            Part::Press(GROUND) => self.on_ground = !self.on_ground,
            _ => {}
        }
    }

    fn touch(&mut self) {
        let deep = self.deep();
        self.gap = stepped((deep * 20.0).ceil() / 20.0).max(0.25);
        self.away = stepped(deep * 0.5);
    }
}

fn tidy(metres: f32) -> f32 {
    (metres * 100.0).round() / 100.0
}

impl EngineWorkspaceView {
    /// Opens the panel for copies of what is chosen, and shows the first ones.
    pub(in super::super) fn begin_array(&mut self) {
        self.end_ruin(true);
        self.end_array(true);
        self.end_scatter(true);
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let goes = selection::tops(document, &chosen);
        let Some(span) = join(goes.iter().map(|index| view.span(document, *index))) else { return };
        let last = chosen.last().filter(|last| goes.len() > 1 && goes.contains(last));
        let last = last.map(|last| Vec3::from(document.world3(*last).translation));
        let families = view.families(&goes);
        let has_ground = view.ground_below((span.0 + span.1) * 0.5, &families).is_some_and(|(_, on)| on == On::Terrain);
        let mut copies = Copies {
            before: document.source.clone(),
            shown: document.revision(),
            of: goes.iter().map(|index| pipeline::path(document, *index)).collect(),
            span,
            last,
            way: Way::Line,
            count: 5,
            gap: 1.0,
            radius: stepped(((span.1 - span.0).max_element() * 2.0).max(3.0)),
            away: 1.0,
            sweep: 360.0,
            direction: 0,
            around_last: last.is_some(),
            on_ground: has_ground,
            has_ground,
            tracks: vec![],
        };
        copies.touch();
        view.copies = Some(copies);
        self.show_array();
    }

    /// Writes the copies as the panel has them now, in place of those before.
    fn show_array(&mut self) {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        let Some(mut copies) = view.copies.take() else { return };
        if copies.shown != document.revision() {
            return;
        }
        document.cancel_edit(copies.before.clone());
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let center = copies.of.last().filter(|_| copies.goes_around_last() && copies.of.len() > 1).cloned();
        let goes: Vec<usize> = copies.of.iter().filter(|path| Some(*path) != center.as_ref()).filter_map(|path| document.at_path(path)).collect();
        let without: HashSet<_> = view.families(&goes);
        let by = copies.by();
        let follows = copies.on_ground && copies.has_ground;
        let places = goes.iter().map(|index| {
            let world = document.world3(*index);
            let from = Vec3::from(world.translation);
            let above = view.ground_below(from, &without).filter(|_| follows).map(|(ground, _)| ground);
            let place = |by: &Affine3A| {
                let at = by.transform_point3(from);
                let lift = above.and_then(|above| Some(view.ground_near(at.with_y(above), &without)? - above - (at.y - from.y)));
                Affine3A::from_translation(Vec3::Y * lift.unwrap_or(0.0)) * *by * world
            };
            (*index, by.iter().map(place).collect())
        });
        let places: Vec<(usize, Vec<Affine3A>)> = places.collect();
        let made = document.copy_to(places);
        copies.shown = document.revision();
        let chosen: Vec<usize> = copies.of.iter().filter_map(|path| document.at_path(path)).collect();
        view.copies = Some(copies);
        self.result(made.map(|_| ()));
        self.choose(chosen);
    }

    /// Closes the panel. The copies stay as one step of undo, or go.
    pub(in super::super) fn end_array(&mut self, keep: bool) -> bool {
        let Some(copies) = self.view3d.get_mut().as_mut().and_then(|view| view.copies.take()) else { return false };
        let Some(document) = &mut self.document else { return true };
        if copies.shown != document.revision() {
            return true;
        }
        if keep {
            document.finish_edit(copies.before);
        } else {
            document.cancel_edit(copies.before);
        }
        let chosen: Vec<usize> = copies.of.iter().filter_map(|path| document.at_path(path)).collect();
        self.result(Ok(()));
        self.choose(chosen);
        true
    }

    pub(super) fn press_tool(&mut self, part: Part) {
        let Some(view) = self.view3d.get_mut() else { return };
        match part {
            Part::Fold => view.tool_stands.is_folded = !view.tool_stands.is_folded,
            Part::Grip => {}
            part if view.growing.is_some() => self.press_growth(part),
            part if view.copies.is_none() && view.scattering.is_some() => self.press_scatter(part),
            part if view.copies.is_none() && view.ruining.is_some() => self.press_ruin(part),
            part if view.copies.is_none() && view.breaking.is_some() => self.press_break(part),
            part if view.copies.is_none() && view.kit.is_some() => self.press_kit(part),
            part if view.copies.is_none() && view.art.is_some() => self.press_art(part),
            part if view.copies.is_none() && view.shape_target.is_some() => self.press_shape(part),
            part if view.copies.is_none() && view.plan.is_some() => self.press_plan(part),
            part if view.copies.is_none() => self.press_way(part),
            Part::Press(CANCEL) => _ = self.end_array(false),
            Part::Press(APPLY) => _ = self.end_array(true),
            Part::Slide(_) => {}
            part => {
                if let Some(copies) = self.view3d.get_mut().as_mut().and_then(|view| view.copies.as_mut()) {
                    copies.press(part);
                }
                self.show_array();
            }
        }
    }

    pub(super) fn slide_tool(&mut self, which: u8, x: f32) {
        let Some(view) = self.view3d.get_mut() else { return };
        if view.growing.is_some() {
            return self.slide_growth(which, x);
        }
        if view.copies.is_none() && view.scattering.is_none() && view.ruining.is_some() {
            return self.slide_ruin(which, x);
        }
        if view.copies.is_none() && view.scattering.is_none() && view.breaking.is_some() {
            return self.slide_break(which, x);
        }
        if view.copies.is_none() && view.scattering.is_none() && view.shape_edit.is_some() {
            return self.slide_shape(which, x);
        }
        if view.copies.is_none() && view.scattering.is_none() && view.plan.is_some() {
            return self.slide_plan(which, x);
        }
        let is_way = view.copies.is_none() && view.scattering.is_none();
        let Some(copies) = &mut view.copies else {
            return if is_way { self.slide_way(which, x) } else { self.slide_scatter(which, x) };
        };
        let Some((_, track)) = copies.tracks.iter().find(|(known, _)| *known == which) else { return };
        let was = (copies.count, copies.gap, copies.radius, copies.away, copies.sweep);
        copies.slide(which, horizon_ui::look::parts::share_at(*track, x));
        if was != (copies.count, copies.gap, copies.radius, copies.away, copies.sweep) {
            self.show_array();
        }
    }

    /// Whatever somebody does beside the panel is about the scene with the copies, so they stay. `true` for a key that is for the
    /// panel alone.
    pub(in super::super) fn array_before(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        if self.view3d.get_mut().as_ref().is_none_or(|view| view.copies.is_none()) {
            return false;
        }
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                let is_own = matches!(self.hit(p.position), Some(Hit::View3D(Chip::Tool(_) | Chip::Panel)));
                if !is_own && !event.modifiers.alt && !self.space {
                    self.end_array(true);
                }
                return false;
            }
            InputEvent::Key { key, down: true, .. } => {
                let primary = event.modifiers.primary();
                match key {
                    Key::Escape => self.end_array(false),
                    Key::Z if primary => self.end_array(false),
                    Key::Enter | Key::KeypadEnter => self.end_array(true),
                    Key::Delete | Key::F2 => {
                        self.end_array(true);
                        return false;
                    }
                    _ if primary => {
                        self.end_array(true);
                        return false;
                    }
                    _ => return false,
                };
            }
            _ => return false,
        }
        ctx.consume();
        ctx.redraw();
        true
    }

    /// Turns what is chosen into its mirror image, where it stands.
    pub(super) fn mirror_chosen(&mut self, axis: usize) {
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let goes = selection::tops(document, &chosen);
        let Some((low, high)) = join(goes.iter().map(|index| view.span(document, *index))) else { return };
        let by = mirrored((low + high) * 0.5, super::super::gizmos3d::unit(axis));
        let place = |index: &usize| {
            let parent = document.entities[*index].parent.map_or(Affine3A::IDENTITY, |parent| document.world3(parent));
            let is_flat = parent.matrix3.determinant().abs() < 1e-9;
            (!is_flat).then(|| (*index, Place3::of(parent.inverse() * by * document.world3(*index))))
        };
        let places: Vec<_> = goes.iter().filter_map(place).collect();
        let result = document.set_places(&places, true);
        self.result(result);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::script_saved_tests::Shown;
    use super::*;

    const POST: &str = "scene 3d\n\nentity Post {\n    position: (0, 1, 0),\n    PrototypeBlock3D block { size: (0.5, 2, 0.5) },\n}\n\n\
        entity Tree {\n    position: (4, 1, 0),\n    PrototypeBlock3D block { size: (1, 2, 1) },\n}\n";

    fn open(chosen: &[usize]) -> Shown {
        let mut shown = Shown::new(POST);
        shown.look();
        shown.view_mut().choose(chosen.to_vec());
        shown.view_mut().begin_array();
        shown.frame();
        shown
    }

    fn places(shown: &Shown) -> Vec<Vec3> {
        let document = shown.view().document.as_ref().unwrap();
        (0..document.entities.len()).map(|index| document.world3(index).translation.into()).collect()
    }

    fn press(shown: &mut Shown, part: Part) {
        let area = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(part)));
        shown.click(area.center());
        shown.frame();
    }

    #[test]
    fn a_row_is_seen_at_once_and_is_one_step() {
        let mut shown = open(&[0]);
        assert_eq!(places(&shown).len(), 6, "{}", shown.source());
        assert_eq!(places(&shown)[2..], [0.5, 1.0, 1.5, 2.0].map(|x| Vec3::new(x, 1.0, 0.0)));
        // Along the other side, and more of them.
        press(&mut shown, Part::Pick(DIRECTION, 3));
        assert_eq!(places(&shown)[5], Vec3::new(0.0, 1.0, -2.0));
        let track = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(Part::Slide(COUNT))));
        shown.click(glam::Vec2::new(track.right() - 1.0, track.center().y));
        assert!(places(&shown).len() > 90, "{}", places(&shown).len());
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.view().view3d.borrow().as_ref().unwrap().copies.is_none());
        let document = shown.view_mut().document.as_mut().unwrap();
        document.undo();
        assert_eq!(document.source, POST);
        assert_eq!(document.steps(), [false, true]);
    }

    #[test]
    fn a_circle_goes_around_the_last_one_and_escape_takes_it_back() {
        let mut shown = open(&[0, 1]);
        press(&mut shown, Part::Pick(WAY, 1));
        let around: Vec<_> = places(&shown)[2..].to_vec();
        assert_eq!(around.len(), 4, "{}", shown.source());
        for at in around {
            assert!((at.distance(Vec3::new(4.0, 1.0, 0.0)) - 4.0).abs() < 1e-3, "{at}");
        }
        press(&mut shown, Part::Pick(CENTER, 0));
        assert_eq!(places(&shown).len(), 10, "both go around something beside them");
        shown.send(InputEvent::key(Key::Escape, true));
        assert_eq!(shown.source(), POST);
        assert_eq!(shown.view().document.as_ref().unwrap().steps(), [false, false]);
    }

    #[test]
    fn a_mirror_makes_one_copy_or_turns_what_is_there() {
        let mut shown = open(&[1]);
        press(&mut shown, Part::Pick(WAY, 2));
        assert_eq!(places(&shown)[2..], [Vec3::new(5.0, 1.0, 0.0)]);
        // What is done beside the panel is done with the copy.
        shown.view_mut().end_array(true);
        shown.view_mut().choose(vec![0, 1]);
        shown.view_mut().mirror_chosen(0);
        let there = places(&shown);
        assert!(there[0].x > there[1].x, "{there:?}");
        shown.view_mut().mirror_chosen(0);
        assert!(places(&shown)[0].distance(Vec3::Y) < 1e-3, "{}", shown.source());
    }
}
