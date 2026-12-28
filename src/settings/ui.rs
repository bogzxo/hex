//! The rows of the Settings window about Hex itself, and what the page of Horizon asks and changes of them.

use super::model::*;
use super::table::usual_values;
use super::workspace::is_workspace_key;
use horizon_hidl::Value;
use horizon_ui::look::Density;
use horizon_ui::settings::{SettingKind, SettingsSections, SettingsSource, SettingsStorage, UiSetting, in_words};
use std::{cell::RefCell, rc::Rc};

// ---- Parts and sections -------------------------------------------------------------------------

pub const THEME: &str = "Looks · Theme and Colors";
pub const SIZE: &str = "Looks · Density and Size";
pub const MOTION: &str = "Looks · Motion";
pub const TEXT: &str = "Editor · Text";
pub const CARET: &str = "Editor · Cursor";
pub const COMPLETION: &str = "Editor · Completion";
pub const SAVE: &str = "Editor · Save and Format";
pub const FILES: &str = "Editor · Files";
pub const GIT: &str = "Editor · Git";
pub const RUN: &str = "Editor · Run and Debug";
pub const HIDL: &str = "Editor · HIDL";
pub const KEYS: &str = "Editor · Keys";
pub const MODULES: &str = "Hex · Modules";
pub const AGENTS: &str = "AI · Agents";
pub const AI: &str = "AI · Local AI";
pub const LINK: &str = "Link · Connection";

pub const GIT_ENABLED: &str = "git_enabled";

/// The parts in their order. The ones of others come after them.
pub const BUILT_IN_PARTS: &[&str] = &["Looks", "Editor", "Terminal", "Hex", "AI", "Link", "Extensions"];

/// Further words that find a setting, for people who look for it under the name of the section it was in or by what it does.
fn further_words(key: &str) -> &'static str {
    match key {
        "theme" | "theme_mode" | "material" | "aero_color" | "aero_intensity" | "hdr" | "row_density" => "appearance",
        "caret_glide" | "ui_animation" | "motion" | "scroll_speed" | "middle_scroll_speed" => "appearance motion scrolling",
        "interface_size" => "appearance panels zoom",
        "code_zoom" | "code_font" | "minimap" => "appearance code text",
        "tools_for_other_programs" => "run and debug mcp server claude codex agent connect",
        "no_ai" | "link" | "link_port" | "link_name" => "run and debug",
        "format_on_type" => "text",
        "linked_editing" => "html xml jsx rename closing tag",
        "continue_lines" => "enter new line markdown bullet numbered list documentation comment",
        "preview_tabs" => "single click editor italic replace",
        "unicode_highlight" => "invisible ambiguous characters zero width homoglyph bidirectional",
        "fix_all_on_save" | "organize_imports_on_save" | "format_on_save" | "trim_whitespace" | "final_newline" | "auto_save"
        | "auto_save_delay" | "auto_save_on_focus_change" => "files",
        "reopen_last" => "files editor startup session",
        "files_exclude" | "search_exclude" | "search_use_ignore_files" => "search",
        "visual_studio_keys" | "wrap_code" => "code",
        "diff_unified" | "diff_ignore_whitespace" | "diff_hide_unchanged" => "compare changes text",
        "cursor_style" | "caret_fast_after" | "caret_fast_rate" => "text",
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
    ("no_ai", "no ai"),
    ("problems_in_lines", "problems in their lines"),
    ("scroll_past_end", "scroll past the last line"),
    ("word_suggestions", "suggest words"),
];

/// The settings of the editor that have a row in the window, in its order.
pub fn settings_catalog() -> Vec<UiSetting> {
    let mut list = vec![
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
            "material",
            "Material",
            SettingKind::Choice,
            "Window surface material.",
        )
        .group(THEME)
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
            "hdr",
            "HDR",
            SettingKind::Choice,
            "Enable HDR output when supported by the display.",
        )
        .group(THEME)
        .choices(["auto", "off"]),
        UiSetting::new(
            "row_density",
            "Row Density",
            SettingKind::Choice,
            "How close the rows of trees, lists and tables stand. Comfortable is 28 high, compact is 24.",
        )
        .group(SIZE)
        .choices(Density::ALL.map(Density::key)),
        UiSetting::new(
            "interface_size",
            "UI Scale",
            SettingKind::Number,
            "Overall editor UI scale multiplier.",
        )
        .group(SIZE)
        .range(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE)
        .step(0.05)
        .slider()
        .unit("×"),
        UiSetting::new(
            "code_font",
            "Code Font",
            SettingKind::Choice,
            "The font code is written in.",
        )
        .group(SIZE)
        .choices(super::choices::code_font_choices("").0)
        .choice_labels(super::choices::code_font_choices("").1),
        UiSetting::new(
            "code_zoom",
            "Editor Zoom",
            SettingKind::Number,
            "Scale code font size relative to the editor UI.",
        )
        .group(SIZE)
        .range(0.5, 3.0)
        .step(0.05)
        .slider()
        .unit("×"),
        UiSetting::new(
            "minimap",
            "Minimap",
            SettingKind::Flag,
            "Show a scaled overview of the code on the right.",
        )
        .group(SIZE),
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
            "scroll_speed",
            "Scroll Speed",
            SettingKind::Number,
            "Mouse wheel scrolling multiplier.",
        )
        .group(MOTION)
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
        .group(MOTION)
        .range(0.25, 5.0)
        .step(0.25)
        .slider()
        .unit("×"),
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
            "editorconfig",
            "Use EditorConfig",
            SettingKind::Flag,
            "Respect .editorconfig files for indentation and save rules.",
        )
        .group(TEXT),
        UiSetting::new(
            "wrap_code",
            "Word Wrap",
            SettingKind::Flag,
            "Wrap long lines at the edge of the editor.",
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
            "render_whitespace",
            "Render Whitespace",
            SettingKind::Choice,
            "Controls how whitespace characters are drawn.",
        )
        .group(TEXT)
        .choices(["none", "selection", "boundary", "all"]),
        UiSetting::new(
            "unicode_highlight",
            "Unicode Highlight",
            SettingKind::Flag,
            "Mark invisible characters and characters that look like others in code.",
        )
        .group(TEXT),
        UiSetting::new(
            "semantic_highlighting",
            "Semantic Highlighting",
            SettingKind::Flag,
            "Use semantic tokens from language servers.",
        )
        .group(TEXT),
        UiSetting::new(
            "mark_symbol",
            "Highlight Occurrences",
            SettingKind::Flag,
            "Highlight the other occurrences of the symbol at the cursor.",
        )
        .group(TEXT),
        UiSetting::new(
            "inlay_hints",
            "Inlay Hints",
            SettingKind::Flag,
            "Show inline parameter and type hints from language servers.",
        )
        .group(TEXT),
        UiSetting::new(
            "code_lens_references",
            "Code Lens References",
            SettingKind::Flag,
            "Show reference counts above declarations.",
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
            "scroll_past_end",
            "Scroll Beyond Last Line",
            SettingKind::Flag,
            "A long file scrolls on until its last line is at the top.",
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
        UiSetting::new(
            "word_suggestions",
            "Word-Based Suggestions",
            SettingKind::Flag,
            "Suggest words of the open files while no language server runs for a file.",
        )
        .group(COMPLETION),
        UiSetting::new(
            "linked_editing",
            "Linked Editing",
            SettingKind::Flag,
            "Rename the closing tag together with the opening one in HTML, XML and JSX.",
        )
        .group(COMPLETION),
        UiSetting::new(
            "continue_lines",
            "Continue Lists and Comments",
            SettingKind::Flag,
            "Begin the next list item in Markdown and continue a comment when you press Enter. Shift+Enter starts a plain line.",
        )
        .group(COMPLETION),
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
        UiSetting::new(
            "reopen_last",
            "Reopen Last Session",
            SettingKind::Flag,
            "Restore the previous workspace and open tabs on startup.",
        )
        .group(FILES),
        UiSetting::new(
            "preview_tabs",
            "Preview Tabs",
            SettingKind::Flag,
            "Use one tab for the files you click in the file tree or in the search results, until you edit or double-click one.",
        )
        .group(FILES),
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
            "show_hidden_files",
            "Show Hidden Files",
            SettingKind::Flag,
            "Show what the setting above leaves out in the Explorer too, such as .git and .hex.",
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
        UiSetting::new(
            "diff_unified",
            "Unified Diffs",
            SettingKind::Flag,
            "Show what changed in a file as one text. When this is off, the two versions are side by side.",
        )
        .group(GIT),
        UiSetting::new(
            "diff_ignore_whitespace",
            "Ignore Whitespace in Diffs",
            SettingKind::Flag,
            "Don't count a line as changed when only the spaces and tabs at its start or end are different.",
        )
        .group(GIT),
        UiSetting::new(
            "diff_hide_unchanged",
            "Collapse Unchanged Lines in Diffs",
            SettingKind::Flag,
            "Show only the changes with a few lines around them. A click opens the rest.",
        )
        .group(GIT),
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
        UiSetting::new(
            "visual_studio_keys",
            "Visual Studio Keymap",
            SettingKind::Flag,
            "Use Visual Studio shortcuts where they differ from VS Code.",
        )
        .group(KEYS),
        UiSetting::new(
            "tools_for_other_programs",
            crate::app::agent_tools::LETS_OTHERS_IN,
            SettingKind::Flag,
            "An agent that you start yourself, such as one in a terminal, can then read the open project, its errors, scenes and Git history through Hex. It can't change or run anything. Hex shows how to connect one under Agents.",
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
            "agents_at_once",
            "Agents at Once",
            SettingKind::Whole,
            "How many agents may work for one chat at the same time. Each of them takes tokens of its own. Fewer begin at once while the computer has little free memory, and the others wait.",
        )
        .group(AGENTS)
        .range(1.0, 16.0),
        UiSetting::new(
            AGENT_DATA_FOLDER,
            "Agent Data Folder",
            SettingKind::Text,
            "Custom directory for agent chats and scratch data (user-only).",
        )
        .group(AGENTS),
        UiSetting::new(
            PREDICTION_API_KEY,
            "Edit Prediction API Key",
            SettingKind::Secret,
            "API key for edit prediction provider.",
        )
        .group(AI),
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
    ];

    for setting in &mut list {
        let old = OLD_NAMES.iter().find(|(key, _)| *key == setting.key).map_or("", |(_, name)| *name);
        let words = [further_words(&setting.key), old].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" ");
        if !words.is_empty() {
            setting.keywords = words;
        }
    }
    list
}

/// A setting of the editor in a few words, for the list that finds everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingInShort {
    pub key: String,
    pub name: String,
    /// The part of the settings it stands in.
    pub section: String,
    /// Other words it is known by.
    pub words: String,
    /// How it is set now, empty if that is a secret or takes more than a few words.
    pub value: String,
}

/// All settings of the editor in short, as they hold now.
#[must_use]
pub fn settings_in_short(settings: &HexSettings) -> Vec<SettingInShort> {
    let in_short = |setting: UiSetting| {
        let value = settings.value_of(&setting.key).map(|value| in_words(&setting, &value));
        SettingInShort {
            section: setting.group.replace(" \u{b7} ", ", "),
            value: value.unwrap_or_default(),
            key: setting.key,
            name: setting.title,
            words: setting.keywords,
        }
    };
    settings_catalog().into_iter().map(in_short).collect()
}

/// The settings of the editor as the page of Horizon asks for them, those of a person or those of the open project.
pub struct HexSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    scope: SettingsScope,
    catalog: Vec<UiSetting>,
    storage: Option<Rc<dyn SettingsStorage>>,
}

impl HexSettingsSource {
    pub fn new(settings: Rc<RefCell<HexSettings>>, scope: SettingsScope, storage: Option<Rc<dyn SettingsStorage>>) -> Self {
        let mut catalog = settings_catalog();
        // A project has only the ones that make sense for everybody who opens it.
        catalog.retain(|setting| scope == SettingsScope::User || is_workspace_key(&setting.key));
        Self { settings, scope, catalog, storage }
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

    // A file that can't be written keeps the change waiting, and the panel says why when it saves.
    fn set(&mut self, key: &str, value: Value) {
        let mut s = self.settings.borrow_mut();
        if key == PREDICTION_API_KEY {
            match &value {
                Value::String(text) if !text.is_empty() => s.set_edit_predictions_api_key(text),
                _ => s.clear_edit_predictions_api_key(),
            }
        } else if self.scope == SettingsScope::Workspace && is_workspace_key(key) {
            if let Some(storage) = &self.storage {
                let _ = s.set_workspace(key, value, storage.as_ref());
            } else {
                s.workspace_values.insert(key.to_string(), value.clone());
                s.try_apply(key, value);
            }
        } else {
            // What the project says of it goes on holding there.
            if !(is_workspace_key(key) && s.is_overridden(key)) {
                s.try_apply(key, value.clone());
            }
            s.set_user(key, Some(value));
        }
    }

    fn reset(&mut self, key: &str) {
        let mut s = self.settings.borrow_mut();
        if key == PREDICTION_API_KEY {
            s.clear_edit_predictions_api_key();
        } else if self.scope == SettingsScope::Workspace && is_workspace_key(key) {
            if let Some(storage) = &self.storage {
                let _ = s.remove_workspace(key, storage.as_ref());
            } else {
                s.workspace_values.remove(key);
                if let Some(restore) = s.user_value(key) {
                    s.try_apply(key, restore);
                }
            }
        } else {
            if !(is_workspace_key(key) && s.is_overridden(key))
                && let Some(usual) = usual_values().get(key).cloned()
            {
                s.try_apply(key, usual);
            }
            s.set_user(key, None);
        }
    }

    fn default_value(&self, key: &str) -> Option<Value> {
        if key == PREDICTION_API_KEY {
            return Some(Value::String(String::new()));
        }
        usual_values().get(key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{OLD_NAMES, settings_catalog};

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
                // The window itself only shows them.
                if !path.ends_with("settings/panel") {
                    code_that_reads_settings(&path, code);
                }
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

    /// Someone who changes a setting expects that something happens. So each one in the window is read somewhere.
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
