//! Find generated cut bakes that no project file or retained editor revision uses.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use horizon::assets3d::cuts_in;
use horizon_text::TextDocument;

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
    checked: bool,
    error: Option<String>,
}

impl Files {
    pub(super) fn reviewing(&self) -> bool {
        self.review.is_some() || self.removing.is_some()
            || self.scanning.as_ref().is_some_and(|scan| scan.remove.is_some())
    }

    pub(super) fn refresh(&mut self) {
        self.refresh = true;
    }

    pub(super) fn lines(&self, lines: &mut Vec<Line>) {
        if let Some(why) = &self.error {
            lines.push(Line::Note(why.clone()));
        }
        if !self.checked {
            return;
        }
        let count = self.found.len();
        let size = cut_file_size(self.found.iter().map(|piece| piece.size).sum());
        let files = if count == 1 { "file" } else { "files" };
        lines.push(Line::Said(COUNT, format!("{count} unused cut {files} ({size})"), ""));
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
                buttons.push((REMOVE, format!("Remove {count} {files}"), "Remove the unused cut files listed here"));
            }
            lines.push(Line::Buttons(buttons));
        } else if count > 0 {
            lines.push(Line::Buttons(vec![(REVIEW, "Remove Unused Files\u{2026}".into(), "Review the files before removing them")]));
        }
    }
}

fn unused(root: &Path, retained: &[(String, String)], code: Vec<(String, TextDocument)>) -> Result<Vec<Piece>, String> {
    let folder = root.canonicalize().map_err(|why| why.to_string())?.join("ruins");
    match fs::symlink_metadata(&folder) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(why) => return Err(why.to_string()),
        Ok(_) if folder.canonicalize().ok().as_ref() != Some(&folder) =>
            return Err("Can't check cut files outside this project's ruins folder.".into()),
        Ok(_) => {}
    }
    let mut found = Vec::new();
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

    fn scan_cut_files(&mut self, code: Vec<(PathBuf, (u64, u64), Option<TextDocument>)>) -> bool {
        let Some(root) = self.project.clone() else { return false };
        let versions = self.cut_versions();
        let mut retained = BTreeSet::new();
        for document in self.cut_documents() {
            document.cut_file_references(|path, source| {
                let owner = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\', "/");
                retained.insert((owner, source.to_owned()));
            });
        }
        let retained: Vec<_> = retained.into_iter().collect();
        let code_versions = code.iter().map(|(path, key, _)| (path.clone(), *key)).collect();
        let (tell, result) = channel();
        let work = move || {
            let drafts = code.into_iter().filter_map(|(path, _, draft)| {
                let owner = path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
                Some((owner, draft?))
            }).collect();
            _ = tell.send(unused(&root, &retained, drafts));
        };
        let Some(state) = self.unused_cut_files() else { return false };
        let remove = state.removing.take();
        state.refresh = false;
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
        if state.scanning.is_some() {
            Some(false)
        } else if self.saves.shape_save.is_none()
            && (state.removing.is_some() || state.refresh || !state.checked && state.error.is_none())
        {
            Some(true)
        } else {
            None
        }
    }

    pub(crate) fn follow_unused_cut_files(
        &mut self,
        code: Vec<(PathBuf, (u64, u64), Option<TextDocument>)>,
    ) -> Option<f32> {
        let busy = self.saves.shape_save.is_some();
        let state = self.unused_cut_files()?;
        let Some(scanning) = &state.scanning else {
            if !busy && (state.removing.is_some() || state.refresh || !state.checked && state.error.is_none()) {
                return self.scan_cut_files(code).then_some(LOADING);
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
            state.refresh = true;
            if scan.remove.is_some() {
                state.error = Some("The scene changed. Review the unused files again.".into());
            }
            return Some(LOADING);
        }
        state.checked = true;
        if let Some(remove) = scan.remove {
            if !safe_folder(&root) {
                state.error = Some("The ruins folder has moved. Review the unused files again.".into());
                return Some(0.0);
            }
            let allowed: Vec<_> = remove.iter().filter(|piece| found.contains(piece)).collect();
            for piece in allowed {
                let file = root.join(&piece.path);
                let unchanged = file.symlink_metadata().is_ok_and(|meta| {
                    meta.is_file() && meta.len() == piece.size && meta.modified().ok() == Some(piece.written)
                });
                if unchanged && let Err(why) = fs::remove_file(&file) {
                    state.error = Some(format!("Can't remove {}: {why}", piece.path));
                    break;
                }
            }
            state.refresh = true;
        } else {
            state.found = found;
        }
        Some(0.0)
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use horizon::assets3d::{Cut, CutModel, CutsOf, Whole};
    use horizon::blockout3d::csg::BlockTree;
    use horizon::blockout3d::pieces::{Region, Removed};
    use horizon::blockout3d::{BlockShape, BlockSpec};
    use horizon_text::{TextEdit, TextPosition};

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
        let mut retained = Vec::new();
        scene.cut_file_references(|_, source| retained.push(("scenes/Main.scene.hor".into(), source.to_owned())));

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

        let authored = vec![("scenes/Code.scene.hor".into(), code), ("prefabs/Redo.prefab.hor".into(), redo)];
        let found = unused(root, &retained, authored).unwrap();
        assert_eq!(found.iter().map(|piece| piece.path.as_str()).collect::<Vec<_>>(), ["ruins/unused.glb"]);
    }
}
