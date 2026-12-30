//! Painted growth belongs to a scene document until it is saved. Undo records only the bricks a stroke touched.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use horizon::components3d::{GrowthFile3D, Growths3D, painted_parts};
use horizon::scene::World;
use horizon::surface::Patch;

use super::beside::{Beside, Written, write_whole};
use super::file_editor::project_file;
use super::listing::{Stamp, stamp};
use super::same_file;

#[derive(Clone)]
pub(super) struct GrowthPaint {
    pub paint: Arc<GrowthFile3D>,
    state: u64,
    saved: u64,
    written: Arc<Mutex<Option<Stamp>>>,
    outside: Option<Option<Stamp>>,
    epoch: u64,
    file: PathBuf,
}

impl GrowthPaint {
    fn is_current(&self) -> bool {
        self.state != self.saved || self.outside.is_none()
    }

    fn disk_changed(&self) -> bool {
        disk_stamp(&self.file) != *self.written.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone)]
pub(super) struct GrowthWrite {
    paint: Arc<GrowthFile3D>,
    written: Arc<Mutex<Option<Stamp>>>,
}

impl Beside for GrowthPaint {
    type What = GrowthWrite;

    const COPIES: &str = ".hex/growth";
    const NOTE: &str = "// growth painted and not saved: ";
    const ENDING: &str = ".growth";

    fn file(&self) -> &Path {
        &self.file
    }

    fn state(&self) -> u64 {
        self.state
    }

    fn what(&self) -> Self::What {
        GrowthWrite { paint: self.paint.clone(), written: self.written.clone() }
    }

    fn write(file: &Path, write: &Self::What) -> io::Result<()> {
        let before = *write.written.lock().unwrap_or_else(PoisonError::into_inner);
        let written = crate::editor::write_atomic_if(file, &write.paint.bytes(), |path| Ok(disk_stamp(path) == before))?;
        if !written {
            return Err(io::Error::other("the growth file changed outside Hex. Reload it or use Save As to keep these strokes"));
        }
        *write.written.lock().unwrap_or_else(PoisonError::into_inner) = disk_stamp(file);
        Ok(())
    }

    fn write_copy(copy: &Path, write: &Self::What) -> io::Result<()> {
        write_whole(copy, &write.paint.bytes())
    }

    fn remove_copy(copy: &Path) -> io::Result<()> {
        fs::remove_file(copy)
    }
}

#[derive(Clone, Default)]
pub(super) struct GrowthPaints(BTreeMap<String, GrowthPaint>);

#[derive(Clone)]
pub(super) struct GrownStroke {
    pub path: String,
    pub kind: String,
    pub patch: Patch,
    pub epoch: u64,
}

/// The version that an explicit Overwrite answer is allowed to replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrowthConflict {
    pub name: String,
    disk: Option<Stamp>,
}

impl GrowthPaints {
    pub fn get(&self, path: &str) -> Option<&Arc<GrowthFile3D>> {
        self.0.get(path).filter(|file| file.is_current()).map(|file| &file.paint)
    }

    pub fn edit_base(&self, path: &str, now: Option<Stamp>) -> Result<Option<&Arc<GrowthFile3D>>, String> {
        let Some(file) = self.0.get(path) else { return Ok(None) };
        if now != *file.written.lock().unwrap_or_else(PoisonError::into_inner) {
            if file.state != file.saved {
                return Err(format!("{path} changed outside Hex. Resolve the changes before painting again."));
            }
            if file.outside != Some(now) {
                return Err(format!("Wait for Hex to read the changed file {path}."));
            }
            return Ok(None);
        }
        Ok(self.get(path))
    }

    pub fn change(&mut self, name: &str, file: PathBuf, paint: Arc<GrowthFile3D>, state: u64, from: Option<Stamp>) -> u64 {
        let old = self.0.get(name).filter(|entry| entry.outside.is_none());
        let (saved, written, epoch) = old.map_or_else(|| (0, Arc::new(Mutex::new(from)), state), |old| (old.saved, old.written.clone(), old.epoch));
        self.0.insert(name.to_owned(), GrowthPaint { paint, state, saved, written, outside: None, epoch, file });
        epoch
    }

    pub fn can_finish(&self, path: &str, file: &Path, from: Option<Stamp>) -> bool {
        disk_stamp(file) == from || self.0.get(path).is_some_and(|paint| paint.outside.is_none() && !paint.disk_changed())
    }

    pub fn can_step(&self, stroke: &GrownStroke) -> bool {
        self.0.get(&stroke.path).is_some_and(|file| file.epoch == stroke.epoch && file.outside.is_none() && !file.disk_changed())
    }

    pub fn step(&mut self, stroke: &mut GrownStroke, state: u64) {
        if self.can_step(stroke) && let Some(file) = self.0.get_mut(&stroke.path) {
            let paint = Arc::make_mut(&mut file.paint).kinds.entry(stroke.kind.clone()).or_default();
            Arc::make_mut(paint).swap(&mut stroke.patch);
            file.state = state;
        }
    }

    pub fn unsaved<'a>(&'a self, source: &'a str) -> impl Iterator<Item = (&'a str, &'a GrowthPaint)> {
        self.0.iter().filter_map(move |(name, file)| (file.state != file.saved && source.contains(name)).then_some((name.as_str(), file)))
    }

    pub fn unsaved_file(&self, name: &str) -> Option<&GrowthPaint> {
        self.0.get(name).filter(|file| file.state != file.saved)
    }

    pub fn newest(&self) -> u64 {
        self.0.values().map(|file| file.state.max(file.saved)).max().unwrap_or_default()
    }

    pub fn now_on_disk(&mut self, written: &Written<GrowthPaint>) {
        for file in self.0.values_mut().filter(|file| file.file == written.file && Arc::ptr_eq(&file.written, &written.what.written)) {
            if file.state == file.saved {
                file.paint = written.what.paint.clone();
                file.state = written.state;
            }
            file.saved = written.state;
            file.outside = None;
        }
    }

    pub fn files_changed(&mut self, files: &[PathBuf], source: &str) -> bool {
        let mut conflict = false;
        for (name, file) in &mut self.0 {
            let names_file = |changed: &PathBuf| {
                changed == &file.file || (changed.file_name() == file.file.file_name()
                    && changed.parent().zip(file.file.parent()).is_some_and(|(from, to)| same_file(from, to)))
            };
            if files.iter().any(names_file) {
                let written = file.written.lock().unwrap_or_else(PoisonError::into_inner);
                let now = disk_stamp(&file.file);
                let outside = (now != *written).then_some(now);
                conflict |= outside.is_some() && outside != file.outside && file.state != file.saved && source.contains(name);
                file.outside = outside;
            }
        }
        conflict
    }

    pub fn take_reloaded(&mut self, mut ready: impl FnMut(&str, &Path) -> bool) -> Vec<String> {
        self.0.extract_if(.., |name, file| {
            file.state == file.saved && file.outside.is_some()
                && ready(name, &file.file) && file.outside == Some(disk_stamp(&file.file))
        }).map(|(name, _)| name).collect()
    }

    pub fn conflict(&self, name: &str) -> Option<GrowthConflict> {
        self.conflict_at(name, disk_stamp(&self.0.get(name)?.file))
    }

    pub fn conflict_at(&self, name: &str, disk: Option<Stamp>) -> Option<GrowthConflict> {
        let file = self.0.get(name).filter(|file| file.state != file.saved)?;
        (disk != *file.written.lock().unwrap_or_else(PoisonError::into_inner))
            .then(|| GrowthConflict { name: name.to_owned(), disk })
    }

    pub fn first_conflict(&self, source: &str) -> Option<GrowthConflict> {
        self.unsaved(source).find_map(|(name, _)| self.conflict(name))
    }

    pub fn answer(&mut self, conflict: &GrowthConflict, overwrite: bool) -> Option<PathBuf> {
        if self.conflict(&conflict.name).as_ref() != Some(conflict) {
            return None;
        }
        let file = self.0.get_mut(&conflict.name)?;
        let path = file.file.clone();
        if overwrite {
            *file.written.lock().unwrap_or_else(PoisonError::into_inner) = conflict.disk;
            file.outside = None;
        } else {
            self.0.remove(&conflict.name);
        }
        Some(path)
    }

    pub fn rename(&mut self, old: &str, new: &str, root: &Path, moved: bool) {
        if let Some(file) = self.0.remove(old) {
            let expected = if moved { *file.written.lock().unwrap_or_else(PoisonError::into_inner) } else { None };
            let written = Arc::new(Mutex::new(expected));
            self.0.insert(new.to_owned(), GrowthPaint { file: root.join(new), saved: 0, written, outside: None, ..file });
        }
    }

    /// Shows what is in this document in place of the files, except where a stroke is still in the hand.
    pub fn show(&self, world: &mut World, held: Option<&str>) {
        if !world.resources.contains::<Growths3D>() {
            return;
        }
        let mut shown = std::mem::take(world.resources.get_or_default::<Shown>());
        let growths = world.resources.get_or_default::<Growths3D>();
        shown.0.retain(|name, _| {
            if Some(name.as_str()) == held {
                return true;
            }
            let (path, _) = painted_parts(name);
            let remains = self.get(path).is_some();
            if !remains {
                growths.let_go(name);
            }
            remains
        });
        // The document's saved copy is authoritative until a different version is written externally. The
        // reader behind LookFiles3D can still hold the preceding paint, including while it reloads.
        for (path, file) in self.0.iter().filter(|(_, file)| file.is_current()) {
            for (kind, paint) in &file.paint.kinds {
                let name = painted_name(path, kind);
                if Some(name.as_str()) == held || shown.0.get(&name) == Some(&file.state) {
                    continue;
                }
                growths.paint(&name, file.paint.size, paint.clone(), None);
                shown.0.insert(name, file.state);
            }
        }
        *world.resources.get_or_default::<Shown>() = shown;
    }

    /// Invalidates the last overlay after a stroke temporarily painted in its place.
    pub fn release(world: &mut World, name: &str) {
        if let Some(growths) = world.resources.get_mut::<Growths3D>() {
            growths.let_go(name);
        }
        if let Some(shown) = world.resources.get_mut::<Shown>() {
            shown.0.remove(name);
        }
    }
}

#[derive(Default)]
struct Shown(HashMap<String, u64>);

pub(super) fn painted_name(path: &str, kind: &str) -> String {
    if kind.is_empty() { path.to_owned() } else { format!("{path}#{kind}") }
}

pub(super) fn is_growth_file(file: &Path) -> bool {
    file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("growth"))
}

pub(super) fn disk_stamp(file: &Path) -> Option<Stamp> {
    fs::metadata(file).ok().map(|about| stamp(&about))
}

/// Resolves a growth sidecar and rejects aliases to models or other project files.
pub(super) fn paint_file(root: &Path, name: &str) -> Result<PathBuf, String> {
    let relative = Path::new(name);
    let file = project_file(root, relative)?;
    if !is_growth_file(relative) || !is_growth_file(&file) {
        return Err("Choose a .growth file for painted growth.".into());
    }
    Ok(file)
}

pub(super) fn empty(size: f32) -> Arc<GrowthFile3D> {
    Arc::new(GrowthFile3D { size, kinds: BTreeMap::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_growth_requires_an_explicit_overwrite_after_an_outside_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wall.growth");
        let name = "wall.growth";
        let source = r#"painted: "wall.growth#moss""#;
        let base = empty(0.125);
        fs::write(&path, base.bytes()).unwrap();
        let mut growth = GrowthPaints::default();
        let brushed = empty(0.25);
        let epoch = growth.change(name, path.clone(), brushed.clone(), 1, disk_stamp(&path));
        let old = GrownStroke { path: name.into(), kind: "moss".into(), patch: Patch::default(), epoch };

        fs::write(&path, b"someone else's paint").unwrap();
        assert!(growth.files_changed(std::slice::from_ref(&path), source));
        assert!(!growth.files_changed(std::slice::from_ref(&path), source));
        assert!(!growth.can_step(&old));
        let pending = growth.unsaved(source).next().unwrap().1.what();
        assert!(GrowthPaint::write(&path, &pending).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"someone else's paint");

        let conflict = growth.first_conflict(source).unwrap();
        assert_eq!(growth.answer(&conflict, true), Some(path.clone()));
        GrowthPaint::write(&path, &pending).unwrap();
        assert_eq!(fs::read(path).unwrap(), brushed.bytes());
    }
}
