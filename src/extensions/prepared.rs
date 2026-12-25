//! The files of an extension, read and parsed beside the window. What is left for the thread that draws is to run them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use horizon_hidl::Parsed;

use super::manifest::resolve_confined_path;
use super::project::{Built, PROJECT_FILE, Refused, build};

/// How many folders deep an extension's files may lie to be read ahead. Others are read when they are included.
const DEPTH: usize = 4;

/// What [`super::Extensions::activate_prepared`] starts an extension from.
pub struct Prepared {
    pub(super) id: String,
    /// The texts by their path in the extension's folder, with `/` in it.
    files: HashMap<String, String>,
    parsed: Parsed,
    /// The program of an extension that is a project, or why there is none.
    pub(super) built: Option<Result<Built, Refused>>,
}

impl Prepared {
    /// Reads every `.hor` of the extension. May take some hundredths of a second, so it isn't for the thread that draws.
    pub fn read(id: String, folder: &Path) -> Self {
        let mut it = Self {
            id,
            files: HashMap::new(),
            parsed: Parsed::default(),
            built: None,
        };
        if folder.join(PROJECT_FILE).is_file() {
            it.built = Some(build(folder));
            return it;
        }
        let mut waiting = vec![(PathBuf::new(), 0)];
        while let Some((within, depth)) = waiting.pop() {
            let Ok(entries) = std::fs::read_dir(folder.join(&within)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = within.join(entry.file_name());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    if depth < DEPTH {
                        waiting.push((path, depth + 1));
                    }
                } else if path.extension().is_some_and(|ending| ending == "hor") {
                    it.add(folder, &path);
                }
            }
        }
        it
    }

    /// A file that can't be read, or that leads out of the folder, is left to the extension's own `include`, which
    /// says why it doesn't get it.
    fn add(&mut self, folder: &Path, path: &Path) {
        let Some(name) = path.to_str().map(|path| path.replace('\\', "/")) else {
            return;
        };
        if let Ok(target) = resolve_confined_path(folder, &name)
            && let Ok(text) = std::fs::read_to_string(target)
        {
            self.parsed.add(&text);
            self.files.insert(name, text);
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn text(&self, name: &str) -> Option<&String> {
        self.files.get(name)
    }

    pub(super) fn parsed(&self) -> Parsed {
        self.parsed.clone()
    }
}
