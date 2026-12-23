//! Command descriptor, source, context snapshot, and Codicon mapping models
//! for Hex IDE's command palette.
//!
//! Mirrors the command-entry portions of C# `Hex.Dawn/Shell/DawnScene.CommandPalette.cs`
//! while keeping defaults cheap and side-effect-free.

use std::collections::HashSet;

use horizon_terminal::commands::TerminalCommand;
use horizon_ui::commands::Choice;

use crate::bridge::{AppAction, AppSnapshot, CommandDescriptor};
use crate::extensions::{ExtensionCommandInfo, Extensions};

/// Origin category of a command surfaced in the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CommandSource {
    #[default]
    Static,
    Menu,
    Extension,
    Settings,
    Terminal,
    Link,
    Task,
    Custom,
}

impl CommandSource {
    /// Human-readable source name shown in the palette footer.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Static => "Command",
            Self::Menu => "Menu",
            Self::Extension => "Extension",
            Self::Settings => "Settings",
            Self::Terminal => "Terminal",
            Self::Link => "Link",
            Self::Task => "Task",
            Self::Custom => "Custom",
        }
    }

    /// Default category prefix when a command does not declare one explicitly.
    #[must_use]
    pub const fn default_category(self) -> &'static str {
        match self {
            Self::Static | Self::Menu | Self::Custom => "",
            Self::Extension => "Extensions",
            Self::Settings => "Preferences",
            Self::Terminal => "Terminal",
            Self::Link => "Link",
            Self::Task => "Tasks",
        }
    }

    /// Default Codicon name (underscore form matching `horizon_ui::display::codicon_char`).
    #[must_use]
    pub const fn default_icon(self) -> &'static str {
        match self {
            Self::Static | Self::Menu | Self::Custom => "chevron_right",
            Self::Extension => "extensions",
            Self::Settings => "settings_gear",
            Self::Terminal => "terminal",
            Self::Link => "link",
            Self::Task => "play",
        }
    }
}

/// Workbench context condition controlling whether a command is currently enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PaletteWhen {
    #[default]
    Always,
    HasWorkspace,
    HasActiveFile,
    ActiveFileDirty,
    HasOpenTabs,
    HasSelection,
    SidebarVisible,
    BottomVisible,
    HasDiagnostics,
}

impl PaletteWhen {
    /// Short human-readable requirement text shown when a command is unavailable.
    #[must_use]
    pub const fn requirement_label(self) -> &'static str {
        match self {
            Self::Always => "",
            Self::HasWorkspace => "Requires open workspace",
            Self::HasActiveFile => "Requires open file",
            Self::ActiveFileDirty => "No unsaved changes",
            Self::HasOpenTabs => "Requires open tab",
            Self::HasSelection => "Requires text selection",
            Self::SidebarVisible => "Requires visible sidebar",
            Self::BottomVisible => "Requires visible bottom panel",
            Self::HasDiagnostics => "No diagnostics",
        }
    }
}

/// Lightweight workbench context snapshot used to evaluate context-sensitive commands
/// when opening or refreshing the command palette.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaletteContext {
    pub has_workspace: bool,
    pub has_active_file: bool,
    pub active_dirty: bool,
    pub open_tab_count: usize,
    pub has_selection: bool,
    pub sidebar_visible: bool,
    pub bottom_visible: bool,
    pub error_count: usize,
    pub warning_count: usize,
}

impl PaletteContext {
    /// Build a context snapshot from the shared [`AppSnapshot`].
    #[must_use]
    pub fn from_snapshot(snapshot: &AppSnapshot) -> Self {
        Self {
            has_workspace: snapshot.workspace_root.is_some(),
            has_active_file: snapshot.active_file.is_some(),
            active_dirty: false,
            open_tab_count: snapshot.open_files.len(),
            has_selection: false,
            sidebar_visible: snapshot.sidebar_visible,
            bottom_visible: snapshot.bottom_visible,
            error_count: 0,
            warning_count: 0,
        }
    }

    #[must_use]
    pub const fn with_active_dirty(mut self, dirty: bool) -> Self {
        self.active_dirty = dirty;
        self
    }

    #[must_use]
    pub const fn with_selection(mut self, has_selection: bool) -> Self {
        self.has_selection = has_selection;
        self
    }

    #[must_use]
    pub const fn with_diagnostics(mut self, errors: usize, warnings: usize) -> Self {
        self.error_count = errors;
        self.warning_count = warnings;
        self
    }

    /// Evaluate whether this workbench state satisfies `when`.
    #[must_use]
    pub const fn satisfies(&self, when: PaletteWhen) -> bool {
        match when {
            PaletteWhen::Always => true,
            PaletteWhen::HasWorkspace => self.has_workspace,
            PaletteWhen::HasActiveFile => self.has_active_file,
            PaletteWhen::ActiveFileDirty => self.has_active_file && self.active_dirty,
            PaletteWhen::HasOpenTabs => self.open_tab_count > 0,
            PaletteWhen::HasSelection => self.has_selection,
            PaletteWhen::SidebarVisible => self.sidebar_visible,
            PaletteWhen::BottomVisible => self.bottom_visible,
            PaletteWhen::HasDiagnostics => self.error_count > 0 || self.warning_count > 0,
        }
    }
}

/// Owned command entry rendered in the command palette and routed back to [`AppAction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCommand {
    /// Stable identifier used for recents and dispatch (e.g. `"file.save"`, `"ext:id:cmd"`).
    pub id: String,
    /// Display title without redundant `"Category: "` prefix.
    pub label: String,
    /// Quiet category/menu prefix shown before `label`.
    pub category: String,
    /// Keybinding text rendered as right-aligned keycaps (e.g. `"Ctrl+Shift+P"`).
    pub shortcut: String,
    /// Codicon name rendered before the row text (e.g. `"save"`, `"extensions"`, `"terminal"`).
    pub icon: String,
    /// Optional secondary detail text.
    pub detail: String,
    /// Where this command came from.
    pub source: CommandSource,
    /// Context condition controlling enablement when evaluated against [`PaletteContext`].
    pub when: PaletteWhen,
    /// Explicit static enable flag combined with `when`.
    pub enabled: bool,
    /// Action emitted to the app host when selected.
    pub action: AppAction,
}

impl PaletteCommand {
    /// Construct a custom palette command with minimal boilerplate.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        action: AppAction,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            category: String::new(),
            shortcut: String::new(),
            icon: CommandSource::Custom.default_icon().to_owned(),
            detail: String::new(),
            source: CommandSource::Custom,
            when: PaletteWhen::Always,
            enabled: true,
            action,
        }
    }

    /// Build a command entry from a static [`CommandDescriptor`].
    ///
    /// Splits leading `"Category: "` prefixes into `category` (quiet) + `label` and assigns
    /// a matching shared Codicon icon. `when` stays [`PaletteWhen::Always`] unless opted into
    /// via [`Self::with_when`] or [`Self::with_standard_when`].
    #[must_use]
    pub fn from_descriptor(desc: &CommandDescriptor) -> Self {
        let (category, label) = split_category_prefix(desc.label, desc.category);
        let source = if desc.id.starts_with("tasks.") {
            CommandSource::Task
        } else if desc.id.starts_with("view.settings") {
            CommandSource::Settings
        } else {
            CommandSource::Static
        };
        let icon = infer_command_icon(desc.id, category, source);
        Self {
            id: desc.id.to_owned(),
            label: label.to_owned(),
            category: category.to_owned(),
            shortcut: desc.shortcut.to_owned(),
            icon: icon.to_owned(),
            detail: String::new(),
            source,
            when: PaletteWhen::Always,
            enabled: true,
            action: desc.action.clone(),
        }
    }

    /// Build a command entry from a live [`ExtensionCommandInfo`].
    ///
    /// Uses [`Extensions::command_action_id`] (`"ext:<extension_id>:<name>"`) so execution
    /// routes directly through `Extensions::handle_run_command`.
    #[must_use]
    pub fn from_extension_command(info: &ExtensionCommandInfo) -> Self {
        let id = Extensions::command_action_id(info);
        let category = if info.extension_name.is_empty() {
            CommandSource::Extension.default_category().to_owned()
        } else {
            info.extension_name.clone()
        };
        Self {
            label: info.name.clone(),
            category,
            shortcut: info.shortcut.clone().unwrap_or_default(),
            icon: CommandSource::Extension.default_icon().to_owned(),
            detail: String::new(),
            source: CommandSource::Extension,
            when: PaletteWhen::Always,
            enabled: true,
            action: AppAction::RunCommand(id.clone()),
            id,
        }
    }

    /// Build a command entry from a Dusk [`TerminalCommand`].
    #[must_use]
    pub fn from_terminal_command(cmd: &TerminalCommand) -> Self {
        let id = format!("terminal:{}", cmd.name());
        Self {
            label: title_case(cmd.title()),
            category: CommandSource::Terminal.default_category().to_owned(),
            shortcut: cmd.key().to_owned(),
            icon: CommandSource::Terminal.default_icon().to_owned(),
            detail: String::new(),
            source: CommandSource::Terminal,
            when: PaletteWhen::Always,
            enabled: true,
            action: AppAction::RunCommand(id.clone()),
            id,
        }
    }

    /// Convert a slice of Dusk [`TerminalCommand`]s, deduplicating titles case-insensitively
    /// (matching C# `DawnScene.CommandPalette.cs`).
    #[must_use]
    pub fn from_terminal_commands(commands: &[TerminalCommand]) -> Vec<Self> {
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(commands.len());
        for cmd in commands {
            let key = cmd.title().to_ascii_lowercase();
            if seen.insert(key) {
                out.push(Self::from_terminal_command(cmd));
            }
        }
        out
    }

    #[must_use]
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = category.into();
        self
    }

    #[must_use]
    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = shortcut.into();
        self
    }

    #[must_use]
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = icon.into();
        self
    }

    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    #[must_use]
    pub const fn with_source(mut self, source: CommandSource) -> Self {
        self.source = source;
        self
    }

    #[must_use]
    pub const fn with_when(mut self, when: PaletteWhen) -> Self {
        self.when = when;
        self
    }

    #[must_use]
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Apply Hex's standard context rules based on command ID (e.g. Save/Revert/Close require
    /// an active file or open tab, Workspace Refresh requires an open workspace).
    #[must_use]
    pub fn with_standard_when(mut self) -> Self {
        self.when = infer_standard_when(&self.id);
        self
    }

    /// Evaluate whether this command is currently enabled in `ctx`.
    #[must_use]
    pub const fn is_available(&self, ctx: &PaletteContext) -> bool {
        self.enabled && ctx.satisfies(self.when)
    }

    /// Combined display label (`"Category: Label"` when `category` is non-empty).
    #[must_use]
    pub fn display_label(&self) -> String {
        if self.category.is_empty() {
            self.label.clone()
        } else {
            format!("{}: {}", self.category, self.label)
        }
    }

    /// Convert to Horizon UI's shared [`Choice`] model.
    #[must_use]
    pub fn to_choice(&self) -> Choice {
        let mut choice = Choice::new(self.id.clone(), self.label.clone());
        choice.quiet = self.category.clone();
        choice.detail = self.detail.clone();
        choice.keys = self.shortcut.clone();
        choice.icon = self.icon.clone();
        choice
    }
}

/// Separate a leading `"Prefix: Title"` into `(quiet_category, title)`.
fn split_category_prefix<'a>(label: &'a str, fallback_category: &'a str) -> (&'a str, &'a str) {
    if let Some((prefix, rest)) = label.split_once(':') {
        let prefix = prefix.trim();
        let rest = rest.trim();
        if !prefix.is_empty() && !rest.is_empty() {
            return (prefix, rest);
        }
    }
    (fallback_category.trim(), label.trim())
}

/// Infer a shared Codicon name for a Hex command ID or category.
#[must_use]
pub fn infer_command_icon(id: &str, category: &str, source: CommandSource) -> &'static str {
    if let Some(icon) = match id {
        "file.new" => Some("add"),
        "file.open" | "file.open_folder" => Some("folder"),
        "file.save" | "file.save_as" | "file.save_all" => Some("save"),
        "file.revert" | "workspace.refresh" => Some("refresh"),
        "file.close_tab" | "app.quit" => Some("close"),
        "edit.undo" | "edit.redo" => Some("edit"),
        "view.quick_open" => Some("go_to_file"),
        "view.search" => Some("search"),
        "view.vcs" => Some("source_control"),
        "view.tools" | "tools.show_panel" => Some("tools"),
        "view.settings" => Some("settings_gear"),
        "view.explorer" => Some("files"),
        "view.zoom_in" => Some("zoom_in"),
        "view.zoom_out" => Some("zoom_out"),
        "view.zoom_reset" => Some("eye"),
        "panel.terminal" => Some("terminal"),
        "panel.problems" | "tools.show_problems" => Some("warning"),
        "panel.output" | "tools.show_output" => Some("output"),
        _ => None,
    } {
        return icon;
    }

    if id.starts_with("ext:") {
        return "extensions";
    }
    if id.starts_with("terminal:") {
        return "terminal";
    }
    if id.starts_with("debug.") {
        return "debug_alt";
    }
    if id.starts_with("tasks.") {
        return "play";
    }
    if id.starts_with("lsp.") {
        return "file_code";
    }
    if id.starts_with("settings.") {
        return "settings_gear";
    }
    if id.starts_with("link.") {
        return "link";
    }

    match category.to_ascii_lowercase().as_str() {
        "file" => "files",
        "edit" => "edit",
        "view" => "eye",
        "go" => "go_to_file",
        "workspace" => "folder",
        "terminal" => "terminal",
        "tasks" => "play",
        "run" => "debug_alt",
        "language" => "file_code",
        "preferences" | "settings" => "settings_gear",
        "extensions" => "extensions",
        "link" => "link",
        _ => source.default_icon(),
    }
}

/// Standard workbench enablement rules keyed by command ID.
#[must_use]
pub fn infer_standard_when(id: &str) -> PaletteWhen {
    match id {
        "file.save" | "file.save_as" | "file.close_tab" | "edit.undo" | "edit.redo" => {
            PaletteWhen::HasActiveFile
        }
        "file.revert" => PaletteWhen::ActiveFileDirty,
        "file.save_all" | "go.recent_tab" | "go.recent_tab_back" | "go.next_tab"
        | "go.prev_tab" => PaletteWhen::HasOpenTabs,
        "workspace.refresh" => PaletteWhen::HasWorkspace,
        _ => PaletteWhen::Always,
    }
}

/// Title-case matching C# `HexText.TitleCase` for terminal command labels.
fn title_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut new_word = true;
    for ch in input.chars() {
        if ch.is_whitespace() || ch == '-' || ch == '_' {
            out.push(ch);
            new_word = true;
        } else if new_word {
            for upper in ch.to_uppercase() {
                out.push(upper);
            }
            new_word = false;
        } else {
            out.push(ch);
        }
    }
    out
}
