//! Settings UI catalog metadata and `horizon_ui::settings::SettingsSource` adapter.
//!
//! Port of `EditorSettingsCatalog.cs` and `DawnScene.SettingsScope.cs`.

use super::model::*;
use super::table::usual_values;
use super::workspace::is_workspace_key;
use horizon_hidl::Value;
use horizon_ui::settings::{
    SettingKind, SettingsPage, SettingsSections, SettingsSource, SettingsStorage, UiSetting,
};
use std::{cell::RefCell, rc::Rc};

// ---- Section and part constants (`EditorSettingsCatalog.cs`) ------------------------------------

pub const LOOKS: &str = "Appearance · Presets";
pub const THEME: &str = "Appearance · Theme";
pub const MATERIAL: &str = "Appearance · Material";
pub const MOTION: &str = "Appearance · Motion and effects";
pub const DISPLAY: &str = "Appearance · Display";
pub const TEXT_SIZE: &str = "Appearance · Text and size";
pub const SCROLLING: &str = "Appearance · Scrolling and haptics";
pub const WINDOW: &str = "Appearance · Window";
pub const BACKDROP: &str = "Appearance · Background image";
pub const RENDERING: &str = "Performance · Rendering";
pub const POWER: &str = "Performance · Power";
pub const LATENCY: &str = "Performance · Latency";
pub const TEXT: &str = "Editor · Text";
pub const CARET: &str = "Editor · Cursor";
pub const CODE: &str = "Editor · Code";
pub const SAVE: &str = "Editor · Save and format";
pub const FILES: &str = "Editor · Files";
pub const GIT: &str = "Editor · Git";
pub const RUN: &str = "Editor · Run and debug";
pub const KEYS: &str = "Editor · Keys";
pub const DESIGNER: &str = "Editor · Designer";
pub const HIDL: &str = "Editor · HIDL";
pub const STARTUP: &str = "Hex · Startup";
pub const MODULES: &str = "Hex · Modules";
pub const PHOTOS: &str = "Hex · Image viewer";
pub const HORIZON: &str = "Hex · Horizon";
pub const DISCORD: &str = "Hex · Discord";
pub const AGENTS: &str = "AI · Agents";
pub const AI: &str = "AI · Local AI";
pub const LINK: &str = "Link · Connection";
pub const LINK_SYNC: &str = "Link · Sync";
pub const LINK_AGENTS: &str = "Link · Agents";
pub const LINK_PUBLISH: &str = "Link · Publish";

pub const LOCAL_AI_WINDOW: &str = "local_ai_window";
pub const GIT_ENABLED: &str = "git_enabled";

pub const BUILT_IN_PARTS: &[&str] = &[
    "Editor",
    "Hex",
    "Terminal",
    "Appearance",
    "Performance",
    "AI",
    "Link",
    "Extensions",
];

pub const BUILT_IN_SECTIONS: &[&str] = &[
    TEXT,
    CARET,
    CODE,
    SAVE,
    FILES,
    GIT,
    RUN,
    KEYS,
    DESIGNER,
    HIDL,
    MODULES,
    PHOTOS,
    HORIZON,
    STARTUP,
    DISCORD,
    LOOKS,
    THEME,
    MATERIAL,
    MOTION,
    DISPLAY,
    TEXT_SIZE,
    SCROLLING,
    WINDOW,
    BACKDROP,
    LATENCY,
    RENDERING,
    POWER,
    AGENTS,
    AI,
    LINK,
    LINK_SYNC,
    LINK_AGENTS,
    LINK_PUBLISH,
];

/// Whether a setting belongs to the dedicated Local AI window rather than inline Settings rows.
pub fn is_local_ai_windows(key: &str) -> bool {
    key != LOCAL_AI_WINDOW
        && (key == "edit_predictions"
            || key.starts_with("edit_predictions_")
            || key.starts_with("llamacpp_")
            || key.starts_with("local_ai_")
            || key.starts_with("ai_edit_"))
}

/// Whether a setting requires Git integration to be enabled.
pub fn requires_git(key: &str) -> bool {
    key != GIT_ENABLED && key.starts_with("git_")
}

/// Returns legacy section search keywords preserved so older search terms still match.
pub fn legacy_keywords(key: &str) -> &'static str {
    match key {
        "caret_glide" | "ui_animation" | "scroll_speed" | "middle_scroll_speed" => "motion",
        "mcp_server" | "no_ai" | "agents_resume_after_limit" | "agents_auto_settle_seconds" => {
            "run and debug"
        }
        "link" | "link_port" | "link_name" | "link_discoverable" | "link_talk_open_on_message" => {
            "run and debug"
        }
        "format_on_type" => "text",
        "linked_editing" => "html xml jsx rename closing tag",
        "continue_lines" => "enter new line markdown bullet numbered list documentation comment",
        "preview_tabs" => "single click editor italic replace",
        "unicode_highlight" => "invisible ambiguous characters zero width homoglyph bidirectional",
        "fix_all_on_save" | "organize_imports_on_save" | "format_on_save" | "trim_whitespace" | "final_newline" | "auto_save"
        | "auto_save_delay" | "auto_save_on_focus_change" => "files",
        "reopen_last" | "persistent_process" | "persistent_at_login" => "files editor",
        "whats_changed_on_update" => "startup release notes",
        "module_link"
        | "module_local_ai"
        | "module_agentic"
        | "module_notebooks"
        | "module_designer"
        | "discord_presence"
        | "discord_show_file"
        | "discord_show_workspace"
        | "discord_show_language_icon"
        | "discord_idle_minutes"
        | "discord_hide_globs" => "editor",
        "files_exclude" | "search_exclude" | "search_use_ignore_files" => "search",
        "visual_studio_keys" | "code_zoom" | "code_font" | "wrap_code" | "minimap" => "code",
        "cursor_style" | "caret_fast_after" | "caret_fast_rate" => "text",
        "interface_size" => "panels",
        "backdrop_scale" | "backdrop_across" | "backdrop_up" | "backdrop_stretch" => {
            "backdrop picture"
        }
        _ => "",
    }
}

/// What a setting was called before it got the name that other editors have for it.
const OLD_NAMES: &[(&str, &str)] = &[
    ("caret_fast_after", "fast caret delay"),
    ("caret_fast_rate", "fast caret rate"),
    ("caret_glide", "caret glide"),
    ("code_zoom", "code zoom"),
    ("cursor_style", "caret"),
    ("interface_size", "interface size"),
    ("mark_symbol", "mark symbol at caret"),
    ("module_photos", "photos module"),
    ("no_ai", "no ai"),
    ("persistent_process", "persistent process"),
    ("problems_in_lines", "problems in their lines"),
    ("scroll_past_end", "scroll past the last line"),
    ("word_suggestions", "suggest words"),
];

/// The settings that nothing in Hex reads yet. A file may hold them and keeps them, and the window leaves them out until
/// they do something.
const WITHOUT_EFFECT: &[&str] = &[
    "aero_transparency",
    "agents_auto_settle_seconds",
    "agents_resume_after_limit",
    "agents_reveal_terminal",
    "csharp_colors",
    "decorative_effects",
    "discord_hide_globs",
    "discord_idle_minutes",
    "discord_presence",
    "discord_show_file",
    "discord_show_language_icon",
    "discord_show_workspace",
    "effect_caret_glow",
    "effect_ripples",
    "effect_sparks",
    "effect_spotlight",
    "effect_trail",
    "effect_typing_sparks",
    "frame_rate",
    "git_account",
    "glass_bend",
    "glass_blur",
    "glass_clarity",
    "haptics",
    "hdr_headroom_cap",
    "hdr_simulate",
    "link_discoverable",
    "link_invite_rights",
    "link_pair_biometrics",
    "link_system_file_folders",
    "link_talk_open_on_message",
    "low_latency",
    "macos_native_menu",
    "macos_system_momentum",
    "notify_agent_finished",
    "notify_task_finished",
    "persistent_at_login",
    "reduce_on_battery",
    "render_composition",
    "render_scale",
    "render_scale_percent",
    "render_sharpness",
    "render_upscaler",
    "run_to_terminal",
    "spell_check",
    "spell_check_language",
    "spelling_system",
    "taskbar_progress",
    "text_smoothing",
    "whats_changed_on_update",
];

/// Builds the full editor settings catalog for `horizon_ui::settings::SettingsPage`.
pub fn settings_catalog() -> Vec<UiSetting> {
    let mut list = vec![
        // ---- Editor · Text ----
        UiSetting::new(
            "tab_size",
            "Tab Size",
            SettingKind::Whole,
            "Number of spaces a tab is equal to.",
        )
        .group(TEXT)
        .range(1.0, 16.0),
        UiSetting::new(
            "insert_spaces",
            "Insert Spaces",
            SettingKind::Flag,
            "Insert spaces when pressing Tab.",
        )
        .group(TEXT),
        UiSetting::new(
            "detect_indentation",
            "Detect Indentation",
            SettingKind::Flag,
            "Detect tab size and spaces from file content.",
        )
        .group(TEXT),
        UiSetting::new(
            "line_numbers",
            "Line Numbers",
            SettingKind::Flag,
            "Show line numbers in the editor gutter.",
        )
        .group(TEXT),
        UiSetting::new(
            "indent_guides",
            "Indent Guides",
            SettingKind::Flag,
            "Render vertical indentation guides.",
        )
        .group(TEXT),
        UiSetting::new(
            "editorconfig",
            "Use EditorConfig",
            SettingKind::Flag,
            "Respect .editorconfig files for indentation and save rules.",
        )
        .group(TEXT),
        UiSetting::new(
            "rulers",
            "Rulers",
            SettingKind::Text,
            "Comma-separated column numbers for vertical rulers.",
        )
        .group(TEXT)
        .placeholder("80, 120"),
        UiSetting::new(
            "render_whitespace",
            "Render Whitespace",
            SettingKind::Choice,
            "Controls how whitespace characters are drawn.",
        )
        .group(TEXT)
        .choices(["none", "selection", "boundary", "all"]),
        UiSetting::new(
            "sticky_scroll",
            "Sticky Scroll",
            SettingKind::Flag,
            "Pin enclosing scopes at the top while scrolling.",
        )
        .group(TEXT),
        UiSetting::new(
            "breadcrumbs",
            "Breadcrumbs",
            SettingKind::Flag,
            "Show above the text where the file is and what the cursor is in.",
        )
        .group(TEXT),
        UiSetting::new(
            "preview_tabs",
            "Preview Tabs",
            SettingKind::Flag,
            "Use one tab for the files you click in the file tree or in the search results, until you edit or double-click one.",
        )
        .group(TEXT),
        UiSetting::new(
            "column_selection",
            "Column Selection",
            SettingKind::Flag,
            "Select the same columns of every line when you drag, and with Shift and the arrow keys. With Shift+Alt a drag does it also when this is off.",
        )
        .group(TEXT),
        UiSetting::new(
            "problems_in_lines",
            "Inline Diagnostics",
            SettingKind::Flag,
            "Write what is wrong with a line after its text. The whole line is tinted when this is off.",
        )
        .group(TEXT),
        UiSetting::new(
            "diff_unified",
            "Unified Diffs",
            SettingKind::Flag,
            "Show what changed in a file as one text. When this is off, the two versions are side by side.",
        )
        .group(TEXT),
        UiSetting::new(
            "diff_ignore_whitespace",
            "Ignore Whitespace in Diffs",
            SettingKind::Flag,
            "Don't count a line as changed when only the spaces and tabs at its start or end are different.",
        )
        .group(TEXT),
        UiSetting::new(
            "diff_hide_unchanged",
            "Collapse Unchanged Lines in Diffs",
            SettingKind::Flag,
            "Show only the changes with a few lines around them. A click opens the rest.",
        )
        .group(TEXT),
        UiSetting::new(
            "code_zoom",
            "Editor Zoom",
            SettingKind::Number,
            "Scale code font size relative to the editor UI.",
        )
        .group(TEXT)
        .range(0.5, 3.0)
        .step(0.05)
        .slider()
        .unit("×"),
        UiSetting::new(
            "code_font",
            "Code Font",
            SettingKind::Choice,
            "The font code is written in.",
        )
        .group(TEXT)
        .choices(super::choices::code_font_choices("").0)
        .choice_labels(super::choices::code_font_choices("").1),
        UiSetting::new(
            "wrap_code",
            "Word Wrap",
            SettingKind::Flag,
            "Wrap long lines at the edge of the editor.",
        )
        .group(TEXT),
        UiSetting::new(
            "minimap",
            "Minimap",
            SettingKind::Flag,
            "Show a scaled overview of the code on the right.",
        )
        .group(TEXT),
        // ---- Editor · Caret ----
        UiSetting::new(
            "cursor_style",
            "Cursor Style",
            SettingKind::Choice,
            "Shape of the text cursor.",
        )
        .group(CARET)
        .choices(["line", "block", "underline"]),
        UiSetting::new(
            "caret_glide",
            "Smooth Cursor Movement",
            SettingKind::Number,
            "Seconds the cursor glides when moving (0 snaps immediately).",
        )
        .group(CARET)
        .range(0.0, 0.3)
        .step(0.005)
        .slider()
        .unit("s"),
        UiSetting::new(
            "caret_fast_after",
            "Cursor Repeat Delay",
            SettingKind::Number,
            "Seconds to hold an arrow key before accelerating.",
        )
        .group(CARET)
        .range(0.0, 3.0)
        .step(0.1)
        .slider()
        .unit("s"),
        UiSetting::new(
            "caret_fast_rate",
            "Cursor Repeat Rate",
            SettingKind::Number,
            "Moves per second while the cursor repeats fast.",
        )
        .group(CARET)
        .range(30.0, 200.0)
        .step(5.0)
        .slider()
        .unit("/s"),
        // ---- Editor · Code ----
        UiSetting::new(
            "spell_check",
            "Spell Check",
            SettingKind::Flag,
            "Underline misspelled words in comments and strings.",
        )
        .group(CODE),
        UiSetting::new(
            "spell_check_language",
            "Spell Check Language",
            SettingKind::Text,
            "Preferred spelling dictionary language tag.",
        )
        .group(CODE)
        .depends_on("spell_check"),
        UiSetting::new(
            "spelling_system",
            "Use System Spell Checker",
            SettingKind::Flag,
            "Use the OS spell checker when available.",
        )
        .group(CODE),
        UiSetting::new(
            "inlay_hints",
            "Inlay Hints",
            SettingKind::Flag,
            "Show inline parameter and type hints from language servers.",
        )
        .group(CODE),
        UiSetting::new(
            "code_lens_references",
            "Code Lens References",
            SettingKind::Flag,
            "Show reference counts above declarations.",
        )
        .group(CODE),
        UiSetting::new(
            "mark_symbol",
            "Highlight Occurrences",
            SettingKind::Flag,
            "Highlight the other occurrences of the symbol at the cursor.",
        )
        .group(CODE),
        UiSetting::new(
            "scroll_past_end",
            "Scroll Beyond Last Line",
            SettingKind::Flag,
            "A long file scrolls on until its last line is at the top.",
        )
        .group(CODE),
        UiSetting::new(
            "word_suggestions",
            "Word-Based Suggestions",
            SettingKind::Flag,
            "Suggest words of the open files while no language server runs for a file.",
        )
        .group(CODE),
        UiSetting::new(
            "semantic_highlighting",
            "Semantic Highlighting",
            SettingKind::Flag,
            "Use semantic tokens from language servers.",
        )
        .group(CODE),
        UiSetting::new(
            "csharp_colors",
            "C# Color Palette",
            SettingKind::Choice,
            "Color scheme for C# syntax highlighting.",
        )
        .group(CODE)
        .choices(["resharper", "visual_studio", "skin"]),
        // ---- Editor · Save and format ----
        UiSetting::new(
            "format_on_save",
            "Format on Save",
            SettingKind::Flag,
            "Format documents via language server before saving.",
        )
        .group(SAVE),
        UiSetting::new(
            "organize_imports_on_save",
            "Organize Imports on Save",
            SettingKind::Flag,
            "Sort imports and remove unused ones via language server before saving.",
        )
        .group(SAVE),
        UiSetting::new(
            "fix_all_on_save",
            "Fix All on Save",
            SettingKind::Flag,
            "Apply all automatic fixes of the language server before saving.",
        )
        .group(SAVE),
        UiSetting::new(
            "format_on_type",
            "Format on Type",
            SettingKind::Flag,
            "Format statement endings and new lines while typing.",
        )
        .group(SAVE),
        UiSetting::new(
            "linked_editing",
            "Linked Editing",
            SettingKind::Flag,
            "Rename the closing tag together with the opening one in HTML, XML and JSX.",
        )
        .group(CODE),
        UiSetting::new(
            "continue_lines",
            "Continue Lists and Comments",
            SettingKind::Flag,
            "Begin the next list item in Markdown and continue a comment when you press Enter. Shift+Enter starts a plain line.",
        )
        .group(CODE),
        UiSetting::new(
            "unicode_highlight",
            "Unicode Highlight",
            SettingKind::Flag,
            "Mark invisible characters and characters that look like others in code.",
        )
        .group(CODE),
        UiSetting::new(
            "trim_whitespace",
            "Trim Trailing Whitespace",
            SettingKind::Flag,
            "Remove trailing spaces when saving.",
        )
        .group(SAVE),
        UiSetting::new(
            "final_newline",
            "Insert Final Newline",
            SettingKind::Flag,
            "Ensure files end with a newline on save.",
        )
        .group(SAVE),
        UiSetting::new(
            "auto_save",
            "Auto Save",
            SettingKind::Flag,
            "Save modified files automatically after a pause.",
        )
        .group(SAVE),
        UiSetting::new(
            "auto_save_delay",
            "Auto Save Delay",
            SettingKind::Number,
            "Seconds to wait before auto-saving.",
        )
        .group(SAVE)
        .range(0.5, 10.0)
        .step(0.5)
        .slider()
        .unit("s")
        .depends_on("auto_save"),
        UiSetting::new(
            "auto_save_on_focus_change",
            "Auto Save on Focus Change",
            SettingKind::Flag,
            "Save modified files when you go to another tab, another part of the window or another program.",
        )
        .group(SAVE),
        // ---- Editor · Files ----
        UiSetting::new(
            "files_associations",
            "File Associations",
            SettingKind::Pairs,
            "Map glob patterns to language identifiers.",
        )
        .group(FILES),
        UiSetting::new(
            "files_exclude",
            "Files Exclude",
            SettingKind::List,
            "Glob patterns hidden from the explorer.",
        )
        .group(FILES),
        UiSetting::new(
            "search_exclude",
            "Search Exclude",
            SettingKind::List,
            "Glob patterns excluded from search and quick open.",
        )
        .group(FILES),
        UiSetting::new(
            "search_use_ignore_files",
            "Use Ignore Files",
            SettingKind::Flag,
            "Respect .gitignore files when searching.",
        )
        .group(FILES),
        UiSetting::new(
            "explorer_auto_reveal",
            "Auto Reveal in Explorer",
            SettingKind::Flag,
            "Reveal the active file in the explorer tree.",
        )
        .group(FILES),
        UiSetting::new(
            "show_hidden_files",
            "Show Hidden Files",
            SettingKind::Flag,
            "Show what the setting above leaves out in the Explorer too, such as .git and .hex.",
        )
        .group(FILES),
        // ---- Editor · Git ----
        UiSetting::new(
            GIT_ENABLED,
            "Git Enabled",
            SettingKind::Flag,
            "Enable Git integration and repository status checks.",
        )
        .group(GIT),
        UiSetting::new(
            "git_blame",
            "Inline Git Blame",
            SettingKind::Flag,
            "Show last commit author on the active line.",
        )
        .group(GIT)
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_autofetch",
            "Auto Fetch",
            SettingKind::Flag,
            "Periodically fetch remotes to keep ahead/behind current.",
        )
        .group(GIT)
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_autofetch_interval",
            "Auto Fetch Interval",
            SettingKind::Number,
            "Minutes between automatic fetches.",
        )
        .group(GIT)
        .range(1.0, 60.0)
        .step(1.0)
        .slider()
        .unit("min")
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_pull_mode",
            "Pull Mode",
            SettingKind::Choice,
            "How git pull updates the current branch.",
        )
        .group(GIT)
        .choices(["default", "merge", "rebase", "ff_only"])
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_account",
            "Git Account",
            SettingKind::Text,
            "Preferred GitHub account name for credential helpers.",
        )
        .group(GIT)
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_confirm_sync",
            "Confirm Sync",
            SettingKind::Flag,
            "Confirm before pulling and pushing during sync.",
        )
        .group(GIT)
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_smart_commit",
            "Smart Commit",
            SettingKind::Choice,
            "Behavior when committing with no staged changes.",
        )
        .group(GIT)
        .choices(["ask", "always", "never"])
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_subject_length",
            "Commit Subject Length",
            SettingKind::Whole,
            "Target maximum commit subject line length.",
        )
        .group(GIT)
        .range(20.0, 100.0)
        .depends_on(GIT_ENABLED),
        UiSetting::new(
            "git_line_length",
            "Commit Body Line Length",
            SettingKind::Whole,
            "Target wrap column for commit message bodies.",
        )
        .group(GIT)
        .range(40.0, 120.0)
        .depends_on(GIT_ENABLED),
        // ---- Editor · Run and debug ----
        UiSetting::new(
            "debugger_path",
            "Debugger Path",
            SettingKind::Text,
            "Path to debugger executable (empty auto-detects).",
        )
        .group(RUN),
        UiSetting::new(
            "debug_just_my_code",
            "Debug Just My Code",
            SettingKind::Flag,
            "Step only through user source code when debugging.",
        )
        .group(RUN),
        UiSetting::new(
            "debug_open_panel",
            "Open Debug Panel on Break",
            SettingKind::Flag,
            "Show the call stack and the variables in the side bar when a run stops for the first time.",
        )
        .group(RUN),
        UiSetting::new(
            "debug_time_travel",
            "Time Travel",
            SettingKind::Flag,
            "Show the history of a game and of a HIDL program that stands still below the code, with the values you pinned.",
        )
        .group(RUN),
        UiSetting::new(
            "run_to_terminal",
            "Run in Terminal",
            SettingKind::Flag,
            "Send run output to the integrated terminal instead of Output.",
        )
        .group(RUN),
        UiSetting::new(
            "taskbar_progress",
            "Taskbar Progress",
            SettingKind::Flag,
            "Show build/task progress on the taskbar icon.",
        )
        .group(RUN),
        UiSetting::new(
            "notify_task_finished",
            "Notify Task Finished",
            SettingKind::Flag,
            "Post a notification when a background task completes.",
        )
        .group(RUN),
        // ---- Editor · Keys ----
        UiSetting::new(
            "visual_studio_keys",
            "Visual Studio Keymap",
            SettingKind::Flag,
            "Use Visual Studio shortcuts where they differ from VS Code.",
        )
        .group(KEYS),
        // ---- Editor · HIDL ----
        UiSetting::new(
            "hidl_fix_on_save",
            "Fix and Resume on Save",
            SettingKind::Flag,
            "Automatically trigger Fix and Resume when saving a .hor file during debugging.",
        )
        .group(HIDL),
        UiSetting::new(
            "hidl_live_values",
            "Inline Live Values",
            SettingKind::Flag,
            "Show live runtime value hints inline in .hor files.",
        )
        .group(HIDL),
        // ---- Hex · Startup & Modules & Discord ----
        UiSetting::new(
            "reopen_last",
            "Reopen Last Session",
            SettingKind::Flag,
            "Restore the previous workspace and open tabs on startup.",
        )
        .group(STARTUP),
        UiSetting::new(
            "whats_changed_on_update",
            "Show Release Notes after an Update",
            SettingKind::Flag,
            "Open release notes after an update.",
        )
        .group(STARTUP),
        UiSetting::new(
            "persistent_process",
            "Keep Running in the Background",
            SettingKind::Flag,
            "Keep Hex asleep when closing the window for instant resume.",
        )
        .group(STARTUP),
        UiSetting::new(
            "persistent_at_login",
            "Start in the Background at Login",
            SettingKind::Flag,
            "Launch persistent process at system login.",
        )
        .group(STARTUP)
        .depends_on("persistent_process"),
        UiSetting::new(
            "module_link",
            "Hex Link Module",
            SettingKind::Flag,
            "Enable peer-to-peer Link collaboration module.",
        )
        .group(MODULES),
        UiSetting::new(
            "module_local_ai",
            "Local AI Module",
            SettingKind::Flag,
            "Enable local AI models and edit predictions.",
        )
        .group(MODULES),
        UiSetting::new(
            "module_agentic",
            "Agentic Module",
            SettingKind::Flag,
            "Enable agentic coding chats and orchestration.",
        )
        .group(MODULES),
        UiSetting::new(
            "module_notebooks",
            "Notebooks Module",
            SettingKind::Flag,
            "Enable interactive notebook documents.",
        )
        .group(MODULES),
        UiSetting::new(
            "module_designer",
            "Designer Module",
            SettingKind::Flag,
            "Enable visual UI layout designer.",
        )
        .group(MODULES),
        UiSetting::new(
            "module_photos",
            "Image Viewer Module",
            SettingKind::Flag,
            "Enable integrated image viewer module.",
        )
        .group(MODULES),
        UiSetting::new(
            "module_horizon",
            "Horizon Module",
            SettingKind::Flag,
            "Enable Horizon engine preview integration.",
        )
        .group(MODULES),
        UiSetting::new(
            DISCORD_PRESENCE,
            "Discord Rich Presence",
            SettingKind::Flag,
            "Show active editing status in Discord (user-only).",
        )
        .group(DISCORD),
        UiSetting::new(
            "discord_show_file",
            "Show File Name",
            SettingKind::Flag,
            "Share active file name in Discord presence.",
        )
        .group(DISCORD)
        .depends_on(DISCORD_PRESENCE),
        UiSetting::new(
            "discord_show_workspace",
            "Show Workspace Name",
            SettingKind::Flag,
            "Share workspace name in Discord presence.",
        )
        .group(DISCORD)
        .depends_on(DISCORD_PRESENCE),
        UiSetting::new(
            "discord_show_language_icon",
            "Show Language Icon",
            SettingKind::Flag,
            "Share file language icon in Discord presence.",
        )
        .group(DISCORD)
        .depends_on(DISCORD_PRESENCE),
        UiSetting::new(
            "discord_idle_minutes",
            "Discord Idle Minutes",
            SettingKind::Whole,
            "Minutes of inactivity before showing Idle (0 never).",
        )
        .group(DISCORD)
        .range(0.0, 240.0)
        .unit("min")
        .depends_on(DISCORD_PRESENCE),
        UiSetting::new(
            "discord_hide_globs",
            "Discord Hidden Globs",
            SettingKind::List,
            "Files never named in Discord presence.",
        )
        .group(DISCORD)
        .depends_on(DISCORD_PRESENCE),
        // ---- Appearance ----
        {
            let themes = crate::theme::platform_themes();
            UiSetting::new(
                "theme",
                "Theme",
                SettingKind::Choice,
                "Active theme and color family.",
            )
            .group(THEME)
            .choices(themes.iter().map(|&(k, _)| k))
            .choice_labels(themes.iter().map(|&(_, label)| label))
        },
        UiSetting::new(
            "theme_mode",
            "Theme Mode",
            SettingKind::Choice,
            "Follow system appearance or pin light/dark.",
        )
        .group(THEME)
        .choices(["system", "light", "dark"]),
        UiSetting::new(
            AERO_COLOR_KEY,
            "Aero Color",
            SettingKind::Cards,
            "Window tint swatch for Windows Aero.",
        )
        .group(THEME)
        .choices(AERO_COLOR_IDS.iter().copied()),
        UiSetting::new(
            AERO_INTENSITY_KEY,
            "Aero Intensity",
            SettingKind::Number,
            "Color tint intensity for Windows Aero.",
        )
        .group(THEME)
        .range(AERO_LEAST_INTENSITY as f32, AERO_MOST_INTENSITY as f32)
        .step(1.0)
        .slider()
        .unit("%"),
        UiSetting::new(
            AERO_TRANSPARENCY_KEY,
            "Aero Transparency",
            SettingKind::Flag,
            "Enable translucent window chrome for Windows Aero.",
        )
        .group(THEME),
        UiSetting::new(
            "material",
            "Material",
            SettingKind::Choice,
            "Window surface material.",
        )
        .group(MATERIAL)
        .choices(
            if cfg!(target_os = "windows") {
                &["solid", "glass", "acrylic", "mica"][..]
            } else {
                &["solid", "glass"][..]
            }
            .iter()
            .copied(),
        ),
        UiSetting::new(
            "glass_blur",
            "Glass Blur",
            SettingKind::Number,
            "Blur radius behind translucent panels.",
        )
        .group(MATERIAL)
        .range(0.0, 64.0)
        .step(1.0)
        .slider()
        .unit("px"),
        UiSetting::new(
            "glass_clarity",
            "Glass Clarity",
            SettingKind::Number,
            "Clarity of translucent surfaces.",
        )
        .group(MATERIAL)
        .range(0.0, 1.0)
        .step(0.01)
        .slider(),
        UiSetting::new(
            "glass_bend",
            "Glass Refraction",
            SettingKind::Number,
            "Edge refraction bend offset.",
        )
        .group(MATERIAL)
        .range(0.0, 24.0)
        .step(0.5)
        .slider()
        .unit("px"),
        UiSetting::new(
            "motion",
            "Motion",
            SettingKind::Choice,
            "Follow system animation preference or reduce motion.",
        )
        .group(MOTION)
        .choices(["system", "reduced"]),
        UiSetting::new(
            "ui_animation",
            "UI Animation Speed",
            SettingKind::Number,
            "Multiplier for UI animation speed.",
        )
        .group(MOTION)
        .range(0.25, 3.0)
        .step(0.05)
        .slider()
        .unit("×"),
        UiSetting::new(
            "decorative_effects",
            "Decorative Effects",
            SettingKind::Flag,
            "Enable subtle visual effects.",
        )
        .group(MOTION),
        UiSetting::new(
            "effect_typing_sparks",
            "Typing Sparks",
            SettingKind::Flag,
            "Emit spark particles while typing.",
        )
        .group(MOTION),
        UiSetting::new(
            "effect_sparks",
            "Save Sparks",
            SettingKind::Flag,
            "Emit spark particles on save.",
        )
        .group(MOTION),
        UiSetting::new(
            "effect_caret_glow",
            "Cursor Glow",
            SettingKind::Flag,
            "Soft glow behind the active cursor.",
        )
        .group(MOTION),
        UiSetting::new(
            "effect_spotlight",
            "Pointer Spotlight",
            SettingKind::Flag,
            "Subtle light following the pointer.",
        )
        .group(MOTION),
        UiSetting::new(
            "effect_ripples",
            "Click Ripples",
            SettingKind::Flag,
            "Ripple rings on mouse clicks.",
        )
        .group(MOTION),
        UiSetting::new(
            "effect_trail",
            "Pointer Trail",
            SettingKind::Flag,
            "Ember trail behind the pointer.",
        )
        .group(MOTION),
        UiSetting::new(
            "interface_size",
            "UI Scale",
            SettingKind::Number,
            "Overall editor UI scale multiplier.",
        )
        .group(TEXT_SIZE)
        .range(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE)
        .step(0.05)
        .slider()
        .unit("×"),
        UiSetting::new(
            "text_smoothing",
            "Font Smoothing",
            SettingKind::Choice,
            "Font edge antialiasing strategy.",
        )
        .group(TEXT_SIZE)
        .choices(["auto", "subpixel", "grayscale"]),
        UiSetting::new(
            "hdr",
            "HDR",
            SettingKind::Choice,
            "Enable HDR output when supported by the display.",
        )
        .group(DISPLAY)
        .choices(["auto", "off"]),
        UiSetting::new(
            "hdr_simulate",
            "Simulate HDR",
            SettingKind::Flag,
            "Preview HDR highlights on SDR displays.",
        )
        .group(DISPLAY),
        UiSetting::new(
            "hdr_headroom_cap",
            "HDR Headroom Cap",
            SettingKind::Number,
            "Maximum luminance multiplier above SDR white.",
        )
        .group(DISPLAY)
        .range(LEAST_HDR_HEADROOM_CAP, MOST_HDR_HEADROOM_CAP)
        .step(0.1)
        .slider()
        .unit("×"),
        UiSetting::new(
            "frame_rate",
            "Frame Rate Limit",
            SettingKind::Choice,
            "Maximum frames rendered per second.",
        )
        .group(DISPLAY)
        .choices(FRAME_RATES.iter().copied()),
        UiSetting::new(
            "scroll_speed",
            "Scroll Speed",
            SettingKind::Number,
            "Mouse wheel scrolling multiplier.",
        )
        .group(SCROLLING)
        .range(0.25, 5.0)
        .step(0.25)
        .slider()
        .unit("×"),
        UiSetting::new(
            "middle_scroll_speed",
            "Middle-Button Scroll Speed",
            SettingKind::Number,
            "Middle-click autoscroll multiplier.",
        )
        .group(SCROLLING)
        .range(0.25, 5.0)
        .step(0.25)
        .slider()
        .unit("×"),
        UiSetting::new(
            "haptics",
            "Haptics",
            SettingKind::Choice,
            "Trackpad haptic feedback policy.",
        )
        .group(SCROLLING)
        .choices(HAPTICS_CHOICES.iter().copied()),
        UiSetting::new(
            "macos_system_momentum",
            "macOS System Momentum",
            SettingKind::Flag,
            "Use native trackpad scroll momentum on macOS.",
        )
        .group(SCROLLING),
        UiSetting::new(
            "macos_native_menu",
            "macOS Native Menu Bar",
            SettingKind::Flag,
            "Use system menu bar on macOS.",
        )
        .group(WINDOW),
        // ---- Performance ----
        UiSetting::new(
            "low_latency",
            "Low Latency",
            SettingKind::Flag,
            "Present input updates immediately at higher GPU cost.",
        )
        .group(LATENCY),
        UiSetting::new(
            "render_scale",
            "Render Scale",
            SettingKind::Choice,
            "Internal rendering resolution mode.",
        )
        .group(RENDERING)
        .choices(["auto", "native", "manual"]),
        UiSetting::new(
            "render_scale_percent",
            "Render Scale Percent",
            SettingKind::Number,
            "Manual render scale percentage.",
        )
        .group(RENDERING)
        .range(25.0, 100.0)
        .step(5.0)
        .slider()
        .unit("%"),
        UiSetting::new(
            "render_composition",
            "Render Composition",
            SettingKind::Choice,
            "Whether UI stays native resolution or scales with frame.",
        )
        .group(RENDERING)
        .choices(["native_ui", "whole_frame"]),
        UiSetting::new(
            "render_upscaler",
            "Render Upscaler",
            SettingKind::Choice,
            "Upscaling filter used below native resolution.",
        )
        .group(RENDERING)
        .choices(["cas", "fsr1", "gsr1", "bilinear", "nearest"]),
        UiSetting::new(
            "render_sharpness",
            "Render Sharpness",
            SettingKind::Number,
            "CAS sharpening strength.",
        )
        .group(RENDERING)
        .range(0.0, 1.0)
        .step(0.05)
        .slider(),
        UiSetting::new(
            "reduce_on_battery",
            "Reduce Effects on Battery",
            SettingKind::Flag,
            "Scale back HDR and visual effects when on battery power.",
        )
        .group(POWER),
        // ---- AI & Link ----
        UiSetting::new(
            "mcp_server",
            "MCP Server",
            SettingKind::Flag,
            "Allow local AI agents to connect over MCP (user-only).",
        )
        .group(AGENTS),
        UiSetting::new(
            "no_ai",
            "Turn Off All AI Features",
            SettingKind::Flag,
            "Disable all AI agents, chats, and prediction features (requires restart).",
        )
        .group(AGENTS),
        UiSetting::new(
            "agents_resume_after_limit",
            "Resume After Limit",
            SettingKind::Flag,
            "Automatically resume agent runs when rate limits reset.",
        )
        .group(AGENTS),
        UiSetting::new(
            "agents_auto_settle_seconds",
            "Auto-Settle Seconds",
            SettingKind::Whole,
            "Seconds before finished chats settle (0 never).",
        )
        .group(AGENTS)
        .range(0.0, 3600.0)
        .unit("s"),
        UiSetting::new(
            "agents_at_once",
            "Agents at Once",
            SettingKind::Whole,
            "How many agents may work for one chat at the same time. Each of them takes tokens of its own.",
        )
        .group(AGENTS)
        .range(1.0, 16.0),
        UiSetting::new(
            "notify_agent_finished",
            "Notify Agent Finished",
            SettingKind::Flag,
            "Post a notification when an agent finishes.",
        )
        .group(AGENTS),
        UiSetting::new(
            "agents_reveal_terminal",
            "Agents Reveal Terminal",
            SettingKind::Flag,
            "Open the terminal panel when an agent runs a command.",
        )
        .group(AGENTS),
        UiSetting::new(
            AGENT_DATA_FOLDER,
            "Agent Data Folder",
            SettingKind::Text,
            "Custom directory for agent chats and scratch data (user-only).",
        )
        .group(AGENTS),
        UiSetting::new(
            "link",
            "Hex Link",
            SettingKind::Flag,
            "Enable Hex Link listener and device pairing (user-only).",
        )
        .group(LINK),
        UiSetting::new(
            "link_port",
            "Link Port",
            SettingKind::Whole,
            "TCP port used by Hex Link.",
        )
        .group(LINK)
        .range(1024.0, 65535.0),
        UiSetting::new(
            "link_name",
            "Link Device Name",
            SettingKind::Text,
            "Device name advertised on Hex Link.",
        )
        .group(LINK),
        UiSetting::new(
            "link_discoverable",
            "Link Discoverable",
            SettingKind::Flag,
            "Advertise this device via LAN mDNS while Link is enabled.",
        )
        .group(LINK),
        UiSetting::new(
            "link_talk_open_on_message",
            "Open Chat on Message",
            SettingKind::Flag,
            "Open Link Chat automatically on incoming messages.",
        )
        .group(LINK),
        UiSetting::new(
            "link_pair_biometrics",
            "Require Biometrics for Pairing",
            SettingKind::Flag,
            "Require Touch ID or Windows Hello for elevated pairing.",
        )
        .group(LINK),
        UiSetting::new(
            "link_invite_rights",
            "Default Invite Permissions",
            SettingKind::Choice,
            "Default permissions granted by a Link invite.",
        )
        .group(LINK)
        .choices(["work_together", "use_agents"]),
        UiSetting::new(
            "link_system_file_folders",
            "Link System File Folders",
            SettingKind::List,
            "Absolute folders opting out of Link OS file exclusions.",
        )
        .group(LINK_SYNC),
        UiSetting::new(
            PREDICTION_API_KEY,
            "Edit Prediction API Key",
            SettingKind::Secret,
            "API key for edit prediction provider.",
        )
        .group(AI),
    ];
    list.retain(|setting| !WITHOUT_EFFECT.contains(&setting.key.as_str()));

    for setting in &mut list {
        let old = OLD_NAMES.iter().find(|(key, _)| *key == setting.key).map_or("", |(_, name)| *name);
        let words = [legacy_keywords(&setting.key), old].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" ");
        if !words.is_empty() {
            setting.keywords = words;
        }
    }
    list
}

/// Filters the catalog to workspace-scoped rows when `scope` is [`SettingsScope::Workspace`].
pub fn scoped_catalog(scope: SettingsScope) -> Vec<UiSetting> {
    let all = settings_catalog();
    match scope {
        SettingsScope::User => all,
        SettingsScope::Workspace => all
            .into_iter()
            .filter(|s| is_workspace_key(&s.key))
            .collect(),
    }
}

/// Event raised by [`HexSettingsSource`] whenever the user edits or resets a setting row.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsChangeNotice {
    Applied {
        key: String,
        scope: SettingsScope,
        value: Option<Value>,
    },
    OverriddenByWorkspace {
        key: String,
    },
    WriteError {
        key: String,
        message: String,
    },
}

/// `horizon_ui::settings::SettingsSource` backed by a shared [`HexSettings`].
///
/// Supports both User and Workspace scopes with proper override isolation, reset handling,
/// and change notices for the app host to repaint/save/notify.
pub struct HexSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    scope: SettingsScope,
    catalog: Vec<UiSetting>,
    storage: Option<Rc<dyn SettingsStorage>>,
    pub on_notice: Option<Box<dyn FnMut(SettingsChangeNotice)>>,
}

impl HexSettingsSource {
    pub fn new(
        settings: Rc<RefCell<HexSettings>>,
        scope: SettingsScope,
        storage: Option<Rc<dyn SettingsStorage>>,
    ) -> Self {
        Self {
            settings,
            scope,
            catalog: scoped_catalog(scope),
            storage,
            on_notice: None,
        }
    }

    pub fn scope(&self) -> SettingsScope {
        self.scope
    }

    pub fn set_scope(&mut self, scope: SettingsScope) {
        if self.scope != scope {
            self.scope = scope;
            self.catalog = scoped_catalog(scope);
        }
    }

    fn emit(&mut self, notice: SettingsChangeNotice) {
        if let Some(cb) = self.on_notice.as_mut() {
            cb(notice);
        }
    }
}

impl SettingsSource for HexSettingsSource {
    fn section(&self) -> &str {
        SettingsSections::EDITOR
    }

    fn settings(&self) -> &[UiSetting] {
        &self.catalog
    }

    fn get(&self, key: &str) -> Option<Value> {
        let s = self.settings.borrow();
        if key == PREDICTION_API_KEY {
            return Some(Value::String(
                s.edit_predictions_api_key_masked().to_string(),
            ));
        }
        if !is_workspace_key(key) {
            return s.value_of(key);
        }
        match self.scope {
            SettingsScope::Workspace => s
                .workspace_values()
                .get(key)
                .cloned()
                .or_else(|| s.value_of(key)),
            SettingsScope::User => {
                if s.is_overridden(key) {
                    s.user_value(key)
                } else {
                    s.value_of(key)
                }
            }
        }
    }

    fn is_modified(&self, key: &str) -> bool {
        let s = self.settings.borrow();
        if key == PREDICTION_API_KEY {
            return s.has_edit_predictions_api_key();
        }
        if self.scope == SettingsScope::Workspace && is_workspace_key(key) {
            return s.is_overridden(key);
        }
        let Some(current) = self.get(key) else {
            return false;
        };
        let Some(default_val) = usual_values().get(key) else {
            return false;
        };
        horizon_hidl::write_value(&current) != horizon_hidl::write_value(default_val)
    }

    fn set(&mut self, key: &str, value: Value) {
        let notice = {
            let mut s = self.settings.borrow_mut();
            if key == PREDICTION_API_KEY {
                let raw = match &value {
                    Value::String(text) => text.as_str(),
                    _ => "",
                };
                if raw.is_empty() {
                    s.clear_edit_predictions_api_key();
                    SettingsChangeNotice::Applied {
                        key: key.to_string(),
                        scope: SettingsScope::User,
                        value: Some(Value::String(String::new())),
                    }
                } else {
                    s.set_edit_predictions_api_key(raw);
                    SettingsChangeNotice::Applied {
                        key: key.to_string(),
                        scope: SettingsScope::User,
                        value: Some(Value::String("set".to_string())),
                    }
                }
            } else if self.scope == SettingsScope::Workspace && is_workspace_key(key) {
                if let Some(storage) = &self.storage {
                    match s.set_workspace(key, value.clone(), storage.as_ref()) {
                        Some(msg) => SettingsChangeNotice::WriteError {
                            key: key.to_string(),
                            message: msg,
                        },
                        None => SettingsChangeNotice::Applied {
                            key: key.to_string(),
                            scope: SettingsScope::Workspace,
                            value: Some(value),
                        },
                    }
                } else {
                    s.workspace_values.insert(key.to_string(), value.clone());
                    s.try_apply(key, value.clone());
                    SettingsChangeNotice::Applied {
                        key: key.to_string(),
                        scope: SettingsScope::Workspace,
                        value: Some(value),
                    }
                }
            } else if is_workspace_key(key) && s.is_overridden(key) {
                s.set_user(key, Some(value));
                SettingsChangeNotice::OverriddenByWorkspace {
                    key: key.to_string(),
                }
            } else {
                s.try_apply(key, value.clone());
                s.set_user(key, Some(value.clone()));
                SettingsChangeNotice::Applied {
                    key: key.to_string(),
                    scope: SettingsScope::User,
                    value: Some(value),
                }
            }
        };
        self.emit(notice);
    }

    fn reset(&mut self, key: &str) {
        let notice = {
            let mut s = self.settings.borrow_mut();
            if key == PREDICTION_API_KEY {
                s.clear_edit_predictions_api_key();
                SettingsChangeNotice::Applied {
                    key: key.to_string(),
                    scope: SettingsScope::User,
                    value: None,
                }
            } else if self.scope == SettingsScope::Workspace && is_workspace_key(key) {
                if let Some(storage) = &self.storage {
                    match s.remove_workspace(key, storage.as_ref()) {
                        Some(msg) => SettingsChangeNotice::WriteError {
                            key: key.to_string(),
                            message: msg,
                        },
                        None => SettingsChangeNotice::Applied {
                            key: key.to_string(),
                            scope: SettingsScope::Workspace,
                            value: None,
                        },
                    }
                } else {
                    s.workspace_values.remove(key);
                    if let Some(restore) = s.user_value(key) {
                        s.try_apply(key, restore);
                    }
                    SettingsChangeNotice::Applied {
                        key: key.to_string(),
                        scope: SettingsScope::Workspace,
                        value: None,
                    }
                }
            } else if is_workspace_key(key) && s.is_overridden(key) {
                s.set_user(key, None);
                SettingsChangeNotice::OverriddenByWorkspace {
                    key: key.to_string(),
                }
            } else {
                if let Some(default_val) = usual_values().get(key).cloned() {
                    s.try_apply(key, default_val);
                }
                s.set_user(key, None);
                SettingsChangeNotice::Applied {
                    key: key.to_string(),
                    scope: SettingsScope::User,
                    value: None,
                }
            }
        };
        self.emit(notice);
    }

    fn default_value(&self, key: &str) -> Option<Value> {
        if key == PREDICTION_API_KEY {
            return Some(Value::String(String::new()));
        }
        usual_values().get(key).cloned()
    }
}

/// Constructs a ready-to-mount [`SettingsPage`] bound to `settings` for the chosen scope,
/// wired with scope notes (`"Set by workspace"` / `"Also in user"`).
pub fn build_settings_page(
    settings: Rc<RefCell<HexSettings>>,
    scope: SettingsScope,
    storage: Option<Rc<dyn SettingsStorage>>,
) -> SettingsPage {
    let notes_settings = Rc::clone(&settings);
    let terminal_source = (scope == SettingsScope::User)
        .then(|| super::terminal::TerminalSettingsSource::new(Rc::clone(&settings)));
    // What the enabled extensions declare, the user's like the terminal's: a repository cannot
    // set an extension's settings for whoever opens it.
    let extension_source = (scope == SettingsScope::User)
        .then(|| {
            let groups = settings.borrow().extension_schema.clone();
            (!groups.is_empty()).then(|| {
                super::extensions::ExtensionSettingsSource::new(Rc::clone(&settings), &groups)
            })
        })
        .flatten();
    let source = HexSettingsSource::new(settings, scope, storage);
    let mut page = SettingsPage::new().with_source(source);
    // The terminal's own preferences are the user's, never a workspace's.
    if let Some(terminal_source) = terminal_source {
        page.add_source(Box::new(terminal_source));
    }
    if let Some(extension_source) = extension_source {
        page.add_source(Box::new(extension_source));
    }
    page.order_parts(BUILT_IN_PARTS);
    page.note_of = Some(Box::new(move |key| {
        let s = notes_settings.borrow();
        match s.scope_note(key, scope)? {
            super::workspace::ScopeNote::SetByWorkspace { .. } => {
                Some("Set by workspace".to_string())
            }
            super::workspace::ScopeNote::AlsoInUser { .. } => Some("Also in user".to_string()),
        }
    }));
    page
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{OLD_NAMES, WITHOUT_EFFECT, settings_catalog};

    /// The code of Hex without comments, tests and what only stores, lists and converts settings.
    fn code_that_reads_settings(folder: &Path, code: &mut String) {
        const ONLY_KEEP: [&str; 11] = [
            "appearance.rs", "choices.rs", "model.rs", "panel.rs", "persistence.rs", "profiles.rs", "shared.rs", "table.rs", "ui.rs",
            "vscode_import.rs", "workspace.rs",
        ];
        let is_settings = folder.ends_with("settings");
        for entry in fs::read_dir(folder).expect("the source of Hex").flatten() {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            if path.is_dir() {
                code_that_reads_settings(&path, code);
            } else if name.ends_with(".rs") && !name.contains("test") && !(is_settings && ONLY_KEEP.contains(&name.as_str())) && name != "vscode_import.rs" {
                let text = fs::read_to_string(&path).expect("a source file");
                let text = text.split("#[cfg(test)]\nmod ").next().unwrap_or(&text);
                for line in text.lines().filter(|line| !line.trim_start().starts_with("//")) {
                    code.push_str(line);
                    code.push('\n');
                }
            }
        }
    }

    /// Someone who changes a setting expects that something happens. So each one in the window is read somewhere, and
    /// one that is read now has to come out of the list of those that aren't.
    #[test]
    fn every_setting_in_the_window_does_something() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut code = String::new();
        code_that_reads_settings(&source, &mut code);
        // As a field, or as a text that a value is asked for with.
        let is_there = |name: &str| {
            code.match_indices(name).any(|(at, _)| {
                let after = code[at + name.len()..].chars().next();
                code[..at].ends_with(['.', '"']) && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        };
        let table = fs::read_to_string(source.join("settings/table.rs")).expect("the table of the settings");
        let is_read = |key: &str| {
            // A row names the key and the field, which are the same but for a few.
            let field = table.split_once(&format!("_row!(\"{key}\", ")).map(|(_, rest)| rest);
            let field = field.and_then(|rest| rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).next());
            let names = [Some(key), field];
            names.into_iter().flatten().any(is_there)
        };
        // Read by a name that isn't in the table.
        const BY_ANOTHER_NAME: [&str; 2] = ["files_associations", "edit_predictions_api_key"];
        let shown = settings_catalog();
        let none: Vec<_> = shown.iter().map(|setting| setting.key.as_str()).filter(|key| !is_read(key) && !BY_ANOTHER_NAME.contains(key)).collect();
        assert!(none.is_empty(), "nothing reads {none:?}");
        let read: Vec<_> = WITHOUT_EFFECT.iter().filter(|key| is_read(key)).collect();
        assert!(read.is_empty(), "these do something now {read:?}");
    }

    #[test]
    fn a_setting_is_found_by_its_earlier_name() {
        let list = settings_catalog();
        for (key, name) in OLD_NAMES {
            let setting = list.iter().find(|setting| setting.key == *key).unwrap_or_else(|| panic!("there is no {key}"));
            assert!(setting.keywords.contains(name), "{key}: {}", setting.keywords);
            assert_ne!(setting.title.to_lowercase(), *name, "{key} is still called so");
        }
    }
}
