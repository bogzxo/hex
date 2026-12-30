//! `HexRS.app`, the commands in `~/.local/bin` and the trash of the user who runs this.
//!
//! The versions lie in Application Support, and the app in the folder for apps is only our small starter. It becomes the program of the version
//! that counts, so macOS shows one app, whatever version runs. An update leaves the app alone, as macOS may ask before one app changes another.
//! The starter lies as a whole app in the chosen folder too, and from there it is put into its place.

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::commands::{self, gone};
use super::{Entries, System};
use crate::earlier::{self, APP};

/// A folder beside the app in which the new one is made. Both are on one disk then and can change places at once.
const ASIDE: &str = ".hexrs-new";
/// The starter in the app.
const STARTER: &str = "Contents/MacOS/HexRS";
/// The files of our starter app, as `packaging/macos_app.sh` makes it.
const REMOVED: [&str; 4] = ["Contents/_CodeSignature/CodeResources", "Contents/Resources/HexRS.icns", "Contents/Info.plist", STARTER];

/// The part of the system that belongs to one user. A test has a folder of its own for it.
pub struct Macos {
    home: PathBuf,
    /// The folders for apps, the usual one first.
    places: Vec<PathBuf>,
}

impl Macos {
    /// The user who runs this.
    pub fn new() -> io::Result<Self> {
        let home = std::env::home_dir().filter(|home| home.is_absolute()).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME isn't set"))?;
        let places = vec!["/Applications".into(), home.join("Applications")];
        Ok(Self { home, places })
    }

    /// Our starter in one of the folders for apps.
    fn app(&self) -> Option<PathBuf> {
        self.places.iter().map(|place| place.join(APP)).find(|app| is_starter(app))
    }

    /// Puts the app of this folder into its place. A Hex from a disk image that is there stays until this one has run.
    fn put_app(&self, root: &Path) -> io::Result<()> {
        let new = root.join(APP);
        self.places.iter().for_each(|place| self.tidy(place));
        if let Some(app) = self.app() {
            return if same(&new, &app)? { Ok(()) } else { change_places(&new, &app).map(drop) };
        }
        if self.places.iter().any(|place| earlier::is_app(&place.join(APP))) {
            return Ok(());
        }
        let mut done = Ok(());
        for place in &self.places {
            // Whoever isn't an administrator has a folder of their own.
            done = fs::create_dir_all(place).and_then(|()| put_beside(&new, place)).and_then(|aside| fs::rename(aside.join(APP), place.join(APP)).and_then(|()| fs::remove_dir(aside)));
            if done.is_ok() {
                break;
            }
            self.tidy(place);
        }
        done
    }

    /// Takes away what a broken try has left beside the app.
    fn tidy(&self, place: &Path) {
        let aside = place.join(ASIDE);
        let app = aside.join(APP);
        if earlier::is_app(&app) {
            let _ = self.recycle(&app);
        } else {
            let _ = remove_starter(&app);
        }
        let _ = fs::remove_dir(&aside);
    }
}

impl System for Macos {
    fn free(&self, folder: &Path) -> io::Result<u64> {
        fs4::available_space(folder)
    }

    fn recycle(&self, path: &Path) -> Result<(), String> {
        #[cfg(not(feature = "testing"))]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            // The other way asks Finder, and macOS then asks the user whether it may.
            let mut trash = trash::TrashContext::default();
            trash.set_delete_method(DeleteMethod::NsFileManager);
            trash.delete(path).map_err(|error| error.to_string())
        }
        #[cfg(feature = "testing")]
        {
            let bin = self.home.join("recycled");
            let name = path.file_name().unwrap_or_default();
            fs::create_dir_all(&bin).and_then(|()| fs::rename(path, bin.join(name))).map_err(|error| error.to_string())
        }
    }

    fn enter(&self, entries: &Entries) -> Result<(), String> {
        let app = self.put_app(&entries.root).map_err(|error| format!("{APP}: {error}"));
        app.and(commands::link(&self.home, &entries.root, entries.search_path))
    }

    fn withdraw(&self, root: &Path) -> Result<(), String> {
        let app = self.app().map_or(Ok(()), |app| remove_starter(&app)).map_err(|error| format!("{APP}: {error}"));
        app.and(commands::link(&self.home, root, false))
    }

    fn installed(&self) -> Option<PathBuf> {
        self.app().and_then(|_| super::usual_root())
    }

    fn earlier(&self) -> Vec<PathBuf> {
        self.places.iter().map(|place| place.join(APP)).filter(|app| earlier::is_app(app)).collect()
    }

    fn earlier_endings(&self, _: &Path) -> Vec<String> {
        Vec::new()
    }

    /// The app of a disk image gives its place to the starter in one step and goes into the trash.
    fn withdraw_earlier(&self, app: &Path) -> Result<(), String> {
        let Some(place) = self.places.iter().find(|place| place.join(APP) == app).filter(|_| earlier::is_app(app)) else { return Ok(()) };
        let new = super::usual_root().map(|root| root.join(APP)).filter(|new| is_starter(new)).ok_or("the new app isn't there")?;
        let aside = change_places(&new, app).map_err(|error| format!("{}: {error}", app.display()))?;
        self.recycle(&aside.join(APP))?;
        let _ = fs::remove_dir(place.join(ASIDE));
        Ok(())
    }
}

/// Whether this app is our starter.
fn is_starter(app: &Path) -> bool {
    app.join(STARTER).is_file() && earlier::has_our_mark(app)
}

/// The files of an app with their paths in it. A link has no place in ours.
fn files(app: &Path) -> io::Result<Vec<PathBuf>> {
    fn walk(app: &Path, below: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(app.join(below))? {
            let (entry, path) = entry.map(|entry| (entry.file_type(), below.join(entry.file_name())))?;
            if entry?.is_dir() { walk(app, &path, found)? } else { found.push(path) }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(app, Path::new(""), &mut found)?;
    found.sort();
    Ok(found)
}

fn same(one: &Path, other: &Path) -> io::Result<bool> {
    let (files_of_one, files_of_other) = (files(one)?, files(other)?);
    Ok(files_of_one == files_of_other && files_of_one.iter().all(|file| fs::read(one.join(file)).ok().is_some_and(|bytes| fs::read(other.join(file)).ok() == Some(bytes))))
}

/// Copies an app into a folder of its own in this one, and gives back that folder.
fn put_beside(app: &Path, place: &Path) -> io::Result<PathBuf> {
    let aside = place.join(ASIDE);
    for file in files(app)? {
        let to = aside.join(APP).join(&file);
        fs::create_dir_all(to.parent().unwrap_or(&aside))?;
        fs::copy(app.join(&file), &to)?;
        fs::File::open(&to)?.sync_all()?;
    }
    Ok(aside)
}

/// Puts a copy of `new` at the place of `app` in one step. What was there is in the folder that is given back.
#[allow(unsafe_code)]
fn change_places(new: &Path, app: &Path) -> io::Result<PathBuf> {
    let aside = put_beside(new, app.parent().unwrap_or(app))?;
    let path = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other);
    let (from, to) = (path(&aside.join(APP))?, path(app)?);
    // SAFETY: Both are texts that end with a zero and live until the call is over, which keeps neither of them.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if is_starter(&aside.join(APP)) {
        remove_starter(&aside.join(APP))?;
        fs::remove_dir(&aside)?;
    }
    Ok(aside)
}

/// Deletes our starter, the innermost folders first. It has only files of ours, and with one more in it its folder stays.
fn remove_starter(app: &Path) -> io::Result<()> {
    for file in REMOVED {
        gone(fs::remove_file(app.join(file)))?;
    }
    for folder in ["Contents/_CodeSignature", "Contents/Resources", "Contents/MacOS", "Contents", ""] {
        gone(fs::remove_dir(app.join(folder)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLIST: &str = "<plist><dict><key>CFBundleIdentifier</key><string>games.horizon.hex</string></dict></plist>";

    fn world() -> (tempfile::TempDir, Macos, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("kim");
        let macos = Macos { places: vec![folder.path().join("Applications"), home.join("Applications")], home };
        fs::create_dir_all(&macos.places[0]).unwrap();
        let root = macos.home.join("HexRS Versions");
        starter(&root.join(APP), "1");
        (folder, macos, root)
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn starter(app: &Path, version: &str) {
        for (name, text) in [("Contents/Info.plist", PLIST), (STARTER, version), ("Contents/Resources/HexRS.icns", "a sun"), ("Contents/_CodeSignature/CodeResources", "signed")] {
            write(&app.join(name), text);
        }
    }

    fn image(app: &Path) {
        for (name, text) in [("Contents/Info.plist", PLIST), ("Contents/MacOS/hex-ide", "5.1.1"), ("Contents/Resources/LICENSE", "MIT")] {
            write(&app.join(name), text);
        }
    }

    fn entries(root: &Path) -> Entries {
        Entries { root: root.into(), version: "5.2.0".into(), kilobytes: 1, start_menu: true, desktop: false, search_path: false, files: true, images: false, explorer: false, endings: vec![] }
    }

    fn version(app: &Path) -> String {
        fs::read_to_string(app.join(STARTER)).unwrap()
    }

    #[test]
    fn the_app_is_put_into_its_place_replaced_and_taken_away() {
        let (_folder, macos, root) = world();
        let app = macos.places[0].join(APP);
        macos.enter(&entries(&root)).unwrap();
        assert_eq!((version(&app).as_str(), macos.app()), ("1", Some(app.clone())));
        starter(&root.join(APP), "2");
        macos.enter(&entries(&root)).unwrap();
        assert_eq!(version(&app), "2");
        // Somebody has moved it.
        fs::create_dir_all(&macos.places[1]).unwrap();
        fs::rename(&app, macos.places[1].join(APP)).unwrap();
        macos.enter(&entries(&root)).unwrap();
        assert!(!app.exists() && macos.app() == Some(macos.places[1].join(APP)));
        macos.withdraw(&root).unwrap();
        assert!(macos.places.iter().all(|place| fs::read_dir(place).unwrap().next().is_none()));
    }

    #[test]
    fn the_app_of_a_disk_image_stays_until_it_is_replaced() {
        let (_folder, macos, root) = world();
        let app = macos.places[0].join(APP);
        image(&app);
        assert_eq!((macos.earlier(), macos.installed()), (vec![app.clone()], None));
        macos.enter(&entries(&root)).unwrap();
        macos.withdraw(&root).unwrap();
        assert!(earlier::is_app(&app) && !macos.places[1].exists(), "it was touched");
        // As if the power had gone right after the two had changed places.
        change_places(&root.join(APP), &app).unwrap();
        assert!(is_starter(&app) && earlier::is_app(&macos.places[0].join(ASIDE).join(APP)));
        macos.enter(&entries(&root)).unwrap();
        assert!(!macos.places[0].join(ASIDE).exists() && earlier::is_app(&macos.home.join("recycled").join(APP)));
    }

    #[test]
    fn an_app_of_somebody_else_is_never_touched() {
        let (_folder, macos, root) = world();
        let app = macos.places[0].join(APP);
        write(&app.join("Contents/Info.plist"), "<plist><dict><key>CFBundleIdentifier</key><string>org.other</string></dict></plist>");
        write(&app.join(STARTER), "other");
        assert!(macos.earlier().is_empty() && macos.app().is_none());
        let _ = macos.enter(&entries(&root));
        macos.withdraw(&root).unwrap();
        assert_eq!(version(&app), "other");
    }
}
