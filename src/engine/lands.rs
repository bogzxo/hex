//! The heights of terrains while somebody sculpts them. They belong to the document that is open, as the
//! [`masks`](super::masks) of its grounds do: a stroke is a step of undo, and saving the scene saves them. Only the tiles are
//! written that are others than on the disk.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use horizon::components3d::{AssetPath, TerrainHeights3D};
use horizon::scene::World;
use horizon::terrain::{Area, Heights, Patch, TILE, read_tile, tile_name, tile_of_name, write_tile};

use super::beside::{Beside, Written, write_whole};

/// How many changes a terrain remembers for the view. Who has missed more gets all of it.
const CHANGES: usize = 64;

/// One terrain as it is sculpted.
#[derive(Clone)]
pub(super) struct Land {
    pub heights: Heights,
    /// Another number after each change.
    state: u64,
    /// The `state` its files have.
    saved: u64,
    /// What its files have.
    on_disk: Heights,
    folder: PathBuf,
    /// How its files were when they had `on_disk`.
    stamp: Stamp,
    /// When Hex last found its files written, or one of them gone because its ground is flat now.
    written: Option<SystemTime>,
    /// What the last changes were, each with the `state` before it.
    changes: VecDeque<(u64, Area)>,
}

/// How many tiles a folder has, and when the newest of them was written.
type Stamp = (usize, Option<SystemTime>);

fn stamp(folder: &Path) -> Stamp {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let tiles = files.filter(|file| file.file_name().to_str().and_then(tile_of_name).is_some());
    let times = tiles.map(|file| file.metadata().and_then(|about| about.modified()).ok());
    times.fold((0, None), |(count, newest), time| (count + 1, newest.max(time)))
}

/// When a folder with this `stamp` was last written. Its own time says when a file came or went.
fn written(folder: &Path, stamp: Stamp) -> Option<SystemTime> {
    stamp.1.max(super::modified(folder))
}

impl Land {
    pub fn is_saved(&self) -> bool {
        self.state == self.saved
    }

    /// Whether its files are others than it was read from or saved to, and nothing here would be lost.
    pub fn is_outdated(&self) -> bool {
        self.is_saved() && stamp(&self.folder) != self.stamp
    }

    fn change(&mut self, state: u64, area: Option<Area>) {
        let before = std::mem::replace(&mut self.state, state);
        match area {
            Some(area) => {
                self.changes.truncate(CHANGES - 1);
                self.changes.push_front((before, area));
            }
            None => self.changes.clear(),
        }
    }

    /// What is different since `state`, `None` if nobody knows.
    fn since(&self, state: u64) -> Option<Area> {
        let end = self.changes.iter().position(|(before, _)| *before == state)?;
        self.changes.iter().take(end + 1).map(|(_, area)| *area).reduce(|all, area| all.join(&area))
    }
}

/// The heights of a terrain, and those that its files have.
#[derive(Clone)]
pub(super) struct Both {
    now: Heights,
    on_disk: Heights,
}

impl Both {
    /// The tiles that the disk doesn't have like this, `None` for one that is flat now.
    fn new_tiles(&self) -> Vec<(glam::IVec2, Option<&[f32]>)> {
        let same = |at, tile: &[f32]| self.on_disk.tile(at).is_some_and(|old| old[..] == *tile);
        let new = self.now.tiles().filter(|(at, tile)| !same(*at, tile)).map(|(at, tile)| (at, Some(&tile[..])));
        let flat = self.on_disk.tiles().filter(|(at, _)| self.now.tile(*at).is_none()).map(|(at, _)| (at, None));
        new.chain(flat).collect()
    }
}

fn tile_bytes(heights: &[f32]) -> io::Result<Vec<u8>> {
    write_tile(heights).map_err(io::Error::other)
}

impl Beside for Land {
    type What = Both;
    const COPIES: &str = ".hex/terrain";
    const NOTE: &str = "// sculpted and not saved: ";
    const ENDING: &str = ".heights";

    fn file(&self) -> &Path {
        &self.folder
    }

    fn state(&self) -> u64 {
        self.state
    }

    fn what(&self) -> Both {
        Both { now: self.heights.clone(), on_disk: self.on_disk.clone() }
    }

    fn write(folder: &Path, both: &Both) -> io::Result<()> {
        for (at, tile) in both.new_tiles() {
            let file = folder.join(tile_name(at));
            match tile {
                Some(tile) => write_whole(&file, &tile_bytes(tile)?)?,
                None if file.exists() => fs::remove_file(&file)?,
                None => {}
            }
        }
        Ok(())
    }

    /// Only what the disk doesn't have, and flat ground as a tile of its own.
    fn write_copy(copy: &Path, both: &Both) -> io::Result<()> {
        fs::create_dir_all(copy)?;
        let flat = vec![0.0; (TILE * TILE) as usize];
        both.new_tiles().into_iter().try_for_each(|(at, tile)| write_whole(&copy.join(tile_name(at)), &tile_bytes(tile.unwrap_or(&flat))?))
    }

    fn remove_copy(copy: &Path) -> io::Result<()> {
        fs::remove_dir_all(copy)
    }
}

/// Lays the tiles in a folder over `heights`.
pub(super) fn read_over(heights: &mut Heights, folder: &Path) -> Result<(), String> {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name();
        let Some(at) = name.to_str().and_then(tile_of_name) else { continue };
        let bytes = fs::read(file.path()).map_err(|error| format!("Can't read {}: {error}", file.path().display()))?;
        heights.put_tile(at, read_tile(&bytes).map_err(|error| format!("Can't read {}: {error}", file.path().display()))?);
    }
    Ok(())
}

/// The terrains of a document that were sculpted since it was opened, by the path of their folder in the project.
#[derive(Clone, Default)]
pub(super) struct Lands(BTreeMap<String, Land>);

/// What a stroke has changed, to go back and forward.
#[derive(Clone)]
pub(super) struct Sculpted {
    pub path: String,
    pub patch: Patch,
}

impl Lands {
    pub fn get(&self, path: &str) -> Option<&Land> {
        self.0.get(path)
    }

    /// Takes up what the files in `folder` have, or a copy of a Hex before this one, which has other `heights`.
    pub fn open(&mut self, path: &str, folder: PathBuf, on_disk: Heights, heights: Option<Heights>, state: u64) {
        let (stamp, saved) = (stamp(&folder), if heights.is_some() { 0 } else { state });
        let heights = heights.unwrap_or_else(|| on_disk.clone());
        let written = written(&folder, stamp);
        self.0.insert(path.to_owned(), Land { heights, state, saved, on_disk, folder, stamp, written, changes: VecDeque::new() });
    }

    /// The metres from one height to the next, which are none of its files'.
    pub fn set_cell(&mut self, path: &str, cell: f32) {
        if let Some(land) = self.0.get_mut(path) {
            land.heights = land.heights.clone().with_cell(cell);
        }
    }

    /// Changes one, where `sculpt` says which of its corners it has changed.
    pub fn change(&mut self, path: &str, state: u64, sculpt: impl FnOnce(&mut Heights) -> Area) {
        if let Some(land) = self.0.get_mut(path) {
            let area = sculpt(&mut land.heights);
            if !area.is_empty() {
                land.change(state, Some(area));
            }
        }
    }

    /// Goes over a stroke again, or back over it, and leaves the other way in `sculpted`.
    pub fn step(&mut self, sculpted: &mut Sculpted, state: u64) {
        let Sculpted { path, patch } = sculpted;
        self.change(path, state, |heights| {
            heights.swap(patch);
            patch.area()
        });
    }

    /// Its folder is called something else now.
    pub fn rename(&mut self, old: &str, new: &str, root: &Path) {
        if let Some(mut land) = self.0.remove(old) {
            land.folder = root.join(new);
            self.0.insert(new.to_owned(), land);
        }
    }

    /// Lets one that is of another document's folder go into one of its own, where nothing is yet.
    pub fn move_to(&mut self, old: &str, new: &str, root: &Path) {
        self.rename(old, new, root);
        if let Some(land) = self.0.get_mut(new) {
            land.on_disk = Heights::new(land.heights.cell());
        }
    }

    /// Those that `source` names and whose files don't have them.
    pub fn unsaved<'a>(&'a self, source: &'a str) -> impl Iterator<Item = (&'a str, &'a Land)> {
        let all = self.0.iter().map(|(path, land)| (path.as_str(), land));
        all.filter(move |(path, land)| !land.is_saved() && source.contains(&format!("\"{path}\"")))
    }

    /// When the last of the files of the terrains that `source` names was written.
    pub fn written(&self, source: &str) -> Option<SystemTime> {
        let named = self.0.iter().filter(|(path, _)| source.contains(&format!("\"{path}\"")));
        named.filter_map(|(_, land)| land.written).max()
    }

    pub fn newest(&self) -> u64 {
        self.0.values().map(|land| land.state.max(land.saved)).max().unwrap_or_default()
    }

    /// Its files have what was `written`, which had this `state` in the document that was saved.
    pub fn now_on_disk(&mut self, written: &Written<Land>) {
        for land in self.0.values_mut().filter(|land| land.folder == written.file) {
            // Another scene with the same terrain, where nobody has sculpted since, goes along.
            if land.is_saved() && land.state != written.state {
                land.heights = written.what.now.clone();
                land.change(written.state, None);
            }
            land.on_disk = written.what.now.clone();
            (land.saved, land.stamp) = (written.state, stamp(&land.folder));
            land.written = self::written(&land.folder, land.stamp);
        }
    }

    /// Lets `world` show what is sculpted, until the files have it. Whether it shows something else than before.
    pub fn show(&self, world: &mut World) -> bool {
        let mut shown = std::mem::take(world.resources.get_or_default::<Shown>());
        if self.0.is_empty() && shown.0.is_empty() {
            return false;
        }
        let heights = world.resources.get_or_default::<TerrainHeights3D>();
        let mut is_new = false;
        shown.0.retain(|path, (_, is_saved)| {
            let is_there = self.0.contains_key(path);
            if !is_there && !*is_saved {
                // The document was closed without saving it.
                heights.put_back(&AssetPath::new(path));
                is_new = true;
            }
            is_there
        });
        for (path, land) in &self.0 {
            let (known, was_saved) = shown.0.insert(path.clone(), (land.state, land.is_saved())).unzip();
            // An agent changes the land and saves it while nobody looks, so a saved state can be new as well. Files that somebody
            // else has written since go before it.
            if known != Some(land.state) && !(known.is_none() && land.is_outdated()) {
                heights.sculpt(&AssetPath::new(path), &land.heights, known.and_then(|known| land.since(known)));
                is_new = true;
            }
            if land.is_saved() && (known != Some(land.state) || was_saved != Some(true)) {
                heights.let_go(&AssetPath::new(path));
            }
        }
        *world.resources.get_or_default::<Shown>() = shown;
        is_new
    }
}

/// Which state of each terrain a world shows, and whether its files had that already.
#[derive(Default)]
struct Shown(HashMap<String, (u64, bool)>);

#[cfg(test)]
mod tests {
    use glam::IVec2;

    use super::*;

    #[test]
    fn only_changed_tiles_are_written_and_flat_ones_go() {
        let folder = std::env::temp_dir().join(format!("hex-land-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let corner = |x: i32| Area::new(IVec2::new(x, 0), IVec2::new(x + 1, 1));
        let mut first = Heights::default();
        first.write(corner(0), &[1.0]);
        first.write(corner(TILE), &[2.0]);
        Land::write(&folder, &Both { now: first.clone(), on_disk: Heights::default() }).unwrap();
        assert_eq!(stamp(&folder).0, 2);

        let mut lands = Lands::default();
        let mut read = Heights::default();
        read_over(&mut read, &folder).unwrap();
        assert_eq!(read, first);
        lands.open("terrain/Test", folder.clone(), read, None, 1);
        assert!(lands.get("terrain/Test").unwrap().is_saved());
        lands.change("terrain/Test", 2, |heights| {
            heights.put_tile(IVec2::ZERO, vec![0.0; (TILE * TILE) as usize]);
            heights.write(corner(2 * TILE), &[3.0]);
            corner(0).join(&corner(2 * TILE))
        });
        let land = lands.get("terrain/Test").unwrap();
        assert_eq!(land.what().new_tiles().len(), 2, "the one in the middle is as it was");
        let copy = folder.with_extension("heights");
        Land::write_copy(&copy, &land.what()).unwrap();
        let mut back = first.clone();
        read_over(&mut back, &copy).unwrap();
        assert_eq!(back, land.heights, "a copy knows of flat ground too");

        let mut files = super::super::beside::Files::<Land>::default();
        files.save(land);
        let [written] = &files.ended(true)[..] else { panic!("one is written") };
        assert_eq!(written.result, Ok(()));
        lands.now_on_disk(written);
        assert!(lands.get("terrain/Test").unwrap().is_saved() && !lands.get("terrain/Test").unwrap().is_outdated());
        assert!(!folder.join(tile_name(IVec2::ZERO)).exists() && folder.join(tile_name(IVec2::new(2, 0))).exists());

        // A world that nobody has drawn since shows it all the same, and goes by the files from then on.
        let mut world = World::new();
        let path = AssetPath::new("terrain/Test");
        world.resources.get_or_default::<TerrainHeights3D>().sculpt(&path, &first, None);
        world.resources.get_or_default::<TerrainHeights3D>().let_go(&path);
        assert!(lands.show(&mut world) && !lands.show(&mut world));
        let shown = world.resources.get::<TerrainHeights3D>().unwrap().get(&path).unwrap();
        assert_eq!(shown, &lands.get("terrain/Test").unwrap().heights);
        // Saved and closed, it stays as the files have it.
        assert!(!Lands::default().show(&mut world));
        let shown = world.resources.get::<TerrainHeights3D>().unwrap().get(&path).unwrap();
        assert_eq!(shown, &lands.get("terrain/Test").unwrap().heights);
        let _ = fs::remove_dir_all(&folder);
        let _ = fs::remove_dir_all(&copy);
    }
}
