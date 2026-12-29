//! The grounds that a new terrain begins with: grass, an earth path, rock on what is steep, and the floor of a forest. Their
//! textures lie in a folder of this computer, so nothing is downloaded, and those that a project lacks are copied into it.

use std::path::{Path, PathBuf};

/// Where they lie in a project, below the folder of its assets.
const IN_PROJECT: &str = "textures/grounds";
/// Which field of a layer takes which file.
const MAPS: [(&str, &str); 4] = [("base_color_map", "color"), ("normal_map", "normal"), ("orm_map", "orm"), ("height_map", "height")];

/// A layer of a new terrain: its name, how its files begin, and its other fields.
type Ground = (&'static str, &'static str, &'static [&'static str]);
const GROUNDS: [Ground; 4] = [
    ("grass", "grass", &["tile_size: 2", "variation: 0.7"]),
    ("earth", "earth_path", &["paint: red", "tile_size: 3.2", "variation: 0.4", "height: 1.5"]),
    ("rock", "rock_steep", &["paint: green", "slope_min: 36deg", "tile_size: 8", "variation: 0.5"]),
    ("forest", "forest_floor", &["paint: blue", "tile_size: 3", "variation: 0.5", "height: 1.5"]),
];

/// `HEX_GROUNDS` says where the textures are, and otherwise they are in `grounds` beside the program, on macOS in `Contents/Resources`.
pub(super) fn folder() -> PathBuf {
    std::env::var_os("HEX_GROUNDS").filter(|path| !path.is_empty()).map_or_else(beside, PathBuf::from)
}
#[cfg(not(test))]
fn beside() -> PathBuf {
    horizon::desktop::PlatformPaths::program().map_or_else(|_| "grounds".into(), |program| program.join("grounds"))
}
/// Nobody who runs the tests needs the real ones, so each is a small gray square there.
#[cfg(test)]
fn beside() -> PathBuf {
    static FLAT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let make = || {
        let folder = std::env::temp_dir().join(format!("hex-flat-grounds-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder for the textures");
        for (ground, (_, map)) in GROUNDS.iter().flat_map(|ground| MAPS.map(|map| (ground, map))) {
            std::fs::write(folder.join(file(ground, map)), include_bytes!("grounds3d/flat.jpg")).expect("a texture");
        }
        folder
    };
    FLAT.get_or_init(make).clone()
}

fn file(ground: &Ground, map: &str) -> String {
    format!("{}_{map}.jpg", ground.1)
}

/// Copies what `root` hasn't got yet, and leaves every file that is there as it is. The error says in a sentence what is missing.
pub(super) fn bring(from: &Path, root: &Path) -> Result<(), String> {
    let files: Vec<String> = GROUNDS.iter().flat_map(|ground| MAPS.map(|(_, map)| file(ground, map))).collect();
    // All or nothing, or a layer would name a texture that nobody has.
    if let Some(missing) = files.iter().find(|name| !from.join(name).is_file()) {
        let plain = "new terrains use plain colors. Set HEX_GROUNDS to the folder of the ground textures.";
        return Err(format!("{} not found, {plain}", from.join(missing).display()));
    }
    let to = root.join(IN_PROJECT);
    let copy = || -> std::io::Result<()> {
        std::fs::create_dir_all(&to)?;
        // Whose work they are goes along with them.
        for name in files.iter().map(String::as_str).chain(["SOURCES.md"]) {
            let (old, new) = (from.join(name), to.join(name));
            if old.is_file() && !new.exists() {
                // Under its own name only once it is whole.
                let half = to.join(format!("{name}.part"));
                std::fs::copy(&old, &half)?;
                std::fs::rename(&half, &new)?;
            }
        }
        Ok(())
    };
    copy().map_err(|why| format!("Can't copy the ground textures to {}: {why}. The new terrain uses plain colors.", to.display()))
}

/// The head and the fields of each layer.
pub(super) fn layers() -> Vec<(String, Vec<String>)> {
    let fields = |ground: &Ground| {
        let maps = MAPS.map(|(field, map)| format!("{field}: \"{IN_PROJECT}/{}\"", file(ground, map)));
        ground.2.iter().map(|field| (*field).to_owned()).chain(maps).collect()
    };
    GROUNDS.iter().map(|ground| (format!("TerrainLayer3D {}", ground.0), fields(ground))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_gets_the_textures_it_lacks_and_keeps_its_own() {
        let home = std::env::temp_dir().join(format!("hex-grounds-{}", std::process::id()));
        let (from, root) = (home.join("from"), home.join("project"));
        std::fs::create_dir_all(&from).unwrap();
        let why = bring(&from, &root).unwrap_err();
        assert!(why.contains("grass_color.jpg") && why.contains("plain colors") && why.contains("HEX_GROUNDS"), "{why}");
        assert!(!root.exists(), "nothing is copied when something is missing");

        let named: Vec<String> = layers().iter().flat_map(|(_, fields)| fields.clone()).filter_map(|field| {
            let path = field.split_once("_map: \"")?.1.strip_suffix('"')?.to_owned();
            Some(path)
        }).collect();
        assert_eq!(named.len(), 16);
        for path in &named {
            let name = Path::new(path).file_name().unwrap();
            std::fs::write(from.join(name), path).unwrap();
        }
        let own = root.join(&named[0]);
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "changed by hand").unwrap();
        bring(&from, &root).unwrap();
        for path in &named[1..] {
            assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), *path);
        }
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "changed by hand");
        std::fs::remove_dir_all(home).unwrap();
    }
}
