//! Tabs that compare two versions of an image: a change of Source Control, or two files of the Explorer. The images are
//! read beside the window, and again when one of the versions changes.

use horizon_ui::look::text;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use horizon::prelude::*;
use horizon::ui::{Ui, WidgetId};

use super::{PICTURE_WATCH_SECONDS, PreviewsState, Tool, View, file_label, modified, pane_style, set_shown};
use crate::app::HexApp;
use crate::editor::{DiffKind, TabId};
use crate::preview::{PairMode, PairView, PicturePair, Version, ZOOM_STEP, checker_colors};
use crate::theme::Theme;
use crate::vcs::BinaryVersions;

/// Where both versions come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum PairSource {
    /// The last commit and what is staged. Otherwise what is staged and the file in the folder.
    Git { staged: bool },
    /// The file that is compared with the one of the tab.
    File(PathBuf),
}

/// One tab that compares two versions of `path`.
pub(super) struct PairPane {
    path: PathBuf,
    source: PairSource,
    view: Option<WidgetId>,
    reads: Option<Receiver<PicturePair>>,
    /// The bytes that were read last, as a number. Most looks at a repository find the same ones again.
    seen: Option<u64>,
    stamps: [Option<SystemTime>; 2],
    applied: Option<Rect>,
}

impl PairPane {
    pub(super) fn view(&self) -> Option<WidgetId> {
        self.view
    }

    fn stamps(path: &Path, source: &PairSource) -> [Option<SystemTime>; 2] {
        let first = if let PairSource::File(first) = source { modified(first) } else { None };
        [first, modified(path)]
    }
}

/// Two versions of a file, the names that say which they are, and what they hold.
fn versions_of_git(path: &Path, staged: bool, bytes: BinaryVersions) -> [Version; 2] {
    let captions = if staged { ["Last commit", "Staged"] } else { ["Staged or committed", "In the folder"] };
    let version = |caption: &str, bytes| Version { path: path.to_owned(), caption: caption.to_owned(), bytes };
    [version(captions[0], bytes.before), version(captions[1], bytes.after)]
}

fn seen(bytes: &BinaryVersions) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&bytes.before, &bytes.after).hash(&mut hasher);
    hasher.finish()
}

/// The names of two files, with their folders when both are called the same.
fn names_of(files: [&Path; 2]) -> [String; 2] {
    let names = files.map(file_label);
    if names[0] != names[1] {
        return names;
    }
    let long = |file: &Path| {
        let folder = file.parent().and_then(Path::file_name).unwrap_or_default();
        Path::new(folder).join(file_label(file)).display().to_string()
    };
    files.map(long)
}

impl HexApp {
    /// Compares two versions of an image of a repository.
    pub(in crate::app) fn previews_compare_versions(
        &mut self,
        path: &Path,
        staged: bool,
        name: String,
        bytes: BinaryVersions,
    ) {
        let seen = seen(&bytes);
        let versions = versions_of_git(path, staged, bytes);
        let note = if staged { DiffKind::Staged } else { DiffKind::Changes }.note();
        let id = self.previews_open_pair(path, PairSource::Git { staged }, (name, note), move || versions);
        if let Some(pane) = self.previews_state.pairs.get_mut(&id) {
            pane.seen = Some(seen);
        }
    }

    /// Compares two images of the disk.
    pub(in crate::app) fn previews_compare_files(&mut self, first: &Path, second: &Path) {
        let names = names_of([first, second]);
        let title = format!("{} ↔ {}", names[0], names[1]);
        let source = PairSource::File(first.to_owned());
        self.previews_open_pair(second, source, (title, ""), read_files([first, second]));
    }

    fn previews_open_pair(
        &mut self,
        path: &Path,
        source: PairSource,
        (title, note): (String, &'static str),
        versions: impl FnOnce() -> [Version; 2] + Send + 'static,
    ) -> TabId {
        let there = self.previews_state.pairs.iter().find(|(_, pane)| pane.path == path && pane.source == source);
        let id = if let Some(id) = there.map(|(id, _)| *id).filter(|id| self.editor.tab_by_id(*id).is_some()) {
            self.with_editor(|ed| ed.select_tab_id(id));
            id
        } else {
            let id = self.with_editor(|ed| ed.open_stand_in(title, note));
            let stamps = PairPane::stamps(path, &source);
            let pane = PairPane { path: path.to_owned(), source, view: None, reads: None, seen: None, stamps, applied: None };
            self.previews_state.pairs.insert(id, pane);
            if let Some(p) = self.previews_parts()
                && let Some(pane) = p.state.pairs.get_mut(&id)
            {
                let view = p.ui.add(PairView::default());
                set_shown(p.ui, view, false);
                style(p.ui, view, p.theme);
                pane.view = Some(view);
            }
            id
        };
        self.previews_read_pair(id, versions);
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        id
    }

    /// Reads and compares both versions on a thread of its own. A comparison that is still read is forgotten.
    fn previews_read_pair(&mut self, id: TabId, versions: impl FnOnce() -> [Version; 2] + Send + 'static) {
        let (done, reads) = channel();
        let wake = self.tools.debug.waker();
        let read = move || {
            let _ = done.send(PicturePair::read(&versions()));
            if let Some(wake) = wake {
                wake();
            }
        };
        if let Err(err) = std::thread::Builder::new().name("hex-compare-images".into()).spawn(read) {
            self.set_status(format!("The images couldn't be compared: {err}"), true);
        } else if let Some(pane) = self.previews_state.pairs.get_mut(&id) {
            pane.reads = Some(reads);
        }
    }

    /// The image whose change the group with the keyboard shows, that of the other group, and whether each is the staged one.
    pub(in crate::app) fn previews_shown_pairs_of_git(&self) -> [Option<(PathBuf, bool)>; 2] {
        let front = match self.previews_view() {
            View::Pair(id) => Some(id),
            _ => None,
        };
        let beside = self.editor.shown_in_group(1 - self.editor.group_in_use()).filter(|_| self.editor.is_split());
        [front, beside].map(|id| {
            let pane = self.previews_state.pairs.get(&id?)?;
            match pane.source {
                PairSource::Git { staged } => Some((pane.path.clone(), staged)),
                PairSource::File(_) => None,
            }
        })
    }

    /// The versions of a change may be other ones now.
    pub(in crate::app) fn previews_renew_versions(&mut self, path: &Path, staged: bool, bytes: BinaryVersions) {
        let (source, now) = (PairSource::Git { staged }, Some(seen(&bytes)));
        let mut panes = self.previews_state.pairs.iter_mut();
        let Some((id, pane)) = panes.find(|(_, pane)| pane.path == path && pane.source == source) else {
            return;
        };
        if pane.seen != now {
            pane.seen = now;
            let (id, versions) = (*id, versions_of_git(path, staged, bytes));
            self.previews_read_pair(id, move || versions);
        }
    }

    /// Takes what was read, and looks for changes of the files that are compared in front.
    pub(super) fn previews_tick_pairs(&mut self, view: &View, dt: f32) {
        if self.previews_state.pairs.is_empty() {
            return;
        }
        if let Some(p) = self.previews_parts() {
            for pane in p.state.pairs.values_mut() {
                match pane.reads.as_ref().map(Receiver::try_recv) {
                    Some(Ok(pair)) => {
                        if let Some(view) = pane.view.and_then(|view| p.ui.get_mut::<PairView>(view)) {
                            view.set_pair(pair);
                        }
                        pane.reads = None;
                        p.ui.request_redraw();
                    }
                    Some(Err(TryRecvError::Disconnected)) => pane.reads = None,
                    Some(Err(TryRecvError::Empty)) | None => {}
                }
            }
        }

        let View::Pair(id) = view else {
            return;
        };
        self.previews_state.watch_clock += dt.max(0.0);
        if self.previews_state.watch_clock < PICTURE_WATCH_SECONDS {
            return;
        }
        self.previews_state.watch_clock = 0.0;
        let Some(pane) = self.previews_state.pairs.get_mut(id) else {
            return;
        };
        let stamps = PairPane::stamps(&pane.path, &pane.source);
        if stamps == pane.stamps {
            return;
        }
        pane.stamps = stamps;
        match &pane.source {
            PairSource::Git { .. } => self.vcs_read_versions_again(),
            PairSource::File(first) => {
                let read = read_files([first, &pane.path]);
                self.previews_read_pair(*id, read);
            }
        }
    }

    /// The size and the zoom for the status bar.
    pub(super) fn previews_pair_info(&mut self, id: TabId) -> Option<String> {
        let p = self.previews_parts()?;
        let pane = p.state.pairs.get(&id)?;
        p.ui.get::<PairView>(pane.view?)?.info(pane.applied?)
    }

    /// Carries out a button of the toolbar.
    pub(super) fn previews_run_pair_tool(&mut self, id: TabId, tool: Tool) {
        if !Tool::PAIR.contains(&tool) {
            self.set_status("This only works in the tab of a single image.", true);
            return;
        }
        let Some(p) = self.previews_parts() else {
            return;
        };
        let Some((pane, bounds)) = p.state.pairs.get(&id).and_then(|pane| Some((pane, pane.applied?))) else {
            return;
        };
        let Some(view) = pane.view.and_then(|view| p.ui.get_mut::<PairView>(view)) else {
            return;
        };
        match tool {
            Tool::Beside => view.set_mode(PairMode::SideBySide),
            Tool::Swipe => view.set_mode(PairMode::Swipe),
            Tool::Difference => view.set_mode(PairMode::Difference),
            Tool::Fit => view.fit(),
            Tool::Actual => view.actual(),
            Tool::ZoomIn => view.zoom_by(bounds, ZOOM_STEP),
            Tool::ZoomOut => view.zoom_by(bounds, 1.0 / ZOOM_STEP),
            Tool::Checker => view.checkerboard = !view.checkerboard,
            Tool::Grid => view.pixel_grid = !view.pixel_grid,
            _ => {}
        }
        p.ui.request_redraw();
    }
}

fn read_files(files: [&Path; 2]) -> impl FnOnce() -> [Version; 2] + Send + 'static {
    let files = files.map(Path::to_path_buf);
    move || {
        let captions = names_of(files.each_ref().map(PathBuf::as_path));
        let mut captions = captions.into_iter();
        files.map(|path| {
            let bytes = std::fs::read(&path).ok();
            Version { path, caption: captions.next().unwrap_or_default(), bytes }
        })
    }
}

fn style(ui: &mut Ui, view: WidgetId, theme: &Theme) {
    let info_px = text::SMALL;
    if let Some(view) = ui.get_mut::<PairView>(view) {
        view.info_px = info_px;
        view.checker_colors = checker_colors(theme);
    }
}

impl PreviewsState {
    pub(super) fn owns_pair(&self, widget: WidgetId) -> bool {
        self.pairs.values().any(|pane| pane.view == Some(widget))
    }

    pub(super) fn style_pairs(&self, ui: &mut Ui, theme: &Theme) {
        for view in self.pairs.values().filter_map(|pane| pane.view) {
            style(ui, view, theme);
        }
    }

    pub(super) fn drop_pair(&mut self, ui: &mut Ui, id: TabId) {
        if let Some(view) = self.pairs.remove(&id).and_then(|pane| pane.view) {
            ui.remove(view);
        }
    }

    /// Puts each comparison of `shown` into its place and hides the others.
    pub(super) fn place_pairs(&mut self, ui: &mut Ui, shown: [Option<(TabId, Rect)>; 2]) {
        for (id, pane) in &mut self.pairs {
            let Some(view) = pane.view else {
                continue;
            };
            let place = shown.iter().flatten().find(|(shown, _)| shown == id).map(|(_, place)| *place);
            set_shown(ui, view, place.is_some());
            if let Some(place) = place.filter(|place| pane.applied != Some(*place)) {
                ui.set_style(view, pane_style(place));
                pane.applied = Some(place);
            }
        }
    }

    /// Whether there is something to compare in the tab.
    pub(super) fn has_two(&self, ui: &Ui, id: TabId) -> bool {
        self.pairs.get(&id).and_then(|pane| ui.get::<PairView>(pane.view?)).is_some_and(PairView::has_two)
    }

    /// Whether a button of the toolbar is on.
    pub(super) fn is_on_in_pair(&self, ui: &Ui, id: TabId, tool: Tool) -> bool {
        let view = self.pairs.get(&id).and_then(|pane| ui.get::<PairView>(pane.view?));
        view.is_some_and(|view| match tool {
            Tool::Beside => view.mode() == PairMode::SideBySide,
            Tool::Swipe => view.mode() == PairMode::Swipe,
            Tool::Difference => view.mode() == PairMode::Difference,
            Tool::Checker => view.checkerboard,
            Tool::Grid => view.pixel_grid,
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;
    use crate::hidl_project::model::game2d::png::encode;
    use crate::vcs::SourceControlAction;
    use crate::vcs::test_repository::make;
    use crate::workspace::ExplorerFolderRequest;

    fn until(window: &mut Window, what: &str, done: impl Fn(&mut HexApp) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(app(window)) {
            assert!(Instant::now() < end, "{what}, {:?}", app(window).status_info().message);
            std::thread::sleep(Duration::from_millis(5));
            window.frame();
        }
    }

    fn shows(window: &mut Window, sizes: &str) {
        until(window, sizes, |app| {
            let info = app.previews_status_override();
            info.is_some_and(|(line, kind)| kind == "Image" && line.split("   ").next() == Some(sizes))
        });
    }

    fn title(window: &mut Window) -> String {
        app(window).editor.active_tab().map(|tab| tab.long_name()).unwrap_or_default()
    }

    #[test]
    fn the_change_of_an_image_is_shown_as_images_and_goes_along_with_the_file() {
        let (mut window, folder) = with_a_file("image-change");
        let project = folder.join("project");
        let write = |name: &str, bytes: Vec<u8>| {
            let path = project.join(name);
            fs::write(&path, bytes).expect("a file");
            path
        };
        let png = |width| encode(width, 4, |_, _| [200, 0, 0, 255]);
        let hero = write("hero.png", png(4));
        let model = write("model.glb", vec![0; 10]);
        make(&project, &[("main", "one", &[("main.rs", "one\n")])]);
        app(&mut window).vcs_attach(vec![project.clone()]);
        until(&mut window, "a status", |app| app.vcs.borrow().repositories().iter().any(|repo| repo.status.is_some()));
        let changes = |window: &mut Window, path: &Path| {
            let open = SourceControlAction::OpenDiff { repo: project.clone(), path: path.to_owned(), staged: false };
            app(window).vcs.borrow_mut().dispatch(open);
        };

        write("hero.png", png(8));
        changes(&mut window, &hero);
        shows(&mut window, "4 × 4 → 8 × 4");
        assert_eq!(title(&mut window), "hero.png (changes)");
        let hex = app(&mut window);
        let tab = hex.editor.active_tab().expect("a tab");
        assert!(tab.path().is_none() && tab.is_read_only() && !tab.is_dirty(), "the session has nothing to bring back");
        let id = tab.id();
        hex.dispatch(AppAction::RunCommand("preview.compare_difference".to_owned()));
        window.frame();
        let is_marked = |app: &mut HexApp| {
            app.previews_parts().is_some_and(|p| p.state.is_on_in_pair(p.ui, id, Tool::Difference))
        };
        assert!(is_marked(app(&mut window)));

        // Another program saves the image, and it's still looked at in the same way.
        write("hero.png", png(6));
        shows(&mut window, "4 × 4 → 6 × 4");
        assert!(is_marked(app(&mut window)));

        // What is no text and no image isn't shown as letters.
        write("model.glb", vec![0; 12]);
        changes(&mut window, &model);
        let said = "model.glb isn't a text file, so its changes can't be shown. It had 10 B and has 12 B now.";
        until(&mut window, said, |app| app.status_info().message == said);
        assert_eq!(title(&mut window), "hero.png (changes)");

        // Two images of the Explorer.
        let other = write("other.png", png(5));
        let request = ExplorerFolderRequest::Compare { first: other, second: hero };
        app(&mut window).workspace_handle_folder_request(request);
        shows(&mut window, "5 × 4 → 6 × 4");
        assert_eq!(title(&mut window), "other.png ↔ hero.png");
        app(&mut window).with_editor(|ed| ed.close_all(false));
        app(&mut window).mount_active_editor();
        window.frame();
        assert!(app(&mut window).previews_state.pairs.is_empty());
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
