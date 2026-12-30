//! The dock below the viewport: what the workspace tells it, and what comes of what somebody does there.

use std::cell::Ref;

use horizon_input::Modifiers;
use horizon_ui::view::View;

use super::assets_dock::{CARDS, Wish};
use super::*;

impl EngineWorkspaceView {
    pub(super) fn dock(&self) -> Ref<'_, View<AssetsDock>> {
        self.children.dock.get()
    }

    pub(super) fn dock_mut(&mut self) -> &mut View<AssetsDock> {
        self.children.dock.get_mut()
    }

    /// The files of the project that a scene can name.
    pub(super) fn files(&self) -> Rc<[PathBuf]> {
        Rc::clone(&self.dock().files)
    }

    /// Does what somebody wanted in the dock. `bounds` is the whole workspace.
    pub(super) fn grant_dock_wishes(&mut self, ctx: &mut EventCtx, bounds: Rect) {
        if !self.dock().has_wishes() {
            return;
        }
        for wish in self.dock_mut().take_wishes() {
            self.grant_in_dock(wish, bounds);
        }
        self.update_markers();
        self.children.dock.tick(ctx, 0.0);
        ctx.redraw();
    }

    fn grant_in_dock(&mut self, wish: Wish, bounds: Rect) {
        match wish {
            Wish::Open(path) => self.open_asset(path),
            Wish::OpenAt(path, at) => {
                let path = self.root.as_ref().map_or_else(|| path.clone(), |root| root.join(&path));
                self.files_to_open.push((path, at));
            }
            Wish::Drop { file, at, keys } => {
                self.let_go_of_card();
                self.drop_asset(file, at, bounds, keys);
            }
            Wish::SaveClip => drop(self.save_clip()),
            Wish::ApplyClip => self.apply_clip(),
            Wish::Mark(press) => self.press_listed(press),
            Wish::Load(part) => self.load_part(part),
        }
    }

    /// Opens a file as what it is. Images are opened by the dock itself.
    fn open_asset(&mut self, path: PathBuf) {
        match Category::path(&path) {
            Some(Category::Scenes | Category::Prefabs) => self.load(path),
            Some(Category::Scripts | Category::Environments | Category::Garments | Category::Outfits) => self.files_to_open.push((path, None)),
            Some(Category::Materials) => self.open_material(&path),
            _ if self.dock().is_animation(&path) => self.try_clips(path),
            _ if incoming::is_model(&path) => self.open_rig(&path),
            _ => {}
        }
    }

    /// A card that is pulled out of the dock goes with the pointer over the rest of the workspace.
    pub(super) fn follow_card(&mut self, ctx: &mut EventCtx, bounds: Rect) {
        let dock = self.dock();
        let held = dock.held().filter(|held| held.list == CARDS).zip(dock.lifted());
        drop(dock);
        match held {
            Some((held, file)) => {
                (self.drag, self.hover) = (Some(Drag::Asset(file)), Some(held.at));
                self.move_drag(held.at, bounds, held.keys);
            }
            None if matches!(self.drag, Some(Drag::Asset(_))) => self.let_go_of_card(),
            None => return,
        }
        ctx.redraw();
    }

    /// Nothing shows any more where a card would land.
    pub(super) fn let_go_of_card(&mut self) {
        (self.drag, self.ghost) = (None, None);
        self.carry_over_tree(None, Rect::ZERO);
        self.carry_3d(None, Vec2::ZERO, Rect::ZERO, Modifiers::default());
    }

    /// The lines of the console, the newest last.
    #[cfg(test)]
    pub(super) fn said(&self) -> Vec<String> {
        self.dock().log().lines().map(|line| line.says.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::{InputEvent, MouseButton};
    use horizon_ui::Widget;

    use super::super::script_saved_tests::Shown;
    use super::*;

    /// A project with these files, none of which is on the disk.
    fn with_files(scene: &str, files: &[&str]) -> Shown {
        let mut shown = Shown::new(scene);
        let root = std::env::temp_dir().join("hex-dock");
        let view = shown.view_mut();
        (view.root, view.project) = (Some(root.clone()), Some(root.clone()));
        view.dock_mut().set_files(Some(&root), files.iter().map(|file| root.join(file)).collect());
        shown.frame();
        shown
    }

    #[test]
    fn double_clicking_a_material_card_opens_its_editor() {
        use horizon::graphics::Font;
        use horizon_ui::lists::Taken;
        use horizon_ui::view::{Said, ViewModel};

        let file = "brick.material.hor";
        let mut shown = with_files("scene 3d\nentity Shelf {}\n", &[file]);
        let path = shown.view().root.as_ref().unwrap().join(file);
        let bounds = Shown::BOUNDS;
        let mut ctx = EventCtx::new(bounds, bounds, true, true, false, true, Font::default());
        let view = shown.view_mut();
        ViewModel::heard(&mut **view.dock_mut(), CARDS, Said::Took(0, Taken::Twice), &mut ctx);
        view.grant_dock_wishes(&mut ctx, bounds);
        assert_eq!(view.editors.front_path(), Some(path));
        assert!(view.files_to_open.is_empty());
    }

    #[test]
    fn a_card_is_pulled_over_the_tree_and_let_go_there() {
        let mut shown = with_files("scene 2d\nentity Shelf {}\n", &["cat.png", "Main.hor"]);
        let (from, tree) = (shown.in_dock("cat").center(), shown.view().children.tree.area());
        shown.send(InputEvent::mouse(MouseButton::Left, true, from));
        shown.send(InputEvent::moved(from + Vec2::new(2.0, 0.0)));
        assert!(shown.view().drag.is_none(), "that was no drag yet");
        // Below the last line it is about the whole scene.
        let to = Vec2::new(tree.center().x, tree.bottom() - 8.0);
        for at in [from + Vec2::new(0.0, -40.0), to] {
            shown.send(InputEvent::moved(at));
            assert!(matches!(shown.view().drag, Some(Drag::Asset(0))));
        }
        assert!(shown.view().children.tree.get().landing().is_some(), "the tree shows where it would land");
        shown.send(InputEvent::mouse(MouseButton::Left, false, to));
        let view = shown.view();
        assert!(view.drag.is_none() && view.children.tree.get().landing().is_none());
        assert_eq!(view.document.as_ref().unwrap().entities.len(), 2, "{}", shown.source());
        assert!(shown.source().contains("cat.png"), "{}", shown.source());
    }

    #[test]
    fn a_card_that_is_let_go_nowhere_leaves_nothing_behind() {
        let mut shown = with_files("scene 2d\nentity Shelf {}\n", &["cat.png"]);
        let (from, source) = (shown.in_dock("cat").center(), shown.source());
        shown.send(InputEvent::mouse(MouseButton::Left, true, from));
        shown.send(InputEvent::moved(shown.view().children.tree.area().center()));
        assert!(shown.view().drag.is_some());
        // Escape puts it back.
        shown.send(InputEvent::key(Key::Escape, true));
        assert!(shown.view().drag.is_none() && shown.view().children.tree.get().landing().is_none());
        shown.send(InputEvent::mouse(MouseButton::Left, false, from));
        assert_eq!(shown.source(), source);
    }

    #[test]
    fn a_line_of_the_console_leads_to_its_file() {
        let mut shown = with_files("scene 2d\nentity A {}\n", &["Main.hor"]);
        let root = shown.view().root.clone().unwrap();
        for (path, at) in [("scripts/Main.hor", Some((11, 4))), ("scripts/Main.hor", None)] {
            shown.view_mut().grant_in_dock(Wish::OpenAt(path.into(), at), Shown::BOUNDS);
            assert_eq!(shown.view_mut().drain_open(), [(root.join(path), at)]);
        }
        let elsewhere = root.join("other.hor");
        shown.view_mut().grant_in_dock(Wish::OpenAt(elsewhere.clone(), None), Shown::BOUNDS);
        assert_eq!(shown.view_mut().drain_open(), [(elsewhere, None)], "a whole path stays what it is");
    }

    #[test]
    fn the_middle_button_and_a_screen_reader_find_the_dock() {
        let shown = with_files("scene 2d\nentity A {}\n", &["a.hor", "b.hor"]);
        let view = shown.view();
        let node = Widget::access_node(view, Shown::BOUNDS).unwrap();
        assert!(node.children.iter().any(|node| node.name == "Dock" && !node.children.is_empty()));
        let few = Widget::can_autoscroll_at(view, Shown::BOUNDS, view.children.dock.area().center());
        assert_eq!(few, (false, false), "both files have room");
    }
}
