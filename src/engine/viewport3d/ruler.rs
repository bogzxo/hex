//! Distances measured between picked points in the viewport. The scene is never edited.

use std::collections::VecDeque;

use glam::{Vec2, Vec3};
use horizon::render3d::{DebugGeometry3D, PickAnswer, PickTicket};
use horizon_core::{Color, Rect};
use horizon_ui::overlay::{Form, Plate, PlateCorner, SceneLabel, Shape, plane_meets, secondary_ink};
use horizon_ui::Theme;

use super::{OverScene, Viewport3D, ground, tool_lines};

#[derive(Default)]
pub(super) struct Ruler {
    pub(super) active: bool,
    points: Vec<Vec3>,
    waiting: VecDeque<(PickTicket, Option<Vec3>, bool)>,
}

fn measurements(from: Vec3, to: Vec3) -> (f32, f32, f32) {
    let along = to - from;
    let rise = along.y;
    let across = Vec2::new(along.x, along.z).length();
    (along.length(), rise, rise.atan2(across).to_degrees())
}

impl Ruler {
    fn add(&mut self, point: Vec3, extends: bool) {
        if !extends && self.points.len() >= 2 {
            self.points.clear();
        }
        self.points.push(point);
    }

    pub(super) fn clear(&mut self) -> bool {
        let had_points = !self.points.is_empty() || !self.waiting.is_empty();
        self.points.clear();
        self.waiting.clear();
        had_points
    }

    pub(super) fn draw(&self, over: &mut OverScene, theme: &Theme) {
        if !self.active {
            return;
        }
        let ink = theme.warning();
        for &at in &self.points {
            over.shapes.push(Shape::new(Form::Dot { at, size: 5.0 }).filled(ink));
        }
        if let [.., from, to] = self.points.as_slice() {
            labels(&mut over.labels, *from, *to);
        }
        let mut plate = Plate::new(PlateCorner::BottomLeft).line("Ruler: click two points. Shift adds a segment. Escape clears.");
        if self.points.len() > 2 {
            let total: f32 = self.points.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
            plate = plate.line(format!("Total {total:.2} m"));
        }
        over.plates.push(plate);
    }

    pub(super) fn lines(&self, drawing: &mut DebugGeometry3D, color: Color) {
        if self.active && let [.., from, to] = self.points.as_slice() {
            tool_lines::path(drawing, self.points.iter().copied(), 2.0, color);
            let foot = Vec3::new(to.x, from.y, to.z);
            if (from.y - to.y).abs() >= 0.01 {
                tool_lines::path(drawing, [*from, foot, *to], 1.0, secondary_ink(color));
            }
        }
    }
}

fn labels(into: &mut Vec<SceneLabel>, from: Vec3, to: Vec3) {
    let (distance, rise, angle) = measurements(from, to);
    let mut label = |at, offset, text| into.push(SceneLabel { at, offset, text });
    label(from.lerp(to, 0.5), Vec2::new(0.0, -18.0), format!("{distance:.2} m"));
    if rise.abs() >= 0.01 {
        let foot = Vec3::new(to.x, from.y, to.z);
        label(foot.lerp(to, 0.5), Vec2::new(34.0, 0.0), format!("{rise:+.2} m"));
        label(from.lerp(foot, 0.5), Vec2::new(0.0, 18.0), format!("{angle:.1}°"));
    }
}

impl Viewport3D {
    pub(super) fn ask_ruler(&mut self, at: Vec2, area: Rect, extends: bool) -> bool {
        if !self.ruler.active {
            return false;
        }
        let ray = self.stage.ray(at, area);
        let ground = plane_meets(ray, Vec3::ZERO, Vec3::Y).filter(|point| point.distance(self.stage.camera.position) < ground::FAR);
        self.ruler.waiting.push_back((self.stage.pick(at, area), ground, extends));
        true
    }

    pub(super) fn read_ruler(&mut self) -> bool {
        let mut redraw = false;
        while let Some(&(ticket, ground, extends)) = self.ruler.waiting.front() {
            let point = match self.stage.extractor.picked(ticket) {
                PickAnswer::Pending => return true,
                PickAnswer::Hit(hit) => Some(hit.position),
                PickAnswer::Nothing => ground,
            };
            self.ruler.waiting.pop_front();
            if let Some(point) = point.filter(|point| point.is_finite()) {
                self.ruler.add(point, extends);
                redraw = true;
            }
        }
        redraw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ruler_measures_in_the_scene_and_can_add_segments() {
        let mut ruler = Ruler::default();
        ruler.add(Vec3::ZERO, false);
        ruler.add(Vec3::new(3.0, 4.0, 0.0), false);
        let (distance, rise, angle) = measurements(ruler.points[0], ruler.points[1]);
        assert_eq!((distance, rise), (5.0, 4.0));
        assert!((angle - 53.13).abs() < 0.01);
        ruler.add(Vec3::X, true);
        assert_eq!(ruler.points.len(), 3);
        ruler.add(Vec3::Y, false);
        assert_eq!(ruler.points, [Vec3::Y]);
        ruler.clear();
        assert!(ruler.points.is_empty());
    }
}
