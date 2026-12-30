//! Packs a release. It writes the downloads and the list. The signature comes afterwards, see `keys`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};
use zstd::stream::write::Encoder;

use crate::list::{Entry, List, Module, Notes, Pack};
use crate::earlier;
use crate::names::{Digest, Name};
use crate::source::Source;

/// Files that are smaller than this share a download with others of their module.
const SMALL: u64 = 256 * 1024;

/// What goes into a release.
pub struct Recipe {
    /// The system, see [`PLATFORM`](crate::list::PLATFORM).
    pub platform: String,
    /// Higher than that of every list before.
    pub serial: u64,
    /// The version.
    pub version: Name,
    /// The day, such as 2027-01-03.
    pub date: String,
    /// The change log.
    pub notes: Vec<Notes>,
    /// Which program each starter starts.
    pub starts: BTreeMap<String, Name>,
    /// The modules. Sizes and checksums of their files are filled in.
    pub modules: Vec<(Module, Vec<Item>)>,
    /// 1 to 19. More is smaller and slower.
    pub level: i32,
}

/// A file for a release.
pub struct Item {
    /// Its place in the version, or in the chosen folder if it is a starter.
    pub name: Name,
    /// Where it is now.
    pub from: PathBuf,
    /// It is a starter.
    pub top: bool,
    /// It is a program.
    pub run: bool,
}

/// Packs a release into this folder and gives back its list. `older` has earlier releases, each with the folder of its files, for which only
/// the changes are packed too.
pub fn make(recipe: Recipe, older: &[(List, PathBuf)], to: &Path) -> io::Result<List> {
    fs::create_dir_all(to)?;
    may_be_published(to)?;
    let (mut modules, mut packs, mut packed) = (Vec::new(), Vec::new(), HashSet::new());
    let mut places: HashMap<Digest, PathBuf> = HashMap::new();
    for (mut module, items) in recipe.modules {
        let mut small = Vec::new();
        for item in items {
            let (size, sha256) = (fs::metadata(&item.from)?.len(), Digest::of(&fs::read(&item.from)?));
            places.insert(sha256, item.from);
            if packed.insert(sha256) {
                if size < SMALL {
                    small.push(sha256);
                } else {
                    packs.extend(pack(&places, vec![sha256], None, recipe.level, u64::MAX, to)?);
                }
            }
            module.files.push(Entry { name: item.name, size, sha256, top: item.top, run: item.run });
        }
        if !small.is_empty() {
            packs.extend(pack(&places, small, None, recipe.level, u64::MAX, to)?);
        }
        modules.push(module);
    }
    let mut known = HashSet::new();
    for (list, folder) in older {
        for entry in modules.iter().flat_map(|module: &Module| &module.files).filter(|entry| entry.size >= SMALL) {
            let old = list.modules.iter().flat_map(|module| &module.files).find(|old| old.kept() == entry.kept() && old.sha256 != entry.sha256);
            let Some(old) = old.filter(|old| known.insert((old.sha256, entry.sha256))) else { continue };
            let whole = packs.iter().find(|pack| pack.from.is_none() && pack.files == [entry.sha256]).map_or(u64::MAX, |pack| pack.size);
            packs.extend(pack(&places, vec![entry.sha256], Some((old.sha256, &old.kept().under(folder))), recipe.level, whole / 4 * 3, to)?);
        }
    }
    Ok(List {
        format: 1,
        program: "hexrs".into(),
        platform: recipe.platform,
        serial: recipe.serial,
        version: recipe.version,
        date: recipe.date,
        notes: recipe.notes,
        starts: recipe.starts,
        modules,
        packs,
    })
}

/// The tag of a release, or nothing if the version isn't three plain numbers. Hex up to 4.0.9 looks at the tag of the release that GitHub
/// calls the latest one, and stops with an error if it is anything else.
pub fn tag(version: &Name) -> Option<String> {
    let parts: Vec<_> = version.as_str().split('.').collect();
    let plain = parts.len() == 3 && parts.iter().all(|part| (1..=5).contains(&part.len()) && part.bytes().all(|sign| sign.is_ascii_digit()));
    plain.then(|| format!("v{version}"))
}

/// The names under which Hex up to 4.0.9 looks for its update, for the systems that this Hex runs on. A Mac asks for the version too, and
/// deletes the old program before ours runs, so its name comes in here when that was tried there.
pub const PACKAGES: [&str; 1] = ["Hex-win-x64.zip"];

/// Writes the package that Hex up to 4.0.9 takes for its update. It has our installer with everything in it under the name of the earlier
/// one, and the starter without a terminal under the name of the earlier program, for those who put the package in its place.
pub fn package(installer: &Path, starter: &Path, to: &Path) -> io::Result<PathBuf> {
    if Source::attached_to(installer).is_none() {
        // The earlier Hex could be gone before anybody notices that there is no network.
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} has no downloads in it", installer.display())));
    }
    let path = to.join(PACKAGES[0]);
    let mut zip = ZipWriter::new(File::create(&path)?);
    for (name, from) in in_package().iter().zip([starter, installer]) {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored).unix_permissions(0o755);
        zip.start_file(name, options)?;
        io::copy(&mut File::open(from)?, &mut zip)?;
    }
    zip.finish()?.sync_all()?;
    Ok(path)
}

/// The two files of a package, with the folder in which everything has to be.
fn in_package() -> [String; 2] {
    [format!("Hex/{}", earlier::PROGRAM), format!("Hex/installer/{}", earlier::INSTALLER)]
}

/// Whether a file is a package of ours and not one of an earlier Hex, by what is in it.
fn is_package(path: &Path) -> bool {
    let look = || -> Option<bool> {
        let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
        let names: Vec<_> = zip.file_names().filter_map(|name| Some(name.ok()?.into_owned())).collect();
        let plain = (0..zip.len()).all(|at| zip.by_index(at).is_ok_and(|file| file.is_file() && file.compression() == CompressionMethod::Stored));
        let (at, size) = zip.by_name(&in_package()[1]).ok().map(|file| (file.data_start(), file.size()))?;
        Some(names == in_package() && plain && crate::source::has_downloads(path, at?, size))
    };
    look().unwrap_or(false)
}

/// Refuses a folder with files that Hex up to 4.0.9 would take for an update of itself, and that aren't one that we made for that.
pub fn may_be_published(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        if (lower.starts_with("hex-") || lower.ends_with(".zip")) && !(PACKAGES.contains(&name.as_str()) && is_package(&entry.path())) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{name} can't be published, earlier versions of Hex would take it for their update")));
        }
    }
    Ok(())
}

/// Refuses a release that Hex up to 4.0.9 can't use. Only one that this lets through may be the one that GitHub calls the latest.
pub fn may_be_the_latest(version: &Name, folder: &Path) -> io::Result<()> {
    may_be_published(folder)?;
    let missing: Vec<_> = PACKAGES.into_iter().filter(|name| !folder.join(name).is_file()).collect();
    let refused = |why: String| Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    match tag(version) {
        None => refused(format!("{version} isn't three plain numbers")),
        Some(_) if !missing.is_empty() => refused(format!("{} not found", missing.join(", "))),
        Some(_) => Ok(()),
    }
}

/// Packs files one after the other. The name of the download is the beginning of its checksum, so no release ever changes one of another. If
/// it isn't smaller than `most`, there is none.
fn pack(places: &HashMap<Digest, PathBuf>, files: Vec<Digest>, from: Option<(Digest, &Path)>, level: i32, most: u64, to: &Path) -> io::Result<Option<Pack>> {
    let old = from.map(|(_, path)| fs::read(path)).transpose()?.unwrap_or_default();
    let whole: u64 = files.iter().map(|file| fs::metadata(&places[file]).map(|about| about.len())).sum::<io::Result<u64>>()?;
    let new = to.join("pack.new");
    let mut out = if from.is_some() { Encoder::with_ref_prefix(File::create(&new)?, level, &old)? } else { Encoder::new(File::create(&new)?, level)? };
    out.include_checksum(true)?;
    if whole > 1 << 20 || from.is_some() {
        out.long_distance_matching(true)?;
        // A patch has to see the whole old file from the end of the new one.
        out.window_log((whole + old.len() as u64).next_power_of_two().ilog2().clamp(20, 30))?;
    }
    for file in &files {
        io::copy(&mut File::open(&places[file])?, &mut out)?;
    }
    out.finish()?.flush()?;
    let size = fs::metadata(&new)?.len();
    // This is decided before it has its name. A patch that saves nothing can have the same bytes as the whole file.
    if size >= most {
        fs::remove_file(new)?;
        return Ok(None);
    }
    let sha256 = Digest::of(&fs::read(&new)?);
    let address = format!("{}.zst", &sha256.to_string()[..24]);
    fs::rename(new, to.join(&address))?;
    Ok(Some(Pack { address, size, sha256, files, from: from.map(|(digest, _)| digest) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::PLATFORM;

    fn release(serial: u64, files: &Path, to: &Path, older: &[(List, PathBuf)]) -> List {
        let module = Module { id: "hexrs".into(), name: String::new(), about: String::new(), needs: vec![], always: true, restart: false, files: vec![] };
        let item = |name: &str| Item { name: Name::new(name).unwrap(), from: files.join(name), top: false, run: false };
        let modules = vec![(module, vec![item("same.dat"), item("small.dat"), item("large.dat")])];
        make(Recipe { platform: PLATFORM.into(), serial, version: Name::new(format!("5.0.{serial}")).unwrap(), date: String::new(), notes: vec![], starts: BTreeMap::new(), modules, level: 1 }, older, to).unwrap()
    }

    #[test]
    fn a_patch_is_kept_only_if_it_saves_something_and_the_whole_file_is_always_there() {
        let folder = tempfile::tempdir().unwrap();
        let noise = |seed: u64| -> Vec<u8> { (0..400_000_u64).flat_map(|at| Digest::of(&(seed, at / 32).0.wrapping_add(at / 32 * 1000).to_le_bytes()).0[at as usize % 32..].first().copied()).collect() };
        let (old, new, to) = (folder.path().join("old"), folder.path().join("new"), folder.path().join("to"));
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        // One file stays, one has a few other bytes, and one is another file altogether.
        let (same, large) = (noise(1), noise(2));
        let mut changed = same.clone();
        changed[200_000] ^= 1;
        for (folder, files) in [(&old, [&same, &same, &large]), (&new, [&same, &changed, &noise(3)])] {
            for (name, bytes) in ["same.dat", "small.dat", "large.dat"].iter().zip(files) {
                fs::write(folder.join(name), bytes).unwrap();
            }
        }
        let first = release(1, &old, &to, &[]);
        let second = release(2, &new, &to, &[(first, old.clone())]);
        let patches: Vec<_> = second.packs.iter().filter(|pack| pack.from.is_some()).collect();
        assert_eq!(patches.len(), 1, "{patches:?}");
        assert!(patches[0].files == [Digest::of(&changed)] && patches[0].size < 2000, "{patches:?}");
        for pack in &second.packs {
            assert_eq!(Digest::of(&fs::read(to.join(&pack.address)).unwrap()), pack.sha256);
        }
        assert!(!to.join("pack.new").exists());
    }

    #[test]
    fn nothing_is_published_that_an_earlier_hex_takes_for_its_update() {
        let folder = tempfile::tempdir().unwrap();
        for good in ["HexRS-Setup.exe", "HexRS-5.0.0-offline.exe", "HexRS-5.0.0-macos-arm64.dmg", "stable.json", "stable.json.minisig", "0a1b.zst"] {
            fs::write(folder.path().join(good), "").unwrap();
        }
        may_be_published(folder.path()).unwrap();
        for bad in ["Hex-win-x64.zip", "hex-WIN-x64.ZIP", "Hex-linux-x64.zip", "Hex-5.0.0-macos-arm64.zip", "Hex-Setup-win-x64.exe", "HexRS-5.0.0-macos-arm64.zip"] {
            let path = folder.path().join(bad);
            fs::write(&path, "").unwrap();
            assert!(may_be_published(folder.path()).is_err(), "{bad} went through");
            let recipe = Recipe { platform: PLATFORM.into(), serial: 1, version: Name::new("5.0.0").unwrap(), date: String::new(), notes: vec![], starts: BTreeMap::new(), modules: vec![], level: 1 };
            assert!(make(recipe, &[], folder.path()).is_err(), "{bad} was packed");
            fs::remove_file(path).unwrap();
        }
        for (version, expected) in [("5.0.0", Some("v5.0.0")), ("5.10.12", Some("v5.10.12")), ("5.0", None), ("5.0.0.1", None), ("5.0.0-2", None), ("5.0.x", None), ("5..1", None)] {
            assert_eq!(tag(&Name::new(version).unwrap()).as_deref(), expected, "{version}");
        }
    }

    #[test]
    fn only_a_whole_package_of_ours_goes_out_under_the_earlier_name() {
        let folder = tempfile::tempdir().unwrap();
        let (to, installer, starter) = (folder.path().join("to"), folder.path().join("setup.exe"), folder.path().join("start.exe"));
        let version = Name::new("5.0.0").unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(&starter, "starter").unwrap();
        fs::write(&installer, "installer").unwrap();
        assert!(may_be_the_latest(&version, &to).is_err(), "nobody with an earlier Hex could update");
        assert!(package(&installer, &starter, &to).is_err(), "it would need a network");
        assert!(!to.join(PACKAGES[0]).exists());
        crate::source::attach_nothing(&installer).unwrap();
        let path = package(&installer, &starter, &to).unwrap();
        may_be_the_latest(&version, &to).unwrap();
        let mut zip = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        io::copy(&mut zip.by_name(&in_package()[1]).unwrap(), &mut bytes).unwrap();
        assert_eq!(bytes, fs::read(&installer).unwrap());
        // The files of an earlier Hex, one file more, and half of ours.
        let write = |files: &[(&str, &[u8])]| {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            for (name, bytes) in files {
                zip.start_file(*name, SimpleFileOptions::default().compression_method(CompressionMethod::Stored)).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        };
        let [program, setup] = &in_package();
        write(&[(program, b"starter"), (setup, &bytes)]);
        may_be_published(&to).unwrap();
        for bad in [&[(program.as_str(), &b"starter"[..]), (setup, b"installer")][..], &[(program, b"starter"), (setup, &bytes), ("Hex/notes.txt", b"")], &[(setup, &bytes)]] {
            write(bad);
            assert!(may_be_published(&to).is_err());
        }
        fs::write(&path, &fs::read(&installer).unwrap()[..5]).unwrap();
        assert!(may_be_published(&to).is_err());
    }
}
