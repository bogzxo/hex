//! Files that are dragged over the window from another program. Let go over a terminal their paths are typed there, over
//! the file tree they are copied into the folder under the pointer, and anywhere else they are opened.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::Vec2;

use super::{AppAction, HexApp, SidebarView};
use crate::workspace::{ExplorerPanel, TransferResult, folder_at};

#[derive(Default)]
pub(super) struct FileDrop {
    /// Held over the window now.
    held: Vec<PathBuf>,
    /// Let go since the last frame, and where. The system tells of one file at a time.
    dropped: Vec<PathBuf>,
    point: Vec2,
    /// Files on their way into a folder. A large one takes longer than a frame.
    copies: Vec<(PathBuf, Receiver<Vec<TransferResult>>)>,
}

impl HexApp {
    /// One more file is held over the window, or `None` when they left it again.
    pub(super) fn files_held(&mut self, path: Option<PathBuf>) {
        match path {
            Some(path) => self.file_drop.held.push(path),
            None => self.files_not_held(),
        }
    }

    fn files_not_held(&mut self) {
        self.file_drop.held.clear();
        self.terminal_file_drag_hover(None, 0);
        self.with_explorer(|tree, _| tree.set_held_files(None));
    }

    /// One of the held files was let go. What becomes of them is decided in the next frame, when all are known.
    pub(super) fn file_let_go(&mut self, point: Vec2, path: PathBuf) {
        if !self.file_drop.held.is_empty() {
            self.files_not_held();
        }
        self.file_drop.dropped.push(path);
        self.file_drop.point = point;
    }

    /// Shows where held files would go, sends the dropped ones there and says which copies are there. Whether the next
    /// frame is needed at once.
    pub(super) fn poll_file_drop(&mut self, pointer: Vec2) -> bool {
        self.files_poll_copies();
        let dropped = std::mem::take(&mut self.file_drop.dropped);
        if !dropped.is_empty() {
            self.files_dropped(self.file_drop.point, dropped);
            return true;
        }
        if self.file_drop.held.is_empty() {
            return false;
        }
        let held = self.file_drop.held.clone();
        self.terminal_file_drag_hover(Some(pointer), held.len());
        let folder = self.tree_folder_for(pointer, &held, true);
        self.with_explorer(|tree, _| tree.set_held_files(folder));
        true
    }

    fn files_dropped(&mut self, point: Vec2, files: Vec<PathBuf>) {
        if self.terminal_handle_file_drop(point, &files) {
            return;
        }
        if let Some(folder) = self.tree_folder_for(point, &files, false) {
            self.files_copy_into(folder, files);
            return;
        }
        let engine = self.engine_active();
        for path in files {
            if path.is_dir() {
                // Dropping the folder that is already open neither asks nor reloads it (the explorer keeps its
                // expansion and selection).
                if self.workspace_open_if_changed(path) {
                    self.reveal_explorer_sidebar();
                }
            } else if engine && crate::engine::incoming::is_for_the_project(&path) {
                self.engine_drop_file(path);
            } else {
                self.queue.push(AppAction::OpenFile(path));
            }
        }
    }

    /// The folder of the file tree at `point` that `files` would be copied into. `None` beside the tree, for files that
    /// are in that folder already, and for a folder, which is opened wherever it is let go.
    fn tree_folder_for(&mut self, point: Vec2, files: &[PathBuf], scrolls: bool) -> Option<PathBuf> {
        if self.mode_covers_workbench()
            || !self.sidebar_shows(SidebarView::Explorer)
            || files.iter().any(|path| path.is_dir())
        {
            return None;
        }
        self.with_explorer(|tree, bounds| folder_at(tree, bounds, point, files, scrolls)).flatten()
    }

    fn with_explorer<R>(&mut self, with: impl FnOnce(&mut ExplorerPanel, horizon_core::Rect) -> R) -> Option<R> {
        let id = self.explorer_panel?;
        self.with_sidebar_ui(|ui| {
            let bounds = ui.bounds(id)?;
            ui.get_mut::<ExplorerPanel>(id).map(|tree| with(tree, bounds))
        })
        .flatten()
    }

    /// Copies them on a thread of its own, so that the window goes on meanwhile.
    fn files_copy_into(&mut self, folder: PathBuf, files: Vec<PathBuf>) {
        let (done, results) = channel();
        let wake = self.tools.debug.waker();
        let into = folder.clone();
        let copy = move || {
            let _ = done.send(crate::workspace::transfer_paths(&files, &into, false));
            if let Some(wake) = wake {
                wake();
            }
        };
        match std::thread::Builder::new().name("hex-copy-files".into()).spawn(copy) {
            Ok(_) => self.file_drop.copies.push((folder, results)),
            Err(err) => self.set_status(format!("The files couldn't be copied: {err}"), true),
        }
    }

    fn files_poll_copies(&mut self) {
        let mut arrived = Vec::new();
        self.file_drop.copies.retain(|(folder, results)| match results.try_recv() {
            Ok(results) => {
                arrived.push((folder.clone(), results));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        for (folder, results) in arrived {
            self.with_explorer(|tree, _| tree.files_arrived(&results, &folder));
        }
    }

    /// Hex closes. Copies that are on their way are finished, half a file would be left otherwise.
    pub(super) fn files_shutdown(&mut self) {
        for (_, results) in std::mem::take(&mut self.file_drop.copies) {
            self.farewell.run("hex-copy-files", move || drop(results.recv()));
        }
    }

    /// Whether files are on their way into a folder.
    #[cfg(test)]
    fn files_are_copied(&self) -> bool {
        !self.file_drop.copies.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use horizon_input::InputEvent;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    fn point_at(window: &mut Window, path: &Path) {
        let at = app(window).with_explorer(|tree, bounds| crate::workspace::place_of(tree, bounds, path)).flatten().expect("a row of the tree");
        window.0.push_input(InputEvent::moved(at));
        window.frame();
    }

    fn marked(window: &mut Window) -> Option<PathBuf> {
        app(window).with_explorer(|tree, _| tree.held_files().map(Path::to_path_buf)).flatten()
    }

    fn tabs(window: &mut Window) -> usize {
        app(window).editor.tabs().len()
    }

    #[test]
    fn files_let_go_over_the_tree_are_copied_into_the_folder_there() {
        let (mut window, folder) = with_a_file("dropped");
        let (project, outside) = (folder.join("project"), folder.join("outside"));
        let art = project.join("art");
        fs::create_dir_all(&art).expect("a folder");
        fs::create_dir_all(&outside).expect("a folder");
        fs::write(project.join("beside.txt"), "beside").expect("a file");
        let files = ["one.txt", "two.txt"].map(|name| outside.join(name));
        for file in &files {
            fs::write(file, format!("{}", file.display())).expect("a file");
        }
        app(&mut window).with_explorer(|tree, _| drop(tree.check_changes_now()));
        window.frame();
        let open = tabs(&mut window);

        // The folder is marked while they are held, and no more when they leave the window.
        point_at(&mut window, &art);
        for file in &files {
            window.0.file_hovered(Some(file.clone()));
        }
        window.frame();
        assert_eq!(marked(&mut window).as_deref(), Some(&*crate::workspace::full_path(&art)));
        window.0.file_hovered(None);
        window.frame();
        assert_eq!(marked(&mut window), None);

        for file in &files {
            window.0.file_hovered(Some(file.clone()));
        }
        window.frame();
        for file in &files {
            window.0.file_dropped(file.clone());
        }
        let end = Instant::now() + Duration::from_secs(20);
        window.frame();
        while app(&mut window).files_are_copied() {
            assert!(Instant::now() < end, "they don't arrive");
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(marked(&mut window), None);
        for file in &files {
            let copy = art.join(file.file_name().expect("a name"));
            assert_eq!(fs::read(copy).expect("the copy"), fs::read(file).expect("the file is still there"));
        }
        assert_eq!(tabs(&mut window), open, "a copied file isn't opened");
        window.frame();
        let said = app(&mut window).shell_said();
        assert!(said.to_lowercase().contains("copied 2 items into art"), "{said}");

        // One that is in the folder already has nowhere to go and is opened.
        point_at(&mut window, &project.join("main.rs"));
        window.0.file_dropped(project.join("beside.txt"));
        window.frame();
        window.frame();
        assert_eq!(tabs(&mut window), open + 1);
        assert!(!project.join("beside copy.txt").exists());

        // Over the text a file is opened as before.
        window.0.push_input(InputEvent::moved(Vec2::new(800.0, 300.0)));
        window.frame();
        window.0.file_dropped(files[0].clone());
        window.frame();
        window.frame();
        assert_eq!(tabs(&mut window), open + 2);
        assert!(!project.join("one.txt").exists());
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
