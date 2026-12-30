//! Painted growth belongs to a scene document until it is saved. Undo records only the bricks a stroke touched.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use horizon::components3d::{GrowthFile3D, Growths3D, painted_parts};
use horizon::scene::World;
use horizon::surface::Patch;

use super::beside::{Beside, Written, write_whole};
use super::file_editor::project_file;
use super::{modified, same_file};

#[derive(Clone)]
pub(super) struct GrowthPaint {
    pub paint: Arc<GrowthFile3D>,
    state: u64,
    saved: u64,
    written: Option<SystemTime>,
    outdated: bool,
    file: PathBuf,
}

impl GrowthPaint {
    fn is_current(&self) -> bool {
        self.state != self.saved || !self.outdated
    }
}

impl Beside for GrowthPaint {
    type What = Arc<GrowthFile3D>;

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
        self.paint.clone()
    }

    fn write(file: &Path, paint: &Self::What) -> io::Result<()> {
        write_whole(file, &paint.bytes())
    }

    fn write_copy(copy: &Path, paint: &Self::What) -> io::Result<()> {
        Self::write(copy, paint)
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
}

impl GrowthPaints {
    pub fn get(&self, path: &str) -> Option<&Arc<GrowthFile3D>> {
        self.0.get(path).filter(|file| file.is_current()).map(|file| &file.paint)
    }

    pub fn change(&mut self, name: &str, file: PathBuf, paint: Arc<GrowthFile3D>, state: u64) {
        let (saved, written, outdated) = self.0.get(name).map_or((0, None, false), |known| (known.saved, known.written, known.outdated));
        self.0.insert(name.to_owned(), GrowthPaint { paint, state, saved, written, outdated, file });
    }

    pub fn step(&mut self, stroke: &mut GrownStroke, state: u64) {
        if let Some(file) = self.0.get_mut(&stroke.path) {
            let paint = Arc::make_mut(&mut file.paint).kinds.entry(stroke.kind.clone()).or_default();
            Arc::make_mut(paint).swap(&mut stroke.patch);
            file.state = state;
        }
    }

    pub fn unsaved<'a>(&'a self, source: &'a str) -> impl Iterator<Item = (&'a str, &'a GrowthPaint)> {
        self.0.iter().filter_map(move |(name, file)| (file.state != file.saved && source.contains(name)).then_some((name.as_str(), file)))
    }

    pub fn newest(&self) -> u64 {
        self.0.values().map(|file| file.state.max(file.saved)).max().unwrap_or_default()
    }

    pub fn now_on_disk(&mut self, written: &Written<GrowthPaint>) {
        for file in self.0.values_mut().filter(|file| file.file == written.file) {
            if file.state == file.saved {
                file.paint = written.what.clone();
                file.state = written.state;
            }
            file.saved = written.state;
            file.written = modified(&file.file);
            file.outdated = false;
        }
    }

    pub fn files_changed(&mut self, files: &[PathBuf]) {
        for file in self.0.values_mut() {
            let names_file = |changed: &PathBuf| {
                changed == &file.file || (changed.file_name() == file.file.file_name()
                    && changed.parent().zip(file.file.parent()).is_some_and(|(from, to)| same_file(from, to)))
            };
            if files.iter().any(names_file) {
                file.outdated = modified(&file.file) != file.written;
            }
        }
    }

    pub fn rename(&mut self, old: &str, new: &str, root: &Path) {
        if let Some(file) = self.0.remove(old) {
            self.0.insert(new.to_owned(), GrowthPaint { file: root.join(new), saved: 0, ..file });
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
