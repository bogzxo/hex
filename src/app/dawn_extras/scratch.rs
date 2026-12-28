//! Scratchpads (C# `DawnScene.Scratchpads`): files of whatever, put down without thinking about
//! where. They live in the `scratchpads` folder of the Rust Hex data folder, one lot for every Hex
//! and not one per workspace. One is saved quietly a moment after typing stops, an empty one is
//! deleted once it is no longer open, and Move into Workspace makes one a real file.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use horizon::ui::commands::Choice;

use super::super::HexApp;
use super::{DawnPick, ago, data_folder};
use crate::editor::TabId;

/// How long typing has to stop before a scratchpad is saved.
const SAVE_AFTER_SECS: f32 = 0.8;
/// How much of a first line names a scratchpad in the list.
const NAME_LENGTH: usize = 60;
/// How much of a file is read to find that line.
const PEEK_BYTES: usize = 4096;

/// What the autosave knows of each open scratchpad.
#[derive(Default)]
pub(super) struct ScratchState {
    /// The document version last seen and the time the document has stood still at it.
    seen: HashMap<TabId, (u64, f32)>,
}

/// The scratchpad folder.
fn folder() -> Option<PathBuf> {
    data_folder("scratchpads")
}

/// Whether `path` is a file right in the scratchpad folder.
pub(in crate::app) fn is_scratchpad(path: &Path) -> bool {
    let Some(dir) = folder() else {
        return false;
    };
    path.parent().is_some_and(|parent| same_path(parent, &dir))
}

fn same_path(a: &Path, b: &Path) -> bool {
    let a = a.to_string_lossy().replace('\\', "/");
    let b = b.to_string_lossy().replace('\\', "/");
    let (a, b) = (a.trim_end_matches('/'), b.trim_end_matches('/'));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// A scratchpad's name in the list: its first line with something on it, without the `#` or `//`
/// in front, cut short when long; the file's name when it is empty.
fn name_of(text: &str, path: &Path) -> String {
    let first = text
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '/', '*', '-', '>', ';', ' ', '\t'])
                .trim()
        })
        .find(|line| !line.is_empty());
    match first {
        None => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        Some(line) if line.chars().count() > NAME_LENGTH => {
            let cut: String = line.chars().take(NAME_LENGTH).collect();
            format!("{}…", cut.trim_end())
        }
        Some(line) => line.to_owned(),
    }
}

/// A scratchpad's first lines as the list reads them.
fn peek(path: &Path) -> String {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return String::new();
    };
    let mut buffer = vec![0u8; PEEK_BYTES];
    let read = file.read(&mut buffer).unwrap_or(0);
    buffer.truncate(read);
    String::from_utf8_lossy(&buffer).into_owned()
}

/// A scratchpad's name as a file's: its first few words lowercase with dashes between them.
fn file_name_from(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(5)
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        "scratch".to_owned()
    } else {
        words.join("-")
    }
}

impl HexApp {
    fn open_scratch_paths(&self) -> Vec<PathBuf> {
        self.editor.open_paths()
    }

    /// The scratchpads with nothing in them that are not open, deleted: nobody wants a dozen empty
    /// files to pick from.
    pub(super) fn dawn_scratch_sweep(&mut self) {
        let Some(dir) = folder() else {
            return;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        let open = self.open_scratch_paths();
        for entry in entries.flatten() {
            let path = entry.path();
            let small = entry
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() as usize <= PEEK_BYTES);
            if small
                && !open.iter().any(|p| same_path(p, &path))
                && fs::read_to_string(&path).is_ok_and(|text| text.trim().is_empty())
            {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// `Ctrl+N`, `Ctrl+Alt+N` after the language was picked: a scratchpad with `extension`, opened.
    /// They are numbered, the first number free; the extension is all a language needs.
    pub(super) fn dawn_new_scratchpad(&mut self, extension: &str) {
        let Some(dir) = folder() else {
            self.set_status("No data folder to keep a scratchpad in", true);
            return;
        };
        if let Err(err) = fs::create_dir_all(&dir) {
            self.set_status(format!("Could not make a scratchpad: {err}"), true);
            return;
        }
        self.dawn_scratch_sweep();
        let taken = |number: usize| {
            fs::read_dir(&dir).is_ok_and(|entries| {
                entries.flatten().any(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    name.starts_with(&format!("scratch {number}."))
                })
            })
        };
        let mut number = 1;
        while taken(number) {
            number += 1;
        }
        let extension = if extension.starts_with('.') || extension.is_empty() {
            extension.to_owned()
        } else {
            format!(".{extension}")
        };
        let path = dir.join(format!("scratch {number}{extension}"));
        if let Err(err) = fs::write(&path, "") {
            self.set_status(format!("Could not make a scratchpad: {err}"), true);
            return;
        }
        self.open_file_at(path, Some(0), Some(0));
    }

    /// `Ctrl+Alt+N`: a language picked first, plain text on top.
    pub(super) fn dawn_new_scratchpad_in(&mut self) {
        let languages = self.with_editor(|ed| ed.available_languages());
        let mut rows = vec![(
            {
                let mut c = Choice::new("txt", "Plain Text");
                c.detail = ".txt".to_owned();
                c.icon = "note".to_owned();
                c
            },
            DawnPick::NewScratch(".txt".to_owned()),
        )];
        for language in languages {
            // Some languages are known by whole file names (Dockerfile): no extension to put on one.
            let Some(extension) = language
                .extensions
                .iter()
                .find(|e| e.starts_with('.'))
                .cloned()
            else {
                continue;
            };
            let mut choice = Choice::new(language.id.clone(), language.name.clone());
            choice.detail = extension.clone();
            choice.icon = "note".to_owned();
            rows.push((choice, DawnPick::NewScratch(extension)));
        }
        self.dawn_pick("New Scratchpad in Language", rows);
    }

    /// Open Scratchpad: every one, the newest first, named by its first line with its file and when.
    pub(super) fn dawn_open_scratchpad(&mut self) {
        self.dawn_scratch_sweep();
        let Some(dir) = folder() else {
            self.set_status("No data folder to keep scratchpads in", true);
            return;
        };
        let mut files: Vec<(PathBuf, u64)> = fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.metadata().is_ok_and(|m| m.is_file()))
                    .map(|e| {
                        let modified = e
                            .metadata()
                            .and_then(|m| m.modified())
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map_or(0, |d| d.as_millis() as u64);
                        (e.path(), modified)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if files.is_empty() {
            self.set_status(self.with_keys("There are no scratchpads yet ({keys} makes one)", "dawn.new_scratchpad"), false);
            return;
        }
        files.sort_by(|a, b| b.1.cmp(&a.1));
        let rows = files
            .into_iter()
            .map(|(path, modified)| {
                let text = self
                    .editor
                    .tabs()
                    .iter()
                    .find(|t| t.path().is_some_and(|p| same_path(p, &path)))
                    .map(|t| t.saved_text().to_owned())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| peek(&path));
                let mut choice = Choice::new("scratch", name_of(&text, &path));
                choice.detail = format!(
                    "{}  {}",
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    ago(modified)
                );
                choice.icon = "note".to_owned();
                (choice, DawnPick::OpenFile(path))
            })
            .collect();
        self.dawn_pick("Open Scratchpad", rows);
    }

    /// Move Scratchpad into Workspace: the file moved to the first folder of the workspace under a
    /// name made of its first line, and the tab follows it. A real file from then on.
    pub(super) fn dawn_move_scratchpad(&mut self) {
        let Some(from) = self
            .editor
            .active_path()
            .map(Path::to_path_buf)
            .filter(|p| is_scratchpad(p))
        else {
            self.set_status("This is not a scratchpad", true);
            return;
        };
        let Some(root) = self.primary_root() else {
            self.set_status(
                "Open a folder first: a scratchpad moves into the workspace",
                true,
            );
            return;
        };
        // Saved first, so what is typed goes along.
        self.dawn_scratch_save_active();
        let text = fs::read_to_string(&from).unwrap_or_default();
        let extension = from
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let stem = file_name_from(&name_of(&text, &from));
        let mut to = root.join(format!("{stem}{extension}"));
        let mut n = 2;
        while to.exists() {
            to = root.join(format!("{stem}-{n}{extension}"));
            n += 1;
        }
        let moved = fs::rename(&from, &to)
            .or_else(|_| fs::copy(&from, &to).and_then(|_| fs::remove_file(&from)));
        if let Err(err) = moved {
            self.set_status(format!("Could not move the scratchpad: {err}"), true);
            return;
        }
        self.with_editor(|ed| ed.retarget_path(&from, &to));
        self.mount_active_editor();
        self.tabs_dirty = true;
        self.workspace_refresh();
        self.set_status(
            format!("Moved into the workspace as {}", to.display()),
            false,
        );
    }

    /// The active scratchpad written to its file without a word. It is moved right after, so this waits for the disk.
    fn dawn_scratch_save_active(&mut self) {
        let saved = self.with_editor(|ed| {
            let index = ed.active_index()?;
            ed.save_tab(index).ok()
        });
        let _ = saved;
        self.mount_active_editor();
        self.tabs_dirty = true;
    }

    /// Every frame: an open scratchpad whose text has stood still a moment is saved quietly, it is
    /// never asked about (C# `SaveScratchpad`).
    pub(super) fn dawn_scratch_tick(&mut self, dt: f32) {
        if folder().is_none() {
            return;
        }
        if !self
            .editor
            .tabs()
            .iter()
            .any(|tab| tab.path().is_some_and(is_scratchpad))
        {
            self.dawn_state.scratch.seen.clear();
            return;
        }
        // The text of the tab on screen is read from its tab, so its widget has to be back in it.
        self.unmount_active_editor();
        let mut due: Vec<usize> = Vec::new();
        let mut alive: Vec<TabId> = Vec::new();
        for (index, tab) in self.editor.tabs().iter().enumerate() {
            let Some(path) = tab.path().filter(|p| is_scratchpad(p)) else {
                continue;
            };
            let _ = path;
            if tab.is_diff() || tab.is_placeholder() {
                continue;
            }
            alive.push(tab.id());
            let version = tab.document().version();
            let entry = self
                .dawn_state
                .scratch
                .seen
                .entry(tab.id())
                .or_insert((version, 0.0));
            if entry.0 != version {
                *entry = (version, 0.0);
            } else if tab.is_dirty() {
                entry.1 += dt;
                if entry.1 >= SAVE_AFTER_SECS {
                    entry.1 = f32::NEG_INFINITY;
                    due.push(index);
                }
            }
        }
        self.dawn_state
            .scratch
            .seen
            .retain(|id, _| alive.contains(id));
        if due.is_empty() {
            return;
        }
        let results = self.with_editor(|ed| {
            due.iter()
                .map(|&i| ed.save_tab_aside(i, true).is_ok())
                .collect::<Vec<bool>>()
        });
        let _ = results;
        self.mount_active_editor();
        self.tabs_dirty = true;
    }
}
