//! What a document was before some of its steps, for whoever asks what has changed.

use std::ops::Range;

use glam::{Vec2, Vec3};
use horizon::terrain::Area;

use super::{Document, Stroke, field_value, unquote};

/// A step that no request of an agent made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::engine) struct OwnStep {
    pub before: String,
    pub after: String,
    /// The ground and growth that were painted or sculpted with it, which the text doesn't say.
    pub ground: Vec<String>,
}

/// Heights that differ by less are the same, in metres.
const LEVEL: f32 = 0.005;

impl Document {
    /// The text before the first step of some requests, if there is one that can be undone.
    pub(in crate::engine) fn before_requests(&self, requests: &[u64]) -> Option<&str> {
        self.first_of(requests).map(|first| self.undo[first].source.as_str())
    }

    fn first_of(&self, requests: &[u64]) -> Option<usize> {
        self.undo.iter().position(|step| step.request.is_some_and(|request| requests.contains(&request)))
    }

    /// The ground that is different since then.
    pub(in crate::engine) fn ground_since(&self, requests: &[u64]) -> Vec<String> {
        self.first_of(requests).map_or_else(Vec::new, |first| self.ground_in(first..self.undo.len()))
    }

    /// A line for every terrain or growth file that some steps have sculpted or painted.
    fn ground_in(&self, steps: Range<usize>) -> Vec<String> {
        let [mut sculpted, mut painted, mut landscapes, mut growth]: [Vec<&str>; 4] = Default::default();
        for step in &self.undo[steps.clone()] {
            let (known, path) = match &step.stroke {
                Some(Stroke::Sculpted(stroke)) => (&mut sculpted, stroke.path.as_str()),
                Some(Stroke::Painted(stroke)) => (&mut painted, stroke.path.as_str()),
                Some(Stroke::Grown(stroke)) => (&mut growth, stroke.path.as_str()),
                Some(Stroke::Landscape(stroke)) => (&mut landscapes, stroke.path.as_str()),
                None => continue,
            };
            if !known.contains(&path) {
                known.push(path);
            }
        }
        let mut lines: Vec<String> = sculpted.into_iter().filter_map(|path| self.sculpted_in(path, &steps)).collect();
        lines.extend(painted.into_iter().filter_map(|path| self.painted_in(path, &steps)));
        lines.extend(landscapes.into_iter().map(|path| format!("changed: {path}, landscape paint or plants")));
        lines.extend(growth.into_iter().map(|path| {
            self.growth_models(path).next().map_or_else(
                || format!("changed: {path}, painted or erased growth"),
                |name| format!("changed: {name}, painted or erased growth in {path}"),
            )
        }));
        lines
    }

    pub(in crate::engine) fn growth_models<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a str> {
        self.entities.iter().filter(move |entity| entity.components.iter().any(|component| {
            component.kind == "Growth3D" && field_value(&component.fields, &self.source, &["painted"])
                .is_some_and(|value| horizon::components3d::painted_parts(&unquote(value)).0 == path)
        })).map(|entity| entity.name.as_str())
    }

    fn sculpted_in(&self, path: &str, steps: &Range<usize>) -> Option<String> {
        let mut heights = self.lands.get(path)?.heights.clone();
        let (mut after, mut area) = (None, Area::EMPTY);
        for (number, step) in self.undo.iter().enumerate().skip(steps.start).rev() {
            let Some(Stroke::Sculpted(stroke)) = &step.stroke else { continue };
            if stroke.path != path {
                continue;
            }
            if number < steps.end {
                after.get_or_insert_with(|| heights.clone());
                area = area.join(&stroke.patch.area());
            }
            heights.swap(&mut stroke.patch.clone());
        }
        let after = after?;
        let (mut low, mut high, mut raised, mut lowered) = (Vec2::INFINITY, Vec2::NEG_INFINITY, 0.0f32, 0.0f32);
        for z in area.min.y..area.max.y {
            for x in area.min.x..area.max.x {
                let corner = glam::IVec2::new(x, z);
                let by = after.at(corner) - heights.at(corner);
                if by.abs() > LEVEL {
                    let at = corner.as_vec2() * after.cell();
                    (low, high, raised, lowered) = (low.min(at), high.max(at), raised.max(by), lowered.max(-by));
                }
            }
        }
        let by = [("raised", raised), ("lowered", lowered)].map(|(what, by)| (by > LEVEL).then(|| format!(", {what} by up to {} m", rounded(by))));
        (raised + lowered > 0.0).then(|| format!("{}{}", self.ground_line("heights", path, "sculpted", low, high), by.into_iter().flatten().collect::<String>()))
    }

    fn painted_in(&self, path: &str, steps: &Range<usize>) -> Option<String> {
        let paint = &self.masks.get(path)?.paint;
        let [wide, deep] = paint.pixels();
        let (mut low, mut high) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for step in &self.undo[steps.clone()] {
            let Some(Stroke::Painted(stroke)) = &step.stroke else { continue };
            if stroke.path != path {
                continue;
            }
            let width = stroke.rect.width().max(1);
            for (at, _) in stroke.before.iter().zip(&stroke.after).enumerate().filter(|(_, (before, after))| before != after) {
                let pixel = Vec2::new((stroke.rect.x0 as usize + at % width) as f32, (stroke.rect.y0 as usize + at / width) as f32);
                (low, high) = (low.min(pixel), high.max(pixel + 1.0));
            }
        }
        let own = |pixel: Vec2| (pixel / Vec2::new(wide.max(1) as f32, deep.max(1) as f32) - 0.5) * paint.metres();
        low.is_finite().then(|| self.ground_line("mask", path, "painted", own(low), own(high)))
    }

    /// The terrain whose `field` names this file, and the part of it from `low` to `high`, in metres around its middle.
    fn ground_line(&self, field: &str, path: &str, what: &str, low: Vec2, high: Vec2) -> String {
        let names = |index: &usize| {
            let components = &self.entities[*index].components;
            components.iter().any(|component| field_value(&component.fields, &self.source, &[field]).is_some_and(|value| unquote(value) == path))
        };
        let Some(index) = (0..self.entities.len()).find(names) else { return format!("changed: {path}, {what}") };
        let world = self.world3(index);
        let corners = [low, Vec2::new(low.x, high.y), high, Vec2::new(high.x, low.y)].map(|at| world.transform_point3(Vec3::new(at.x, 0.0, at.y)));
        let (low, high) = (corners.into_iter().reduce(Vec3::min).unwrap_or_default(), corners.into_iter().reduce(Vec3::max).unwrap_or_default());
        let [x0, z0, x1, z1] = [low.x, low.z, high.x, high.z].map(rounded);
        format!("changed: {}, {what} from ({x0}, {z0}) to ({x1}, {z1})", self.entities[index].name)
    }

    /// The newest step of the person.
    pub(in crate::engine) fn last_own_step(&self) -> Option<OwnStep> {
        let at = self.undo.iter().rposition(|step| step.request.is_none())?;
        let after = self.undo.get(at + 1).map_or(&self.source, |next| next.source.as_ref());
        Some(OwnStep { before: self.undo[at].source.as_ref().clone(), after: after.clone(), ground: self.ground_in(at..at + 1) })
    }
}

fn rounded(metres: f32) -> f32 {
    // Adding 0 takes the sign from -0.
    (metres * 10.0).round() / 10.0 + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_of_a_request_and_of_the_person_are_told_apart() {
        let text = |x: u32| format!("scene 3d\nentity Box {{\n    position: ({x}, 0, 0),\n}}\n");
        let mut document = Document::parse("Yard.scene.hor".into(), text(0)).expect("a scene");
        let mut change = |to: u32, request: Option<u64>| {
            document.works_for(request);
            let before = document.source.clone();
            let changed = Document::parse("Yard.scene.hor".into(), text(to)).expect("a scene");
            document.source = changed.source;
            document.finish_edit(before);
        };
        change(1, None);
        change(2, Some(7));
        change(3, Some(7));
        assert_eq!(document.before_requests(&[7]), Some(text(1).as_str()));
        assert_eq!(document.before_requests(&[8, 7]), Some(text(1).as_str()));
        assert_eq!(document.before_requests(&[8]), None);
        assert_eq!(document.last_own_step(), Some(OwnStep { before: text(0), after: text(1), ground: vec![] }));
    }

    #[test]
    fn sculpted_and_painted_ground_is_said_with_its_place() {
        use std::sync::Arc;

        use horizon::components3d::{GroundPaint, PixelRect};
        use horizon::terrain::Heights;

        use crate::engine::{lands::Sculpted, masks::Painted};

        let text = "scene 3d\nentity Land {\n    position: (100, 0, 0),\n    Terrain3D ground {\n        size: (64, 64),\n        heights: \"terrain/Land\",\n        mask: \"paint/Land.png\",\n    },\n}\n";
        let mut document = Document::parse("Yard.scene.hor".into(), text.to_owned()).expect("a scene");
        // Two steps of a request, and one of the person after it.
        let mut now = Heights::new(1.0);
        for (request, at, height) in [(Some(7), 4, 2.0), (Some(7), 8, -1.0), (None, 20, 5.0)] {
            let before = now.clone();
            let area = Area::new(glam::IVec2::new(at, 0), glam::IVec2::new(at + 2, 3));
            now.write(area, &vec![height; area.count()]);
            let patch = now.patch(&before, area).expect("it is different");
            document.works_for(request);
            document.finish_stroke(text.to_owned(), Stroke::Sculpted(Arc::new(Sculpted { path: "terrain/Land".to_owned(), patch })));
        }
        document.lands.open("terrain/Land", "nowhere".into(), now, None, 1);
        assert_eq!(document.last_own_step().expect("a step").ground, ["changed: Land, sculpted from (120, 0) to (121, 2), raised by up to 5 m"]);
        let first = document.undo.iter().position(|step| step.request == Some(7)).expect("a request");
        assert_eq!(document.ground_in(first..first + 2), ["changed: Land, sculpted from (104, 0) to (109, 2), raised by up to 2 m, lowered by up to 1 m"]);

        document.masks.open("paint/Land.png", "nowhere".into(), GroundPaint::new([64, 64], Vec2::splat(64.0)), 1, false);
        let painted = Painted { path: "paint/Land.png".to_owned(), rect: PixelRect { x0: 32, y0: 16, x1: 34, y1: 17 }, before: vec![[0; 4]; 2], after: vec![[0; 4], [255, 0, 0, 0]] };
        document.works_for(Some(8));
        document.finish_stroke(text.to_owned(), Stroke::Painted(Arc::new(painted)));
        assert_eq!(document.ground_since(&[8]), ["changed: Land, painted from (101, -16) to (102, -15)"]);
    }
}
