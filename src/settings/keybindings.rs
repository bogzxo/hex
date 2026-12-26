//! Keyboard shortcut bindings, Visual Studio key layer, conflict detection,
//! filter parsing, and `dawn_keys.hor` persistence.
//!
//! Port of `DawnScene.Keys.cs`, `DawnScene.Keys.VisualStudio.cs`, and
//! `DawnScene.KeysWindow.Conflicts.cs`.

use super::shared::{Entries, FileMistake, LastSynced, common_after, merged, taken_from};
use crate::app::commands::canonical_command_id;
use crate::bridge::{AppAction, CommandDescriptor};
use horizon_hidl::{HidlDocument, HidlObject, Value, read_some_declarations};
use horizon_ui::commands::{KeyChord, format_chord, parse_chord, tidy_shortcut};
use horizon_ui::settings::{SettingsReadError, SettingsStorage};
use std::{
    collections::HashSet,
    io,
    path::Path,
};
use thiserror::Error;

/// Errors returned by explicit keybinding file operations.
#[derive(Debug, Error)]
pub enum KeybindingsError {
    #[error("keys parse error: {0}")]
    Parse(String),
    #[error("{0}")]
    Mistake(FileMistake),
    #[error("keys I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Filter tokens accepted by the Keyboard Shortcuts search box.
pub const MODIFIED_TOKEN: &str = "@modified";
pub const CONFLICTS_TOKEN: &str = "@conflicts";
pub const SOURCE_TOKEN: &str = "@source:";
pub const WHEN_TOKEN: &str = "@when:";

/// Where a shortcut binding originated (shown in the Source column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeySource {
    #[default]
    Default,
    User,
    Extension,
}

impl KeySource {
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "default" => Some(Self::Default),
            "user" => Some(Self::User),
            "extension" => Some(Self::Extension),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::User => "User",
            Self::Extension => "Extension",
        }
    }
}

/// Context scope in which a shortcut is active (`when` clause).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyWhen {
    #[default]
    Global,
    Editor,
    Designer,
    Terminal,
    Palette,
    Settings,
}

impl KeyWhen {
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "global" | "always" => Some(Self::Global),
            "editor" | "code" => Some(Self::Editor),
            "designer" | "layout" => Some(Self::Designer),
            "terminal" | "dusk" => Some(Self::Terminal),
            "palette" => Some(Self::Palette),
            "settings" => Some(Self::Settings),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "",
            Self::Editor => "editor",
            Self::Designer => "designer",
            Self::Terminal => "terminal",
            Self::Palette => "palette",
            Self::Settings => "settings",
        }
    }

    /// Two bindings clash when either is global or both target the same context.
    pub const fn overlaps(self, other: Self) -> bool {
        matches!(self, Self::Global)
            || matches!(other, Self::Global)
            || (self as u8) == (other as u8)
    }
}

/// Resolution choice when a new shortcut collides with an existing command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyClash {
    Replace,
    KeepBoth,
    Cancel,
}

/// Parsed filter query from the Keyboard Shortcuts search bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeysFilter {
    pub words: Vec<String>,
    pub modified: bool,
    pub conflicts: bool,
    pub source: Option<KeySource>,
    pub when: Option<KeyWhen>,
    pub unknown: bool,
}

impl KeysFilter {
    /// Parses plain search words plus `@modified`, `@conflicts`, `@source:*`, and `@when:*`.
    pub fn parse(typed: &str) -> Self {
        let mut out = Self::default();
        for word in typed.split_whitespace() {
            if word.eq_ignore_ascii_case(MODIFIED_TOKEN) {
                out.modified = true;
            } else if word.eq_ignore_ascii_case(CONFLICTS_TOKEN) {
                out.conflicts = true;
            } else if let Some(rest) = strip_prefix_ignore_ascii_case(word, WHEN_TOKEN) {
                if rest.is_empty() {
                    continue;
                }
                if let Some(parsed) = KeyWhen::parse(rest) {
                    out.when = Some(parsed);
                } else {
                    out.unknown = true;
                }
            } else if let Some(rest) = strip_prefix_ignore_ascii_case(word, SOURCE_TOKEN) {
                if rest.is_empty() {
                    continue;
                }
                if let Some(parsed) = KeySource::parse(rest) {
                    out.source = Some(parsed);
                } else {
                    out.unknown = true;
                }
            } else {
                out.words.push(word.to_ascii_lowercase());
            }
        }
        out
    }
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// A shortcut contributed by an enabled extension (read-only in Keyboard Shortcuts UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionShortcut {
    pub extension: String,
    pub name: String,
    pub key: String,
}

impl ExtensionShortcut {
    pub fn display_name(&self) -> String {
        format!("{}: {}", self.extension, self.name)
    }
}

/// One command row managed by [`Keybindings`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBindingEntry {
    pub command_id: String,
    pub label: String,
    pub category: String,
    pub default_shortcut: String,
    pub shortcut: String,
    pub when: KeyWhen,
    pub source: KeySource,
    pub while_typing: bool,
}

/// A detected shortcut collision between two bindings (exact or chord-prefix overlap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyConflict {
    pub command_id: String,
    pub label: String,
    pub shortcut: String,
    pub conflicts_with: Vec<String>,
}

/// `text` with the shortcuts in it written the way this system writes them.
pub fn keys_shown(text: &str) -> String {
    keys_shown_on(cfg!(target_os = "macos"), text)
}

fn keys_shown_on(mac: bool, text: &str) -> String {
    let held = |word: &str| {
        ["Ctrl+", "Shift+", "Alt+", "RawCtrl+"]
            .iter()
            .any(|k| word.starts_with(k))
    };
    let mut shown = String::with_capacity(text.len());
    for word in text.split_inclusive([' ', '(', ')']) {
        let mut keys = word.trim_end_matches([' ', '(', ')']);
        if let Some(sentence) = keys.strip_suffix('.').filter(|k| !k.ends_with('+')) {
            keys = sentence;
        }
        if held(keys) {
            shown.push_str(&horizon_ui::display::shortcut_shown(keys, mac));
            shown.push_str(&word[keys.len()..]);
        } else {
            shown.push_str(word);
        }
    }
    shown
}

/// Back and forward through the places one was at. Option with the arrows goes by words on macOS.
pub const GO_BACK: &str = if cfg!(target_os = "macos") {
    "RawCtrl+-"
} else {
    "Alt+Left"
};
pub const GO_FORWARD: &str = if cfg!(target_os = "macos") {
    "RawCtrl+Shift+-"
} else {
    "Alt+Right"
};

/// macOS hides a program with Command and H, so the key every editor there has for it.
pub const REPLACE: &str = if cfg!(target_os = "macos") {
    "Ctrl+Alt+F"
} else {
    "Ctrl+H"
};

/// macOS hides all other programs with Option, Command and H.
pub const TIME_MACHINE: &str = if cfg!(target_os = "macos") {
    "RawCtrl+Alt+H"
} else {
    "Ctrl+Alt+H"
};

pub const QUIT: &str = if cfg!(target_os = "macos") {
    "Ctrl+Q"
} else {
    "Alt+F4"
};

/// The key that is shown for Redo. The other one of the two works as well.
pub const REDO: &str = if cfg!(target_os = "macos") {
    "Ctrl+Shift+Z"
} else {
    "Ctrl+Y"
};

/// Visual Studio keymap overlay matching `DawnScene.Keys.VisualStudio.cs`.
pub const VISUAL_STUDIO_LAYER: &[(&str, &str)] = &[
    ("designer_selection.zoom_in", "Ctrl+Shift+."),
    ("designer_selection.zoom_out", "Ctrl+Shift+,"),
    ("places.back", "Ctrl+-"),
    ("places.forward", "Ctrl+Shift+-"),
    ("code_server.format_document", "Ctrl+K Ctrl+D"),
    ("settings_window.open", ""),
    ("code.collapse_to_definitions", "Ctrl+M Ctrl+O"),
    ("code.toggle_all_outlining", "Ctrl+M Ctrl+L"),
    ("menus.tab_moves_focus", ""),
    // Its Ctrl+K Ctrl+/ toggles a comment there.
    ("edit.fold_comments", ""),
    ("tests.show", "Ctrl+E T"),
    ("code.duplicate_line", "Ctrl+D"),
    ("code.add_next_occurrence", "Shift+Alt+."),
    ("code.select_all_occurrences", "Shift+Alt+;"),
    ("code.copy_line_up", ""),
    ("code.copy_line_down", ""),
    ("menus.split_editor", ""),
    ("menus.problems", "Ctrl+\\ Ctrl+E"),
    ("code_server.show_hover", "Ctrl+K Ctrl+I"),
    ("menus.explorer", "Ctrl+Alt+L"),
    ("documents.close", "Ctrl+F4"),
    ("documents.reopen_closed", ""),
    ("find_menu.go_to_file", "Ctrl+Shift+T"),
    ("edit.open_line_above", "Ctrl+Enter"),
    ("edit.open_line_below", "Ctrl+Shift+Enter"),
];

/// Secondary shortcuts active when Visual Studio keys are enabled.
pub const VISUAL_STUDIO_EXTRAS: &[(&str, &str)] = &[
    ("go_to_all.command", "Ctrl+,"),
    ("code.rename_symbol", "Ctrl+R Ctrl+R"),
    ("places.back", GO_BACK),
    ("places.forward", GO_FORWARD),
    ("code_server.show_hover", "Ctrl+Shift+I"),
    ("menus.explorer", "Ctrl+Shift+E"),
    ("documents.close", "Ctrl+W"),
    ("find_menu.go_to_file", "Ctrl+P"),
    ("find_menu.go_to_file", "Ctrl+;"),
    #[cfg(not(target_os = "macos"))]
    ("menus.command_palette", "Ctrl+Q"),
    ("code_server.format_document", "Ctrl+E Ctrl+D"),
    ("code.toggle_comment", "Ctrl+K Ctrl+/"),
    ("code.next_problem", "Ctrl+Shift+F12"),
    ("code.go_to_bracket", "Ctrl+]"),
    ("code_server.quick_fix", "Alt+Enter"),
];

/// Secondary shortcuts active regardless of keymap layer.
pub const DEFAULT_EXTRAS: &[(&str, &str)] = &[
    ("code_server.format_document", "Ctrl+K Ctrl+D"),
    // While a program is debugged the key is that of Step Into.
    ("view.full_screen", "F11"),
    #[cfg(target_os = "macos")]
    ("edit.redo", "Ctrl+Y"),
];

/// Canonical default command descriptors for Hex's core workbench actions.
pub fn default_hex_commands() -> Vec<CommandDescriptor> {
    vec![
        CommandDescriptor {
            id: "file.new",
            label: "New File",
            category: "File",
            shortcut: "",
            action: AppAction::NewFile,
        },
        CommandDescriptor {
            id: "file.open",
            label: "Open File",
            category: "File",
            shortcut: "Ctrl+O",
            action: AppAction::OpenFileDialog,
        },
        CommandDescriptor {
            id: "welcome.open_folder",
            label: "Open Folder",
            category: "File",
            shortcut: "Ctrl+Alt+O",
            action: AppAction::OpenFolderDialog,
        },
        CommandDescriptor {
            id: "file.save",
            label: "Save",
            category: "File",
            shortcut: "Ctrl+S",
            action: AppAction::SaveActive,
        },
        CommandDescriptor {
            id: "file.save_as",
            label: "Save As",
            category: "File",
            shortcut: "",
            action: AppAction::SaveActiveAs,
        },
        CommandDescriptor {
            id: "file.save_all",
            label: "Save All",
            category: "File",
            shortcut: "Ctrl+Shift+S",
            action: AppAction::SaveAll,
        },
        CommandDescriptor {
            id: "documents.close",
            label: "Close Tab",
            category: "File",
            shortcut: "Ctrl+W",
            action: AppAction::CloseActiveTab,
        },
        CommandDescriptor {
            id: "settings_window.open",
            label: "Settings",
            category: "File",
            shortcut: "Ctrl+,",
            action: AppAction::OpenSettings,
        },
        CommandDescriptor {
            id: "menus.shortcuts",
            label: "Keyboard Shortcuts",
            category: "File",
            shortcut: "Ctrl+K Ctrl+S",
            action: AppAction::RunCommand("open_shortcuts".to_string()),
        },
        CommandDescriptor {
            id: "file.exit",
            label: "Exit",
            category: "File",
            shortcut: QUIT,
            action: AppAction::Quit,
        },
        CommandDescriptor {
            id: "edit.undo",
            label: "Undo",
            category: "Edit",
            shortcut: "Ctrl+Z",
            action: AppAction::Undo,
        },
        CommandDescriptor {
            id: "edit.redo",
            label: "Redo",
            category: "Edit",
            shortcut: REDO,
            action: AppAction::Redo,
        },
        CommandDescriptor {
            id: "edit.find",
            label: "Find",
            category: "Edit",
            shortcut: "Ctrl+F",
            action: AppAction::FindInFile,
        },
        CommandDescriptor {
            id: "find_menu.find_in_files",
            label: "Find in Files",
            category: "Edit",
            shortcut: "Ctrl+Shift+F",
            action: AppAction::OpenFindInFiles,
        },
        CommandDescriptor {
            id: "code_server.format_document",
            label: "Format Document",
            category: "Edit",
            shortcut: "Shift+Alt+F",
            action: AppAction::FormatActive,
        },
        CommandDescriptor {
            id: "code_server.trigger_completion",
            label: "Trigger Suggest",
            category: "Edit",
            shortcut: "Ctrl+Space",
            action: AppAction::TriggerCompletion,
        },
        CommandDescriptor {
            id: "lsp.code_actions",
            label: "Quick Fixes and Actions",
            category: "Edit",
            shortcut: "Ctrl+.",
            action: AppAction::RunCommand("lsp.code_actions".to_owned()),
        },
        CommandDescriptor {
            id: "code_server.go_to_definition",
            label: "Go to Definition",
            category: "Go",
            shortcut: "F12",
            action: AppAction::GoToDefinition,
        },
        CommandDescriptor {
            id: "code_server.find_references",
            label: "Find All References",
            category: "Go",
            shortcut: "Shift+Alt+F12",
            action: AppAction::FindReferences,
        },
        CommandDescriptor {
            id: "find_menu.go_to_file",
            label: "Go to File",
            category: "Go",
            shortcut: "Ctrl+P",
            action: AppAction::OpenQuickOpen,
        },
        CommandDescriptor {
            id: "menus.command_palette",
            label: "Command Palette",
            category: "View",
            shortcut: "Ctrl+Shift+P",
            action: AppAction::ToggleCommandPalette,
        },
        CommandDescriptor {
            id: "view.toggle_sidebar",
            label: "Toggle Primary Side Bar",
            category: "View",
            shortcut: "Ctrl+B",
            action: AppAction::ToggleSidebar,
        },
        CommandDescriptor {
            id: "view.toggle_panel",
            label: "Toggle Panel",
            category: "View",
            shortcut: "Ctrl+J",
            action: AppAction::ToggleBottomPanel,
        },
        CommandDescriptor {
            id: "menus.explorer",
            label: "Explorer",
            category: "View",
            shortcut: "Ctrl+Shift+E",
            action: AppAction::ShowSidebarView(crate::bridge::SidebarView::Explorer),
        },
        CommandDescriptor {
            id: "menus.source_control",
            label: "Source Control",
            category: "View",
            shortcut: "Ctrl+Shift+G",
            action: AppAction::ShowSidebarView(crate::bridge::SidebarView::SourceControl),
        },
        CommandDescriptor {
            id: "menus.problems",
            label: "Problems",
            category: "View",
            shortcut: "Ctrl+Shift+M",
            action: AppAction::ShowBottomTab(crate::bridge::BottomTab::Problems),
        },
        CommandDescriptor {
            id: "menus.output",
            label: "Output",
            category: "View",
            shortcut: "",
            action: AppAction::ShowBottomTab(crate::bridge::BottomTab::Output),
        },
        CommandDescriptor {
            id: "terminal.new",
            label: "New Terminal",
            category: "Terminal",
            shortcut: "Ctrl+Shift+`",
            action: AppAction::NewTerminal,
        },
        CommandDescriptor {
            id: "view.zoom_in",
            label: "Zoom In",
            category: "View",
            shortcut: "Ctrl+=",
            action: AppAction::ZoomIn,
        },
        CommandDescriptor {
            id: "view.zoom_out",
            label: "Zoom Out",
            category: "View",
            shortcut: "Ctrl+-",
            action: AppAction::ZoomOut,
        },
        CommandDescriptor {
            id: "view.zoom_reset",
            label: "Reset Zoom",
            category: "View",
            shortcut: "Ctrl+0",
            action: AppAction::ZoomReset,
        },
        CommandDescriptor {
            id: "tabs.next",
            label: "Next Tab",
            category: "View",
            shortcut: "Ctrl+PageDown",
            action: AppAction::NextTab,
        },
        CommandDescriptor {
            id: "tabs.prev",
            label: "Previous Tab",
            category: "View",
            shortcut: "Ctrl+PageUp",
            action: AppAction::PrevTab,
        },
    ]
}

/// Manages default shortcuts, the optional Visual Studio layer, user overrides (`dawn_keys.hor`),
/// extension shortcuts, and conflict queries.
///
/// `Keybindings::default()` performs no I/O and loads no files from disk.
#[derive(Debug, Clone)]
pub struct Keybindings {
    entries: Vec<KeyBindingEntry>,
    /// User hand-rebound entries `(command_id, tidy_shortcut)` in change order.
    rebound: Vec<(String, String)>,
    /// Entries placed by the active Visual Studio layer (excluded when saving `dawn_keys.hor`).
    layer_keys: Vec<(String, String)>,
    /// Read-only extension shortcuts checked for conflicts.
    extension_keys: Vec<ExtensionShortcut>,
    /// Whether the Visual Studio layer is currently applied.
    visual_studio_layer_on: bool,
    /// Keys removed from defaults during layer/rebind updates.
    keys_taken: HashSet<String>,
    synced: LastSynced<Entries<String>>,
}

impl Default for Keybindings {
    fn default() -> Self {
        Self::from_commands(&default_hex_commands())
    }
}

impl Keybindings {
    /// Creates an empty binding registry without default commands or I/O.
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
            rebound: Vec::new(),
            layer_keys: Vec::new(),
            extension_keys: Vec::new(),
            visual_studio_layer_on: false,
            keys_taken: HashSet::new(),
            synced: LastSynced::default(),
        }
    }

    /// Creates a binding registry seeded from command descriptors.
    pub fn from_commands(commands: &[CommandDescriptor]) -> Self {
        let entries = commands
            .iter()
            .map(|cmd| {
                let tidy = if cmd.shortcut.is_empty() {
                    String::new()
                } else {
                    tidy_shortcut(cmd.shortcut).unwrap_or_else(|| cmd.shortcut.to_string())
                };
                KeyBindingEntry {
                    command_id: cmd.id.to_string(),
                    label: trim_label(cmd.label).to_string(),
                    category: cmd.category.to_string(),
                    default_shortcut: tidy.clone(),
                    shortcut: tidy,
                    when: KeyWhen::Global,
                    source: KeySource::Default,
                    while_typing: true,
                }
            })
            .collect();
        Self {
            entries,
            rebound: Vec::new(),
            layer_keys: Vec::new(),
            extension_keys: Vec::new(),
            visual_studio_layer_on: false,
            keys_taken: HashSet::new(),
            synced: LastSynced::default(),
        }
    }

    pub fn entries(&self) -> &[KeyBindingEntry] {
        &self.entries
    }

    pub fn extension_keys(&self) -> &[ExtensionShortcut] {
        &self.extension_keys
    }

    pub fn set_extension_keys(&mut self, keys: Vec<ExtensionShortcut>) {
        self.extension_keys = keys;
    }

    pub fn visual_studio_layer_on(&self) -> bool {
        self.visual_studio_layer_on
    }

    /// Returns only user hand-changed bindings (excluding the Visual Studio layer).
    pub fn hand_keys(&self) -> Vec<(String, String)> {
        self.rebound
            .iter()
            .filter(|pair| !self.layer_keys.contains(pair))
            .cloned()
            .collect()
    }

    /// Finds the active shortcut of a command.
    pub fn shortcut_of(&self, command: &str) -> Option<&str> {
        self.entries.iter().find(|e| e.command_id == command).map(|e| e.shortcut.as_str())
    }

    /// Registers an additional command binding if its command id is not yet present.
    pub fn register(&mut self, mut entry: KeyBindingEntry) {
        entry.label = trim_label(&entry.label).to_string();
        if !entry.default_shortcut.is_empty() {
            entry.default_shortcut = tidy_shortcut(&entry.default_shortcut)
                .unwrap_or_else(|| entry.default_shortcut.clone());
        }
        if !entry.shortcut.is_empty() {
            entry.shortcut = tidy_shortcut(&entry.shortcut).unwrap_or_else(|| entry.shortcut.clone());
        }
        if !self.entries.iter().any(|e| e.command_id == entry.command_id) {
            self.entries.push(entry);
        }
    }

    /// Applies or removes the Visual Studio shortcut layer while preserving user hand overrides.
    pub fn apply_layer(&mut self, visual_studio: bool, force: bool) {
        if !force && visual_studio == self.visual_studio_layer_on {
            return;
        }
        let hand = self.hand_keys();

        // Restore all defaults first.
        for entry in &mut self.entries {
            entry.shortcut = entry.default_shortcut.clone();
            entry.source = KeySource::Default;
        }
        self.rebound.clear();
        self.layer_keys.clear();
        self.keys_taken.clear();
        self.visual_studio_layer_on = visual_studio;

        if visual_studio {
            for &(cmd_id, key) in VISUAL_STUDIO_LAYER {
                if let Some(command) = self
                    .entries
                    .iter()
                    .find(|e| {
                        e.command_id == cmd_id || e.command_id == canonical_command_id(cmd_id)
                    })
                    .map(|e| e.command_id.clone())
                {
                    let _ = self.rebind(&command, key, false);
                }
            }
            self.layer_keys = self.rebound.clone();
        }

        // Reapply user hand overrides on top without stripping shared keys.
        for (command, key) in hand {
            let _ = self.rebind(&command, &key, true);
        }
    }

    /// Rebinds a command (by its id) to `written` (`""` clears the shortcut).
    /// When `keep_others` is `false`, overlapping conflicting commands have their key cleared.
    pub fn rebind(&mut self, command: &str, written: &str, keep_others: bool) -> bool {
        let wanted = command.to_string();
        let Some(target_idx) = self.entries.iter().position(|e| e.command_id == wanted) else {
            return false;
        };

        let parsed: Option<KeyChord> = if written.trim().is_empty() {
            None
        } else {
            match parse_chord(written) {
                Some(chord) => Some(chord),
                None => return false,
            }
        };

        let target_when = self.entries[target_idx].when;
        let old_shortcut = self.entries[target_idx].shortcut.clone();
        if !old_shortcut.is_empty() {
            self.keys_taken.insert(old_shortcut);
        }

        let tidy = parsed.map(format_chord).unwrap_or_default();
        if let Some(new_chord) = parsed {
            if !keep_others {
                let to_clear: Vec<(usize, String)> = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(idx, other)| {
                        *idx != target_idx
                            && other.command_id != wanted
                            && !other.shortcut.is_empty()
                            && other.when.overlaps(target_when)
                            && parse_chord(&other.shortcut)
                                .is_some_and(|other_chord| chords_overlap(new_chord, other_chord))
                    })
                    .map(|(idx, other)| (idx, other.command_id.clone()))
                    .collect();

                for (idx, other_command) in to_clear {
                    self.entries[idx].shortcut.clear();
                    self.entries[idx].source = KeySource::User;
                    self.rebound.retain(|(c, _)| c != &other_command);
                    self.rebound.push((other_command, String::new()));
                }
            }
            self.keys_taken.insert(tidy.clone());
        }

        self.rebound.retain(|(c, _)| c != &wanted);
        self.rebound.push((wanted.clone(), tidy.clone()));
        for entry in &mut self.entries {
            if entry.command_id == wanted {
                entry.shortcut = tidy.clone();
                entry.source = KeySource::User;
            }
        }
        true
    }

    /// Resets a single command back to its default shortcut (removing any hand override).
    pub fn reset_command(&mut self, command: &str) -> bool {
        let Some(default_key) = self
            .entries
            .iter()
            .find(|e| e.command_id == command)
            .map(|e| e.default_shortcut.clone())
        else {
            return false;
        };
        self.rebound.retain(|(c, _)| c != command);
        self.layer_keys.retain(|(c, _)| c != command);
        for entry in &mut self.entries {
            if entry.command_id == command {
                entry.shortcut = default_key.clone();
                entry.source = KeySource::Default;
            }
        }
        true
    }

    /// Resets every hand override and re-applies the active layer.
    pub fn reset_all(&mut self) {
        self.rebound.clear();
        self.layer_keys.clear();
        let layer = self.visual_studio_layer_on;
        self.apply_layer(layer, true);
    }

    /// Returns the labels of all overlapping commands (including extension shortcuts) for a candidate binding of `command`.
    pub fn overlaps_on(&self, tidy: &str, command: &str) -> Vec<String> {
        let Some(chord) = parse_chord(tidy) else {
            return Vec::new();
        };
        let when = self
            .entries
            .iter()
            .find(|e| e.command_id == command)
            .map(|e| e.when)
            .unwrap_or(KeyWhen::Global);

        let mut clashes = Vec::new();
        for entry in &self.entries {
            if entry.command_id == command || entry.shortcut.is_empty() {
                continue;
            }
            if !entry.when.overlaps(when) {
                continue;
            }
            if let Some(other) = parse_chord(&entry.shortcut)
                && chords_overlap(chord, other)
                && !clashes.contains(&entry.label)
            {
                clashes.push(entry.label.clone());
            }
        }
        for ext in &self.extension_keys {
            if let Some(other) = parse_chord(&ext.key)
                && chords_overlap(chord, other)
            {
                let name = ext.display_name();
                if !clashes.contains(&name) {
                    clashes.push(name);
                }
            }
        }
        clashes
    }

    /// Returns all current shortcut conflicts across entries and extension shortcuts.
    pub fn conflicts(&self) -> Vec<KeyConflict> {
        let mut out = Vec::new();
        for entry in &self.entries {
            if entry.shortcut.is_empty() {
                continue;
            }
            let others = self.overlaps_on(&entry.shortcut, &entry.command_id);
            if !others.is_empty() {
                out.push(KeyConflict {
                    command_id: entry.command_id.clone(),
                    label: entry.label.clone(),
                    shortcut: entry.shortcut.clone(),
                    conflicts_with: others,
                });
            }
        }
        out
    }

    /// Returns entries matching a parsed [`KeysFilter`].
    pub fn filtered<'a>(&'a self, filter: &KeysFilter) -> Vec<&'a KeyBindingEntry> {
        if filter.unknown {
            return Vec::new();
        }
        let in_conflict: HashSet<String> = if filter.conflicts {
            self.conflicts().into_iter().map(|c| c.command_id).collect()
        } else {
            HashSet::new()
        };

        self.entries
            .iter()
            .filter(|entry| {
                if filter.modified && entry.source != KeySource::User {
                    return false;
                }
                if filter.conflicts && !in_conflict.contains(&entry.command_id) {
                    return false;
                }
                if let Some(src) = filter.source
                    && entry.source != src
                {
                    return false;
                }
                if let Some(when) = filter.when
                    && entry.when != when
                {
                    return false;
                }
                if !filter.words.is_empty() {
                    let hay = format!(
                        "{} {} {} {}",
                        entry.label.to_ascii_lowercase(),
                        entry.category.to_ascii_lowercase(),
                        entry.shortcut.to_ascii_lowercase(),
                        entry.command_id.to_ascii_lowercase()
                    );
                    if !filter.words.iter().all(|w| hay.contains(w)) {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    /// Loads user overrides from `dawn_keys.hor` and applies them.
    /// Of a file with a mistake every key counts that can be read, and the mistake is the error.
    pub fn load_from(
        &mut self,
        storage: &dyn SettingsStorage,
        path: &Path,
    ) -> Result<usize, KeybindingsError> {
        if !storage.exists(path) {
            return Ok(0);
        }
        let (pairs, wrong) = read_some_keys(&storage.read(path)?);
        let mut applied = 0usize;
        for (command, key) in &pairs {
            if self.rebind(command, key, true) {
                applied += 1;
            }
        }
        self.synced.set(path, taken_from(self.hand_keys(), &pairs));
        match wrong {
            Some(wrong) => Err(KeybindingsError::Mistake(FileMistake::new(path, wrong))),
            None => Ok(applied),
        }
    }

    /// Takes in what somebody wrote in the keys file by hand while Hex runs. Keys that were changed in Hex and aren't in the file yet
    /// stay. A file with a mistake changes nothing, and the answer says where it is.
    pub fn take_in_file(&mut self, storage: &dyn SettingsStorage, path: &Path) -> Option<FileMistake> {
        let read = match storage.read(path) {
            Ok(text) => parse_keys_hor(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(SettingsReadError { message: error.to_string(), line: 0, column: 0 }),
        };
        let now = match read {
            Ok(pairs) => pairs,
            Err(wrong) => return Some(FileMistake::new(path, wrong)),
        };
        let (before, then) = (self.hand_keys(), self.synced.of(path).unwrap_or_default());
        let next = merged(&before, &then, &now);
        for (command, _) in before.iter().filter(|(command, _)| !next.iter().any(|(of, _)| of == command)) {
            self.reset_command(command);
        }
        for (command, key) in next.iter().filter(|pair| !before.contains(pair)) {
            self.rebind(command, key, true);
        }
        self.synced.set(path, common_after(&before, &then, &now, &self.hand_keys()));
        None
    }

    /// What is wrong in the keys at `file`, if something is.
    pub fn mistake_in(storage: &dyn SettingsStorage, file: &Path) -> Option<FileMistake> {
        let wrong = parse_keys_hor(&storage.read(file).ok()?).err()?;
        Some(FileMistake::new(file, wrong))
    }

    /// Writes only user hand overrides to `path` in `let keys = { ... };` `.hor` format.
    /// What was changed in the file since this Hex read it, and not here, stays. `Ok(false)` when there is nothing to write.
    pub fn save_to(
        &self,
        storage: &dyn SettingsStorage,
        path: &Path,
    ) -> Result<bool, KeybindingsError> {
        let hand = self.hand_keys();
        // One that can't be read is somebody's work too, and an error here.
        let read = |text: String| parse_keys_hor(&text).map_err(|wrong| KeybindingsError::Mistake(FileMistake::new(path, wrong)));
        let file = if storage.exists(path) { Some(read(storage.read(path)?)?) } else { None };
        let keys = match (self.synced.of(path), &file) {
            (Some(then), _) if then == hand => return Ok(false),
            (Some(then), Some(file)) => merged(&hand, &then, file),
            // It wasn't there when this Hex started, or had a mistake in it then.
            (None, Some(_)) if hand.is_empty() => return Ok(false),
            (None, Some(file)) => merged(&hand, &[], file),
            // Without any keys the file is still written if there is one, or the old keys would be back at the next start.
            _ if hand.is_empty() && file.is_none() && self.synced.last().is_none_or(|then| then.is_empty()) => return Ok(false),
            _ => hand.clone(),
        };
        let text = write_keys_hor(&keys)?;
        storage.write(path, &text)?;
        self.synced.set(path, hand);
        Ok(true)
    }
}

/// Checks whether two key chords collide (exact match or one is the prefix of the other).
pub fn chords_overlap(a: KeyChord, b: KeyChord) -> bool {
    if a == b {
        return true;
    }
    (a.second.is_none() && b.second.is_some() && a.first == b.first)
        || (b.second.is_none() && a.second.is_some() && a.first == b.first)
}

/// Parses a `dawn_keys.hor` file (`let keys = { "file.save": "Ctrl+Alt+F" };`).
/// All of it or the mistake, since a file is written from what was read.
pub fn parse_keys_hor(text: &str) -> Result<Vec<(String, String)>, SettingsReadError> {
    match read_some_keys(text) {
        (_, Some(wrong)) => Err(wrong),
        (pairs, None) => Ok(pairs),
    }
}

/// The keys that can be read, and the first mistake. The file is read as data, nothing in it runs.
fn read_some_keys(text: &str) -> (Vec<(String, String)>, Option<SettingsReadError>) {
    let (globals, wrong) = read_some_declarations("keys", text);
    let mut wrong = wrong.map(|wrong| SettingsReadError { message: wrong.message, line: wrong.line, column: wrong.column });
    let Some(Value::Object(entries)) = globals.into_iter().find(|(name, _)| name == "keys").map(|(_, value)| value) else {
        let nothing = || SettingsReadError { message: "it needs `let keys = { ... };`".to_owned(), line: 0, column: 0 };
        return (Vec::new(), Some(wrong.unwrap_or_else(nothing)));
    };
    let mut keys = Vec::with_capacity(entries.len());
    for (command, value) in entries {
        if let Value::String(written) = value {
            keys.push((command, written));
        } else if wrong.is_none() {
            let quoted = format!("\"{command}\"");
            let has_it = |line: &str| line.contains(&quoted) || line.trim_start().starts_with(command.as_str());
            let line = text.lines().position(has_it).map_or(0, |line| line + 1);
            let message = format!("the key of {command} has to stand in quotes");
            wrong = Some(SettingsReadError { message, line, column: usize::from(line > 0) });
        }
    }
    (keys, wrong)
}

/// The text of a keys file that names commands by their menu labels, as Hex wrote it before release 14, with the ids that `id_of` has
/// for the labels. All the rest stays as it is, also what can't be read. `None` when there is no such label in it.
pub fn keys_by_id<'a>(text: &str, id_of: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let id_of = |name: &str, rest: &str| id_of(trim_label(name)).filter(|_| rest.trim_start().starts_with(':'));
    let mut new = String::with_capacity(text.len());
    let mut found = false;
    for line in text.split_inclusive('\n') {
        let line = line.replace("a command by its menu label and", "a command by its id and");
        // A label of one word stands there without quotes.
        let (space, mut rest) = line.split_at(line.len() - line.trim_start().len());
        new.push_str(space);
        let word = rest.split(|letter: char| !letter.is_alphanumeric() && letter != '_').next().unwrap_or_default();
        if let Some(id) = id_of(word, &rest[word.len()..]) {
            new.push_str(&format!("\"{id}\""));
            rest = &rest[word.len()..];
            found = true;
        }
        while let Some(start) = rest.find('"') {
            let mut escaped = false;
            let ends = |letter: char| {
                let is_end = letter == '"' && !escaped;
                escaped = letter == '\\' && !escaped;
                is_end
            };
            let Some(length) = rest[start + 1..].find(ends) else { break };
            let (name, after) = (&rest[start + 1..][..length], &rest[start + length + 2..]);
            let id = id_of(name, after);
            found |= id.is_some();
            new.push_str(&rest[..=start]);
            new.push_str(id.unwrap_or(name));
            new.push('"');
            rest = after;
        }
        new.push_str(rest);
    }
    found.then_some(new)
}

/// Serializes user shortcut overrides into Hex's canonical `dawn_keys.hor` format.
pub fn write_keys_hor(hand_keys: &[(String, String)]) -> Result<String, KeybindingsError> {
    let mut keys = HidlObject::new();
    for (command, key) in hand_keys {
        keys = keys.add(command, key.as_str());
    }
    HidlDocument::new()
        .comment("Keyboard shortcuts changed from the defaults, a command by its id and the key it is on, \"\" for none.")
        .comment("The Keyboard Shortcuts page writes this, and it can be edited by hand. It shows the id of the selected command, and Ctrl+Shift+C there copies it.")
        .declare("keys", keys, None)
        .write()
        .map_err(|e| KeybindingsError::Parse(e.to_string()))
}

fn trim_label(label: &str) -> &str {
    label.trim_end_matches('.')
}

#[cfg(test)]
mod tests {
    use super::{Keybindings, SettingsStorage, write_keys_hor};
    use horizon_ui::settings::DiskStorage;

    /// The keys that a Hex started now would have changed.
    fn started(file: &std::path::Path) -> Keybindings {
        let mut keys = Keybindings::default();
        if DiskStorage.exists(file) {
            keys.load_from(&DiskStorage, file).expect("the keys");
        }
        keys
    }

    #[test]
    fn keys_that_were_taken_back_stay_so_and_those_of_another_hex_stay_too() {
        let folder = std::env::temp_dir().join(format!("hex-kept-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("keys.hor");
        let usual = Keybindings::default();
        assert!(!usual.save_to(&DiskStorage, &file).expect("saved") && !file.exists());
        let command = |n: usize| usual.entries()[n].command_id.clone();
        let (one, two) = (command(0), command(1));

        let mut first = started(&file);
        assert!(first.rebind(&one, "Ctrl+Shift+Alt+F11", true));
        first.save_to(&DiskStorage, &file).expect("saved");
        // Another one is changed by hand while this Hex runs.
        let mut by_hand = first.hand_keys();
        by_hand.push((two.clone(), "Ctrl+Shift+Alt+F12".to_owned()));
        std::fs::write(&file, write_keys_hor(&by_hand).expect("text")).expect("written");
        first.save_to(&DiskStorage, &file).expect("saved");
        assert_eq!(started(&file).hand_keys().len(), 2);
        assert!(first.rebind(&one, "Ctrl+Shift+Alt+F10", true));
        first.save_to(&DiskStorage, &file).expect("saved");
        let now = started(&file).hand_keys();
        assert!(now.contains(&(one, "Ctrl+Shift+Alt+F10".to_owned())) && now.contains(&(two, "Ctrl+Shift+Alt+F12".to_owned())), "{now:?}");

        let mut reset = started(&file);
        reset.reset_all();
        reset.save_to(&DiskStorage, &file).expect("saved");
        assert_eq!(started(&file).hand_keys(), []);

        std::fs::write(&file, "let keys = {").expect("written");
        assert!(first.save_to(&DiskStorage, &file).is_err());
        assert_eq!(std::fs::read_to_string(&file).expect("the file"), "let keys = {");

        // One that began with this file, or with none, leaves what was mended or written since.
        let mut late = Keybindings::default();
        assert!(late.load_from(&DiskStorage, &file).is_err());
        let mended = write_keys_hor(&[(usual.entries()[1].command_id.clone(), "Ctrl+Shift+Alt+F12".to_owned())]).expect("text");
        std::fs::write(&file, &mended).expect("written");
        assert!(!late.save_to(&DiskStorage, &file).expect("saved"));
        assert_eq!(std::fs::read_to_string(&file).expect("the file"), mended);
        assert!(late.rebind(&usual.entries()[0].command_id, "Ctrl+Shift+Alt+F11", true));
        late.save_to(&DiskStorage, &file).expect("saved");
        assert_eq!(started(&file).hand_keys().len(), 2);
        std::fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn a_label_in_the_keys_file_becomes_the_id_and_nothing_else_changes() {
        let id_of = |label: &str| match label {
            "File: Save" => Some("file.save"),
            "Find" => Some("edit.find"),
            _ => None,
        };
        let text = "// Changed keys, a command by its menu label and the key it is on.\r\nlet keys = {\r\n    \"File: Save\" : \"Ctrl+\\\\\", // \"Find\" is below\r\n    \"Of an extension\": \"File: Save\",\r\n    Find: \"F3\",\r\n    \"File: Save...\": \"Ctrl+F2,\r\n    Finder: 5";
        let new = super::keys_by_id(text, id_of).expect("a new text");
        assert_eq!(new, "// Changed keys, a command by its id and the key it is on.\r\nlet keys = {\r\n    \"file.save\" : \"Ctrl+\\\\\", // \"Find\" is below\r\n    \"Of an extension\": \"File: Save\",\r\n    \"edit.find\": \"F3\",\r\n    \"file.save\": \"Ctrl+F2,\r\n    Finder: 5");
        assert_eq!(super::keys_by_id(&new, id_of), None);
        assert_eq!(super::keys_by_id("", id_of), None);
    }

    #[test]
    fn shortcuts_in_a_text_are_written_as_the_system_does() {
        let on = |text: &str| super::keys_shown_on(true, text);
        assert_eq!(on("Quick Open (Ctrl+P)"), "Quick Open (⌘P)");
        assert_eq!(on("Restart  Ctrl+Shift+F5"), "Restart  ⇧⌘F5");
        assert_eq!(
            on("Press Ctrl+S. A game follows."),
            "Press ⌘S. A game follows."
        );
        assert_eq!(on("Go Back (RawCtrl+-)"), "Go Back (⌃-)");
        assert_eq!(on("Fixes (Ctrl+.)"), "Fixes (⌘.)");
        assert_eq!(on("Run (F5)"), "Run (F5)");
        assert_eq!(
            super::keys_shown_on(false, "Quick Open (Ctrl+P)"),
            "Quick Open (Ctrl+P)"
        );
    }
}
