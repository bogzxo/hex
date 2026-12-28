//! Everything that is in the folder of an extension, read once. Its checksum, the program and what the extension reads
//! there while it runs all come from these bytes, so nobody can trust one thing and run another.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hidl_syntax::files;
use sha2::{Digest, Sha256};

const MOST_FILES: usize = 2_000;
const MOST_BYTES: u64 = 64 << 20;

pub struct OwnFiles {
    folder: PathBuf,
    /// By their path in the folder, with `/` in it.
    files: BTreeMap<String, Vec<u8>>,
    sum: OnceLock<String>,
}

impl OwnFiles {
    /// Reads the folder with all that is in it, which isn't for the thread that draws. Links are left out, since they
    /// could lead out of it, and so are hidden files and the folders in which no script is looked for. The extension
    /// can't read these either.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let mut it = Self { folder: folder.to_path_buf(), files: BTreeMap::new(), sum: OnceLock::new() };
        let mut left = MOST_BYTES;
        let mut waiting = vec![(folder.to_path_buf(), String::new())];
        while let Some((within, before)) = waiting.pop() {
            let told = |error: std::io::Error| format!("{}: {error}", within.display());
            for entry in std::fs::read_dir(&within).map_err(told)? {
                let entry = entry.map_err(told)?;
                let kind = entry.file_type().map_err(told)?;
                let name = entry.file_name();
                let name = name.to_str().ok_or_else(|| format!("can't read the file name {name:?}"))?;
                let path = format!("{before}{name}");
                if kind.is_dir() {
                    if !files::is_left_out(name) {
                        waiting.push((entry.path(), path + "/"));
                    }
                } else if kind.is_file() && !is_of_the_system(name) {
                    let told = |error: std::io::Error| format!("{path}: {error}");
                    let length = entry.metadata().map_err(told)?.len();
                    // Looked at before it is read, and counted by what was read.
                    if length > left || it.files.len() == MOST_FILES {
                        return Err(format!("exceeds the limit of {MOST_FILES} files or {} MB", MOST_BYTES >> 20));
                    }
                    let bytes = std::fs::read(entry.path()).map_err(told)?;
                    left = left.saturating_sub(bytes.len() as u64);
                    it.files.insert(path, bytes);
                }
            }
        }
        Ok(it)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> + Clone {
        self.files.keys().map(String::as_str)
    }

    pub fn bytes(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    pub fn text(&self, path: &str) -> Option<&str> {
        std::str::from_utf8(self.bytes(path)?).ok()
    }

    /// Whether a file is called this, or the folder of one.
    pub fn has(&self, path: &str) -> bool {
        let folder = if path.is_empty() { String::new() } else { format!("{path}/") };
        self.files.contains_key(path) || self.files.keys().any(|file| file.starts_with(&folder))
    }

    /// SHA-256 over the names and the contents of all files. The lengths stand in front of both, so that nothing can
    /// move from one file to the next, or from a name to its content, without another sum.
    /// Worked out once.
    pub fn sum(&self) -> &str {
        self.sum.get_or_init(|| {
            let mut sum = Sha256::new();
            for (path, bytes) in &self.files {
                for part in [path.as_bytes(), bytes] {
                    sum.update((part.len() as u64).to_le_bytes());
                    sum.update(part);
                }
            }
            sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
        })
    }
}

/// What Windows and macOS put into a folder by themselves, and everything hidden.
fn is_of_the_system(name: &str) -> bool {
    name.starts_with('.') || ["thumbs.db", "desktop.ini"].contains(&name.to_ascii_lowercase().as_str())
}
