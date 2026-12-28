//! The scenes and prefabs that a chat has changed, entity by entity, for the column beside it.

use std::path::Path;

use super::follows::{Work, changed_last};
use crate::HexApp;
use crate::agentic::model::{EntityChange, FileChange};
use crate::agentic::undo::{read_text, revert_edits};
use crate::app::engine_mode::is_entity_document;
use crate::engine::asked::Scene;

/// What differs, and the changes it was read from.
#[derive(Default)]
pub(super) struct ChangedScenes {
    from: Vec<FileChange>,
    pub(super) found: Vec<(String, Vec<EntityChange>)>,
    /// What was changed last in a scene.
    pub(super) last: Option<Work>,
}

impl HexApp {
    /// Compares the scenes of the selected chat with what they were before it, if it has changed anything since the last time.
    /// One that somebody else has changed too can't be compared, and shows its lines.
    pub(super) fn agentic_compare_scenes(&mut self) {
        let fleet = &self.agentic_state.fleet;
        let changes = fleet.selected.map(|id| fleet.families().changes(id)).unwrap_or_default();
        if self.agentic_state.scenes.from.iter().eq(changes.iter().copied()) {
            return;
        }
        let changes: Vec<FileChange> = changes.into_iter().cloned().collect();
        let mut paths: Vec<&str> = changes.iter().map(|change| change.path.as_str()).filter(|path| is_entity_document(Path::new(path))).collect();
        paths.sort_unstable();
        paths.dedup();
        let mut found = Vec::new();
        let newest = changes.iter().rev().find(|change| change.path.to_ascii_lowercase().ends_with(".scene.hor"));
        let mut last = newest.map(|change| Work { changes: changes.len(), scene: change.path.clone(), entity: None });
        for path in paths {
            let file = self.agentic_file_path(path);
            let Some(now) = self.agent_unsaved_text(&file).or_else(|| read_text(&file).ok().flatten()) else { continue };
            let edits: Vec<(String, String)> = changes.iter().filter(|change| change.path == path).map(|change| (change.old.clone(), change.new.clone())).collect();
            let root = self.primary_root().unwrap_or_default();
            if let Some(entities) = compare(&root, &file, &now, &edits) {
                if let (Some(last), Some(newest)) = (last.as_mut(), newest.filter(|change| change.path == path)) {
                    last.entity = changed_last(&entities, &now, &newest.new);
                }
                found.push((path.to_owned(), entities));
            }
        }
        self.agentic_state.scenes = ChangedScenes { from: changes, found, last };
    }
}

/// What differs between a scene now and before `edits`, if both can be read.
fn compare(root: &Path, file: &Path, now: &str, edits: &[(String, String)]) -> Option<Vec<EntityChange>> {
    let read = |text: &str| Scene::read(root, file, text).ok();
    // The first change has made the file, so there was nothing before.
    let is_new = edits.first().is_some_and(|(old, _)| old.is_empty());
    let before = if is_new { None } else { Some(read(&revert_edits(now, edits)?)?) };
    let entities = read(now)?.changed_since(before.as_ref());
    // Settings of the whole scene may have changed, which only its lines show.
    (!entities.is_empty()).then_some(entities)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::model::How;

    const YARD: &str = "scene 3d\n\nentity Gate {\n    position: (0, 1, 0),\n}\n";

    fn names(now: &str, edits: &[(&str, &str)]) -> Option<Vec<(String, How)>> {
        let edits: Vec<(String, String)> = edits.iter().map(|(old, new)| ((*old).to_owned(), (*new).to_owned())).collect();
        let found = compare(Path::new("."), Path::new("Yard.scene.hor"), now, &edits)?;
        Some(found.into_iter().map(|entity| (entity.name, entity.how)).collect())
    }

    #[test]
    fn several_changes_count_together() {
        let now = YARD.replace("(0, 1, 0)", "(0, 3, 0)") + "\nentity Lamp {}\n";
        let edits = [("position: (0, 1, 0)", "position: (0, 2, 0)"), ("(0, 2, 0)", "(0, 3, 0)"), ("(0, 3, 0),\n}\n", "(0, 3, 0),\n}\n\nentity Lamp {}\n")];
        assert_eq!(names(&now, &edits), Some(vec![("Gate".to_owned(), How::Changed), ("Lamp".to_owned(), How::New)]));
        assert_eq!(names(YARD, &[("", YARD)]), Some(vec![("Gate".to_owned(), How::New)]));
    }

    #[test]
    fn what_cannot_be_compared_has_no_entities() {
        // Somebody has taken the change back, or the file can't be read any more.
        assert_eq!(names(YARD, &[("(0, 1, 0)", "(0, 2, 0)")]), None);
        assert_eq!(names("scene 3d\nentity {", &[("", "scene 3d\nentity {")]), None);
    }
}
