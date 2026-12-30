//! Find generated cut bakes that no project file or retained editor revision uses.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Instant, SystemTime};

use horizon::assets3d::cuts_in;

use crate::workspace::{TrashRecord, Workspace};
use super::super::super::document::FileChange;
use super::super::super::publish::{cut_file_size, unreferenced_cut_models};
use super::{EngineWorkspaceView, LOADING, Line, Part};

pub(super) const REVIEW: u8 = 102;
pub(super) const BACK: u8 = 103;
pub(super) const MORE: u8 = 104;
pub(super) const CANCEL: u8 = 105;
pub(super) const REMOVE: u8 = 106;
const COUNT: u8 = 107;
const PER_PAGE: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Piece {
    path: String,
    size: u64,
    written: SystemTime,
}

type Revisions = Vec<(PathBuf, u64)>;
type CutSources = Vec<(String, Arc<String>)>;
type CodeRevisions = Vec<(PathBuf, (u64, u64), Option<Vec<String>>)>;
const CHANGED_REVIEW: &str = "The scene changed. Review the unused files again.";

pub(in crate::engine) struct Trashed {
    files: Vec<TrashRecord>,
    error: Option<String>,
}

struct Scan {
    result: Receiver<Result<Vec<Piece>, String>>,
    versions: Revisions,
    code: Vec<(PathBuf, (u64, u64))>,
    remove: Option<Vec<Piece>>,
}

#[derive(Default)]
pub(super) struct Files {
    found: Vec<Piece>,
    scanning: Option<Scan>,
    page: usize,
    review: Option<Vec<Piece>>,
    removing: Option<Vec<Piece>>,
    refresh: bool,
    changed: Option<Instant>,
    trashing: bool,
    checked: bool,
    error: Option<String>,
}

impl Files {
    pub(super) fn reviewing(&self) -> bool {
        self.review.is_some() || self.removing.is_some() || self.trashing
            || self.scanning.as_ref().is_some_and(|scan| scan.remove.is_some())
    }

    pub(super) fn refresh(&mut self) {
        self.refresh = true;
        self.changed = Some(Instant::now());
    }

    fn ready(&self) -> bool {
        self.removing.is_some() || self.changed.is_none_or(|at| at.elapsed() >= super::REST)
    }

    fn needs_scan(&self) -> bool {
        self.removing.is_some() || self.refresh || !self.checked && self.error.is_none()
    }

    pub(super) fn lines(&self, lines: &mut Vec<Line>) {
        if let Some(why) = &self.error {
            lines.push(Line::Note(why.clone()));
        }
        if !self.checked {
            return;
        }
        if !self.reviewing() {
            if !self.found.is_empty() {
                lines.push(Line::Add(REVIEW, "Remove Unused Files\u{2026}", "Review cut files before moving them to the trash"));
            }
            return;
        }
        let pieces = self.review.as_deref().unwrap_or(&self.found);
        let count = pieces.len();
        let size = cut_file_size(pieces.iter().map(|piece| piece.size).sum());
        let files = if count == 1 { "file" } else { "files" };
        lines.push(Line::Said(COUNT, format!("{count} unused cut {files} ({size})"), ""));
        if self.trashing {
            lines.push(Line::Said(COUNT, "Moving files to the trash\u{2026}".into(), ""));
            return;
        }
        if self.removing.is_some() || self.scanning.as_ref().is_some_and(|scan| scan.remove.is_some()) {
            lines.push(Line::Note("Checking the listed files before removing them.".into()));
        } else if let Some(review) = &self.review {
            let count = review.len();
            for piece in review.iter().skip(self.page * PER_PAGE).take(PER_PAGE) {
                lines.push(Line::Note(piece.path.clone()));
            }
            let mut buttons = Vec::new();
            if self.page > 0 {
                buttons.push((BACK, "Previous".into(), "Show the previous files"));
            }
            if (self.page + 1) * PER_PAGE < count {
                buttons.push((MORE, "Next".into(), "Show the next files"));
            }
            if !buttons.is_empty() {
                lines.push(Line::Buttons(buttons));
            }
            let mut buttons = vec![(CANCEL, "Cancel".into(), "Keep the files")];
            if self.scanning.is_none() {
                let files = if count == 1 { "File" } else { "Files" };
                buttons.push((REMOVE, format!("Remove {count} {files}"), "Move the listed files to the trash"));
            }
            lines.push(Line::Buttons(buttons));
        }
    }
}

fn unused(
    root: &Path, retained: &CutSources, changes: &[Arc<[FileChange]>], code: Vec<(String, Vec<String>)>,
) -> Result<Vec<Piece>, String> {
    let folder = root.canonicalize().map_err(|why| why.to_string())?.join("ruins");
    match fs::symlink_metadata(&folder) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(why) => return Err(why.to_string()),
        Ok(_) if folder.canonicalize().ok().as_ref() != Some(&folder) =>
            return Err("Can't check cut files outside this project's ruins folder.".into()),
        Ok(_) => {}
    }
    let mut found = Vec::new();
    let history: Vec<_> = changes.iter().flat_map(|files| files.iter()).map(|file| {
        let owner = relative(root, &file.path);
        (owner, file.before.as_str(), file.after.as_str())
    }).collect();
    let retained = retained.iter().map(|(file, text)| (file.as_str(), text.as_str())).chain(
        history.iter().flat_map(|(file, before, after)| [(file.as_str(), *before), (file.as_str(), *after)]));
    for path in unreferenced_cut_models(root, retained, code)? {
        let entry = root.join(&path);
        let meta = entry.symlink_metadata().map_err(|why| why.to_string())?;
        if meta.is_file() && is_cut(&entry, meta.len()).map_err(|why| why.to_string())? {
            let written = meta.modified().map_err(|why| why.to_string())?;
            found.push(Piece { path, size: meta.len(), written });
        }
    }
    Ok(found)
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn trash_listed(
    root: &Path, remove: Vec<Piece>, found: &[Piece],
    trash: impl Fn(&Path) -> io::Result<TrashRecord>,
) -> Trashed {
    let mut result = Trashed { files: Vec::new(), error: None };
    if !safe_folder(root) {
        result.error = Some("The ruins folder has moved. Review the unused files again.".into());
        return result;
    }
    for piece in remove.iter().filter(|piece| found.contains(piece)) {
        let file = root.join(&piece.path);
        let unchanged = file.symlink_metadata().is_ok_and(|meta| {
            meta.is_file() && meta.len() == piece.size && meta.modified().ok() == Some(piece.written)
        });
        if unchanged {
            match trash(&file) {
                Ok(record) => result.files.push(record),
                Err(why) => {
                    result.error = Some(format!("Can't move {} to the trash: {why}", piece.path));
                    break;
                }
            }
        }
    }
    result
}

fn safe_folder(root: &Path) -> bool {
    let Ok(root) = root.canonicalize() else { return false };
    let folder = root.join("ruins");
    folder.canonicalize().ok().as_ref() == Some(&folder)
}

fn is_cut(path: &Path, len: u64) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let mut head = [0u8; 20];
    if len < head.len() as u64 {
        return Ok(false);
    }
    file.read_exact(&mut head)?;
    let json = u32::from_le_bytes(head[12..16].try_into().unwrap());
    if &head[..4] != b"glTF" || &head[16..] != b"JSON" || u64::from(json) > len - head.len() as u64 {
        return Ok(false);
    }
    let mut bytes = head.to_vec();
    file.take(u64::from(json)).read_to_end(&mut bytes)?;
    Ok(cuts_in(&bytes).is_some())
}

impl EngineWorkspaceView {
    fn cut_documents(&self) -> impl Iterator<Item = &super::Document> {
        self.document.iter().chain(self.open_documents.values()).chain(self.play_document.iter())
    }

    fn cut_versions(&self) -> Revisions {
        let mut versions: Revisions = self.cut_documents().map(|doc| (doc.path.clone(), doc.revision())).collect();
        versions.sort_unstable();
        versions
    }

    fn unused_cut_files(&mut self) -> Option<&mut Files> {
        let open = self.view3d.get_mut().as_mut()?.breaking.as_mut()?;
        open.region.active.then_some(&mut open.region.unused)
    }

    fn retained_cuts(&self, root: &Path) -> (CutSources, Vec<Arc<[FileChange]>>) {
        let mut retained = Vec::new();
        let mut changes = Vec::new();
        for document in self.cut_documents() {
            let owner = relative(root, &document.path);
            let (texts, files) = document.cut_file_snapshots();
            retained.extend(texts.into_iter().map(|text| (owner.clone(), text)));
            changes.extend(files);
        }
        (retained, changes)
    }

    fn scan_cut_files(&mut self, code: CodeRevisions) -> bool {
        let Some(root) = self.project.clone() else { return false };
        let versions = self.cut_versions();
        let (retained, changes) = self.retained_cuts(&root);
        let code_versions = code.iter().map(|(path, key, _)| (path.clone(), *key)).collect();
        let (tell, result) = channel();
        let work = move || {
            let drafts = code.into_iter().filter_map(|(path, _, draft)| {
                path.strip_prefix(&root).ok()?;
                Some((relative(&root, &path), draft?))
            }).collect();
            _ = tell.send(unused(&root, &retained, &changes, drafts));
        };
        let Some(state) = self.unused_cut_files() else { return false };
        let remove = state.removing.take();
        state.refresh = false;
        state.changed = None;
        match std::thread::Builder::new().name("hex-unused-cuts".into()).spawn(work) {
            Ok(_) => state.scanning = Some(Scan { result, versions, code: code_versions, remove }),
            Err(why) => state.error = Some(format!("Can't check cut files: {why}")),
        }
        true
    }

    pub(super) fn press_unused_cut_files(&mut self, part: Part) -> bool {
        let Some(state) = self.unused_cut_files() else { return false };
        match part {
            Part::Press(REVIEW) if !state.found.is_empty() => {
                state.error = None;
                state.review = Some(state.found.clone());
                state.page = 0;
            }
            Part::Press(BACK) => state.page = state.page.saturating_sub(1),
            Part::Press(MORE) if let Some(review) = &state.review => {
                state.page = (state.page + 1).min(review.len().saturating_sub(1) / PER_PAGE);
            }
            Part::Press(CANCEL) => state.review = None,
            Part::Press(REMOVE) if state.scanning.is_none() && let Some(files) = state.review.take() => {
                state.removing = Some(files);
            }
            _ => return false,
        }
        true
    }

    /// Whether to poll a scan or to start one with the open Code buffers.
    pub(crate) fn cut_files_check(&self) -> Option<bool> {
        let held = self.view3d.borrow();
        let open = held.as_ref()?.breaking.as_ref()?;
        if !open.region.active {
            return None;
        }
        let state = &open.region.unused;
        if state.scanning.is_some() || state.trashing {
            Some(false)
        } else if self.saves.shape_save.is_none() && state.needs_scan() {
            Some(state.ready())
        } else {
            None
        }
    }

    pub(crate) fn follow_unused_cut_files(&mut self, code: CodeRevisions) -> Option<f32> {
        let busy = self.saves.shape_save.is_some();
        let state = self.unused_cut_files()?;
        let Some(scanning) = &state.scanning else {
            if state.trashing {
                return Some(LOADING);
            }
            if !busy && state.needs_scan() {
                return (!state.ready() || self.scan_cut_files(code)).then_some(LOADING);
            }
            return None;
        };
        let checked = match scanning.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return Some(LOADING),
            Err(TryRecvError::Disconnected) => Err("Checking cut files ended early.".into()),
        };
        let scan = state.scanning.take().unwrap();
        let current = self.cut_versions();
        let root = self.project.clone()?;
        let state = self.unused_cut_files()?;
        let Ok(found) = checked else {
            state.error = checked.err();
            return Some(0.0);
        };
        let code: Vec<_> = code.into_iter().map(|(path, key, _)| (path, key)).collect();
        if scan.versions != current || scan.code != code || busy {
            state.refresh();
            if scan.remove.is_some() {
                state.error = Some(CHANGED_REVIEW.into());
            }
            return Some(LOADING);
        }
        state.checked = true;
        if state.error.as_deref() != Some(CHANGED_REVIEW) {
            state.error = None;
        }
        if let Some(remove) = scan.remove {
            let (tell, answer) = channel();
            let work = move || _ = tell.send(trash_listed(&root, remove, &found, Workspace::trash_in_hex));
            match std::thread::Builder::new().name("hex-trash-unused-cuts".into()).spawn(work) {
                Ok(_) => {
                    state.trashing = true;
                    self.cut_trash = Some(answer);
                    return Some(LOADING);
                }
                Err(why) => state.error = Some(format!("Can't move unused cut files to the trash: {why}")),
            }
        } else {
            state.found = found;
        }
        Some(0.0)
    }

    pub(crate) fn take_cut_trash(&mut self) -> (bool, Vec<TrashRecord>) {
        let Some(answer) = &self.cut_trash else { return (false, Vec::new()); };
        let result = match answer.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return (true, Vec::new()),
            Err(TryRecvError::Disconnected) => Trashed { files: Vec::new(), error: Some("Moving cut files to the trash ended early.".into()) },
        };
        self.cut_trash = None;
        if let Some(state) = self.unused_cut_files() {
            state.trashing = false;
            state.error = result.error;
            state.refresh();
        }
        (false, result.files)
    }

}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use horizon::assets3d::{Cut, CutModel, CutsOf, Whole};
    use horizon::blockout3d::csg::BlockTree;
    use horizon::blockout3d::pieces::{Region, Removed};
    use horizon::blockout3d::{BlockShape, BlockSpec};
    use horizon_text::{TextDocument, TextEdit, TextPosition};

    use super::*;

    #[test]
    fn unused_cuts_exclude_authored_references_and_scene_and_code_history() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("ruins")).unwrap();
        fs::create_dir(root.join("scenes")).unwrap();
        fs::create_dir(root.join("prefabs")).unwrap();
        let wall = BlockTree::new(BlockSpec { shape: BlockShape::Box, size: Vec3::new(3.0, 2.0, 0.3) }, "brick");
        let cut = Cut {
            region: Region {
                center: Vec3::new(1.5, 1.0, 0.0),
                size: Vec3::splat(1.4),
                removed: Removed::Vanish,
                ..Region::default()
            },
            ..Cut::default()
        };
        let recipe = CutsOf {
            of: Whole::Block(wall), cuts: vec![cut], repair: None, scale: Vec3::ONE, support_up: Vec3::Y,
        };
        let bytes = CutModel::new(root, &recipe).unwrap().bake().unwrap().bytes;
        for name in ["main", "prefab", "undo", "code", "redo", "kept", "unused"] {
            fs::write(root.join(format!("ruins/{name}.glb")), &bytes).unwrap();
        }
        fs::write(root.join("ruins/other.glb"), b"another model").unwrap();
        fs::write(root.join("project.hor"), r#"project { keep: ["ruins/k*.glb"] }"#).unwrap();
        let main = root.join("scenes/Main.scene.hor");
        let text = "scene 3d\nentity Wall { Mesh3D mesh { asset: \"ruins/main.glb#ruin\" } }\n";
        fs::write(&main, text).unwrap();
        fs::write(root.join("prefabs/Prop.prefab.hor"), "prefab 3d\nentity Prop { Mesh3D mesh { asset: \"ruins/prefab.glb\" } }").unwrap();

        let mut scene = super::super::Document::parse(main, text.to_owned()).unwrap();
        scene.change_text(text.replace("main.glb", "undo.glb")).unwrap();
        scene.change_text(text.to_owned()).unwrap();
        let (texts, files) = scene.cut_file_snapshots();
        let retained = texts.into_iter().map(|text| ("scenes/Main.scene.hor".into(), text)).collect();
        let line = r#"asset: "ruins/code.glb""#;
        let mut code = TextDocument::from_text(line);
        assert!(code.apply_edits(&[TextEdit {
            start: TextPosition::new(0, 0), end: TextPosition::new(0, line.len()), text: String::new(),
        }]));
        let mut redo = TextDocument::from_text("");
        assert!(redo.apply_edits(&[TextEdit {
            start: TextPosition::new(0, 0), end: TextPosition::new(0, 0), text: r#""ruins/redo.glb""#.into(),
        }]));
        redo.undo();

        let authored = [("scenes/Code.scene.hor", code), ("prefabs/Redo.prefab.hor", redo)].into_iter().map(|(name, document)| {
            let mut lines = Vec::new();
            document.visit_retained_lines(|line| lines.push(line.to_owned()));
            (name.to_owned(), lines)
        }).collect();
        let found = unused(root, &retained, &files, authored).unwrap();
        assert_eq!(found.iter().map(|piece| piece.path.as_str()).collect::<Vec<_>>(), ["ruins/unused.glb"]);
    }

    #[test]
    fn removal_trashes_only_the_unchanged_unreferenced_files() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let ruins = root.join("ruins");
        let trash = root.join("trash");
        fs::create_dir(&ruins).unwrap();
        fs::create_dir(&trash).unwrap();
        let piece = |name: &str| {
            let path = format!("ruins/{name}.glb");
            fs::write(root.join(&path), name.as_bytes()).unwrap();
            let meta = fs::metadata(root.join(&path)).unwrap();
            Piece { path, size: meta.len(), written: meta.modified().unwrap() }
        };
        let removable = piece("removable");
        let changed = piece("changed");
        let referenced = piece("referenced");
        fs::write(root.join(&changed.path), b"new data that changes the recorded size").unwrap();
        let found = [removable.clone(), changed.clone()];
        let removed = trash_listed(root, vec![removable.clone(), changed.clone(), referenced.clone()], &found, |path| {
            let to = trash.join(path.file_name().unwrap());
            fs::rename(path, &to)?;
            Ok(TrashRecord { original: path.to_path_buf(), trashed: to, info_file: None, is_dir: false })
        });
        assert!(removed.error.is_none());
        assert_eq!(removed.files.len(), 1);
        assert_eq!(fs::read(&removed.files[0].trashed).unwrap(), b"removable");
        assert!(!root.join(&removable.path).exists());
        assert!(root.join(&changed.path).is_file());
        assert!(root.join(&referenced.path).is_file());
    }

    #[test]
    fn starting_a_cut_file_scan_shares_eighty_large_undo_steps() {
        let root = Path::new("project");
        let source = format!("scene 3d\nentity Wall {{}}\n// {}\n", "model data ".repeat(48_000));
        let mut document = super::super::Document::parse(root.join("scenes/Main.scene.hor"), source).unwrap();
        for i in 0..80 {
            let before = document.source.clone();
            document.source.push_str(&format!("// revision {i}\n"));
            document.finish_edit(before);
        }
        let mut editor = EngineWorkspaceView::new();
        editor.document = Some(document);
        let began = Instant::now();
        let (first, _) = editor.retained_cuts(root);
        let took = began.elapsed();
        let (second, _) = editor.retained_cuts(root);
        assert_eq!(first.len(), 82);
        assert!(first.iter().skip(2).zip(second.iter().skip(2)).all(|((_, a), (_, b))| Arc::ptr_eq(a, b)));
        assert!(took < std::time::Duration::from_millis(16), "snapshot took {took:?}");
    }

}
