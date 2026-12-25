//! Isolated `horizon-hidl` runtime hosting one activated extension.
//!
//! Exposes a live `HostValue` (`hex`) matching `HexExtensions.Api.cs`, passing the
//! live host reference into `on_start`, lifecycle hooks, commands, and UI callbacks
//! via `Runtime::call_live` so captured closures and `hex.*` methods stay intact.
//! File reads/includes are confined to the extension's folder (or the active editor
//! snapshot) and process launches are refused.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use web_time::Instant;

use horizon_hidl::{HostData, HostMember, HostRef, HostValue, Runtime, Value, host_ref};

use crate::bridge::{AppAction, DiagnosticItem, Severity, SidebarView};
use crate::extensions::manifest::{
    ExtensionCommandInfo, ExtensionError, ExtensionManifest, ExtensionSetting,
    ExtensionViewContribution, apply_extension_value, resolve_confined_path,
};
use crate::extensions::prepared::Prepared;

const HEX_COMPAT_VERSION: &str = "1.0.3";

/// The shortest a timer may be; anything quicker is an extension spinning in the editor's tick
/// (`SHORTEST_TIMER` in `HexExtensions.Timers.cs`).
const SHORTEST_TIMER: Duration = Duration::from_millis(100);
/// How long a watched file has to be left alone before it counts as changed (`WATCH_QUIET`).
const WATCH_QUIET: Duration = Duration::from_millis(250);
/// How often watched files are looked at.
const WATCH_POLL: Duration = Duration::from_millis(250);

/// Whether `text` only says that this Hex lacks something optional the extension can use
/// ("needs a Hex with the agent harness (hex.agent)"). Older copies of the bundled agent extensions
/// say that on every start. Running without an optional module is normal, so it stays out of the
/// status bar.
#[must_use]
pub fn is_missing_capability_note(text: &str) -> bool {
    text.trim_start().starts_with("needs a Hex with ")
}

/// Notice emitted by an extension via `hex.title_note`, `hex.say`, or `hex.notify`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionNotice {
    TitleNote {
        extension_id: String,
        text: String,
    },
    Say {
        extension_id: String,
        extension_name: String,
        text: String,
    },
    Notify {
        extension_id: String,
        extension_name: String,
        text: String,
        is_error: bool,
    },
}

/// 1-based editor position used by Hex's extension API (`pretty_json`, `todo`, `text_tools`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtensionTextPos {
    pub line: usize,
    pub column: usize,
}

/// Read-only snapshot of the active editor document supplied by the app host.
#[derive(Debug, Clone, Default)]
pub struct EditorContextSnapshot {
    pub file_path: Option<PathBuf>,
    /// Shared by all extensions, a long file is not copied for each of them.
    pub lines: Arc<Vec<String>>,
    pub selection_text: String,
    pub selection_from: Option<ExtensionTextPos>,
    pub selection_to: Option<ExtensionTextPos>,
    pub caret: Option<ExtensionTextPos>,
    /// The workspace folders: with the extension's own folder, the places `hex.read`, `hex.write`,
    /// `hex.exists` and `hex.find_up` may reach (C# lets an extension reach any path).
    pub roots: Vec<PathBuf>,
}

/// Edit or navigation request queued by an extension for `app.rs` to apply to `Editor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionEditRequest {
    Select {
        extension_id: String,
        from: ExtensionTextPos,
        to: Option<ExtensionTextPos>,
    },
    ReplaceText {
        extension_id: String,
        from: ExtensionTextPos,
        to: ExtensionTextPos,
        text: String,
        caret_offset: Option<usize>,
    },
}

/// Menu item submitted via `hex.menu(...)`.
#[derive(Debug, Clone)]
pub struct ExtensionMenuItem {
    pub label: String,
    pub callback: Option<Value>,
}

/// Interactive UI request emitted by `hex.menu(...)` or `hex.prompt(...)`.
#[derive(Debug, Clone)]
pub enum ExtensionUiRequest {
    Menu {
        extension_id: String,
        items: Vec<ExtensionMenuItem>,
    },
    Prompt {
        extension_id: String,
        title: String,
        text: String,
        value: String,
        button: String,
        callback: Option<Value>,
    },
}

/// Something an extension asked to have done later (`hex.every`, `hex.after`).
#[derive(Clone)]
pub(crate) struct ExtensionTimer {
    function: Value,
    every: Duration,
    due: Instant,
    repeats: bool,
}

/// A file an extension asked to be told about (`hex.watch`).
struct WatchedFile {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    changed_at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct HostEffects {
    pub commands: Vec<(String, Value, Option<String>)>,
    pub views: Vec<ExtensionViewContribution>,
    pub notices: Vec<ExtensionNotice>,
    pub actions: Vec<AppAction>,
    pub diagnostics: Vec<(PathBuf, Vec<DiagnosticItem>)>,
    pub edits: Vec<ExtensionEditRequest>,
    pub ui_requests: Vec<ExtensionUiRequest>,
    pub printed: Vec<String>,
    pub settings_dirty: HashMap<String, Value>,
    pub settings_values: HashMap<String, Value>,
    pub editor: EditorContextSnapshot,
    pub left_side_shown: bool,
    pub right_side_shown: bool,
    pub timers: Vec<ExtensionTimer>,
    watched: Vec<WatchedFile>,
    last_watch_poll: Option<Instant>,
    /// Text for the clipboard (`hex.copy`), taken by the app host.
    pub clipboard: Vec<String>,
    /// What was last copied through Hex (`hex.copied`).
    pub copied: String,
}

/// Live `HostValue` representing `hex` inside an extension's isolated HIDL runtime.
struct HexHostValue {
    extension_id: String,
    extension_name: String,
    extension_folder: PathBuf,
    schema: Vec<ExtensionSetting>,
    effects: Rc<RefCell<HostEffects>>,
}

impl HexHostValue {
    fn fn_plain<F>(&self, f: F) -> HostMember
    where
        F: Fn(&[Value]) -> Result<HostData, String> + 'static,
    {
        HostMember::Function(Rc::new(f))
    }
}

impl HostValue for HexHostValue {
    fn type_name(&self) -> String {
        "hex".to_owned()
    }

    fn describe(&self) -> String {
        format!("hex ({})", self.extension_name)
    }

    fn get(&mut self, member: &str) -> HostMember {
        let effects = self.effects.clone();
        let ext_id = self.extension_id.clone();
        let ext_name = self.extension_name.clone();
        let ext_folder = self.extension_folder.clone();

        match member {
            "version" => Value::String(HEX_COMPAT_VERSION.to_owned()).into(),
            "name" => Value::String(ext_name).into(),
            "folder" => Value::String(ext_folder.to_string_lossy().into_owned()).into(),

            "title_note" => self.fn_plain(move |args| {
                let text = args
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .replace(['\r', '\n'], " ");
                effects.borrow_mut().notices.push(ExtensionNotice::TitleNote {
                    extension_id: ext_id.clone(),
                    text,
                });
                Ok(HostData::Value(Value::Null))
            }),
            "say" => self.fn_plain(move |args| {
                let text = args.first().and_then(Value::as_str).unwrap_or("").to_owned();
                let mut eff = effects.borrow_mut();
                eff.notices.push(ExtensionNotice::Say {
                    extension_id: ext_id.clone(),
                    extension_name: ext_name.clone(),
                    text: text.clone(),
                });
                if !is_missing_capability_note(&text) {
                    eff.actions.push(AppAction::StatusMessage {
                        text: format!("{ext_name}: {text}"),
                        is_error: false,
                    });
                }
                Ok(HostData::Value(Value::Null))
            }),
            "notify" => self.fn_plain(move |args| {
                let text = args.first().and_then(Value::as_str).unwrap_or("").to_owned();
                let is_error = args.get(1).and_then(Value::as_bool).unwrap_or(false);
                let mut eff = effects.borrow_mut();
                eff.notices.push(ExtensionNotice::Notify {
                    extension_id: ext_id.clone(),
                    extension_name: ext_name.clone(),
                    text: text.clone(),
                    is_error,
                });
                eff.actions.push(AppAction::StatusMessage {
                    text: format!("{ext_name}: {text}"),
                    is_error,
                });
                Ok(HostData::Value(Value::Null))
            }),
            "command" => self.fn_plain(move |args| {
                let name = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| "hex.command expects a command name string".to_owned())?
                    .to_owned();
                let func = args
                    .get(1)
                    .filter(|v| matches!(v, Value::Function(_)))
                    .cloned()
                    .ok_or_else(|| "hex.command expects a callable function".to_owned())?;
                let shortcut = args
                    .get(2)
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned);
                let mut eff = effects.borrow_mut();
                eff.commands.retain(|(existing, _, _)| existing != &name);
                eff.commands.push((name, func, shortcut));
                Ok(HostData::Value(Value::Null))
            }),
            "view" => self.fn_plain(move |args| {
                let spec = args
                    .first()
                    .ok_or_else(|| "hex.view expects an object".to_owned())?;
                let view_id = spec
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "a view needs an id".to_owned())?;
                let layout = spec
                    .get("layout")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "a view needs a layout".to_owned())?;
                let full_id = format!("{ext_id}.{view_id}");
                let contrib = ExtensionViewContribution {
                    extension_id: ext_id.clone(),
                    id: full_id.clone(),
                    title: spec
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&full_id)
                        .to_owned(),
                    icon: spec
                        .get("icon")
                        .and_then(Value::as_str)
                        .unwrap_or("extensions")
                        .to_owned(),
                    layout: layout.to_owned(),
                    when: spec.get("when").and_then(Value::as_str).map(str::to_owned),
                    left: spec.get("left").and_then(Value::as_bool).unwrap_or(true),
                    right: spec.get("right").and_then(Value::as_bool).unwrap_or(true),
                };
                let mut eff = effects.borrow_mut();
                eff.views.retain(|v| v.id != contrib.id);
                eff.views.push(contrib);
                Ok(HostData::Value(Value::Null))
            }),
            "setting" => {
                let schema = self.schema.clone();
                self.fn_plain(move |args| {
                    let key = args.first().and_then(Value::as_str).unwrap_or("");
                    let eff = effects.borrow();
                    if let Some(val) = eff.settings_values.get(key) {
                        return Ok(HostData::Value(val.clone()));
                    }
                    if let Some(decl) = schema.iter().find(|s| s.key == key) {
                        return Ok(HostData::Value(decl.default.clone()));
                    }
                    Ok(HostData::Value(Value::Null))
                })
            }
            "set_setting" => {
                let schema = self.schema.clone();
                self.fn_plain(move |args| {
                    let key = args
                        .first()
                        .and_then(Value::as_str)
                        .ok_or_else(|| "hex.set_setting expects a key string".to_owned())?
                        .to_owned();
                    let raw = args.get(1).cloned().unwrap_or(Value::Null);
                    let value = if let Some(decl) = schema.iter().find(|s| s.key == key) {
                        decl.fitted(&raw)
                            .ok_or_else(|| format!("value is not valid for setting '{key}'"))?
                    } else {
                        raw
                    };
                    let mut eff = effects.borrow_mut();
                    eff.settings_values.insert(key.clone(), value.clone());
                    eff.settings_dirty.insert(key, value);
                    Ok(HostData::Value(Value::Null))
                })
            }
            "show_side" => self.fn_plain(move |args| {
                let side = args.first().and_then(Value::as_str).unwrap_or("");
                let shown = args.get(1).and_then(Value::as_bool).unwrap_or(true);
                let mut eff = effects.borrow_mut();
                match side {
                    "left" => {
                        eff.left_side_shown = shown;
                        if shown {
                            eff.actions
                                .push(AppAction::RevealSidebarView(SidebarView::Explorer));
                        } else {
                            eff.actions.push(AppAction::ToggleSidebar);
                        }
                        Ok(HostData::Value(Value::Null))
                    }
                    "right" => {
                        eff.right_side_shown = shown;
                        Ok(HostData::Value(Value::Null))
                    }
                    _ => Err("the sides are \"left\" and \"right\"".to_owned()),
                }
            }),
            "side_shown" => self.fn_plain(move |args| {
                let side = args.first().and_then(Value::as_str).unwrap_or("");
                let eff = effects.borrow();
                Ok(HostData::Value(Value::Bool(if side == "left" {
                    eff.left_side_shown
                } else {
                    eff.right_side_shown
                })))
            }),
            "exists" => self.fn_plain(move |args| {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                if raw.is_empty() {
                    return Ok(HostData::Value(Value::Bool(false)));
                }
                let found = allowed_path(&ext_folder, &effects.borrow().editor, raw)
                    .is_ok_and(|path| path.exists());
                Ok(HostData::Value(Value::Bool(found)))
            }),
            "read" => self.fn_plain(move |args| {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                let text = read_confined(&ext_folder, &effects.borrow().editor, raw)?;
                Ok(HostData::Value(Value::String(text)))
            }),
            "try_read" => self.fn_plain(move |args| {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                let out = match read_confined(&ext_folder, &effects.borrow().editor, raw) {
                    Ok(text) => vec![
                        ("text".to_owned(), Value::String(text)),
                        ("error".to_owned(), Value::Null),
                    ],
                    Err(err) => vec![
                        ("text".to_owned(), Value::Null),
                        ("error".to_owned(), Value::String(err)),
                    ],
                };
                Ok(HostData::Value(Value::Object(out)))
            }),
            "write" => self.fn_plain(move |args| {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                let text = args.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
                let mut eff = effects.borrow_mut();
                let path = allowed_path(&ext_folder, &eff.editor, raw)?;
                // The file on screen is changed in its editor, one step to undo, and left for its save.
                if eff.editor.file_path.as_deref().is_some_and(|active| same_file(active, &path)) {
                    let lines = &eff.editor.lines;
                    let last = lines.len().max(1);
                    let end = ExtensionTextPos {
                        line: last,
                        column: lines.last().map_or(0, |l| l.chars().count()) + 1,
                    };
                    let unchanged = lines.join("\n") == text.replace("\r\n", "\n");
                    if !unchanged {
                        eff.edits.push(ExtensionEditRequest::ReplaceText {
                            extension_id: ext_id.clone(),
                            from: ExtensionTextPos { line: 1, column: 1 },
                            to: end,
                            text: text.replace("\r\n", "\n"),
                            caret_offset: None,
                        });
                    }
                    return Ok(HostData::Value(Value::Null));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("failed to write '{raw}': {e}"))?;
                }
                fs::write(&path, text).map_err(|e| format!("failed to write '{raw}': {e}"))?;
                Ok(HostData::Value(Value::Null))
            }),
            "find_up" => self.fn_plain(move |args| {
                let from = args.first().and_then(Value::as_str).unwrap_or("");
                let name = args.get(1).and_then(Value::as_str).unwrap_or("");
                let eff = effects.borrow();
                let start = allowed_path(&ext_folder, &eff.editor, from)?;
                let found = find_up(&start, name, &allowed_roots(&ext_folder, &eff.editor));
                Ok(HostData::Value(
                    found.map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
                ))
            }),
            "caret" => self.fn_plain(move |_| {
                let eff = effects.borrow();
                let Some(caret) = eff.editor.caret else {
                    return Ok(HostData::Value(Value::Null));
                };
                let text = eff
                    .editor
                    .lines
                    .get(caret.line.saturating_sub(1))
                    .cloned()
                    .unwrap_or_default();
                Ok(HostData::Value(Value::Object(vec![
                    ("line".to_owned(), Value::Number(caret.line as f64)),
                    ("column".to_owned(), Value::Number(caret.column as f64)),
                    ("text".to_owned(), Value::String(text)),
                    (
                        "selected".to_owned(),
                        Value::String(eff.editor.selection_text.clone()),
                    ),
                ])))
            }),
            "document" => self.fn_plain(move |_| {
                let eff = effects.borrow();
                let ed = &eff.editor;
                if ed.caret.is_none() && ed.file_path.is_none() {
                    return Ok(HostData::Value(Value::Null));
                }
                let name = ed
                    .file_path
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Untitled".to_owned());
                let defines: Vec<(String, Value)> = ed
                    .lines
                    .iter()
                    .filter_map(|line| {
                        let rest = line.trim_start().strip_prefix("#define")?;
                        if !rest.starts_with(char::is_whitespace) {
                            return None;
                        }
                        let rest = rest.trim_start();
                        let (word, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                        (!word.is_empty())
                            .then(|| (word.to_owned(), Value::String(value.trim().to_owned())))
                    })
                    .collect();
                Ok(HostData::Value(Value::Object(vec![
                    (
                        "path".to_owned(),
                        ed.file_path
                            .as_ref()
                            .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
                    ),
                    ("name".to_owned(), Value::String(name)),
                    ("text".to_owned(), Value::String(ed.lines.join("\n"))),
                    ("defines".to_owned(), Value::Object(defines)),
                    ("values".to_owned(), Value::Null),
                ])))
            }),
            "every" | "after" => {
                let repeats = member == "every";
                self.fn_plain(move |args| {
                    let seconds = args.first().and_then(Value::as_f64).unwrap_or(0.0);
                    let function = args
                        .get(1)
                        .filter(|v| matches!(v, Value::Function(_)))
                        .cloned()
                        .ok_or_else(|| "a timer needs a function to call".to_owned())?;
                    let every = if seconds.is_finite() {
                        // A year at the most, a longer wait is no timer and would overflow the clock.
                        Duration::from_secs_f64(seconds.clamp(0.0, 31_536_000.0)).max(SHORTEST_TIMER)
                    } else {
                        SHORTEST_TIMER
                    };
                    effects.borrow_mut().timers.push(ExtensionTimer {
                        function,
                        every,
                        due: Instant::now() + every,
                        repeats,
                    });
                    Ok(HostData::Value(Value::Null))
                })
            }
            "watch" => self.fn_plain(move |args| {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                let mut eff = effects.borrow_mut();
                let path = allowed_path(&ext_folder, &eff.editor, raw)?;
                if !eff.watched.iter().any(|w| same_file(&w.path, &path)) {
                    let stamp = file_stamp(&path);
                    eff.watched.push(WatchedFile { path, stamp, changed_at: None });
                }
                Ok(HostData::Value(Value::Null))
            }),
            "open" => self.fn_plain(move |args| {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                let mut eff = effects.borrow_mut();
                let path = allowed_path(&ext_folder, &eff.editor, raw)?;
                eff.actions.push(AppAction::OpenFile(path));
                Ok(HostData::Value(Value::Null))
            }),
            "copy" => self.fn_plain(move |args| {
                let text = args.first().and_then(Value::as_str).unwrap_or("").to_owned();
                let mut eff = effects.borrow_mut();
                eff.copied = text.clone();
                eff.clipboard.push(text);
                Ok(HostData::Value(Value::Null))
            }),
            "copied" => self.fn_plain(move |_| {
                Ok(HostData::Value(Value::String(effects.borrow().copied.clone())))
            }),
            "load" | "try_load" => {
                let tolerant = member == "try_load";
                self.fn_plain(move |args| {
                    let raw = args.first().and_then(Value::as_str).unwrap_or("");
                    let loaded = {
                        let eff = effects.borrow();
                        load_declarations(&ext_folder, &eff.editor, raw)
                    };
                    if !tolerant {
                        return loaded.map(|values| HostData::Value(Value::Object(values)));
                    }
                    Ok(HostData::Value(Value::Object(match loaded {
                        Ok(values) => vec![
                            ("values".to_owned(), Value::Object(values)),
                            ("error".to_owned(), Value::Null),
                        ],
                        Err(err) => vec![
                            ("values".to_owned(), Value::Null),
                            ("error".to_owned(), Value::String(err)),
                        ],
                    })))
                })
            }
            // Process launch is intentionally disabled in this host.
            "start" => self.fn_plain(move |_| {
                effects.borrow_mut().notices.push(ExtensionNotice::Notify {
                    extension_id: ext_id.clone(),
                    extension_name: ext_name.clone(),
                    text: "process launching is disabled in this host".to_owned(),
                    is_error: true,
                });
                Ok(HostData::Value(Value::Bool(false)))
            }),
            "file" => self.fn_plain(move |_| {
                Ok(HostData::Value(
                    effects
                        .borrow()
                        .editor
                        .file_path
                        .as_ref()
                        .map(|p| Value::String(p.to_string_lossy().into_owned()))
                        .unwrap_or(Value::Null),
                ))
            }),
            "lines" => self.fn_plain(move |args| {
                let eff = effects.borrow();
                let total = eff.editor.lines.len();
                if total == 0 || eff.editor.caret.is_none() {
                    return Ok(HostData::Value(Value::Null));
                }
                // Lines from 1, both ends inclusive and kept inside the file, the last never before the first.
                let first = args
                    .first()
                    .and_then(Value::as_f64)
                    .map(|n| (n.max(1.0) as usize).saturating_sub(1))
                    .unwrap_or(0)
                    .min(total - 1);
                let last = args
                    .get(1)
                    .and_then(Value::as_f64)
                    .map(|n| (n.max(1.0) as usize).saturating_sub(1))
                    .unwrap_or(total - 1)
                    .clamp(first, total - 1);
                Ok(HostData::Value(Value::Array(
                    eff.editor.lines[first..=last]
                        .iter()
                        .map(|l| Value::String(l.clone()))
                        .collect(),
                )))
            }),
            "selection" => self.fn_plain(move |_| {
                let eff = effects.borrow();
                // From before to; with nothing selected both are the caret (null when there is no code).
                let Some(caret) = eff.editor.caret else {
                    return Ok(HostData::Value(Value::Null));
                };
                let from = eff.editor.selection_from.unwrap_or(caret);
                let to = eff.editor.selection_to.unwrap_or(caret);
                Ok(HostData::Value(Value::Object(vec![
                    (
                        "text".to_owned(),
                        Value::String(eff.editor.selection_text.clone()),
                    ),
                    ("from".to_owned(), pos_to_value(from)),
                    ("to".to_owned(), pos_to_value(to)),
                    ("caret".to_owned(), pos_to_value(caret)),
                ])))
            }),
            "select" => self.fn_plain(move |args| {
                let from = args
                    .first()
                    .and_then(value_to_pos)
                    .ok_or_else(|| "hex.select expects a { line, column } position".to_owned())?;
                let to = args.get(1).and_then(value_to_pos);
                effects.borrow_mut().edits.push(ExtensionEditRequest::Select {
                    extension_id: ext_id.clone(),
                    from,
                    to,
                });
                Ok(HostData::Value(Value::Null))
            }),
            "replace_text" => self.fn_plain(move |args| {
                let from = args
                    .first()
                    .and_then(value_to_pos)
                    .ok_or_else(|| "hex.replace_text expects from { line, column }".to_owned())?;
                let to = args
                    .get(1)
                    .and_then(value_to_pos)
                    .ok_or_else(|| "hex.replace_text expects to { line, column }".to_owned())?;
                let text = args
                    .get(2)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let caret_offset = args
                    .get(3)
                    .and_then(Value::as_f64)
                    .map(|n| n.max(0.0) as usize);
                effects
                    .borrow_mut()
                    .edits
                    .push(ExtensionEditRequest::ReplaceText {
                        extension_id: ext_id.clone(),
                        from,
                        to,
                        text,
                        caret_offset,
                    });
                Ok(HostData::Value(Value::Null))
            }),
            "problems" => self.fn_plain(move |args| {
                let mut eff = effects.borrow_mut();
                let file_path = match args.first() {
                    Some(Value::String(s)) if !s.is_empty() => PathBuf::from(s),
                    _ => match eff.editor.file_path.clone() {
                        Some(p) => p,
                        None => {
                            return Ok(HostData::Value(Value::String(
                                "the file on screen has never been saved, its problems have nowhere to go"
                                    .to_owned(),
                            )));
                        }
                    },
                };
                let Some(items) = args.get(1).and_then(Value::as_array) else {
                    return Ok(HostData::Value(Value::String(
                        "hex.problems takes a list of problems".to_owned(),
                    )));
                };
                let mut diags = Vec::new();
                for item in items {
                    if item.as_object().is_none() {
                        continue;
                    }
                    let msg = item
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("something's wrong");
                    let warning = item.get("warning").and_then(Value::as_bool).unwrap_or(false);
                    let line = item
                        .get("line")
                        .and_then(Value::as_f64)
                        .map(|n| (n.max(1.0) as usize).saturating_sub(1))
                        .unwrap_or(0);
                    let column = item
                        .get("column")
                        .and_then(Value::as_f64)
                        .map(|n| (n.max(1.0) as usize).saturating_sub(1))
                        .unwrap_or(0);
                    diags.push(DiagnosticItem {
                        length: 0,
                        path: file_path.clone(),
                        line,
                        column,
                        message: format!("{ext_name}: {msg}"),
                        severity: Severity::of(!warning),
                    });
                }
                eff.diagnostics.push((file_path, diags));
                Ok(HostData::Value(Value::Null))
            }),
            "menu" => self.fn_plain(move |args| {
                let Some(raw_items) = args.first().and_then(Value::as_array) else {
                    return Ok(HostData::Value(Value::Null));
                };
                let items = raw_items
                    .iter()
                    .filter_map(|item| {
                        let label = item.get("label")?.as_str()?.to_owned();
                        let callback = item
                            .get("on_pressed")
                            .filter(|v| matches!(v, Value::Function(_)))
                            .cloned();
                        Some(ExtensionMenuItem { label, callback })
                    })
                    .collect();
                effects.borrow_mut().ui_requests.push(ExtensionUiRequest::Menu {
                    extension_id: ext_id.clone(),
                    items,
                });
                Ok(HostData::Value(Value::Null))
            }),
            "prompt" => self.fn_plain(move |args| {
                let spec = args.first().unwrap_or(&Value::Null);
                let callback = args
                    .get(1)
                    .filter(|v| matches!(v, Value::Function(_)))
                    .cloned();
                effects
                    .borrow_mut()
                    .ui_requests
                    .push(ExtensionUiRequest::Prompt {
                        extension_id: ext_id.clone(),
                        title: spec
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("Input")
                            .to_owned(),
                        text: spec
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        value: spec
                            .get("value")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        button: spec
                            .get("button")
                            .and_then(Value::as_str)
                            .unwrap_or("OK")
                            .to_owned(),
                        callback,
                    });
                Ok(HostData::Value(Value::Null))
            }),
            // Structural document / move-editor host calls (safe structured responses).
            "edit" | "edits" | "insert" | "remove" | "rename" | "reorder" => {
                self.fn_plain(move |_args| Ok(HostData::Value(Value::Bool(true))))
            }
            "undo_file" | "redo_file" => {
                self.fn_plain(move |_args| Ok(HostData::Value(Value::Bool(false))))
            }
            "pick_file" => self.fn_plain(move |_args| Ok(HostData::Value(Value::Null))),
            "sprite" => self.fn_plain(move |args| {
                let path = args
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                Ok(HostData::Value(Value::Object(vec![
                    ("path".to_owned(), Value::String(path)),
                    ("width".to_owned(), Value::Number(0.0)),
                    ("height".to_owned(), Value::Number(0.0)),
                ])))
            }),
            _ => HostMember::Missing,
        }
    }
}

/// Activated extension instance owning its isolated `horizon_hidl::Runtime`.
pub(crate) struct ActiveExtension {
    runtime: Runtime,
    hex_ref: HostRef,
    effects: Rc<RefCell<HostEffects>>,
    cancel: Arc<AtomicBool>,
    pub failed: Option<String>,
}

impl ActiveExtension {
    /// Loads `manifest.manifest_path` into a fresh isolated runtime and records metadata.
    pub fn load(
        manifest: &mut ExtensionManifest,
        initial_settings: HashMap<String, Value>,
        editor_snapshot: EditorContextSnapshot,
        left_side_shown: bool,
        right_side_shown: bool,
        prepared: Option<&Prepared>,
    ) -> Result<Self, ExtensionError> {
        let effects = Rc::new(RefCell::new(HostEffects {
            settings_values: initial_settings,
            editor: editor_snapshot,
            left_side_shown,
            right_side_shown,
            ..HostEffects::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));

        let source_name = manifest
            .manifest_path
            .strip_prefix(&manifest.folder)
            .ok()
            .and_then(|p| p.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.replace('\\', "/"))
            .unwrap_or_else(|| "extension.hor".to_owned());

        let source = match prepared.and_then(|it| it.text(&source_name)) {
            Some(text) => text.clone(),
            None => {
                fs::read_to_string(&manifest.manifest_path).map_err(|e| ExtensionError::Io {
                    path: manifest.manifest_path.clone(),
                    source: e,
                })?
            }
        };
        let mut runtime = Runtime::new()
            .with_source_name(source_name)
            .with_cancel(cancel.clone())
            .with_parsed(prepared.map(Prepared::parsed).unwrap_or_default());

        {
            let printed_eff = effects.clone();
            let ext_id = manifest.id.clone();
            let ext_name = manifest.name.clone();
            runtime = runtime.with_output(move |line| {
                let mut e = printed_eff.borrow_mut();
                e.printed.push(line.to_owned());
                e.notices.push(ExtensionNotice::Say {
                    extension_id: ext_id.clone(),
                    extension_name: ext_name.clone(),
                    text: line.to_owned(),
                });
            });
        }

        let hex_ref = host_ref(HexHostValue {
            extension_id: manifest.id.clone(),
            extension_name: manifest.name.clone(),
            extension_folder: manifest.folder.clone(),
            schema: manifest.settings.clone(),
            effects: effects.clone(),
        });
        runtime.define_host("hex", hex_ref.clone());

        let folder = manifest.folder.clone();
        let canon_folder = fs::canonicalize(&folder).ok();
        let res = runtime.run_with_resolver(
            &source,
            |name, _| Err(format!("unknown host call '{name}'")),
            |rel| {
                let rel_path = Path::new(rel);
                let normalized = if rel_path.is_absolute() {
                    let stripped = rel_path.strip_prefix(&folder).ok().or_else(|| {
                        canon_folder
                            .as_ref()
                            .and_then(|base| rel_path.strip_prefix(base).ok())
                    });
                    match stripped {
                        Some(p) => p.to_string_lossy().replace('\\', "/"),
                        None => rel.to_owned(),
                    }
                } else {
                    rel.to_owned()
                };
                if let Some(text) = prepared.and_then(|it| it.text(&normalized)) {
                    return Ok(text.clone());
                }
                let target = resolve_confined_path(&folder, &normalized)?;
                fs::read_to_string(&target).map_err(|e| format!("failed to read '{rel}': {e}"))
            },
        );

        if let Err(err) = res {
            return Err(ExtensionError::Runtime {
                extension: manifest.id.clone(),
                message: err.to_string(),
            });
        }

        if let Some(ext_value) = runtime.get("extension") {
            apply_extension_value(manifest, &ext_value);
        }

        Ok(Self {
            runtime,
            hex_ref,
            effects,
            cancel,
            failed: None,
        })
    }

    pub fn call_on_start(&mut self, id: &str) -> Result<(), ExtensionError> {
        self.raise_optional(id, "on_start", Vec::new())
    }

    /// Whether [`Self::raise_optional`] finds a function for `event`.
    pub fn listens_to(&self, event: &str) -> bool {
        matches!(self.runtime.get(event), Some(Value::Function(_)))
    }

    pub fn raise_optional(
        &mut self,
        id: &str,
        event: &str,
        args: Vec<Value>,
    ) -> Result<(), ExtensionError> {
        let Some(func @ Value::Function(_)) = self.runtime.get(event) else {
            return Ok(());
        };
        self.invoke_callback(id, &func, args)
    }

    pub fn invoke_command(&mut self, id: &str, name: &str) -> Result<(), ExtensionError> {
        let func = {
            let eff = self.effects.borrow();
            eff.commands
                .iter()
                .find(|(n, _, _)| n == name)
                .map(|(_, f, _)| f.clone())
        };
        let Some(func) = func else {
            return Err(ExtensionError::CommandNotFound {
                extension: id.to_owned(),
                command: name.to_owned(),
            });
        };
        self.invoke_callback(id, &func, Vec::new())
    }

    pub fn invoke_callback(
        &mut self,
        id: &str,
        callback: &Value,
        extra_args: Vec<Value>,
    ) -> Result<(), ExtensionError> {
        self.invoke_callback_returning(id, callback, extra_args)
            .map(|_| ())
    }

    /// Calls the extension's function `event` if it has one, with what it handed back (`None` when
    /// it has no such function), for events whose answer matters (`on_tab`).
    pub fn raise_returning(
        &mut self,
        id: &str,
        event: &str,
        args: Vec<Value>,
    ) -> Result<Option<Value>, ExtensionError> {
        let Some(func @ Value::Function(_)) = self.runtime.get(event) else {
            return Ok(None);
        };
        self.invoke_callback_returning(id, &func, args).map(Some)
    }

    fn invoke_callback_returning(
        &mut self,
        id: &str,
        callback: &Value,
        extra_args: Vec<Value>,
    ) -> Result<Value, ExtensionError> {
        if self.failed.is_some() {
            return Err(ExtensionError::Runtime {
                extension: id.to_owned(),
                message: self.failed.clone().unwrap_or_default(),
            });
        }
        self.cancel.store(false, Ordering::Relaxed);
        let mut live_args = Vec::with_capacity(extra_args.len() + 1);
        live_args.push(HostData::Host(self.hex_ref.clone()));
        for arg in extra_args {
            live_args.push(HostData::Value(arg));
        }
        match self.runtime.call_live(callback, &live_args, |_, _| {
            Err("unknown host call".to_owned())
        }) {
            Ok(returned) => Ok(returned.to_value()),
            Err(err) => {
                let msg = err.to_string();
                self.failed = Some(msg.clone());
                Err(ExtensionError::Runtime {
                    extension: id.to_owned(),
                    message: msg,
                })
            }
        }
    }

    pub fn set_setting(&mut self, key: &str, value: Value) {
        self.effects
            .borrow_mut()
            .settings_values
            .insert(key.to_owned(), value);
    }

    pub fn set_editor_snapshot(&mut self, snapshot: EditorContextSnapshot) {
        self.effects.borrow_mut().editor = snapshot;
    }

    pub fn set_sides(&mut self, left: bool, right: bool) {
        let mut eff = self.effects.borrow_mut();
        eff.left_side_shown = left;
        eff.right_side_shown = right;
    }

    pub fn command_infos(&self, ext_id: &str, ext_name: &str) -> Vec<ExtensionCommandInfo> {
        self.effects
            .borrow()
            .commands
            .iter()
            .map(|(name, _, shortcut)| ExtensionCommandInfo {
                id: format!("ext:{ext_id}:{name}"),
                title: name.clone(),
                extension_id: ext_id.to_owned(),
                extension_name: ext_name.to_owned(),
                name: name.clone(),
                shortcut: shortcut.clone(),
            })
            .collect()
    }

    pub fn views(&self) -> Vec<ExtensionViewContribution> {
        self.effects.borrow().views.clone()
    }

    pub fn effects_mut(&self) -> std::cell::RefMut<'_, HostEffects> {
        self.effects.borrow_mut()
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Whether anything is waiting on the clock (a timer or a watched file), so the host can skip
    /// the per-frame call when nothing is.
    pub fn has_scheduled_work(&self) -> bool {
        let eff = self.effects.borrow();
        !eff.timers.is_empty() || !eff.watched.is_empty()
    }

    /// Whether a timer is due or watched files are due a look, so the host can bring the editor
    /// snapshot up to date before [`Self::run_due_timers`] and [`Self::changed_watched_files`].
    pub fn work_due(&self) -> bool {
        let eff = self.effects.borrow();
        let now = Instant::now();
        eff.timers.iter().any(|t| now >= t.due)
            || (!eff.watched.is_empty()
                && eff
                    .last_watch_poll
                    .is_none_or(|last| now.duration_since(last) >= WATCH_POLL))
    }

    /// Calls the timers that are due: `hex.after` ones once, `hex.every` ones and then again later.
    pub fn run_due_timers(&mut self, id: &str) -> Result<(), ExtensionError> {
        let due: Vec<Value> = {
            let mut eff = self.effects.borrow_mut();
            if eff.timers.is_empty() {
                return Ok(());
            }
            let now = Instant::now();
            let mut due = Vec::new();
            let mut keep = Vec::with_capacity(eff.timers.len());
            for mut timer in eff.timers.drain(..) {
                if now < timer.due {
                    keep.push(timer);
                    continue;
                }
                due.push(timer.function.clone());
                if timer.repeats {
                    timer.due = now + timer.every;
                    keep.push(timer);
                }
            }
            eff.timers = keep;
            due
        };
        for function in due {
            self.invoke_callback(id, &function, Vec::new())?;
        }
        Ok(())
    }

    /// The watched files that changed and have been left alone since (`on_file_changed`).
    pub fn changed_watched_files(&mut self) -> Vec<PathBuf> {
        let mut eff = self.effects.borrow_mut();
        if eff.watched.is_empty() {
            return Vec::new();
        }
        let now = Instant::now();
        if eff
            .last_watch_poll
            .is_some_and(|last| now.duration_since(last) < WATCH_POLL)
        {
            return Vec::new();
        }
        eff.last_watch_poll = Some(now);
        let mut changed = Vec::new();
        for watched in &mut eff.watched {
            let stamp = file_stamp(&watched.path);
            if stamp != watched.stamp {
                watched.stamp = stamp;
                watched.changed_at = Some(now);
            }
            if watched
                .changed_at
                .is_some_and(|at| now.duration_since(at) >= WATCH_QUIET)
            {
                watched.changed_at = None;
                changed.push(watched.path.clone());
            }
        }
        changed
    }

    /// Text the extension copied (`hex.copy`) for the host to put on the clipboard.
    pub fn take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.effects.borrow_mut().clipboard)
    }
}

/// Reads a file for an extension: the file on screen as it is in the editor, the rest from disk.
fn read_confined(
    folder: &Path,
    editor: &EditorContextSnapshot,
    raw: &str,
) -> Result<String, String> {
    let target = allowed_path(folder, editor, raw)?;
    if editor
        .file_path
        .as_deref()
        .is_some_and(|active| same_file(active, &target))
    {
        return Ok(editor.lines.join("\n"));
    }
    fs::read_to_string(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("There is no '{raw}' to read.")
        } else {
            format!("failed to read '{raw}': {e}")
        }
    })
}

/// The places an extension may reach: its own folder, the workspace folders and the file on screen.
fn allowed_roots(folder: &Path, editor: &EditorContextSnapshot) -> Vec<PathBuf> {
    let mut roots = vec![folder.to_path_buf()];
    roots.extend(editor.roots.iter().cloned());
    roots
}

/// A path an extension gave (from its folder unless it is rooted, as `PathFor` in C#), cleaned of
/// `.` and `..`, which must stay inside the extension's folder, a workspace folder or be the file
/// on screen. Symbolic links are looked through, so a link out of a folder does not lead out.
fn allowed_path(
    folder: &Path,
    editor: &EditorContextSnapshot,
    raw: &str,
) -> Result<PathBuf, String> {
    path_within(folder, &editor.roots, editor.file_path.as_deref(), raw)
}

/// [`allowed_path`] with the folders beside its own, or single files, that the extension may reach.
pub(super) fn path_within(
    folder: &Path,
    roots: &[PathBuf],
    on_screen: Option<&Path>,
    raw: &str,
) -> Result<PathBuf, String> {
    if raw.trim().is_empty() {
        return Err("a path is needed".to_owned());
    }
    let given = Path::new(raw);
    let joined = if given.is_absolute() {
        given.to_path_buf()
    } else {
        folder.join(given)
    };
    let path = lexical_clean(&joined);
    if on_screen.is_some_and(|active| same_file(active, &path)) {
        return Ok(path);
    }
    let real = canonical_lenient(&path);
    let own = std::iter::once(folder).chain(roots.iter().map(PathBuf::as_path));
    let inside = own
        .into_iter()
        .any(|root| real.starts_with(canonical_lenient(&lexical_clean(root))));
    if inside {
        Ok(path)
    } else {
        Err(format!(
            "path '{raw}' is outside the extension folder and the workspace"
        ))
    }
}

/// `.` and `..` taken out of a path without looking at the disk.
fn lexical_clean(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The real path of the deepest part of `path` that exists, with the rest put back.
pub(super) fn canonical_lenient(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path.to_path_buf();
    loop {
        if let Ok(real) = fs::canonicalize(&at) {
            let mut out = real;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = at.file_name().map(|n| n.to_owned()) else {
            return path.to_path_buf();
        };
        rest.push(name);
        if !at.pop() {
            return path.to_path_buf();
        }
    }
}

pub(super) fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let (a, b) = (canonical_lenient(a), canonical_lenient(b));
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// The nearest folder at or over `from` that has something called `name` in it, never leaving
/// `roots` (C# `FindUp`).
pub(super) fn find_up(from: &Path, name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let roots: Vec<PathBuf> = roots
        .iter()
        .map(|r| canonical_lenient(&lexical_clean(r)))
        .collect();
    let mut at = if from.is_dir() {
        Some(from.to_path_buf())
    } else {
        from.parent().map(Path::to_path_buf)
    };
    while let Some(dir) = at {
        if !roots
            .iter()
            .any(|root| canonical_lenient(&dir).starts_with(root))
        {
            return None;
        }
        if dir.join(name).exists() {
            return Some(dir);
        }
        at = dir.parent().map(Path::to_path_buf);
    }
    None
}

pub(super) fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Runs a file of HIDL for an extension and hands back what it declared, includes read from next
/// to it (`LoadForExtension`). Runs in a runtime of its own with nothing handed to it.
fn load_declarations(
    folder: &Path,
    editor: &EditorContextSnapshot,
    raw: &str,
) -> Result<Vec<(String, Value)>, String> {
    let path = allowed_path(folder, editor, raw)?;
    let source = read_confined(folder, editor, raw)?;
    let base = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| folder.to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let mut runtime = Runtime::new()
        .with_source_name(path.to_string_lossy().into_owned())
        .with_cancel(cancel);
    let editor = editor.clone();
    let folder = folder.to_path_buf();
    runtime
        .run_with_resolver(
            &source,
            |name, _| Err(format!("unknown host call '{name}'")),
            |rel| read_confined(&folder, &editor, &base.join(rel).to_string_lossy()),
        )
        .map_err(|err| err.to_string())?;
    Ok(runtime.globals())
}

fn pos_to_value(pos: ExtensionTextPos) -> Value {
    Value::Object(vec![
        ("line".to_owned(), Value::Number(pos.line as f64)),
        ("column".to_owned(), Value::Number(pos.column as f64)),
    ])
}

fn value_to_pos(value: &Value) -> Option<ExtensionTextPos> {
    let line = value.get("line")?.as_f64()?.max(1.0) as usize;
    let column = value.get("column")?.as_f64()?.max(1.0) as usize;
    Some(ExtensionTextPos { line, column })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::manifest::{
        ExtensionManifestFormat, ExtensionSource, parse_hidl_manifest,
    };

    #[test]
    fn move_editor_loads_with_relative_includes() {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("extensions")
            .join("move_editor");
        let manifest_path = folder.join("extension.hor");
        if !manifest_path.is_file() {
            return;
        }
        let source_text =
            std::fs::read_to_string(&manifest_path).expect("read move_editor manifest");
        let mut manifest = parse_hidl_manifest(
            &folder,
            &manifest_path,
            ExtensionSource::BuiltIn,
            &source_text,
        )
        .expect("parse move_editor manifest");
        assert_eq!(manifest.format, ExtensionManifestFormat::Hidl);
        let active = ActiveExtension::load(
            &mut manifest,
            HashMap::new(),
            EditorContextSnapshot::default(),
            true,
            true,
            None,
        )
        .expect("move_editor should load with relative includes");
        assert!(active.failed.is_none());
    }
}
