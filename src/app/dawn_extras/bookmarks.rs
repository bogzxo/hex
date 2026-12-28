//! Bookmarks (C# `DawnScene.Bookmarks`): per workspace, toggled with `Ctrl+Alt+K`, stepped through
//! with Next / Previous Bookmark and listed with List Bookmarks. A bookmark follows its line when
//! lines are added or removed above it: it is found again by the text it was put on. They are kept
//! in `bookmarks.json` in the Rust Hex data folder.

use std::path::PathBuf;

use horizon::ui::commands::Choice;
use serde_json::{Value, json};

use super::super::HexApp;
use super::{DawnPick, data_folder};
use crate::bridge::AppAction;
use crate::editor::TabId;

/// How long typing has to stop before the bookmarks of the file are looked for again.
const SETTLE_SECS: f32 = 0.3;
/// How far from its old line a bookmark is looked for.
const SEARCH_LINES: usize = 500;

/// One bookmark: where, and the (trimmed) text of the line it was put on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    workspace: String,
    path: PathBuf,
    line: usize,
    preview: String,
}

/// The bookmarks and the document being watched for edits.
#[derive(Default)]
pub(super) struct BookmarkState {
    marks: Vec<Mark>,
    watched: Option<(TabId, u64)>,
    settle: f32,
    dirty: bool,
}

fn file() -> Option<PathBuf> {
    Some(data_folder("")?.join("bookmarks.json"))
}

/// The line as a bookmark remembers it: trimmed, cut at 80 characters.
fn preview_of(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() > 80 {
        let cut: String = trimmed.chars().take(79).collect();
        format!("{cut}…")
    } else {
        trimmed.to_owned()
    }
}

impl HexApp {
    /// The key of the workspace the bookmarks belong to: its folders, `(default)` without any.
    fn dawn_bookmark_workspace(&self) -> String {
        let mut roots: Vec<String> = self
            .nav_roots()
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
            .collect();
        roots.sort();
        if roots.is_empty() {
            "(default)".to_owned()
        } else {
            roots.join("|")
        }
    }

    pub(super) fn dawn_bookmarks_load(&mut self) {
        let Some(path) = file() else {
            return;
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        self.dawn_state.bookmarks.marks = items
            .iter()
            .filter_map(|item| {
                Some(Mark {
                    workspace: item.get("workspace")?.as_str()?.to_owned(),
                    path: PathBuf::from(item.get("path")?.as_str()?),
                    line: item.get("line")?.as_u64()? as usize,
                    preview: item.get("preview")?.as_str()?.to_owned(),
                })
            })
            .collect();
    }

    fn dawn_bookmarks_save(&self) {
        let Some(path) = file() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let items: Vec<Value> = self
            .dawn_state
            .bookmarks
            .marks
            .iter()
            .map(|m| {
                json!({
                    "workspace": m.workspace,
                    "path": m.path.to_string_lossy(),
                    "line": m.line,
                    "preview": m.preview,
                })
            })
            .collect();
        let _ = std::fs::write(path, Value::Array(items).to_string());
    }

    /// The marks of this workspace as indices into the list, in path and line order.
    fn dawn_bookmark_indices(&self) -> Vec<usize> {
        let workspace = self.dawn_bookmark_workspace();
        let marks = &self.dawn_state.bookmarks.marks;
        let mut indices: Vec<usize> = (0..marks.len())
            .filter(|&i| marks[i].workspace == workspace)
            .collect();
        indices.sort_by(|&a, &b| {
            (&marks[a].path, marks[a].line).cmp(&(&marks[b].path, marks[b].line))
        });
        indices
    }

    /// `Ctrl+Alt+K`: a bookmark on the caret's line, or none when there is one.
    pub(super) fn dawn_bookmark_toggle(&mut self) {
        let here = self.with_editor(|ed| {
            let tab = ed.active_tab().filter(|t| !t.is_diff())?;
            let path = tab.path()?.to_path_buf();
            let line = tab.caret().line;
            let text = tab
                .document()
                .lines()
                .get(line)
                .cloned()
                .unwrap_or_default();
            Some((path, line, preview_of(&text)))
        });
        self.mount_active_editor();
        let Some((path, line, preview)) = here else {
            self.set_status("Save the file before adding a bookmark", false);
            return;
        };
        let workspace = self.dawn_bookmark_workspace();
        let marks = &mut self.dawn_state.bookmarks.marks;
        if let Some(i) = marks
            .iter()
            .position(|m| m.workspace == workspace && m.path == path && m.line == line)
        {
            marks.remove(i);
            self.set_status(format!("Bookmark removed (line {})", line + 1), false);
        } else {
            marks.push(Mark {
                workspace,
                path,
                line,
                preview,
            });
            self.set_status(format!("Bookmarked line {}", line + 1), false);
        }
        self.dawn_bookmarks_save();
    }

    /// Next / Previous Bookmark: the one after (before) the caret, wrapping round the workspace.
    pub(super) fn dawn_bookmark_step(&mut self, forward: bool) {
        let indices = self.dawn_bookmark_indices();
        if indices.is_empty() {
            self.set_status(self.with_keys("No bookmarks. {keys} toggles one on the current line", "dawn.bookmark_toggle"), false);
            return;
        }
        let here = self.active_location().map(|l| (l.path, l.line));
        let marks = &self.dawn_state.bookmarks.marks;
        let key = |i: usize| (marks[i].path.clone(), marks[i].line);
        let pick = match here {
            Some(at) if forward => indices.iter().copied().find(|&i| key(i) > at),
            Some(at) => indices.iter().rev().copied().find(|&i| key(i) < at),
            None => None,
        }
        .unwrap_or(if forward {
            indices[0]
        } else {
            indices[indices.len() - 1]
        });
        self.dawn_bookmark_go(pick);
    }

    /// The bookmark at `index` of the list, shown.
    pub(super) fn dawn_bookmark_go(&mut self, index: usize) {
        let Some(mark) = self.dawn_state.bookmarks.marks.get(index).cloned() else {
            return;
        };
        self.queue.push(AppAction::OpenFileAt {
            path: mark.path,
            line: mark.line,
            column: 0,
        });
    }

    /// List Bookmarks: every bookmark of the workspace with its file and line.
    pub(super) fn dawn_bookmark_list(&mut self) {
        let indices = self.dawn_bookmark_indices();
        if indices.is_empty() {
            self.set_status(self.with_keys("No bookmarks. {keys} toggles one on the current line", "dawn.bookmark_toggle"), false);
            return;
        }
        let roots = self.nav_roots();
        let rows = indices
            .into_iter()
            .map(|i| {
                let mark = &self.dawn_state.bookmarks.marks[i];
                let shown = roots
                    .iter()
                    .find_map(|r| mark.path.strip_prefix(r).ok())
                    .unwrap_or(&mark.path)
                    .to_string_lossy()
                    .into_owned();
                let mut choice = Choice::new(
                    "b",
                    if mark.preview.is_empty() {
                        "(empty line)".to_owned()
                    } else {
                        mark.preview.clone()
                    },
                );
                choice.detail = format!("{shown}:{}", mark.line + 1);
                choice.icon = "bookmark".to_owned();
                (choice, DawnPick::Bookmark(i))
            })
            .collect();
        self.dawn_pick("Bookmarks", rows);
    }

    /// Clear Bookmarks: all of this workspace's.
    pub(super) fn dawn_bookmark_clear(&mut self) {
        let workspace = self.dawn_bookmark_workspace();
        let before = self.dawn_state.bookmarks.marks.len();
        self.dawn_state
            .bookmarks
            .marks
            .retain(|m| m.workspace != workspace);
        let removed = before - self.dawn_state.bookmarks.marks.len();
        self.dawn_bookmarks_save();
        self.set_status(format!("Cleared {}", crate::words::counted(removed, "bookmark")), false);
    }

    /// Every frame: the bookmarks of the file on screen follow its lines once typing stops.
    pub(super) fn dawn_bookmarks_tick(&mut self, dt: f32) {
        if self.dawn_state.bookmarks.marks.is_empty() {
            return;
        }
        let probe = self.read_active_editor(|tab, widget| {
            let text = !tab.is_diff() && !tab.is_placeholder() && tab.path().is_some();
            text.then(|| (tab.id(), widget.document().version()))
        });
        let Some((id, version)) = probe.flatten() else {
            return;
        };
        let st = &mut self.dawn_state.bookmarks;
        if st.watched != Some((id, version)) {
            let first_look = st.watched.map(|(tab, _)| tab) != Some(id);
            st.watched = Some((id, version));
            st.dirty = !first_look;
            st.settle = 0.0;
            return;
        }
        if !st.dirty {
            return;
        }
        st.settle += dt;
        if st.settle < SETTLE_SECS {
            return;
        }
        st.dirty = false;
        let path = self.editor.active_path();
        let mine: Vec<(usize, usize, String)> = st
            .marks
            .iter()
            .enumerate()
            .filter(|(_, m)| Some(m.path.as_path()) == path)
            .map(|(i, m)| (i, m.line, m.preview.clone()))
            .collect();
        if mine.is_empty() {
            return;
        }
        let moved = self.with_editor(|ed| {
            let Some(tab) = ed.active_tab() else {
                return Vec::new();
            };
            let lines = tab.document().lines();
            mine.iter()
                .filter_map(|(i, line, preview)| {
                    let at = |n: usize| lines.get(n).is_some_and(|l| preview_of(l) == *preview);
                    if at(*line) {
                        return None;
                    }
                    (1..=SEARCH_LINES)
                        .flat_map(|d| [line.checked_sub(d), Some(line + d)])
                        .flatten()
                        .find(|&n| at(n))
                        .map(|n| (*i, n))
                })
                .collect::<Vec<_>>()
        });
        if !moved.is_empty() {
            for (i, line) in moved {
                self.dawn_state.bookmarks.marks[i].line = line;
            }
            self.dawn_bookmarks_save();
        }
    }
}
