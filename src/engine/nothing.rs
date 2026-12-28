//! What the viewport says while no scene is open, with the buttons that get one.

use std::path::Path;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::EmptyState;
use horizon_ui::look::State;
use horizon_ui::theme::Theme;

use super::{Hit, Region, Unread};

/// How far down the plates with the tools reach.
const PLATES: f32 = 74.0;

pub(super) struct Nothing {
    says: EmptyState,
    /// What each button does, with a line about it.
    does: Vec<(Hit, &'static str)>,
}

impl Nothing {
    /// `first` is the scene the game starts with and its place in the list of scenes.
    pub(super) fn new(root: Option<&Path>, unread: Option<&Unread>, first: Option<(usize, &Path)>) -> Self {
        let name_of = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // A scene needs a folder to be in, so without one a whole game is what can be made.
        if root.is_none() {
            return Self::saying("folder", "No game is open", "Open the folder of a game, or begin a new one.")
                .with("New Game...", Hit::Toolbar("engine:new_game"), "A project with a first scene that can be played")
                .with("Open Folder...", Hit::Toolbar("engine:open_folder"), "The folder of a game that is there");
        }
        if let Some(unread) = unread {
            let title = format!("{} can't be opened", name_of(&unread.path));
            return Self::saying("warning", &title, &unread.why).with(
                "Open as Text",
                Hit::OpenAsText(unread.path.clone()),
                "Shows the file as it is, to repair it",
            );
        }
        let nothing = match first {
            Some((at, path)) => {
                let name = name_of(path);
                let short = name.strip_suffix(".scene.hor").unwrap_or(&name);
                Self::saying("package", "No scene is open", &format!("{name} is the one the game starts with."))
                    .with(&format!("Open {short}"), Hit::Scene(at), "Opens the scene the game starts with")
            }
            None => Self::saying("package", "No scene is open", "A scene is a place of the game, with all that is in it."),
        };
        let new_scene = |solid| Hit::NewFile { prefab: false, solid };
        nothing
            .with("New 3D Scene", new_scene(true), "Makes a file for a new 3D scene and opens it")
            .with("New 2D Scene", new_scene(false), "Makes a file for a new 2D scene and opens it")
    }

    fn saying(icon: &str, title: &str, words: &str) -> Self {
        Self { says: EmptyState::new(icon, title, words), does: Vec::new() }
    }

    fn with(mut self, label: &str, hit: Hit, hint: &'static str) -> Self {
        self.says = self.says.with_button(label);
        self.does.push((hit, hint));
        self
    }

    pub(super) fn paint(self, canvas: &mut Canvas, (font, t): (&Font, &Theme), area: Rect, pointer: Option<Vec2>, hits: &mut Vec<Region>) {
        let room = Rect::new(area.x, area.y + PLATES, area.width, (area.height - PLATES).max(0.0));
        let places = self.says.button_places(font, room);
        self.says.paint_at(canvas, font, t, room, |at| State::over(pointer.is_some_and(|point| places[at].contains(point))));
        for (place, (hit, hint)) in places.iter().zip(self.does) {
            if let Some(visible) = place.intersection(area) {
                hits.push(Region::new(visible, hit, hint));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buttons(nothing: &Nothing) -> Vec<&str> {
        nothing.says.buttons.iter().map(String::as_str).collect()
    }

    #[test]
    fn the_scene_the_game_starts_with_is_offered_first() {
        let root = Path::new("game");
        let main = root.join("Main.scene.hor");
        let nothing = Nothing::new(Some(root), None, Some((2, &main)));
        assert_eq!(buttons(&nothing), ["Open Main", "New 3D Scene", "New 2D Scene"]);
        assert_eq!(nothing.does[0].0, Hit::Scene(2));
        assert!(nothing.says.description.starts_with("Main.scene.hor"));
        assert_eq!(buttons(&Nothing::new(Some(root), None, None)), ["New 3D Scene", "New 2D Scene"]);
    }

    #[test]
    fn without_a_folder_there_is_a_way_to_one() {
        assert_eq!(buttons(&Nothing::new(None, None, None)), ["New Game...", "Open Folder..."]);
    }
}
