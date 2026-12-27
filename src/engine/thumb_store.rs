//! Thumbnails that took a while to make. They are kept in the folder of Hex, never in the project, so a folder is full of them
//! at once when it is opened the next time.

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use horizon::desktop::encode_png_rgba;
use horizon_graphics::{Filter, Image};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One more whenever they are drawn in another way, so that the old ones are made again.
const DRAWN: u32 = 1;
/// More than that aren't kept. One takes some 40 KB.
const MOST: usize = 4000;
const ENDING: &str = "thumb";

/// A file as it was when the thumbnail was made of it. One that was missing has no time and no size.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Source {
    path: PathBuf,
    /// In nanoseconds since 1970.
    written: u64,
    size: u64,
}

impl Source {
    fn now(path: PathBuf) -> Self {
        let about = std::fs::metadata(&path).ok();
        let written = about.as_ref().and_then(|file| file.modified().ok()?.duration_since(UNIX_EPOCH).ok());
        Self { path, written: written.map_or(0, |time| time.as_nanos() as u64), size: about.map_or(0, |file| file.len()) }
    }
}

/// What stands in front of the picture, on a line of its own.
#[derive(Serialize, Deserialize)]
struct Head {
    drawn: u32,
    /// What the card says about the file.
    says: String,
    sources: Vec<Source>,
}

#[derive(Clone)]
pub(super) struct ThumbStore {
    folder: Option<PathBuf>,
}

impl ThumbStore {
    /// The one in the data folder of Hex. It keeps nothing where Hex has none.
    pub fn of_hex() -> Self {
        Self { folder: crate::app::session::data_root_dir().map(|data| data.join("thumbnails")) }
    }

    #[cfg(test)]
    pub fn at(folder: &Path) -> Self {
        Self { folder: Some(folder.to_owned()) }
    }

    fn file(&self, of: &Path) -> Option<PathBuf> {
        let name = Sha256::digest(of.as_os_str().as_encoded_bytes());
        let name: String = name.iter().take(16).map(|byte| format!("{byte:02x}")).collect();
        Some(self.folder.as_ref()?.join(name).with_extension(ENDING))
    }

    /// The thumbnail of a file, and what its card says. `None` if there is none, or if a file it was made of is another one now.
    pub fn get(&self, of: &Path) -> Option<(Image, String)> {
        let bytes = std::fs::read(self.file(of)?).ok()?;
        let end = bytes.iter().position(|byte| *byte == b'\n')?;
        let head: Head = serde_json::from_slice(&bytes[..end]).ok()?;
        let is_same = |source: &Source| Source::now(source.path.clone()) == *source;
        if head.drawn != DRAWN || !head.sources.iter().all(is_same) {
            return None;
        }
        Some((Image::decode(&bytes[end + 1..], Filter::Linear).ok()?, head.says))
    }

    /// Keeps the thumbnail of a file that was made of all these `sources`. Without room on the disk it is made again next time.
    pub fn keep(&self, of: &Path, sources: Vec<PathBuf>, says: &str, picture: &Image) {
        let Some((folder, file)) = self.folder.as_ref().zip(self.file(of)) else { return };
        let sources = sources.into_iter().map(Source::now).collect();
        let Ok(mut bytes) = serde_json::to_vec(&Head { drawn: DRAWN, says: says.into(), sources }) else { return };
        let Ok(png) = encode_png_rgba(picture.width(), picture.height(), &picture.rgba()) else { return };
        bytes.push(b'\n');
        bytes.extend(png);
        static ONCE: Once = Once::new();
        ONCE.call_once(|| let_the_oldest_go(folder, MOST));
        // Another Hex may read it right now, so it comes into its place whole.
        let whole = file.with_extension(format!("{}", std::process::id()));
        let is_kept = std::fs::create_dir_all(folder).is_ok()
            && std::fs::write(&whole, bytes).is_ok()
            && std::fs::rename(&whole, file).is_ok();
        if !is_kept {
            _ = std::fs::remove_file(whole);
        }
    }
}

fn let_the_oldest_go(folder: &Path, most: usize) {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path());
    let ours = files.filter(|file| file.extension().is_some_and(|ending| ending == ENDING));
    let mut ours: Vec<(Option<SystemTime>, PathBuf)> =
        ours.map(|file| (std::fs::metadata(&file).and_then(|file| file.modified()).ok(), file)).collect();
    let over = ours.len().saturating_sub(most);
    if over == 0 {
        return;
    }
    ours.sort_unstable();
    for (_, file) in ours.drain(..over) {
        _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(red: u8) -> Image {
        Image::from_rgba(2, 1, vec![red, 1, 2, 255, 9, 8, 7, 128], Filter::Linear).unwrap()
    }

    #[test]
    fn a_thumbnail_is_there_again_until_a_file_it_was_made_of_changes() {
        let folder = tempfile::tempdir().unwrap();
        let [model, paint, missing] = ["barrel.gltf", "paint.png", "gone.bin"].map(|name| folder.path().join(name));
        std::fs::write(&model, "model").unwrap();
        std::fs::write(&paint, "paint").unwrap();
        let store = ThumbStore::at(&folder.path().join("kept"));
        assert!(store.get(&model).is_none());

        let sources = || vec![model.clone(), paint.clone(), missing.clone()];
        store.keep(&model, sources(), "12 triangles", &picture(200));
        let (kept, says) = ThumbStore::at(&folder.path().join("kept")).get(&model).expect("it is kept");
        assert_eq!((kept.rgba(), &*says), (picture(200).rgba(), "12 triangles"));
        assert!(store.get(&paint).is_none(), "it is of the model alone");

        std::fs::write(&paint, "another paint").unwrap();
        assert!(store.get(&model).is_none(), "its texture is another one");
        store.keep(&model, sources(), "12 triangles", &picture(100));
        assert_eq!(store.get(&model).unwrap().0.rgba(), picture(100).rgba());
        std::fs::write(&missing, "came later").unwrap();
        assert!(store.get(&model).is_none(), "a file that was missing is there");

        std::fs::write(store.file(&model).unwrap(), "{\"drawn\":1,\"says\"").unwrap();
        assert!(store.get(&model).is_none(), "half a file is none");
    }

    #[test]
    fn the_oldest_go_when_there_are_too_many() {
        let folder = tempfile::tempdir().unwrap();
        let start = SystemTime::now() - std::time::Duration::from_secs(1000);
        for number in 0..5 {
            let file = std::fs::File::create(folder.path().join(format!("{number}.{ENDING}"))).unwrap();
            file.set_modified(start + std::time::Duration::from_secs(number)).unwrap();
        }
        std::fs::write(folder.path().join("note.txt"), "").unwrap();
        let_the_oldest_go(folder.path(), 3);
        let is_there = |name: &str| folder.path().join(name).exists();
        assert!(!is_there("0.thumb") && !is_there("1.thumb") && is_there("2.thumb") && is_there("4.thumb") && is_there("note.txt"));
    }
}
