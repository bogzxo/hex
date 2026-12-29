//! What two states of a scene differ in, with where it is.

use glam::Vec3;

use super::super::Scene;
use super::overview::{m, xz};
use crate::agentic::model::How;

/// Things that moved less than this stayed where they were, in metres.
const MOVED: f32 = 0.005;
const MOST: usize = 80;

impl Scene {
    /// A line for every entity that is new, gone or says something else than `before`.
    pub(crate) fn changes_since(&self, before: &Self) -> Vec<String> {
        let (now, was) = (self.paths(), before.paths());
        let mut above: Vec<String> = Vec::new();
        let mut lines = Vec::new();
        for row in self.changed_since(Some(before)) {
            above.truncate(row.depth);
            above.push(row.name.clone());
            let path = above.join("/");
            let place = |scene: &Self, paths: &[String]| paths.iter().position(|other| *other == path).map(|index| scene.world_of(index));
            let (from, to) = (place(before, &was), place(self, &now));
            let says = if row.says.is_empty() { String::new() } else { format!(" ({})", row.says) };
            match row.how {
                How::Same => {}
                How::New => lines.push(format!("new: {path}{says}{}", to.map(|at| format!(" at {}", at_height(at))).unwrap_or_default())),
                How::Gone => lines.push(format!("gone: {path}{says}{}", from.map(|at| format!(", was at {}", at_height(at))).unwrap_or_default())),
                How::Changed => {
                    let moved = from.zip(to).filter(|(from, to)| from.distance(*to) > MOVED);
                    let moved = moved.map(|(from, to)| format!(", moved {} m from {} to {}", m(from.distance(to)), at_height(from), at_height(to)));
                    lines.push(format!("changed: {path}{says}{}", moved.unwrap_or_else(|| to.map(|at| format!(" at {}", xz(at))).unwrap_or_default())));
                }
            }
        }
        let more = lines.len().saturating_sub(MOST);
        lines.truncate(MOST);
        if more > 0 {
            lines.push(format!("and {more} more. `history` with what: changes has all as text, if they aren't committed"));
        }
        lines
    }
}

fn at_height(at: Vec3) -> String {
    format!("({}, {}, {})", m(at.x), m(at.y), m(at.z))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn what_is_new_gone_or_moved_is_said_with_its_place() {
        let read = |text: &str| Scene::read(Path::new("."), Path::new("Yard.scene.hor"), text).expect("a scene");
        let before = read("scene 3d\nentity Yard {\n    position: (10, 0, 0),\n    entity Box {\n        position: (1, 0, 0),\n    }\n}\nentity Old {}\n");
        let after = read("scene 3d\nentity Yard {\n    position: (10, 0, 0),\n    entity Box {\n        position: (4, 0, 0),\n    }\n}\nentity Lamp {\n    position: (0, 3, 0),\n    OmniLight3D bulb {},\n}\n");
        let lines = after.changes_since(&before);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines.contains(&"changed: Yard/Box (position), moved 3 m from (11, 0, 0) to (14, 0, 0)".to_owned()), "{lines:?}");
        assert!(lines.iter().any(|line| line.starts_with("new: Lamp") && line.ends_with("at (0, 3, 0)")), "{lines:?}");
        assert!(lines.iter().any(|line| line.starts_with("gone: Old") && line.ends_with("was at (0, 0, 0)")), "{lines:?}");
    }
}
