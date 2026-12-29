//! The rows of the Settings window about Hex itself, and what the page of Horizon asks and changes of them.

use super::choices::{code_font_choices, interface_font_choices, known_choices};
use super::model::*;
use super::table::usual_values;
use super::workspace::is_workspace_key;
use crate::theme::{AERO_SWATCHES, CODE_PX};
use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSections, SettingsSource, SettingsStorage, UiSetting, in_words};
use std::{cell::RefCell, rc::Rc};

// ---- Parts and sections -------------------------------------------------------------------------

pub const THEME: &str = "Appearance · Theme and Colors";
pub const SIZE: &str = "Appearance · Density and Size";
pub const MOTION: &str = "Appearance · Motion";
pub const TEXT: &str = "Editor · Text";
pub const CARET: &str = "Editor · Cursor";
pub const COMPLETION: &str = "Editor · Completion";
pub const SAVE: &str = "Editor · Saving and Formatting";
pub const FILES: &str = "Editor · Files";
pub const GIT: &str = "Editor · Git";
pub const RUN: &str = "Editor · Run and Debug";
pub const HIDL: &str = "Editor · HIDL";
pub const KEYS: &str = "Editor · Keyboard";
pub const MODULES: &str = "Hex · Modules";
pub const OWN_FILES: &str = "Hex · Files";
pub const UPDATES: &str = "Hex · Updates";
pub const EXTENSIONS: &str = "Extensions · Installed";
pub const AGENTS: &str = "AI · Agents";
pub const AI: &str = "AI · Local AI";

pub const GIT_ENABLED: &str = "git_enabled";

/// The parts in their order. The ones of others come after them.
pub const BUILT_IN_PARTS: &[&str] = &["Project", "Scripts", "Appearance", "Editor", "Terminal", "Hex", "AI", "Extensions"];

/// Further words that find a setting, for people who look for it under the name of the section it was in or by what it does.
fn further_words(key: &str) -> &'static str {
    match key {
        "theme" | "theme_mode" | "material" | "aero_color" | "aero_intensity" | "row_density" => "appearance",
        "caret_glide" | "motion_time" | "motion" | "scroll_speed" | "middle_scroll_speed" => "appearance motion scrolling",
        "interface_size" => "appearance panels zoom percent dpi bigger smaller",
        "interface_font" => "appearance family typeface",
        "code_zoom" | "code_font" | "minimap" => "appearance code text editor family typeface",
        "line_height" => "appearance code text spacing leading",
        "tools_for_other_programs" => "run and debug mcp server claude codex agent connect",
        NO_AI => "run and debug disable predictions edits chat",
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

/// What isn't written into a profile for another computer: where something is on this one, and who may reach it from outside.
const STAYS_HERE: &[&str] = &["debugger_path", "tools_for_other_programs"];

/// What a setting was called before it got the name that other editors have for it.
const OLD_NAMES: &[(&str, &str)] = &[
    ("caret_fast_after", "fast caret delay"),
    ("caret_fast_rate", "fast caret rate"),
    ("caret_glide", "caret glide"),
    ("code_zoom", "code zoom"),
    ("cursor_style", "caret"),
    ("interface_size", "interface size"),
    ("mark_symbol", "mark symbol at caret"),
    (NO_AI, "no ai"),
    ("problems_in_lines", "problems in their lines"),
    ("scroll_past_end", "scroll past the last line"),
    ("word_suggestions", "suggest words"),
];

/// What the system is called where a setting does as it does.
const SYSTEM: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "System"
};

/// How far a notch of the wheel goes at a speed of 1, in lines.
const WHEEL_LINES: f32 = 3.0;

fn row(kind: SettingKind, key: &str, title: &str, help: &str) -> UiSetting {
    UiSetting::new(key, title, kind, help)
}

fn flag(key: &str, title: &str, help: &str) -> UiSetting {
    row(SettingKind::Flag, key, title, help)
}

fn number(key: &str, title: &str, help: &str, [least, most]: [f32; 2], step: f32) -> UiSetting {
    row(SettingKind::Number, key, title, help).range(least, most).step(step)
}

fn whole(key: &str, title: &str, help: &str, [least, most]: [f32; 2]) -> UiSetting {
    row(SettingKind::Whole, key, title, help).range(least, most)
}

/// Each choice as it is kept and as it is read.
fn choice<const N: usize>(key: &str, title: &str, help: &str, choices: [(&str, &str); N]) -> UiSetting {
    row(SettingKind::Choice, key, title, help).choices(choices.map(|(kept, _)| kept)).choice_labels(choices.map(|(_, says)| says))
}

fn looks_rows(settings: &HexSettings) -> Vec<UiSetting> {
    let themes = crate::theme::platform_themes();
    let theme = row(SettingKind::Choice, "theme", "Theme", "Colors of the interface, code and terminal");
    let materials = [("solid", "Solid"), ("glass", "Glass"), ("acrylic", "Acrylic"), ("mica", "Mica")];
    let material = row(
        SettingKind::Choice,
        "material",
        "Material",
        "Window background. Solid is opaque, the other materials are translucent.",
    );
    let materials = &materials[..if cfg!(windows) { 4 } else { 2 }];
    let known = known_choices();
    let (interface, interface_names) = interface_font_choices(&settings.interface_font, &known);
    let (code, code_names) = code_font_choices(&settings.code_font, &known);
    let mode_help = format!("Light or dark. {SYSTEM} follows the system setting.");
    let motion_help = format!("Animates transitions. {SYSTEM} follows the system setting.");
    let aero = |of: UiSetting| of.only_with("theme", "aero");
    vec![
        theme.group(THEME).choices(themes.iter().map(|&(key, _)| key)).choice_labels(themes.iter().map(|&(_, label)| label)),
        choice("theme_mode", "Theme Mode", &mode_help, [("system", SYSTEM), ("light", "Light"), ("dark", "Dark")]).group(THEME),
        material.group(THEME).choices(materials.iter().map(|(key, _)| *key)).choice_labels(materials.iter().map(|(_, says)| *says)),
        aero(row(SettingKind::Cards, AERO_COLOR_KEY, "Aero Color", "Color of the window frame with the Windows Aero theme"))
            .group(THEME)
            .choices(AERO_SWATCHES.iter().map(|swatch| swatch.id))
            .choice_colors(AERO_SWATCHES.iter().map(|swatch| swatch.color())),
        aero(number(
            AERO_INTENSITY_KEY,
            "Aero Intensity",
            "Opacity of the frame color",
            [AERO_LEAST_INTENSITY as f32, AERO_MOST_INTENSITY as f32],
            1.0,
        ))
        .group(THEME)
        .slider()
        .unit("%"),
        choice(
            "row_density",
            "Row Density",
            "Height of rows in trees, lists and tables: 28 px or 24 px",
            [("comfortable", "Comfortable"), ("compact", "Compact")],
        )
        .group(SIZE),
        number(
            "interface_size",
            "UI Scale",
            "Scales the whole interface, in addition to the display scaling of the system",
            [LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE],
            0.05,
        )
        .group(SIZE)
        .shown(100.0, "%"),
        row(SettingKind::Choice, "interface_font", "Interface Font", "Font of menus, panels and buttons. Inter is included with Hex.")
            .group(SIZE)
            .choices(interface)
            .choice_labels(interface_names),
        row(
            SettingKind::Choice,
            "code_font",
            "Code Font",
            "Hack, Cascadia Mono and Inter are included with Hex. Installed fonts follow, monospaced ones first.",
        )
        .group(SIZE)
        .choices(code)
        .choice_labels(code_names),
        number(
            "code_zoom",
            "Code Font Size",
            "Font size of code. Ctrl+Mouse Wheel changes it too.",
            [0.5, 3.0],
            1.0 / CODE_PX,
        )
        .group(SIZE)
        .shown(CODE_PX, "px"),
        number(
            "line_height",
            "Line Height",
            "Multiple of the font size, 1.3–1.5 recommended",
            [1.0, 3.0],
            0.05,
        )
        .group(SIZE)
        .unit("×"),
        flag("minimap", "Minimap", "Shows an overview of the file at the right edge, with changes and problems").group(SIZE),
        choice("motion", "Motion", &motion_help, [("system", SYSTEM), ("full", "On"), ("reduced", "Off")]).group(MOTION),
        number(
            "motion_time",
            "Animation Duration",
            "Duration of transitions, 80–150 ms recommended",
            [LEAST_MOTION_TIME, MOST_MOTION_TIME],
            10.0,
        )
        .group(MOTION)
        .unit("ms"),
        number(
            "scroll_speed",
            "Scroll Speed",
            "Lines per notch of the mouse wheel. Applies to code, lists and pages.",
            [0.25, 5.0],
            1.0 / WHEEL_LINES,
        )
        .group(MOTION)
        .shown(WHEEL_LINES, "lines"),
        number(
            "middle_scroll_speed",
            "Autoscroll Speed",
            "Scroll speed after a click with the middle mouse button",
            [0.25, 5.0],
            0.25,
        )
        .group(MOTION)
        .shown(100.0, "%"),
    ]
}

fn text_rows() -> Vec<UiSetting> {
    let text = [
        whole("tab_size", "Tab Size", "Number of columns per indentation level", [1.0, 16.0]).unit("columns"),
        flag("insert_spaces", "Insert Spaces", "Inserts spaces when you press Tab"),
        flag(
            "detect_indentation",
            "Detect Indentation",
            "Uses the indentation found in the file instead of Tab Size and Insert Spaces",
        ),
        flag(
            "editorconfig",
            "Use EditorConfig",
            "Applies .editorconfig files of the project to indentation, trailing whitespace and the final newline",
        ),
        flag("wrap_code", "Word Wrap", "Wraps lines that are wider than the editor"),
        row(SettingKind::Text, "rulers", "Rulers", "Vertical lines at these columns")
            .placeholder("80, 120"),
        flag("line_numbers", "Line Numbers", "Shows line numbers"),
        flag("indent_guides", "Indent Guides", "Shows vertical lines for each indentation level"),
        flag("sticky_scroll", "Sticky Scroll", "Keeps the enclosing function and blocks visible at the top while scrolling"),
        flag("breadcrumbs", "Breadcrumbs", "Shows the file path and the symbol at the cursor above the code"),
        choice(
            "render_whitespace",
            "Render Whitespace",
            "Shows markers for spaces and tabs",
            [("none", "Never"), ("selection", "Selection"), ("boundary", "Boundary"), ("all", "All")],
        ),
        flag(
            "unicode_highlight",
            "Unicode Highlight",
            "Marks invisible and ambiguous characters, which can hide malicious code",
        ),
        flag(
            "semantic_highlighting",
            "Semantic Highlighting",
            "Refines syntax colors with symbol information from the language server",
        ),
        flag("mark_symbol", "Highlight Occurrences", "Highlights other occurrences of the symbol at the cursor"),
        flag("inlay_hints", "Inlay Hints", "Shows parameter names and types inline"),
        flag("code_lens_references", "Code Lens References", "Shows the number of references above functions and types"),
        flag(
            "problems_in_lines",
            "Inline Diagnostics",
            "Shows error messages at the end of the line. When off, the line is tinted.",
        ),
        flag("scroll_past_end", "Scroll Beyond Last Line", "Allows scrolling until the last line is at the top"),
        flag(
            "column_selection",
            "Column Selection",
            "Dragging selects a block of columns. When off, hold Shift+Alt while dragging.",
        ),
    ];
    let caret = [
        choice("cursor_style", "Cursor Style", "Shape of the cursor", [("line", "Line"), ("block", "Block"), ("underline", "Underline")]),
        number(
            "caret_glide",
            "Smooth Cursor Movement",
            "Duration of the cursor movement animation. 0 ms turns it off.",
            [0.0, 0.3],
            0.005,
        )
        .shown(1000.0, "ms"),
        number(
            "caret_fast_after",
            "Cursor Repeat Delay",
            "Time an arrow key is held before the cursor accelerates",
            [0.0, 3.0],
            0.1,
        )
        .shown(1000.0, "ms"),
        number("caret_fast_rate", "Cursor Repeat Rate", "Speed of the cursor while an arrow key is held", [30.0, 200.0], 5.0).unit("steps/s"),
    ];
    let completion = [
        flag(
            "word_suggestions",
            "Word-Based Suggestions",
            "Suggests words from open files of the same language when no language server is running",
        ),
        flag("linked_editing", "Linked Editing", "Updates the matching closing tag in HTML, XML and JSX"),
        flag(
            "continue_lines",
            "Continue Lists and Comments",
            "Enter continues Markdown lists and comments. Shift+Enter inserts a plain line.",
        ),
    ];
    let of = |group: &'static str| move |setting: UiSetting| setting.group(group);
    text.into_iter().map(of(TEXT)).chain(caret.into_iter().map(of(CARET))).chain(completion.into_iter().map(of(COMPLETION))).collect()
}

fn file_rows() -> Vec<UiSetting> {
    let save = [
        flag("format_on_save", "Format on Save", "Formats the file with the language server when you save, but not on Auto Save"),
        flag("organize_imports_on_save", "Organize Imports on Save", "Sorts imports and removes unused ones when you save, but not on Auto Save"),
        flag("fix_all_on_save", "Fix All on Save", "Applies the automatic fixes of the language server when you save, but not on Auto Save"),
        flag("format_on_type", "Format on Type", "Formats each line when you complete it"),
        flag("trim_whitespace", "Trim Trailing Whitespace", "Removes trailing whitespace when you save, but not on Auto Save"),
        flag("final_newline", "Insert Final Newline", "Ends the file with a line break when you save, as Git and POSIX tools expect. Not applied by Auto Save."),
        flag("auto_save", "Auto Save", "Saves changed files after a delay, and when you switch tabs or applications"),
        number("auto_save_delay", "Auto Save Delay", "Time without input before a file is saved", [0.5, 10.0], 0.5)
            .unit("s")
            .depends_on("auto_save"),
        flag(
            "auto_save_on_focus_change",
            "Auto Save on Focus Change",
            "Saves when the editor loses focus, for example to another tab, panel or application",
        ),
    ];
    let files = [
        flag("reopen_last", "Reopen Last Session", "Reopens the last project and its files at startup"),
        flag(
            "preview_tabs",
            "Preview Tabs",
            "A click opens files in a preview tab that is reused. Editing or a double click keeps the tab open.",
        ),
        row(
            SettingKind::Pairs,
            "files_associations",
            "File Associations",
            "Maps file patterns to languages, such as *.tpl to html",
        ),
        row(SettingKind::List, "files_exclude", "Files Exclude", "Glob patterns hidden in the Explorer. ** matches any number of folders."),
        flag("show_hidden_files", "Show Hidden Files", "Shows files hidden by Files Exclude, such as .git and .hex"),
        flag("explorer_auto_reveal", "Auto Reveal in Explorer", "Selects the active file in the Explorer"),
        row(SettingKind::List, "search_exclude", "Search Exclude", "Glob patterns excluded from search and Go to File, in addition to Files Exclude"),
        flag("search_use_ignore_files", "Use Ignore Files", "Excludes files listed in .gitignore from search"),
    ];
    let of = |group: &'static str| move |setting: UiSetting| setting.group(group);
    save.into_iter().map(of(SAVE)).chain(files.into_iter().map(of(FILES))).collect()
}

fn git_rows() -> Vec<UiSetting> {
    let git = [
        flag("git_blame", "Inline Git Blame", "Shows author and date of the last change after the current line"),
        flag(
            "git_autofetch",
            "Auto Fetch",
            "Fetches from the remote periodically to update the incoming and outgoing counts. Doesn't change your files.",
        ),
        number("git_autofetch_interval", "Auto Fetch Interval", "Time between two fetches", [1.0, 60.0], 1.0).unit("min"),
        choice(
            "git_pull_mode",
            "Pull Mode",
            "Strategy for local commits that aren't on the remote",
            [("default", "Git Default"), ("merge", "Merge"), ("rebase", "Rebase"), ("ff_only", "Fast-Forward Only")],
        ),
        flag("git_confirm_sync", "Confirm Sync", "Asks before a sync pulls and pushes"),
        choice(
            "git_smart_commit",
            "Smart Commit",
            "Commits all changes when none are staged",
            [("ask", "Ask"), ("always", "Always"), ("never", "Never")],
        ),
        whole(
            "git_subject_length",
            "Commit Subject Length",
            "Marks longer subject lines. Default: 50 characters.",
            [20.0, 100.0],
        )
        .unit("characters"),
        whole("git_line_length", "Commit Body Line Length", "Marks longer lines in the commit body. Default: 72 characters.", [40.0, 120.0])
            .unit("characters"),
    ];
    let diff = [
        flag("diff_unified", "Unified Diffs", "Shows old and new lines in one column. When off, the versions are side by side."),
        flag(
            "diff_ignore_whitespace",
            "Ignore Whitespace in Diffs",
            "Ignores changes in leading and trailing whitespace",
        ),
        flag(
            "diff_hide_unchanged",
            "Collapse Unchanged Lines in Diffs",
            "Folds unchanged regions. Click to expand.",
        ),
    ];
    let is_on = flag(GIT_ENABLED, "Git Enabled", "Enables source control. When off, Hex never runs Git.");
    let git = git.into_iter().map(|setting| setting.depends_on(GIT_ENABLED));
    [is_on].into_iter().chain(git).chain(diff).map(|setting| setting.group(GIT)).collect()
}

fn run_rows() -> Vec<UiSetting> {
    let run = [
        row(
            SettingKind::Text,
            "debugger_path",
            "C# Debugger Path",
            "Path of netcoredbg. When empty, Hex searches for it.",
        ),
        flag("debug_just_my_code", "Debug Just My Code", "Step Into skips library code. Applies to C# and Python."),
        flag(
            "debug_open_panel",
            "Open Debug Panel on Break",
            "Opens call stack and variables at the first breakpoint of a session",
        ),
        flag(
            "debug_time_travel",
            "Time Travel",
            "Shows the timeline of a HIDL program and its pinned values below the code",
        ),
    ];
    let hidl = [
        flag("hidl_fix_on_save", "Fix and Resume on Save", "Applies a saved .hor file to a paused HIDL debug session and resumes it"),
        flag("hidl_live_values", "Inline Live Values", "Shows variable values after the lines of .hor files while the program is paused"),
    ];
    let keys = flag("visual_studio_keys", "Visual Studio Keymap", "Uses the shortcuts of Visual Studio where they differ from VS Code");
    let run = run.into_iter().map(|setting| setting.group(RUN));
    run.chain(hidl.into_iter().map(|setting| setting.group(HIDL))).chain([keys.group(KEYS)]).collect()
}

fn agent_rows() -> Vec<UiSetting> {
    let agents = [
        flag(
            "tools_for_other_programs",
            crate::app::agent_tools::LETS_OTHERS_IN,
            "Agents started outside Hex can read the open project. They can't change or run anything.",
        ),
        flag(NO_AI, "Turn Off All AI Features", "Disables agents, chats, predictions and AI edits. Running agents are stopped."),
        row(
            SettingKind::Whole,
            "agents_at_once",
            "Maximum Parallel Agents",
            "Maximum number of agents that run at once in a chat. Fewer start when memory is low.",
        )
        .range(1.0, 16.0)
        .unit("agents"),
    ];
    let key = row(
        SettingKind::Secret,
        PREDICTION_API_KEY,
        "Edit Prediction API Key",
        "API key of the edit prediction service. Kept until Hex is closed, never written to a file.",
    );
    let agents = agents.into_iter().map(|setting| setting.group(AGENTS));
    agents.chain([key.group(AI)]).collect()
}

/// The settings of the editor that have a row in the window, in its order.
pub fn settings_catalog(settings: &HexSettings) -> Vec<UiSetting> {
    let mut list = looks_rows(settings);
    for rows in [text_rows(), file_rows(), git_rows(), run_rows(), agent_rows()] {
        list.extend(rows);
    }
    for setting in &mut list {
        setting.stays_here = STAYS_HERE.contains(&setting.key.as_str());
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
    settings_catalog(settings).into_iter().map(in_short).collect()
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
        let mut catalog = settings_catalog(&settings.borrow());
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

    use super::{HexSettings, OLD_NAMES, settings_catalog};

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
        // As a field of the settings. Others have fields of the same names, and a text can be the name of anything. The code is
        // gone through once, as it is long.
        let is_letter = |c: char| c.is_alphanumeric() || c == '_';
        let mut named = std::collections::HashSet::new();
        for (at, _) in code.match_indices('.') {
            let (before, after) = (code[..at].trim_end(), &code[at + 1..]);
            let of_settings = ["s", "settings", "borrow()", "borrow_mut()"]
                .iter()
                .any(|of| before.strip_suffix(*of).is_some_and(|before| !before.ends_with(is_letter)));
            let name = &after[..after.find(|c: char| !is_letter(c)).unwrap_or(after.len())];
            if of_settings && !after[name.len()..].starts_with('(') {
                named.insert(name);
            }
        }
        let is_there = |name: &str| named.contains(name);
        let table = fs::read_to_string(source.join("settings/table.rs")).expect("the table of the settings");
        let is_read = |key: &str| {
            // A row names the key and the field, which are the same but for a few.
            let field = table.split_once(&format!("_row!(\"{key}\", ")).map(|(_, rest)| rest);
            let field = field.and_then(|rest| rest.split(|c: char| !(c.is_alphanumeric() || c == '_')).next());
            let names = [Some(key), field];
            names.into_iter().flatten().any(is_there)
        };
        // Read by a name that isn't in the table: a list with another name, a secret and a time that is made into a speed.
        const BY_ANOTHER_NAME: [&str; 3] = ["files_associations", "edit_predictions_api_key", "motion_time"];
        let shown = settings_catalog(&HexSettings::default());
        let none: Vec<_> = shown.iter().map(|setting| setting.key.as_str()).filter(|key| !is_read(key) && !BY_ANOTHER_NAME.contains(key)).collect();
        assert!(none.is_empty(), "nothing reads {none:?}");
    }

    #[test]
    fn a_setting_is_found_by_its_earlier_name() {
        let list = settings_catalog(&HexSettings::default());
        for (key, name) in OLD_NAMES {
            let setting = list.iter().find(|setting| setting.key == *key).unwrap_or_else(|| panic!("there is no {key}"));
            assert!(setting.keywords.contains(name), "{key}: {}", setting.keywords);
            assert_ne!(setting.title.to_lowercase(), *name, "{key} is still called so");
        }
    }
}
