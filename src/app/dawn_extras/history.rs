//! Time Machine / local history (C# `DawnScene.TimeMachine`): every save leaves a snapshot of the
//! file under the `history` folder of the Rust Hex data folder, `Ctrl+Alt+H` lists them, a
//! snapshot is compared with the buffer side by side or put back in it.
//!
//! Holding `Ctrl+Alt+H` and turning the wheel steps through the snapshots in place: a read-only
//! page over the editor shows one version at a time, letting go returns, `Enter` puts back the
//! selected lines (or the whole version). Only the previous, current and next versions are held,
//! and they are read and compared off the UI thread.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use horizon::prelude::*;
use horizon::ui::commands::Choice;
use horizon_input::{InputState, Key};
use horizon_layout::Style;
use horizon_ui::WidgetId;
use horizon_ui::controls::Label;
use horizon_ui::editor::{CodeEditor, LineHighlight};
use horizon_ui::panels::Panel;

use super::super::HexApp;
use super::{DawnPick, ago, data_folder, key_of, now_unix_ms, stamp};
use crate::dock::DockWorkbenchHost;
use crate::settings::TIME_MACHINE;
use crate::vcs::diff::{DiffHunk, diff_lines, split_diff_lines};

/// The most a snapshot is large (C# `TIME_MACHINE_MAX_SNAPSHOT_BYTES`).
const MAX_SNAPSHOT_BYTES: usize = 512 * 1024;
/// How many snapshots a file keeps, the oldest go first.
const KEEP: usize = 60;
const SCRUB_HEADER_H: f32 = 30.0;
const SCRUB_Z: i32 = 69;

/// What the Time Machine remembers between commands.
#[derive(Default)]
pub(super) struct HistoryState {
    /// The file and snapshot last compared, what `dawn.time_machine_restore` puts back.
    last: Option<(PathBuf, PathBuf)>,
    /// Time Machine was asked for; the next tick sees whether its keys are still held.
    asked: bool,
    /// The keys are held and nothing has been turned yet.
    armed: bool,
    scrub: Option<Box<Scrub>>,
}

/// One snapshot read and compared with the buffer.
struct Loaded {
    index: usize,
    /// `None` when the file can no longer be read.
    text: Option<Arc<str>>,
    /// Changes from the snapshot (old) to the buffer (new).
    hunks: Arc<[DiffHunk]>,
}

/// Holding the keys and turning the wheel.
struct Scrub {
    path: PathBuf,
    /// The buffer when the travel started.
    now: Arc<str>,
    /// `(taken at, file)`, the newest first.
    snapshots: Vec<(u64, PathBuf)>,
    index: usize,
    /// At most the previous, current and next versions.
    loaded: Vec<Loaded>,
    loading: Vec<usize>,
    shown: Option<usize>,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    wheel: f32,
    panel: WidgetId,
    label: WidgetId,
    code: WidgetId,
    offset: Vec2,
    previous_focus: Option<WidgetId>,
}

/// `Tue 14:20 UTC` for a time in Unix milliseconds.
fn weekday_time(ms: u64) -> String {
    let secs = ms / 1000;
    // 1970-01-01 was a Thursday.
    let day = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][((secs / 86_400 + 4) % 7) as usize];
    format!(
        "{day} {:02}:{:02} UTC",
        (secs % 86_400) / 3600,
        (secs % 3600) / 60
    )
}

/// The words over a version: when it was saved and how far it is from the buffer.
fn scrub_label(when: u64, hunks: &[DiffHunk]) -> String {
    let different: usize = hunks.iter().map(|h| h.old_count.max(h.new_count)).sum();
    let lines = match different {
        0 => "identical to current".to_owned(),
        1 => "1 line different".to_owned(),
        n => format!("{n} lines different"),
    };
    format!("{} \u{00B7} {lines}", weekday_time(when))
}

/// `now` with the part that answers the snapshot's lines `first..=last` put back as they were.
/// A change the range only partly covers comes back whole.
fn restore_lines<'a>(
    old: &[&'a str],
    now: &[&'a str],
    hunks: &[DiffHunk],
    first: usize,
    last: usize,
) -> Vec<&'a str> {
    let mut start = first.min(old.len());
    let mut end = (last + 1).min(old.len()).max(start);
    for h in hunks.iter().filter(|h| h.old_count > 0) {
        let h_end = h.old_start + h.old_count;
        if h.old_start < end && h_end > start {
            start = start.min(h.old_start);
            end = end.max(h_end);
        }
    }
    // Where an old line position is in `now`. Lines added exactly there count as before it when
    // `past` is set.
    let place = |at: usize, past: bool| {
        let mut shifted = at as isize;
        for h in hunks {
            let before = if h.old_count > 0 {
                h.old_start + h.old_count <= at
            } else {
                h.old_start < at || (past && h.old_start == at)
            };
            if before {
                shifted += h.new_count as isize - h.old_count as isize;
            }
        }
        shifted.clamp(0, now.len() as isize) as usize
    };
    let (from, to) = (place(start, true), place(end, false));
    let to = to.max(from);
    let mut out = Vec::with_capacity(from + (end - start) + (now.len() - to));
    out.extend_from_slice(&now[..from]);
    out.extend_from_slice(&old[start..end]);
    out.extend_from_slice(&now[to..]);
    out
}

/// One snapshot on disk.
pub(in crate::app) struct Kept {
    pub(in crate::app) file: PathBuf,
    /// When it was saved, in Unix milliseconds.
    pub(in crate::app) when: u64,
    pub(in crate::app) bytes: u64,
}

/// The folder of a file's snapshots.
pub(in crate::app) fn folder_of(path: &Path) -> Option<PathBuf> {
    let key = path.to_string_lossy().replace('\\', "/").to_lowercase();
    Some(data_folder("history")?.join(key_of(&key)))
}

/// A file's snapshots, the newest first.
pub(in crate::app) fn kept_of(path: &Path) -> Vec<Kept> {
    let Some(dir) = folder_of(path) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Kept> = entries
        .flatten()
        .filter_map(|e| {
            let file = e.path();
            if file.extension()?.to_str()? != "snap" {
                return None;
            }
            let when = file.file_stem()?.to_str()?.parse::<u64>().ok()?;
            Some(Kept {
                bytes: e.metadata().map_or(0, |m| m.len()),
                file,
                when,
            })
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

/// Writes `text` as the newest snapshot of `path`, unless it is what the newest already holds. A save goes on without one.
fn store(path: &Path, text: &str) {
    if text.len() <= MAX_SNAPSHOT_BYTES {
        let _ = keep_version(path, text);
    }
}

/// [`store`] for somebody who may only go on once the version is kept, however large it is.
pub(in crate::app) fn keep_version(path: &Path, text: &str) -> io::Result<()> {
    let dir = folder_of(path).ok_or_else(|| io::Error::other("no data folder found"))?;
    fs::create_dir_all(&dir)?;
    let marker = dir.join("path.txt");
    if !marker.exists() {
        let _ = fs::write(marker, path.to_string_lossy().as_bytes());
    }
    let existing = kept_of(path);
    if let Some(newest) = existing.first() {
        if newest.bytes == text.len() as u64
            && fs::read_to_string(&newest.file).is_ok_and(|old| old == text)
        {
            return Ok(());
        }
    }
    // A save inside the same millisecond as the last one still gets its own file.
    let mut when = now_unix_ms();
    if let Some(newest) = existing.first() {
        when = when.max(newest.when + 1);
    }
    let file = dir.join(format!("{when}.snap"));
    if let Err(why) = fs::write(&file, text) {
        // Half of a version is none.
        let _ = fs::remove_file(&file);
        return Err(why);
    }
    for old in existing.iter().skip(KEEP.saturating_sub(1)) {
        let _ = fs::remove_file(&old.file);
    }
    Ok(())
}

impl HexApp {
    /// A save wrote `path`: its text is a snapshot of the file's history.
    pub(super) fn dawn_history_on_saved(&mut self, path: &Path, text: Option<&str>) {
        // Scratchpads are saved every moment, they keep no history.
        if super::scratch::is_scratchpad(path) {
            return;
        }
        match text {
            Some(text) => store(path, text),
            None => {
                if let Ok(text) = fs::read_to_string(path) {
                    store(path, &text);
                }
            }
        }
        self.sections_saved(path);
    }

    /// `Ctrl+Alt+H`: looked at again on the next tick, because keys that stay held travel through
    /// the versions in place and keys let go open the list.
    pub(super) fn dawn_time_machine(&mut self) {
        let history = &mut self.dawn_state.history;
        if history.scrub.is_none() && !history.armed {
            history.asked = true;
            self.ui.request_redraw();
        }
    }

    /// The snapshots of the active file, each to compare or to restore.
    fn dawn_time_machine_list(&mut self) {
        let Some(path) = self.dawn_history_target() else {
            self.set_status(
                "Save the file first, Time Machine requires a saved file",
                false,
            );
            return;
        };
        let snapshots = kept_of(&path);
        if snapshots.is_empty() {
            self.set_status(
                "No history for this file yet. It is recorded from the next save.",
                false,
            );
            return;
        }
        let mut rows = Vec::with_capacity(snapshots.len() * 2);
        for snapshot in &snapshots {
            let lines = fs::read_to_string(&snapshot.file).map_or(0, |t| t.lines().count());
            let detail = format!(
                "{lines} lines · {} KB · {}",
                snapshot.bytes.div_ceil(1024),
                ago(snapshot.when)
            );
            let mut compare = Choice::new("c", format!("Compare  {}", stamp(snapshot.when)));
            compare.detail = detail.clone();
            compare.icon = "diff".to_owned();
            rows.push((compare, DawnPick::HistoryCompare(snapshot.file.clone())));
            let mut restore = Choice::new("r", format!("Restore  {}", stamp(snapshot.when)));
            restore.detail = detail;
            restore.icon = "history".to_owned();
            rows.push((restore, DawnPick::HistoryRestore(snapshot.file.clone())));
        }
        self.dawn_pick("Time Machine History (UTC)", rows);
    }

    /// The file the Time Machine acts on: the active text tab's, or the one last compared.
    fn dawn_history_target(&mut self) -> Option<PathBuf> {
        let active = self.with_editor(|ed| {
            ed.active_tab()
                .filter(|t| !t.is_diff())
                .and_then(|t| t.path().map(Path::to_path_buf))
        });
        self.mount_active_editor();
        active.or_else(|| {
            self.dawn_state
                .history
                .last
                .as_ref()
                .map(|(p, _)| p.clone())
        })
    }

    /// The text of the tab of `path` as it is typed.
    fn dawn_history_buffer(&mut self, path: &Path) -> Option<String> {
        let text = self.with_editor(|ed| {
            ed.tabs()
                .iter()
                .find(|t| !t.is_diff() && t.path() == Some(path))
                .map(|t| t.document().text())
        });
        self.mount_active_editor();
        text
    }

    /// A snapshot opened side by side with the buffer of its file, the snapshot on the left.
    pub(in crate::app) fn dawn_history_compare(&mut self, snapshot: &Path) {
        let Some(path) = self.dawn_history_target() else {
            return;
        };
        let Ok(before) = fs::read_to_string(snapshot) else {
            self.set_status("Can't read this snapshot", true);
            return;
        };
        let after = self.dawn_history_buffer(&path).unwrap_or_default();
        let when = snapshot
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<u64>().ok())
            .map_or_else(String::new, stamp);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = format!("{name} · {when} vs current");
        self.compare_show(&path, title, &before, &after);
        self.dawn_state.history.last = Some((path, snapshot.to_path_buf()));
    }

    /// A snapshot put in the buffer of its file. What was in the buffer is kept as a snapshot first,
    /// so the restore can be taken back.
    pub(in crate::app) fn dawn_history_restore(&mut self, snapshot: &Path) {
        let Some(path) = self.dawn_history_target() else {
            return;
        };
        let Ok(text) = fs::read_to_string(snapshot) else {
            self.set_status("Can't read this snapshot", true);
            return;
        };
        self.dawn_history_apply(&path, text, "Snapshot restored. Ctrl+Z undoes it.");
    }

    /// Puts `text` in the buffer of `path`, keeping what was there as a snapshot first.
    fn dawn_history_apply(&mut self, path: &Path, text: String, said: &str) {
        if let Some(current) = self.dawn_history_buffer(path) {
            store(path, &current);
            self.sections_saved(path);
        }
        let done = self.with_editor(|ed| {
            let index = ed
                .tabs()
                .iter()
                .position(|t| !t.is_diff() && t.path() == Some(path))?;
            ed.select_tab(index);
            // One edit more, so that Undo takes it back and a version without any text can be saved.
            let document = ed.tab_mut(index)?.document_mut();
            let ending = document.line_ending();
            document.replace(&text);
            document.set_line_ending(ending);
            Some(())
        });
        self.mount_active_editor();
        if done.is_some() {
            self.after_direct_edit();
            self.focus_editor_slot();
            self.set_status(said, false);
        } else {
            self.set_status("Open the file to restore it", true);
        }
    }

    /// `dawn.time_machine_restore`: the snapshot compared last put back.
    pub(super) fn dawn_time_machine_restore_last(&mut self) {
        match self.dawn_state.history.last.clone() {
            Some((_, snapshot)) => self.dawn_history_restore(&snapshot),
            None => self.set_status(format!("Compare a snapshot first ({TIME_MACHINE})"), false),
        }
    }

    /// Every frame. Does nothing unless Time Machine was asked for or a travel is under way.
    pub(super) fn dawn_scrub_tick(&mut self, input: &InputState) {
        let history = &self.dawn_state.history;
        if !history.asked && !history.armed && history.scrub.is_none() {
            return;
        }
        // With Control itself on a Mac, see `TIME_MACHINE`.
        let ctrl = input.modifiers.primary() || input.modifiers.control;
        let alt = input.down(Key::AltLeft) || input.down(Key::AltRight);
        let held = ctrl && alt && input.down(Key::H);

        if self.dawn_state.history.asked {
            self.dawn_state.history.asked = false;
            if held {
                self.dawn_state.history.armed = true;
            } else {
                self.dawn_time_machine_list();
            }
            return;
        }
        if self.dawn_state.history.armed {
            if input.scroll.y != 0.0 {
                self.dawn_state.history.armed = false;
                self.dawn_scrub_start();
            } else if !held {
                self.dawn_state.history.armed = false;
                self.dawn_time_machine_list();
                return;
            }
        }
        if self.dawn_state.history.scrub.is_none() {
            return;
        }
        if input.pressed(Key::Enter) || input.pressed(Key::KeypadEnter) {
            self.dawn_scrub_restore();
            return;
        }
        if !held || input.pressed(Key::Escape) {
            self.dawn_scrub_close();
            return;
        }
        self.dawn_scrub_step(input.scroll.y);
    }

    fn dawn_scrub_start(&mut self) {
        let Some(path) = self.dawn_history_target() else {
            self.set_status(
                "Save the file first, Time Machine requires a saved file",
                false,
            );
            return;
        };
        let snapshots: Vec<(u64, PathBuf)> = kept_of(&path)
            .into_iter()
            .map(|s| (s.when, s.file))
            .collect();
        if snapshots.is_empty() {
            self.set_status(
                "No history for this file yet. It is recorded from the next save.",
                false,
            );
            return;
        }
        let Some(now) = self.dawn_history_buffer(&path) else {
            return;
        };
        let body = self
            .workbench_host
            .and_then(|id| self.ui.get::<DockWorkbenchHost>(id))
            .map(|host| host.center_rects().1)
            .unwrap_or(horizon_core::Rect::ZERO);
        if body.is_empty() {
            return;
        }
        let view = self.read_active_editor(|_, code| (code.scroll_offset(), code.font_size()));
        let offset = view.map_or(Vec2::ZERO, |(offset, _)| offset);
        let previous_focus = self.ui.focused();
        let colors = self.theme.colors();
        let at = |x: f32, y: f32, w: f32, h: f32| Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position: vec2(x, y),
            size: vec2(w, h),
            ..Style::default()
        };
        let panel = self
            .ui
            .add(Panel::new().with_color(colors.editor_bg.with_alpha(1.0)));
        self.ui
            .set_style(panel, at(body.x, body.y, body.width, body.height));
        self.ui.set_z(panel, SCRUB_Z);
        let label = self.ui.add_child(panel, Label::new("Loading history..."));
        self.ui.set_style(
            label,
            at(12.0, 6.0, body.width - 24.0, SCRUB_HEADER_H - 8.0),
        );
        let mut editor = CodeEditor::new("");
        self.preferences_style_editor(&mut editor);
        editor.read_only = true;
        editor.check_syntax = false;
        editor.set_minimap(false);
        editor.set_file_path(&path.to_string_lossy());
        if let Some((_, px)) = view {
            editor.set_font_size(px);
        }
        let code = self.ui.add_child(panel, editor);
        self.ui.set_style(
            code,
            at(
                0.0,
                SCRUB_HEADER_H,
                body.width,
                body.height - SCRUB_HEADER_H,
            ),
        );
        self.ui.set_modal(panel, true);
        self.ui.set_keyboard_focus(Some(code));
        let (tx, rx) = mpsc::channel();
        self.dawn_state.history.scrub = Some(Box::new(Scrub {
            path,
            now: now.into(),
            snapshots,
            index: 0,
            loaded: Vec::with_capacity(3),
            loading: Vec::with_capacity(3),
            shown: None,
            tx,
            rx,
            wheel: 0.0,
            panel,
            label,
            code,
            offset,
            previous_focus,
        }));
    }

    fn dawn_scrub_step(&mut self, wheel: f32) {
        let Some(scrub) = self.dawn_state.history.scrub.as_deref_mut() else {
            return;
        };
        // Turning down goes back in time (to a higher index), turning up comes forward.
        scrub.wheel -= wheel;
        let steps = scrub.wheel.trunc();
        if steps != 0.0 {
            scrub.wheel -= steps;
            scrub.index = scrub
                .index
                .saturating_add_signed(steps as isize)
                .min(scrub.snapshots.len() - 1);
        }
        while let Ok(done) = scrub.rx.try_recv() {
            scrub.loading.retain(|&i| i != done.index);
            scrub.loaded.push(done);
        }
        let index = scrub.index;
        scrub.loaded.retain(|l| l.index.abs_diff(index) <= 1);
        let wanted = [Some(index), index.checked_sub(1), Some(index + 1)];
        for want in wanted.into_iter().flatten() {
            if want >= scrub.snapshots.len()
                || scrub.loading.contains(&want)
                || scrub.loaded.iter().any(|l| l.index == want)
            {
                continue;
            }
            let file = scrub.snapshots[want].1.clone();
            let now = scrub.now.clone();
            let tx = scrub.tx.clone();
            let spawned = std::thread::Builder::new()
                .name("hex-history".to_owned())
                .spawn(move || {
                    let text: Option<Arc<str>> = fs::read_to_string(file).ok().map(Into::into);
                    let hunks: Arc<[DiffHunk]> = text.as_deref().map_or_else(
                        || Arc::from([]),
                        |old| diff_lines(&split_diff_lines(old), &split_diff_lines(&now)).into(),
                    );
                    let _ = tx.send(Loaded {
                        index: want,
                        text,
                        hunks,
                    });
                });
            if spawned.is_ok() {
                scrub.loading.push(want);
            }
        }
        if !scrub.loading.is_empty() {
            self.ui.request_redraw();
        }

        let current = scrub.loaded.iter().find(|l| l.index == index);
        let (code, label, offset) = (scrub.code, scrub.label, scrub.offset);
        if scrub.shown != Some(index)
            && let Some(current) = current
        {
            scrub.shown = Some(index);
            let when = scrub.snapshots[index].0;
            let words = match current.text {
                Some(_) => format!(
                    "{}    Wheel: older/newer \u{b7} Enter: restore \u{b7} Release: cancel",
                    scrub_label(when, &current.hunks)
                ),
                None => "Can't read this snapshot".to_owned(),
            };
            let text = current.text.as_deref().unwrap_or("").to_owned();
            let colors = self.theme.colors();
            let marks: Vec<LineHighlight> = current
                .hunks
                .iter()
                .map(|h| LineHighlight {
                    line: h.old_start,
                    count: h.old_count.max(1),
                    // Lines the buffer no longer has, or the place where it gained some.
                    color: if h.old_count == 0 {
                        colors.vcs_added.with_alpha(0.18)
                    } else {
                        colors.vcs_deleted.with_alpha(0.18)
                    },
                    number: None,
                })
                .collect();
            if let Some(label) = self.ui.get_mut::<Label>(label) {
                label.set_text(words);
            }
            if let Some(editor) = self.ui.get_mut::<CodeEditor>(code) {
                editor.set_text(text);
                editor.set_line_highlights(marks);
                editor.set_scroll_offset(offset);
            }
            self.ui.request_redraw();
        } else if wheel != 0.0
            && let Some(editor) = self.ui.get_mut::<CodeEditor>(code)
        {
            // The wheel travels through time here, so the page stays where it is.
            editor.set_scroll_offset(offset);
        }
    }

    fn dawn_scrub_restore(&mut self) {
        let Some(scrub) = self.dawn_state.history.scrub.as_ref() else {
            return;
        };
        let Some(current) = scrub.loaded.iter().find(|l| scrub.shown == Some(l.index)) else {
            return;
        };
        let Some(old_text) = current.text.clone() else {
            return;
        };
        let hunks = current.hunks.clone();
        let now = scrub.now.clone();
        let path = scrub.path.clone();
        let file = scrub.snapshots[current.index].1.clone();
        let selected = self.ui.get::<CodeEditor>(scrub.code).and_then(|editor| {
            let doc = editor.document();
            if !doc.has_selection() {
                return None;
            }
            let (a, b) = (doc.caret(), doc.anchor());
            let (from, to) = if (a.line, a.column) <= (b.line, b.column) {
                (a, b)
            } else {
                (b, a)
            };
            // A selection that ends at the start of a line does not take that line.
            let last = if to.column == 0 && to.line > from.line {
                to.line - 1
            } else {
                to.line
            };
            Some((from.line, last))
        });
        self.dawn_scrub_close();
        let Some((first, last)) = selected else {
            self.dawn_history_restore(&file);
            return;
        };
        let eol = if now.contains("\r\n") { "\r\n" } else { "\n" };
        let text = restore_lines(
            &split_diff_lines(&old_text),
            &split_diff_lines(&now),
            &hunks,
            first,
            last,
        )
        .join(eol);
        self.dawn_history_apply(&path, text, "Selected lines restored. Ctrl+Z undoes it.");
    }

    pub(super) fn dawn_scrub_close(&mut self) {
        if let Some(scrub) = self.dawn_state.history.scrub.take() {
            self.ui.set_modal(scrub.panel, false);
            self.ui.remove(scrub.panel);
            self.ui.set_keyboard_focus(scrub.previous_focus);
            self.ui.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restored(old: &str, now: &str, first: usize, last: usize) -> String {
        let old = split_diff_lines(old);
        let now = split_diff_lines(now);
        let hunks = diff_lines(&old, &now);
        restore_lines(&old, &now, &hunks, first, last).join("\n")
    }

    #[test]
    fn only_the_selected_lines_come_back() {
        assert_eq!(restored("a\nb\nc\nd", "a\nB\nc\nD", 1, 1), "a\nb\nc\nD");
        assert_eq!(restored("a\nb\nc", "new\na\nb\nC", 2, 2), "new\na\nb\nc");
    }

    #[test]
    fn a_version_put_back_can_be_undone_and_saved_even_without_a_text() {
        let dir = std::env::temp_dir().join(format!("hex-versions-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a temporary folder");
        let file = dir.join("notes.txt");
        fs::write(&file, "now\n").expect("a file");
        let mut app = crate::HexApp::new(crate::app::args::LaunchOptions::default());
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        app.sync_editor_tabs();
        app.mount_active_editor();

        app.dawn_history_apply(&file, "before\n".to_owned(), "");
        app.with_editor(|ed| ed.active_tab_mut().expect("a tab").document_mut().undo());
        let text = app.with_editor(|ed| ed.active_tab().expect("a tab").document().text());
        assert_eq!(text, "now\n");

        app.dawn_history_apply(&file, String::new(), "");
        app.with_editor(|ed| ed.save_active()).expect("saved");
        assert_eq!(fs::read_to_string(&file).expect("the file"), "");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_weekday_and_time_are_said() {
        assert_eq!(weekday_time(0), "Thu 00:00 UTC");
    }
}
